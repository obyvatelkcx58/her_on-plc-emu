//! What outlives the emulator. A controller keeps its retentive memory through a power cut; the
//! emulator keeps, in the file the site names, the values of the maps marked `retain = true` and
//! the `RETAIN` and `PERSISTENT` variables of the programs, the world's among them:
//!
//! ```toml
//! [site]
//! retain = "state/retain.json"      # left out, nothing is kept
//! ```
//!
//! The file is read when the site starts, once every value has its initial value: a kept value
//! wins over `initial`, and one that the maps and the programs no longer keep is left out. It is
//! written when a kept value has changed, at most once a second, and when the site stops. It is
//! JSON, and may be edited while the emulator does not run; without it the site starts cold.
//!
//! ```json
//! {
//!   "devices": {
//!     "plc": {
//!       "points": { "flowSet": 120.5, "serial": "PS-0001" },
//!       "variables": { "Main.hours": 1234.5, "Main.starts": 17, "Main.delay": { "ms": 5000 } }
//!     }
//!   }
//! }
//! ```
//!
//! A variable at a direct address (`AT %MW10`) is the device's memory, not the program's: the
//! point of the map that lies there keeps it. A number that is not finite is not kept.
//!
//! A [site in parts](crate::link) has one file too, the main part's: a part that joins gets from
//! it what its devices keep, and tells it what has changed.

mod enums;
mod models;
mod retain_internal;
#[cfg(test)]
mod tests;

use enums::*;
pub use models::*;
pub use retain_internal::*;
