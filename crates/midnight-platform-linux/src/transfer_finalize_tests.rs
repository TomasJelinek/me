//! Native source finalization uses a live lease and exact private-stage binding.
use super::*;
use std::{fs, io::Write, os::unix::fs::OpenOptionsExt};

/// Verified Move removal is qualified on local ext filesystems only.
fn fixture() -> Option<(tempfile::TempDir, PathBuf)> {
    let temp = crate::test_support::ext_temporary("move-finalize-", "verified Move finalization")?;
    let parent = temp.path().to_owned();
    Some((temp, parent))
}

#[test]
fn ordinary_move_finalization_unlinks_the_selected_source_and_cleans_empty_stage() {
    let Some((_temp, parent)) = fixture() else {
        return;
    };
    let path = parent.join("source 文档");
    fs::write(&path, b"verified original").unwrap();
    let cancel = Cancellation::default();
    let (source, capture) = prepare_native(&path, &cancel).unwrap();
    capture.preflight_finalization(&cancel).unwrap();
    let TransferMoveCaptureOutcome::Captured { recovery, .. } = capture.capture(&cancel).unwrap()
    else {
        panic!("not captured")
    };
    let mut finalizer = capture.prepare_finalization(&cancel).unwrap();
    // Saved by its confirmation, after the stage cleanup.
    assert!(matches!(
        finalizer.finalize(&cancel),
        midnight_core::TransferMoveFinalizeOutcome::Removed {
            state: midnight_core::TransferSourceRemoval::Unlinked,
            durability_confirmed: false,
            ..
        }
    ));
    assert!(matches!(
        finalizer.finalize(&cancel),
        midnight_core::TransferMoveFinalizeOutcome::Removed { .. }
    ));
    let cleanup = capture.take_stage_cleanup().unwrap();
    let confirmation = finalizer.take_removal_confirmation().unwrap();
    assert!(
        finalizer.take_removal_confirmation().is_none(),
        "taken once"
    );
    drop(finalizer);
    drop(source);
    drop(capture);
    cleanup.cleanup().unwrap();
    assert!(confirmation.confirm(&mut midnight_core::TransferDurabilityRound::default()));
    assert!(!path.exists());
    assert!(!recovery.path.exists());
    assert_eq!(fs::read_dir(parent).unwrap().count(), 0);
}

#[test]
fn existing_writer_refuses_finalization_and_original_is_restored() {
    let Some((_temp, parent)) = fixture() else {
        return;
    };
    let path = parent.join("source");
    fs::write(&path, b"original").unwrap();
    let mut writer = fs::File::options().write(true).open(&path).unwrap();
    let cancel = Cancellation::default();
    let (source, capture) = prepare_native(&path, &cancel).unwrap();
    capture.capture(&cancel).unwrap();
    assert!(capture.prepare_finalization(&cancel).is_err());
    writer.write_all(b"changed!").unwrap();
    capture.restore().unwrap();
    let cleanup = capture.take_stage_cleanup().unwrap();
    drop(source);
    drop(capture);
    cleanup.cleanup().unwrap();
    assert_eq!(fs::read(path).unwrap(), b"changed!");
}

#[test]
#[allow(unsafe_code)]
fn an_existing_writable_mapping_refuses_move_admission_after_writer_fd_closes() {
    use std::os::fd::AsRawFd;
    let Some((_temp, parent)) = fixture() else {
        return;
    };
    let path = parent.join("mapped-source");
    fs::write(&path, vec![42; 4096]).unwrap();
    let writer = fs::File::options()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    // SAFETY: maps exactly the owned test file; the mapping is released below.
    let mapping = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            4096,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            writer.as_raw_fd(),
            0,
        )
    };
    assert_ne!(mapping, libc::MAP_FAILED);
    drop(writer);
    let cancel = Cancellation::default();
    let (source, capture) = prepare_native(&path, &cancel).unwrap();
    let refused = capture.preflight_finalization(&cancel).is_err();
    // SAFETY: unmaps the one successfully created fixture mapping.
    assert_eq!(unsafe { libc::munmap(mapping, 4096) }, 0);
    assert!(refused, "a writable mmap must count as an existing writer");
    capture.preflight_finalization(&cancel).unwrap();
    drop(source);
    drop(capture);
    assert_eq!(fs::read(path).unwrap(), vec![42; 4096]);
}

