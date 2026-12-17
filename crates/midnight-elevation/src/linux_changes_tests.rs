use super::*;
use crate::{
    helper::Session,
    native::{encode_path, open_directory},
    protocol::{FailureKind, Request},
};
use std::{
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
};

fn opened(path: &Path) -> Directory {
    open_directory(path).unwrap()
}

/// Rename gives the item the new name in the same folder, a link itself and not its
/// target, and never replaces an existing name or takes a name that is no plain name.
#[test]
fn rename_renames_the_named_item_only_and_never_replaces() {
    let root = tempfile::tempdir().unwrap();
    let folder = opened(root.path());
    fs::write(root.path().join("a"), b"a").unwrap();
    fs::write(root.path().join("taken"), b"kept").unwrap();
    fs::create_dir(root.path().join("target")).unwrap();
    symlink("target", root.path().join("link")).unwrap();

    rename_in(&folder, b"a", b"b").unwrap();
    assert_eq!(fs::read(root.path().join("b")).unwrap(), b"a");
    assert!(!root.path().join("a").exists());

    let error = rename_in(&folder, b"b", b"taken").unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists, "{error}");
    assert_eq!(fs::read(root.path().join("taken")).unwrap(), b"kept");
    assert!(root.path().join("b").exists());

    rename_in(&folder, b"link", b"link2").unwrap();
    assert!(
        fs::symlink_metadata(root.path().join("link2"))
            .unwrap()
            .is_symlink()
    );
    assert!(root.path().join("target").is_dir());

    for (from, to) in [
        (&b"b"[..], &b""[..]),
        (b"b", b"."),
        (b"b", b".."),
        (b"b", b"x/y"),
        (b"..", b"c"),
        (b"b", b"x\0y"),
    ] {
        let error = rename_in(&folder, from, to).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{from:?} {to:?}");
    }
    assert!(root.path().join("b").exists());
}

/// Delete removes a file, a link without its target, and a folder with everything in it,
/// links inside it included, without touching what those links point to.
#[test]
fn delete_removes_a_tree_without_following_links() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("precious"), b"keep").unwrap();
    let folder = opened(root.path());

    fs::write(root.path().join("file"), b"x").unwrap();
    delete_in(&folder, b"file", &Cancellation::default()).unwrap();
    assert!(!root.path().join("file").exists());

    symlink(outside.path(), root.path().join("link")).unwrap();
    delete_in(&folder, b"link", &Cancellation::default()).unwrap();
    assert!(fs::symlink_metadata(root.path().join("link")).is_err());
    assert!(outside.path().join("precious").exists());

    let tree = root.path().join("tree");
    fs::create_dir_all(tree.join("a/b/c")).unwrap();
    fs::write(tree.join("a/b/c/deep"), b"d").unwrap();
    fs::write(tree.join("a/file"), b"f").unwrap();
    symlink(outside.path(), tree.join("a/b/to-outside")).unwrap();
    symlink("missing", tree.join("dangling")).unwrap();
    fs::create_dir(tree.join("empty")).unwrap();
    delete_in(&folder, b"tree", &Cancellation::default()).unwrap();
    assert!(!tree.exists());
    assert_eq!(fs::read(outside.path().join("precious")).unwrap(), b"keep");

    let error = delete_in(&folder, b"missing", &Cancellation::default()).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    for name in [&b""[..], b".", b"..", b"a/b"] {
        let error = delete_in(&folder, name, &Cancellation::default()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{name:?}");
    }
}

