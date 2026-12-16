//! The crate `tokio-serial`, with the feature of that name.

use std::{io, path::Path};

use tokio_serial::{ClearBuffer, SerialPort as _, SerialStream, StopBits};

use crate::{Backend, Parity, Settings};

pub(crate) struct TokioSerial;

impl Backend for TokioSerial {
    type Port = SerialStream;
    #[cfg(unix)]
    type Theirs = SerialStream;

    fn open(path: &Path, settings: &Settings, alone: bool) -> io::Result<SerialStream> {
        let parity = match settings.parity {
            Parity::None => tokio_serial::Parity::None,
            Parity::Even => tokio_serial::Parity::Even,
            Parity::Odd => tokio_serial::Parity::Odd,
        };
        let stop_bits = match settings.stop_bits {
            2 => StopBits::Two,
            _ => StopBits::One,
        };
        let port = tokio_serial::new(path.to_string_lossy(), settings.baud)
            .parity(parity)
            .stop_bits(stop_bits);
        // Not before it is known to take the settings: a terminal that others have open stays
        // locked after this program has let go of it.
        #[cfg(unix)]
        let port = port.exclusive(false);
        let port = SerialStream::open(&port)?;
        // Unlike serial2, serialport does not look whether the port took them.
        let baud = port.baud_rate()?;
        if port.parity()? != parity
            || port.stop_bits()? != stop_bits
            || baud.abs_diff(settings.baud) > settings.baud / 40
        {
            return Err(io::Error::other("failed to apply some or all settings"));
        }
        #[cfg(unix)]
        if alone {
            crate::unix::exclusive(&port, true)?;
        }
        // Elsewhere a port is for one program alone, always.
        #[cfg(not(unix))]
        let _ = alone;
        port.clear(ClearBuffer::Input)?;
        Ok(port)
    }

    #[cfg(unix)]
    fn pair() -> io::Result<(SerialStream, SerialStream)> {
        let (ours, theirs) = SerialStream::pair()?;
        crate::unix::close_on_exec(&ours)?;
        crate::unix::close_on_exec(&theirs)?;
        Ok((ours, theirs))
    }

    async fn send(port: &mut SerialStream, frame: &[u8]) -> io::Result<usize> {
        port.try_write(frame)
    }
}
