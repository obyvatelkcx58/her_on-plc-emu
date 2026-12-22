//! A device: its memory, the tags its register maps name, and its vendor.
//!
//! Two sides use it. A protocol frontend reads and writes raw cells through [`Device::read`] and
//! [`Device::write`], which answer as the vendor says. A program reads and writes named
//! values in engineering units through an [`Image`], which holds the device for the length of a
//! scan, so that a master never sees half of one.
//!
//! A device holds no handle to what it is reached by: the protocol holds the device. An `Endpoint`
//! of `plc-emu-modbus` is a unit id and an `Arc<Device>`, and turns each request into a read or a
//! write here; the Modbus TCP server and the serial line both serve endpoints, which the module
//! `launch` of `plc-emu` makes. So one device may be on both at once, or on neither.

mod aliases;
mod build;
mod device_internal;
mod enums;
mod image;
mod models;
#[cfg(test)]
mod tests;
mod wire;

pub use aliases::*;
pub use device_internal::*;
pub use enums::*;
pub use image::*;
pub use models::*;
