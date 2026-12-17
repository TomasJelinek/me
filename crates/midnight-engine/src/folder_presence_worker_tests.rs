use super::*;
use std::sync::mpsc as blocking;

struct Blocked {
    files: Arc<Files>,
    entered: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release: Mutex<blocking::Receiver<()>>,
}
impl DirectoryService for Blocked {
    fn read_directory(
        &self,
        path: &Path,
        cancel: &Cancellation,
        emit: &mut dyn FnMut(Entry) -> bool,
    ) -> Result<(), FsError> {
        if let Some(entered) = self.entered.lock().unwrap().take() {
            entered.send(()).unwrap();
            self.release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
        }
        self.files.read_directory(path, cancel, emit)
    }
    fn entry_metadata(&self, _: &Path) -> Result<EntryMetadata, FsError> {
        panic!("presence must not request entry metadata")
    }
}
impl VolumeService for Blocked {
    fn list_volumes(&self) -> Result<Vec<Volume>, FsError> {
        panic!("presence must not query volumes")
    }
}
impl StorageService for Blocked {
    fn space_info(&self, _: &Path) -> Result<SpaceInfo, FsError> {
        panic!("presence must not query space")
    }
}

#[tokio::test]
async fn blocked_presence_keeps_only_latest_viewport_and_cancels_obsolete_receipts() {
    let (original, snapshots, files) = fixture();
    let (entered, waiting) = tokio::sync::oneshot::channel();
    let (release, released) = blocking::sync_channel(1);
    let filesystem = Arc::new(Blocked {
        files: files.clone(),
        entered: Mutex::new(Some(entered)),
        release: Mutex::new(released),
    });
    let (sender, mut events) = tokio::sync::mpsc::channel(8);
    let mut tasks = ResidentTasks::default();
    let (_owner, resident) =
        midnight_work_budget::resident::Owner::start("presence-test", 2).unwrap();
    let controller = Controller::new(
        &resident,
        TaskLifetime::testing(filesystem.clone()),
        crate::ReportArena::testing(),
        filesystem,
        snapshots,
        std::array::from_fn(|_| Arc::new(Semaphore::new(1))),
        Outbox {
            sender,
            wakeup: Arc::new(|| {}),
        },
        &mut tasks,
    );
    let request = |revision, id| {
        Arc::new(FolderPresenceRequest {
            root: original.root.clone(),
            revision: FolderPresenceRevision(revision),
            visible: vec![EntryId(id)],
            cancel: Cancellation::default(),
        })
    };
    let first = request(1, 1);
    controller.submit(first.clone()).await;
    tokio::time::timeout(Duration::from_secs(3), waiting)
        .await
        .unwrap()
        .unwrap();
    let second = request(2, 2);
    controller.submit(second.clone()).await;
    let latest = request(3, 3);
    controller.submit(latest.clone()).await;
    assert!(first.cancel.is_cancelled());
    assert!(second.cancel.is_cancelled());
    release.send(()).unwrap();
    let event = tokio::time::timeout(Duration::from_secs(3), events.recv())
        .await
        .unwrap()
        .unwrap();
    let Event::FolderPresence(snapshot) = event else {
        panic!("unexpected receipt")
    };
    assert_eq!(snapshot.revision, latest.revision);
    assert_eq!(
        &*snapshot.values,
        &[(EntryId(3), FolderPresence::HasFolders)]
    );
    assert_eq!(files.visited.lock().unwrap().len(), 2);
    assert!(events.try_recv().is_err());
    drop(controller);
    tokio::time::timeout(Duration::from_secs(3), async {
        while tasks.join_next().await.is_some() {}
    })
    .await
    .unwrap();
}

