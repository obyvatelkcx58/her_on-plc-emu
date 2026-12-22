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
pub fn memlock_limit() -> io::Result<Option<libc::rlim_t>> {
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
