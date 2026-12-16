//! A pseudo-terminal: the emulator holds one end, and a master opens the other, at a link, as if
//! it were a serial port.

use std::{
    io,
    os::{fd::AsRawFd as _, unix::fs::symlink},
    path::{Path, PathBuf},
};

use tokio_serial::{SerialPort as _, SerialStream};

/// The other end of a pseudo-terminal, and the link to it.
///
/// The emulator holds this end open as well. Without that a master that closes it would hang up
/// the line for good.
#[derive(Debug)]
pub(crate) struct Pseudo {
    theirs: SerialStream,
    name: PathBuf,
    link: PathBuf,
}

impl Pseudo {
    /// Makes a pseudo-terminal with a link to its other end at `link`, in place of a link that is
    /// there: one that was killed leaves its own behind.
    pub(crate) fn open(link: &Path) -> io::Result<(SerialStream, Pseudo)> {
        let (ours, theirs) = SerialStream::pair()?;
        let name = theirs.name().ok_or(io::ErrorKind::NotFound)?;
        if link.is_symlink() {
            std::fs::remove_file(link)?;
        }
        symlink(&name, link)?;
        let pseudo = Pseudo {
            theirs,
            name: name.into(),
            link: link.to_owned(),
        };
        Ok((ours, pseudo))
    }

    /// Lets anyone open the other end. A master may open it for itself alone, and the kernel
    /// remembers that after the master was killed: at a real port the next one gets in.
    #[allow(unsafe_code)]
    pub(crate) fn unlock(&self) {
        // SAFETY: the descriptor is open for as long as `theirs` lives, and the request takes no
        // argument.
        unsafe { libc::ioctl(self.theirs.as_raw_fd(), libc::TIOCNXCL as _) };
    }
}

impl Drop for Pseudo {
    fn drop(&mut self) {
        if std::fs::read_link(&self.link).is_ok_and(|to| to == self.name) {
            let _ = std::fs::remove_file(&self.link);
        }
    }
}
