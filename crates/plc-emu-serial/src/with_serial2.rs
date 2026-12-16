//! The crate `serial2`: the default.

use std::io;

use crate::{Parity, Settings};

pub(crate) struct Serial2;

/// The settings of a port, with those of the line in them.
fn set(mut all: serial2::Settings, line: &Settings) -> io::Result<serial2::Settings> {
    all.set_raw();
    all.set_baud_rate(line.baud)?;
    all.set_parity(match line.parity {
        Parity::None => serial2::Parity::None,
        Parity::Even => serial2::Parity::Even,
        Parity::Odd => serial2::Parity::Odd,
    });
    all.set_stop_bits(match line.stop_bits {
        2 => serial2::StopBits::Two,
        _ => serial2::StopBits::One,
    });
    // Whatever used the port before: it hears, and no modem line hangs it up.
    #[cfg(unix)]
    {
        all.as_termios_mut().c_cflag |= libc::CREAD | libc::CLOCAL;
    }
    Ok(all)
}

#[cfg(unix)]
mod on_unix {
    use std::{
        fs::File,
        io::{self, Read as _, Write as _},
        os::fd::OwnedFd,
        path::Path,
        pin::Pin,
        task::{Context, Poll, ready},
    };

    use serial2::SerialPort;
    use tokio::io::{AsyncRead, AsyncWrite, ReadBuf, unix::AsyncFd};

    use super::{Serial2, set};
    use crate::{Backend, Settings, unix::exclusive};

    /// A port for tokio. The crate `serial2-tokio` has one too, but keeps its descriptor to
    /// itself, and the emulator needs it to have the port alone.
    #[derive(Debug)]
    pub(crate) struct Port(AsyncFd<File>);

    impl Port {
        #[allow(unsafe_code)]
        fn new(port: SerialPort) -> io::Result<Port> {
            let file = File::from(OwnedFd::from(port));
            // SAFETY: a `File` has one descriptor, which is open until it is dropped.
            let file = unsafe { AsyncFd::register(file) }?;
            Ok(Port(file))
        }
    }

    impl Backend for Serial2 {
        type Port = Port;
        type Theirs = SerialPort;

        fn open(path: &Path, settings: &Settings, alone: bool) -> io::Result<Port> {
            let port = SerialPort::open(path, |all| set(all, settings))?;
            if alone {
                exclusive(&port, true)?;
            }
            port.discard_input_buffer()?;
            Port::new(port)
        }

        fn pair() -> io::Result<(Port, SerialPort)> {
            let (ours, theirs) = SerialPort::pair()?;
            let mut settings = theirs.get_configuration()?;
            settings.set_raw();
            theirs.set_configuration(&settings)?;
            Ok((Port::new(ours)?, theirs))
        }

        async fn send(port: &mut Port, frame: &[u8]) -> io::Result<usize> {
            port.0.get_ref().write(frame)
        }
    }

    impl AsyncRead for Port {
        fn poll_read(
            self: Pin<&mut Self>,
            context: &mut Context<'_>,
            piece: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            loop {
                let mut ready = ready!(self.0.poll_read_ready(context))?;
                let room = piece.initialize_unfilled();
                if let Ok(count) = ready.try_io(|file| file.get_ref().read(room)) {
                    piece.advance(count?);
                    return Poll::Ready(Ok(()));
                }
            }
        }
    }

    impl AsyncWrite for Port {
        fn poll_write(
            self: Pin<&mut Self>,
            context: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<io::Result<usize>> {
            loop {
                let mut ready = ready!(self.0.poll_write_ready(context))?;
                if let Ok(written) = ready.try_io(|file| file.get_ref().write(bytes)) {
                    return Poll::Ready(written);
                }
            }
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }
}

#[cfg(not(unix))]
mod elsewhere {
    use std::{io, path::Path};

    use serial2_tokio::SerialPort;

    use super::{Serial2, set};
    use crate::{Backend, Settings};

    impl Backend for Serial2 {
        type Port = SerialPort;

        /// A port is for one program alone here, always.
        fn open(path: &Path, settings: &Settings, _: bool) -> io::Result<SerialPort> {
            let port = SerialPort::open(path, |all| set(all, settings))?;
            port.discard_input_buffer()?;
            Ok(port)
        }

        async fn send(port: &mut SerialPort, frame: &[u8]) -> io::Result<usize> {
            port.write(frame).await
        }
    }
}
