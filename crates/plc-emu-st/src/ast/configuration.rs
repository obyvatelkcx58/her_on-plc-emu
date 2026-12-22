use crate::{
    Direct, Pos,
    ast::{Arg, Expr, Init, TypeRef, VarBlock},
};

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
