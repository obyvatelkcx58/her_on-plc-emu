//! A device's memory: the four Modbus areas.
//!
//! What the register map covers is held densely; a write a vendor accepts outside the map
//! is kept too, so that it reads back. Two areas can be one memory, as on controllers where
//! functions 3 and 4 read the same words.

mod memory_internal;

pub use memory_internal::*;
