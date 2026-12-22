//! Modbus RTU: emulated devices on a serial line.
//!
//! What a device answers is what it answers over TCP ([`plc_emu_modbus`]): its functions, its
//! limits, how long it takes. What this crate adds is the line, as *MODBUS over Serial Line,
//! Specification and Implementation Guide V1.02* (modbus.org) has it:
//!
//! - A frame is a unit id, a request or an answer, and a CRC: 256 bytes at most. A silence of 3.5
//!   characters ends it, or of 1.75 ms above 19200 baud.
//! - A device answers to its own unit id alone. No gateway answers in its place here, so what a
//!   vendor says of other unit ids counts for TCP only. A frame whose CRC is wrong gets no
//!   answer either.
//! - A request to unit id 0 is for every device of the line, and none of them answers it.
//! - What [`Serial`] takes for the baud rate, the parity and the stop bits that are left out.
//!
//! The devices of a line work side by side, as real ones do: one that is slow to answer does not
//! hold up the others.
//!
//! The port ([`plc_emu_serial`]) is one of the host's, or a pseudo-terminal, for a master on the
//! same host and no hardware at all. Bytes take no time there, so an answer is held back for as
//! long as it and its request would take on the wire.

mod aliases;
mod frame;
mod line;
mod models;
#[cfg(test)]
mod tests;

pub(crate) use aliases::*;
pub use line::*;
pub use models::*;
pub use plc_emu_serial::Parity;
