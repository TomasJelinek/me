use crate::LinuxFileSystem;
use midnight_core::{
    Cancellation, DeleteCompletion, DeleteMode, EntryKind, FsError, MutationService,
    PreparedMutation, RenameCompletion,
};
use std::{
    ffi::{OsStr, OsString},
    fs,
    io::ErrorKind,
    os::unix::{ffi::OsStringExt, fs::symlink},
    path::{Path, PathBuf},
};

/// The destination of a rename that completed without leaving staging behind.
fn renamed_cleanly(result: Result<RenameCompletion, FsError>) -> PathBuf {
    let completion = result.unwrap();
    assert!(completion.residue.is_none(), "{:?}", completion.residue);
    completion.destination
}

/// Asserts a deletion that completed without leaving staging behind.
fn deleted_cleanly(result: Result<DeleteCompletion, FsError>) {
    let completion = result.unwrap();
    assert!(completion.residue.is_none(), "{:?}", completion.residue);
}

#[test]
fn rename_keeps_raw_bytes_unicode_and_native_backslashes_without_overwriting() {
    let fixture = tempfile::tempdir().unwrap();
    let original = fixture
        .path()
        .join(OsString::from_vec(b"raw-\xff.txt".to_vec()));
    fs::write(&original, b"source").unwrap();
    let cancel = Cancellation::default();
    let service = LinuxFileSystem::new(None);
    let prepared = service.prepare(&original, &cancel).unwrap();
    assert_eq!(prepared.item().path, original);
    assert_eq!(prepared.item().kind, EntryKind::File);
    assert_eq!(prepared.item().metadata.size, Some(6));
    let collision = fixture.path().join("occupied");
    fs::write(&collision, b"destination").unwrap();
    assert_eq!(
        prepared
            .rename(OsStr::new("occupied"), &cancel)
            .unwrap_err()
            .kind,
        ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(&original).unwrap(), b"source");
    assert_eq!(fs::read(&collision).unwrap(), b"destination");
    let renamed = renamed_cleanly(prepared.rename(OsStr::new("文档 👩🏽‍💻\\literal.txt"), &cancel));
    assert_eq!(fs::read(&renamed).unwrap(), b"source");
    assert!(!original.exists());
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 2);
}

#[test]
fn rename_case_only_and_same_name_use_native_semantics() {
    let fixture = tempfile::tempdir().unwrap();
    let original = fixture.path().join("Case.txt");
    fs::write(&original, b"case").unwrap();
    let cancel = Cancellation::default();
    let service = LinuxFileSystem::new(None);
    let prepared = service.prepare(&original, &cancel).unwrap();
    assert_eq!(
        renamed_cleanly(prepared.rename(OsStr::new("Case.txt"), &cancel)),
        original
    );
    let renamed = renamed_cleanly(prepared.rename(OsStr::new("case.txt"), &cancel));
    assert_eq!(fs::read(renamed).unwrap(), b"case");
    assert!(!original.exists());
}

#[test]
fn invalid_basename_and_root_inputs_leave_source_intact() {
    let fixture = tempfile::tempdir().unwrap();
    let original = fixture.path().join("source");
    fs::write(&original, b"source").unwrap();
    let cancel = Cancellation::default();
    let service = LinuxFileSystem::new(None);
    let prepared = service.prepare(&original, &cancel).unwrap();
    for name in ["", ".", "..", "a/b", "/absolute", "nul\0tail"] {
        assert_eq!(
            prepared.rename(OsStr::new(name), &cancel).unwrap_err().kind,
            ErrorKind::InvalidInput,
            "accepted invalid basename {name:?}"
        );
    }
    for path in [
        Path::new("/"),
        Path::new("/tmp/.."),
        Path::new("."),
        Path::new(""),
    ] {
        assert!(service.prepare(path, &cancel).is_err());
    }
    assert_eq!(fs::read(original).unwrap(), b"source");
}

#[test]
fn changed_source_or_parent_identity_never_mutates_replacement() {
    let fixture = tempfile::tempdir().unwrap();
    let parent = fixture.path().join("parent");
    fs::create_dir(&parent).unwrap();
    let original = parent.join("source");
    fs::write(&original, b"source").unwrap();
    let cancel = Cancellation::default();
    let service = LinuxFileSystem::new(None);
    let prepared = service.prepare(&original, &cancel).unwrap();
    fs::remove_file(&original).unwrap();
    fs::write(&original, b"replacement").unwrap();
    assert!(prepared.rename(OsStr::new("renamed"), &cancel).is_err());
    assert!(
        prepared
            .delete(DeleteMode::Permanent, &cancel, &mut |_| {})
            .is_err()
    );
    assert_eq!(fs::read(&original).unwrap(), b"replacement");
    let prepared = service.prepare(&original, &cancel).unwrap();
    fs::rename(&parent, fixture.path().join("moved-parent")).unwrap();
    fs::create_dir(&parent).unwrap();
    fs::write(&original, b"new parent content").unwrap();
    assert!(
        prepared
            .delete(DeleteMode::Permanent, &cancel, &mut |_| {})
            .is_err()
    );
    assert_eq!(fs::read(original).unwrap(), b"new parent content");
    assert_eq!(
        fs::read(fixture.path().join("moved-parent/source")).unwrap(),
        b"replacement"
    );
}

#[test]
fn permanent_delete_recurses_and_never_follows_directory_or_dangling_links() {
    let fixture = tempfile::tempdir().unwrap();
    let outside = fixture.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), b"keep").unwrap();
    let tree = fixture.path().join("tree");
    fs::create_dir_all(tree.join("child/deeper")).unwrap();
    fs::write(tree.join("child/deeper/file"), b"delete").unwrap();
    symlink(&outside, tree.join("link")).unwrap();
    symlink(fixture.path().join("missing"), tree.join("dangling")).unwrap();
    let cancel = Cancellation::default();
    let prepared = LinuxFileSystem::new(None).prepare(&tree, &cancel).unwrap();
    let mut progress = Vec::new();
    deleted_cleanly(
        prepared.delete(DeleteMode::Permanent, &cancel, &mut |path| {
            progress.push(path.to_owned());
        }),
    );
    assert!(!tree.exists());
    assert_eq!(fs::read(outside.join("keep")).unwrap(), b"keep");
    assert_eq!(progress.len(), 6);
    assert_eq!(progress.last(), Some(&tree));
    assert!(progress.iter().all(|path| path.starts_with(&tree)));
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 1);
}

