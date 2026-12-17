//! Linux-only store tests, a module of the `store` test executable.
use midnight_worker_platform::store::PrivateStore;
use std::os::unix::fs::{PermissionsExt, symlink};

#[test]
fn cache_never_follows_root_or_record_symlinks() {
    let parent = std::env::var_os("MIDNIGHT_NATIVE_TEST_ROOT")
        .unwrap_or_else(|| env!("CARGO_TARGET_TMPDIR").into());
    std::fs::create_dir_all(&parent).unwrap();
    let root = tempfile::tempdir_in(parent).unwrap();
    let outside = root.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o700)).unwrap();
    let linked_root = root.path().join("linked");
    symlink(&outside, &linked_root).unwrap();
    assert!(PrivateStore::open(&linked_root.join("nested")).is_err());
    assert!(!outside.join("nested").exists());
    let cache = root.path().join("cache");
    let store = PrivateStore::open(&cache).unwrap();
    let sentinel = outside.join("sentinel");
    std::fs::write(&sentinel, b"do not touch").unwrap();
    let name = format!("{}.mtc", "c".repeat(64));
    symlink(&sentinel, cache.join(&name)).unwrap();
    assert!(store.read(&name, 128).is_err());
    assert!(store.write(&name, b"replace").is_err());
    assert!(store.remove(&name).is_err());
    assert_eq!(std::fs::read(sentinel).unwrap(), b"do not touch");
}

/// Below a folder that other accounts can write without the sticky bit, another account
/// could rename the cache root away and plant its own: refused, and nothing is created.
/// The same folder with the sticky bit (as `/tmp`) is accepted.
#[test]
fn cache_root_below_a_folder_others_can_replace_is_refused() {
    let parent = std::env::var_os("MIDNIGHT_NATIVE_TEST_ROOT")
        .unwrap_or_else(|| env!("CARGO_TARGET_TMPDIR").into());
    std::fs::create_dir_all(&parent).unwrap();
    let root = tempfile::tempdir_in(parent).unwrap();
    let shared = root.path().join("shared");
    std::fs::create_dir(&shared).unwrap();
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o777)).unwrap();
    let error = PrivateStore::open(&shared.join("cache")).err().unwrap();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(!shared.join("cache").exists());
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o1777)).unwrap();
    PrivateStore::open(&shared.join("cache")).unwrap();
}

#[test]
fn cache_buckets_refuse_links_and_nonprivate_directories() {
    let parent = std::env::var_os("MIDNIGHT_NATIVE_TEST_ROOT")
        .unwrap_or_else(|| env!("CARGO_TARGET_TMPDIR").into());
    std::fs::create_dir_all(&parent).unwrap();
    let root = tempfile::tempdir_in(parent).unwrap();
    let outside = root.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    let cache = root.path().join("cache");
    let store = PrivateStore::open(&cache).unwrap();
    symlink(&outside, cache.join("ab")).unwrap();
    assert!(store.bucket("ab", false).is_err());
    assert!(store.bucket("ab", true).is_err());
    assert!(std::fs::read_dir(&outside).unwrap().next().is_none());
    std::fs::create_dir(cache.join("cd")).unwrap();
    std::fs::set_permissions(cache.join("cd"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(store.bucket("cd", false).is_err());
    assert!(store.bucket("cd", true).is_err());
    std::fs::write(cache.join("ef"), b"ordinary file").unwrap();
    assert!(store.bucket("ef", false).is_err());
}
