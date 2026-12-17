//! Trusted broker in a bounded cgroup. Chromium retains its namespace/seccomp renderer sandbox.
use super::Browser;
#[path = "browser_cgroup_linux.rs"]
mod cgroup;
#[path = "browser_libraries_linux.rs"]
mod libraries;
#[path = "browser_sandbox_linux.rs"]
mod sandbox;
#[path = "browser_temporary_linux.rs"]
mod temporary;
#[cfg(test)]
#[path = "browser_linux_tests.rs"]
mod tests;
use std::{
    fs::File,
    io,
    os::{fd::OwnedFd, unix::process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
};

pub struct Process {
    child: Child,
    cgroup: cgroup::Session,
    temporary: temporary::Directory,
    /// Tells the browser's profile that the tree no longer uses it (`Profile`).
    profile: super::profile::TreeReaped,
    executable: PathBuf,
}
impl Process {
    /// The broker's process ID, for diagnostics.
    pub fn id(&self) -> u32 {
        self.child.id()
    }
    /// Terminate every process of the browser's cgroup. Termination completes
    /// asynchronously.
    pub fn kill(&mut self) -> io::Result<()> {
        self.cgroup.kill()
    }
    /// Wait for the broker, then end and await every remaining process of its cgroup, so
    /// the session profile is no longer in use when this returns. `Ok(false)` reports a
    /// nonzero broker exit status. After a [`kill`](Self::kill), the broker and the rest of
    /// its tree get `TREE_EXIT` from that first termination together, as on Windows: a
    /// tree still exiting then (a process in uninterruptible sleep on a slow file system)
    /// is reported as `TimedOut` instead of holding the viewer's worker, and the drops
    /// after it wait no longer. A broker that was never killed is awaited without a bound.
    pub fn wait(&mut self) -> io::Result<bool> {
        let status = match self.cgroup.terminated() {
            Some(terminated) => wait_until(&mut self.child, terminated + cgroup::TREE_EXIT)?,
            None => self.child.wait()?,
        };
        // A broker may exit before descendants, including children with independent groups.
        self.cgroup.kill()?;
        self.cgroup.wait_empty()?;
        self.temporary.tree_reaped();
        self.profile.set();
        Ok(status.success())
    }
    /// Why a browser that ended before its first message could not start, once `wait`
    /// returned: when the dynamic loader stopped it (exit status 127), the shared libraries
    /// that the system lacks, as a [`LibrariesMissing`](super::LibrariesMissing) that names
    /// them and how to install them. `None` for any other end, and while the browser runs.
    /// Reads the executable's and its libraries' dynamic sections; runs nothing.
    pub fn startup_failure(&mut self) -> Option<io::Error> {
        let status = self.child.try_wait().ok().flatten()?;
        libraries::diagnose(status, &self.executable)
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.kill();
        let _ = self.wait();
    }
}
/// Wait for a terminated broker to exit, until `deadline`. Polled like the cgroup's
/// `cgroup.events`; only a killed broker is awaited this way.
fn wait_until(child: &mut Child, deadline: std::time::Instant) -> io::Result<ExitStatus> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if std::time::Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Chromium broker still running after tree termination",
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
/// Whether a session's recording process may still run. Only a definitely missing process
/// counts as ended; a process owned by another user or any other failure keeps its session.
pub(super) fn process_alive(pid: u32) -> bool {
    let Some(pid) = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    else {
        return true;
    };
    rustix::process::test_kill_process(pid) != Err(rustix::io::Errno::SRCH)
}
/// Mark every descriptor above 2 close-on-exec, in a child between fork and exec: what the
/// application holds without close-on-exec (a GUI or system library's descriptor) then does
/// not reach the broker, as on Windows, where it inherits only its listed handles. std's own
/// exec-status pipe is close-on-exec already. The browser needs Linux 5.14 (`cgroup.kill`),
/// past the flag's 5.11; a seccomp filter that hides the call (ENOSYS) leaves the
/// descriptors as they were. One system call and no allocation.
fn close_inherited_on_exec() -> io::Result<()> {
    // SAFETY: close_range only changes this process's descriptor table.
    let marked = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            3u32,
            u32::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        )
    };
    if marked == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ENOSYS) {
        Ok(())
    } else {
        Err(error)
    }
}
pub(super) fn profile_parent() -> io::Result<PathBuf> {
    profile_parent_from(
        |name| std::env::var_os(name),
        |path| std::fs::canonicalize(path).ok(),
    )
}
/// The folder of web viewer sessions below the cache base: `$XDG_CACHE_HOME`, or
/// `$HOME/.cache` when that is unset, empty or relative (as for the archive spool). Links
/// in the base are resolved first (`resolve_base`), such as a linked `~/.cache` or `/home`
/// linked to `/var/home`: the private walk below it (`PrivateStore::open`) follows no link.
fn profile_parent_from(
    variable: impl Fn(&str) -> Option<std::ffi::OsString>,
    canonical: impl Fn(&Path) -> Option<PathBuf>,
) -> io::Result<PathBuf> {
    let absolute = |name: &str| {
        variable(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let base = absolute("XDG_CACHE_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".cache")))
        .ok_or_else(|| io::Error::other("Private cache directory unavailable"))?;
    Ok(crate::spool::resolve_base(&base, canonical)
        .join("midnight-explorer")
        .join("web-viewer-sessions"))
}
pub(super) fn spawn(
    executable: &Path,
    mut profile: super::profile::Profile,
    extensions: super::Extensions,
) -> io::Result<Browser> {
    let namespaces = sandbox::namespaces(executable);
    let cgroup = cgroup::Session::new()?;
    let mut temporary = temporary::Directory::new()?;
    let mut command = Command::new(executable);
    command
        .env_clear()
        .current_dir("/")
        .process_group(0)
        .env("MIDNIGHT_WEB_VIEWER_PROFILE", profile.path())
        .env("TMPDIR", temporary.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (key, value) in extensions.environment() {
        command.env(key, value);
    }
    for key in [
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XDG_RUNTIME_DIR",
        "XAUTHORITY",
        "LANG",
        "LC_ALL",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    cgroup.prepare_command(&mut command)?;
    // SAFETY: `close_inherited_on_exec` makes one system call and allocates nothing, as a
    // closure run after fork must. It runs after the cgroup write and the standard streams'
    // setup.
    unsafe {
        command.pre_exec(close_inherited_on_exec);
    }
    let child = command.spawn().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Cannot start bounded Chromium broker: {error}"),
        )
    })?;
    temporary.retain_until_reaped();
    let mut process = Process {
        child,
        cgroup,
        temporary,
        profile: profile.retain_until_reaped(),
        executable: executable.to_path_buf(),
    };
    // Checked as soon as Chromium has executed, when its AppArmor label is final and long
    // before it tries its sandbox. Dropping the process stops and reaps its tree.
    if let Some(refused) = sandbox::refusal(process.child.id(), namespaces, executable) {
        drop(process);
        return Err(refused);
    }
    let input = process
        .child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("Missing browser input"))?;
    let output = process
        .child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("Missing browser output"))?;
    Ok(Browser {
        input: File::from(OwnedFd::from(input)),
        output: File::from(OwnedFd::from(output)),
        process,
        _profile: profile,
    })
}