#[test]
fn deleting_top_directory_symlink_only_unlinks_that_symlink() {
    let fixture = tempfile::tempdir().unwrap();
    let target = fixture.path().join("target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("keep"), b"keep").unwrap();
    let link = fixture.path().join("link");
    symlink(&target, &link).unwrap();
    let cancel = Cancellation::default();
    let prepared = LinuxFileSystem::new(None).prepare(&link, &cancel).unwrap();
    assert!(matches!(
        prepared.item().kind,
        EntryKind::Symlink | EntryKind::DirectoryLink
    ));
    deleted_cleanly(prepared.delete(DeleteMode::Permanent, &cancel, &mut |_| {}));
    assert!(!link.exists());
    assert_eq!(fs::read(target.join("keep")).unwrap(), b"keep");
}

#[test]
fn cancellation_before_mutation_has_no_effect_and_partial_delete_restores_remaining_tree() {
    let fixture = tempfile::tempdir().unwrap();
    let tree = fixture.path().join("tree");
    fs::create_dir(&tree).unwrap();
    for name in ["a", "b", "c"] {
        fs::write(tree.join(name), name).unwrap();
    }
    let cancel = Cancellation::default();
    let service = LinuxFileSystem::new(None);
    let prepared = service.prepare(&tree, &cancel).unwrap();
    cancel.cancel();
    assert_eq!(
        prepared
            .rename(OsStr::new("renamed"), &cancel)
            .unwrap_err()
            .kind,
        ErrorKind::Interrupted
    );
    assert_eq!(
        prepared
            .delete(DeleteMode::Permanent, &cancel, &mut |_| {})
            .unwrap_err()
            .kind,
        ErrorKind::Interrupted
    );
    assert_eq!(fs::read_dir(&tree).unwrap().count(), 3);
    let cancel = Cancellation::default();
    let mut count = 0;
    assert_eq!(
        prepared
            .delete(DeleteMode::Permanent, &cancel, &mut |_| {
                count += 1;
                cancel.cancel();
            })
            .unwrap_err()
            .kind,
        ErrorKind::Interrupted
    );
    assert_eq!(count, 1);
    assert_eq!(fs::read_dir(tree).unwrap().count(), 2);
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 1);
}

#[test]
fn rename_supports_native_paths_longer_than_260_bytes() {
    let fixture = tempfile::tempdir().unwrap();
    let mut parent = fixture.path().to_owned();
    for i in 0..8 {
        parent.push(format!("level-{i}-{}", "long".repeat(10)));
    }
    fs::create_dir_all(&parent).unwrap();
    let source = parent.join("source");
    fs::write(&source, b"long path").unwrap();
    let cancel = Cancellation::default();
    let prepared = LinuxFileSystem::new(None)
        .prepare(&source, &cancel)
        .unwrap();
    let destination = renamed_cleanly(prepared.rename(OsStr::new("renamed"), &cancel));
    assert_eq!(fs::read(destination).unwrap(), b"long path");
}

#[test]
fn trash_preserves_raw_paths_and_complete_directories_in_private_isolated_storage() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = tempfile::tempdir().unwrap();
    let trash = fixture.path().join("data/Trash");
    let source = fixture
        .path()
        .join(OsString::from_vec(b"raw-\xff %\n".to_vec()));
    fs::create_dir(&source).unwrap();
    fs::write(source.join("inside"), b"recoverable").unwrap();
    let cancel = Cancellation::default();
    let prepared = super::Prepared::new(&source, Some(trash.clone()), &cancel).unwrap();
    let mut progress = Vec::new();
    deleted_cleanly(prepared.delete(DeleteMode::Trash, &cancel, &mut |path| {
        progress.push(path.to_owned())
    }));
    assert!(!source.exists());
    assert_eq!(progress.as_slice(), std::slice::from_ref(&source));
    for directory in [&trash, &trash.join("files"), &trash.join("info")] {
        assert_eq!(
            fs::metadata(directory).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
    let entries = fs::read_dir(trash.join("files"))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        fs::read(entries[0].path().join("inside")).unwrap(),
        b"recoverable"
    );
    let mut info_name = entries[0].file_name();
    info_name.push(".trashinfo");
    let info = fs::read_to_string(trash.join("info").join(info_name)).unwrap();
    assert!(info.starts_with("[Trash Info]\nPath=/"));
    assert!(info.contains("/raw-%FF%20%25%0A\nDeletionDate="));
    let date = info
        .lines()
        .find_map(|line| line.strip_prefix("DeletionDate="))
        .unwrap();
    assert!(chrono::NaiveDateTime::parse_from_str(date, "%Y-%m-%dT%H:%M:%S").is_ok());
    assert_eq!(fs::read_dir(trash.join("info")).unwrap().count(), 1);
}

