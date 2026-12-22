pub(super) enum Flow {
    Next,
    Exit,
    Continue,
    Return,
}

/// Where a variable is.
#[derive(Debug, Clone)]
pub(super) enum Spot {
    Cell(usize),
    /// The host's, by its number; the path leads to an element of an array.
    Host(u32, Vec<usize>),
}
