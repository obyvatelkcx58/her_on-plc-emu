//! Modbus: what an emulated device answers, whatever the request came over. The TCP server
//! (`plc-emu-modbus-tcp`) and a serial line (`plc-emu-modbus-rtu`) ask the same [`Unit`].
//!
//! What is in its registers is the device's own business ([`Device::read`], [`Device::write`]);
//! what this crate adds is what its vendor says about the wire: which functions it knows,
//! how much one request may ask for, how long an answer takes and whether it waits for the end
//! of the scan.
//!
//! A device in simulated time ([`plc_emu_core::SiteTime`]) answers at once: how long an answer
//! takes is the host's time, which a test that moves the time itself does not wait for.
//!
//! [`Device::read`]: plc_emu_core::Device::read
//! [`Device::write`]: plc_emu_core::Device::write

mod execute;
mod models;
mod pdu;
mod unit;

pub(crate) use execute::*;
pub use models::*;
pub(crate) use pdu::*;
pub use unit::*;
