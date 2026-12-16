//! The syntax tree of Structured Text, as [`crate::parse`] reads it. Names are in upper case.

use crate::{Direct, Pos, value::Value};

/// A type as a declaration writes it.
#[derive(Debug, Clone, PartialEq)]
pub enum TypeRef {
    /// A type by name: elementary (`INT`), or declared (a structure, an enumeration, a function
    /// block).
    Named(String, Pos),
    /// `ARRAY[low..high, ...] OF type`.
    Array(Vec<(Expr, Expr)>, Box<TypeRef>),
}

/// An initial value.
#[derive(Debug, Clone, PartialEq)]
pub enum Init {
    /// `:= 5`
    Value(Expr),
    /// `:= [1, 2, 3(0)]`
    Array(Vec<ArrayInit>),
    /// `:= (a := 1, b := 2)`
    Struct(Vec<(String, Init, Pos)>),
}

/// One item of an array's initial value.
#[derive(Debug, Clone, PartialEq)]
pub enum ArrayInit {
    /// One element.
    One(Init),
    /// `3(0, 1)`: the items, so many times over.
    Repeat(Expr, Vec<ArrayInit>),
}

/// A declared variable.
#[derive(Debug, Clone, PartialEq)]
pub struct VarDecl {
    /// Its name.
    pub name: String,
    /// Its name as the source spells it.
    pub label: String,
    /// Its type.
    pub ty: TypeRef,
    /// Its initial value.
    pub init: Option<Init>,
    /// `AT %MW100`: where it is located.
    pub at: Option<Direct>,
    /// Where it is declared.
    pub pos: Pos,
}

/// What kind of variable a block declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarClass {
    /// `VAR`: kept from scan to scan.
    Local,
    /// `VAR_INPUT`.
    Input,
    /// `VAR_OUTPUT`.
    Output,
    /// `VAR_IN_OUT`.
    InOut,
    /// `VAR_TEMP`: set anew at each call.
    Temp,
    /// `VAR_EXTERNAL`: a global declared elsewhere.
    External,
    /// `VAR_GLOBAL`.
    Global,
}

/// `VAR ... END_VAR`.
#[derive(Debug, Clone, PartialEq)]
pub struct VarBlock {
    /// The kind of block.
    pub class: VarClass,
    /// `CONSTANT`.
    pub constant: bool,
    /// `RETAIN` or `PERSISTENT`: its variables keep their values through a warm restart.
    pub retain: bool,
    /// Its variables.
    pub vars: Vec<VarDecl>,
}

/// What a program organization unit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PouKind {
    /// `PROGRAM`.
    Program,
    /// `FUNCTION_BLOCK`.
    FunctionBlock,
    /// `FUNCTION`.
    Function,
}

/// A program, a function block or a function.
#[derive(Debug, Clone, PartialEq)]
pub struct Pou {
    /// What it is.
    pub kind: PouKind,
    /// Its name.
    pub name: String,
    /// Its name as the source spells it.
    pub label: String,
    /// A function's result type.
    pub ret: Option<TypeRef>,
    /// Its variables.
    pub blocks: Vec<VarBlock>,
    /// Its statements.
    pub body: Vec<Stmt>,
    /// Where it is declared.
    pub pos: Pos,
}

/// A declared type.
#[derive(Debug, Clone, PartialEq)]
pub enum TypeDecl {
    /// `name : STRUCT ... END_STRUCT;`
    Struct {
        /// Its name.
        name: String,
        /// Its fields.
        fields: Vec<VarDecl>,
        /// Where it is declared.
        pos: Pos,
    },
    /// `name : (A, B := 5, C);`
    Enum {
        /// Its name.
        name: String,
        /// Its values, each with the number it is given, if any.
        values: Vec<(String, Option<Expr>)>,
        /// Where it is declared.
        pos: Pos,
    },
    /// `name : type;`
    Alias {
        /// Its name.
        name: String,
        /// What it stands for.
        ty: TypeRef,
        /// Where it is declared.
        pos: Pos,
    },
}

/// `TASK name(SINGLE := Start, INTERVAL := T#20ms, PRIORITY := 1);` of a configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    /// Its name.
    pub name: String,
    /// How often it runs, in milliseconds.
    pub interval_ms: Option<i64>,
    /// Its priority, if it states one: 0 is the highest.
    pub priority: Option<i64>,
    /// The variable whose rising edge runs it.
    pub single: Option<Expr>,
}

/// `PROGRAM instance WITH task : type;` of a configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    /// The instance's name.
    pub name: String,
    /// The task that runs it.
    pub task: Option<String>,
    /// The program it is an instance of.
    pub program: String,
    /// Where it is declared.
    pub pos: Pos,
}

