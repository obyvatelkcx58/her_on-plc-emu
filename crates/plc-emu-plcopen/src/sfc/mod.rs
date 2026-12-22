//! Sequential function charts: steps, transitions and actions to statements.
//!
//! A macro step stands for the chart inside it: what leads to it enters the one step there that
//! follows nothing, and what follows it waits for the one step there that nothing follows.

mod actions;
mod aliases;
mod enums;
mod models;
mod sfc_internal;
mod transitions;

use aliases::*;
use enums::*;
use models::*;
pub(super) use sfc_internal::*;
