//! Exercise verified cross-volume phases using owned fixtures on one test volume.
//! Only the native eligibility answer is injected; real pinned reads, staging,
//! publication, proof, restoration and finalization remain the platform's code.
use super::*;

pub(in super::super) struct CrossDeviceService(
    pub(in super::super) midnight_platform::LocalFileSystem,
);
// This native-delegating fixture retains only synchronous authority and host counters.
impl midnight_core::AuditedSynchronousTransferService for CrossDeviceService {}
impl TransferService for CrossDeviceService {
    fn prepare_transfer_source(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<Box<dyn TransferSource>, FsError> {
        self.0.prepare_transfer_source(path, cancel)
    }
    fn prepare_transfer_destination(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<Arc<dyn TransferDirectory>, FsError> {
        self.0.prepare_transfer_destination(path, cancel)
    }
    fn prepare_move_destination(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<Arc<dyn TransferDirectory>, FsError> {
        self.0.prepare_move_destination(path, cancel)
    }
    fn prepare_move_source(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<PreparedTransferMove, FsError> {
        self.0.prepare_move_source(path, cancel).map(wrap)
    }
}
fn wrap_entry(entry: PreparedTransferMoveEntry) -> PreparedTransferMoveEntry {
    match entry {
        PreparedTransferMoveEntry::Ordinary(prepared) => {
            PreparedTransferMoveEntry::Ordinary(wrap(prepared))
        }
        link => link,
    }
}
fn wrap(prepared: PreparedTransferMove) -> PreparedTransferMove {
    PreparedTransferMove {
        source: Box::new(Source(prepared.source)),
        capture: Arc::new(Capture(prepared.capture)),
    }
}
struct Source(Box<dyn TransferSource>);
impl TransferSource for Source {
    fn discover(
        &self,
        cancel: &Cancellation,
        visit: &mut dyn FnMut(&MutationItem),
    ) -> Result<(), FsError> {
        self.0.discover(cancel, visit)
    }
    fn entry(&self) -> &TransferEntry {
        self.0.entry()
    }
    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        self.0.revalidate(cancel)
    }
    fn open_for_reading(&self, cancel: &Cancellation) -> Result<(), FsError> {
        self.0.open_for_reading(cancel)
    }
    fn read_chunk(&mut self, bytes: &mut [u8], cancel: &Cancellation) -> Result<usize, FsError> {
        self.0.read_chunk(bytes, cancel)
    }
    fn next_child(
        &mut self,
        cancel: &Cancellation,
    ) -> Result<Option<Box<dyn TransferSource>>, FsError> {
        self.0.next_child(cancel)
    }
    fn next_move_child(
        &mut self,
        cancel: &Cancellation,
    ) -> Result<Option<PreparedTransferMove>, FsError> {
        self.0.next_move_child(cancel).map(|child| child.map(wrap))
    }
    fn next_move_child_or_failure(
        &mut self,
        links: CopyLinkPolicy,
        cancel: &Cancellation,
    ) -> Result<Option<TransferMoveChild>, FsError> {
        self.0
            .next_move_child_or_failure(links, cancel)
            .map(|child| child.map(|child| child.map(wrap_entry)))
    }
    fn prepare_move_child(
        &self,
        name: &OsStr,
        links: CopyLinkPolicy,
        cancel: &Cancellation,
    ) -> Result<PreparedTransferMoveEntry, FsError> {
        self.0
            .prepare_move_child(name, links, cancel)
            .map(wrap_entry)
    }
    fn rewind_for_validation(
        &mut self,
        cancel: &Cancellation,
    ) -> Result<Box<dyn TransferReadGuard>, FsError> {
        self.0.rewind_for_validation(cancel)
    }
    fn seek_for_validation(&mut self, offset: u64, cancel: &Cancellation) -> Result<u64, FsError> {
        self.0.seek_for_validation(offset, cancel)
    }
    fn prepare_modified_time(
        &self,
        cancel: &Cancellation,
    ) -> Result<Box<dyn TransferModifiedTimePin>, FsError> {
        self.0.prepare_modified_time(cancel)
    }
    fn preserved_metadata(
        &self,
        cancel: &Cancellation,
    ) -> Result<TransferPreservedMetadata, FsError> {
        self.0.preserved_metadata(cancel)
    }
    fn supports_read_retry(&self) -> bool {
        self.0.supports_read_retry()
    }
    fn retry_read_from(&mut self, offset: u64, cancel: &Cancellation) -> Result<(), FsError> {
        self.0.retry_read_from(offset, cancel)
    }
    fn named_streams(&mut self, cancel: &Cancellation) -> Vec<midnight_core::TransferNamedStream> {
        self.0.named_streams(cancel)
    }
    fn named_streams_copied(&mut self, streams: &[midnight_core::TransferNamedStream]) {
        self.0.named_streams_copied(streams);
    }
    fn uncarried(
        &self,
        extras: midnight_core::TransferExtras,
        stores_named_streams: bool,
        cancel: &Cancellation,
    ) -> Result<midnight_core::TransferUncarried, FsError> {
        self.0.uncarried(extras, stores_named_streams, cancel)
    }
    fn accept_uncarried(&self) {
        self.0.accept_uncarried();
    }
    fn extended_metadata(
        &self,
        cancel: &Cancellation,
    ) -> Result<midnight_core::TransferExtendedMetadata, FsError> {
        self.0.extended_metadata(cancel)
    }
}
struct Capture(Arc<dyn TransferMoveCapture>);
impl TransferMoveCapture for Capture {
    fn entry(&self) -> &TransferEntry {
        self.0.entry()
    }
    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        self.0.revalidate(cancel)
    }
    fn try_native_move(
        &self,
        _: &dyn TransferDirectory,
        _: &OsStr,
        _: Option<(Arc<dyn TransferTarget>, TransferReplacementPolicy)>,
        _: &Cancellation,
    ) -> Result<TransferNativeMoveOutcome, FsError> {
        Ok(TransferNativeMoveOutcome::CrossDevice)
    }
    fn preflight_finalization(&self, cancel: &Cancellation) -> Result<(), FsError> {
        self.0.preflight_finalization(cancel)
    }
    fn prepare_finalization(
        &self,
        cancel: &Cancellation,
    ) -> Result<Box<dyn TransferMoveFinalizer>, FsError> {
        self.0.prepare_finalization(cancel)
    }
    fn remove_empty_directory(
        &self,
        cancel: &Cancellation,
    ) -> Result<TransferDirectoryRemoval, FsError> {
        self.0.remove_empty_directory(cancel)
    }
    fn take_removal_confirmation(&self) -> Option<Box<dyn TransferDurabilityConfirmation>> {
        self.0.take_removal_confirmation()
    }
    fn capture(&self, cancel: &Cancellation) -> Result<TransferMoveCaptureOutcome, FsError> {
        self.0.capture(cancel)
    }
    fn restore(&self) -> Result<(), FsError> {
        self.0.restore()
    }
    fn restoration_completed(&self) -> bool {
        self.0.restoration_completed()
    }
    fn take_stage_cleanup(&self) -> Option<Box<dyn TransferMoveStageCleanup>> {
        self.0.take_stage_cleanup()
    }
}