/// One source file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Unit {
    /// Its name, for errors.
    pub file: String,
    /// The types it declares.
    pub types: Vec<TypeDecl>,
    /// Its `VAR_GLOBAL` blocks.
    pub globals: Vec<VarBlock>,
    /// Its programs, function blocks and functions.
    pub pous: Vec<Pou>,
    /// The tasks of its configuration.
    pub tasks: Vec<Task>,
    /// The program instances of its configuration.
    pub instances: Vec<Instance>,
}

/// A one-operand operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    /// `-`
    Neg,
    /// `NOT`
    Not,
}

/// A two-operand operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    /// `+`
    Add,
    /// `-`
    Sub,
    /// `*`
    Mul,
    /// `/`
    Div,
    /// `MOD`
    Mod,
    /// `**`
    Pow,
    /// `=`
    Eq,
    /// `<>`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
    /// `AND`, `&`
    And,
    /// `OR`
    Or,
    /// `XOR`
    Xor,
}

impl BinOp {
    /// How the source writes it.
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Mod => "MOD",
            BinOp::Pow => "**",
            BinOp::Eq => "=",
            BinOp::Ne => "<>",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "AND",
            BinOp::Or => "OR",
            BinOp::Xor => "XOR",
        }
    }
}

/// An expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// A literal.
    Lit(Value, Pos),
    /// A name: a variable, a constant, an enumeration value.
    Name(String, Pos),
    /// A direct address: `%MW100`.
    Direct(Direct, Pos),
    /// `base.name`
    Member(Box<Expr>, String, Pos),
    /// `Mode#RUN`: a value of an enumeration, named with its type.
    EnumValue(String, String, Pos),
    /// `base.3`: one bit of an integer.
    Bit(Box<Expr>, u8, Pos),
    /// `base[i, j]`
    Index(Box<Expr>, Vec<Expr>, Pos),
    /// `-x`, `NOT x`
    Unary(UnOp, Box<Expr>, Pos),
    /// `a + b`
    Binary(BinOp, Box<Expr>, Box<Expr>, Pos),
    /// `callee(args)`: a function, or a function block instance.
    Call(Box<Expr>, Vec<Arg>, Pos),
}

impl Expr {
    /// Where it starts.
    pub fn pos(&self) -> Pos {
        match self {
            Expr::Lit(_, pos)
            | Expr::Name(_, pos)
            | Expr::Direct(_, pos)
            | Expr::Member(_, _, pos)
            | Expr::EnumValue(_, _, pos)
            | Expr::Bit(_, _, pos)
            | Expr::Index(_, _, pos)
            | Expr::Unary(_, _, pos)
            | Expr::Binary(_, _, _, pos)
            | Expr::Call(_, _, pos) => *pos,
        }
    }
}

/// An argument of a call: `expr`, `name := expr` or `name => variable`.
#[derive(Debug, Clone, PartialEq)]
pub struct Arg {
    /// The parameter's name, when the call gives it.
    pub name: Option<String>,
    /// `=>`: the parameter is an output.
    pub output: bool,
    /// The value, or the variable an output goes to; an output may be left unconnected.
    pub value: Option<Expr>,
    /// Where it is.
    pub pos: Pos,
}

/// A label of a `CASE` arm.
#[derive(Debug, Clone, PartialEq)]
pub enum CaseLabel {
    /// `5:`
    One(Expr),
    /// `1..5:`
    Range(Expr, Expr),
}

/// A statement.
#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    /// `place := value;`
    Assign(Expr, Expr, Pos),
    /// `callee(args);`: the expression is an [`Expr::Call`].
    Call(Expr, Pos),
    /// `IF`: the arms with their conditions, then the `ELSE` statements.
    If(Vec<(Expr, Vec<Stmt>)>, Vec<Stmt>),
    /// `CASE`: the selector, the arms with their labels, then the `ELSE` statements.
    Case(Expr, Vec<(Vec<CaseLabel>, Vec<Stmt>)>, Vec<Stmt>, Pos),
    /// `FOR var := from TO to BY by DO`.
    For {
        /// The control variable.
        var: Expr,
        /// Its first value.
        from: Expr,
        /// Its last value.
        to: Expr,
        /// The step, 1 when left out.
        by: Option<Expr>,
        /// The statements.
        body: Vec<Stmt>,
        /// Where it is.
        pos: Pos,
    },
    /// `WHILE cond DO`.
    While(Expr, Vec<Stmt>, Pos),
    /// `REPEAT ... UNTIL cond`.
    Repeat(Vec<Stmt>, Expr, Pos),
    /// `EXIT;`
    Exit(Pos),
    /// `CONTINUE;`
    Continue(Pos),
    /// `RETURN;`
    Return(Pos),
}
