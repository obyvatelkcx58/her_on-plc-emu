use crate::{
    Direct, Pos,
    ast::{Expr, Scope},
};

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
