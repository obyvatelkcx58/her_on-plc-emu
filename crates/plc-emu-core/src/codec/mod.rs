//! Register words to numbers and back.
//!
//! Written on its own, from the Modbus conventions, and not shared with any client: an emulator
//! that used its client's codec would agree with the client's mistakes.

mod codec_internal;
mod enums;
#[cfg(test)]
mod tests;

pub use codec_internal::*;
pub use enums::*;
