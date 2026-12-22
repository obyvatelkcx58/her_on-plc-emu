use crate::code::Place;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Stage {
    Todo,
    Busy,
    Done,
}

/// What the object of a call or of a member is.
pub(super) enum Object {
    /// The one whose statements run: `THIS`.
    This(usize),
    /// The same, as the block it extends sees it: `SUPER`.
    Super(usize),
    /// What is at a place, and whether it is a constant.
    Place(Place, bool),
    /// Not an object: the name of a namespace, or of nothing.
    None,
}
