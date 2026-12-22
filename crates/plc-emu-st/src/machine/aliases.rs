use std::collections::HashMap;

use crate::value::Type;

/// The variables at a cell, the outermost first, by name and type: what a reference that
/// refers there is shown as.
pub(super) type Targets = HashMap<usize, Vec<(String, Type)>>;
