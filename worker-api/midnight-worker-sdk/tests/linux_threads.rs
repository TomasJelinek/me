//! `enter_allowing_threads` admits threads of the worker's own process and still refuses a new
//! process; `enter` refuses both.
#![cfg(target_os = "linux")]

use midnight_worker_sdk::{CpuBudget, ResourcePolicy, enter, enter_allowing_threads, write_policy};
use std::process::Command;

const CHILD: &str = "MIDNIGHT_WORKER_SDK_THREADS_CHILD";

/// Exit codes of the child: 0 as expected, others name what went wrong.
fn child(allow_threads: bool) -> i32 {
    let mut input = Vec::new();
    write_policy(
        &mut input,
        ResourcePolicy {
            memory_bytes: 512 * 1024 * 1024,
            cpu: CpuBudget::NoAdditionalLimit,
        },
    )
    .unwrap();
    let mut ready = Vec::new();
    let entered = if allow_threads {
        enter_allowing_threads(&mut input.as_slice(), &mut ready)
    } else {
        enter(&mut input.as_slice(), &mut ready)
    };
    if entered.is_err() || ready != b"MWR2" {
        return 2;
    }
    // Several threads that compute and hand their results back.
    let spawned: Vec<_> = (0..4u64)
        .map(|index| std::thread::Builder::new().spawn(move || index * index))
        .collect();
    let started = spawned.iter().all(Result::is_ok);
    if started != allow_threads {
        return 3;
    }
    if allow_threads {
        let sum: u64 = spawned
            .into_iter()
            .map(|thread| thread.unwrap().join().unwrap())
            .sum();
        if sum != 14 {
            return 4;
        }
    }
    // SAFETY: fork has no preconditions here; a child that did start exits at once.
    let process = unsafe { libc::fork() };
    if process == 0 {
        // SAFETY: ends the unexpected child without running the harness.
        unsafe { libc::_exit(0) };
    }
    if process != -1 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EPERM) {
        return 5;
    }
    0
}

fn run(test: &str, mode: &str) {
    if let Some(value) = std::env::var_os(CHILD) {
        let code = child(value == "threads");
        // SAFETY: ends this child at once; the sandbox now denies what the harness does next.
        unsafe { libc::_exit(code) };
    }
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--test-threads=1", "--nocapture"])
        .env(CHILD, mode)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_worker_allowing_threads_starts_them_but_no_process() {
    run(
        "a_worker_allowing_threads_starts_them_but_no_process",
        "threads",
    );
}

#[test]
fn a_worker_without_threads_starts_neither_threads_nor_a_process() {
    run(
        "a_worker_without_threads_starts_neither_threads_nor_a_process",
        "single",
    );
}
