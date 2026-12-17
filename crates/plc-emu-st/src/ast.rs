//! The syntax tree of Structured Text, as [`crate::parse`] reads it. Names are in upper case.

use std::fmt;

use crate::{Direct, Pos, value::Value};

/// A type as a declaration writes it.
#[derive(Debug, Clone, PartialEq)]
pub enum TypeRef {
    /// A type by name: elementary (`INT`), or declared (a structure, an enumeration, a function
    /// block, a class, an interface); one of a namespace may be named in full, `PLANT.MOTOR`.
    Named(String, Pos),
    /// `STRING[80]`: a string type by name, and the characters there is room for.
    Sized(String, Box<Expr>, Pos),
    /// `INT(0..100)`: an integer type by name, and the lowest and the highest value.
    Subrange(String, Box<Expr>, Box<Expr>, Pos),
    /// `ARRAY[low..high, ...] OF type`.
    Array(Vec<(Expr, Expr)>, Box<TypeRef>),
    /// `ARRAY[*, ...] OF type`: of so many dimensions, whatever their bounds.
    Open(usize, Box<TypeRef>),
    /// `REF_TO type` and `POINTER TO type`.
    Ref(Box<TypeRef>),
    /// `REFERENCE TO type`: the variable is used as the one it refers to.
    Alias(Box<TypeRef>),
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
    /// Its name; of one that has none, `VAR AT %MW6 : INT; END_VAR`, its address.
    pub name: String,
    /// Its name as the source spells it.
    pub label: String,
    /// Its type.
    pub ty: TypeRef,
    /// Its initial value.
    pub init: Option<Init>,
    /// `AT %MW100`: where it is located.
    pub at: Option<At>,
    /// `R_EDGE` or `F_EDGE`: the block sees the edge of this input, not its value.
    pub edge: Option<Edge>,
    /// Where it is declared.
    pub pos: Pos,
}

/// The edge of an input that a block sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    /// `R_EDGE`: the rising one.
    Rising,
    /// `F_EDGE`: the falling one.
    Falling,
}

/// Where a variable is located.
#[derive(Debug, Clone, PartialEq)]
pub enum At {
    /// `AT %MW100`.
    Direct(Direct),
    /// `AT %M*`: in this area, at the address that `VAR_CONFIG` gives.
    Open(char),
    /// `AT %B2`, `AT %X3.0`: so many bits from the start of the structure it is a member of.
    Within(u32),
}

/// Who may reach a variable or a method from outside its function block or class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Access {
    /// Anyone: `PUBLIC`, or nothing said.
    #[default]
    Public,
    /// `PROTECTED`: the blocks and classes that extend it.
    Protected,
    /// `PRIVATE`: nobody.
    Private,
    /// `INTERNAL`: what is in the same namespace.
    Internal,
}

impl Access {
    /// The word of the language for it.
    pub fn word(self) -> &'static str {
        match self {
            Access::Public => "PUBLIC",
            Access::Protected => "PROTECTED",
            Access::Private => "PRIVATE",
            Access::Internal => "INTERNAL",
        }
    }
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
    /// `RETAIN` or `PERSISTENT`: its variables keep their values through a warm restart; with
    /// `NON_RETAIN` they do not. Where it says neither, they do as the instance they are in.
    pub retain: Option<bool>,
    /// `PRIVATE` and the like.
    pub access: Access,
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
    /// `CLASS`: a function block without statements of its own.
    Class,
    /// `INTERFACE`: methods without statements.
    Interface,
    /// `METHOD` of a function block, a class or an interface, or one side of a property.
    Method,
}

/// The sides of a property.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// `PROPERTY_GET`: a method that gives its value.
    Get,
    /// `PROPERTY_SET`: a method that takes its value, as an input of the property's name.
    Set,
}

impl Side {
    /// The name a property's side is found by among the methods of its block: one no program
    /// can write.
    pub fn of(self, property: &str) -> String {
        match self {
            Side::Get => format!("GET {property}"),
            Side::Set => format!("SET {property}"),
        }
    }
}

/// A name of a function block, a class or an interface, and where it stands.
pub type Named = (String, Pos);

/// What the statements of a body are written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    /// Structured Text.
    #[default]
    St,
    /// Instruction List.
    Il,
    /// A sequential function chart written as text: steps, transitions and actions.
    Chart,
}

