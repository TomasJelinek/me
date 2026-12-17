//! What a copy would leave behind (`TransferSource::uncarried`): a file whose alternate
//! data streams the destination cannot store is asked about before anything is staged;
//! a download's `Zone.Identifier` alone is left behind unasked. Accept copies it without
//! them, and a Move then removes the source; Skip keeps it; Accept all stops asking.
use super::*;
use std::ffi::OsStr;

fn stream(path: &Path, name: &str) -> PathBuf {
    PathBuf::from(format!("{}:{name}", path.display()))
}

#[tokio::test]
async fn a_move_asks_before_leaving_streams_behind_and_keeps_a_skipped_source() {
    let (_temp, parent) = moves::protected_fixture();
    let sources: Vec<PathBuf> = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"]
        .iter()
        .map(|name| parent.join(name))
        .collect();
    for source in &sources {
        fs::write(source, b"data").unwrap();
    }
    for source in &sources[..4] {
        fs::write(stream(source, "notes"), b"kept").unwrap();
    }
    // A download's mark of origin alone asks nothing.
    fs::write(stream(&sources[4], "Zone.Identifier"), b"[ZoneTransfer]").unwrap();
    let destination = parent.join("destination");
    fs::create_dir(&destination).unwrap();
    let mut harness = streamless(false);
    harness
        .controller
        .enqueue_metadata(MetadataTransferRequest {
            extras: Default::default(),
            input: MetadataTransferInput::Paths(request(1, &sources, &destination)),
            intent: TransferIntent::Move,
            metadata: TransferMetadataPolicy::ContentOnly,
        })
        .await;
    let mut asked = Vec::new();
    let done = loop {
        match harness.next().await {
            CopyEvent::Failure(failure) => {
                assert_eq!(failure.stage, CopyErrorStage::LosingData, "{failure:?}");
                assert!(failure.can_skip && !failure.can_retry, "{failure:?}");
                assert!(
                    failure
                        .error
                        .message
                        .starts_with("Moving this file here would lose its ")
                        && failure
                            .error
                            .message
                            .ends_with("alternate data stream \"notes\"."),
                    "{}",
                    failure.error.message
                );
                let name = failure
                    .source
                    .as_deref()
                    .and_then(Path::file_name)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                let choice = match name.as_str() {
                    "a.txt" => CopyChoice::Accept { all: false },
                    "b.txt" => CopyChoice::Skip,
                    "c.txt" => CopyChoice::Accept { all: true },
                    other => panic!("asked about {other} after Accept all"),
                };
                asked.push(name);
                harness
                    .controller
                    .decide(CopyDecision {
                        id: failure.id,
                        version: failure.version,
                        choice,
                    })
                    .await;
            }
            CopyEvent::Progress(progress) if progress.state.is_terminal() => break progress,
            _ => {}
        }
    };
    assert_eq!(asked, ["a.txt", "b.txt", "c.txt"]);
    assert_eq!(done.skipped, 1, "{done:?}");
    // Each file moved without data is counted and named once.
    assert_eq!((done.left_behind, done.note_count), (4, 4), "{done:?}");
    assert!(
        done.notes.iter().any(|note| note
            .starts_with("Copied without alternate data stream \"Zone.Identifier\": ")
            && note.ends_with("e.txt")),
        "{:?}",
        done.notes
    );
    assert_eq!(
        done.native_entries_moved, 0,
        "copied across volumes: {done:?}"
    );
    for (index, source) in sources.iter().enumerate() {
        let name = source.file_name().unwrap();
        let copy = destination.join(name);
        if index == 1 {
            // Skipped: the source keeps its stream, and nothing was copied.
            assert_eq!(fs::read(stream(source, "notes")).unwrap(), b"kept");
            assert!(!copy.exists());
        } else {
            assert!(!source.exists(), "{name:?} moved");
            assert_eq!(fs::read(&copy).unwrap(), b"data");
            // The copy carries no stream: it was accepted without them.
            assert!(fs::read(stream(&copy, "notes")).is_err());
            assert!(fs::read(stream(&copy, "Zone.Identifier")).is_err());
        }
    }
    harness.close().await;
}

fn streamless(fail_staging: bool) -> Harness {
    Harness::new(Some(Arc::new(Streamless(
        moves::CrossDeviceService(midnight_platform::LocalFileSystem::new(None)),
        fail_staging,
    ))))
}

