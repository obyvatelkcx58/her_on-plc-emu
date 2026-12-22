use crate::{il::Op, jumps::Line};

/// The statements an IL body comes to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Body {
    /// Each with the line of the source it comes from, from 1.
    pub statements: Vec<Line>,
    /// The hidden variables they need: name and type.
    pub hidden: Vec<(String, String)>,
}

impl Body {
    /// The statements, one a line.
    pub fn text(&self) -> String {
        let lines: Vec<&str> = self.statements.iter().map(|(_, s)| s.as_str()).collect();
        lines.join("\n")
    }
}

#[derive(Debug, Clone)]
pub(super) struct Instruction {
    pub(super) line: u32,
    pub(super) op: Op,
}
