use crate::{
    ast::VarClass::{self},
    value::Type,
};

/// A variable of a standard function block.
#[derive(Debug)]
pub struct Field {
    /// Its name.
    pub name: &'static str,
    /// Its type.
    pub ty: Type,
    /// Input, output, or the block's own.
    pub class: VarClass,
}