/// A pane's authorization: lists `denied` (which this process may not read) with one
/// subfolder, and counts its listings.
struct Authorized {
    root: PathBuf,
    denied: PathBuf,
    listed: Mutex<Vec<PathBuf>>,
}
impl midnight_core::ElevatedListingSession for Authorized {
    fn root(&self) -> &Path {
        &self.root
    }
    fn is_live(&self) -> bool {
        true
    }
    fn read_directory(
        &self,
        path: &Path,
        _: &Cancellation,
        emit: &mut dyn FnMut(Entry) -> bool,
    ) -> Result<(), midnight_core::SessionListingError> {
        self.listed.lock().unwrap().push(path.into());
        if path != self.denied {
            return Err(midnight_core::SessionListingError::Failed(
                FsError::from_io(
                    "authorized directory listing",
                    path,
                    std::io::ErrorKind::NotFound.into(),
                ),
            ));
        }
        emit(Entry::new(
            EntryId(1),
            path.join("subfolder"),
            EntryKind::Directory,
        ));
        Ok(())
    }
}

/// The user's report: after Retry with authorization, the folders of the authorized listing
/// that this process may not read showed a red "cannot open" mark although entering them
/// works. Their presence is probed through the pane's session instead; the other pane's
/// session, or none, leaves the denial.
#[tokio::test]
async fn denied_folders_of_an_authorized_listing_are_probed_through_its_session() {
    let (original, snapshots, files) = fixture();
    let folder = original.root.entries[0].path.parent().unwrap().to_owned();
    let denied = folder.join("denied-link");
    files.missing.lock().unwrap().push(folder.join("offscreen"));
    for (pane, expected) in [(PaneId::Left, true), (PaneId::Right, false)] {
        let session = Arc::new(Authorized {
            root: folder.clone(),
            denied: denied.clone(),
            listed: Mutex::default(),
        });
        let (sender, mut events) = tokio::sync::mpsc::channel(8);
        let mut tasks = ResidentTasks::default();
        let (_owner, resident) =
            midnight_work_budget::resident::Owner::start("presence-test", 2).unwrap();
        let controller = Controller::new(
            &resident,
            TaskLifetime::testing(files.clone()),
            crate::ReportArena::testing(),
            files.clone(),
            snapshots.clone(),
            std::array::from_fn(|_| Arc::new(Semaphore::new(1))),
            Outbox {
                sender,
                wakeup: Arc::new(|| {}),
            },
            &mut tasks,
        )
        .with_authorizations(crate::authorized_sessions::AuthorizedSessions::authorized(
            pane,
            session.clone(),
        ));
        controller
            .submit(Arc::new(FolderPresenceRequest {
                root: original.root.clone(),
                revision: FolderPresenceRevision(1),
                visible: vec![EntryId(3), EntryId(5), EntryId(7)],
                cancel: Cancellation::default(),
            }))
            .await;
        let event = tokio::time::timeout(Duration::from_secs(3), events.recv())
            .await
            .unwrap()
            .unwrap();
        let Event::FolderPresence(snapshot) = event else {
            panic!("unexpected receipt")
        };
        assert_eq!(snapshot.values[0], (EntryId(3), FolderPresence::HasFolders));
        // A folder that is gone is not asked about: only a denial is.
        assert!(
            matches!(
                snapshot.values[1],
                (EntryId(5), FolderPresence::Unavailable(_))
            ),
            "{:?}",
            snapshot.values
        );
        if expected {
            assert_eq!(snapshot.values[2], (EntryId(7), FolderPresence::HasFolders));
            // Only the denied folder goes through the authorization.
            assert_eq!(
                *session.listed.lock().unwrap(),
                std::slice::from_ref(&denied)
            );
        } else {
            assert!(
                matches!(
                    snapshot.values[2],
                    (EntryId(7), FolderPresence::Unavailable(_))
                ),
                "{:?}",
                snapshot.values
            );
            assert!(session.listed.lock().unwrap().is_empty());
        }
        drop(controller);
        tokio::time::timeout(Duration::from_secs(3), async {
            while tasks.join_next().await.is_some() {}
        })
        .await
        .unwrap();
    }
}
