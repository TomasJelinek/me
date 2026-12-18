//! Bounded independent SHA-256 readback; native adapters own all filesystem publication.
use midnight_core::{
    Cancellation, EntryKind, FsError, StagedTransferFile, TransferCopyPublication, TransferEntry,
    TransferIdentity, TransferModifiedTimePin, TransferPublication, TransferReplacementPolicy,
    TransferSource, TransferTarget, TransferVerification,
};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    io::{self, SeekFrom},
    path::Path,
    sync::Arc,
};

#[path = "transfer_proof.rs"]
mod proof;
pub use proof::{FileProofPhase, VerifiedFileProof};
#[path = "transfer_retry.rs"]
mod retry;
use retry::RetryCheckpoint;
#[path = "transfer_edges.rs"]
mod edges;
use edges::Edges;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyPhase {
    Copying,
    Syncing,
    Verifying,
    ReadyToPublish,
    Published,
    RecoveryRequired,
    Failed,
}

#[derive(Clone, Copy)]
enum PublicationMode {
    NoReplace,
    DeferDirectorySync,
    Replace,
}

pub struct VerifiedFileCopy {
    source: Box<dyn TransferSource>,
    stage: Box<dyn StagedTransferFile>,
    phase: CopyPhase,
    buffer: Vec<u8>,
    source_hash: Sha256,
    edges: Option<Edges>,
    target_hash: Sha256,
    copied: u64,
    verified: u64,
    proof_eligible: bool,
    modified_time: Option<Box<dyn TransferModifiedTimePin>>,
    pending: usize,
    retry_checkpoint: Option<RetryCheckpoint>,
    failure_stage: midnight_core::CopyErrorStage,
}
impl VerifiedFileCopy {
    // An admitted job runs each call inside `transfer_io::with_transfer_io_permit_from`, which
    // validates and borrows its retained Shared I/O permit for the call's duration.
    pub fn new(
        source: Box<dyn TransferSource>,
        stage: Box<dyn StagedTransferFile>,
    ) -> Result<Self, FsError> {
        Self::new_with_verification(source, stage, TransferVerification::default())
    }
    /// The copy's read and readback buffer: as large as the file, from one byte up to one
    /// 256 KiB block, so that copying many small files allocates no full block each.
    fn buffer_len(size: u64) -> usize {
        const BLOCK: u64 = 256 * 1024;
        size.clamp(1, BLOCK) as usize
    }
    pub fn new_with_verification(
        source: Box<dyn TransferSource>,
        mut stage: Box<dyn StagedTransferFile>,
        verification: TransferVerification,
    ) -> Result<Self, FsError> {
        if source.entry().item.kind != EntryKind::File
            || source.entry().item.metadata.size.is_none()
        {
            let failure = failure(
                &source.entry().item.path,
                "a regular source file with known length is required",
            );
            return Err(match stage.cleanup() {
                Ok(()) => failure,
                Err(mut cleanup) => {
                    cleanup
                        .message
                        .push_str(&format!("; initial operation failed: {failure}"));
                    cleanup
                }
            });
        }
        let buffer = vec![0; Self::buffer_len(source.entry().item.metadata.size.unwrap_or(0))];
        let edges = (verification == TransferVerification::SizeAndSamples)
            .then(|| Edges::new(source.entry().item.metadata.size.unwrap_or(0)));
        Ok(Self {
            source,
            stage,
            phase: CopyPhase::Copying,
            buffer,
            source_hash: Sha256::new(),
            edges,
            target_hash: Sha256::new(),
            copied: 0,
            verified: 0,
            proof_eligible: false,
            modified_time: None,
            pending: 0,
            retry_checkpoint: None,
            failure_stage: midnight_core::CopyErrorStage::Reading,
        })
    }
    /// `pin`: a source metadata pin captured before any source data read.
    pub fn new_with_options(
        source: Box<dyn TransferSource>,
        stage: Box<dyn StagedTransferFile>,
        pin: Option<Box<dyn TransferModifiedTimePin>>,
        verification: TransferVerification,
    ) -> Result<Self, FsError> {
        let mut copy = Self::new_with_verification(source, stage, verification)?;
        copy.modified_time = pin;
        Ok(copy)
    }
    pub fn phase(&self) -> CopyPhase {
        self.phase
    }
    /// Waiting for siblings can outlive the last source read. Check the
    /// container again during verification and immediately before publication.
    pub fn mark_read_ahead(&mut self) {
        self.source.mark_read_ahead();
    }

