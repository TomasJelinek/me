//! Preserved times and attributes (`TransferMetadataPolicy::PreserveTimesAndAttributes`).
//! Each source is read once, as the traversal reaches it, before its content or listing
//! is read; a file's copy gets them right after publication, a folder this job created
//! once its frame completes (after its contents and its staging folder), so the
//! traversal's bounded stack is the only state and no item is visited again. What a
//! destination cannot take is a warning, never a failure of the copy.
use super::*;

/// What a file or folder source carried when the job read it; None when the job does not
/// preserve metadata or the folder existed before (Merge).
pub(super) type Preserved = Option<Result<TransferPreservedMetadata, FsError>>;

/// A file's question about what its copy would leave behind (`Job::settle_uncarried`).
#[derive(Default)]
pub(super) struct Uncarried {
    /// The entry's pending failure is that question (`CopyErrorStage::LosingData`).
    pub(super) question: bool,
    /// `CopyChoice::Accept` answered it for this file.
    pub(super) accepted: bool,
    /// What this attempt would omit. Only a published copy earns a note.
    pending: Option<String>,
}

/// One scope for every warning of this kind, so that "Skip all this warning type" covers
/// all of them, whatever the native error.
pub(super) fn warning_scope() -> failures::Scope {
    failures::Scope::warning(CopyErrorStage::PreservingMetadata)
}

/// A stage for one copied file of the job: one whose handle may set the copy's times and
/// attributes when the job preserves them.
pub(super) fn job_stage(
    preserve: bool,
    destination: &Arc<dyn TransferDirectory>,
    cancel: &Cancellation,
) -> Result<Box<dyn StagedTransferFile>, FsError> {
    if preserve {
        destination
            .stage_file_with_metadata(TransferMetadataPolicy::PreserveTimesAndAttributes, cancel)
    } else {
        destination.stage_job_file(cancel)
    }
}

impl Job {
    /// The job's frozen choice, captured with its request.
    pub(in crate::copy_operations) fn set_preserve_metadata(&mut self, preserve: bool) {
        self.preserve = preserve;
    }

    /// The dialog's switches, frozen with the request.
    pub(in crate::copy_operations) fn set_extras(&mut self, extras: TransferExtras) {
        self.extras = extras;
    }

    /// Whether the job's stages must take times, attributes or extended metadata
    /// (`job_stage`).
    pub(super) fn stages_metadata(&self) -> bool {
        self.preserve || self.extras.extended_metadata
    }

    /// Ask, before `work`'s file is staged, about what its copy would leave behind
    /// (`TransferSource::uncarried`): the question is the entry's failure
    /// (`CopyErrorStage::LosingData`), answered by `CopyChoice::Accept`, Skip or Cancel.
    /// What the job's switches leave out, and what describes only the original, goes
    /// without asking. Whatever is left behind is accepted on the source, so that a Move
    /// may remove it.
    pub(super) fn settle_uncarried(&mut self, work: &mut EntryWork) -> Result<(), FsError> {
        work.uncarried.question = false;
        work.uncarried.pending = None;
        let source = work.source.as_ref().expect("unstarted entry source");
        let stores = work.destination.stores_named_streams();
        let uncarried = source.uncarried(self.extras, stores, &self.cancel)?;
        if uncarried.asked.is_empty() && uncarried.dropped.is_empty() {
            return Ok(());
        }
        let moving = work.removal == EntryRemoval::Ordinary;
        if !uncarried.asked.is_empty() && !work.uncarried.accepted && !self.uncarried_all {
            work.uncarried.question = true;
            let action = if moving { "Moving" } else { "Copying" };
            let lost = match uncarried.asked.split_last() {
                Some((last, [])) => last.clone(),
                Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
                None => String::new(),
            };
            return Err(error(
                &work.entry.item.path,
                io::ErrorKind::Unsupported,
                &format!("{action} this file here would lose its {lost}."),
            ));
        }
        source.accept_uncarried();
        let mut left = uncarried.asked;
        left.extend(uncarried.dropped);
        work.uncarried.pending = Some(left.join(", "));
        Ok(())
    }

    /// A failed stage, cancelled transfer or skipped file leaves the source
    /// intact. A published copy counts once, even if a Move later keeps its source.
    pub(super) fn note_uncarried(&mut self, work: &mut EntryWork) {
        if let Some(left) = work.uncarried.pending.take() {
            self.progress.left_behind = self.progress.left_behind.saturating_add(1);
            self.progress
                .add_note(format!("Copied without {left}: {}", work.shown.display()));
        }
    }

    /// `CopyChoice::Accept`: the current file, and with `all` every later one, goes
    /// without what it cannot carry.
    pub(super) fn accept_uncarried(&mut self, all: bool) {
        self.uncarried_all |= all;
        if let Some(work) = self.current.as_mut() {
            work.uncarried.accepted = true;
            work.uncarried.question = false;
        }
    }

