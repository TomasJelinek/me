//! Live-validated removal of the selected file in its private temporary directory.
//! Checks detect observed changes; Linux has no content/identity-conditional unlink.
//!
//! A removal is saved to disk by one flush of the source folder, after the empty private
//! stage is removed from it ([`Removal`]): the folder then holds neither the source's
//! name nor the stage, and the stage that held the unlinked name no longer exists. The
//! capture and the unlink flush nothing themselves (transfers.md, "Move flushes on
//! Linux"); the verified copy was saved on its own volume before the capture began.
use super::super::destination::{recovery::Revision, sync_folder};
use super::*;
use midnight_core::{
    TransferDurabilityConfirmation, TransferDurabilityRound, TransferMoveFinalizeOutcome,
    TransferMoveFinalizer, TransferSourceRemoval,
};

/// Whether a Move may remove the regular file `file` once its copy is verified. A file
/// with other names (hard links) loses only the moved name, as Delete removes it. A file
/// owned by another user is kept: the read lease that keeps writers out between the last
/// check and the removal needs ownership, and without it a write made meanwhile would be
/// lost with the source.
pub(super) fn qualify(file: &File, path: &Path) -> Result<(), FsError> {
    let metadata = file.metadata().map_err(|e| error(path, e))?;
    if !metadata.is_file() {
        return Err(unsupported(
            path,
            "Verified Move removes only regular files; source removal refused",
        ));
    }
    if metadata.uid() != rustix::process::geteuid().as_raw() {
        return Err(unsupported(
            path,
            "it belongs to another user, so a Move cannot keep other programs from writing \
             to it while it removes it; it stays where it is. Copy it instead",
        ));
    }
    Ok(())
}

pub(super) fn prepare(
    capture: &Capture,
    cancel: &Cancellation,
) -> Result<Box<dyn TransferMoveFinalizer>, FsError> {
    checked(cancel, &capture.entry.item.path)?;
    let lease = capture.read_lease(cancel)?;
    // Extended attributes the copy did not carry stay unless the job settled them; the
    // preflight leaves them to the copy's question.
    capture
        .settled
        .check(&capture._file, &capture.entry.item.path)?;
    let mut state = capture.state.lock().unwrap_or_else(|e| e.into_inner());
    let Some(TransferMoveCaptureOutcome::Captured { source, recovery }) = &state.outcome else {
        return Err(invalid(
            &capture.entry.item.path,
            "source has no successful temporary staging",
        ));
    };
    if recovery.identity != Some(capture.entry.identity) {
        return Err(invalid(
            source,
            "staged source identity differs from the selected original",
        ));
    }
    let directory = state
        .retained
        .as_ref()
        .ok_or_else(|| invalid(source, "temporary source directory authority missing"))?
        .clone();
    let stage = Arc::new(StageAfterRemoval::default());
    let finalizer = Finalizer {
        source: source.clone(),
        receipt: recovery.clone(),
        directory,
        name: capture.name.clone(),
        file: capture._file.clone(),
        lease,
        revision: Revision::of(&capture._file, source)?,
        outcome: None,
        parent: capture.parent.clone(),
        stage: stage.clone(),
        confirmation: None,
    };
    finalizer.revalidate(cancel)?;
    // The capture's stage cleanup reports what became of the stage to this removal.
    state.removal = Some(stage);
    Ok(Box::new(finalizer))
}

