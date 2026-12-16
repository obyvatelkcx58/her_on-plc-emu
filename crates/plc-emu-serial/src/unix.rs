//! The calls to the C library, one by one.

use std::{
    ffi::{CStr, OsStr},
    io,
    os::{fd::AsRawFd, unix::ffi::OsStrExt as _},
    path::PathBuf,
};

/// Keeps everyone else from opening a terminal, or lets them.
#[allow(unsafe_code)]
pub(crate) fn exclusive(terminal: &impl AsRawFd, on: bool) -> io::Result<()> {
    let request = if on { libc::TIOCEXCL } else { libc::TIOCNXCL };
    // SAFETY: the descriptor is open for as long as `terminal` is borrowed, and the requests take
    // no argument.
    match unsafe { libc::ioctl(terminal.as_raw_fd(), request as _) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// The path of a terminal.
#[allow(unsafe_code)]
pub(crate) fn name(terminal: &impl AsRawFd) -> io::Result<PathBuf> {
    let mut name = [0; 256];
    // SAFETY: the descriptor is open for as long as `terminal` is borrowed, and the call writes no
    // more than the length it is given.
    let error =
        unsafe { libc::ttyname_r(terminal.as_raw_fd(), name.as_mut_ptr().cast(), name.len()) };
    match CStr::from_bytes_until_nul(&name) {
        Ok(name) if error == 0 => Ok(OsStr::from_bytes(name.to_bytes()).into()),
        _ => Err(io::Error::from_raw_os_error(error)),
    }
}

/// Keeps a terminal from the programs that this one starts.
#[cfg(feature = "tokio-serial")]
#[allow(unsafe_code)]
pub(crate) fn close_on_exec(terminal: &impl AsRawFd) -> io::Result<()> {
    // SAFETY: the descriptor is open for as long as `terminal` is borrowed.
    match unsafe { libc::fcntl(terminal.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } {
        -1 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}
