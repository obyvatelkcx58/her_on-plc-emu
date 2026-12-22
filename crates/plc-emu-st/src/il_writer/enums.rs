use std::fmt;

/// A line of IL.
#[derive(Debug, Clone)]
pub(super) enum Item {
    /// An instruction, or a part of one, inside so many parentheses.
    Code(usize, String),
    Label(String),
    /// `JMP`, `JMPC` or `JMPCN`, and the label it goes to.
    Jump(&'static str, String),
}

impl Item {
    pub(super) fn deeper(self, by: usize) -> Item {
        match self {
            Item::Code(depth, code) => Item::Code(depth + by, code),
            item => item,
        }
    }

    /// Whether what follows runs only when something jumps to it.
    pub(super) fn leaves(&self) -> bool {
        match self {
            Item::Jump(op, _) => *op == "JMP",
            Item::Code(_, code) => code == "RET",
            Item::Label(_) => false,
        }
    }
}

impl fmt::Display for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Item::Code(depth, code) => write!(f, "{}{code}", "    ".repeat(*depth)),
            Item::Label(label) => write!(f, "{label}:"),
            Item::Jump(op, label) => write!(f, "{op:<6} {label}"),
        }
    }
}
