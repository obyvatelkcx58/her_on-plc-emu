use std::io;

use crate::sys;

/// Runs the calling thread on `cpu` alone, one of the CPUs the process may run on.
pub fn pin(cpu: usize) -> io::Result<()> {
    sys::pin(cpu).map_err(|error| match error.raw_os_error() {
        Some(libc::EINVAL) => io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "CPU {cpu} is not one the process may run on: see taskset -p, or docker run --cpuset-cpus"
            ),
        ),
        _ => error,
    })
}

/// Gives the calling thread the real-time policy `SCHED_FIFO` at `priority`, 1 to 99: it runs
/// before every thread of the ordinary policy, as soon as it wakes, until it sleeps again.
pub fn fifo(priority: u8) -> io::Result<()> {
    if !(1..=99).contains(&priority) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("a real-time priority is 1 to 99, not {priority}"),
        ));
    }
    sys::fifo(priority).map_err(|error| match error.raw_os_error() {
        Some(libc::EPERM) => io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "the process may not take the real-time priority {priority}: give it CAP_SYS_NICE, or a limit of real-time priority as high (ulimit -r 99, docker run --ulimit rtprio=99)"
            ),
        ),
        _ => error,
    })
}

/// Keeps the process's memory in RAM, what it has and what it takes later, so that no page of
/// it waits on the disk. With a limit of locked memory the process would stop once it outgrew
/// the limit: this asks for no limit (`ulimit -l unlimited`, `docker run --ulimit memlock=-1`) or
/// `CAP_IPC_LOCK`.
pub fn lock_memory() -> io::Result<()> {
    if let Some(limit) = sys::memlock_limit()?
        && !may_lock_without_limit()
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "the process may lock {} KiB of memory, and would stop once it needed more: give it no limit (ulimit -l unlimited, docker run --ulimit memlock=-1) or CAP_IPC_LOCK",
                limit / 1024
            ),
        ));
    }
    sys::lock_memory()
}

/// Whether the process has `CAP_IPC_LOCK`, which lifts the limit of locked memory.
fn may_lock_without_limit() -> bool {
    const CAP_IPC_LOCK: u32 = 14;
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            let line = status.lines().find(|l| l.starts_with("CapEff:"))?;
            u64::from_str_radix(line.trim_start_matches("CapEff:").trim(), 16).ok()
        })
        .is_some_and(|effective| effective & (1 << CAP_IPC_LOCK) != 0)
}