/// What became of the private stage of a removed source, which the removal's
/// confirmation ([`Removal`]) needs and the capture's stage cleanup records.
#[derive(Debug, Default)]
pub(super) struct StageAfterRemoval(Mutex<StageState>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum StageState {
    /// No confirmation was handed over: the stage cleanup flushes the source folder
    /// after removing the stage, as for a restored source.
    #[default]
    Unconfirmed,
    /// The removal's confirmation was handed over and the stage cleanup has not run.
    Waiting,
    /// The stage cleanup removed the empty stage without flushing the source folder,
    /// which the confirmation flushes next.
    Removed,
    /// The stage cleanup could not remove the stage and flushed it instead, as it holds
    /// the unlinked name: whether that flush succeeded.
    Kept { saved: bool },
}

impl StageAfterRemoval {
    fn get(&self) -> StageState {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn set(&self, state: StageState) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = state;
    }
    /// Whether the removal's confirmation flushes the source folder after the stage
    /// cleanup, which then leaves that flush to it.
    pub(super) fn confirmed_later(&self) -> bool {
        self.get() == StageState::Waiting
    }
    /// The stage cleanup removed the stage without flushing the source folder.
    pub(super) fn removed(&self) {
        self.set(StageState::Removed);
    }
    /// The stage cleanup kept the stage and flushed it: `saved` is that flush's result.
    pub(super) fn kept(&self, saved: bool) {
        self.set(StageState::Kept { saved });
    }
}

/// The confirmation of an unlinked source: the source folder's flush after the stage
/// cleanup, which runs first and removes the empty stage from that folder. The flush then
/// saves the capture's rename out of the folder and the stage's removal, and with the stage
/// gone, the unlink inside it; the capture and the unlink were not flushed. If the stage
/// cleanup kept the stage, it flushed the stage itself; if it has not run, the removal is
/// unconfirmed and that cleanup flushes the folder itself. Holds the source folder, never
/// the removed file or the stage.
struct Removal {
    parent: destination::Directory,
    stage: Arc<StageAfterRemoval>,
}

impl TransferDurabilityConfirmation for Removal {
    fn confirm(self: Box<Self>, round: &mut TransferDurabilityRound) -> bool {
        let stage = match self.stage.get() {
            StageState::Removed => true,
            StageState::Kept { saved } => saved,
            // Run before the stage cleanup: that cleanup flushes the folder itself.
            StageState::Unconfirmed | StageState::Waiting => {
                self.stage.set(StageState::Unconfirmed);
                false
            }
        };
        let parent = &self.parent;
        let saved = round.folder(parent.identity(), || {
            sync_folder(parent.native_file(), parent.path()).is_ok()
        });
        stage && saved
    }
}

struct Finalizer {
    source: PathBuf,
    receipt: TransferRecovery,
    directory: destination::Directory,
    name: OsString,
    file: Arc<File>,
    lease: Arc<lease::ReadLease>,
    revision: Revision,
    outcome: Option<TransferMoveFinalizeOutcome>,
    /// The source folder, which holds the stage.
    parent: destination::Directory,
    stage: Arc<StageAfterRemoval>,
    /// Set by a successful removal until it is handed over.
    confirmation: Option<Removal>,
}

impl TransferMoveFinalizer for Finalizer {
    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        checked(cancel, &self.source)?;
        self.lease.revalidate(&self.source)?;
        self.directory.revalidate(cancel)?;
        qualify(&self.file, &self.source)?;
        if self.receipt.identity != Some(identity(&self.file, &self.source)?)
            // Move only. The read lease still reports writers: a moved ctime alone is no
            // change (VIEW-05).
            || !self.revision.matches(
                Revision::of(&self.file, &self.source)?,
                midnight_core::TransferRevisionPolicy::AcceptChangeTimeOnly,
            )
            || self
                .directory
                .inspect(&self.name, cancel)?
                .map(|entry| entry.identity)
                != self.receipt.identity
        {
            return Err(invalid(
                &self.source,
                "source revision or temporary binding changed; original retained",
            ));
        }
        self.lease.revalidate(&self.source)
    }

    fn finalize(&mut self, cancel: &Cancellation) -> TransferMoveFinalizeOutcome {
        if let Some(outcome) = &self.outcome {
            return outcome.clone();
        }
        let removal = namespace::change(cancel, |mut change| {
            self.revalidate(cancel).and_then(|()| {
                checked(cancel, &self.source)?;
                self.directory
                    .namespace_announce(&self.name, &mut change, cancel)?;
                // No path reopen or referent traversal. The directory is private and
                // held; the selected inode, its revision and lease were just checked.
                // This is a live operation, not atomic compare-and-unlink. Arbitrary
                // descheduling across a forced lease timeout remains a documented limit.
                rustix::fs::unlinkat(
                    self.directory.native_file(),
                    &self.name,
                    rustix::fs::AtFlags::empty(),
                )
                .map_err(|e| error(&self.source, e.into()))?;
                self.directory.namespace_changed(&self.name);
                Ok(())
            })
        });
        let outcome = match removal {
            Ok(()) => {
                // Saved by the confirmation, after the stage cleanup; not flushed here.
                self.confirmation = Some(Removal {
                    parent: self.parent.clone(),
                    stage: self.stage.clone(),
                });
                TransferMoveFinalizeOutcome::Removed {
                    source: self.source.clone(),
                    recovery: self.receipt.clone(),
                    state: TransferSourceRemoval::Unlinked,
                    durability_confirmed: false,
                }
            }
            Err(error) => TransferMoveFinalizeOutcome::Retained {
                source: self.source.clone(),
                recovery: self.receipt.clone(),
                error,
            },
        };
        self.outcome = Some(outcome.clone());
        outcome
    }

    /// The flush of the source folder that saves the removal, which the engine runs after
    /// the capture's stage cleanup. Without it the removal stays unconfirmed, and the stage
    /// cleanup flushes the source folder itself.
    fn take_removal_confirmation(&mut self) -> Option<Box<dyn TransferDurabilityConfirmation>> {
        let confirmation = self.confirmation.take()?;
        confirmation.stage.set(StageState::Waiting);
        Some(Box::new(confirmation))
    }
}
