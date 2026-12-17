//! Public startup contract for trusted executable plugins before parsing untrusted input.
//! A provider must call `enter` before any content parsing. Failure is terminal.
#![deny(unsafe_op_in_unsafe_fn)]

use std::io::{self, Read, Write};
mod policy;
mod startup;
pub use policy::{CpuBudget, ResourcePolicy};
pub use startup::{read_policy_ready, write_policy};

#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;

/// Worker resource limits. Wall-clock deadlines and cancellation belong to the host supervisor.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub memory_bytes: u64,
    pub cpu_seconds: u32,
}

impl Limits {
    /// Validate before passing limits across the process boundary.
    pub fn validate(self) -> io::Result<Self> {
        if !(64 * 1024 * 1024..=1024 * 1024 * 1024).contains(&self.memory_bytes)
            || !(1..=60).contains(&self.cpu_seconds)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid worker limits",
            ));
        }
        Ok(self)
    }
}

/// Host startup message, sent before the provider-specific protocol.
pub fn write_limits(writer: &mut impl Write, limits: Limits) -> io::Result<()> {
    let limits = limits.validate()?;
    writer.write_all(b"MWS1")?;
    writer.write_all(&limits.memory_bytes.to_le_bytes())?;
    writer.write_all(&limits.cpu_seconds.to_le_bytes())?;
    writer.flush()
}

/// Refuse any worker that did not finish its required OS restriction phase.
pub fn read_ready(reader: &mut impl Read) -> io::Result<()> {
    let mut ready = [0; 4];
    reader.read_exact(&mut ready)?;
    if &ready != b"MWR1" {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Worker sandbox unavailable",
        ));
    }
    Ok(())
}

/// Enter/verify the OS restriction and acknowledge it. Never continue decoding after an error.
pub fn enter(reader: &mut impl Read, writer: &mut impl Write) -> io::Result<()> {
    enter_with(reader, writer, Threads::Denied)
}

/// Like [`enter`], but the worker may still start threads of its own process afterwards,
/// for a decoder that uses several cores (since 0.2.2). On Linux the seccomp allowlist then
/// also admits `clone` for a thread of this process only (`CLONE_THREAD` set; no namespace,
/// ptrace, vfork, pidfd, parent or exit-signal flags) and the `rseq` and `set_robust_list`
/// calls each new thread makes, and `clone3` fails with `ENOSYS` so that the C library falls
/// back to `clone`; a new process, file open, network access and execution stay denied. On
/// Windows the AppContainer and job already allow threads, and this is `enter`.
pub fn enter_allowing_threads(reader: &mut impl Read, writer: &mut impl Write) -> io::Result<()> {
    enter_with(reader, writer, Threads::Allowed)
}

/// Whether a worker may start threads after it entered the sandbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Threads {
    Denied,
    Allowed,
}

fn enter_with(reader: &mut impl Read, writer: &mut impl Write, threads: Threads) -> io::Result<()> {
    let (policy, ready) = startup::read(reader)?;
    platform::restrict(policy, threads)?;
    writer.write_all(ready)?;
    writer.flush()
}
