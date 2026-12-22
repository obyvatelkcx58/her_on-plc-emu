//! Instruction List (IL) to Structured Text.
//!
//! IL works on one value, the current result: `LD` sets it, `AND`, `ADD` or `GT` work on it,
//! `ST` stores it. Here it is an expression that grows until an instruction stores it, calls or
//! jumps on it:
//!
//! ```
//! use plc_emu_st::il::Exit;
//!
//! let il = "LD Start\nOR Running\nANDN Stop\nST Running";
//! let body = plc_emu_st::il::to_st(il, "motor.il", "", Exit::Program, &|_| None).unwrap();
//! assert_eq!(body.text(), "Running := (Start OR Running) AND NOT Stop;");
//! ```
//!
//! What it takes: the operators of the standard with their modifiers `N`, `C` and `(`, `ST?`
//! among them; function blocks called with `CAL` or by an input (`CU Counter`); functions and
//! methods (`Pump.Start 5`) called with operands or with named parameters; labels, jumps forwards
//! and backwards, and returns. Every instruction has a line of its own.
//!
//! A result that is used again after it was stored is kept in a hidden variable of its type,
//! `_il_int`: what it was computed from, or the place it was stored in, may have changed. One
//! whose type is not known here, for it comes from a register map, cannot be kept: to use it
//! after a call or at a label is an error, which says to store it in a variable first.
//!
//! Jumps become a hidden number, `_il_at`, as [`crate::jumps`] says.

mod aliases;
mod enums;
mod flow;
mod il_internal;
mod kinds;
mod models;
mod reader;
#[cfg(test)]
mod tests;
mod writer;

use aliases::*;
pub use enums::*;
use flow::*;
pub use il_internal::*;
use kinds::*;
pub use models::*;
use reader::*;
use writer::*;