    /// Read `source`'s times and attributes when the job preserves them: a file's after
    /// it was opened for reading, before its first byte; a folder's before its listing.
    /// An archive member's recorded time is read as an instant here, where the job's
    /// locale is known (`ArchiveTimestamp::instant`).
    /// With `TransferExtras::extended_metadata` it also reads the source's extended
    /// attributes and permissions; without preserved times only those are set.
    pub(super) fn read_preserved(&self, source: &dyn TransferSource) -> Preserved {
        if !self.stages_metadata() {
            return None;
        }
        let metadata = if self.preserve {
            source.preserved_metadata(&self.cancel).map(|mut metadata| {
                if let Some(recorded) = source.recorded_modified() {
                    let locale = self.locale.as_ref().map(|locale| locale.service());
                    metadata.modified = recorded.instant(locale.as_deref());
                }
                metadata
            })
        } else {
            Ok(TransferPreservedMetadata::default())
        };
        Some(metadata.and_then(|mut metadata| {
            if self.extras.extended_metadata {
                metadata.extended = Some(source.extended_metadata(&self.cancel)?);
            }
            Ok(metadata)
        }))
    }

    /// Give the just published copy of `work` its source's times and attributes, before
    /// a Move's proof reads it.
    pub(super) fn preserve_file(&mut self, work: &mut EntryWork) {
        let Some(preserved) = work.preserved.take() else {
            return;
        };
        let result = preserved.and_then(|metadata| {
            work.copy
                .as_mut()
                .ok_or_else(|| {
                    error(
                        &work.entry.item.path,
                        io::ErrorKind::InvalidData,
                        "The published copy is no longer held.",
                    )
                })?
                .apply_preserved_metadata(&metadata, &self.cancel)
        });
        if let Err(failure) = result {
            let destination = work.destination.path().join(&work.name);
            self.metadata_not_preserved(work.shown.clone(), destination, failure);
        }
    }

    /// Give a folder this job just created its source's extended attributes and
    /// permissions before anything is created in it, so that its contents inherit those
    /// permissions; its times and attributes wait for `preserve_folder`.
    pub(super) fn preserve_created_folder(
        &mut self,
        source: &dyn TransferSource,
        destination: &dyn TransferDirectory,
        preserved: &mut Preserved,
    ) {
        let Some(Ok(metadata)) = preserved.as_mut() else {
            return;
        };
        let Some(extended) = metadata.extended.take() else {
            return;
        };
        if !self.preserve {
            *preserved = None;
        }
        let now = TransferPreservedMetadata {
            extended: Some(extended),
            ..TransferPreservedMetadata::default()
        };
        if let Err(failure) = destination.apply_preserved_metadata(&now, &self.cancel) {
            let shown = source
                .display_path()
                .unwrap_or(&source.entry().item.path)
                .to_path_buf();
            self.metadata_not_preserved(shown, destination.path().to_path_buf(), failure);
        }
    }

    /// Give the top frame's folder, which this job created and whose contents and staging
    /// are finished, its source folder's times and attributes.
    pub(super) fn preserve_folder(&mut self) {
        let Some(frame) = self.stack.last_mut() else {
            return;
        };
        let Some(preserved) = frame.preserved.take() else {
            return;
        };
        let destination = frame.destination.clone();
        let source = frame
            .source
            .display_path()
            .unwrap_or(&frame.source.entry().item.path)
            .to_path_buf();
        let result = preserved
            .and_then(|metadata| destination.apply_preserved_metadata(&metadata, &self.cancel));
        if let Err(failure) = result {
            self.metadata_not_preserved(source, destination.path().to_path_buf(), failure);
        }
    }

    /// Count and name an item whose times or attributes were not all preserved, and ask
    /// about the first one before the next step unless the user chose to skip this
    /// warning for the job. A cancelled job only stops.
    fn metadata_not_preserved(
        &mut self,
        source: std::path::PathBuf,
        destination: std::path::PathBuf,
        failure: FsError,
    ) {
        if self.cancel.is_cancelled() {
            return;
        }
        self.progress.metadata_not_preserved =
            self.progress.metadata_not_preserved.saturating_add(1);
        self.progress.add_note(format!(
            "Times, attributes or permissions not preserved: {} ({})",
            destination.display(),
            failure.message
        ));
        if self.warning.is_none() && !self.skipped_errors.contains(&warning_scope()) {
            self.warning = Some(failures::Committed {
                error: failure,
                stage: CopyErrorStage::PreservingMetadata,
                source: Some(source),
                destination,
                entry: None,
                leaves_source: false,
            });
        }
    }
}