#[test]
fn trash_labels_never_split_a_unicode_character() {
    let fixture = tempfile::tempdir().unwrap();
    let trash = fixture.path().join("data/Trash");
    // "í" occupies bytes 32 and 33; a raw 32-byte cut would leave invalid UTF-8.
    let report = fixture.path().join("Výroční_zpráva_2026_finální_verze.pdf");
    fs::write(&report, b"report").unwrap();
    let mut raw = vec![b'r'; 31];
    raw.extend_from_slice(&[0xff, 0xfe, b'x']);
    let raw = fixture.path().join(OsString::from_vec(raw));
    fs::write(&raw, b"raw").unwrap();
    let cancel = Cancellation::default();
    for path in [&report, &raw] {
        deleted_cleanly(
            super::Prepared::new(path, Some(trash.clone()), &cancel)
                .unwrap()
                .delete(DeleteMode::Trash, &cancel, &mut |_| {}),
        );
    }
    let labels: Vec<OsString> = fs::read_dir(trash.join("files"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(labels.len(), 2);
    assert!(labels.iter().any(|label| {
        label
            .to_str()
            .is_some_and(|label| label.starts_with("Výroční_zpráva_2026_fináln-"))
    }));
    // Names that are not UTF-8 keep their first 32 raw bytes.
    assert!(labels.iter().any(|label| {
        let bytes = label.as_encoded_bytes();
        bytes.starts_with(&[b'r'; 31]) && bytes[31..].starts_with(&[0xff, b'-'])
    }));
}

#[test]
fn trash_never_overwrites_an_earlier_copy_of_the_same_name() {
    let fixture = tempfile::tempdir().unwrap();
    let trash = fixture.path().join("Trash");
    let source = fixture.path().join("same-name");
    let cancel = Cancellation::default();
    for content in [b"first", b"other"] {
        fs::write(&source, content).unwrap();
        deleted_cleanly(
            super::Prepared::new(&source, Some(trash.clone()), &cancel)
                .unwrap()
                .delete(DeleteMode::Trash, &cancel, &mut |_| {}),
        );
    }
    let mut contents = fs::read_dir(trash.join("files"))
        .unwrap()
        .map(|entry| fs::read(entry.unwrap().path()).unwrap())
        .collect::<Vec<_>>();
    contents.sort();
    assert_eq!(contents, [b"first", b"other"]);
    assert_eq!(fs::read_dir(trash.join("info")).unwrap().count(), 2);
}

/// Properties renames a write-protected folder of the user's as Rename does: its private
/// staging needs owner write on the folder (its `..` entry changes), which it gets for
/// the rename only, and the folder keeps its own mode, or the mode the edit sets.
#[test]
fn a_metadata_rename_moves_an_owned_write_protected_folder_and_keeps_its_mode() {
    use midnight_core::{MetadataPatch, TimeEdit};
    use std::os::unix::fs::PermissionsExt;
    if rustix::process::geteuid().is_root() {
        eprintln!("SKIP: permissions do not apply to the superuser");
        return;
    }
    let fixture = tempfile::tempdir().unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o7777;
    let cancel = Cancellation::default();
    for (patch, expected) in [
        (MetadataPatch::default(), 0o555),
        (
            MetadataPatch {
                unix_mask: 0o777,
                unix_value: 0o500,
                modified: TimeEdit::Keep,
                ..MetadataPatch::default()
            },
            0o500,
        ),
    ] {
        let folder = fixture.path().join("protected");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("inside"), b"kept").unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
        let prepared = LinuxFileSystem::new(None)
            .prepare(&folder, &cancel)
            .unwrap();
        let outcome = prepared.edit_metadata(&patch, Some(OsStr::new("renamed")), &cancel);
        let renamed = fixture.path().join("renamed");
        assert!(outcome.error.is_none(), "{outcome:?}");
        assert!(outcome.changes.renamed, "{outcome:?}");
        assert_eq!(outcome.current_path, renamed);
        assert!(!folder.exists());
        assert_eq!(fs::read(renamed.join("inside")).unwrap(), b"kept");
        assert_eq!(mode(&renamed), expected);
        fs::set_permissions(&renamed, fs::Permissions::from_mode(0o755)).unwrap();
        fs::remove_dir_all(&renamed).unwrap();
    }
}

/// Without fchmodat2 (kernels before 6.6) Properties still gives an owned file or folder
/// without read permission (`chmod 000`) a readable mode back, as `chmod` does.
#[test]
fn permissions_change_on_an_unreadable_entry_without_fchmodat2() {
    use midnight_core::{MetadataPatch, TimeEdit};
    use std::os::unix::fs::PermissionsExt;
    if rustix::process::geteuid().is_root() {
        eprintln!("SKIP: permissions do not apply to the superuser");
        return;
    }
    let fixture = tempfile::tempdir().unwrap();
    let file = fixture.path().join("locked.txt");
    fs::write(&file, b"kept").unwrap();
    let folder = fixture.path().join("locked");
    fs::create_dir(&folder).unwrap();
    let cancel = Cancellation::default();
    for (path, wanted) in [(&file, 0o644), (&folder, 0o755)] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
        let prepared = LinuxFileSystem::new(None).prepare(path, &cancel).unwrap();
        let patch = MetadataPatch {
            unix_mask: 0o777,
            unix_value: wanted,
            modified: TimeEdit::Keep,
            ..MetadataPatch::default()
        };
        super::metadata::NO_FCHMODAT2.set(true);
        let outcome = prepared.edit_metadata(&patch, None, &cancel);
        let injected = super::metadata::NO_FCHMODAT2.take();
        let mode = fs::metadata(path).unwrap().permissions().mode() & 0o7777;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(!injected, "the permission change was attempted");
        assert!(outcome.error.is_none(), "{outcome:?}");
        assert!(outcome.changes.permissions, "{outcome:?}");
        assert_eq!(mode, wanted, "{}", path.display());
    }
}

/// The metadata's name in info/ is flushed (its folder synced) before the item moves
/// into files/, so a crash after the move never leaves a trashed item without metadata.
#[test]
fn trash_flushes_the_name_of_its_metadata_before_the_move() {
    let fixture = tempfile::tempdir().unwrap();
    let trash = fixture.path().join("Trash");
    let source = fixture.path().join("flushed");
    fs::write(&source, b"flushed").unwrap();
    let cancel = Cancellation::default();
    let prepared = super::Prepared::new(&source, Some(trash.clone()), &cancel).unwrap();
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let observed = seen.clone();
    let files = trash.join("files");
    deleted_cleanly(super::trash::observe::synced_folders(
        move |folder| {
            let metadata = fs::read_dir(folder).unwrap().count();
            let trashed = fs::read_dir(&files).unwrap().count();
            observed
                .borrow_mut()
                .push((folder.to_owned(), metadata, trashed));
        },
        || prepared.delete(DeleteMode::Trash, &cancel, &mut |_| {}),
    ));
    // info/ held the metadata, and files/ nothing yet, when info/ was synced.
    assert_eq!(*seen.borrow(), [(trash.join("info"), 1, 0)]);
    assert!(!source.exists());
    assert_eq!(fs::read_dir(trash.join("files")).unwrap().count(), 1);
}

#[test]
fn unavailable_or_symlinked_trash_never_falls_back_to_permanent_deletion() {
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("source");
    fs::write(&source, b"keep").unwrap();
    let cancel = Cancellation::default();
    let missing = super::Prepared::new(&source, None, &cancel).unwrap();
    assert_eq!(
        missing
            .delete(DeleteMode::Trash, &cancel, &mut |_| {})
            .unwrap_err()
            .kind,
        ErrorKind::Unsupported
    );
    let outside = fixture.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let trash = fixture.path().join("Trash");
    symlink(&outside, &trash).unwrap();
    let prepared = super::Prepared::new(&source, Some(trash), &cancel).unwrap();
    assert!(
        prepared
            .delete(DeleteMode::Trash, &cancel, &mut |_| {})
            .is_err()
    );
    assert_eq!(fs::read(&source).unwrap(), b"keep");
    assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
}

#[test]
fn public_world_writable_trash_is_rejected_without_changing_its_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("source");
    fs::write(&source, b"keep").unwrap();
    let trash = fixture.path().join("Trash");
    fs::create_dir(&trash).unwrap();
    fs::set_permissions(&trash, fs::Permissions::from_mode(0o777)).unwrap();
    let cancel = Cancellation::default();
    let prepared = super::Prepared::new(&source, Some(trash.clone()), &cancel).unwrap();
    assert!(
        prepared
            .delete(DeleteMode::Trash, &cancel, &mut |_| {})
            .is_err()
    );
    assert_eq!(fs::read(source).unwrap(), b"keep");
    assert_eq!(
        fs::metadata(&trash).unwrap().permissions().mode() & 0o777,
        0o777
    );
    assert_eq!(fs::read_dir(trash).unwrap().count(), 0);
}

