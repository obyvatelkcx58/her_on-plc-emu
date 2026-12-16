//! The emulator's serial ports: those of the host, and pseudo-terminals, for a master on the same
//! host and no hardware at all.
//!
//! What opens them is a crate for serial ports, behind the trait `Backend`: `serial2`, or with the
//! feature `tokio-serial` the crate of that name, which brings `serialport`, under the MPL-2.0. A
//! port behaves the same with either.

#[cfg(unix)]
mod unix;
#[cfg(not(feature = "tokio-serial"))]
mod with_serial2;
#[cfg(feature = "tokio-serial")]
mod with_tokio_serial;

use std::{fmt, io, path::Path};

use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};

#[cfg(not(feature = "tokio-serial"))]
use crate::with_serial2::Serial2 as Chosen;
#[cfg(feature = "tokio-serial")]
use crate::with_tokio_serial::TokioSerial as Chosen;

/// What the emulator needs of a crate for serial ports.
trait Backend {
    /// A port that is open.
    type Port: AsyncRead + AsyncWrite + fmt::Debug + Send + Unpin + 'static;

    /// The other end of a pseudo-terminal.
    #[cfg(unix)]
    type Theirs: std::os::fd::AsRawFd + fmt::Debug + Send;

    /// Opens the port at `path`, with nothing in it to read, for this program alone or beside
    /// others. One that does not take `settings` is an error.
    fn open(path: &Path, settings: &Settings, alone: bool) -> io::Result<Self::Port>;

    /// Makes a pseudo-terminal, which carries bytes as they are: the emulator's end, and the
    /// other. The programs that the emulator starts get neither.
    #[cfg(unix)]
    fn pair() -> io::Result<(Self::Port, Self::Theirs)>;

    /// Sends what there is room for, and does not wait for more of it: where nobody reads what it
    /// has, a port stays full.
    async fn send(port: &mut Self::Port, frame: &[u8]) -> io::Result<usize>;
}

/// How a line carries its characters, of eight bits each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// Bits a second.
    pub baud: u32,
    /// The parity bit.
    pub parity: Parity,
    /// 1 or 2.
    pub stop_bits: u8,
}

/// The parity bit of a character.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Parity {
    /// There is none.
    None,
    /// It makes the number of ones even.
    Even,
    /// It makes it odd.
    Odd,
}

/// Opens the port at `path` as a master does, beside any other: for tests.
pub fn connect(
    path: &Path,
    settings: &Settings,
) -> io::Result<impl AsyncRead + AsyncWrite + fmt::Debug + Send + Unpin + use<>> {
    Chosen::open(path, settings, false)
}

/// The emulator's end of a line: a port of the host, or a pseudo-terminal.
#[derive(Debug)]
pub struct Port {
    port: <Chosen as Backend>::Port,
    #[cfg(unix)]
    pseudo: Option<Pseudo>,
}

impl Port {
    /// Opens the port at `path`, for the emulator alone.
    pub fn open(path: &Path, settings: &Settings) -> io::Result<Port> {
        Ok(Port {
            port: Chosen::open(path, settings, true)?,
            #[cfg(unix)]
            pseudo: None,
        })
    }

    /// Makes a pseudo-terminal with a link to its other end at `link`, in place of a link that is
    /// there: one that was killed leaves its own behind.
    #[cfg(unix)]
    pub fn pseudo(link: &Path) -> io::Result<Port> {
        let (port, theirs) = Chosen::pair()?;
        let name = unix::name(&theirs)?;
        if link.is_symlink() {
            std::fs::remove_file(link)?;
        }
        std::os::unix::fs::symlink(&name, link)?;
        let link = link.to_owned();
        let pseudo = Some(Pseudo { theirs, name, link });
        Ok(Port { port, pseudo })
    }

    /// An error: this system has no pseudo-terminals.
    #[cfg(not(unix))]
    pub fn pseudo(_: &Path) -> io::Result<Port> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "there are no pseudo-terminals on this system",
        ))
    }

    /// Waits for what comes next.
    pub async fn read(&mut self, piece: &mut [u8]) -> io::Result<usize> {
        AsyncReadExt::read(&mut self.port, piece).await
    }

    /// Sends a frame, or as much of it as there is room for at once, and says how much that was.
    /// Where nobody reads what it has, a port is full: it takes no more and is an error.
    pub async fn write(&mut self, frame: &[u8]) -> io::Result<usize> {
        Chosen::send(&mut self.port, frame).await
    }

    /// Lets anyone open the other end of a pseudo-terminal. A master may open it for itself alone,
    /// and the kernel remembers that after the master was killed: at a real port the next one gets
    /// in.
    pub fn unlock(&self) {
        #[cfg(unix)]
        if let Some(pseudo) = &self.pseudo {
            let _ = unix::exclusive(&pseudo.theirs, false);
        }
    }
}

/// The other end of a pseudo-terminal, and the link to it.
///
/// The emulator holds this end open as well. Without that a master that closes it would hang up
/// the line for good.
#[cfg(unix)]
#[derive(Debug)]
struct Pseudo {
    theirs: <Chosen as Backend>::Theirs,
    name: std::path::PathBuf,
    link: std::path::PathBuf,
}

#[cfg(unix)]
impl Drop for Pseudo {
    fn drop(&mut self) {
        if std::fs::read_link(&self.link).is_ok_and(|to| to == self.name) {
            let _ = std::fs::remove_file(&self.link);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use tokio::io::AsyncWriteExt as _;

    use super::*;

    /// A pseudo-terminal, and a master at its other end.
    fn line(name: &str) -> (Port, impl AsyncRead + AsyncWrite + Unpin) {
        let name = format!("plc-emu-serial-{}-{name}", std::process::id());
        let link = std::env::temp_dir().join(name);
        let port = Port::pseudo(&link).unwrap();
        let settings = Settings {
            baud: 19_200,
            parity: Parity::None,
            stop_bits: 1,
        };
        (port, connect(&link, &settings).unwrap())
    }

    #[tokio::test]
    async fn bytes_go_as_they_are() {
        let (mut port, mut master) = line("bytes");
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(port.write(&all).await.unwrap(), all.len());
        let mut heard = vec![0; all.len()];
        master.read_exact(&mut heard).await.unwrap();
        assert_eq!(heard, all);

        master.write_all(&all).await.unwrap();
        let mut heard: Vec<u8> = Vec::new();
        let mut piece = [0; 100];
        while heard.len() < all.len() {
            let count = port.read(&mut piece).await.unwrap();
            heard.extend(&piece[..count]);
        }
        assert_eq!(heard, all);
    }

    #[tokio::test]
    async fn a_port_that_nobody_reads_is_full_and_holds_up_nothing() {
        let (mut port, mut master) = line("full");
        let mut sent = 0;
        let full = loop {
            match port.write(&[0x55; 256]).await {
                Ok(count) => sent += count,
                Err(error) => break error,
            }
        };
        assert_eq!(full.kind(), io::ErrorKind::WouldBlock);
        assert!(sent >= 256, "{sent}");

        // Once it is read there is room again.
        master.read_exact(&mut vec![0; sent]).await.unwrap();
        assert_eq!(port.write(b"again").await.unwrap(), 5);
        let mut heard = [0; 5];
        master.read_exact(&mut heard).await.unwrap();
        assert_eq!(&heard, b"again");
    }
}
