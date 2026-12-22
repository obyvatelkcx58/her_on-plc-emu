//! The writer of a body in Instruction List.
//!
//! It is a [`Visitor`] of the tree of the body, and gives its lines and the variables they need.
//! [`crate::to_il`] puts them in the file; what each statement becomes is described there.
//!
//! [`Visitor`]: crate::visitor::Visitor

mod aliases;
mod enums;
mod expressions;
mod il_writer_internal;
mod models;
mod names;
mod statements;
mod tree;
mod visit;

use aliases::*;
use enums::*;
pub use il_writer_internal::*;
pub use models::*;
use tree::*;
