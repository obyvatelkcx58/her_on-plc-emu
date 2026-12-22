//! The Modbus TCP server: emulated devices behind a listening address.
//!
//! One address may hold several devices, told apart by unit id, as devices behind a gateway
//! are. What a device answers is in [`plc_emu_modbus`]; what this module adds is how many
//! masters it takes.
//!
//! The connection limit, the idle timeout and what a request for an unknown unit gets are
//! those of the first device of the address.

mod server_internal;

pub use server_internal::*;
