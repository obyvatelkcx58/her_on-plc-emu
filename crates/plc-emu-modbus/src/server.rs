//! The Modbus TCP server: emulated devices behind a listening address.
//!
//! One address may hold several devices, told apart by unit id, as devices behind a gateway
//! are. What a device answers is its own business ([`Device::read`], [`Device::write`]); what
//! this module adds is what its personality says about the wire: which functions it knows,
//! how much one request may ask for, how many masters it takes, how long an answer takes and
//! whether it waits for the end of the scan.
//!
//! The connection limit, the idle timeout and what a request for an unknown unit gets are
//! those of the first device of the address.
//!
//! A device in simulated time ([`plc_emu_core::SiteTime`]) answers at once: how long an answer
//! takes is the host's time, which a test that moves the time itself does not wait for.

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
    Answer, Area, Comm, Device, Refusal, Rng,
    personality::{Identity, Limits, Overflow, UnitIdPolicy, UnknownUnit},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::{oneshot, watch},
    time::{Instant, Sleep},
};
use tokio_modbus::{
    ExceptionCode, Request, Response, SlaveRequest,
    bytes::Bytes,
    prelude::{ConformityLevel, DeviceIdObject, ReadCode, ReadDeviceIdentificationResponse},
    server::{Service, tcp::Server},
};

/// The most bytes a Modbus PDU holds.
const MAX_PDU: usize = 253;

/// A device at a listening address.
#[derive(Debug, Clone)]
pub struct Endpoint {
    /// The unit id it answers to.
    pub unit_id: u8,
    /// The device.
    pub device: Arc<Device>,
    /// Counts the device's scans, for the personalities that answer between two of them.
    /// `None` when nothing scans the device: it then answers at once.
    pub scans: Option<watch::Receiver<u64>>,
}

impl Endpoint {
    /// A device nothing scans, at `unit_id`.
    pub fn new(unit_id: u8, device: Arc<Device>) -> Endpoint {
        Endpoint {
            unit_id,
            device,
            scans: None,
        }
    }
}

/// A device of the address, and who waits for its scan to end.
struct Slot {
    unit_id: u8,
    device: Arc<Device>,
    scans: Option<watch::Receiver<u64>>,
    /// Requests are served in the order they came: this lock is fair.
    turn: tokio::sync::Mutex<()>,
    /// The scan whose end is being served, and how many requests it has served.
    served: Mutex<(u64, u32)>,
}

impl Slot {
    /// Waits for the scan that is running to end, and for a turn among the requests that
    /// scan's end serves.
    async fn end_of_scan(&self) {
        let Some(scans) = &self.scans else { return };
        let mut scans = scans.clone();
        let personality = self.device.personality();
        let per_scan = personality.timing.per_scan;
        // A device whose scans stand still answers all the same, late.
        let patience = Duration::from_secs_f64((personality.scan.0 * 4.0).max(1.0));
        let arrived = *scans.borrow_and_update();
        let _turn = match per_scan {
            0 => None,
            _ => Some(self.turn.lock().await),
        };
        loop {
            let now = *scans.borrow_and_update();
            if now != arrived {
                if per_scan == 0 {
                    return;
                }
                let mut served = self.served.lock().unwrap_or_else(|e| e.into_inner());
                if served.0 != now {
                    *served = (now, 0);
                }
                if served.1 < per_scan {
                    served.1 += 1;
                    return;
                }
            }
            match tokio::time::timeout(patience, scans.changed()).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) | Err(_) => return,
            }
        }
    }
}

/// What the connections of one address share.
struct Shared {
    slots: Vec<Slot>,
    /// The open connections, oldest first, each with the way to close it.
    open: Mutex<Vec<(u64, oneshot::Sender<()>)>>,
    next: AtomicU64,
    rng: Mutex<Rng>,
}

impl Shared {
    fn slot(&self, unit: u8) -> Option<&Slot> {
        match self.slots.as_slice() {
            [only] if only.device.personality().unit_id == UnitIdPolicy::Any => Some(only),
            slots => slots.iter().find(|slot| slot.unit_id == unit),
        }
    }

