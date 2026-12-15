//! Real-time settings for the thread that scans, on Linux: a CPU of its own ([`pin`]), the
//! real-time policy `SCHED_FIFO` ([`fifo`]) and the process's memory kept in RAM
//! ([`lock_memory`]). The only crate of the emulator with unsafe code: the calls to the C library
//! that make them. On other systems each setting says it is not supported.
//!
//! None of them makes a kernel that is not a real-time one deterministic: they make a scan start
//! within tens of microseconds of its moment while the host is idle, and keep it near there while
//! the host is busy. What is left to the kernel, its own threads and interrupts, is not theirs to
//! settle.

use std::io;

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

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
mod sys {
    use std::io;

    pub fn pin(cpu: usize) -> io::Result<()> {
        // SAFETY: cpu_set_t is an array of integers, for which all zeros is a valid value: the
        // empty set.
        let mut set: libc::cpu_set_t = unsafe { std::mem::zeroed() };
        if cpu >= 8 * size_of::<libc::cpu_set_t>() {
            return Err(io::Error::from_raw_os_error(libc::EINVAL));
        }
        // SAFETY: cpu is within the set, as checked above.
        unsafe { libc::CPU_SET(cpu, &mut set) };
        // SAFETY: 0 names the calling thread; the set is valid and outlives the call, which
        // only reads it.
        let done = unsafe { libc::sched_setaffinity(0, size_of::<libc::cpu_set_t>(), &set) };
        if done == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub fn fifo(priority: u8) -> io::Result<()> {
        // SAFETY: sched_param is integers (and, with musl, time spans of integers), for which
        // all zeros is a valid value.
        let mut param: libc::sched_param = unsafe { std::mem::zeroed() };
        param.sched_priority = libc::c_int::from(priority);
        // The thread's own policy, not the process's: musl's sched_setscheduler does nothing,
        // and the thread is the one that must run first.
        // SAFETY: pthread_self names the calling thread, alive for the call; the parameter is
        // valid and outlives the call, which only reads it.
        let error =
            unsafe { libc::pthread_setschedparam(libc::pthread_self(), libc::SCHED_FIFO, &param) };
        if error == 0 {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(error))
        }
    }

    /// The limit of locked memory, in bytes; nothing when there is none.
    pub fn memlock_limit() -> io::Result<Option<u64>> {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: the limit is valid and outlives the call, which writes it.
        if unsafe { libc::getrlimit(libc::RLIMIT_MEMLOCK, &mut limit) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((limit.rlim_cur != libc::RLIM_INFINITY).then_some(limit.rlim_cur))
    }

    pub fn lock_memory() -> io::Result<()> {
        // SAFETY: mlockall takes flags alone and changes no memory, only where it is kept.
        if unsafe { libc::mlockall(libc::MCL_CURRENT | libc::MCL_FUTURE) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod sys {
    use std::io;

    fn unsupported() -> io::Error {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "real-time settings are made on Linux only",
        )
    }

    pub fn pin(_: usize) -> io::Result<()> {
        Err(unsupported())
    }

    pub fn fifo(_: u8) -> io::Result<()> {
        Err(unsupported())
    }

    pub fn memlock_limit() -> io::Result<Option<u64>> {
        Err(unsupported())
    }

    pub fn lock_memory() -> io::Result<()> {
        Err(unsupported())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// The CPUs the calling thread may run on, from the kernel.
    fn allowed() -> Vec<usize> {
        let status = std::fs::read_to_string("/proc/thread-self/status").unwrap();
        let line = status
            .lines()
            .find(|l| l.starts_with("Cpus_allowed_list:"))
            .unwrap();
        let mut cpus = Vec::new();
        for part in line
            .trim_start_matches("Cpus_allowed_list:")
            .trim()
            .split(',')
        {
            let (first, last) = part.split_once('-').unwrap_or((part, part));
            cpus.extend(first.parse::<usize>().unwrap()..=last.parse::<usize>().unwrap());
        }
        cpus
    }

    #[test]
    fn a_thread_is_pinned_to_a_cpu_it_may_run_on() {
        let cpu = *allowed().last().unwrap();
        let mine = std::thread::spawn(move || {
            pin(cpu).unwrap();
            allowed()
        })
        .join()
        .unwrap();
        assert_eq!(mine, vec![cpu]);
        let error = pin(100_000).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(error.to_string().contains("CPU 100000"), "{error}");
    }

    #[test]
    fn a_priority_out_of_range_is_refused() {
        for priority in [0, 100] {
            let error = fifo(priority).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{error}");
        }
    }
}
