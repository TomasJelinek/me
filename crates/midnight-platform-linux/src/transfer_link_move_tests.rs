//! Move of preserved links: a rename of the link itself on one filesystem, and the
//! recreation that replaces it across filesystems, exercised here on one filesystem.
use super::*;
use crate::LinuxFileSystem;
use midnight_core::{CopyLinkPolicy, TransferService};
use std::{fs, os::unix::fs::symlink};

fn fixture() -> tempfile::TempDir {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_build/qa/linux-move-links");
    fs::create_dir_all(&root).unwrap();
    tempfile::tempdir_in(root.canonicalize().unwrap()).unwrap()
}

fn private_names(directory: &Path) -> Vec<OsString> {
    fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.as_bytes().starts_with(b".midnight-"))
        .collect()
}

/// The provider's own capture of a preserved link, for the cross-filesystem branch.
fn concrete(link: &Path) -> Capture {
    let cancel = Cancellation::default();
    let parent_path = link.parent().unwrap();
    let parent_file = Arc::new(File::open(parent_path).unwrap());
    let source = source::Source::open_below(
        parent_file.clone(),
        parent_path.to_owned(),
        link.file_name().unwrap(),
        None,
        directory_links::Traversal::for_policy(CopyLinkPolicy::Preserve),
        &cancel,
    )
    .unwrap();
    let parent =
        destination::Directory::from_file(parent_file.try_clone().unwrap(), parent_path.to_owned())
            .unwrap();
    Capture::prepare(source.link_leaf().unwrap(), parent, &cancel).unwrap()
}

#[test]
fn same_filesystem_move_renames_every_kind_of_link_itself() {
    let fixture = fixture();
    let source = fixture.path().join("source");
    let destination = fixture.path().join("destination");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&destination).unwrap();
    fs::create_dir(fixture.path().join("folder")).unwrap();
    fs::write(fixture.path().join("folder/inside.txt"), b"inside").unwrap();
    fs::write(fixture.path().join("file.txt"), b"content").unwrap();
    let cancel = Cancellation::default();
    let filesystem = LinuxFileSystem::new(None);
    let directory = filesystem
        .prepare_move_destination(&destination, &cancel)
        .unwrap();
    for (name, target) in [
        ("to-folder", "../folder"),
        ("to-file", "../file.txt"),
        ("dangling", "../does-not-exist"),
        ("to-self", "."),
    ] {
        let link = source.join(name);
        symlink(target, &link).unwrap();
        let PreparedTransferMoveEntry::Ordinary(prepared) = filesystem
            .prepare_move_source_with_links(&link, CopyLinkPolicy::Preserve, &cancel)
            .unwrap()
        else {
            panic!("{name}: a preserved link is moved itself");
        };
        assert_eq!(prepared.source.entry().item.kind, EntryKind::Symlink);
        assert_eq!(
            prepared.capture.entry().identity,
            prepared.source.entry().identity
        );
        let outcome = prepared
            .capture
            .try_native_move(directory.as_ref(), OsStr::new(name), None, &cancel)
            .unwrap();
        assert!(
            matches!(&outcome, TransferNativeMoveOutcome::Moved { destination: moved, .. }
                if *moved == destination.join(name)),
            "{name}: {outcome:?}"
        );
        assert!(
            fs::symlink_metadata(&link).is_err(),
            "{name} left its source"
        );
        assert_eq!(
            fs::read_link(destination.join(name)).unwrap(),
            Path::new(target)
        );
    }
    assert!(private_names(&source).is_empty());
    assert!(private_names(&destination).is_empty());
    assert_eq!(
        fs::read(fixture.path().join("file.txt")).unwrap(),
        b"content"
    );
    assert_eq!(
        fs::read(fixture.path().join("folder/inside.txt")).unwrap(),
        b"inside"
    );
}

#[test]
fn recreation_publishes_the_verified_link_before_removing_the_original() {
    let fixture = fixture();
    let source = fixture.path().join("source");
    let destination = fixture.path().join("destination");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&destination).unwrap();
    let link = source.join("link");
    symlink("../relative/target", &link).unwrap();
    let cancel = Cancellation::default();
    let directory = LinuxFileSystem::new(None)
        .prepare_move_destination(&destination, &cancel)
        .unwrap();
    let outcome = concrete(&link)
        .recreate(directory.as_ref(), OsStr::new("link"), None, &cancel)
        .unwrap();
    assert!(
        matches!(&outcome, TransferNativeMoveOutcome::Moved { destination: moved, recovery, .. }
            if *moved == destination.join("link") && recovery.is_empty()),
        "{outcome:?}"
    );
    assert!(fs::symlink_metadata(&link).is_err());
    assert_eq!(
        fs::read_link(destination.join("link")).unwrap(),
        Path::new("../relative/target")
    );
    assert!(private_names(&source).is_empty());
    assert!(private_names(&destination).is_empty());
}