    fn first(&self) -> &Device {
        &self.slots[0].device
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
        for slot in &self.slots {
            slot.device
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
        unit: u8,
        request: Request<'static>,
    ) -> Result<Option<Response>, ExceptionCode> {
        let Some(slot) = self.slot(unit) else {
            return match self.first().personality().unknown_unit {
                UnknownUnit::Silent => Ok(None),
                UnknownUnit::GatewayTargetFailed => Err(ExceptionCode::GatewayTargetDevice),
                UnknownUnit::GatewayPathUnavailable => Err(ExceptionCode::GatewayPathUnavailable),
            };
        };
        let device = &slot.device;
        device.stats().request();
        let exception = |code: ExceptionCode| {
            device.stats().exceptions.fetch_add(1, Ordering::Relaxed);
            code
        };
        let slow = match device.comm() {
            Comm::Normal => 0.0,
            Comm::Silent => return Ok(None),
            Comm::Exception(code) => return Err(exception(ExceptionCode::new(code))),
            Comm::Slow(seconds) => seconds,
        };
        let personality = device.personality();
        let timing = &personality.timing;
        if timing.answer == Answer::EndOfScan {
            slot.end_of_scan().await;
        }
        let function = request.function_code().value();
        let result = if !personality.supports(function) {
            Err(ExceptionCode::IllegalFunction)
        } else {
            check_limits(&request, &personality.limits).and_then(|()| execute(device, request))
        };
        let jitter = timing.jitter.0 * self.rng.lock().unwrap_or_else(|e| e.into_inner()).unit();
        let wait = timing.delay.0 + jitter + slow;
        // In simulated time the test that asks is the one that moves the time: it would wait
        // for itself.
        if wait > 0.0 && !device.time().is_simulated() {
            tokio::time::sleep(Duration::from_secs_f64(wait)).await;
        }
        result.map(Some).map_err(exception)
    }
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.slots.iter().map(|slot| slot.device.name()).collect();
        f.debug_struct("Shared")
            .field("devices", &names)
            .finish_non_exhaustive()
    }
}

/// Over a limit of the personality: exception 03.
fn check_limits(request: &Request<'_>, limits: &Limits) -> Result<(), ExceptionCode> {
    let within = |count: usize, limit: u16| count >= 1 && count <= usize::from(limit);
    let ok = match request {
        Request::ReadCoils(_, count) | Request::ReadDiscreteInputs(_, count) => {
            within(usize::from(*count), limits.read_bits)
        }
        Request::ReadHoldingRegisters(_, count) | Request::ReadInputRegisters(_, count) => {
            within(usize::from(*count), limits.read_registers)
        }
        Request::WriteMultipleCoils(_, coils) => within(coils.len(), limits.write_bits),
        Request::WriteMultipleRegisters(_, words) => within(words.len(), limits.write_registers),
        Request::ReadWriteMultipleRegisters(_, count, _, words) => {
            within(usize::from(*count), limits.rw_read_registers)
                && within(words.len(), limits.rw_write_registers)
        }
        _ => true,
    };
    if ok {
        Ok(())
    } else {
        Err(ExceptionCode::IllegalDataValue)
    }
}

fn refusal(refusal: Refusal) -> ExceptionCode {
    match refusal {
        Refusal::IllegalFunction => ExceptionCode::IllegalFunction,
        Refusal::IllegalAddress => ExceptionCode::IllegalDataAddress,
        Refusal::IllegalValue => ExceptionCode::IllegalDataValue,
    }
}

fn bits(cells: Vec<u16>) -> Vec<bool> {
    cells.into_iter().map(|cell| cell != 0).collect()
}