#[test]
fn rollback_collision_preserves_both_replacement_and_recoverable_staged_entry() {
    // A cancelled change, or a rename refused by an existing name, whose original
    // name another program recreated before restoration.
    for kind in [ErrorKind::Interrupted, ErrorKind::AlreadyExists] {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("source");
        fs::write(&source, b"selected").unwrap();
        let cancel = Cancellation::default();
        let prepared = super::Prepared::new(&source, None, &cancel).unwrap();
        let staged = super::Staged::create(&prepared).unwrap();
        staged.capture(&prepared, &cancel).unwrap();
        fs::write(&source, b"replacement").unwrap();
        let failure = staged.restore(&prepared, super::error(&source, kind, "refused"));
        assert_eq!(fs::read(&source).unwrap(), b"replacement");
        let recovery = staged.path.join(super::STAGED_NAME);
        assert_eq!(fs::read(&recovery).unwrap(), b"selected");
        assert!(failure.message.contains(recovery.to_str().unwrap()));
        // Neither a conflict prompt nor a quiet cancellation may hide that location.
        assert_eq!(failure.kind, ErrorKind::Other, "{kind:?}: {failure:?}");
    }
}

#[test]
fn staged_identity_is_checked_before_any_unlink() {
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("source");
    fs::write(&source, b"selected").unwrap();
    let cancel = Cancellation::default();
    let prepared = super::Prepared::new(&source, None, &cancel).unwrap();
    let staged = super::Staged::create(&prepared).unwrap();
    staged.capture(&prepared, &cancel).unwrap();
    let staged_path = staged.path.join(super::STAGED_NAME);
    fs::rename(&staged_path, staged.path.join("saved")).unwrap();
    fs::write(&staged_path, b"replacement").unwrap();
    assert!(
        super::tree::delete(
            &staged.directory,
            prepared.identity,
            &source,
            &cancel,
            &mut |_| {},
            &mut |failure| Err(failure.error)
        )
        .is_err()
    );
    assert_eq!(fs::read(staged_path).unwrap(), b"replacement");
    assert_eq!(fs::read(staged.path.join("saved")).unwrap(), b"selected");
}

#[test]
fn cross_filesystem_trash_returns_unsupported_and_keeps_source() {
    use std::os::unix::fs::MetadataExt;
    let mut first = None;
    let mut pair = None;
    for parent in [
        std::env::temp_dir(),
        "/dev/shm".into(),
        "/tmp".into(),
        "/var/tmp".into(),
    ] {
        // Canonical parents also avoid symlink ancestors rejected by mutation setup.
        let Ok(parent) = fs::canonicalize(parent) else {
            continue;
        };
        let Ok(candidate) = tempfile::Builder::new()
            .prefix("midnight-cross-filesystem-")
            .tempdir_in(parent)
        else {
            continue;
        };
        let device = fs::metadata(candidate.path()).unwrap().dev();
        if let Some((fixture, previous_device)) = first.take() {
            if previous_device != device {
                pair = Some((fixture, candidate));
                break;
            }
            first = Some((fixture, previous_device));
        } else {
            first = Some((candidate, device));
        }
    }
    let Some((fixture, separate)) = pair else {
        eprintln!(
            "SKIP cross_filesystem_trash: no two writable distinct filesystems among \
             the configured temporary directory, /dev/shm, /tmp and /var/tmp"
        );
        return;
    };
    assert_ne!(
        fs::metadata(fixture.path()).unwrap().dev(),
        fs::metadata(separate.path()).unwrap().dev(),
        "fixture needs a second filesystem"
    );
    eprintln!("QUALIFIED cross_filesystem_trash: owned fixtures are on distinct filesystems");
    let source = fixture.path().join("source");
    fs::write(&source, b"keep").unwrap();
    let cancel = Cancellation::default();
    let trash = separate.path().join("Trash");
    let prepared = super::Prepared::new(&source, Some(trash.clone()), &cancel).unwrap();
    assert_eq!(
        prepared
            .delete(DeleteMode::Trash, &cancel, &mut |_| {})
            .unwrap_err()
            .kind,
        ErrorKind::Unsupported
    );
    assert_eq!(fs::read(source).unwrap(), b"keep");
    assert_eq!(fs::read_dir(trash.join("info")).unwrap().count(), 0);
    assert_eq!(fs::read_dir(trash.join("files")).unwrap().count(), 0);
}

#[test]
fn cancelled_trash_creates_nothing_and_trash_cannot_contain_itself() {
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("source");
    fs::create_dir(&source).unwrap();
    let cancel = Cancellation::default();
    let trash = source.join("data/Trash");
    let prepared = super::Prepared::new(&source, Some(trash.clone()), &cancel).unwrap();
    cancel.cancel();
    assert_eq!(
        prepared
            .delete(DeleteMode::Trash, &cancel, &mut |_| {})
            .unwrap_err()
            .kind,
        ErrorKind::Interrupted
    );
    assert!(!trash.exists());
    let cancel = Cancellation::default();
    assert_eq!(
        prepared
            .delete(DeleteMode::Trash, &cancel, &mut |_| {})
            .unwrap_err()
            .kind,
        ErrorKind::InvalidInput
    );
    assert!(source.is_dir());
    assert_eq!(fs::read_dir(source).unwrap().count(), 0);
}

#[test]
fn symlinked_trash_files_and_info_directories_are_rejected() {
    use std::os::unix::fs::PermissionsExt;
    for child in ["files", "info"] {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("source");
        fs::write(&source, b"keep").unwrap();
        let trash = fixture.path().join("Trash");
        fs::create_dir(&trash).unwrap();
        fs::set_permissions(&trash, fs::Permissions::from_mode(0o700)).unwrap();
        let outside = fixture.path().join("outside");
        fs::create_dir(&outside).unwrap();
        symlink(&outside, trash.join(child)).unwrap();
        let cancel = Cancellation::default();
        let prepared = super::Prepared::new(&source, Some(trash), &cancel).unwrap();
        assert!(
            prepared
                .delete(DeleteMode::Trash, &cancel, &mut |_| {})
                .is_err()
        );
        assert_eq!(fs::read(source).unwrap(), b"keep");
        assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
    }
}

