use super::*;
use std::{fs, os::unix::fs::symlink};

#[test]
fn preserving_output_retains_mode_and_extended_attributes_after_replacement() {
    use rustix::fs::{XattrFlags, fchmod, fgetxattr, fsetxattr};
    let Some(temp) = fixture() else {
        return;
    };
    let target = temp.path().join("target");
    fs::write(&target, b"original").unwrap();
    let original = File::open(&target).unwrap();
    fchmod(&original, Mode::from_raw_mode(0o640)).unwrap();
    // Linux POSIX ACL format: owner rw, one named user r, owning group none,
    // mask r, others none. This must survive, including its named-user entry.
    let mut acl = 2u32.to_le_bytes().to_vec();
    for (tag, permission, id) in [
        (1u16, 6u16, u32::MAX),
        (2, 4, 65534),
        (4, 0, u32::MAX),
        (16, 4, u32::MAX),
        (32, 0, u32::MAX),
    ] {
        acl.extend(tag.to_le_bytes());
        acl.extend(permission.to_le_bytes());
        acl.extend(id.to_le_bytes());
    }
    fsetxattr(
        &original,
        "system.posix_acl_access",
        &acl,
        XattrFlags::empty(),
    )
    .unwrap();
    fsetxattr(
        &original,
        "user.midnight-test",
        b"retained",
        XattrFlags::empty(),
    )
    .unwrap();
    let directory = Directory::from_file(
        File::from(openat(CWD, temp.path(), DIRECTORY, Mode::empty()).unwrap()),
        temp.path().to_owned(),
    )
    .unwrap();
    let cancel = Cancellation::default();
    let expected = prepare_target(&directory, OsStr::new("target"), &cancel)
        .unwrap()
        .unwrap();
    let mut stage = directory
        .stage_file_preserving_target(
            OsStr::new("target"),
            expected,
            TransferReplacementPolicy::RecoverableCurrentEntry,
            &cancel,
        )
        .unwrap();
    stage.write_all(b"replacement").unwrap();
    stage.sync(&cancel).unwrap();
    assert!(matches!(
        stage
            .publish_replace(OsStr::new("target"), &cancel)
            .unwrap(),
        TransferPublication::Replaced { .. }
    ));
    let published = File::open(&target).unwrap();
    assert_eq!(published.metadata().unwrap().mode() & 0o7777, 0o640);
    let mut value = [0u8; 32];
    let count = fgetxattr(&published, "user.midnight-test", value.as_mut_slice()).unwrap();
    assert_eq!(&value[..count], b"retained");
    let mut actual_acl = vec![0u8; acl.len()];
    let count = fgetxattr(
        &published,
        "system.posix_acl_access",
        actual_acl.as_mut_slice(),
    )
    .unwrap();
    assert_eq!(&actual_acl[..count], acl);
    assert_eq!(fs::read(&target).unwrap(), b"replacement");
}

#[test]
fn preserving_output_refuses_privileged_mode_without_changing_original() {
    let Some(temp) = fixture() else {
        return;
    };
    let target = temp.path().join("target");
    fs::write(&target, b"original").unwrap();
    rustix::fs::fchmod(File::open(&target).unwrap(), Mode::from_raw_mode(0o4600)).unwrap();
    let directory = Directory::from_file(
        File::from(openat(CWD, temp.path(), DIRECTORY, Mode::empty()).unwrap()),
        temp.path().to_owned(),
    )
    .unwrap();
    let cancel = Cancellation::default();
    let expected = prepare_target(&directory, OsStr::new("target"), &cancel)
        .unwrap()
        .unwrap();
    assert!(
        directory
            .stage_file_preserving_target(
                OsStr::new("target"),
                expected,
                TransferReplacementPolicy::RecoverableCurrentEntry,
                &cancel
            )
            .is_err()
    );
    assert_eq!(fs::read(&target).unwrap(), b"original");
    assert_eq!(fs::metadata(&target).unwrap().mode() & 0o7777, 0o4600);
}

