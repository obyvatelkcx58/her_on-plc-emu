use crate::{Error, Pos, exec::Spot, value::Value};

/// What stopped a program.
pub(crate) struct Fault {
    pub pos: Pos,
    pub message: String,
    pub file: Option<String>,
}

impl Fault {
    pub fn new(pos: Pos, message: impl Into<String>) -> Fault {
        Fault {
            pos,
            message: message.into(),
            file: None,
        }
    }

    pub fn into_error(self) -> Error {
        Error::new(self.file.as_deref().unwrap_or(""), self.pos, self.message)
    }
}

#[derive(Debug, Clone)]
pub(super) struct Located {
    pub(super) spot: Spot,
    /// The class of the object there, as the reference it was reached by says.
    pub(super) class: Option<usize>,
    /// The array it is an element of, where a pointer to it may move: its cells, or the
    /// indexes of the host's array.
    pub(super) range: Option<(usize, usize)>,
}

/// What a program keeps from one run to the next.
#[derive(Debug, Clone, Default)]
pub(crate) struct State {
    pub last_ms: Option<i64>,
    /// What the `SINGLE` variable of its task was when it was last looked at.
    pub was_on: bool,
    /// The mutexes it holds.
    pub locks: u32,
    /// What it acquired of semaphores in this run: a semaphore is nobody's once the run ends.
    pub acquired: u32,
}

/// What a call gives back.
pub(super) struct Results {
    pub(super) outputs: Vec<Value>,
    /// The in-outs passed by copy, in the order of the call's.
    pub(super) copies: Vec<Option<Value>>,
    pub(super) returned: Option<Value>,
}

/// The call of a function or a method that runs.
pub(super) struct Frame {
    /// The first cell of its variables.
    pub(super) at: usize,
    pub(super) number: u64,
    pub(super) pou: usize,
}

/// The code that runs: its object, and the variables of its call.
#[derive(Debug, Clone, Copy)]
pub(super) struct Here {
    pub(super) this: usize,
    pub(super) class: Option<usize>,
    pub(super) frame: usize,
}