#[test]
fn trash_infrastructure_is_rejected_before_reserving_metadata_or_staging() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    for child in ["info", "files"] {
        let fixture = tempfile::tempdir().unwrap();
        let trash = fixture.path().join("Trash");
        for path in [&trash, &trash.join("files"), &trash.join("info")] {
            fs::create_dir(path).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let payload = trash.join("files/kept");
        let metadata = trash.join("info/kept.trashinfo");
        fs::write(&payload, b"recoverable payload").unwrap();
        fs::write(
            &metadata,
            b"[Trash Info]\nPath=/original\nDeletionDate=2026-11-05T12:00:00\n",
        )
        .unwrap();
        let original_metadata = fs::read(&metadata).unwrap();
        let source = trash.join(child);
        let original_identity = fs::metadata(&source).unwrap();
        let cancel = Cancellation::default();
        let prepared = super::Prepared::new(&source, Some(trash.clone()), &cancel).unwrap();
        let mut progress = Vec::new();
        let failure = prepared
            .delete(DeleteMode::Trash, &cancel, &mut |path| {
                progress.push(path.to_owned())
            })
            .unwrap_err();
        assert_eq!(failure.kind, ErrorKind::InvalidInput);
        assert!(failure.message.contains("trash infrastructure"));
        let retained_identity = fs::metadata(&source).unwrap();
        assert_eq!(retained_identity.dev(), original_identity.dev());
        assert_eq!(retained_identity.ino(), original_identity.ino());
        assert_eq!(fs::read(&payload).unwrap(), b"recoverable payload");
        assert_eq!(fs::read(&metadata).unwrap(), original_metadata);
        assert_eq!(fs::read_dir(trash.join("files")).unwrap().count(), 1);
        assert_eq!(fs::read_dir(trash.join("info")).unwrap().count(), 1);
        assert_eq!(fs::read_dir(&trash).unwrap().count(), 2);
        assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 1);
        assert!(progress.is_empty());
    }
}

#[test]
fn deep_tree_uses_native_limits_without_a_small_application_depth_limit() {
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("tree");
    let mut deepest = source.clone();
    for _ in 0..256 {
        deepest.push("d");
    }
    fs::create_dir_all(&deepest).unwrap();
    fs::write(deepest.join("file"), b"deep").unwrap();
    let cancel = Cancellation::default();
    let prepared = LinuxFileSystem::new(None)
        .prepare(&source, &cancel)
        .unwrap();
    let mut count = 0;
    deleted_cleanly(prepared.delete(DeleteMode::Permanent, &cancel, &mut |_| count += 1));
    assert_eq!(count, 258);
    assert!(!source.exists());
}

#[test]
fn special_files_are_pinned_without_opening_their_contents() {
    let fixture = tempfile::tempdir().unwrap();
    let fifo = fixture.path().join("pipe");
    rustix::fs::mkfifoat(rustix::fs::CWD, &fifo, rustix::fs::Mode::RWXU).unwrap();
    let cancel = Cancellation::default();
    let prepared = LinuxFileSystem::new(None).prepare(&fifo, &cancel).unwrap();
    assert_eq!(prepared.item().kind, EntryKind::Other);
    deleted_cleanly(prepared.delete(DeleteMode::Permanent, &cancel, &mut |_| {}));
    assert!(!fifo.exists());
}

#[test]
fn xdg_trash_location_uses_only_absolute_environment_paths() {
    let home = Path::new("/home/person");
    assert_eq!(
        super::trash::home_trash(Some(home), Some("/data".into())),
        Some("/data/Trash".into())
    );
    for value in [None, Some("".into()), Some("relative".into())] {
        assert_eq!(
            super::trash::home_trash(Some(home), value),
            Some("/home/person/.local/share/Trash".into())
        );
    }
    assert_eq!(super::trash::home_trash(None, None), None);
}

/// The Trash check before a Trash delete follows what the move does: the home trash on
/// the entry's filesystem (its nearest existing folder decides where a move creates the
/// rest), nothing else. A filesystem without it is named by its top folder.
#[test]
fn a_trash_is_the_home_trash_on_the_entrys_filesystem() {
    use midnight_core::TrashSupport;
    use rustix::fs::FileType;
    let filesystem: std::collections::HashMap<&str, (u64, FileType)> = [
        ("/", (1, FileType::Directory)),
        ("/home", (1, FileType::Directory)),
        ("/home/me", (1, FileType::Directory)),
        ("/home/me/.local", (1, FileType::Directory)),
        ("/home/me/.local/share", (1, FileType::Directory)),
        ("/home/me/docs", (1, FileType::Directory)),
        ("/home/linked", (1, FileType::Symlink)),
        ("/run", (5, FileType::Directory)),
        ("/run/user", (5, FileType::Directory)),
        ("/run/user/1000", (7, FileType::Directory)),
        ("/run/user/1000/work", (7, FileType::Directory)),
    ]
    .into_iter()
    .collect();
    let stat = |path: &Path| filesystem.get(path.to_str().unwrap()).copied();
    let support = |root: Option<&str>, folder: &str, device| {
        super::trash::support_with(root.map(Path::new), Path::new(folder), device, &stat)
    };
    let home = Some("/home/me/.local/share/Trash");
    // Not created yet: a move creates it in ~/.local/share, on the home filesystem.
    assert_eq!(support(home, "/home/me/docs", 1), TrashSupport::Available);
    assert_eq!(
        support(home, "/run/user/1000/work", 7),
        TrashSupport::Unavailable("There is no Trash on /run/user/1000".into())
    );
    assert_eq!(
        support(None, "/home/me/docs", 1),
        TrashSupport::Unavailable("There is no Trash, because the home folder is unknown".into())
    );
    // A link where the trash would be, or nothing at all: the move decides and says why.
    assert_eq!(
        support(Some("/home/linked/Trash"), "/run/user/1000/work", 7),
        TrashSupport::Available
    );
    assert_eq!(
        super::trash::support_with(home.map(Path::new), Path::new("/x"), 9, &|_| None),
        TrashSupport::Available
    );
}

