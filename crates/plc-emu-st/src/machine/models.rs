use crate::value::Value;

/// A program a machine runs.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgramInfo {
    /// The instance's name: the configuration's, or the program's own. Where two resources have
    /// one of the same name, that of the resource is in front, `Cpu1.main`.
    pub name: String,
    /// The `PROGRAM` it is an instance of.
    pub program: String,
    /// How often its task runs, if a configuration says.
    pub interval_ms: Option<i64>,
    /// The priority of its task, if the task states one: 0 is the highest.
    pub priority: Option<i64>,
    /// Whether its task has a `SINGLE` variable, whose rising edge runs it.
    pub event: bool,
}

/// The instructions of a scan, counted as a controller's data sheet counts them: each load,
/// store, operation, call and jump of the program, by what it works on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Instructions {
    /// On bits: loads and stores of `BOOL` values, logic on them, conditional jumps.
    pub bit: u64,
    /// On words: loads and stores of other values, integer arithmetic and comparisons, calls,
    /// the steps of loops.
    pub word: u64,
    /// In floating point: arithmetic, comparisons and conversions of `REAL` and `LREAL` values.
    pub float: u64,
}

impl Instructions {
    /// A load or a store of `value`: a move of a bit or of a word, whatever the word holds.
    pub(crate) fn moved(&mut self, value: &Value) {
        match value {
            Value::Bool(_) => self.bit += 1,
            _ => self.word += 1,
        }
    }

    /// An operation on `value`.
    pub(crate) fn worked(&mut self, value: &Value) {
        match value {
            Value::Bool(_) => self.bit += 1,
            Value::Real(_) => self.float += 1,
            _ => self.word += 1,
        }
    }

    /// All of them.
    pub fn total(&self) -> u64 {
        self.bit + self.word + self.float
    }
}
