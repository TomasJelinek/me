//! A copy that a package manager installed (`package-manager.json` beside the executable,
//! as the `.deb`, `.rpm` and AppImage packages ship it) never updates itself.
use crate::support::{platform, release_tree, write_tree};
use midnight_update::{
    NoInstanceLock,
    install::{
        Installation, InstanceLock, NotUpdatable, PACKAGE_MARKER, package_manager, work_folder,
    },
};

#[test]
fn a_package_managed_copy_names_its_package_manager_and_is_left_alone() {
    let platform = platform();
    let binary = "midnight-explorer";
    for (marker, manager, says) in [
        (r#"{"schema": 1, "manager": "deb"}"#, "deb", "apt"),
        (r#"{"schema": 1, "manager": "rpm"}"#, "rpm", "dnf or zypper"),
        (
            r#"{"schema": 1, "manager": "appimage"}"#,
            "appimage",
            "AppImage",
        ),
        (
            r#"{"manager": "Not A Name!"}"#,
            "unknown",
            "package manager",
        ),
        ("not json", "unknown", "package manager"),
    ] {
        let folder = tempfile::tempdir().unwrap();
        // Even a complete release folder that this user can change.
        write_tree(folder.path(), &release_tree("0.6.7", binary, &[]));
        std::fs::write(folder.path().join(PACKAGE_MARKER), marker).unwrap();
        assert_eq!(package_manager(folder.path()).as_deref(), Some(manager));
        let refused = Installation::detect(&folder.path().join(binary), &platform).unwrap_err();
        assert_eq!(refused, NotUpdatable::PackageManaged(manager.into()));
        assert!(refused.to_string().contains(says), "{refused}");
        assert!(matches!(
            InstanceLock::acquire(folder.path()),
            Err(NoInstanceLock::Unavailable)
        ));
        // No update work folder is created in the package's folder.
        assert!(!work_folder(folder.path()).exists());
    }
}

#[test]
fn without_a_marker_the_release_folder_updates_itself() {
    let platform = platform();
    let folder = tempfile::tempdir().unwrap();
    write_tree(
        folder.path(),
        &release_tree("0.6.7", "midnight-explorer", &[]),
    );
    assert_eq!(package_manager(folder.path()), None);
    Installation::detect(&folder.path().join("midnight-explorer"), &platform).unwrap();
    // A folder in place of the marker still counts as a marker that cannot be read.
    std::fs::create_dir(folder.path().join(PACKAGE_MARKER)).unwrap();
    assert_eq!(package_manager(folder.path()).as_deref(), Some("unknown"));
}
