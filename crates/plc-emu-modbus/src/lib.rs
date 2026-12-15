//! The emulator on the wire: a Modbus TCP server in front of emulated devices, and a probe
//! that reads a real controller to say how it behaves.

pub mod probe;
pub mod server;

pub use probe::{Options, Report, probe};
pub use server::{Endpoint, serve};