/// Where the statements of a program, a function block, a function or a method are in its
/// source file. Each place is that of a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Source {
    /// The first one after its variables: where another `VAR` block of its own would go.
    pub head: Pos,
    /// The first one of its statements.
    pub from: Pos,
    /// The first one after them, such as `END_PROGRAM` or `METHOD`; `from` when it has none.
    pub to: Pos,
    /// What they are written in.
    pub language: Language,
}

/// The names a declaration sees besides those of its own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Scope {
    /// The namespace it is in, such as `PLANT.PUMPS`; empty outside of any.
    pub namespace: String,
    /// `USING`: the namespaces whose names it uses as its own.
    pub using: Vec<Named>,
}

impl Scope {
    /// The full names `name` may stand for, the nearest first.
    pub(crate) fn names(&self, name: &str) -> Vec<String> {
        let mut out = self.own(name);
        out.extend(self.used(name));
        out
    }

    /// Those in the namespaces around, and outside of any.
    pub(crate) fn own(&self, name: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut namespace = self.namespace.as_str();
        while !namespace.is_empty() {
            out.push(format!("{namespace}.{name}"));
            namespace = namespace.rsplit_once('.').map_or("", |(outer, _)| outer);
        }
        out.push(name.to_owned());
        out
    }

    /// Those that `USING` brings in.
    pub(crate) fn used(&self, name: &str) -> impl Iterator<Item = String> {
        { self.using.iter() }.map(move |(using, _)| format!("{using}.{name}"))
    }
}

/// A program, a function block, a function, a class, an interface or a method.
#[derive(Debug, Clone, PartialEq)]
pub struct Pou {
    /// What it is.
    pub kind: PouKind,
    /// Its name, after that of its namespace: `PLANT.MOTOR`.
    pub name: String,
    /// Its name as the source spells it.
    pub label: String,
    /// The type of the result of a function or a method, if it has one.
    pub ret: Option<TypeRef>,
    /// Its variables.
    pub blocks: Vec<VarBlock>,
    /// Its statements.
    pub body: Vec<Stmt>,
    /// Where they are in the source.
    pub source: Source,
    /// Where it is declared.
    pub pos: Pos,
    /// The names it sees.
    pub scope: Scope,
    /// `EXTENDS`: one function block or class; an interface may extend several.
    pub extends: Vec<Named>,
    /// `IMPLEMENTS`: its interfaces.
    pub implements: Vec<Named>,
    /// Its methods.
    pub methods: Vec<Pou>,
    /// `VAR_ACCESS` of a program.
    pub shared: Vec<AccessPath>,
    /// Who may call a method.
    pub access: Access,
    /// `FINAL`: nothing extends it, or overrides it.
    pub is_final: bool,
    /// `ABSTRACT`: made to be extended, or overridden.
    pub is_abstract: bool,
    /// `OVERRIDE`: the method takes the place of one of the block or class extended.
    pub is_override: bool,
    /// Which side of a property a method is, if it is one.
    pub side: Option<Side>,
}

impl Pou {
    /// What a method is found by among those of its block.
    pub fn key(&self) -> String {
        match self.side {
            Some(side) => side.of(&self.name),
            None => self.name.clone(),
        }
    }
}

/// A declared type.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeDecl {
    /// Its name, after that of its namespace.
    pub name: String,
    /// What it is.
    pub kind: TypeKind,
    /// Where it is declared.
    pub pos: Pos,
    /// The names it sees.
    pub scope: Scope,
}

/// What a declared type is.
#[derive(Debug, Clone, PartialEq)]
pub enum TypeKind {
    /// `STRUCT ... END_STRUCT`: its fields.
    Struct(Vec<VarDecl>),
    /// `STRUCT OVERLAP ... END_STRUCT`: its fields share the bytes they have in common.
    Overlap(Vec<VarDecl>),
    /// `(A, B := 5, C) UINT := B`.
    Enum {
        /// Its values, each with the number it is given, if any.
        values: Vec<(String, Option<Expr>)>,
        /// The integer type its values are kept in, if it says.
        base: Option<TypeRef>,
        /// The value a variable starts with, if it is not the first one.
        default: Option<Expr>,
    },
    /// `DWORD (RED := 16#FF0000, GREEN := 16#FF00) := GREEN`: a type with names for some of its
    /// values, and the value a variable starts with, if it is not the first one.
    Named(TypeRef, Vec<(String, Expr)>, Option<Expr>),
    /// Another name for a type, and the value its variables start with, if it says.
    Alias(TypeRef, Option<Init>),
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

/// `PROGRAM instance WITH task : type(input := x, output => y, block WITH other);` of a
/// configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    /// The instance's name.
    pub name: String,
    /// The task that runs it.
    pub task: Option<String>,
    /// The program it is an instance of.
    pub program: String,
    /// What its inputs take before each run, and its outputs go to after it.
    pub args: Vec<Arg>,
    /// The function blocks in it that a task of their own runs, with that task.
    pub blocks: Vec<(Expr, String)>,
    /// `RETAIN` or `NON_RETAIN`, if it says.
    pub retain: Option<bool>,
    /// Where it is declared.
    pub pos: Pos,
}

