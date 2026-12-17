use std::{
    fs,
    io::{BufRead, BufReader},
    os::unix::fs::{MetadataExt, PermissionsExt},
};

#[test]
fn only_definitely_missing_processes_are_reported_as_ended() {
    assert!(super::process_alive(std::process::id()));
    // Above every possible pid_max (at most 2^22), so the kernel reports ESRCH.
    assert!(!super::process_alive(i32::MAX.unsigned_abs()));
    // Not a valid process ID: never mistaken for an ended session owner.
    assert!(super::process_alive(0));
    assert!(super::process_alive(u32::MAX));
}

/// A killed broker is awaited only until the shared bound: one still running then is
/// reported as timed out instead of holding the viewer's worker.
#[test]
fn a_broker_still_running_at_the_bound_is_reported_as_timed_out() {
    let mut child = std::process::Command::new("/bin/sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let started = std::time::Instant::now();
    let error = super::wait_until(&mut child, started).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    child.kill().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    assert!(!super::wait_until(&mut child, deadline).unwrap().success());
}

#[test]
fn browser_temporary_cleanup_never_follows_content_symlinks() {
    let outside = tempfile::tempdir().unwrap();
    let retained = outside.path().join("retained");
    fs::write(&retained, b"outside owned temporary tree").unwrap();
    let directory = super::temporary::Directory::new().unwrap();
    let temporary = directory.path().to_path_buf();
    assert!(temporary.as_os_str().len() <= 60);
    std::os::unix::fs::symlink(outside.path(), temporary.join("foreign")).unwrap();
    drop(directory);
    assert!(!temporary.exists());
    assert_eq!(fs::read(retained).unwrap(), b"outside owned temporary tree");
}

#[test]
#[ignore = "requires native Linux delegated user-manager cgroup"]
fn browser_temporary_is_short_private_and_retained_until_tree_reaping() {
    let root = tempfile::tempdir().unwrap();
    let long_parent = root.path().join("long-profile-".repeat(15));
    let profile = super::super::profile::Profile::new(&long_parent).unwrap();
    assert!(profile.path().as_os_str().len() > 160);
    let launcher = root.path().join("browser-fixture");
    fs::write(
        &launcher,
        "#!/bin/sh\nprintf '%s\\n' \"$TMPDIR\"\nread answer\n",
    )
    .unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o700)).unwrap();
    let mut browser =
        super::spawn(&launcher, profile, crate::browser::Extensions::default()).unwrap();
    let mut temporary = String::new();
    BufReader::new(&mut browser.output)
        .read_line(&mut temporary)
        .unwrap();
    let temporary = std::path::PathBuf::from(temporary.trim_end());
    assert!(
        temporary.as_os_str().len() <= 60,
        "Chromium needs short AF_UNIX socket paths"
    );
    let metadata = fs::symlink_metadata(&temporary).unwrap();
    assert!(metadata.is_dir());
    assert_eq!(metadata.uid(), rustix::process::geteuid().as_raw());
    assert_eq!(metadata.mode() & 0o777, 0o700);
    browser.process.kill().unwrap();
    assert!(
        temporary.is_dir(),
        "temporary lifetime must include process-tree reaping"
    );
    browser.process.wait().unwrap();
    drop(browser);
    assert!(
        !temporary.exists(),
        "owned browser temporary tree must be cleaned"
    );
}

/// The session folder's cache base may be reached through a link (a linked `~/.cache`,
/// `/home` linked to `/var/home`): the link is resolved before the private walk, which
/// follows none. An empty or relative `XDG_CACHE_HOME` falls back to `$HOME/.cache`.
#[test]
fn the_profile_parent_resolves_a_linked_cache_base_and_ignores_an_unusable_variable() {
    use std::{ffi::OsString, path::Path};
    let root = tempfile::tempdir().unwrap();
    let real = root.path().join("real-cache");
    fs::create_dir(&real).unwrap();
    let link = root.path().join("linked-cache");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let variables = |cache: Option<&Path>, home: &str| {
        let cache = cache.map(|path| path.as_os_str().to_owned());
        let home = OsString::from(home);
        move |name: &str| match name {
            "XDG_CACHE_HOME" => cache.clone(),
            "HOME" => Some(home.clone()),
            _ => None,
        }
    };
    let canonical = |path: &Path| fs::canonicalize(path).ok();
    let parent = super::profile_parent_from(variables(Some(&link), "/h"), canonical).unwrap();
    assert_eq!(
        parent,
        fs::canonicalize(&real)
            .unwrap()
            .join("midnight-explorer/web-viewer-sessions")
    );
    let store = crate::store::PrivateStore::open(&parent);
    assert!(store.is_ok(), "{:?}", store.err());
    for unusable in ["", "relative/cache"] {
        let parent =
            super::profile_parent_from(variables(Some(Path::new(unusable)), "/h"), |_| None)
                .unwrap();
        assert_eq!(
            parent,
            Path::new("/h/.cache/midnight-explorer/web-viewer-sessions")
        );
    }
}

/// WP5 of the plugin review: a descriptor that the application holds without close-on-exec,
/// as a C library may open one, does not reach the broker.
#[test]
fn descriptors_above_the_standard_streams_do_not_reach_the_broker() {
    use std::os::{fd::AsRawFd, unix::process::CommandExt};
    let leaked = rustix::fs::open(
        "/dev/null",
        rustix::fs::OFlags::RDONLY,
        rustix::fs::Mode::empty(),
    )
    .unwrap();
    let descriptor = leaked.as_raw_fd();
    let child_sees = |closed: bool| {
        let mut command = std::process::Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(format!(
                "if [ -e /proc/self/fd/{descriptor} ]; then echo inherited; else echo closed; fi"
            ))
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        if closed {
            // SAFETY: the step makes one system call and allocates nothing.
            unsafe {
                command.pre_exec(super::close_inherited_on_exec);
            }
        }
        let output = command.output().unwrap();
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    assert_eq!(child_sees(false), "inherited");
    assert_eq!(child_sees(true), "closed");
}
