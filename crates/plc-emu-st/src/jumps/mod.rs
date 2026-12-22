//! Jumps in Structured Text, which has none: what IL and ladder diagrams are converted with.
//!
//! The statements are cut into parts: one begins at every label, and one after every jump. A
//! hidden number says which part runs next. A part that a jump can skip runs only when its turn
//! has come; a jump backwards goes round a `WHILE`.

mod jumps_internal;

pub use jumps_internal::*;
