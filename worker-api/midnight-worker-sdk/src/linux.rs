use crate::{CpuBudget, ResourcePolicy, Threads};
use std::io;

/// Set both limits of `resource` to `value`, or to the inherited hard limit when that is
/// lower: an unprivileged process cannot raise a hard limit, and the lower one is stricter.
fn limit(resource: libc::__rlimit_resource_t, value: u64) -> io::Result<()> {
    let mut inherited = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: writes one exact-sized rlimit owned by this frame.
    if unsafe { libc::getrlimit(resource, &mut inherited) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let value = clamped(value, inherited.rlim_max);
    let limit = libc::rlimit {
        rlim_cur: value,
        rlim_max: value,
    };
    // SAFETY: valid exact-sized limits, applied to this worker only before parsing any content.
    if unsafe { libc::setrlimit(resource, &limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The limit to set: `value`, never above the inherited hard limit (RLIM_INFINITY is u64::MAX).
fn clamped(value: u64, hard: libc::rlim_t) -> u64 {
    value.min(hard)
}

pub(super) fn restrict(limits: ResourcePolicy, threads: Threads) -> io::Result<()> {
    limit(libc::RLIMIT_AS, limits.memory_bytes)?;
    if let CpuBudget::Seconds(seconds) = limits.cpu {
        limit(libc::RLIMIT_CPU, u64::from(seconds))?;
    }
    limit(libc::RLIMIT_CORE, 0)?;
    limit(libc::RLIMIT_FSIZE, 0)?;
    limit(libc::RLIMIT_NOFILE, 3)?;
    // Drop every accidental inherited descriptor beyond the broker pipes, before denying opens.
    // SAFETY: close_range affects only this process's descriptor table, keeping stdin/out/err.
    if unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut filters = program(threads);
    let program = libc::sock_fprog {
        len: filters.len() as u16,
        filter: filters.as_mut_ptr(),
    };
    // SAFETY: prctl takes plain integer arguments and changes only this process.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the BPF program is bounded and lives through the synchronous copy into the kernel.
    // no_new_privs makes the restriction irreversible. TSYNC prevents an unfiltered sibling.
    let result = unsafe {
        libc::syscall(
            libc::SYS_seccomp,
            libc::SECCOMP_SET_MODE_FILTER,
            libc::SECCOMP_FILTER_FLAG_TSYNC,
            &program as *const libc::sock_fprog,
        )
    };
    seccomp_result(result)
}

/// `clone` flags a thread of this process never needs: the exit signal (a thread has none),
/// pidfd, ptrace, vfork, parent, untraced, I/O context and every namespace.
const NOT_A_THREAD: u32 = 0xff
    | libc::CLONE_PIDFD as u32
    | libc::CLONE_PTRACE as u32
    | libc::CLONE_VFORK as u32
    | libc::CLONE_PARENT as u32
    | libc::CLONE_NEWNS as u32
    | libc::CLONE_UNTRACED as u32
    | libc::CLONE_NEWCGROUP as u32
    | libc::CLONE_NEWUTS as u32
    | libc::CLONE_NEWIPC as u32
    | libc::CLONE_NEWUSER as u32
    | libc::CLONE_NEWPID as u32
    | libc::CLONE_NEWNET as u32
    | libc::CLONE_IO as u32;

/// The seccomp program: the architecture check, then, when `threads` allows them, `clone`
/// for a thread of this process only and `clone3` refused with ENOSYS (its flags are behind
/// a pointer the filter cannot read; the C library then falls back to `clone`), then the
/// allowlist; everything else fails with EPERM.
fn program(threads: Threads) -> Vec<libc::sock_filter> {
    // By default one decoder thread per worker; host process concurrency supplies bounded CPU
    // parallelism. No open/socket/connect/exec/io_uring/ptrace/pidfd/process_vm syscalls are
    // permitted, nor clone for anything but a thread of this process when threads are allowed.
    let mut allowed = vec![
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_close,
        libc::SYS_fstat,
        libc::SYS_lseek,
        libc::SYS_brk,
        libc::SYS_mmap,
        libc::SYS_mprotect,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_madvise,
        libc::SYS_futex,
        libc::SYS_clock_gettime,
        libc::SYS_clock_nanosleep,
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_sigaltstack,
        libc::SYS_exit,
        libc::SYS_exit_group,
        libc::SYS_getpid,
        libc::SYS_gettid,
        libc::SYS_getrandom,
        libc::SYS_sched_yield,
        libc::SYS_sched_getaffinity,
        libc::SYS_getcpu,
        libc::SYS_restart_syscall,
    ];
    if threads == Threads::Allowed {
        // Each new thread registers its restartable sequence and robust futex list; the C
        // library aborts a thread whose rseq registration fails when the first thread had one.
        allowed.extend([libc::SYS_rseq, libc::SYS_set_robust_list]);
    }
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000003e;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc00000b7;
    const LOAD: u16 = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
    const EQUAL: u16 = (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16;
    const ANY: u16 = (libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K) as u16;
    const RETURN: u16 = (libc::BPF_RET | libc::BPF_K) as u16;
    // seccomp_data: nr at 0, arch at 4, the first argument's low and high words at 16 and 20
    // (both supported architectures are little-endian).
    const FLAGS_LOW: u32 = 16;
    const FLAGS_HIGH: u32 = 20;
    let instruction = |code, jt, jf, k| libc::sock_filter { code, jt, jf, k };
    let deny = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
    let mut filters = vec![
        instruction(LOAD, 0, 0, 4), // seccomp_data.arch
        instruction(EQUAL, 1, 0, ARCH),
        instruction(RETURN, 0, 0, libc::SECCOMP_RET_KILL_PROCESS),
        instruction(LOAD, 0, 0, 0), // seccomp_data.nr
    ];
    if threads == Threads::Allowed {
        filters.extend([
            // Not clone: skip to the clone3 check.
            instruction(EQUAL, 0, 7, libc::SYS_clone as u32),
            instruction(LOAD, 0, 0, FLAGS_HIGH),
            instruction(EQUAL, 0, 4, 0),
            instruction(LOAD, 0, 0, FLAGS_LOW),
            instruction(ANY, 0, 2, libc::CLONE_THREAD as u32),
            instruction(ANY, 1, 0, NOT_A_THREAD),
            instruction(RETURN, 0, 0, libc::SECCOMP_RET_ALLOW),
            instruction(RETURN, 0, 0, deny),
            // The accumulator still holds the call number here.
            instruction(EQUAL, 0, 1, libc::SYS_clone3 as u32),
            instruction(RETURN, 0, 0, libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32),
        ]);
    }
    for syscall in allowed {
        filters.push(instruction(EQUAL, 0, 1, syscall as u32));
        filters.push(instruction(RETURN, 0, 0, libc::SECCOMP_RET_ALLOW));
    }
    filters.push(instruction(RETURN, 0, 0, deny));
    filters
}

/// With TSYNC, seccomp returns -1 with errno on failure, and the ID of a thread it could
/// not synchronize (a positive value, errno unchanged) when another thread already has an
/// incompatible filter. Either way no filter was installed.
fn seccomp_result(result: libc::c_long) -> io::Result<()> {
    match result {
        0 => Ok(()),
        thread if thread > 0 => Err(io::Error::other(format!(
            "seccomp could not synchronize the filter to thread {thread}"
        ))),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lower_inherited_hard_limit_is_kept() {
        assert_eq!(clamped(1 << 30, libc::RLIM_INFINITY), 1 << 30);
        assert_eq!(clamped(1 << 30, 512 << 20), 512 << 20);
        assert_eq!(clamped(60, 30), 30);
        assert_eq!(clamped(0, 0), 0);
    }

    /// Run `program` over one call as the kernel would: load words of seccomp_data, compare,
    /// test bits, return.
    fn verdict(program: &[libc::sock_filter], nr: libc::c_long, flags: u64) -> u32 {
        #[cfg(target_arch = "x86_64")]
        const ARCH: u32 = 0xc000003e;
        #[cfg(target_arch = "aarch64")]
        const ARCH: u32 = 0xc00000b7;
        let word = |offset: u32| match offset {
            0 => nr as u32,
            4 => ARCH,
            16 => flags as u32,
            20 => (flags >> 32) as u32,
            other => panic!("unexpected load at {other}"),
        };
        let (mut pc, mut accumulator) = (0usize, 0u32);
        loop {
            let step = program[pc];
            let class = u32::from(step.code) & 0x07;
            let operation = u32::from(step.code) & 0xf0;
            match class {
                libc::BPF_LD => {
                    accumulator = word(step.k);
                    pc += 1;
                }
                libc::BPF_RET => return step.k,
                libc::BPF_JMP => {
                    let taken = match operation {
                        libc::BPF_JEQ => accumulator == step.k,
                        libc::BPF_JSET => accumulator & step.k != 0,
                        other => panic!("unexpected jump {other:#x}"),
                    };
                    pc += 1 + usize::from(if taken { step.jt } else { step.jf });
                }
                other => panic!("unexpected class {other:#x}"),
            }
        }
    }

    /// The flags the C library passes to `clone` for a new thread.
    const THREAD: u64 = (libc::CLONE_VM
        | libc::CLONE_FS
        | libc::CLONE_FILES
        | libc::CLONE_SIGHAND
        | libc::CLONE_THREAD
        | libc::CLONE_SYSVSEM
        | libc::CLONE_SETTLS
        | libc::CLONE_PARENT_SETTID
        | libc::CLONE_CHILD_CLEARTID) as u64;

    #[test]
    fn threads_are_admitted_only_when_allowed_and_a_new_process_never_is() {
        let allow = libc::SECCOMP_RET_ALLOW;
        let deny = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
        let no_clone3 = libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32;
        let fork = libc::SIGCHLD as u64;
        let vfork = (libc::CLONE_VM | libc::CLONE_VFORK) as u64 | fork;
        let threads = program(Threads::Allowed);
        let single = program(Threads::Denied);
        assert_eq!(verdict(&threads, libc::SYS_clone, THREAD), allow);
        assert_eq!(verdict(&single, libc::SYS_clone, THREAD), deny);
        for flags in [
            fork,
            vfork,
            THREAD | libc::SIGCHLD as u64,
            THREAD | libc::CLONE_NEWUSER as u64,
            THREAD | libc::CLONE_NEWPID as u64,
            THREAD | libc::CLONE_PIDFD as u64,
            THREAD | libc::CLONE_PTRACE as u64,
            THREAD | 1 << 32,
            (libc::CLONE_VM | libc::CLONE_SIGHAND) as u64,
        ] {
            assert_eq!(
                verdict(&threads, libc::SYS_clone, flags),
                deny,
                "{flags:#x}"
            );
            assert_eq!(verdict(&single, libc::SYS_clone, flags), deny, "{flags:#x}");
        }
        assert_eq!(verdict(&threads, libc::SYS_clone3, 0), no_clone3);
        assert_eq!(verdict(&single, libc::SYS_clone3, 0), deny);
        for call in [libc::SYS_rseq, libc::SYS_set_robust_list] {
            assert_eq!(verdict(&threads, call, 0), allow);
            assert_eq!(verdict(&single, call, 0), deny);
        }
        // The rest of the allowlist and its refusals are the same either way.
        for (call, expected) in [
            (libc::SYS_read, allow),
            (libc::SYS_futex, allow),
            (libc::SYS_openat, deny),
            (libc::SYS_socket, deny),
            (libc::SYS_execve, deny),
            (libc::SYS_unshare, deny),
        ] {
            assert_eq!(verdict(&threads, call, 0), expected, "{call}");
            assert_eq!(verdict(&single, call, 0), expected, "{call}");
        }
        #[cfg(target_arch = "x86_64")]
        for call in [libc::SYS_fork, libc::SYS_vfork] {
            assert_eq!(verdict(&threads, call, 0), deny);
        }
    }

    #[test]
    fn a_thread_that_seccomp_could_not_synchronize_is_named() {
        assert!(seccomp_result(0).is_ok());
        let error = seccomp_result(4242).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert!(error.to_string().contains("thread 4242"));
        assert!(seccomp_result(-1).is_err());
    }
}