/// The real check: a private home on the fixture's filesystem has a Trash for it; a
/// file on tmpfs `/dev/shm`, another filesystem, has none.
#[test]
fn the_real_check_finds_the_home_trash_only_on_its_own_filesystem() {
    use midnight_core::TrashSupport;
    use std::os::unix::fs::MetadataExt;
    if std::env::var_os("XDG_DATA_HOME").is_some() {
        eprintln!("SKIP: XDG_DATA_HOME chooses the Trash instead of the private home");
        return;
    }
    let fixture = tempfile::tempdir().unwrap();
    let home = fixture.path().join("home");
    fs::create_dir(&home).unwrap();
    let file = fixture.path().join("file.txt");
    fs::write(&file, b"kept").unwrap();
    let service = LinuxFileSystem::new(Some(home.clone()));
    let cancel = Cancellation::default();
    let prepared = service.prepare(&file, &cancel).unwrap();
    assert_eq!(prepared.trash_support(), TrashSupport::Available);
    assert!(!home.join(".local").exists(), "the check creates nothing");
    let device = |path: &Path| fs::metadata(path).map(|metadata| metadata.dev()).ok();
    let shm = Path::new("/dev/shm");
    if !shm.is_dir() || device(shm) == device(fixture.path()) {
        eprintln!("SKIP: /dev/shm is not another filesystem here");
        return;
    }
    let elsewhere = tempfile::tempdir_in(shm).unwrap();
    let file = elsewhere.path().join("elsewhere.txt");
    fs::write(&file, b"kept").unwrap();
    let prepared = service.prepare(&file, &cancel).unwrap();
    match prepared.trash_support() {
        TrashSupport::Unavailable(why) => {
            assert!(why.starts_with("There is no Trash on /"), "{why}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(fs::read(&file).unwrap(), b"kept");
}

#[test]
fn only_the_parent_or_a_directory_on_another_device_is_a_filesystem_root() {
    use rustix::fs::FileType;
    let parent = super::Identity {
        device: 7,
        inode: 2,
        kind: FileType::Directory,
    };
    let entry = |device, kind| super::Identity {
        device,
        inode: 99,
        kind,
    };
    assert!(super::filesystem_root(parent, parent));
    // A Btrfs/bcachefs subvolume root below an ordinary directory.
    assert!(super::filesystem_root(
        entry(8, FileType::Directory),
        parent
    ));
    assert!(!super::filesystem_root(
        entry(7, FileType::Directory),
        parent
    ));
    // Overlayfs without xino reports a per-layer device for every non-directory.
    for kind in [FileType::RegularFile, FileType::Symlink, FileType::Fifo] {
        assert!(!super::filesystem_root(entry(8, kind), parent));
        assert!(!super::filesystem_root(entry(7, kind), parent));
    }
}

fn staging_residue(directory: &Path) -> Vec<OsString> {
    fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.as_encoded_bytes().starts_with(b".midnight-mutation"))
        .collect()
}

fn rename_and_delete_in(directory: &Path) {
    let cancel = Cancellation::default();
    let service = LinuxFileSystem::new(None);
    let original = directory.join("photo.jpg");
    fs::write(&original, b"pixels").unwrap();
    let renamed = renamed_cleanly(
        service
            .prepare(&original, &cancel)
            .unwrap()
            .rename(OsStr::new("photo-2026.jpg"), &cancel),
    );
    assert_eq!(fs::read(&renamed).unwrap(), b"pixels");
    let tree = directory.join("album");
    fs::create_dir_all(tree.join("nested")).unwrap();
    fs::write(tree.join("nested/one.jpg"), b"one").unwrap();
    deleted_cleanly(service.prepare(&tree, &cancel).unwrap().delete(
        DeleteMode::Permanent,
        &cancel,
        &mut |_| {},
    ));
    assert!(!tree.exists());
    assert!(staging_residue(directory).is_empty());
}

#[test]
fn rename_and_permanent_delete_accept_mount_provided_staging_permissions() {
    // vfat/exfat mounted by udisks report 0755 directories and ignore chmod.
    let fixture = tempfile::tempdir().unwrap();
    crate::ownership::simulation::with_mount_mode(0o755, || rename_and_delete_in(fixture.path()));
}

/// The equally-open-parent case compares the staging folder's group with its
/// parent's and requires neither to carry an access ACL; prints SKIP when the
/// fixture is of another group (a set-group-ID ancestor) or carries an access
/// ACL (a default ACL above it).
fn equally_open_parent_supported(directory: &Path, test: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    let group = fs::metadata(directory).unwrap().gid();
    if group != rustix::process::getegid().as_raw() {
        eprintln!("SKIP {test}: the fixture group {group} is not the effective group");
        return false;
    }
    if rustix::fs::getxattr_query(directory, "system.posix_acl_access").is_ok() {
        eprintln!("SKIP {test}: the fixture carries an access ACL");
        return false;
    }
    true
}

#[test]
fn rename_and_permanent_delete_accept_a_stage_as_open_as_its_unprotected_parent() {
    use std::os::unix::fs::PermissionsExt;
    // A share mounted with dir_mode=0777, or vfat/exfat with umask=000: every
    // folder, the staging folder included, is equally open to all users.
    let fixture = tempfile::tempdir().unwrap();
    if !equally_open_parent_supported(fixture.path(), "stages as open as their parent") {
        return;
    }
    fs::set_permissions(fixture.path(), fs::Permissions::from_mode(0o777)).unwrap();
    crate::ownership::simulation::with_mount_mode(0o777, || rename_and_delete_in(fixture.path()));
}

/// A refused staging directory is reported for the selected item, never for the
/// hidden staging directory, which is gone.
fn assert_refused_for(item: &Path, refused: midnight_core::FsError, kind: ErrorKind) {
    assert_eq!(refused.kind, kind, "{refused}");
    assert_eq!(refused.path, item, "{refused}");
    assert!(
        refused.message.starts_with(
            "a private staging folder is needed beside the item, but it cannot be used: "
        ),
        "{refused}"
    );
    assert!(!refused.message.contains(".midnight-mutation"), "{refused}");
}

#[test]
fn a_stage_wider_than_its_parent_is_refused_and_removed() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = tempfile::tempdir().unwrap();
    fs::set_permissions(fixture.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let original = fixture.path().join("photo.jpg");
    fs::write(&original, b"pixels").unwrap();
    let cancel = Cancellation::default();
    let prepared = LinuxFileSystem::new(None)
        .prepare(&original, &cancel)
        .unwrap();
    // New folders of this mount would let every user change what the parent
    // protects.
    crate::ownership::simulation::with_mount_mode(0o777, || {
        for _ in 0..3 {
            let refused = prepared.rename(OsStr::new("renamed.jpg"), &cancel);
            assert_refused_for(&original, refused.unwrap_err(), ErrorKind::Unsupported);
            let refused = prepared.delete(DeleteMode::Permanent, &cancel, &mut |_| {});
            assert_refused_for(&original, refused.unwrap_err(), ErrorKind::Unsupported);
        }
    });
    assert_eq!(fs::read(&original).unwrap(), b"pixels");
    assert!(staging_residue(fixture.path()).is_empty());
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 1);
}

/// With a POSIX access ACL the parent's group bits are only the ACL mask, so a
/// stage of the same mode without an ACL would grant the owning group those bits
/// in full. The parent's ACL is read through the O_PATH parent pin of Rename and
/// Delete.
#[test]
fn a_stage_as_open_as_a_parent_shared_through_an_access_acl_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = tempfile::tempdir().unwrap();
    let test = "stages as open as an ACL-shared parent";
    if !equally_open_parent_supported(fixture.path(), test)
        || !crate::test_support::share_through_access_acl(fixture.path(), test)
    {
        return;
    }
    // chmod keeps the ACL; the mode now reads like that of a dir_mode=0777 share.
    fs::set_permissions(fixture.path(), fs::Permissions::from_mode(0o777)).unwrap();
    let original = fixture.path().join("photo.jpg");
    fs::write(&original, b"pixels").unwrap();
    let cancel = Cancellation::default();
    let prepared = LinuxFileSystem::new(None)
        .prepare(&original, &cancel)
        .unwrap();
    crate::ownership::simulation::with_mount_mode(0o777, || {
        let refused = prepared.rename(OsStr::new("renamed.jpg"), &cancel);
        assert_refused_for(&original, refused.unwrap_err(), ErrorKind::Unsupported);
        let refused = prepared.delete(DeleteMode::Permanent, &cancel, &mut |_| {});
        assert_refused_for(&original, refused.unwrap_err(), ErrorKind::Unsupported);
    });
    assert_eq!(fs::read(&original).unwrap(), b"pixels");
    assert!(staging_residue(fixture.path()).is_empty());
    // The ACL alone made the difference.
    crate::test_support::remove_access_acl(fixture.path());
    let renamed = renamed_cleanly(crate::ownership::simulation::with_mount_mode(0o777, || {
        prepared.rename(OsStr::new("renamed.jpg"), &cancel)
    }));
    assert_eq!(fs::read(renamed).unwrap(), b"pixels");
    assert!(staging_residue(fixture.path()).is_empty());
}

