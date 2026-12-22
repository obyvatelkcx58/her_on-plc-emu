//! Charts written as text: `INITIAL_STEP`, `STEP`, `TRANSITION` and `ACTION`, made into the
//! statements that run them.
//!
//! Each scan adds the time passed to the active steps, decides which transitions fire, leaves
//! the steps before those and enters the ones after them, then runs the actions as their
//! qualifiers say. A step is a variable of the block, with `X` and `T`; what else the chart
//! keeps is hidden.

mod chart_internal;
mod models;

pub(super) use chart_internal::*;
pub(super) use models::*;
