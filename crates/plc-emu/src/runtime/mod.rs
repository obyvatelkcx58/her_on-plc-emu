//! The runtime: the scan cycle of every device and of the world, on one thread.
//!
//! Each device runs its programs once a scan, holding its memory for the length of the scan,
//! so that a master never reads half of one. The world runs on its own cycle. A program reaches
//! outside itself by name:
//!
//! - the values of its device's register maps, by their names: `flow`, `level` (in any case, with
//!   anything but letters and digits written `_`), in engineering units; an array of the map
//!   (a point with a `count`) is an array, `arr[3]`, with the map's indices;
//! - its device's memory, by direct address: `%MW100`, `x AT %MD10 : REAL`, where the
//!   vendor says; an array there, `log AT %MW200 : ARRAY[0..9] OF INT`, takes one value of
//!   the address's size after another, and an array of `BOOL` at `%MX200.0` one bit after
//!   another;
//! - the world's global variables, by their names;
//! - another device's values, as `DEVICE.NAME`: `pump_2.speed`, `tank.level`;
//! - `EMU_INDEX`, which copy of a replicated device it runs in, from 1, and `EMU_UNIT_ID`, its
//!   unit id: the site's `unit_id`, one more for each copy after the first unless the copies take
//!   a port each.
//!
//! The world reaches the devices' values the same way, as `DEVICE.NAME`.

mod direct;
mod enums;
mod host;
mod models;
mod names;
mod programs;
mod runtime_internal;
mod scan;
mod tags;
#[cfg(test)]
mod tests;
mod timing;

use direct::*;
use enums::*;
use host::*;
pub use models::*;
use names::*;
pub use runtime_internal::*;
use tags::*;
use timing::*;