#[tokio::test]
async fn skipping_a_staging_failure_after_accept_does_not_report_a_copy() {
    let (_temp, parent) = moves::protected_fixture();
    let source = parent.join("source.txt");
    let destination = parent.join("destination");
    fs::create_dir(&destination).unwrap();
    fs::write(&source, b"data").unwrap();
    fs::write(stream(&source, "notes"), b"kept").unwrap();
    let mut harness = streamless(true);
    harness
        .controller
        .enqueue(request(1, std::slice::from_ref(&source), &destination))
        .await;
    let mut decisions = 0;
    let done = loop {
        match harness.next().await {
            CopyEvent::Failure(failure) => {
                let choice = match decisions {
                    0 => {
                        assert_eq!(failure.stage, CopyErrorStage::LosingData);
                        CopyChoice::Accept { all: false }
                    }
                    1 => {
                        assert!(
                            failure.error.message.contains("staging refused"),
                            "{failure:?}"
                        );
                        CopyChoice::Skip
                    }
                    _ => panic!("unexpected failure: {failure:?}"),
                };
                decisions += 1;
                harness
                    .controller
                    .decide(CopyDecision {
                        id: failure.id,
                        version: failure.version,
                        choice,
                    })
                    .await;
            }
            CopyEvent::Progress(progress) if progress.state.is_terminal() => break progress,
            _ => {}
        }
    };
    assert_eq!(decisions, 2);
    assert_eq!(
        (done.files_completed, done.skipped, done.left_behind),
        (0, 1, 0)
    );
    assert!(
        !done
            .notes
            .iter()
            .any(|note| note.starts_with("Copied without"))
    );
    assert_eq!(fs::read(stream(&source, "notes")).unwrap(), b"kept");
    assert!(!destination.join("source.txt").exists());
    harness.close().await;
}

/// A cross-device service whose destination folders store no named streams (as FAT
/// and some shares), on the native filesystem.
struct Streamless(moves::CrossDeviceService, bool);
impl midnight_core::AuditedSynchronousTransferService for Streamless {}
impl TransferService for Streamless {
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
        self.0
            .prepare_transfer_destination(path, cancel)
            .map(|inner| NoStreams::wrap(inner, self.1))
    }
    fn prepare_move_destination(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<Arc<dyn TransferDirectory>, FsError> {
        self.0
            .prepare_move_destination(path, cancel)
            .map(|inner| NoStreams::wrap(inner, self.1))
    }
    fn prepare_move_source(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<PreparedTransferMove, FsError> {
        self.0.prepare_move_source(path, cancel)
    }
}
struct NoStreams(Arc<dyn TransferDirectory>, bool);
impl NoStreams {
    fn wrap(inner: Arc<dyn TransferDirectory>, fail_staging: bool) -> Arc<dyn TransferDirectory> {
        Arc::new(Self(inner, fail_staging))
    }
}
impl TransferDirectory for NoStreams {
    fn stores_named_streams(&self) -> bool {
        false
    }
    fn native_child_namespace_scope(
        &self,
        name: &OsStr,
        kind: EntryKind,
        cancel: &Cancellation,
    ) -> Result<Option<Arc<dyn TransferNamespacePin>>, FsError> {
        self.0.native_child_namespace_scope(name, kind, cancel)
    }
    fn stage_file_with_metadata(
        &self,
        policy: TransferMetadataPolicy,
        cancel: &Cancellation,
    ) -> Result<Box<dyn StagedTransferFile>, FsError> {
        self.0.stage_file_with_metadata(policy, cancel)
    }
    fn path(&self) -> &Path {
        self.0.path()
    }
    fn identity(&self) -> TransferIdentity {
        self.0.identity()
    }
    fn capabilities(&self) -> TransferCapabilities {
        self.0.capabilities()
    }
    fn prepare_target(
        &self,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<Option<Arc<dyn TransferTarget>>, FsError> {
        self.0.prepare_target(name, cancel)
    }
    fn prepare_target_with(
        &self,
        name: &OsStr,
        revisions: TransferRevisionPolicy,
        cancel: &Cancellation,
    ) -> Result<Option<Arc<dyn TransferTarget>>, FsError> {
        self.0.prepare_target_with(name, revisions, cancel)
    }
    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        self.0.revalidate(cancel)
    }
    fn set_published_permissions(
        &self,
        unix_mode: u32,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        self.0.set_published_permissions(unix_mode, cancel)
    }
    fn apply_preserved_metadata(
        &self,
        metadata: &TransferPreservedMetadata,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        self.0.apply_preserved_metadata(metadata, cancel)
    }
    fn inspect(
        &self,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<Option<TransferEntry>, FsError> {
        self.0.inspect(name, cancel)
    }
    fn ancestor_identities(
        &self,
        cancel: &Cancellation,
    ) -> Result<Option<Vec<TransferIdentity>>, FsError> {
        self.0.ancestor_identities(cancel)
    }
    fn reject_source_ancestor(
        &self,
        source: TransferIdentity,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        self.0.reject_source_ancestor(source, cancel)
    }
    fn create_directory(
        &self,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<Arc<dyn TransferDirectory>, FsError> {
        self.0
            .create_directory(name, cancel)
            .map(|inner| Self::wrap(inner, self.1))
    }
    fn stage_file(&self, cancel: &Cancellation) -> Result<Box<dyn StagedTransferFile>, FsError> {
        self.0.stage_file(cancel)
    }
    fn stage_job_file(
        &self,
        cancel: &Cancellation,
    ) -> Result<Box<dyn StagedTransferFile>, FsError> {
        if self.1 {
            return Err(FsError::from_io(
                "stage",
                self.path(),
                std::io::Error::other("staging refused"),
            ));
        }
        self.0.stage_job_file(cancel)
    }
    fn finish_staging(&self) -> Result<(), FsError> {
        self.0.finish_staging()
    }
}
