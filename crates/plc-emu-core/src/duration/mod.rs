//! Durations as the configuration writes them: `"0.08us"`, `"500ms"`, `"2s"`, `"15m"`, `"1h"`,
//! `"1d"`, or a plain number of seconds.

mod duration_internal;

pub use duration_internal::*;
