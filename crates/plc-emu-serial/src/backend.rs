use std::{fmt, io, path::Path};

use tokio::io::{AsyncRead, AsyncWrite};

use crate::Settings;

/// What the emulator needs of a crate for serial ports.
pub(crate) trait Backend {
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
