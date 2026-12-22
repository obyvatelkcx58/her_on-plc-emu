use roxmltree::{Node, NodeId};

/// An element: the chart it is on, for a macro step has one of its own, and its local id there.
pub(super) type Key = (Option<NodeId>, u32);

/// The elements of one chart that are LD or FBD, and what goes into their hidden names.
pub(super) type Drawn<'a, 'i> = (Option<NodeId>, String, Vec<Node<'a, 'i>>);
