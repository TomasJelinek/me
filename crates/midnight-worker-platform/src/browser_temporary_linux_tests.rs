use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};

/// Process IDs above the kernel's limit (4,194,304), so no process has them.
const ENDED: u32 = 4_200_001;
const RUNNING: u32 = 4_200_002;
const NONCE: &str = "0123456789abcdef";

/// A fixture folder with content below it, as Chromium leaves sockets there.
fn folder(parent: &Path, name: &str, mode: u32) -> PathBuf {
    let path = parent.join(name);
    std::fs::create_dir(&path).unwrap();
    std::fs::create_dir(path.join("nested")).unwrap();
    std::fs::write(path.join("nested").join("socket"), b"").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    path
}

#[test]
fn only_current_names_carry_their_process() {
    assert_eq!(owner(&format!("mwv-123-{NONCE}")), Some(123));
    for name in [
        format!("mwv-{NONCE}"),
        format!("mwv-+1-{NONCE}"),
        format!("mwv--{NONCE}"),
        "mwv-1-0123".to_owned(),
        "mwv-1-0123456789abcdeg".to_owned(),
        "midnight-browser-1-2-3".to_owned(),
    ] {
        assert_eq!(owner(&name), None, "{name}");
    }
}

/// WP4 of the plugin review: what a crashed process left is removed at the next launch,
/// and nothing else: a running process's folder, an earlier version's, a shared one, and
/// a link (never followed) stay.
#[test]
fn the_sweep_removes_only_private_folders_of_ended_processes() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path();
    let ended = folder(path, &format!("mwv-{ENDED}-{NONCE}"), 0o700);
    let running = folder(path, &format!("mwv-{RUNNING}-{NONCE}"), 0o700);
    let earlier = folder(path, &format!("mwv-{NONCE}"), 0o700);
    let shared = folder(path, &format!("mwv-{ENDED}-fedcba9876543210"), 0o755);
    let target = folder(path, "target", 0o700);
    let link = path.join(format!("mwv-{ENDED}-0000000000000000"));
    symlink(&target, &link).unwrap();
    let parent = File::open(path).unwrap();
    sweep(path, &parent, |path| File::open(path), |pid| pid == ENDED);
    assert!(!ended.exists());
    for kept in [&running, &earlier, &shared, &target] {
        assert!(kept.join("nested").join("socket").exists(), "{kept:?}");
    }
    assert!(link.symlink_metadata().is_ok());
}

/// Once `path` names another folder than the pinned parent, nothing is removed.
#[test]
fn the_sweep_removes_nothing_below_a_replaced_parent() {
    let temporary = tempfile::tempdir().unwrap();
    let ended = folder(temporary.path(), &format!("mwv-{ENDED}-{NONCE}"), 0o700);
    let elsewhere = tempfile::tempdir().unwrap();
    let parent = File::open(temporary.path()).unwrap();
    sweep(
        temporary.path(),
        &parent,
        |_| File::open(elsewhere.path()),
        |_| true,
    );
    assert!(ended.join("nested").join("socket").exists());
}