/// A file with another name (a hard link) is moved as Delete removes it: the Move takes
/// only the moved name, and the other name keeps the data.
#[test]
fn a_hardlinked_source_loses_only_the_moved_name() {
    let Some((_temp, parent)) = fixture() else {
        return;
    };
    let path = parent.join("source");
    fs::write(&path, b"original").unwrap();
    fs::hard_link(&path, parent.join("alias")).unwrap();
    let cancel = Cancellation::default();
    let (source, capture) = prepare_native(&path, &cancel).unwrap();
    capture.preflight_finalization(&cancel).unwrap();
    let TransferMoveCaptureOutcome::Captured { .. } = capture.capture(&cancel).unwrap() else {
        panic!("not captured")
    };
    let mut finalizer = capture.prepare_finalization(&cancel).unwrap();
    assert!(matches!(
        finalizer.finalize(&cancel),
        midnight_core::TransferMoveFinalizeOutcome::Removed { .. }
    ));
    drop(finalizer);
    drop(source);
    drop(capture);
    assert!(!path.exists());
    assert_eq!(fs::read(parent.join("alias")).unwrap(), b"original");
}

#[test]
fn an_old_name_writer_is_released_at_once_and_still_prevents_capture() {
    use std::{sync::mpsc, time::Duration};
    let Some((_temp, parent)) = fixture() else {
        return;
    };
    let path = parent.join("old-source-name");
    fs::write(&path, b"original").unwrap();
    let cancel = Cancellation::default();
    let (source, capture) = prepare_native(&path, &cancel).unwrap();
    capture.preflight_finalization(&cancel).unwrap();
    let writer_path = path.clone();
    let (written, writer_done) = mpsc::channel();
    let writer = std::thread::spawn(move || {
        let mut writer = fs::File::options().write(true).open(writer_path).unwrap();
        writer.write_all(b"changed!").unwrap();
        writer.sync_all().unwrap();
        let _ = written.send(());
    });
    // The lease is released while the capture still holds it; an unreleased lease
    // would hold the writer for /proc/sys/fs/lease-break-time (45 s by default).
    // The deadline only elapses on failure.
    writer_done
        .recv_timeout(Duration::from_secs(10))
        .expect("the writer stalled behind the source's read lease");
    writer.join().unwrap();
    assert!(
        capture.revalidate(&cancel).is_err(),
        "the released lease break must stay recorded"
    );
    assert!(
        capture.capture(&cancel).is_err(),
        "a detected old-name writer must prevent source staging"
    );
    assert_eq!(fs::read(&path).unwrap(), b"changed!");
    drop(source);
    drop(capture);
    assert_eq!(fs::read(&path).unwrap(), b"changed!");
    assert_eq!(fs::read_dir(parent).unwrap().count(), 1);
}

#[test]
fn an_observed_lease_break_refuses_removal_even_if_writer_open_was_nonblocking() {
    let Some((_temp, parent)) = fixture() else {
        return;
    };
    let path = parent.join("source");
    fs::write(&path, b"original").unwrap();
    let cancel = Cancellation::default();
    let (source, capture) = prepare_native(&path, &cancel).unwrap();
    let TransferMoveCaptureOutcome::Captured { recovery, .. } = capture.capture(&cancel).unwrap()
    else {
        panic!("not captured")
    };
    let mut finalizer = capture.prepare_finalization(&cancel).unwrap();
    let writer = fs::File::options()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&recovery.path);
    assert_eq!(writer.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert!(finalizer.revalidate(&cancel).is_err());
    assert!(matches!(
        finalizer.finalize(&cancel),
        midnight_core::TransferMoveFinalizeOutcome::Retained { .. }
    ));
    drop(finalizer);
    capture.restore().unwrap();
    let cleanup = capture.take_stage_cleanup().unwrap();
    drop(source);
    drop(capture);
    cleanup.cleanup().unwrap();
    assert_eq!(fs::read(path).unwrap(), b"original");
}

#[test]
fn cancelling_or_dropping_finalization_preserves_and_restores_original() {
    for cancelled in [false, true] {
        let Some((_temp, parent)) = fixture() else {
            return;
        };
        let path = parent.join("source");
        fs::write(&path, b"original").unwrap();
        let cancel = Cancellation::default();
        let (source, capture) = prepare_native(&path, &cancel).unwrap();
        capture.capture(&cancel).unwrap();
        let mut finalizer = capture.prepare_finalization(&cancel).unwrap();
        if cancelled {
            cancel.cancel();
            assert!(matches!(
                finalizer.finalize(&cancel),
                midnight_core::TransferMoveFinalizeOutcome::Retained { .. }
            ));
        }
        drop(finalizer);
        capture.restore().unwrap();
        let cleanup = capture.take_stage_cleanup().unwrap();
        drop(source);
        drop(capture);
        cleanup.cleanup().unwrap();
        assert_eq!(fs::read(path).unwrap(), b"original");
    }
}

