//! Real-time settings for the thread that scans, on Linux: a CPU of its own ([`pin`]), the
//! real-time policy `SCHED_FIFO` ([`fifo`]) and the process's memory kept in RAM
//! ([`lock_memory`]). The calls to the C library that make them are unsafe code. On other systems
//! each setting says it is not supported.
//!
//! None of them makes a kernel that is not a real-time one deterministic: they make a scan start
//! within tens of microseconds of its moment while the host is idle, and keep it near there while
//! the host is busy. What is left to the kernel, its own threads and interrupts, is not theirs to
//! settle.

mod settings;
mod sys;
#[cfg(all(test, target_os = "linux"))]
mod tests;

pub use settings::*;