/// `RESOURCE name ON type ... END_RESOURCE` of a configuration: a processor, and what runs on it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Resource {
    /// Its name, as the source spells it. What a configuration has outside of its resources is
    /// one without a name.
    pub name: String,
    /// Its `VAR_GLOBAL` blocks, for its own programs alone.
    pub globals: Vec<VarBlock>,
    /// Its `VAR_EXTERNAL` blocks: what it uses of the configuration's global variables.
    pub externals: Vec<VarBlock>,
    /// Its tasks.
    pub tasks: Vec<Task>,
    /// Its program instances.
    pub instances: Vec<Instance>,
}

/// `name : path : type READ_WRITE;` of `VAR_ACCESS`, in a configuration or a program: a name for
/// a variable wherever it is.
#[derive(Debug, Clone, PartialEq)]
pub struct AccessPath {
    /// The name, as the source spells it.
    pub label: String,
    /// The way to the variable: `Res0.main.pump.speed`, `Res0.%QX0.1`.
    pub path: Expr,
    /// The type it is declared with.
    pub ty: TypeRef,
    /// `READ_WRITE`; `READ_ONLY` is the default.
    pub writable: bool,
    /// Where it is declared.
    pub pos: Pos,
}

/// `path AT %QX0.1 : type := value;` of `VAR_CONFIG`: the address or the initial value of one
/// variable of one instance.
#[derive(Debug, Clone, PartialEq)]
pub struct Setting {
    /// The way to the variable: `Res0.main.pump.speed`.
    pub path: Expr,
    /// Its address, when it is declared without one (`AT %Q*`).
    pub at: Option<Direct>,
    /// The type it is declared with, if it says.
    pub ty: Option<TypeRef>,
    /// Its initial value.
    pub init: Option<Init>,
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
    /// Its `VAR_GLOBAL` blocks, those of its configurations among them.
    pub globals: Vec<VarBlock>,
    /// Its programs, function blocks, functions, classes and interfaces.
    pub pous: Vec<Pou>,
    /// The names of its configurations: a path may begin with one.
    pub configurations: Vec<String>,
    /// The resources of its configurations.
    pub resources: Vec<Resource>,
    /// `VAR_ACCESS` of its configuration.
    pub access: Vec<AccessPath>,
    /// `VAR_CONFIG` of its configuration.
    pub settings: Vec<Setting>,
    /// What it declares `INTERNAL`, by full names: namespaces, types, functions, function blocks,
    /// classes and interfaces. They are for the namespace around them alone.
    pub internal: Vec<String>,
    /// The conditions of its `ASSERT`s as the source writes them, by where each `ASSERT` is.
    pub asserts: Vec<(Pos, String)>,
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
    /// `WORD#16#FF`: a literal of a type.
    Typed(String, Value, Pos),
    /// A name: a variable, a constant, an enumeration value.
    Name(String, Pos),
    /// A direct address: `%MW100`.
    Direct(Direct, Pos),
    /// `base.name`
    Member(Box<Expr>, String, Pos),
    /// `Mode#RUN`: a value of an enumeration, named with its type.
    EnumValue(String, String, Pos),
    /// `base.3`, `base.%X3`, `base.%B1`: a part of an integer, so many bits wide, the first such
    /// part being 0.
    Part(Box<Expr>, u8, u8, Pos),
    /// `base[i, j]`: an element of an array, or a character of a string.
    Index(Box<Expr>, Vec<Expr>, Pos),
    /// `base^`: what a reference refers to.
    Deref(Box<Expr>, Pos),
    /// `-x`, `NOT x`
    Unary(UnOp, Box<Expr>, Pos),
    /// `a + b`
    Binary(BinOp, Box<Expr>, Box<Expr>, Pos),
    /// `callee(args)`: a function, a function block instance or a method.
    Call(Box<Expr>, Vec<Arg>, Pos),
}

