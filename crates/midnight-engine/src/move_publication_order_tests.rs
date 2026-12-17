//! A Move from another volume removes a source only after its copy is published with its
//! folder saved to disk, and Linux saves the removal by one flush of the source folder,
//! which runs after the private stage is removed (`PendingRemoval::count_around_stage_cleanup`).
use super::super::publication::{DURABILITY_UNCONFIRMED, Service as Publishing};
use super::*;
use std::sync::atomic::AtomicU8;

type Log = Arc<Mutex<Vec<String>>>;

/// The verified (cross-device) Move of the native provider into a destination whose first
/// publication reports its folder unsaved; records, for each source, what the job did with
/// it and what it could see then.
struct Recording {
    destination: Publishing,
    moves: CrossDeviceService,
    log: Log,
    copies: PathBuf,
}
impl TransferService for Recording {
    fn prepare_move_source(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<PreparedTransferMove, FsError> {
        let prepared = self.moves.prepare_move_source(path, cancel)?;
        Ok(PreparedTransferMove {
            source: prepared.source,
            capture: Arc::new(Capture {
                inner: prepared.capture,
                log: self.log.clone(),
                copies: self.copies.clone(),
            }),
        })
    }
    fn prepare_move_destination(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<Arc<dyn TransferDirectory>, FsError> {
        self.destination.prepare_move_destination(path, cancel)
    }
    fn prepare_transfer_source(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<Box<dyn TransferSource>, FsError> {
        self.destination.prepare_transfer_source(path, cancel)
    }
    fn prepare_transfer_destination(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<Arc<dyn TransferDirectory>, FsError> {
        self.destination.prepare_transfer_destination(path, cancel)
    }
}

fn name_of(entry: &TransferEntry) -> String {
    entry
        .item
        .path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into()
}

struct Capture {
    inner: Arc<dyn TransferMoveCapture>,
    log: Log,
    copies: PathBuf,
}
impl TransferMoveCapture for Capture {
    fn entry(&self) -> &TransferEntry {
        self.inner.entry()
    }
    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        self.inner.revalidate(cancel)
    }
    fn try_native_move(
        &self,
        destination: &dyn TransferDirectory,
        name: &OsStr,
        replace: Option<(Arc<dyn TransferTarget>, TransferReplacementPolicy)>,
        cancel: &Cancellation,
    ) -> Result<TransferNativeMoveOutcome, FsError> {
        self.inner
            .try_native_move(destination, name, replace, cancel)
    }
    fn preflight_finalization(&self, cancel: &Cancellation) -> Result<(), FsError> {
        self.inner.preflight_finalization(cancel)
    }
    fn capture(&self, cancel: &Cancellation) -> Result<TransferMoveCaptureOutcome, FsError> {
        let name = name_of(self.entry());
        let published = self.copies.join(&name).exists();
        self.log
            .lock()
            .unwrap()
            .push(format!("capture {name}: copy published {published}"));
        self.inner.capture(cancel)
    }
    fn prepare_finalization(
        &self,
        cancel: &Cancellation,
    ) -> Result<Box<dyn TransferMoveFinalizer>, FsError> {
        Ok(Box::new(Finalizer {
            inner: self.inner.prepare_finalization(cancel)?,
            log: self.log.clone(),
            name: name_of(self.entry()),
            stage: None,
        }))
    }
    fn restore(&self) -> Result<(), FsError> {
        self.inner.restore()
    }
    fn restoration_completed(&self) -> bool {
        self.inner.restoration_completed()
    }
    fn take_stage_cleanup(&self) -> Option<Box<dyn TransferMoveStageCleanup>> {
        self.inner.take_stage_cleanup().map(|inner| {
            Box::new(Cleanup {
                inner,
                log: self.log.clone(),
            }) as Box<dyn TransferMoveStageCleanup>
        })
    }
}

struct Finalizer {
    inner: Box<dyn TransferMoveFinalizer>,
    log: Log,
    name: String,
    /// The private stage that held the removed source.
    stage: Option<PathBuf>,
}
impl TransferMoveFinalizer for Finalizer {
    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        self.inner.revalidate(cancel)
    }
    fn finalize(&mut self, cancel: &Cancellation) -> TransferMoveFinalizeOutcome {
        let outcome = self.inner.finalize(cancel);
        if let TransferMoveFinalizeOutcome::Removed { recovery, .. } = &outcome {
            self.stage = recovery.path.parent().map(Path::to_owned);
            self.log
                .lock()
                .unwrap()
                .push(format!("remove {}", self.name));
        }
        outcome
    }
    fn take_removal_confirmation(&mut self) -> Option<Box<dyn TransferDurabilityConfirmation>> {
        let inner = self.inner.take_removal_confirmation()?;
        Some(Box::new(Confirmation {
            inner,
            log: self.log.clone(),
            stage: self.stage.clone()?,
        }))
    }
}

struct Cleanup {
    inner: Box<dyn TransferMoveStageCleanup>,
    log: Log,
}
impl TransferMoveStageCleanup for Cleanup {
    fn path(&self) -> &Path {
        self.inner.path()
    }
    fn cleanup(self: Box<Self>) -> Result<(), FsError> {
        self.log.lock().unwrap().push("stage cleanup".into());
        self.inner.cleanup()
    }
}

struct Confirmation {
    inner: Box<dyn TransferDurabilityConfirmation>,
    log: Log,
    stage: PathBuf,
}
impl TransferDurabilityConfirmation for Confirmation {
    fn confirm(self: Box<Self>, round: &mut TransferDurabilityRound) -> bool {
        let stage = self.stage.exists();
        let confirmed = self.inner.confirm(round);
        self.log
            .lock()
            .unwrap()
            .push(format!("confirm: stage left {stage}, saved {confirmed}"));
        confirmed
    }
}

/// The first copy's folder cannot be saved (its publication's flush fails): its source is
/// never taken, and Skip keeps it. Each other source is taken only once its copy is
/// published, and its removal is confirmed, and counted as saved, after its stage is gone.
#[test]
fn a_source_is_removed_only_after_its_copy_is_saved_and_its_removal_is_confirmed_after_its_stage() {
    let (_temp, parent) = super::directories::tree_fixture();
    let destination = parent.join("destination");
    fs::create_dir(&destination).unwrap();
    let sources: Vec<_> = ["a unsaved", "b", "c"]
        .iter()
        .map(|name| {
            let path = parent.join(name);
            fs::write(&path, format!("verified {name}")).unwrap();
            path
        })
        .collect();
    let log = Log::default();
    let service = Recording {
        destination: Publishing {
            inner: midnight_platform::LocalFileSystem::new(None),
            outcome: Arc::new(AtomicU8::new(DURABILITY_UNCONFIRMED)),
        },
        moves: CrossDeviceService(midnight_platform::LocalFileSystem::new(None)),
        log: log.clone(),
        copies: destination.clone(),
    };
    let request = request(1, &sources, &destination);
    let status = Arc::new(Mutex::new(initial(&CopyInput::move_paths(request.clone()))));
    let mut job =
        worker::Job::prepare_move(request, &service, Cancellation::default(), status).unwrap();
    let mut asked = Vec::new();
    for _ in 0..1000 {
        match job.step() {
            worker::Step::Continue => {}
            worker::Step::Done => break,
            worker::Step::Failure(failure) => {
                assert!(failure.can_skip && !failure.can_retry, "{failure:?}");
                asked.push((failure.stage, failure.source.clone()));
                assert!(job.accept_decision(CopyDecision {
                    id: failure.id,
                    version: failure.version,
                    choice: CopyChoice::Skip,
                }));
            }
            worker::Step::Conflict(conflict) => panic!("{conflict:?}"),
        }
    }
    let done = job.finish();
    assert_eq!(
        asked,
        [(CopyErrorStage::Publishing, Some(sources[0].clone()))],
        "{done:?}"
    );
    assert_eq!(
        *log.lock().unwrap(),
        [
            "capture b: copy published true",
            "remove b",
            "stage cleanup",
            "confirm: stage left false, saved true",
            "capture c: copy published true",
            "remove c",
            "stage cleanup",
            "confirm: stage left false, saved true",
        ]
    );
    assert_eq!(
        done.state,
        CopyOperationState::CompletedWithErrors,
        "{done:?}"
    );
    assert_eq!(done.source_files_removed, 2, "{done:?}");
    assert_eq!(done.source_removal_durability_unconfirmed, 0, "{done:?}");
    // The unsaved copy and its source both stay.
    assert_eq!(fs::read(&sources[0]).unwrap(), b"verified a unsaved");
    for (source, name) in sources.iter().zip(["a unsaved", "b", "c"]) {
        assert_eq!(
            fs::read(destination.join(name)).unwrap(),
            format!("verified {name}").as_bytes()
        );
        assert_eq!(source.exists(), name == "a unsaved");
    }
    let mut left: Vec<_> = fs::read_dir(&parent)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    left.sort();
    // No private stage is left; "item" is the fixture's own.
    assert_eq!(left, ["a unsaved", "destination", "item"]);
}