    /// Ask the provider to prepare this stage's written bytes for per-file sync.
    /// The Syncing step still checks durability, then rewinds for verification.
    pub fn prepare_writeback(&mut self, cancel: &Cancellation) -> Result<bool, FsError> {
        let path = &self.source.entry().item.path;
        if self.phase != CopyPhase::Syncing {
            return Err(failure(
                path,
                "writeback requires a completely written stage",
            ));
        }
        let result = {
            let _permit = io_permit(cancel, path)?;
            self.stage.prepare_writeback(cancel)
        };
        if let Err(failure) = &result {
            self.failure_stage = midnight_core::CopyErrorStage::Syncing;
            self.retry_checkpoint = Some(RetryCheckpoint::Sync);
            self.record_failure(failure, cancel);
        }
        result
    }

    pub fn copied_bytes(&self) -> u64 {
        self.copied
    }
    pub fn verified_bytes(&self) -> u64 {
        self.verified
    }
    /// Explicit worker-side cancellation cleanup lets callers surface native cleanup
    /// errors. Dropping the job also drops the owned staging inode as a final guard.
    pub fn cleanup(&mut self) -> Result<(), FsError> {
        self.retry_checkpoint = None;
        if !matches!(
            self.phase,
            CopyPhase::Published | CopyPhase::RecoveryRequired
        ) {
            self.phase = CopyPhase::Failed;
        }
        self.stage.cleanup()
    }
    /// At most one 256 KiB block, or bounded sync/metadata finalization. Individual
    /// Standalone native calls share the process I/O budget. An admitted job
    /// retains its lifetime permit; no nested call acquires another admission.
    pub fn step(&mut self, cancel: &Cancellation) -> Result<CopyPhase, FsError> {
        if self.phase == CopyPhase::Failed {
            return Err(failure(
                &self.source.entry().item.path,
                "failed copy cannot resume without an explicit retry",
            ));
        }
        self.retry_checkpoint = None;
        let result = self.advance(cancel);
        if let Err(error) = &result {
            self.record_failure(error, cancel);
        } else {
            self.retry_checkpoint = None;
        }
        result
    }
    fn advance(&mut self, cancel: &Cancellation) -> Result<CopyPhase, FsError> {
        let path = &self.source.entry().item.path;
        check_cancel(cancel, path)?;
        match self.phase {
            CopyPhase::Copying => {
                let count = if self.pending != 0 {
                    self.pending
                } else {
                    self.failure_stage = midnight_core::CopyErrorStage::Reading;
                    self.retry_checkpoint = self
                        .source
                        .supports_read_retry()
                        .then_some(RetryCheckpoint::SourceRead);
                    let _permit = io_permit(cancel, path)?;
                    let count = self.source.read_chunk(&mut self.buffer, cancel)?;
                    if count > self.buffer.len() {
                        return Err(failure(
                            &self.source.entry().item.path,
                            "provider returned an invalid read length",
                        ));
                    }
                    self.pending = count;
                    count
                };
                if count == 0 {
                    {
                        let _permit = io_permit(cancel, &self.source.entry().item.path)?;
                        self.source.revalidate(cancel)?;
                    }
                    if Some(self.copied) != self.source.entry().item.metadata.size {
                        return Err(failure(
                            &self.source.entry().item.path,
                            "source length changed during copy",
                        ));
                    }
                    self.phase = CopyPhase::Syncing;
                } else {
                    self.failure_stage = midnight_core::CopyErrorStage::Writing;
                    self.retry_checkpoint = Some(RetryCheckpoint::PendingWrite);
                    let path = &self.source.entry().item.path;
                    let copied = self
                        .copied
                        .checked_add(count as u64)
                        .ok_or_else(|| failure(path, "copied byte count overflow"))?;
                    if self
                        .source
                        .entry()
                        .item
                        .metadata
                        .size
                        .is_some_and(|size| copied > size)
                    {
                        return Err(failure(path, "source grew during copy"));
                    }
                    {
                        let _permit = io_permit(cancel, path)?;
                        self.stage
                            .write_all(&self.buffer[..count])
                            .map_err(|e| io_error(path, e))?;
                    }
                    if let Some(edges) = &mut self.edges {
                        edges.update(&self.buffer[..count]);
                    } else {
                        self.source_hash.update(&self.buffer[..count]);
                    }
                    self.copied = copied;
                    self.pending = 0;
                }
            }
            CopyPhase::Syncing => {
                self.failure_stage = midnight_core::CopyErrorStage::Syncing;
                self.retry_checkpoint = Some(RetryCheckpoint::Sync);
                let _permit = io_permit(cancel, path)?;
                self.stage.flush().map_err(|e| io_error(path, e))?;
                self.stage.sync(cancel)?;
                self.stage
                    .seek(SeekFrom::Start(0))
                    .map_err(|e| io_error(path, e))?;
                self.phase = CopyPhase::Verifying;
            }
            CopyPhase::Verifying => {
                self.failure_stage = midnight_core::CopyErrorStage::Verifying;
                self.retry_checkpoint = Some(RetryCheckpoint::Verify);
                if self.edges.is_some() {
                    self.verify_edges(cancel)?;
                    return Ok(self.phase);
                }
                let count = {
                    let _permit = io_permit(cancel, path)?;
                    self.stage
                        .read(&mut self.buffer)
                        .map_err(|e| io_error(path, e))?
                };
                if count > self.buffer.len() {
                    return Err(failure(path, "provider returned an invalid read length"));
                }
                if count == 0 {
                    if self.verified != self.copied
                        || {
                            let _permit = io_permit(cancel, path)?;
                            self.stage.len()?
                        } != self.copied
                        || self.source_hash.clone().finalize()
                            != self.target_hash.clone().finalize()
                    {
                        return Err(failure(
                            path,
                            "independent target checksum or length verification failed",
                        ));
                    }
                    self.finish_readback(cancel)?;
                } else {
                    self.verified = self
                        .verified
                        .checked_add(count as u64)
                        .ok_or_else(|| failure(path, "verified byte count overflow"))?;
                    if self.verified > self.copied {
                        return Err(failure(path, "target grew during verification"));
                    }
                    self.target_hash.update(&self.buffer[..count]);
                }
            }
            CopyPhase::ReadyToPublish | CopyPhase::Published => {}
            CopyPhase::RecoveryRequired => {
                return Err(failure(
                    path,
                    "copy has committed recovery data and cannot resume",
                ));
            }
            CopyPhase::Failed => return Err(failure(path, "failed copy cannot resume")),
        }
        Ok(self.phase)
    }
    fn finish_readback(&mut self, cancel: &Cancellation) -> Result<(), FsError> {
        let _permit = io_permit(cancel, &self.source.entry().item.path)?;
        self.source.revalidate(cancel)?;
        // Named streams go first: writing one changes the stage's modified time.
        self.copy_named_streams(cancel)?;
        if let Some(pin) = &self.modified_time {
            let path = &self.source.entry().item.path;
            pin.revalidate(cancel)?;
            self.stage.set_modified_time(pin.modified(), cancel)?;
            check_cancel(cancel, path)?;
            self.stage.sync(cancel)?;
            check_cancel(cancel, path)?;
            if self.stage.modified_time(cancel)? != pin.modified() {
                return Err(failure(
                    path,
                    "required modified time was not retained exactly",
                ));
            }
            pin.revalidate(cancel)?;
        }
        self.phase = CopyPhase::ReadyToPublish;
        Ok(())
    }
    /// Carry the source's named data streams (`TransferSource::named_streams`) where the
    /// stage's volume stores them, each read back and compared before the source learns
    /// that they were copied. A destination that cannot store them, or refuses one, gets
    /// the data alone, as before; a Move then keeps a source that has them. A stream that
    /// reads back different fails the copy.
    fn copy_named_streams(&mut self, cancel: &Cancellation) -> Result<(), FsError> {
        let streams = self.source.named_streams(cancel);
        let path = &self.source.entry().item.path;
        check_cancel(cancel, path)?;
        if streams.is_empty() || !self.stage.stores_named_streams() {
            return Ok(());
        }
        for stream in &streams {
            if self.stage.write_named_stream(stream, cancel).is_err() {
                return Ok(());
            }
            check_cancel(cancel, path)?;
        }
        for stream in &streams {
            let limit = stream.data.len() as u64;
            if self.stage.read_named_stream(&stream.name, limit, cancel)? != stream.data {
                return Err(failure(
                    path,
                    "independent verification of a named stream failed",
                ));
            }
            check_cancel(cancel, path)?;
        }
        self.source.named_streams_copied(&streams);
        Ok(())
    }
    fn verify_edges(&mut self, cancel: &Cancellation) -> Result<(), FsError> {
        let path = &self.source.entry().item.path;
        let (offset, maximum) = Edges::range(self.copied, self.verified, self.buffer.len());
        let count = {
            let _permit = io_permit(cancel, path)?;
            if self.stage.len()? != self.copied {
                return Err(failure(
                    path,
                    "independent target length verification failed",
                ));
            }
            if maximum == 0 {
                0
            } else {
                if self
                    .stage
                    .seek(SeekFrom::Start(offset))
                    .map_err(|e| io_error(path, e))?
                    != offset
                {
                    return Err(failure(path, "stage did not seek to verification range"));
                }
                self.stage
                    .read(&mut self.buffer[..maximum])
                    .map_err(|e| io_error(path, e))?
            }
        };
        if maximum == 0 {
            return self.finish_readback(cancel);
        }
        if count == 0
            || count > maximum
            || !self.edges.as_ref().is_some_and(|edges| {
                edges.matches(self.copied, self.verified, &self.buffer[..count])
            })
        {
            return Err(failure(
                path,
                "independent first/middle/last block verification failed",
            ));
        }
        self.verified += count as u64;
        Ok(())
    }
    /// Publication is separate so a conflict never blocks a worker. A no-replace
    /// collision leaves the verified stage ready for an explicit different name.
    pub fn publish(
        &mut self,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<TransferPublication, FsError> {
        self.publish_with(name, cancel, PublicationMode::NoReplace)
            .map(TransferCopyPublication::confirm)
    }

    /// The caller owns a pending directory sync after the verified file has its name.
    pub fn publish_deferred(
        &mut self,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<TransferCopyPublication, FsError> {
        self.publish_with(name, cancel, PublicationMode::DeferDirectorySync)
    }

    /// Bind explicit consent to the existing stage, including a late collision
    /// after readback. This never replays or replaces the consumed source stream.
    pub fn prepare_replacement(
        &mut self,
        name: &OsStr,
        expected: Arc<dyn TransferTarget>,
        policy: TransferReplacementPolicy,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        if matches!(
            self.phase,
            CopyPhase::Published | CopyPhase::RecoveryRequired | CopyPhase::Failed
        ) {
            return self.prepare_replacement_attempt(name, expected, policy, cancel);
        }
        self.failure_stage = midnight_core::CopyErrorStage::Preparing;
        self.retry_checkpoint = Some(RetryCheckpoint::Preparation(self.phase));
        let result = self.prepare_replacement_attempt(name, expected, policy, cancel);
        match &result {
            Err(error) if error.kind == io::ErrorKind::AlreadyExists => {
                self.retry_checkpoint = None
            }
            Err(error) => self.record_failure(error, cancel),
            Ok(()) => self.retry_checkpoint = None,
        }
        result
    }

    fn prepare_replacement_attempt(
        &mut self,
        name: &OsStr,
        expected: Arc<dyn TransferTarget>,
        policy: TransferReplacementPolicy,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        let path = &self.source.entry().item.path;
        check_cancel(cancel, path)?;
        if matches!(
            self.phase,
            CopyPhase::Published | CopyPhase::RecoveryRequired | CopyPhase::Failed
        ) {
            return Err(failure(
                path,
                "a terminal copy cannot accept replacement consent",
            ));
        }
        let _permit = io_permit(cancel, path)?;
        if let Err(error) = self.source.revalidate(cancel) {
            self.phase = CopyPhase::Failed;
            return Err(error);
        }
        if let Some(pin) = &self.modified_time
            && let Err(error) = pin.revalidate(cancel)
        {
            self.phase = CopyPhase::Failed;
            return Err(error);
        }
        self.stage
            .prepare_replacement(name, expected, policy, cancel)
    }

    /// Replacement shares the full verification gate with no-replace publication.
    pub fn publish_replace(
        &mut self,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<TransferPublication, FsError> {
        self.publish_with(name, cancel, PublicationMode::Replace)
            .map(TransferCopyPublication::confirm)
    }

    fn publish_with(
        &mut self,
        name: &OsStr,
        cancel: &Cancellation,
        mode: PublicationMode,
    ) -> Result<TransferCopyPublication, FsError> {
        if self.phase != CopyPhase::ReadyToPublish {
            return self.publish_attempt(name, cancel, mode);
        }
        self.failure_stage = midnight_core::CopyErrorStage::Publishing;
        self.retry_checkpoint = Some(RetryCheckpoint::Publish);
        let result = self.publish_attempt(name, cancel, mode);
        match &result {
            Err(error) if error.kind == io::ErrorKind::AlreadyExists => {
                // Existing conflict handling reuses the verified stage directly.
                self.retry_checkpoint = None;
            }
            Err(error) => self.record_failure(error, cancel),
            Ok(_) => self.retry_checkpoint = None,
        }
        result
    }

    fn publish_attempt(
        &mut self,
        name: &OsStr,
        cancel: &Cancellation,
        mode: PublicationMode,
    ) -> Result<TransferCopyPublication, FsError> {
        let path = &self.source.entry().item.path;
        check_cancel(cancel, path)?;
        if self.phase != CopyPhase::ReadyToPublish {
            return Err(failure(
                path,
                "the copy must be completely verified before it is put in place",
            ));
        }
        let _permit = io_permit(cancel, path)?;
        if let Err(error) = self.source.revalidate(cancel) {
            self.phase = CopyPhase::Failed;
            return Err(error);
        }
        let metadata = self
            .modified_time
            .as_ref()
            .map(|pin| {
                pin.revalidate(cancel)?;
                if self.stage.modified_time(cancel)? != pin.modified() {
                    return Err(failure(
                        path,
                        "the required modified time changed before the copy was put in place",
                    ));
                }
                Ok::<(), FsError>(())
            })
            .transpose();
        if let Err(error) = metadata {
            self.phase = CopyPhase::Failed;
            return Err(error);
        }
        // The stage stays private until here; the published copy gets the source's
        // ordinary permission bits where the platform has them, or those of any new
        // file (0666 before the umask) when the source has no recorded mode.
        let unix_mode = self.source.entry().item.metadata.unix_mode;
        if let Err(error) = self
            .stage
            .set_published_permissions(unix_mode.unwrap_or(0o666), cancel)
        {
            self.phase = CopyPhase::Failed;
            return Err(error);
        }
        let outcome = match mode {
            PublicationMode::NoReplace => {
                TransferCopyPublication::Finished(self.stage.publish_no_replace(name, cancel)?)
            }
            PublicationMode::DeferDirectorySync => {
                self.stage.publish_no_replace_deferred(name, cancel)?
            }
            PublicationMode::Replace => {
                TransferCopyPublication::Finished(self.stage.publish_replace(name, cancel)?)
            }
        };
        self.proof_eligible = matches!(
            outcome,
            TransferCopyPublication::Finished(
                TransferPublication::Published(_) | TransferPublication::Replaced { .. }
            )
        );
        self.phase = if matches!(
            outcome,
            TransferCopyPublication::Finished(TransferPublication::RecoveryRequired { .. })
        ) {
            CopyPhase::RecoveryRequired
        } else {
            CopyPhase::Published
        };
        Ok(outcome)
    }

    /// Give the published copy `metadata` (`TransferMetadataPolicy::
    /// PreserveTimesAndAttributes`) through the stage's own handle, before a Move's proof
    /// reads it. Verification already read the copy, so it cannot change the access time
    /// kept here. An error leaves the published copy as it is and is a warning for the
    /// caller, never a failure of this copy.
    pub fn apply_preserved_metadata(
        &mut self,
        metadata: &midnight_core::TransferPreservedMetadata,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        let path = &self.source.entry().item.path;
        check_cancel(cancel, path)?;
        if self.phase != CopyPhase::Published {
            return Err(failure(
                path,
                "times and attributes are preserved only on a published copy",
            ));
        }
        let _permit = io_permit(cancel, path)?;
        self.stage.apply_preserved_metadata(metadata, cancel)
    }
}
fn io_permit(
    cancel: &Cancellation,
    path: &Path,
) -> Result<crate::transfer_io::CallPermit, FsError> {
    crate::transfer_io::acquire_transfer_call(cancel, path)
}
fn check_cancel(cancel: &Cancellation, path: &Path) -> Result<(), FsError> {
    if cancel.is_cancelled() {
        Err(io_error(path, io::ErrorKind::Interrupted.into()))
    } else {
        Ok(())
    }
}
fn io_error(path: &Path, error: io::Error) -> FsError {
    FsError::from_io("verified copy", path, error)
}
fn failure(path: &Path, message: &str) -> FsError {
    FsError::from_io(
        "verified copy",
        path,
        std::io::Error::new(std::io::ErrorKind::InvalidData, message),
    )
}
#[cfg(test)]
#[path = "transfer_tests.rs"]
mod tests;
