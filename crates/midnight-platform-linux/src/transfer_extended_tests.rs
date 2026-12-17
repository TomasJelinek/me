use super::*;
use rustix::fs::{XattrFlags, fgetxattr, fsetxattr};
use std::fs;

/// A file with a user attribute, a download's origin and, where the filesystem keeps
/// user attributes at all, those set; None where it keeps none (the test then has
/// nothing to check).
fn fixture(temp: &Path, name: &str) -> Option<(File, PathBuf)> {
    let path = temp.join(name);
    fs::write(&path, b"contents").unwrap();
    let file = File::open(&path).unwrap();
    match fsetxattr(&file, "user.note", b"kept", XattrFlags::empty()) {
        Err(Errno::NOTSUP) => return None,
        other => other.unwrap(),
    }
    fsetxattr(
        &file,
        "user.xdg.origin.url",
        b"https://example.invalid/file",
        XattrFlags::empty(),
    )
    .unwrap();
    Some((file, path))
}

#[test]
fn user_attributes_are_asked_about_and_a_download_origin_is_dropped() {
    let temp = crate::test_support::temporary("extended-");
    let Some((file, path)) = fixture(temp.path(), "source") else {
        return;
    };
    let (asked, dropped) = uncarried(&file, &path);
    assert_eq!(asked, ["extended attribute \"user.note\""]);
    assert_eq!(dropped, ["extended attribute \"user.xdg.origin.url\""]);

    // An O_PATH descriptor, as a source that was not read yet holds, lists them too.
    let opened = File::from(
        openat(
            CWD,
            &path,
            OFlags::PATH | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        )
        .unwrap(),
    );
    assert_eq!(uncarried(&opened, &path).0, asked);
}

#[test]
fn attributes_and_the_group_reach_the_copy() {
    let temp = crate::test_support::temporary("extended-");
    let Some((file, path)) = fixture(temp.path(), "source") else {
        return;
    };
    let metadata = read(&file, &path).unwrap();
    let names: Vec<_> = metadata
        .attributes
        .iter()
        .map(|(name, _)| name.as_slice())
        .collect();
    assert!(names.contains(&b"user.note".as_slice()));
    assert!(!names.iter().any(|name| name.starts_with(b"security.")));
    let own = file.metadata().unwrap();
    assert_eq!(metadata.owner, Some((own.uid(), own.gid())));

    let copy_path = temp.path().join("copy");
    fs::write(&copy_path, b"contents").unwrap();
    let copy = File::open(&copy_path).unwrap();
    apply(&copy, &copy_path, &metadata).unwrap();
    let mut value = [0_u8; 16];
    let length = fgetxattr(&copy, "user.note", &mut value[..]).unwrap();
    assert_eq!(&value[..length], b"kept");

    // Another user's ownership is refused without root, and named.
    if !rustix::process::geteuid().is_root() {
        let foreign = TransferExtendedMetadata {
            owner: Some((own.uid() + 1, own.gid())),
            ..TransferExtendedMetadata::default()
        };
        let failure = apply(&copy, &copy_path, &foreign).unwrap_err();
        assert!(failure.message.contains("owner"), "{}", failure.message);
    }
}

#[test]
fn a_move_keeps_a_source_with_unsettled_attributes() {
    let temp = crate::test_support::temporary("extended-");
    let Some((file, path)) = fixture(temp.path(), "source") else {
        return;
    };
    let settled = Settled::default();
    assert!(settled.check(&file, &path).is_err());
    settled.settle();
    settled.check(&file, &path).unwrap();

    // A download's origin alone is no reason to keep the source.
    let other = temp.path().join("origin only");
    fs::write(&other, b"contents").unwrap();
    let other_file = File::open(&other).unwrap();
    fsetxattr(
        &other_file,
        "user.xdg.origin.url",
        b"https://example.invalid/file",
        XattrFlags::empty(),
    )
    .unwrap();
    Settled::default().check(&other_file, &other).unwrap();
}
