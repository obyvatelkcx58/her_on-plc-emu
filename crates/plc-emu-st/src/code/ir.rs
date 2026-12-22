use crate::{
    Pos,
    ast::{BinOp, UnOp},
    builtins::{Builtin, Operation, StdFb},
    code::Place,
    value::{Type, Value},
};

#[derive(Debug, Clone)]
pub(crate) enum Ir {
    Const(Value),
    Load(Box<Place>),
    Unary(UnOp, Box<Ir>, Option<(u8, bool)>, Pos),
    Binary(BinOp, Box<Ir>, Box<Ir>, Pos),
    Convert(Type, Box<Ir>, Pos),
    /// A number as a real one.
    Real(Precision, Box<Ir>),
    /// A value of the first type as one of the second that has its bits.
    Transfer(Box<(Type, Type)>, Box<Ir>, Pos),
    Builtin(Box<BuiltinCall>),
    Call(Box<Call>),
    /// A reference to what is at a place.
    Refer(Box<Place>),
    /// A reference to the object whose statements run.
    This,
    /// A pointer, so many bytes on.
    Move(Box<Move>),
    /// A reference when what it refers to is of this type, a block or an interface, and `NULL`
    /// otherwise.
    Attempt(Box<Ir>, usize),
    /// A reference to an array, as one to its first element, of so many dimensions in.
    First(Box<Ir>, usize),
    /// Whether a reference refers to anything.
    Valid(Box<Ir>),
    /// The first index of a dimension of what an `ARRAY[*]` is connected to, or the last one.
    Bound {
        of: Box<Place>,
        dimension: usize,
        last: bool,
    },
}

/// How near a real number comes to what is worked out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Precision {
    /// As near as a `REAL` does.
    Single,
    /// As near as an `LREAL` does.
    Double,
    /// The shortest number in decimals that is the same `REAL`: what a text has of it.
    Decimal,
}

#[derive(Debug, Clone)]
pub(crate) struct Move {
    pub pointer: Ir,
    pub bytes: Ir,
    pub back: bool,
    /// What the pointer points to takes so many bytes, and so many cells.
    pub stride: (usize, usize),
    pub pos: Pos,
}

#[derive(Debug, Clone)]
pub(crate) struct BuiltinCall {
    pub function: Builtin,
    pub args: Vec<Ir>,
    pub width: Option<(u8, bool)>,
    pub en: Option<Ir>,
    pub eno: Option<Place>,
    /// Where the parts of its value go: `YEAR => y` of `SPLIT_DATE`.
    pub outs: Vec<(usize, Place)>,
    /// Its value when `EN` is false.
    pub otherwise: Value,
    pub pos: Pos,
}

impl BuiltinCall {
    /// A call that the program does not write as one, with one argument.
    pub fn new(function: Builtin, arg: Ir, pos: Pos) -> BuiltinCall {
        BuiltinCall {
            function,
            args: vec![arg],
            width: None,
            en: None,
            eno: None,
            outs: Vec::new(),
            otherwise: Value::Int(0),
            pos,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Callee {
    Function(usize),
    /// The statements of the function block at a place.
    Block(Place),
    Std(StdFb, Place),
    /// The statements of the block that the running one extends: `SUPER()`.
    Super(usize),
    /// A method of the object at a place or, without one, of the running one.
    Method(Option<Place>, Bound),
    /// A method of the `MUTEX` or the `SEMA` at a place.
    StdMethod(StdFb, Operation, Place),
}

/// Which method a call means.
#[derive(Debug, Clone)]
pub(crate) enum Bound {
    /// This one.
    To(usize),
    /// The one of this name that the object has: it may be of a block that extends the one the
    /// call knows, which has the second.
    Name(String, usize),
}

/// How a `VAR_IN_OUT` takes its argument.
#[derive(Debug, Clone)]
pub(crate) enum Pass {
    /// Its value goes in and comes back: a bit, or a value of another type.
    Copy,
    /// By reference.
    Link,
    /// By reference, the bounds of the array with it: an `ARRAY[*]`; `None` when it is one
    /// already, passed on.
    Open(Option<Vec<(i64, usize)>>),
}

/// A call of a function, a method, a function block of the program or a standard one. The
/// parameters are numbers of variables; of a method, whose variables another may override, they
/// are numbers among its parameters.
#[derive(Debug, Clone)]
pub(crate) struct Call {
    pub callee: Callee,
    pub inputs: Vec<(u32, Ir)>,
    pub in_outs: Vec<(u32, Place, Pass)>,
    /// Each with whether the variable takes the opposite: `NOT Q => b`.
    pub outputs: Vec<(u32, Place, bool)>,
    pub en: Option<Ir>,
    pub eno: Option<Place>,
    pub pos: Pos,
}

impl Call {
    pub fn new(callee: Callee, pos: Pos) -> Call {
        Call {
            callee,
            inputs: Vec::new(),
            in_outs: Vec::new(),
            outputs: Vec::new(),
            en: None,
            eno: None,
            pos,
        }
    }
}

/// The values of a branch of CASE, as ranges, and its statements.
pub(crate) type CaseBranch = (Vec<(Value, Value)>, Vec<Stmt>);

/// An `ASSERT`.
#[derive(Debug, Clone)]
pub(crate) struct Assert {
    pub check: Check,
    /// The condition as the source writes it.
    pub text: String,
    pub file: String,
    pub pos: Pos,
}

/// What an `ASSERT` checks: a comparison is kept apart, to show both sides when it fails.
#[derive(Debug, Clone)]
pub(crate) enum Check {
    Holds(Ir),
    Compare(BinOp, Ir, Ir),
}

#[derive(Debug, Clone)]
pub(crate) enum Stmt {
    Assign(Place, Ir),
    Invoke(Call),
    Eval(Ir),
    If(Vec<(Ir, Vec<Stmt>)>, Vec<Stmt>),
    Case(Ir, Vec<CaseBranch>, Vec<Stmt>, Pos),
    For {
        var: Place,
        from: Ir,
        to: Ir,
        by: Option<Ir>,
        body: Vec<Stmt>,
        pos: Pos,
    },
    While(Ir, Vec<Stmt>, Pos),
    Repeat(Vec<Stmt>, Ir, Pos),
    Exit,
    Continue,
    Return,
    Assert(Box<Assert>),
}
