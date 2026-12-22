use crate::{
    ast::{Expr, Scope},
    code::Place,
    value::{Type, Value},
};

/// A variable a name stands for.
pub(crate) struct Binding {
    pub place: Place,
    pub constant: bool,
    /// The value of a constant that can be folded into the code.
    pub value: Option<Value>,
}

/// A type that gives names to values: an enumeration, or one such as `DWORD (RED := 16#FF0000)`.
pub(super) struct Naming {
    /// Its full name.
    pub(super) full: String,
    /// The type of its variables.
    pub(super) ty: Type,
    /// The integer type its values are kept in.
    pub(super) kept: Type,
    pub(super) values: Vec<(String, Value)>,
}

impl Naming {
    pub(super) fn value(&self, name: &str) -> Option<&Value> {
        let found = self.values.iter().find(|(known, _)| known == name);
        found.map(|(_, value)| value)
    }
}

/// Where the members of a structure are on a controller.
pub(super) struct Layout {
    /// The first bit of each from its start, and how many it has.
    pub(super) members: Vec<(usize, usize)>,
    /// The bytes it takes, and those it is aligned to.
    pub(super) size: usize,
    pub(super) align: usize,
}

/// A variable `AT %I*` of the program instances, or of the global variables.
pub(super) struct OpenVar {
    pub(super) name: String,
    pub(super) area: char,
    pub(super) cell: usize,
    /// The initial value its declaration gives.
    pub(super) init: Option<Value>,
}

/// The initial value of a reference: of variable `slot` of a POU, or of a global one.
pub(super) struct LinkExpr<'u> {
    pub(super) owner: Option<usize>,
    pub(super) slot: u32,
    pub(super) expr: &'u Expr,
    pub(super) file: String,
    pub(super) scope: Scope,
    pub(super) within: Option<usize>,
}
