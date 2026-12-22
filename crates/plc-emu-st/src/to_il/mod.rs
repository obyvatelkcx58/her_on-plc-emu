//! Structured Text to Instruction List.
//!
//! [`convert`] reads a file as any program is read, into tokens and then into a tree. A visitor
//! goes through the tree of each body in Structured Text, a program's, a function block's, a
//! function's or a method's, and writes the instructions that do the same, which take the place
//! of the body. Declarations, charts and bodies in IL already stay as they are written.
//!
//! ```
//! let st = "PROGRAM Motor\nVAR start, stop, running : BOOL; END_VAR\n\
//!           running := (start OR running) AND NOT stop;\nEND_PROGRAM\n";
//! let converted = plc_emu_st::to_il::convert(st, "motor.st").unwrap();
//! assert_eq!(
//!     converted.il,
//!     "PROGRAM Motor\nVAR start, stop, running : BOOL; END_VAR\n\
//!      LD     start\nOR     running\nANDN   stop\nST     running\nEND_PROGRAM\n"
//! );
//! ```
//!
//! An expression is worked out in the current result, with parentheses where its order needs
//! them. `IF`, `CASE` and the loops become jumps to labels, `EXIT` and `CONTINUE` too; a `FOR`
//! keeps its end and its step in variables of its own, unless they are constants, and is over at
//! the last value of its counter's type, where one more step would wrap around. A function block is
//! called with `CAL`, or by its input (`CU counter`); a function or a method with its operands, or
//! with named parameters, one a line, when one of them has to be worked out first.
//!
//! The IL does what the body did, and is no copy of its text: the comments inside the body are
//! left out, and its literals are written anew, `16#FF` as `255`.
//!
//! What IL has no instruction for stays Structured Text, with a warning: a body with `REF=` as it
//! is, and a part of what a call gives (`f(x).y`) as the operand of an `LD`, which the emulator
//! reads and other tools may not. So does a body whose IL would not read back, or would not build
//! where the Structured Text does.

#[cfg(test)]
mod tests;
mod to_il_internal;

pub use to_il_internal::*;
