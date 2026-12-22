use std::{fmt, io, path::Path};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};

#[cfg(unix)]
use crate::unix;
#[cfg(not(feature = "tokio-serial"))]
use crate::with_serial2::Serial2 as Chosen;
#[cfg(feature = "tokio-serial")]
use crate::with_tokio_serial::TokioSerial as Chosen;
use crate::{Backend, Settings};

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