/// Recoverable replacement is qualified on local ext filesystems only.
fn fixture() -> Option<tempfile::TempDir> {
    crate::test_support::ext_temporary("recovery-", "recoverable replacement")
}

fn stage(path: &Path) -> Stage {
    stage_with(
        path,
        OFlags::empty(),
        TransferReplacementPolicy::RecoverableCurrentEntry,
    )
}

/// `O_EXCL` makes the anonymous inode unlinkable, so `linkat` fails after the
/// private recovery directory already exists.
fn stage_with(path: &Path, extra: OFlags, policy: TransferReplacementPolicy) -> Stage {
    let cancel = Cancellation::default();
    let directory = Directory::from_file(
        File::from(openat(CWD, path, DIRECTORY, Mode::empty()).unwrap()),
        path.to_owned(),
    )
    .unwrap();
    let expected = prepare_target(&directory, OsStr::new("target"), &cancel)
        .unwrap()
        .unwrap();
    let file = File::from(
        openat(
            &*directory.file,
            ".",
            OFlags::RDWR | OFlags::TMPFILE | OFlags::CLOEXEC | extra,
            Mode::RUSR | Mode::WUSR,
        )
        .unwrap(),
    );
    let mut stage = Stage {
        metadata: false,
        preserved: None,
        file: Some(file),
        directory,
        published: false,
        published_name: None,
        replacement: None,
    };
    stage.write_all(b"verified bytes").unwrap();
    stage.sync(&cancel).unwrap();
    stage
        .prepare_replacement(OsStr::new("target"), expected, policy, &cancel)
        .unwrap();
    stage
}

#[test]
fn discard_removes_the_verified_file_and_its_private_directory() {
    let Some(temp) = fixture() else { return };
    let target = temp.path().join("target");
    fs::write(&target, b"consented original").unwrap();
    let mut stage = stage_with(
        temp.path(),
        OFlags::empty(),
        TransferReplacementPolicy::DiscardCurrentEntry,
    );
    let publication = stage
        .publish_replace(OsStr::new("target"), &Cancellation::default())
        .unwrap();
    assert!(matches!(publication, TransferPublication::Published(path) if path == target));
    assert_eq!(fs::read(&target).unwrap(), b"verified bytes");
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
}

