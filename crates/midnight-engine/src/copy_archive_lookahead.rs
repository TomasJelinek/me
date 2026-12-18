//! Stage small independent archive siblings in order. With per-file sync,
//! also submit their pages for writeback before the first fsync.
use super::*;

// A group holds at most 4 MiB of copy buffers, including the current file.
// Each step prepares or syncs at most one sibling so Stop and Pause stay responsive.
pub(super) const GROUP_FILES: usize = 16;
const MAX_SIBLING_BYTES: u64 = 256 * 1024;
type Child = Result<Option<TransferChild>, FsError>;

#[derive(Default)]
pub(super) struct Queue {
    files: VecDeque<(Box<EntryWork>, Result<(), FsError>)>,
    // A conflict or failed lookup must wait behind every already staged sibling.
    child: Option<Child>,
}

impl Queue {
    fn can_extend(&self) -> bool {
        self.child.is_none()
            && self.files.len() < GROUP_FILES - 1
            && self.files.back().is_none_or(|(work, result)| {
                result.is_ok()
                    && work
                        .copy
                        .as_ref()
                        .is_some_and(|copy| copy.phase() == CopyPhase::Syncing)
            })
    }
}

impl Job {
    pub(super) fn stage_archive_sibling(
        &mut self,
        current: &mut VerifiedFileCopy,
        current_size: Option<u64>,
    ) -> Result<bool, FsError> {
        if !self.archive_lookahead.can_extend()
            || self.reopened_child.is_some()
            || !self.is_archive_folder_copy()
            || current_size.is_none_or(|size| size > MAX_SIBLING_BYTES)
            || self.cancel.pause_requested()
        {
            return Ok(false);
        }
        let frame = self
            .stack
            .last_mut()
            .expect("archive folder copy has a frame");
        if !frame.source.has_ready_file_child(MAX_SIBLING_BYTES)
            || (self.copy_sync.is_none()
                && self.archive_lookahead.files.is_empty()
                && !current.prepare_writeback(&self.cancel)?)
        {
            return Ok(false);
        }

        if self.archive_lookahead.files.is_empty() {
            current.mark_read_ahead();
        }
        let child = frame.source.next_child_or_failure(&self.cancel);
        let Ok(Some(Ok(source))) = child else {
            self.archive_lookahead.child = Some(child);
            return Ok(true);
        };
        let destination = frame.destination.clone();
        let entry = &source.entry().item;
        let name = entry.path.file_name();
        // Keep directory traversal and any unusual provider response on the normal path.
        if source.virtual_identity().is_none()
            || entry.kind != EntryKind::File
            || entry
                .metadata
                .size
                .is_none_or(|size| size > MAX_SIBLING_BYTES)
            || name.is_none()
        {
            self.archive_lookahead.child = Some(Ok(Some(Ok(source))));
            return Ok(true);
        }
        let name = name.expect("validated sibling name").to_owned();
        let mut work = ownership::Armed::new(EntryWork::new(
            source,
            destination,
            name,
            EntryRemoval::Copy,
        ));
        let target = work.destination.inspect(&work.name, &self.cancel);
        if matches!(target, Ok(Some(_))) {
            // Conflict state and consent are created only when the sibling becomes current.
            let source = work
                .source
                .take()
                .expect("sibling source is still unstarted");
            self.archive_lookahead.child = Some(Ok(Some(Ok(source))));
            drop(work.into_inner());
            return Ok(true);
        }
        // Keep the stage and any error in order behind the preceding file.
        let result = target.and_then(|_| self.write_archive_sibling(&mut work));
        self.archive_lookahead
            .files
            .push_back((Box::new(work.into_inner()), result));
        Ok(true)
    }

    fn write_archive_sibling(&self, work: &mut EntryWork) -> Result<(), FsError> {
        let source = work.source.as_mut().expect("unstarted sibling source");
        source.revalidate(&self.cancel)?;
        source.open_for_reading(&self.cancel)?;
        work.preserved = self.read_preserved(source.as_ref());
        source.mark_read_ahead();
        let stage =
            preserve_job::job_stage(self.stages_metadata(), &work.destination, &self.cancel)?;
        let source = work.source.take().expect("unstarted sibling source");
        let copy = VerifiedFileCopy::new_with_verification(source, stage, self.verification)?;
        let copy = work.copy.insert(copy);
        // At most a full small block and an EOF check. A short read can continue
        // through the normal state machine after this sibling becomes current.
        for _ in 0..2 {
            if self.cancel.is_cancelled() || self.cancel.pause_requested() {
                break;
            }
            if copy.step(&self.cancel)? == CopyPhase::Syncing {
                if self.copy_sync.is_none() {
                    copy.prepare_writeback(&self.cancel)?;
                }
                break;
            }
        }
        Ok(())
    }

    /// Keep each checked sync ahead of the first publication in this group.
    /// A sibling failure is reported in order, as with a write failure.
    pub(super) fn sync_archive_sibling(&mut self) -> bool {
        if self.cancel.is_cancelled() || self.cancel.pause_requested() {
            return false;
        }
        for (work, result) in &mut self.archive_lookahead.files {
            if result.is_ok()
                && let Some(copy) = &mut work.copy
                && copy.phase() == CopyPhase::Syncing
            {
                *result = copy.step(&self.cancel).map(|_| ());
                return true;
            }
        }
        false
    }

    pub(super) fn take_archive_child(&mut self) -> Option<Child> {
        self.archive_lookahead.child.take()
    }

    pub(super) fn resume_archive_sibling(&mut self, allow_deferred: bool) -> Option<Step> {
        let (work, result) = self.archive_lookahead.files.pop_front()?;
        let work = ownership::Armed::new(*work);
        let result = if let Some(copy) = &work.copy {
            self.progress
                .copied_bytes
                .checked_add(copy.copied_bytes())
                .ok_or_else(|| {
                    error(
                        &work.entry.item.path,
                        io::ErrorKind::InvalidData,
                        "Copied byte total overflow.",
                    )
                })
                .and_then(|copied| {
                    self.progress.copied_bytes = copied;
                    self.start_verification_pass()
                })
                .and(result)
        } else {
            result
        };
        Some(match result {
            Ok(()) => self.process(work.into_inner(), allow_deferred),
            Err(failure) => {
                self.progress.current_path = Some(work.shown.clone());
                self.current = Some(work.into_inner());
                self.wait_for_failure(failure, failures::Context::Entry)
            }
        })
    }

    pub(super) fn cleanup_archive_siblings(&mut self) {
        self.archive_lookahead.child.take();
        while let Some((work, result)) = self.archive_lookahead.files.pop_front() {
            let mut work = ownership::Armed::new(*work);
            self.cleanup_work(&mut work);
            drop(work.into_inner());
            if let Err(failure) = result
                && failure.kind != io::ErrorKind::Interrupted
            {
                self.record_decided_error(failure);
            }
        }
    }
}
