use crate::{
    ast::BinOp,
    il::{Instruction, Parameter},
};

/// Where a body ends, and what its `RET` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit<'a> {
    /// The body is that of a program, a function block or a function, which `RET` leaves.
    Program,
    /// Other statements follow the body: `RET` goes on with them.
    Body,
    /// As [`Exit::Body`], and the current result at the end goes into this variable, unless the
    /// body stores into it itself: a transition of a chart.
    Into(&'a str),
}

/// On what an instruction depends: nothing, the current result, or its opposite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum When {
    Always,
    True,
    False,
}

#[derive(Debug, Clone)]
pub(super) enum Operand {
    Text(String),
    /// `AND( ... )`: the result of the instructions inside.
    Group(Vec<Instruction>),
}

#[derive(Debug, Clone)]
pub(super) enum Op {
    Load {
        negated: bool,
        value: Operand,
    },
    Store {
        negated: bool,
        target: String,
    },
    /// `ST?`: a reference to an object stored as one to what the object is, or `NULL`.
    Attempt(String),
    /// `S` is true, `R` false.
    Latch(bool, String),
    Not,
    Binary {
        op: BinOp,
        negated: bool,
        value: Operand,
    },
    /// `LIMIT 0, 100`: the current result is the first argument.
    Function(String, Vec<String>),
    /// `LIMIT(MN := 0, IN := x, MX := 100)`
    Formal(String, Vec<Parameter>),
    Call(When, String, Vec<Parameter>),
    /// `CU Counter`: a call that gives one input the current result.
    Input(String, String),
    Jump(When, String),
    Return(When),
}

impl Op {
    /// Whether what comes after it runs only by a jump.
    pub(super) fn leaves(&self) -> bool {
        matches!(self, Op::Jump(When::Always, _) | Op::Return(When::Always))
    }
}
