//! The parts of a site, started by one process: for a site whose scans take one thread longer
//! than its shortest cycle, on a host that has more than one CPU.
//!
//! ```bash
//! plc-emu run site.toml --split pump,vent
//! ```
//!
//! This process runs the world and the devices that no `--split` names, and starts itself once
//! more for those of each. They are [parts of the site](crate::link), linked over the loopback
//! interface, and whoever uses the site sees one: every device answers at the address the site
//! gives it, the REST API of the main part answers for all of them, and its log has what happened
//! to each.
//!
//! - The site starts as one: nothing scans or answers in the main part until every other is there.
//!   One that cannot start ends them all.
//! - A part that ends on its way is started again after a second. Its devices were off for that
//!   long: they start as after a power cut, from what they keep ([`crate::retain`]).
//! - On the order to stop, the other parts go first and the main one last, with the values that
//!   all of them held. A part also goes when the main one is gone, whatever ended that.
//! - `--cpu N` gives the thread that scans the main part the CPU `N`, and those of the others the
//!   next ones, in the order of their `--split`. The other settings for real time are the same for
//!   all.

mod split_internal;

pub(super) use split_internal::*;
