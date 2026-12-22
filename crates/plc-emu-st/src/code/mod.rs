//! What programs are compiled into: their variables in cells of one memory, and statements that
//! know the cells they work on.
//!
//! An elementary value takes a cell, and so does a reference. The elements of an array, the
//! members of a structure and the variables of a function block follow one another, at the same
//! offsets in every instance; a block that extends another begins with the variables of that one.
//! The global variables come first, the programs after them, and the functions and methods that
//! are running at the end, each with the variables of its call.

mod code_internal;
mod ir;
mod places;

pub(super) use code_internal::*;
pub(super) use ir::*;
pub(super) use places::*;
