//! A probe: asks a real controller, and says how it behaves on the wire.
//!
//! What a manual does not say (how long an answer takes, whether answers wait for the end of
//! the scan, what a gap in the memory reads as) can be seen from outside. The probe sees it
//! with reads only: functions 1, 2, 3, 4, 17 and 43. It never sends a function that writes.
//! Its report can be turned into the draft of a vendor.

mod enums;
mod models;
mod probe_internal;
mod report;

pub use enums::*;
pub use models::*;
pub use probe_internal::*;
pub use report::*;