#[test]
fn a_replaced_stage_entry_is_never_unlinked_by_finalization() {
    let Some((_temp, parent)) = fixture() else {
        return;
    };
    let path = parent.join("source");
    fs::write(&path, b"original").unwrap();
    let cancel = Cancellation::default();
    let (source, capture) = prepare_native(&path, &cancel).unwrap();
    let TransferMoveCaptureOutcome::Captured { recovery, .. } = capture.capture(&cancel).unwrap()
    else {
        panic!("not captured")
    };
    let mut finalizer = capture.prepare_finalization(&cancel).unwrap();
    let moved = parent.join("original-away");
    fs::rename(&recovery.path, &moved).unwrap();
    fs::write(&recovery.path, b"substitute").unwrap();
    assert!(matches!(
        finalizer.finalize(&cancel),
        midnight_core::TransferMoveFinalizeOutcome::Retained { .. }
    ));
    drop(finalizer);
    assert!(capture.restore().is_err());
    drop(source);
    drop(capture);
    assert_eq!(fs::read(moved).unwrap(), b"original");
    assert_eq!(fs::read(recovery.path).unwrap(), b"substitute");
}

/// VIEW-05: a Move's source binding check and its finalization accept a source whose ctime
/// alone moved; Rename's exact capture still refuses it, and a new mtime still refuses the
/// Move.
#[test]
fn a_move_capture_and_finalization_accept_only_a_moved_ctime() {
    let Some((_temp, parent)) = fixture() else {
        return;
    };
    let [moved, renamed, written] = ["moved", "renamed", "written"].map(|name| parent.join(name));
    for path in [&moved, &renamed, &written] {
        fs::write(path, b"verified original").unwrap();
    }
    let cancel = Cancellation::default();
    let transfer = TransferRevisionPolicy::AcceptChangeTimeOnly;
    let (moved_source, capture) = prepare_native_with(&moved, transfer, &cancel).unwrap();
    let (renamed_source, exact) = prepare_native(&renamed, &cancel).unwrap();
    let (written_source, rewritten) = prepare_native_with(&written, transfer, &cancel).unwrap();
    crate::test_support::move_ctime(&moved);
    crate::test_support::move_ctime(&renamed);
    let modified = fs::metadata(&written).unwrap().modified().unwrap();
    fs::File::options()
        .write(true)
        .open(&written)
        .unwrap()
        .set_modified(modified + std::time::Duration::from_secs(2))
        .unwrap();
    assert!(exact.revalidate(&cancel).is_err(), "the ctime did not move");
    assert!(rewritten.revalidate(&cancel).is_err());
    drop((renamed_source, exact, written_source, rewritten));
    capture.revalidate(&cancel).unwrap();
    capture.preflight_finalization(&cancel).unwrap();
    let TransferMoveCaptureOutcome::Captured { recovery, .. } = capture.capture(&cancel).unwrap()
    else {
        panic!("not captured")
    };
    let mut finalizer = capture.prepare_finalization(&cancel).unwrap();
    crate::test_support::move_ctime(&recovery.path);
    finalizer.revalidate(&cancel).unwrap();
    assert!(matches!(
        finalizer.finalize(&cancel),
        midnight_core::TransferMoveFinalizeOutcome::Removed { .. }
    ));
    let cleanup = capture.take_stage_cleanup().unwrap();
    drop(finalizer);
    drop(moved_source);
    drop(capture);
    cleanup.cleanup().unwrap();
    assert!(!recovery.path.exists());
}

/// The folders flushed while `run` runs, each with the names its folder `listed` held then.
fn flushed<T>(
    listed: &Path,
    run: impl FnOnce() -> T,
) -> (T, Vec<(PathBuf, Vec<std::ffi::OsString>)>) {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let observed = seen.clone();
    let listed = listed.to_owned();
    let result = destination::observe::synced_folders(
        move |folder| {
            let mut names: Vec<_> = fs::read_dir(&listed)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            names.sort();
            observed.borrow_mut().push((folder.to_owned(), names));
        },
        run,
    );
    let seen = seen.borrow().clone();
    (result, seen)
}

