use std::sync::Arc;

use anyhow::Result;
use plc_emu_core::Area;

use crate::{
    link::{Cell, End},
    retain::Kept,
};

/// Cells that changed: where each run of them starts, and what it holds.
pub(super) type Runs = Vec<(usize, Vec<Cell>)>;

/// What changed in each place of the site: a device, by its number, or the world, after the last.
pub(super) type News = Vec<(usize, Runs)>;

/// What the main part answers: what it keeps of the devices that the part runs, if the site keeps
/// values, or why it turns the part away.
pub(super) type Welcome = Result<Option<Kept>, String>;

/// Registers that change as one, so that no end sees half a number: an area, the first of them,
/// and how many, 4 at most. A longer text takes several.
pub(super) type Atom = (Area, u16, u16);

/// The end of a part that joined: who holds it has the turn to speak.
pub(crate) type Joined = Arc<tokio::sync::Mutex<End>>;
