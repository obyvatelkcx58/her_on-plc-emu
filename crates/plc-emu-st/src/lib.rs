//! IEC 61131-3 Structured Text, and Instruction List: a parser and an interpreter that runs
//! programs the way a controller does, once a scan.
//!
//! ```
//! use plc_emu_st::{Machine, NoHost, Value, parse};
//!
//! let unit = parse(
//!     "PROGRAM Count
//!      VAR n : INT; END_VAR
//!      n := n + 1;
//!      END_PROGRAM",
//!     "count.st",
//! )
//! .unwrap();
//! let mut machine = Machine::build(&[&unit], &[], &mut NoHost::default()).unwrap();
//! for _ in 0..3 {
//!     machine.run(0, &mut NoHost::default()).unwrap();
//! }
//! assert_eq!(machine.watch("COUNT.N"), Some(Value::Int(3)));
//! ```
//!
//! What it takes, of the third and the fourth edition of IEC 61131-3: programs, function blocks
//! and functions; `VAR`, `VAR_INPUT`, `VAR_OUTPUT`, `VAR_IN_OUT`, `VAR_TEMP`, `VAR_EXTERNAL`,
//! `VAR_GLOBAL`, with `CONSTANT`, `AT %MW100` and initial values, and inputs of `R_EDGE` and
//! `F_EDGE`; the elementary types, `ULINT` up to 2^64 - 1, `LTIME` to the nanosecond, dates,
//! times of day, characters and strings of a length or of UTF-8 among them, arrays, `ARRAY[*]` of
//! any length, structures, enumerations and types that name values, with values named as
//! `Mode#RUN`; the parts of an integer (`w.3`, `w.%X3`, `w.%B1`); every statement of the
//! language, and `ASSERT`, which tells [`Host::assertion`] when it fails; the standard functions,
//! typed or not, with those on strings, on bytes, on dates and on binary coded decimal, and
//! function blocks (`TON`, `TOF`, `TP`, `R_TRIG`, `F_TRIG`, `CTU`, `CTD`, `CTUD`, `SR`, `RS`,
//! `RTC`, `SEMA`, `MUTEX`, the typed counters and timers); classes, interfaces, methods,
//! properties and blocks that extend others, called on what an object is; namespaces;
//! references and pointers (`REF_TO`, `POINTER TO`); charts written as text (`INITIAL_STEP`,
//! `STEP`, `TRANSITION`, `ACTION`); and `CONFIGURATION` blocks, for the resources with global
//! variables of their own, for the tasks of programs and of single function blocks, their
//! intervals, their priorities and the variables whose edge runs them (`SINGLE`), with
//! `VAR_CONFIG` and `VAR_ACCESS`: the programs of the task with the lowest `PRIORITY` come first,
//! and one of a higher priority interrupts one of a lower in its resource, between two statements,
//! when [`Host::due`] says its time has come, unless that one holds a `MUTEX`. `RETAIN` and
//! `PERSISTENT` variables keep their values through [`Machine::warm_reset`].
//!
//! Types are checked when the machine is built. `tests/standard` has a small program for each part
//! of the languages, with its results and with what is refused; `tests/standard/beyond.st` is what
//! runs here and not by the standard.
//!
//! The body of a program, a function block or a function may be in Instruction List instead,
//! which [`il`] turns into statements: one that begins with an operator of IL, or with a label.
//! [`to_il`] goes the other way: it writes the bodies of a file of Structured Text in IL. A
//! conversion to another language is a [`visitor`] of one's own.
//!
//! A program reaches what is outside it through two traits. [`Resolver`] says, when the
//! machine is built, what an undeclared name or a direct address (`%MW100`) is; [`Host`] reads
//! and writes those at run time, and tells the time. An emulated device implements both over
//! its registers.

pub mod ast;
pub mod builtins;
mod chart;
mod code;
mod compiler;
mod exec;
pub mod il;
mod il_writer;
pub mod jumps;
pub mod lexer;
pub mod machine;
mod names;
pub mod parser;
pub mod to_il;
pub mod value;
pub mod visitor;

pub use ast::Unit;
pub use machine::{Host, Instructions, Machine, NoHost, ProgramInfo, Resolver, Trigger};
pub use parser::parse;
pub use value::{Type, Value};

/// A place in a source file: line and column, from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Pos {
    /// The line.
    pub line: u32,
    /// The column.
    pub col: u32,
}

/// What is wrong with a program, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// The source file.
    pub file: String,
    /// The place in it.
    pub pos: Pos,
    /// What is wrong.
    pub message: String,
}

impl Error {
    /// An error at `pos` of `file`.
    pub fn new(file: &str, pos: Pos, message: impl Into<String>) -> Error {
        Error {
            file: file.to_owned(),
            pos,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}:{}:{}: {}",
            self.file, self.pos.line, self.pos.col, self.message
        )
    }
}

impl std::error::Error for Error {}

/// A direct address in a program, such as `%MW100`, `%MX3.2`, `%QX0.1` or `%IW2.5.7.1`. Where it
/// lives is the host's business.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Direct {
    /// `I`, `Q` or `M`.
    pub location: char,
    /// `X`, `B`, `W`, `D` or `L`; `None` when the address gives no size, which means a bit.
    pub size: Option<char>,
    /// The numbers after the prefix, with dots between them: one at least.
    pub numbers: Vec<u32>,
}

impl std::fmt::Display for Direct {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "%{}", self.location)?;
        if let Some(size) = self.size {
            write!(f, "{size}")?;
        }
        let numbers: Vec<String> = self.numbers.iter().map(u32::to_string).collect();
        f.write_str(&numbers.join("."))
    }
}