impl Expr {
    /// Where it starts.
    pub fn pos(&self) -> Pos {
        match self {
            Expr::Lit(_, pos)
            | Expr::Typed(_, _, pos)
            | Expr::Name(_, pos)
            | Expr::Direct(_, pos)
            | Expr::Member(_, _, pos)
            | Expr::EnumValue(_, _, pos)
            | Expr::Part(_, _, _, pos)
            | Expr::Index(_, _, pos)
            | Expr::Deref(_, pos)
            | Expr::Unary(_, _, pos)
            | Expr::Binary(_, _, _, pos)
            | Expr::Call(_, _, pos) => *pos,
        }
    }
}

impl Expr {
    /// The expression in Structured Text, with brackets round what is inside: the parser reads
    /// it back to the same expression. `name` spells each name, given its place, or that of the
    /// dot or the `NOT` before it.
    pub(crate) fn text(&self, name: &dyn Fn(&str, Pos) -> String) -> String {
        let inner = |expr: &Expr| match expr {
            Expr::Binary(..) | Expr::Unary(..) => format!("({})", expr.text(name)),
            _ => expr.text(name),
        };
        let list = |exprs: &[Expr]| {
            let texts: Vec<String> = exprs.iter().map(|expr| expr.text(name)).collect();
            texts.join(", ")
        };
        match self {
            Expr::Lit(value, _) => literal(value),
            Expr::Typed(ty, value, pos) => format!("{}#{}", name(ty, *pos), literal(value)),
            Expr::Name(word, pos) => name(word, *pos),
            Expr::Direct(direct, _) => direct.to_string(),
            Expr::EnumValue(ty, value, pos) => {
                format!("{}#{}", name(ty, *pos), name(value, *pos))
            }
            Expr::Member(base, member, pos) => format!("{}.{}", inner(base), name(member, *pos)),
            Expr::Part(base, width, index, _) => {
                let size = match width {
                    1 => 'X',
                    8 => 'B',
                    16 => 'W',
                    _ => 'D',
                };
                format!("{}.%{size}{index}", inner(base))
            }
            Expr::Index(base, indices, _) => format!("{}[{}]", inner(base), list(indices)),
            Expr::Deref(base, _) => format!("{}^", inner(base)),
            Expr::Unary(UnOp::Neg, operand, _) => format!("-{}", inner(operand)),
            Expr::Unary(UnOp::Not, operand, _) => format!("NOT {}", inner(operand)),
            Expr::Binary(op, left, right, _) => {
                format!("{} {} {}", inner(left), op.symbol(), inner(right))
            }
            Expr::Call(callee, args, _) => {
                let args: Vec<String> = { args.iter() }
                    .map(|arg| {
                        let value = arg.value.as_ref().map(|value| value.text(name));
                        let value = value.unwrap_or_default();
                        match &arg.name {
                            None => value,
                            Some(parameter) if arg.output => {
                                let not = if arg.negated { "NOT " } else { "" };
                                format!("{not}{} => {value}", name(parameter, arg.pos))
                            }
                            Some(parameter) => format!("{} := {value}", name(parameter, arg.pos)),
                        }
                    })
                    .collect();
                format!("{}({})", callee.text(name), args.join(", "))
            }
        }
    }
}

/// A literal in Structured Text: a real number with its point, a text in its quotes.
fn literal(value: &Value) -> String {
    match value {
        Value::Real(x) => format!("{x:?}"),
        Value::Str(text) => {
            let mut out = String::from("'");
            for c in text.chars() {
                match c {
                    '$' | '\'' => out.extend(['$', c]),
                    '\n' => out.push_str("$N"),
                    c if c.is_control() => out.push_str(&format!("${{{:X}}}", u32::from(c))),
                    c => out.push(c),
                }
            }
            out + "'"
        }
        value => value.to_string(),
    }
}

/// The expression as the source would write it, with brackets round what is inside: what a
/// failed `ASSERT` reports.
impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text(&|name, _| name.to_owned()))
    }
}

/// An argument of a call: `expr`, `name := expr`, `name => variable` or `NOT name => variable`.
#[derive(Debug, Clone, PartialEq)]
pub struct Arg {
    /// The parameter's name, when the call gives it.
    pub name: Option<String>,
    /// `=>`: the parameter is an output.
    pub output: bool,
    /// `NOT name => variable`: the variable takes the opposite of the output.
    pub negated: bool,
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
    /// `reference REF= variable;`
    Refer(Expr, Expr, Pos),
    /// `reference ?= other;`: `NULL` when what the other refers to is of another type.
    Attempt(Expr, Expr, Pos),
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