#[test]
fn a_staging_folder_that_cannot_be_created_is_reported_for_the_item() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = tempfile::tempdir().unwrap();
    let original = fixture.path().join("photo.jpg");
    fs::write(&original, b"pixels").unwrap();
    let cancel = Cancellation::default();
    let prepared = LinuxFileSystem::new(None)
        .prepare(&original, &cancel)
        .unwrap();
    fs::set_permissions(fixture.path(), fs::Permissions::from_mode(0o500)).unwrap();
    // Root and CAP_DAC_OVERRIDE write to read-only folders anyway.
    if fs::create_dir(fixture.path().join("probe")).is_ok() {
        fs::remove_dir(fixture.path().join("probe")).unwrap();
        fs::set_permissions(fixture.path(), fs::Permissions::from_mode(0o700)).unwrap();
        eprintln!("SKIP staging creation failures: this process writes to read-only folders");
        return;
    }
    let refused = prepared.rename(OsStr::new("renamed.jpg"), &cancel);
    fs::set_permissions(fixture.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let refused = refused.unwrap_err();
    assert_eq!(refused.kind, ErrorKind::PermissionDenied, "{refused}");
    assert_eq!(refused.path, original, "{refused}");
    assert!(
        refused.message.starts_with(
            "a private staging folder is needed beside the item, but it could not be created: "
        ),
        "{refused}"
    );
    assert_eq!(fs::read(&original).unwrap(), b"pixels");
}

#[test]
fn a_failed_capture_names_a_stage_it_cannot_remove_by_what_the_stage_holds() {
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("source");
    fs::write(&source, b"selected").unwrap();
    let cancel = Cancellation::default();
    let prepared = super::Prepared::new(&source, None, &cancel).unwrap();
    // Another object at the staged name (in a stage as open as its parent, one
    // another user may have planted) refuses the capture and keeps the stage.
    let staged = super::Staged::create(&prepared).unwrap();
    let occupant = staged.path.join(super::STAGED_NAME);
    fs::write(&occupant, b"occupant").unwrap();
    let failure = staged.capture(&prepared, &cancel).unwrap_err();
    // A stage that stays behind is never a plain name conflict (that clash is in the
    // hidden stage, not at the requested name).
    assert_eq!(failure.kind, ErrorKind::Other);
    assert!(
        failure.message.contains(&format!(
            "the staging directory remains at {} and holds an entry that is not the selected item",
            staged.path.display()
        )),
        "{}",
        failure.message
    );
    assert_eq!(fs::read(&source).unwrap(), b"selected");
    assert_eq!(fs::read(&occupant).unwrap(), b"occupant");
    // Without a capture request the stage cannot hold the item.
    let staged = super::Staged::create(&prepared).unwrap();
    fs::write(staged.path.join("other"), b"other").unwrap();
    fs::rename(&source, fixture.path().join("moved")).unwrap();
    let failure = staged.capture(&prepared, &cancel).unwrap_err();
    assert!(
        failure.message.contains(&format!(
            "its temporary staging folder remains at {} because",
            staged.path.display()
        )),
        "{}",
        failure.message
    );
}

#[test]
fn an_item_moved_by_a_capture_that_reported_failure_is_restored() {
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("source");
    fs::write(&source, b"selected").unwrap();
    let cancel = Cancellation::default();
    let prepared = super::Prepared::new(&source, None, &cancel).unwrap();
    let no_reply = || super::error(&source, ErrorKind::TimedOut, "no reply");
    // The capture request moved the item, but its reply was lost (a network or
    // FUSE filesystem): the item goes back to its name and the stage is removed.
    let staged = super::Staged::create(&prepared).unwrap();
    fs::rename(&source, staged.path.join(super::STAGED_NAME)).unwrap();
    let failure = staged.abandon(&prepared, no_reply(), true);
    assert_eq!(failure.message, "no reply");
    assert_eq!(fs::read(&source).unwrap(), b"selected");
    assert!(staging_residue(fixture.path()).is_empty());
    // If another entry took the name meanwhile, the item stays in the stage,
    // which the error names.
    let staged = super::Staged::create(&prepared).unwrap();
    let recovery = staged.path.join(super::STAGED_NAME);
    fs::rename(&source, &recovery).unwrap();
    fs::write(&source, b"replacement").unwrap();
    let failure = staged.abandon(&prepared, no_reply(), true);
    assert!(
        failure.message.contains(&format!(
            "remaining entry preserved at {}",
            recovery.display()
        )),
        "{}",
        failure.message
    );
    assert_eq!(fs::read(&recovery).unwrap(), b"selected");
    assert_eq!(fs::read(&source).unwrap(), b"replacement");
}

#[test]
fn refused_staging_directories_are_removed_and_the_source_is_untouched() {
    use crate::ownership::simulation::{with_foreign_device, with_foreign_owner};
    let fixture = tempfile::tempdir().unwrap();
    let original = fixture.path().join("photo.jpg");
    fs::write(&original, b"pixels").unwrap();
    let cancel = Cancellation::default();
    let prepared = LinuxFileSystem::new(None)
        .prepare(&original, &cancel)
        .unwrap();
    for _ in 0..3 {
        // Another owner, or another filesystem than the parent's.
        let refused = with_foreign_owner(|| prepared.rename(OsStr::new("renamed.jpg"), &cancel));
        assert_refused_for(&original, refused.unwrap_err(), ErrorKind::PermissionDenied);
        let refused =
            with_foreign_owner(|| prepared.delete(DeleteMode::Permanent, &cancel, &mut |_| {}));
        assert_refused_for(&original, refused.unwrap_err(), ErrorKind::PermissionDenied);
        let refused = with_foreign_device(|| prepared.rename(OsStr::new("renamed.jpg"), &cancel));
        assert_refused_for(&original, refused.unwrap_err(), ErrorKind::InvalidData);
        let refused =
            with_foreign_device(|| prepared.delete(DeleteMode::Permanent, &cancel, &mut |_| {}));
        assert_refused_for(&original, refused.unwrap_err(), ErrorKind::InvalidData);
    }
    assert_eq!(fs::read(&original).unwrap(), b"pixels");
    assert!(staging_residue(fixture.path()).is_empty());
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 1);
}

