//! A site, running: the thread that scans, a Modbus TCP server for each address its devices
//! listen at, Modbus RTU on each serial line they are on, and the REST API.
//!
//! A site started in simulated time has no thread that scans: its time stands still, and its
//! devices answer with what they hold, until [`Running::advance`] moves it.
//!
//! The thread that scans can be given a CPU of its own, a real-time priority and a spin before
//! each scan ([`Realtime`]): see the crate `plc-emu-rt`.

mod enums;
mod launch_internal;
mod models;

pub use enums::*;
pub use launch_internal::*;
pub use models::*;
