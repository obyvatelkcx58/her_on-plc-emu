//! The Modbus TCP server: emulated devices behind a listening address.
//!
//! One address may hold several devices, told apart by unit id, as devices behind a gateway
//! are. What a device answers is in [`plc_emu_modbus`]; what this module adds is how many
//! masters it takes.
//!
//! The connection limit, the idle timeout and what a request for an unknown unit gets are
//! those of the first device of the address.

use std::{
    future::Future,
    io,
    net::SocketAddr,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
    time::Duration,
};

use plc_emu_core::{
    Device,
    personality::{Overflow, UnitIdPolicy, UnknownUnit},
};
use plc_emu_modbus::{Endpoint, Unit};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    time::{Instant, Sleep},
};
use tokio_modbus::{
    ExceptionCode, Request, Response, SlaveRequest,
    server::{Service, tcp::Server},
};

/// What the connections of one address share.
#[derive(Debug)]
struct Shared {
    units: Vec<Unit>,
    /// The open connections, oldest first, each with the way to close it.
    open: Mutex<Vec<(u64, oneshot::Sender<()>)>>,
    next: AtomicU64,
}

impl Shared {
    fn unit(&self, id: u8) -> Option<&Unit> {
        match self.units.as_slice() {
            [only] if only.device.personality().unit_id == UnitIdPolicy::Any => Some(only),
            units => units.iter().find(|unit| unit.unit_id == id),
        }
    }

    fn first(&self) -> &Device {
        &self.units[0].device
    }

    /// Takes a new connection, or refuses it.
    fn accept(self: &Arc<Self>, stream: TcpStream, peer: SocketAddr) -> Option<Guarded> {
        let first = self.first();
        let limits = &first.personality().connections;
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        if limits.max > 0 && open.len() >= limits.max as usize {
            first.stats().refused.fetch_add(1, Ordering::Relaxed);
            match limits.overflow {
                Overflow::Refuse => {
                    let text = format!("refused {peer}: {} connections are open", open.len());
                    drop(open);
                    first.events().push(first.name(), "connection", text);
                    return None;
                }
                Overflow::DropOldest => {
                    let (_, close) = open.remove(0);
                    let _ = close.send(());
                    let text = format!("closed the oldest connection to take {peer}");
                    first.events().push(first.name(), "connection", text);
                }
            }
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (close, closed) = oneshot::channel();
        open.push((id, close));
        drop(open);
        for unit in &self.units {
            unit.device
                .stats()
                .connections
                .fetch_add(1, Ordering::Relaxed);
        }
        tracing::debug!(%peer, device = first.name(), "connected");
        let _ = stream.set_nodelay(true);
        let idle = limits.idle_timeout.0;
        Some(Guarded {
            stream,
            closed: Some(closed),
            idle: (idle > 0.0).then(|| {
                let timeout = Duration::from_secs_f64(idle);
                (timeout, Box::pin(tokio::time::sleep(timeout)))
            }),
            done: false,
            _guard: Guard {
                shared: self.clone(),
                id,
            },
        })
    }

    async fn answer(
        &self,
        id: u8,
        request: Request<'static>,
    ) -> Result<Option<Response>, ExceptionCode> {
        match self.unit(id) {
            Some(unit) => unit.answer(request).await,
            None => match self.first().personality().unknown_unit {
                UnknownUnit::Silent => Ok(None),
                UnknownUnit::GatewayTargetFailed => Err(ExceptionCode::GatewayTargetDevice),
                UnknownUnit::GatewayPathUnavailable => Err(ExceptionCode::GatewayPathUnavailable),
            },
        }
    }
}

/// What a connection gives the Modbus layer to call.
#[derive(Debug)]
struct Session {
    shared: Arc<Shared>,
}

impl Service for Session {
    type Request = SlaveRequest<'static>;
    type Response = Option<Response>;
    type Exception = ExceptionCode;
    type Future =
        Pin<Box<dyn Future<Output = Result<Option<Response>, ExceptionCode>> + Send + 'static>>;

    fn call(&self, request: SlaveRequest<'static>) -> Self::Future {
        let shared = self.shared.clone();
        Box::pin(async move { shared.answer(request.slave, request.request).await })
    }
}

/// Takes a connection off the list when it ends.
#[derive(Debug)]
struct Guard {
    shared: Arc<Shared>,
    id: u64,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let mut open = self.shared.open.lock().unwrap_or_else(|e| e.into_inner());
        open.retain(|(id, _)| *id != self.id);
        drop(open);
        for unit in &self.shared.units {
            unit.device
                .stats()
                .connections
                .fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// A connection the server can end: when a newer one takes its place, or when it has been
/// silent for too long. Ending it is reading its end, which the Modbus layer takes for the
/// master hanging up.
#[derive(Debug)]
struct Guarded {
    stream: TcpStream,
    closed: Option<oneshot::Receiver<()>>,
    idle: Option<(Duration, Pin<Box<Sleep>>)>,
    done: bool,
    _guard: Guard,
}

impl AsyncRead for Guarded {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = &mut *self;
        if this.done {
            return Poll::Ready(Ok(()));
        }
        if let Some(closed) = &mut this.closed {
            match Pin::new(closed).poll(cx) {
                Poll::Ready(Ok(())) => {
                    this.done = true;
                    return Poll::Ready(Ok(()));
                }
                Poll::Ready(Err(_)) => this.closed = None,
                Poll::Pending => {}
            }
        }
        let before = buf.filled().len();
        match Pin::new(&mut this.stream).poll_read(cx, buf) {
            Poll::Ready(result) => {
                if buf.filled().len() > before
                    && let Some((timeout, sleep)) = &mut this.idle
                {
                    sleep.as_mut().reset(Instant::now() + *timeout);
                }
                Poll::Ready(result)
            }
            Poll::Pending => {
                if let Some((_, sleep)) = &mut this.idle
                    && sleep.as_mut().poll(cx).is_ready()
                {
                    this.done = true;
                    return Poll::Ready(Ok(()));
                }
                Poll::Pending
            }
        }
    }
}

impl AsyncWrite for Guarded {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// Serves `endpoints` on `listener`, until the listener fails. Drop the future to stop: the
/// connections end with it.
pub async fn serve(listener: TcpListener, endpoints: Vec<Endpoint>) -> io::Result<()> {
    if endpoints.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "no device to serve",
        ));
    }
    let shared = Arc::new(Shared {
        units: endpoints.into_iter().map(Unit::from).collect(),
        open: Mutex::new(Vec::new()),
        next: AtomicU64::new(1),
    });
    let on_connected = |stream: TcpStream, peer: SocketAddr| {
        let shared = shared.clone();
        async move {
            let transport = shared.accept(stream, peer);
            Ok(transport.map(|transport| (Session { shared }, transport)))
        }
    };
    let on_error = |error: io::Error| tracing::debug!("a connection ended: {error}");
    Server::new(listener).serve(&on_connected, on_error).await
}
