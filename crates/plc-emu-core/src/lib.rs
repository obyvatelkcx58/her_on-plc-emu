//! The PLC core of the emulator.
//!
//! A device is three things, kept apart so that each can be swapped:
//!
//! - its **memory** and the **register map** that names what is in it ([`memory`], [`map`],
//!   [`codec`]): data, one TOML file per device type;
//! - its **personality** ([`personality`]): how that family of controllers behaves on the wire,
//!   whatever its program does. Word order, what a gap in the map answers, whether a status
//!   register can be written, how many connections it takes, where `%MW100` lives;
//! - its **program**: what runs every scan cycle. That is not in this crate: `plc-emu-st` runs
//!   IEC 61131-3 Structured Text against a device's [`device::Image`].
//!
//! [`device::Device`] holds memory, map and personality together. A protocol frontend (Modbus
//! TCP is the first) reads and writes a device through [`device::Device::read`] and
//! [`device::Device::write`], which apply the personality.

pub mod codec;
pub mod device;
pub mod duration;
pub mod events;
pub mod map;
pub mod memory;
pub mod personality;
pub mod random;
pub mod time;

pub use codec::{ByteOrder, DataType, Scalar};
pub use device::{Comm, Device, Image, Refusal, Tag, TagArray, TagId};
pub use duration::Seconds;
pub use events::{Event, EventLog};
pub use map::{Access, Area, RegisterMap};
pub use personality::{Answer, Clock, Hardware, Personality, Timing};
pub use random::Rng;
pub use time::SiteTime;
