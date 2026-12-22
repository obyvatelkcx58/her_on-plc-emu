use std::io;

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
