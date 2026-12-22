use std::{fmt, io, path::Path, time::Duration};

use plc_emu_serial::Settings;
use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::Parity;

/// What the port of a pseudo-terminal begins with.
const PSEUDO: &str = "pty:";

/// A serial line. What is left out is as the Modbus specification has it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Serial {
    /// The port, such as `/dev/ttyUSB0`; or `pty:` and a path, for a pseudo-terminal that the
    /// master opens there.
    pub port: String,
    /// Bits a second, 19200 when left out.
    #[serde(default = "default_baud")]
    pub baud: u32,
    /// The parity bit, even when left out.
    #[serde(default = "default_parity")]
    pub parity: Parity,
    /// 1 or 2; when left out 1, and 2 without a parity bit.
    pub stop_bits: Option<u8>,
}

#[inline]
const fn default_baud() -> u32 {
    19_200
}

#[inline]
const fn default_parity() -> Parity {
    Parity::Even
}

impl Serial {
    /// Says what is wrong with it, if anything is.
    pub fn check(&self) -> Result<(), String> {
        if self.baud == 0 {
            return Err("baud must be above 0".into());
        }
        match self.stop_bits {
            None | Some(1 | 2) => Ok(()),
            Some(other) => Err(format!("stop_bits is 1 or 2, not {other}")),
        }
    }

    /// Where the master finds its pseudo-terminal, if that is what its port is.
    pub fn pseudo_terminal(&self) -> Option<&Path> {
        self.port.strip_prefix(PSEUDO).map(Path::new)
    }

    /// The same line on a pseudo-terminal at `path`.
    pub fn on_pseudo_terminal(self, path: &Path) -> Serial {
        Serial {
            port: format!("{PSEUDO}{}", path.display()),
            ..self
        }
    }

    fn stop_bits(&self) -> u8 {
        self.stop_bits.unwrap_or(match self.parity {
            Parity::None => 2,
            Parity::Even | Parity::Odd => 1,
        })
    }

    /// How long a character takes: a start bit, eight of data, the parity and the stop bits.
    pub(crate) fn character(&self) -> Duration {
        let bits = 9 + u8::from(self.parity != Parity::None) + self.stop_bits();
        Duration::from_secs(1) * u32::from(bits) / self.baud
    }

    /// The silence that ends a frame.
    pub(crate) fn silence(&self) -> Duration {
        match self.baud {
            ..=19_200 => self.character() * 7 / 2,
            _ => Duration::from_micros(1750),
        }
    }

    /// The settings of a port for this line. A pseudo-terminal has no parity bit.
    pub(crate) fn settings(&self) -> Settings {
        Settings {
            baud: self.baud,
            parity: match self.pseudo_terminal() {
                Some(_) => Parity::None,
                None => self.parity,
            },
            stop_bits: self.stop_bits(),
        }
    }

    /// Opens the other end of the pseudo-terminal, as a master does: for tests.
    pub fn connect(
        &self,
    ) -> io::Result<impl AsyncRead + AsyncWrite + fmt::Debug + Send + Unpin + use<>> {
        let path = self.pseudo_terminal().unwrap_or(Path::new(&self.port));
        plc_emu_serial::connect(path, &self.settings())
    }
}

/// Such as `/dev/ttyUSB0 19200 8E1`.
impl fmt::Display for Serial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parity = match self.parity {
            Parity::None => 'N',
            Parity::Even => 'E',
            Parity::Odd => 'O',
        };
        let stop_bits = self.stop_bits();
        write!(f, "{} {} 8{parity}{stop_bits}", self.port, self.baud)
    }
}