/// Does what a request asks of a device.
fn execute(device: &Device, request: Request<'static>) -> Result<Response, ExceptionCode> {
    let holding = Area::HoldingRegister;
    let identity = &device.personality().identity;
    match request {
        Request::ReadCoils(address, count) => device
            .read(Area::Coil, address, count)
            .map(|cells| Response::ReadCoils(bits(cells)))
            .map_err(refusal),
        Request::ReadDiscreteInputs(address, count) => device
            .read(Area::DiscreteInput, address, count)
            .map(|cells| Response::ReadDiscreteInputs(bits(cells)))
            .map_err(refusal),
        Request::ReadHoldingRegisters(address, count) => device
            .read(holding, address, count)
            .map(Response::ReadHoldingRegisters)
            .map_err(refusal),
        Request::ReadInputRegisters(address, count) => device
            .read(Area::InputRegister, address, count)
            .map(Response::ReadInputRegisters)
            .map_err(refusal),
        Request::WriteSingleCoil(address, coil) => device
            .write(Area::Coil, address, &[u16::from(coil)])
            .map(|()| Response::WriteSingleCoil(address, coil))
            .map_err(refusal),
        Request::WriteMultipleCoils(address, coils) => {
            let cells: Vec<u16> = coils.iter().map(|coil| u16::from(*coil)).collect();
            device
                .write(Area::Coil, address, &cells)
                .map(|()| Response::WriteMultipleCoils(address, cells.len() as u16))
                .map_err(refusal)
        }
        Request::WriteSingleRegister(address, word) => device
            .write(holding, address, &[word])
            .map(|()| Response::WriteSingleRegister(address, word))
            .map_err(refusal),
        Request::WriteMultipleRegisters(address, words) => device
            .write(holding, address, &words)
            .map(|()| Response::WriteMultipleRegisters(address, words.len() as u16))
            .map_err(refusal),
        Request::MaskWriteRegister(address, and, or) => device
            .mask_write(address, and, or)
            .map(|()| Response::MaskWriteRegister(address, and, or))
            .map_err(refusal),
        // The write comes first, so that the read may show it.
        Request::ReadWriteMultipleRegisters(read_address, count, write_address, words) => device
            .write(holding, write_address, &words)
            .and_then(|()| device.read(holding, read_address, count))
            .map(Response::ReadWriteMultipleRegisters)
            .map_err(refusal),
        // Put into bytes here: the library's own encoding of this answer is a byte short.
        Request::ReportServerId => {
            let name = identity.product_code.as_bytes();
            let name = &name[..name.len().min(200)];
            let run = if device.running() { 0xFF } else { 0x00 };
            let mut data = vec![2 + name.len() as u8, identity.server_id, run];
            data.extend_from_slice(name);
            Ok(Response::Custom(0x11, Bytes::from(data)))
        }
        Request::ReadDeviceIdentification(code, object) => identification(identity, code, object),
        // Read exception status: eight outputs of the device's own choosing; none here.
        Request::Custom(7, _) => Ok(Response::Custom(7, Bytes::from_static(&[0]))),
        // Diagnostics: the echo only.
        Request::Custom(8, data) if data.starts_with(&[0, 0]) => {
            Ok(Response::Custom(8, Bytes::copy_from_slice(&data)))
        }
        _ => Err(ExceptionCode::IllegalFunction),
    }
}

/// Function 43/14, read device identification.
fn identification(
    identity: &Identity,
    code: ReadCode,
    object: u8,
) -> Result<Response, ExceptionCode> {
    if identity.vendor_name.is_empty() {
        return Err(ExceptionCode::IllegalFunction);
    }
    let all: [(u8, &str); 7] = [
        (0, &identity.vendor_name),
        (1, &identity.product_code),
        (2, &identity.revision),
        (3, &identity.vendor_url),
        (4, &identity.product_name),
        (5, &identity.model_name),
        (6, &identity.application_name),
    ];
    // The first three are mandatory; the others are there when they say something.
    let known: Vec<(u8, &str)> = all
        .into_iter()
        .filter(|(id, text)| *id <= 2 || !text.is_empty())
        .collect();
    let conformity_level = match known.len() {
        3 => ConformityLevel::BasicIdentification,
        _ => ConformityLevel::RegularIdentification,
    };
    let wanted: Vec<(u8, &str)> = match code {
        ReadCode::Specific => {
            let one = known.iter().find(|(id, _)| *id == object);
            vec![*one.ok_or(ExceptionCode::IllegalDataAddress)?]
        }
        // A stream starts at the object asked for, or at the first when there is no such one.
        ReadCode::Basic | ReadCode::Regular | ReadCode::Extended => {
            let last = if code == ReadCode::Basic { 2 } else { 6 };
            let stream = || known.iter().filter(move |(id, _)| *id <= last);
            let from = if stream().any(|(id, _)| *id == object) {
                object
            } else {
                0
            };
            stream().filter(|(id, _)| *id >= from).copied().collect()
        }
    };
    let mut size = 7;
    let mut device_id_objects = Vec::new();
    let (mut more_follows, mut next_object_id) = (false, 0);
    for (id, text) in wanted {
        let value = &text.as_bytes()[..text.len().min(200)];
        if size + 2 + value.len() > MAX_PDU {
            (more_follows, next_object_id) = (true, id);
            break;
        }
        size += 2 + value.len();
        device_id_objects.push(DeviceIdObject {
            id,
            value: Bytes::copy_from_slice(value),
        });
    }
    Ok(Response::ReadDeviceIdentification(
        ReadDeviceIdentificationResponse {
            read_code: code,
            conformity_level,
            more_follows,
            next_object_id,
            device_id_objects,
        },
    ))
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
        for slot in &self.shared.slots {
            slot.device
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
        slots: endpoints
            .into_iter()
            .map(|endpoint| Slot {
                unit_id: endpoint.unit_id,
                device: endpoint.device,
                scans: endpoint.scans,
                turn: tokio::sync::Mutex::new(()),
                served: Mutex::new((0, 0)),
            })
            .collect(),
        open: Mutex::new(Vec::new()),
        next: AtomicU64::new(1),
        rng: Mutex::new(Rng::new()),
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
