//! A site in parts: several processes, on one host or on more, each running some of the devices
//! of one site. One thread scans a process's devices; a site that takes it longer than its
//! shortest cycle, or whose devices are to run on hosts of their own, is run in parts:
//!
//! ```bash
//! plc-emu run site.toml --only station --link 0.0.0.0:7084       # the main part
//! plc-emu run site.toml --only pump,vent --join 10.0.0.1:7084    # another one
//! ```
//!
//! On one host, one process can start the others itself: see [`crate::split`].
//!
//! The site, its maps and its programs stay as they are, and without these options one process
//! runs all of it. Every part reads the same site file. It runs the programs of its own devices
//! and puts them on the network; the main part, which the others join, runs the world too. Of the
//! rest of the site a part holds the values: the devices' and the world's global variables, so a
//! program finds `PUMP_1.speed` as if the pump ran beside it. What a scan changed is in the next
//! part within [`EVERY`] and the time the network takes, most of it at once, and what a master or
//! the REST API changed within twice that; between two parts that joined it goes through the main
//! one, and takes twice as long.
//!
//! - Each part scans on a clock of its own: two devices may act on a change from another part a
//!   scan apart, where in one process they do in the same cycle.
//! - A value that two parts changed at the same moment is, of a device, what the part that runs
//!   the device made it; of the world, what the main part did.
//! - A part that joins waits for the main one, and starts to scan and to answer with the values
//!   it got from it. A part that goes leaves the values it had, and may come back at any time:
//!   its devices then bring their values, and it takes the rest from the main part. The event log
//!   says who came and who went.
//! - The REST API of the main part answers for the whole site: what is asked of a device that
//!   runs in another part, it asks that one's. The values of the maps can be read and set at any
//!   part. A part refuses the rest where it neither runs the device nor can ask the one that
//!   does.
//! - What happened in a part is in the event log of the main one too, and the file of a site that
//!   keeps values ([`crate::retain`]) is the main part's, which keeps them for all. A part that
//!   starts gets from it what its devices kept; one that goes tells it what they hold then.
//! - The parts run the same version of the emulator, from the same files: one that does not fit
//!   is turned away, and both say why.
//! - The link has no password, as the REST API has none: keep it on a network you trust.
//!
//! On the wire a message is a line of JSON. The part that joins says what site it has and what
//! it runs (`Hello`), and the main part answers with what it keeps of that, or why not
//! (`Welcome`). From then on the two take turns: the one that joined says what changed and what
//! happened since the last time (`Word`), and the main one what changed (`News`). Whose turn it is
//! speaks once something has scanned there, or after [`EVERY`].

mod aliases;
mod end;
mod enums;
mod link_internal;
mod models;
mod shared;
#[cfg(test)]
mod tests;

pub(super) use aliases::*;
pub(super) use end::*;
pub use enums::*;
pub use link_internal::*;
use models::*;
pub(super) use shared::*;
