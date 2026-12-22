//! The visitor of the syntax tree.
//!
//! What goes through the statements and the expressions of a body is a [`Visitor`], with a method
//! for each kind of them: the compiler is one, the writer of Instruction List another.
//! [`Visitor::visit_stmt`] and [`Visitor::visit_expr`] call the method for what is there, and that
//! method visits what is inside, in the order it needs: the condition of a `WHILE` before its
//! statements, that of a `REPEAT` after them.
//!
//! One's own converts a program to any other language: it takes the tree that [`crate::parse`]
//! gives, the body of each [`crate::ast::Pou`], and `tests/visitor.rs` has one that writes C. A
//! body in Instruction List is the same tree. The declarations are fields of the tree to read as
//! they are, and no visitor goes through them.

mod visitor_internal;

pub use visitor_internal::*;
