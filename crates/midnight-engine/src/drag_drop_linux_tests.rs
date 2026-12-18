//! Native leaves in folders dragged within and between panels.
use std::{
    fs,
    os::unix::fs::{FileTypeExt, symlink},
    path::Path,
};

const LINKS: [(&str, &str); 3] = [
    ("lib.so", "lib.so.1"),
    ("nested/dangling", "../missing"),
    ("loop", "."),
];

pub(super) fn setup(folder: &Path) {
    fs::create_dir(folder.join("nested")).unwrap();
    // With no writer, even a single ordinary read would hang this test.
    assert!(
        std::process::Command::new("mkfifo")
            .arg(folder.join("nested/events"))
            .status()
            .unwrap()
            .success()
    );
    for (name, target) in LINKS {
        symlink(target, folder.join(name)).unwrap();
    }
}

pub(super) fn check(folder: &Path) {
    assert!(
        fs::symlink_metadata(folder.join("nested/events"))
            .unwrap()
            .file_type()
            .is_fifo()
    );
    for (name, target) in LINKS {
        assert_eq!(fs::read_link(folder.join(name)).unwrap(), Path::new(target));
    }
}

#[test]
fn preview_accepts_individual_dangling_links_without_following_them() {
    use midnight_core::{Cancellation, FileClipboard, FileClipboardIntent};
    let temp = tempfile::tempdir().unwrap();
    let destination = temp.path().join("destination");
    fs::create_dir(&destination).unwrap();
    let path = temp.path().join("libomni.ui.so");
    symlink("libovui.so", &path).unwrap();
    let files = FileClipboard {
        paths: vec![path],
        intent: FileClipboardIntent::Copy,
    };
    let validate = |folder: &Path| {
        super::super::preview::validate(
            &midnight_platform::LocalFileSystem::new(None),
            &files,
            folder,
            &Cancellation::default(),
        )
    };
    validate(&destination).unwrap();
    assert!(validate(temp.path()).is_err());
}
