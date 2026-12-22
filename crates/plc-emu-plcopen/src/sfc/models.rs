use roxmltree::Node;

use crate::sfc::Work;

pub(super) struct Transition<'a, 'i> {
    pub(super) id: u32,
    /// The variable that says it fires.
    pub(super) flag: String,
    pub(super) node: Node<'a, 'i>,
    pub(super) rank: (u32, f64),
    /// The steps that must all be active for it to fire.
    pub(super) from: Vec<String>,
    pub(super) to: Vec<String>,
}

/// What one step asks of an action.
pub(super) struct Association {
    pub(super) step: String,
    pub(super) qualifier: String,
    pub(super) duration: String,
}

pub(super) struct Action {
    pub(super) work: Work,
    pub(super) associations: Vec<Association>,
}