#[test]
fn a_failed_recovery_link_removes_the_empty_recovery_directory() {
    let Some(temp) = fixture() else {
        return;
    };
    let target = temp.path().join("target");
    fs::write(&target, b"consented original").unwrap();
    let mut stage = stage_with(
        temp.path(),
        OFlags::EXCL,
        TransferReplacementPolicy::RecoverableCurrentEntry,
    );
    for _ in 0..2 {
        let failure = stage
            .replace(OsStr::new("target"), &Cancellation::default(), || {
                panic!("an unlinked stage must not reach the exchange")
            })
            .expect_err("the stage link failed before any destination mutation");
        assert_eq!(failure.kind, io::ErrorKind::NotFound);
    }
    drop(stage);
    assert_eq!(fs::read(&target).unwrap(), b"consented original");
    let entries: Vec<_> = fs::read_dir(temp.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(entries, [OsStr::new("target")]);
}

#[test]
fn a_recovery_directory_removed_before_its_parent_sync_failed_is_not_a_residual() {
    let Some(temp) = fixture() else {
        return;
    };
    let target = temp.path().join("target");
    fs::write(&target, b"consented original").unwrap();
    let mut stage = stage_with(
        temp.path(),
        OFlags::EXCL,
        TransferReplacementPolicy::RecoverableCurrentEntry,
    );
    // Every directory operation works through an O_PATH handle except fsync
    // (EBADF), so only the parent sync after the successful rmdir fails.
    stage.directory = Directory::from_file(
        File::from(
            openat(
                CWD,
                temp.path(),
                OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .unwrap(),
        ),
        temp.path().to_owned(),
    )
    .unwrap();
    let failure = stage
        .replace(OsStr::new("target"), &Cancellation::default(), || {
            panic!("an unlinked stage must not reach the exchange")
        })
        .expect_err("a removed recovery directory must not be reported as a residual");
    assert_eq!(failure.kind, io::ErrorKind::NotFound);
    assert!(
        failure
            .message
            .contains("the empty recovery directory was removed"),
        "{}",
        failure.message
    );
    drop(stage);
    assert_eq!(fs::read(&target).unwrap(), b"consented original");
    let entries: Vec<_> = fs::read_dir(temp.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(entries, [OsStr::new("target")]);
}

#[test]
fn replacement_at_the_last_revalidation_boundary_is_retained_after_exchange() {
    check_late_replacement(TransferReplacementPolicy::RecoverableCurrentEntry);
    check_late_replacement(TransferReplacementPolicy::DiscardCurrentEntry);
}

fn check_late_replacement(policy: TransferReplacementPolicy) {
    let Some(temp) = fixture() else {
        return;
    };
    let target = temp.path().join("target");
    fs::write(&target, b"consented original").unwrap();
    let mut stage = stage_with(temp.path(), OFlags::empty(), policy);
    let outcome = stage
        .replace(OsStr::new("target"), &Cancellation::default(), || {
            fs::rename(&target, temp.path().join("original-away")).unwrap();
            fs::write(&target, b"late newcomer").unwrap();
        })
        .unwrap();
    let recovery = match outcome {
        TransferPublication::RecoveryRequired {
            published: Some(path),
            recovery,
            ..
        } => {
            assert_eq!(path, target);
            assert_eq!(recovery.len(), 1);
            recovery[0].clone()
        }
        other => panic!("unexpected recovery outcome: {other:?}"),
    };
    drop(stage);
    assert_eq!(fs::read(&target).unwrap(), b"verified bytes");
    assert_eq!(fs::read(recovery.path).unwrap(), b"late newcomer");
    assert_eq!(
        fs::read(temp.path().join("original-away")).unwrap(),
        b"consented original"
    );
}

#[test]
fn a_late_symlink_is_retained_as_a_link_and_its_target_is_never_opened() {
    let Some(temp) = fixture() else {
        return;
    };
    let target = temp.path().join("target");
    let outside = temp.path().join("outside");
    fs::write(&target, b"original").unwrap();
    fs::write(&outside, b"keep outside").unwrap();
    let mut stage = stage(temp.path());
    let outcome = stage
        .replace(OsStr::new("target"), &Cancellation::default(), || {
            fs::rename(&target, temp.path().join("original-away")).unwrap();
            symlink(&outside, &target).unwrap();
        })
        .unwrap();
    let recovery = match outcome {
        TransferPublication::RecoveryRequired {
            published: Some(_),
            recovery,
            ..
        } => recovery,
        other => panic!("unexpected recovery outcome: {other:?}"),
    };
    drop(stage);
    assert!(
        fs::symlink_metadata(&recovery[0].path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(&outside).unwrap(), b"keep outside");
}

#[test]
fn a_late_missing_target_retains_verified_bytes_without_deleting_the_original() {
    let Some(temp) = fixture() else {
        return;
    };
    let target = temp.path().join("target");
    fs::write(&target, b"original").unwrap();
    let mut stage = stage(temp.path());
    let outcome = stage
        .replace(OsStr::new("target"), &Cancellation::default(), || {
            fs::rename(&target, temp.path().join("original-away")).unwrap();
        })
        .unwrap();
    let recovery = match outcome {
        TransferPublication::RecoveryRequired {
            published: None,
            recovery,
            ..
        } => recovery,
        other => panic!("unexpected recovery outcome: {other:?}"),
    };
    drop(stage);
    assert!(!target.exists());
    assert_eq!(fs::read(&recovery[0].path).unwrap(), b"verified bytes");
    assert_eq!(
        fs::read(temp.path().join("original-away")).unwrap(),
        b"original"
    );
}

#[test]
fn substituted_recovery_stage_is_detected_without_touching_final_destination() {
    let Some(temp) = fixture() else {
        return;
    };
    let target = temp.path().join("target");
    fs::write(&target, b"original").unwrap();
    let mut stage = stage(temp.path());
    let outcome = stage
        .replace(OsStr::new("target"), &Cancellation::default(), || {
            let recovery = fs::read_dir(temp.path())
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|path| {
                    path.file_name()
                        .unwrap()
                        .as_encoded_bytes()
                        .starts_with(b".midnight-recovery-")
                })
                .unwrap();
            fs::remove_file(recovery.join("item")).unwrap();
            fs::write(recovery.join("item"), b"unexpected stage").unwrap();
        })
        .unwrap();
    let recovery = match outcome {
        TransferPublication::RecoveryRequired {
            published: None,
            recovery,
            ..
        } => recovery,
        other => panic!("substituted stage was published: {other:?}"),
    };
    drop(stage);
    assert_eq!(fs::read(&target).unwrap(), b"original");
    assert_eq!(fs::read(&recovery[0].path).unwrap(), b"unexpected stage");
}

#[test]
fn vanished_recovery_item_removes_its_empty_recovery_directory() {
    let Some(temp) = fixture() else {
        return;
    };
    let target = temp.path().join("target");
    fs::write(&target, b"original").unwrap();
    let recovery_directories = || {
        fs::read_dir(temp.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .as_encoded_bytes()
                    .starts_with(b".midnight-recovery-")
            })
            .collect::<Vec<_>>()
    };
    let mut stage = stage(temp.path());
    let outcome = stage
        .replace(OsStr::new("target"), &Cancellation::default(), || {
            let [recovery] = recovery_directories().try_into().unwrap();
            fs::remove_file(recovery.join("item")).unwrap();
        })
        .unwrap();
    match outcome {
        TransferPublication::RecoveryRequired {
            published: None,
            recovery,
            error,
        } => {
            assert!(recovery.is_empty(), "{recovery:?}");
            assert_eq!(error.kind, io::ErrorKind::NotFound);
        }
        other => panic!("a vanished recovery item was published: {other:?}"),
    }
    drop(stage);
    assert_eq!(fs::read(&target).unwrap(), b"original");
    assert!(recovery_directories().is_empty());
}

#[test]
fn displayed_target_metadata_and_revision_cannot_straddle_a_concurrent_edit() {
    let temp = crate::test_support::temporary("conflict-display-");
    let target = temp.path().join("target");
    fs::write(&target, b"old").unwrap();
    let file =
        File::from(openat(CWD, &target, OFlags::PATH | OFlags::NOFOLLOW, Mode::empty()).unwrap());
    let result = target_snapshot(&file, &target, TransferRevisionPolicy::Exact, || {
        fs::write(&target, b"updated longer contents").unwrap()
    });
    assert!(
        result.is_err(),
        "conflict display and consent revision describe different versions"
    );
}

#[test]
fn a_transfer_revision_accepts_only_a_moved_ctime_under_its_policy() {
    use TransferRevisionPolicy::{AcceptChangeTimeOnly, Exact};
    let pinned = Revision {
        size: 3,
        modified: (5, 6),
        changed: (7, 8),
        mode: 0o100644,
    };
    for policy in [Exact, AcceptChangeTimeOnly] {
        assert!(pinned.matches(pinned, policy));
    }
    for changed in [(7, 9), (8, 8)] {
        let drifted = Revision { changed, ..pinned };
        assert!(!pinned.matches(drifted, Exact));
        assert!(pinned.matches(drifted, AcceptChangeTimeOnly));
    }
    // Length, mtime (seconds or nanoseconds) and mode each still count, with or without
    // a moved ctime.
    for changed in [(7, 8), (7, 9)] {
        for current in [
            Revision {
                size: 4,
                changed,
                ..pinned
            },
            Revision {
                modified: (5, 7),
                changed,
                ..pinned
            },
            Revision {
                modified: (6, 6),
                changed,
                ..pinned
            },
            Revision {
                mode: 0o100600,
                changed,
                ..pinned
            },
        ] {
            for policy in [Exact, AcceptChangeTimeOnly] {
                assert!(!pinned.matches(current, policy), "{current:?}");
            }
        }
    }
}

/// VIEW-05: a Copy or Move conflict pin, and the replacement's own checks through it,
/// accept a target whose ctime alone moved while the decision was pending; an exact pin
/// (user commands, checksum and file-list outputs, Rename) still refuses it.
#[test]
fn a_transfer_conflict_pin_replaces_a_target_whose_ctime_alone_moved() {
    let Some(temp) = fixture() else {
        return;
    };
    let target = temp.path().join("target");
    fs::write(&target, b"old bytes").unwrap();
    let directory = Directory::from_file(
        File::from(openat(CWD, temp.path(), DIRECTORY, Mode::empty()).unwrap()),
        temp.path().to_owned(),
    )
    .unwrap();
    let cancel = Cancellation::default();
    let pin = |policy| {
        prepare_target_with(&directory, OsStr::new("target"), policy, &cancel)
            .unwrap()
            .unwrap()
    };
    let transfer = pin(TransferRevisionPolicy::AcceptChangeTimeOnly);
    let exact = pin(TransferRevisionPolicy::Exact);
    crate::test_support::move_ctime(&target);
    assert!(exact.revalidate(&cancel).is_err(), "the ctime did not move");
    transfer.revalidate(&cancel).unwrap();
    let mut stage = directory
        .stage_file_for_target(
            OsStr::new("target"),
            transfer,
            TransferReplacementPolicy::RecoverableCurrentEntry,
            &cancel,
        )
        .unwrap();
    stage.write_all(b"new bytes").unwrap();
    stage.sync(&cancel).unwrap();
    let TransferPublication::Replaced { recovery, .. } = stage
        .publish_replace(OsStr::new("target"), &cancel)
        .unwrap()
    else {
        panic!("the consented target was not replaced");
    };
    assert_eq!(fs::read(&target).unwrap(), b"new bytes");
    assert_eq!(fs::read(&recovery.path).unwrap(), b"old bytes");
}

/// Under the same policy, a new length, mtime, mode or file still counts.
#[test]
fn a_transfer_conflict_pin_still_refuses_every_other_change() {
    use std::os::unix::fs::PermissionsExt;
    for change in 0..4 {
        let temp = crate::test_support::temporary("conflict-policy-");
        let target = temp.path().join("target");
        fs::write(&target, b"old bytes").unwrap();
        // Make the mode change real even when the process umask is 077.
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
        let directory = Directory::from_file(
            File::from(openat(CWD, temp.path(), DIRECTORY, Mode::empty()).unwrap()),
            temp.path().to_owned(),
        )
        .unwrap();
        let cancel = Cancellation::default();
        let transfer = prepare_target_with(
            &directory,
            OsStr::new("target"),
            TransferRevisionPolicy::AcceptChangeTimeOnly,
            &cancel,
        )
        .unwrap()
        .unwrap();
        let modified = fs::metadata(&target).unwrap().modified().unwrap();
        match change {
            0 => fs::OpenOptions::new()
                .append(true)
                .open(&target)
                .unwrap()
                .write_all(b"!")
                .unwrap(),
            1 => fs::OpenOptions::new()
                .write(true)
                .open(&target)
                .unwrap()
                .set_modified(modified + std::time::Duration::from_secs(2))
                .unwrap(),
            2 => fs::set_permissions(&target, fs::Permissions::from_mode(0o400)).unwrap(),
            _ => {
                fs::rename(&target, temp.path().join("held")).unwrap();
                fs::write(&target, b"old bytes").unwrap();
            }
        }
        assert!(transfer.revalidate(&cancel).is_err(), "change {change}");
    }
}