#[test]
fn recreation_removes_the_original_from_an_owned_write_protected_folder_of_the_tree() {
    use std::os::unix::fs::PermissionsExt;
    if rustix::process::geteuid().is_root() {
        eprintln!("SKIP: permissions do not apply to the superuser");
        return;
    }
    let fixture = fixture();
    let source = fixture.path().join("source");
    let destination = fixture.path().join("destination");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&destination).unwrap();
    let link = source.join("link");
    symlink("target", &link).unwrap();
    fs::set_permissions(&source, fs::Permissions::from_mode(0o555)).unwrap();
    let cancel = Cancellation::default();
    let directory = LinuxFileSystem::new(None)
        .prepare_move_destination(&destination, &cancel)
        .unwrap();
    // `source` is a folder of the moved tree, as for a link below a selected folder.
    let outcome = concrete(&link).leaving(Folder::Moved).recreate(
        directory.as_ref(),
        OsStr::new("link"),
        None,
        &cancel,
    );
    let mode = fs::metadata(&source).unwrap().permissions().mode() & 0o7777;
    fs::set_permissions(&source, fs::Permissions::from_mode(0o755)).unwrap();
    let outcome = outcome.unwrap();
    assert!(
        matches!(&outcome, TransferNativeMoveOutcome::Moved { recovery, .. } if recovery.is_empty()),
        "{outcome:?}"
    );
    assert_eq!(mode, 0o555);
    assert!(fs::symlink_metadata(&link).is_err());
    assert_eq!(
        fs::read_link(destination.join("link")).unwrap(),
        Path::new("target")
    );
    assert!(private_names(&source).is_empty());
}

#[test]
fn recreation_never_replaces_an_existing_name_without_consent() {
    let fixture = fixture();
    let source = fixture.path().join("source");
    let destination = fixture.path().join("destination");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&destination).unwrap();
    let link = source.join("link");
    symlink("target", &link).unwrap();
    fs::write(destination.join("link"), b"existing").unwrap();
    let cancel = Cancellation::default();
    let directory = LinuxFileSystem::new(None)
        .prepare_move_destination(&destination, &cancel)
        .unwrap();
    let error = concrete(&link)
        .recreate(directory.as_ref(), OsStr::new("link"), None, &cancel)
        .unwrap_err();
    assert_eq!(error.kind, io::ErrorKind::AlreadyExists, "{error:?}");
    assert_eq!(fs::read_link(&link).unwrap(), Path::new("target"));
    assert_eq!(fs::read(destination.join("link")).unwrap(), b"existing");
    assert!(private_names(&destination).is_empty());
}

#[test]
fn recreation_with_consent_keeps_the_replaced_file_in_recovery() {
    let fixture = fixture();
    let source = fixture.path().join("source");
    let destination = fixture.path().join("destination");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&destination).unwrap();
    let link = source.join("link");
    symlink("target", &link).unwrap();
    fs::write(destination.join("link"), b"displaced").unwrap();
    let cancel = Cancellation::default();
    let directory = LinuxFileSystem::new(None)
        .prepare_move_destination(&destination, &cancel)
        .unwrap();
    if !directory.capabilities().link_replacement {
        eprintln!("SKIP link replacement: the fixture filesystem is not ext");
        return;
    }
    let target = directory
        .prepare_target(OsStr::new("link"), &cancel)
        .unwrap()
        .unwrap();
    let outcome = concrete(&link)
        .recreate(
            directory.as_ref(),
            OsStr::new("link"),
            Some((target, TransferReplacementPolicy::RecoverableCurrentEntry)),
            &cancel,
        )
        .unwrap();
    let TransferNativeMoveOutcome::Moved { recovery, .. } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(recovery.len(), 1);
    assert_eq!(fs::read(&recovery[0].path).unwrap(), b"displaced");
    assert_eq!(
        fs::read_link(destination.join("link")).unwrap(),
        Path::new("target")
    );
    assert!(fs::symlink_metadata(&link).is_err());
}

#[test]
fn same_filesystem_move_replaces_a_consented_file_and_keeps_it() {
    let fixture = fixture();
    let source = fixture.path().join("source");
    let destination = fixture.path().join("destination");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&destination).unwrap();
    let link = source.join("link");
    symlink("elsewhere", &link).unwrap();
    fs::write(destination.join("link"), b"displaced").unwrap();
    let cancel = Cancellation::default();
    let filesystem = LinuxFileSystem::new(None);
    let directory = filesystem
        .prepare_move_destination(&destination, &cancel)
        .unwrap();
    let PreparedTransferMoveEntry::Ordinary(prepared) = filesystem
        .prepare_move_source_with_links(&link, CopyLinkPolicy::Preserve, &cancel)
        .unwrap()
    else {
        panic!("a preserved link is moved itself");
    };
    if !directory.supports_native_move_replacement(prepared.source.entry().identity) {
        eprintln!("SKIP native link replacement: unqualified fixture filesystem");
        return;
    }
    let target = directory
        .prepare_target(OsStr::new("link"), &cancel)
        .unwrap()
        .unwrap();
    let outcome = prepared
        .capture
        .try_native_move(
            directory.as_ref(),
            OsStr::new("link"),
            Some((target, TransferReplacementPolicy::RecoverableCurrentEntry)),
            &cancel,
        )
        .unwrap();
    let TransferNativeMoveOutcome::Moved { recovery, .. } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(recovery.len(), 1);
    assert_eq!(fs::read(&recovery[0].path).unwrap(), b"displaced");
    assert_eq!(
        fs::read_link(destination.join("link")).unwrap(),
        Path::new("elsewhere")
    );
    assert!(fs::symlink_metadata(&link).is_err());
}