/// A cancelled delete stops before it removes anything more; a denial inside a folder
/// stops the delete and keeps what it had not removed.
#[test]
fn a_cancelled_or_denied_delete_keeps_what_it_did_not_remove() {
    let root = tempfile::tempdir().unwrap();
    let folder = opened(root.path());
    fs::create_dir_all(root.path().join("tree/inner")).unwrap();
    fs::write(root.path().join("tree/inner/file"), b"x").unwrap();
    let cancel = Cancellation::default();
    cancel.cancel();
    let error = delete_in(&folder, b"tree", &cancel).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    assert!(root.path().join("tree/inner/file").exists());

    // Root ignores folder modes, so this part checks only an ordinary user's run.
    // SAFETY: a process identity query without arguments or side effects.
    if unsafe { libc::geteuid() } != 0 {
        let inner = root.path().join("tree/inner");
        fs::set_permissions(&inner, fs::Permissions::from_mode(0o500)).unwrap();
        let error = delete_in(&folder, b"tree", &Cancellation::default()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
        assert!(inner.join("file").exists());
        fs::set_permissions(&inner, fs::Permissions::from_mode(0o700)).unwrap();
    }
}

/// Folders nested deeper than the delete enters are kept, with the folders above them.
#[test]
fn a_delete_stops_at_its_depth_bound() {
    let root = tempfile::tempdir().unwrap();
    let folder = opened(root.path());
    let mut deepest = root.path().join("tree");
    for _ in 0..MAX_DEPTH + 1 {
        deepest.push("d");
    }
    fs::create_dir_all(&deepest).unwrap();
    let error = delete_in(&folder, b"tree", &Cancellation::default()).unwrap_err();
    assert!(error.to_string().contains("nested more than"), "{error}");
    assert!(deepest.exists());
}

/// A delete enters a folder only on the mount of the folder above it: another filesystem
/// or another mount of the same filesystem (a bind mount) is a mount point.
#[test]
fn a_delete_enters_only_folders_of_its_own_mount() {
    let name = c"mounted";
    let here = Mount { device: 3, id: 40 };
    enter(name, here, here).unwrap();
    for found in [Mount { device: 3, id: 41 }, Mount { device: 4, id: 40 }] {
        let error = enter(name, here, found).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{found:?}");
        assert!(
            error.to_string().contains("mounted is a mount point"),
            "{error}"
        );
    }
    let root = tempfile::tempdir().unwrap();
    let folder = opened(root.path());
    fs::create_dir(root.path().join("inner")).unwrap();
    let inner = open_child_folder(folder.descriptor(), c"inner").unwrap();
    assert_eq!(
        Mount::of(inner.as_fd()).unwrap(),
        Mount::of(folder.descriptor()).unwrap()
    );
}

/// Set in the copy of the test process that runs in its own user and mount namespace.
const BIND_MOUNT_RUN: &str = "MIDNIGHT_ELEVATION_BIND_MOUNT_TEST";

/// Unmounts a bind mount before its folders are removed, so their removal does not
/// descend into it.
struct BindMount(std::path::PathBuf);

impl Drop for BindMount {
    fn drop(&mut self) {
        let _ = std::process::Command::new("umount").arg(&self.0).status();
    }
}

/// A delete does not descend into a bind mount of a folder of the same filesystem inside
/// the deleted tree. Binding needs a mount namespace, so the test runs itself again under
/// `unshare -Urm` (an unprivileged user and mount namespace); where that is not allowed it
/// reports that and passes without checking.
#[test]
fn a_delete_does_not_descend_into_a_bind_mount() {
    let test = concat!(
        module_path!(),
        "::a_delete_does_not_descend_into_a_bind_mount"
    );
    let test = test.split_once("::").map_or(test, |(_, path)| path);
    if std::env::var_os(BIND_MOUNT_RUN).is_none() {
        let available = std::process::Command::new("unshare")
            .args(["-Urm", "true"])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !available {
            eprintln!("skipped: no unprivileged mount namespace (unshare -Urm)");
            return;
        }
        let output = std::process::Command::new("unshare")
            .arg("-Urm")
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture", "--test-threads=1"])
            .env(BIND_MOUNT_RUN, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let root = tempfile::tempdir().unwrap();
    let shown = tempfile::tempdir().unwrap();
    fs::write(shown.path().join("precious"), b"keep").unwrap();
    let mounted = root.path().join("tree/inner/mounted");
    fs::create_dir_all(&mounted).unwrap();
    fs::write(root.path().join("tree/file"), b"x").unwrap();
    let bound = std::process::Command::new("mount")
        .arg("--bind")
        .arg(shown.path())
        .arg(&mounted)
        .status()
        .is_ok_and(|status| status.success());
    if !bound {
        eprintln!("skipped: the namespace cannot bind-mount a folder");
        return;
    }
    let _unmount = BindMount(mounted.clone());
    let folder = opened(root.path());

    let error = delete_in(&folder, b"tree", &Cancellation::default()).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
    assert!(
        error.to_string().contains("mounted is a mount point"),
        "{error}"
    );
    assert_eq!(fs::read(shown.path().join("precious")).unwrap(), b"keep");
    assert_eq!(fs::read(mounted.join("precious")).unwrap(), b"keep");

    let inner = opened(&root.path().join("tree/inner"));
    let error = delete_in(&inner, b"mounted", &Cancellation::default()).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
    assert_eq!(fs::read(shown.path().join("precious")).unwrap(), b"keep");
}

/// A change session serves only changes, only inside its folder, and refuses listings;
/// a listing session refuses changes; neither may change its kind.
#[test]
fn sessions_serve_only_their_own_kind_of_request_inside_their_folder() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("inner")).unwrap();
    fs::write(root.path().join("inner/file"), b"x").unwrap();
    fs::write(outside.path().join("other"), b"o").unwrap();
    symlink(outside.path(), root.path().join("escape")).unwrap();
    let cancel = Cancellation::default();
    let path = |path: &Path| encode_path(path);

    let mut changes = Session::default();
    let begun = changes.serve(Request::Change(path(root.path())), &cancel);
    assert!(begun.session && begun.result.unwrap().is_empty());
    let reply = changes.serve(
        Request::Rename {
            folder: path(&root.path().join("inner")),
            from: b"file".to_vec(),
            to: b"renamed".to_vec(),
        },
        &cancel,
    );
    assert!(reply.session);
    reply.result.unwrap();
    assert!(root.path().join("inner/renamed").exists());
    // Outside by name, and outside through a link inside the folder.
    for folder in [outside.path().to_owned(), root.path().join("escape")] {
        let reply = changes.serve(
            Request::Delete {
                folder: path(&folder),
                name: b"other".to_vec(),
            },
            &cancel,
        );
        assert!(reply.session);
        assert_eq!(reply.result.unwrap_err().kind, FailureKind::Outside);
    }
    assert!(outside.path().join("other").exists());
    let reply = changes.serve(Request::List(path(root.path())), &cancel);
    assert_eq!(reply.result.unwrap_err().kind, FailureKind::Other);
    let reply = changes.serve(Request::Change(path(outside.path())), &cancel);
    assert_eq!(reply.result.unwrap_err().kind, FailureKind::Other);
    let reply = changes.serve(
        Request::Delete {
            folder: path(root.path()),
            name: b"inner".to_vec(),
        },
        &cancel,
    );
    reply.result.unwrap();
    assert!(!root.path().join("inner").exists());

    let mut listing = Session::default();
    assert!(
        listing
            .serve(Request::List(path(root.path())), &cancel)
            .session
    );
    for request in [
        Request::Change(path(root.path())),
        Request::Delete {
            folder: path(root.path()),
            name: b"escape".to_vec(),
        },
    ] {
        let reply = listing.serve(request, &cancel);
        assert!(reply.session);
        assert_eq!(reply.result.unwrap_err().kind, FailureKind::Other);
    }
    assert!(fs::symlink_metadata(root.path().join("escape")).is_ok());

    // Changes before a session began are refused, and a relative folder cannot begin one.
    let mut fresh = Session::default();
    let reply = fresh.serve(
        Request::Rename {
            folder: path(root.path()),
            from: b"escape".to_vec(),
            to: b"x".to_vec(),
        },
        &cancel,
    );
    assert!(!reply.session);
    assert!(reply.result.is_err());
    let reply = fresh.serve(Request::Change(b"relative".to_vec()), &cancel);
    assert!(!reply.session && reply.result.is_err());
}
