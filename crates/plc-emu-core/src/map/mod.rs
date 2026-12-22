//! Register maps: what is at which address of one type of device.
//!
//! One TOML file per device type, one line per value:
//!
//! ```toml
//! [map]
//! name = "Pump station"
//! byte_order = "CDAB"  # of every value that does not say; the device's vendor's if left out
//! address_base = 0     # 0: 40120 is holding register 120 on the wire; 1: it is register 119
//!
//! [points]
//! flow       = { address = 40120, type = "float32", unit = "m3/h" }
//! level      = { address = 41059, type = "uint16", scale = 0.1, unit = "%" }
//! speedLimit = { address = 41100, type = "float32", unit = "%", access = "read-write", min = 0, max = 100 }
//! alarms     = { address = 41060, type = "uint16", alarm = true }
//! runCmd     = { address = 17, type = "bool", access = "read-write" }        # coil 17
//! doorOpen   = { area = "discrete-input", register = 3, type = "bool" }     # the area by name
//! version    = { address = 41200, type = "uint16", initial = 3 }
//! serial     = { address = 41201, type = "string", length = 16, initial = "PS-0001" }
//! arr  = { address = 42001, type = "uint16", scale = 0.001, unit = "V", count = 16 }
//! moduleTemp = { address = 43001, type = "int16", count = [4, 8], stride = [100, 2] }
//!
//! [bits]
//! pumpFault = { source = "alarms", bits = 0, alarm = true }
//! levelBand = { source = "alarms", bits = "6-7", labels = ["Normal", "Low", "Very low", "Empty"] }
//! ```
//!
//! An address is in the Modicon convention: the area digit, then the register. `4xxxx` are
//! holding registers, `3xxxx` input registers, `1xxxx` discrete inputs, and a number below 10000
//! is a coil (`0xxxx` without its leading zero). Above 9999 it takes six digits (`410000`). Or
//! name the area, and give the register as it goes on the wire, from 0.
//!
//! The engineering value is `raw * scale + offset`. `access` is `read` (when left out),
//! `read-write` or `write`: what a master may do with the value. `alarm = true`, or the name of
//! the alarm, makes a value an alarm: active while it is not 0.
//!
//! The types are `bool`, `int8`, `uint8`, `int16`, `uint16`, `int32`, `uint32`, `int64`,
//! `uint64`, `float32`, `float64` and `string`. An `int8` or a `uint8` takes a register and is
//! its low byte: below 0 the high byte is all ones, as in an `int16` of the same number, and what
//! a master writes there does not count.
//!
//! A `string` is text, two characters a register: `length` says how many characters it holds.
//! `initial` is what a value holds when the device starts, 0 or no text when left out: a number,
//! `true` or `false`, or the text of a string. `retain = true` makes a value outlive the
//! emulator, where the site names a file to keep such values in: a setpoint a device stores, a
//! counter that goes on from where it was.
//!
//! `count` makes a point an array: so many values of its type, one after another from its
//! address, each a value of its own for a master, `arr[1]` to `arr[16]`, and together
//! an `ARRAY[1..16]` for a program. `stride` says how many registers lie from one value to the
//! next, where other values lie in between; left out, the values are packed. More dimensions take
//! a list each, the outermost first: `moduleTemp[2,5]` is the fifth module of the second rack,
//! with the racks 100 registers apart and the modules 2. `first` is the index of the first value,
//! 1 when left out. What else the point says holds for each of its values, and a bit field of an
//! array is an array of its own.
//!
//! Keys that only a client of the device has a use for (`deadband`, `refresh`) are accepted, so
//! that one file can describe the device to both sides; any other key is unknown, and each
//! unknown key is a note that [`RegisterMap::notes`] returns, for `plc-emu check`.

mod enums;
mod map_internal;
mod models;
mod points;
#[cfg(test)]
mod tests;

pub use enums::*;
pub use map_internal::*;
pub use models::*;
use points::*;