#[test]
fn follow_links_projects_a_file_link_as_its_target_and_removes_only_the_link() {
    let fixture = fixture();
    let target = fixture.path().join("target");
    fs::write(&target, b"target data").unwrap();
    let link = fixture.path().join("link");
    symlink("target", &link).unwrap();
    let cancel = Cancellation::default();
    let prepared = LinuxFileSystem::new(None)
        .prepare_move_source_with_links(&link, CopyLinkPolicy::FollowLinks, &cancel)
        .unwrap();
    let midnight_core::PreparedTransferMoveEntry::DirectoryLink {
        mut source,
        capture,
    } = prepared
    else {
        panic!("a followed link is projected with a capture of the link alone");
    };
    // The projection reads the target at the link's path; the capture holds the link.
    assert_eq!(source.entry().item.kind, EntryKind::File);
    assert_eq!(source.entry().item.path, link);
    assert_eq!(capture.entry().item.path, link);
    assert_eq!(
        source.native_original_identity(),
        Some(capture.entry().identity)
    );
    let mut buffer = [0u8; 64];
    let read = source.read_chunk(&mut buffer, &cancel).unwrap();
    assert_eq!(&buffer[..read], b"target data");
    drop(source);
    let removed = capture.remove_original(&cancel).unwrap();
    assert!(
        matches!(
            removed,
            midnight_core::TransferDirectoryLinkRemoval::Removed { error: None, .. }
        ),
        "{removed:?}"
    );
    assert!(fs::symlink_metadata(&link).is_err(), "the link is removed");
    assert_eq!(
        fs::read(&target).unwrap(),
        b"target data",
        "its target is kept"
    );
    assert!(private_names(fixture.path()).is_empty());
}

#[test]
fn follow_links_moves_a_link_it_cannot_follow_as_the_link_itself() {
    let fixture = fixture();
    let link = fixture.path().join("dangling");
    symlink("missing", &link).unwrap();
    let prepared = LinuxFileSystem::new(None)
        .prepare_move_source_with_links(
            &link,
            CopyLinkPolicy::FollowLinks,
            &Cancellation::default(),
        )
        .unwrap();
    let midnight_core::PreparedTransferMoveEntry::Ordinary(prepared) = prepared else {
        panic!("a link that cannot be followed is moved itself");
    };
    assert_eq!(prepared.source.entry().item.kind, EntryKind::Symlink);
    assert_eq!(
        prepared.source.link_not_followed().as_deref(),
        Some("its target does not exist")
    );
    assert_eq!(fs::read_link(&link).unwrap(), Path::new("missing"));
}

#[test]
fn fifo_move_renames_or_recreates_the_pipe_itself() {
    use std::os::unix::fs::FileTypeExt;

    let fixture = fixture();
    let destination = fixture.path().join("destination");
    fs::create_dir(&destination).unwrap();
    let filesystem = LinuxFileSystem::new(None);
    let cancel = Cancellation::default();
    let directory = filesystem
        .prepare_move_destination(&destination, &cancel)
        .unwrap();
    for name in ["rename", "recreate"] {
        let pipe = fixture.path().join(name);
        rustix::fs::mkfifoat(CWD, &pipe, Mode::RUSR | Mode::WUSR).unwrap();
        let outcome = if name == "rename" {
            let PreparedTransferMoveEntry::Ordinary(prepared) = filesystem
                .prepare_move_source_with_links(&pipe, CopyLinkPolicy::FollowLinks, &cancel)
                .unwrap()
            else {
                panic!("a pipe is moved itself");
            };
            prepared
                .capture
                .try_native_move(directory.as_ref(), OsStr::new(name), None, &cancel)
        } else {
            concrete(&pipe).recreate(directory.as_ref(), OsStr::new(name), None, &cancel)
        }
        .unwrap();
        assert!(
            matches!(&outcome, TransferNativeMoveOutcome::Moved { .. }),
            "{outcome:?}"
        );
        assert!(!pipe.exists());
        assert!(
            fs::symlink_metadata(destination.join(name))
                .unwrap()
                .file_type()
                .is_fifo()
        );
    }
    assert!(private_names(fixture.path()).is_empty());
    assert!(private_names(&destination).is_empty());
}