/// A refused staging directory that cannot be removed is named by what became of its
/// name, in an error of kind Other; one that vanished leaves the plain refusal.
#[test]
fn a_refused_stage_that_cannot_be_removed_is_named_by_its_outcome() {
    use std::{cell::RefCell, os::unix::fs::PermissionsExt, rc::Rc};
    let fixture = tempfile::tempdir().unwrap();
    fs::set_permissions(fixture.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let original = fixture.path().join("photo.jpg");
    fs::write(&original, b"pixels").unwrap();
    let cancel = Cancellation::default();
    let prepared = LinuxFileSystem::new(None)
        .prepare(&original, &cancel)
        .unwrap();
    // A rename whose new staging directory is refused (wider than its parent), with
    // `interfere` acting on that directory just before its removal. Returns the error
    // and the directory's path.
    let refused = |interfere: fn(&Path)| {
        let stage = Rc::new(RefCell::new(None));
        let seen = stage.clone();
        let parent = fixture.path().to_owned();
        let failure = crate::ownership::simulation::with_interference_before_refused_removal(
            move |name| {
                let path = parent.join(name);
                interfere(&path);
                *seen.borrow_mut() = Some(path);
            },
            || {
                crate::ownership::simulation::with_mount_mode(0o777, || {
                    prepared.rename(OsStr::new("renamed.jpg"), &cancel)
                })
            },
        )
        .unwrap_err();
        assert_eq!(fs::read(&original).unwrap(), b"pixels");
        assert_eq!(failure.path, original, "{failure}");
        let stage = stage.borrow_mut().take().expect("a refused directory");
        (failure, stage)
    };
    // Another program created an entry in it: it remains, and the error says where.
    let (failure, stage) = refused(|stage| fs::write(stage.join("foreign"), b"foreign").unwrap());
    assert_eq!(failure.kind, ErrorKind::Other, "{failure}");
    assert!(
        failure.message.contains(&format!(
            "; the unused staging directory remains at {}: ",
            stage.display()
        )),
        "{failure}"
    );
    assert_eq!(fs::read(stage.join("foreign")).unwrap(), b"foreign");
    fs::remove_dir_all(&stage).unwrap();
    // Another entry took its name: that entry is reported and left untouched.
    let (failure, stage) = refused(|stage| {
        fs::remove_dir(stage).unwrap();
        fs::write(stage, b"other").unwrap();
    });
    assert_eq!(failure.kind, ErrorKind::Other, "{failure}");
    assert!(
        failure.message.contains(&format!(
            "; another entry has taken the staging directory's name {} and was left untouched",
            stage.display()
        )),
        "{failure}"
    );
    assert!(!failure.message.contains("remains"), "{failure}");
    assert_eq!(fs::read(&stage).unwrap(), b"other");
    fs::remove_file(&stage).unwrap();
    // Nothing has its name any more: nothing is left behind to report.
    let (failure, _) = refused(|stage| fs::remove_dir(stage).unwrap());
    assert_refused_for(&original, failure, ErrorKind::Unsupported);
    assert!(staging_residue(fixture.path()).is_empty());
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 1);
}

/// Run: `cargo test -p midnight-platform-linux --lib permanent_delete_timing --
/// --ignored --nocapture`.
#[test]
#[ignore = "timing harness for permanent tree deletion; prints measurements"]
fn permanent_delete_timing() {
    const FILES: usize = 20_000;
    let fixture = tempfile::tempdir().unwrap();
    let tree = fixture.path().join("tree");
    for directory in 0..20 {
        fs::create_dir_all(tree.join(directory.to_string())).unwrap();
    }
    for index in 0..FILES {
        fs::write(
            tree.join((index % 20).to_string()).join(index.to_string()),
            [],
        )
        .unwrap();
    }
    let cancel = Cancellation::default();
    let prepared = LinuxFileSystem::new(None).prepare(&tree, &cancel).unwrap();
    let start = std::time::Instant::now();
    deleted_cleanly(prepared.delete(DeleteMode::Permanent, &cancel, &mut |_| {}));
    let elapsed = start.elapsed();
    assert!(!tree.exists());
    eprintln!(
        "TIMING permanent delete of {FILES} files: {elapsed:?} ({:?}/file)",
        elapsed / FILES as u32
    );
}

#[test]
#[ignore = "requires MIDNIGHT_MODELESS_TEST_DIR on a writable vfat/exfat/ntfs/CIFS mount owned by this user"]
fn rename_and_permanent_delete_work_on_a_filesystem_without_posix_modes() {
    let root = std::env::var_os("MIDNIGHT_MODELESS_TEST_DIR")
        .expect("MIDNIGHT_MODELESS_TEST_DIR names a writable mode-less mount directory");
    let fixture = tempfile::Builder::new()
        .prefix("midnight-modeless-")
        .tempdir_in(root)
        .unwrap();
    rename_and_delete_in(fixture.path());
}

/// NFS and FUSE file systems without RENAME_NOREPLACE (sshfs, ntfs-3g) refuse the
/// staging rename that Rename, Delete and Trash begin with: an explicit Unsupported
/// refusal that names the requirement, never a bare "Invalid argument". A denial or a
/// missing entry stays the native error.
#[test]
fn a_filesystem_without_no_replace_rename_is_refused_in_words() {
    use rustix::io::Errno;
    let path = Path::new("/mnt/nfs/selected");
    for errno in [Errno::INVAL, Errno::NOSYS, Errno::OPNOTSUPP] {
        let refusal = super::no_replace_error(path, errno);
        assert_eq!(refusal.kind, ErrorKind::Unsupported, "{errno:?}");
        assert!(
            refusal.message.contains("RENAME_NOREPLACE"),
            "{}",
            refusal.message
        );
    }
    for errno in [Errno::ACCESS, Errno::NOENT, Errno::XDEV] {
        let error = super::no_replace_error(path, errno);
        assert_ne!(error.kind, ErrorKind::Unsupported, "{errno:?}");
        assert!(!error.message.contains("RENAME_NOREPLACE"));
    }
}
