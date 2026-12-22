use crate::Pos;

/// A body in IL.
#[derive(Debug)]
pub struct Body {
    /// Its lines.
    pub lines: Vec<String>,
    /// The variables it needs besides those that it has: name and type.
    pub vars: Vec<(String, String)>,
    /// What stayed Structured Text in it: where, and why.
    pub warnings: Vec<(Pos, String)>,
}
