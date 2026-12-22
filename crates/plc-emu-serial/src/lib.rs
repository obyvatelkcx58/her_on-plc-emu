//! The emulator's serial ports: those of the host, and pseudo-terminals, for a master on the same
//! host and no hardware at all.
//!
//! What opens them is a crate for serial ports, behind the trait `Backend`: `serial2`, or with the
//! feature `tokio-serial` the crate of that name, which brings `serialport`, under the MPL-2.0. A
//! port behaves the same with either.

mod backend;
mod enums;
mod models;
mod port;
#[cfg(all(test, unix))]
mod tests;
#[cfg(unix)]
mod unix;
#[cfg(not(feature = "tokio-serial"))]
mod with_serial2;
#[cfg(feature = "tokio-serial")]
mod with_tokio_serial;

pub(crate) use backend::*;
pub use enums::*;
pub use models::*;
pub use port::*;