/// Captures, removes and cleans up after `path` as the engine does once its copy is
/// verified, the confirmation last; returns its outcome and the confirmation's answer.
fn removed_as_the_engine_does(
    path: &Path,
    cancel: &Cancellation,
    before_cleanup: impl FnOnce(&Path),
) -> (
    midnight_core::TransferMoveFinalizeOutcome,
    Result<(), FsError>,
    bool,
) {
    let (source, capture) = prepare_native(path, cancel).unwrap();
    capture.preflight_finalization(cancel).unwrap();
    let TransferMoveCaptureOutcome::Captured { recovery, .. } = capture.capture(cancel).unwrap()
    else {
        panic!("not captured")
    };
    let mut finalizer = capture.prepare_finalization(cancel).unwrap();
    let outcome = finalizer.finalize(cancel);
    let cleanup = capture.take_stage_cleanup().unwrap();
    let confirmation = finalizer.take_removal_confirmation().unwrap();
    drop(finalizer);
    drop(source);
    drop(capture);
    before_cleanup(recovery.path.parent().unwrap());
    let cleaned = cleanup.cleanup();
    let confirmed = confirmation.confirm(&mut midnight_core::TransferDurabilityRound::default());
    (outcome, cleaned, confirmed)
}

/// MOVE-FSYNC-01: the capture, the removal and the stage cleanup flush nothing; the
/// removal's confirmation flushes the source folder once, when it holds neither the
/// source nor the private stage. Before, each moved file flushed its stage and its folder
/// twice each.
#[test]
fn a_removed_source_flushes_only_its_folder_once_after_its_stage_is_gone() {
    let Some((_temp, parent)) = fixture() else {
        return;
    };
    let cancel = Cancellation::default();
    for name in ["first", "second 文档"] {
        let path = parent.join(name);
        fs::write(&path, b"verified original").unwrap();
        let ((outcome, cleaned, confirmed), flushes) = flushed(&parent, || {
            removed_as_the_engine_does(&path, &cancel, |_| {})
        });
        assert!(matches!(
            outcome,
            midnight_core::TransferMoveFinalizeOutcome::Removed {
                state: midnight_core::TransferSourceRemoval::Unlinked,
                durability_confirmed: false,
                ..
            }
        ));
        cleaned.unwrap();
        assert!(confirmed);
        assert_eq!(flushes, [(parent.clone(), vec![])], "{name}");
    }
}

/// A stage the cleanup cannot remove still holds the unlinked name: the cleanup flushes it,
/// and the confirmation flushes the source folder and counts that flush.
#[test]
fn a_kept_stage_is_flushed_before_the_removal_is_confirmed() {
    let Some((_temp, parent)) = fixture() else {
        return;
    };
    let path = parent.join("source");
    fs::write(&path, b"verified original").unwrap();
    let cancel = Cancellation::default();
    let mut stage = PathBuf::new();
    let ((outcome, cleaned, confirmed), flushes) = flushed(&parent, || {
        removed_as_the_engine_does(&path, &cancel, |kept| {
            fs::write(kept.join("another program's file"), b"kept").unwrap();
            stage = kept.to_owned();
        })
    });
    assert!(matches!(
        outcome,
        midnight_core::TransferMoveFinalizeOutcome::Removed { .. }
    ));
    assert!(cleaned.is_err());
    assert!(confirmed);
    let kept = vec![stage.file_name().unwrap().to_owned()];
    assert_eq!(
        flushes,
        [(stage.clone(), kept.clone()), (parent.clone(), kept)]
    );
    assert_eq!(
        fs::read(stage.join("another program's file")).unwrap(),
        b"kept"
    );
}

/// A confirmation that runs before the stage cleanup cannot confirm the removal: the
/// stage, which holds the unlinked name, was not flushed. Then, as without a confirmation,
/// the stage cleanup flushes the source folder itself, as for a restored source.
#[test]
fn a_removal_is_unconfirmed_unless_its_stage_cleanup_ran_first() {
    let Some((_temp, parent)) = fixture() else {
        return;
    };
    let cancel = Cancellation::default();
    for confirmed in [false, true] {
        let path = parent.join("source");
        fs::write(&path, b"verified original").unwrap();
        let (source, capture) = prepare_native(&path, &cancel).unwrap();
        capture.capture(&cancel).unwrap();
        let mut finalizer = capture.prepare_finalization(&cancel).unwrap();
        finalizer.finalize(&cancel);
        let cleanup = capture.take_stage_cleanup().unwrap();
        if confirmed {
            let confirmation = finalizer.take_removal_confirmation().unwrap();
            assert!(!confirmation.confirm(&mut midnight_core::TransferDurabilityRound::default()));
        }
        drop(finalizer);
        drop(source);
        drop(capture);
        let (cleaned, flushes) = flushed(&parent, || cleanup.cleanup());
        cleaned.unwrap();
        assert_eq!(flushes, [(parent.clone(), vec![])], "{confirmed}");
        assert_eq!(fs::read_dir(&parent).unwrap().count(), 0);
    }
}
