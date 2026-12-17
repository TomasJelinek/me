//! `enter` in a session whose inherited hard limits are below the requested ones.
#![cfg(target_os = "linux")]

use midnight_worker_sdk::{CpuBudget, ResourcePolicy, enter, write_policy};
use std::{os::unix::process::CommandExt, process::Command};

const CHILD: &str = "MIDNIGHT_WORKER_SDK_LIMITS_CHILD";
const TEST: &str = "lower_inherited_hard_limits_still_enter_the_sandbox";

#[test]
fn lower_inherited_hard_limits_still_enter_the_sandbox() {
    if std::env::var_os(CHILD).is_some() {
        // A real worker: the host asks for more memory and CPU time than this session's
        // hard limits allow, which an unprivileged process cannot raise.
        let mut input = Vec::new();
        write_policy(
            &mut input,
            ResourcePolicy {
                memory_bytes: 1024 * 1024 * 1024,
                cpu: CpuBudget::Seconds(60),
            },
        )
        .unwrap();
        let mut ready = Vec::new();
        let code = match enter(&mut input.as_slice(), &mut ready) {
            Ok(()) if ready == b"MWR2" => 0,
            Ok(()) => 3,
            Err(_) => 4,
        };
        // SAFETY: ends this child at once; the sandbox now denies what the harness does next.
        unsafe { libc::_exit(code) };
    }
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", TEST, "--test-threads=1", "--nocapture"])
        .env(CHILD, "1");
    // SAFETY: setrlimit is async-signal-safe and only lowers limits of the new child.
    unsafe {
        command.pre_exec(|| {
            for (resource, value) in [(libc::RLIMIT_AS, 768 * 1024 * 1024), (libc::RLIMIT_CPU, 30)]
            {
                let limit = libc::rlimit {
                    rlim_cur: value,
                    rlim_max: value,
                };
                if libc::setrlimit(resource, &limit) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let output = command.output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
