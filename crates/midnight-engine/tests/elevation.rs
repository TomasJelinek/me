use midnight_core::{
    Cancellation, Command, DirectoryService, ElevatedDirectoryService, ElevationAvailability,
    Entry, EntryId, EntryKind, EntryMetadata, Event, FsError, NavigationFallbackService,
    NavigationId, PaneId, SortSpec, SpaceInfo, StorageService, VisibleDirectory, Volume,
    VolumeService, WatchService, WatchSubscription,
};
use midnight_engine::Engine;
use std::{
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::mpsc;

#[derive(Default)]
struct Denied(Mutex<Vec<PathBuf>>);
impl DirectoryService for Denied {
    fn read_directory(
        &self,
        path: &Path,
        _: &Cancellation,
        _: &mut dyn FnMut(Entry) -> bool,
    ) -> Result<(), FsError> {
        self.0.lock().unwrap().push(path.to_owned());
        Err(FsError::from_io(
            "list",
            path,
            io::ErrorKind::PermissionDenied.into(),
        ))
    }
    fn entry_metadata(&self, path: &Path) -> Result<EntryMetadata, FsError> {
        panic!("helper metadata must not be reread with ordinary privileges: {path:?}")
    }
}
impl VolumeService for Denied {
    fn list_volumes(&self) -> Result<Vec<Volume>, FsError> {
        Ok(vec![])
    }
}
impl StorageService for Denied {
    fn space_info(&self, path: &Path) -> Result<SpaceInfo, FsError> {
        Err(FsError::from_io(
            "space",
            path,
            io::ErrorKind::PermissionDenied.into(),
        ))
    }
}
#[derive(Default)]
struct Authorized(Mutex<Vec<PathBuf>>);
impl ElevatedDirectoryService for Authorized {
    fn read_directory(
        &self,
        path: &Path,
        cancel: &Cancellation,
        emit: &mut dyn FnMut(Entry) -> bool,
    ) -> Result<(), FsError> {
        self.0.lock().unwrap().push(path.to_owned());
        if !cancel.is_cancelled() {
            let mut entry = Entry::new(EntryId(1), path.join("visible.txt"), EntryKind::File);
            entry.metadata.size = Some(19);
            emit(entry);
        }
        Ok(())
    }
}
async fn next(events: &mut mpsc::Receiver<Event>) -> Event {
    tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_explicit_receipt_retries_captured_path_once_and_preserves_complete_metadata() {
    let path = std::env::current_dir().unwrap().join("denied-unicode-中文");

    let (sender, mut events) = mpsc::channel(32);
    let service = Arc::new(Authorized::default());
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        Arc::new(Denied::default()),
        sender,
    );
    let (commands, receiver) = engine.command_channel(16).unwrap();
    engine
        .configure_elevated_directories()
        .unwrap()
        .install(service.clone());
    let task = tokio::spawn(engine.run(receiver));
    commands
        .send(Command::Navigate {
            pane: PaneId::Left,
            navigation: NavigationId(1),
            path: path.clone(),
            sort: SortSpec::default(),
        })
        .await
        .unwrap();
    while !matches!(
        next(&mut events).await,
        Event::DirectoryElevationAvailable {
            navigation: NavigationId(1),
            ..
        }
    ) {}
    assert!(
        service.0.lock().unwrap().is_empty(),
        "denial must not automatically prompt"
    );
    commands
        .send(Command::RetryDirectoryWithElevation {
            pane: PaneId::Left,
            denied_navigation: NavigationId(1),
            navigation: NavigationId(2),
        })
        .await
        .unwrap();
    loop {
        match next(&mut events).await {
            Event::ListingFinished {
                navigation: NavigationId(2),
                entries,
                ..
            } => {
                assert_eq!(
                    entries[0].native_path(),
                    Some(path.join("visible.txt").as_path())
                );
                assert_eq!(entries[0].metadata.size, Some(19));
                break;
            }
            Event::ListingFailed { error, .. } => panic!("{error}"),
            _ => {}
        }
    }
    commands
        .send(Command::RetryDirectoryWithElevation {
            pane: PaneId::Left,
            denied_navigation: NavigationId(1),
            navigation: NavigationId(3),
        })
        .await
        .unwrap();
    commands.send(Command::Shutdown).await.unwrap();
    task.await.unwrap();
    assert_eq!(*service.0.lock().unwrap(), vec![path]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn background_refresh_denial_never_offers_authorization() {
    let path = std::env::current_dir().unwrap().join("denied");

    let (sender, mut events) = mpsc::channel(32);
    let service = Arc::new(Authorized::default());
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        Arc::new(Denied::default()),
        sender,
    );
    let (commands, receiver) = engine.command_channel(16).unwrap();
    engine
        .configure_elevated_directories()
        .unwrap()
        .install(service.clone());
    let task = tokio::spawn(engine.run(receiver));
    commands
        .send(Command::Refresh {
            pane: PaneId::Left,
            navigation: NavigationId(1),
            path,
            sort: SortSpec::default(),
            scan: None,
        })
        .await
        .unwrap();
    loop {
        match next(&mut events).await {
            Event::DirectoryElevationAvailable { .. } => {
                panic!("background refresh cannot offer elevation")
            }
            Event::ListingFailed { .. } => break,
            _ => {}
        }
    }
    commands.send(Command::Shutdown).await.unwrap();
    task.await.unwrap();
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, Event::DirectoryElevationAvailable { .. }));
    }
    assert!(service.0.lock().unwrap().is_empty());
}

struct FailedAuthorization {
    kind: io::ErrorKind,
    paths: Mutex<Vec<PathBuf>>,
}
impl ElevatedDirectoryService for FailedAuthorization {
    fn read_directory(
        &self,
        path: &Path,
        _: &Cancellation,
        _: &mut dyn FnMut(Entry) -> bool,
    ) -> Result<(), FsError> {
        self.paths.lock().unwrap().push(path.to_owned());
        Err(FsError::from_io(
            "authorized directory listing",
            path,
            io::Error::new(self.kind, "controlled authorization failure"),
        ))
    }
}

struct Fallback {
    root: PathBuf,
    calls: Mutex<usize>,
}
impl NavigationFallbackService for Fallback {
    fn navigation_fallback_root(&self) -> Result<PathBuf, FsError> {
        *self.calls.lock().unwrap() += 1;
        Ok(self.root.clone())
    }
}

async fn assert_failed_authorization_retry(kind: io::ErrorKind) {
    let path = std::env::current_dir().unwrap().join("denied-unicode-中文");

    let (sender, mut events) = mpsc::channel(32);
    let filesystem = Arc::new(Denied::default());
    let service = Arc::new(FailedAuthorization {
        kind,
        paths: Mutex::new(Vec::new()),
    });
    let fallback = Arc::new(Fallback {
        root: path.ancestors().last().unwrap().to_owned(),
        calls: Mutex::new(0),
    });
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        filesystem.clone(),
        sender,
    );
    let (commands, receiver) = engine.command_channel(16).unwrap();
    engine
        .configure_elevated_directories()
        .unwrap()
        .install(service.clone());
    engine
        .configure_navigation_fallback()
        .unwrap()
        .install(fallback.clone());
    let task = tokio::spawn(engine.run(receiver));
    commands
        .send(Command::Navigate {
            pane: PaneId::Left,
            navigation: NavigationId(1),
            path: path.clone(),
            sort: SortSpec::default(),
        })
        .await
        .unwrap();
    loop {
        if let Event::DirectoryElevationAvailable {
            pane,
            navigation,
            path: offered_path,
            availability,
        } = next(&mut events).await
        {
            assert_eq!(availability, ElevationAvailability::Available);
            assert_eq!(pane, PaneId::Left);
            assert_eq!(navigation, NavigationId(1));
            assert_eq!(offered_path, path);
            break;
        }
    }
    assert!(service.paths.lock().unwrap().is_empty());
    commands
        .send(Command::RetryDirectoryWithElevation {
            pane: PaneId::Left,
            denied_navigation: NavigationId(1),
            navigation: NavigationId(2),
        })
        .await
        .unwrap();
    let mut retry_events = Vec::new();
    loop {
        let event = next(&mut events).await;
        let terminal = matches!(
            &event,
            Event::ListingFailed { .. }
                | Event::ListingFinished { .. }
                | Event::ListingFallback { .. }
        );
        retry_events.push(event);
        if terminal {
            break;
        }
    }
    // Neither the consumed receipt nor the failed retry grants another prompt.
    for (denied_navigation, navigation) in [
        (NavigationId(1), NavigationId(3)),
        (NavigationId(2), NavigationId(4)),
    ] {
        commands
            .send(Command::RetryDirectoryWithElevation {
                pane: PaneId::Left,
                denied_navigation,
                navigation,
            })
            .await
            .unwrap();
    }
    commands.send(Command::Shutdown).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
    while let Ok(event) = events.try_recv() {
        retry_events.push(event);
    }
    let mut started = false;
    let mut failed = false;
    for event in retry_events {
        match event {
            Event::ListingStarted {
                pane,
                navigation,
                path: started_path,
            } => {
                assert!(!started, "authorization retry started more than once");
                assert_eq!(pane, PaneId::Left);
                assert_eq!(navigation, NavigationId(2));
                assert_eq!(started_path, path);
                started = true;
            }
            Event::ListingFailed {
                pane,
                navigation,
                error,
            } => {
                assert!(started, "failure must follow the retry's listing start");
                assert!(!failed, "authorization retry failed more than once");
                assert_eq!(pane, PaneId::Left);
                assert_eq!(navigation, NavigationId(2));
                assert_eq!(error.operation, "authorized directory listing");
                assert_eq!(error.path, path);
                assert_eq!(error.kind, kind);
                assert_eq!(error.message, "controlled authorization failure");
                failed = true;
            }
            Event::ListingFinished { .. } => panic!("failed authorization published success"),
            Event::ListingFallback { .. } => panic!("failed authorization changed destination"),
            Event::DirectoryElevationAvailable { .. } => {
                panic!("failed authorization offered another prompt")
            }
            Event::EntriesBatch { .. } | Event::MetadataBatch { .. } => {
                panic!("failed authorization published listing data")
            }
            _ => {}
        }
    }
    assert!(started, "authorization retry did not start");
    assert!(failed, "authorization retry did not report its failure");
    assert_eq!(*service.paths.lock().unwrap(), vec![path.clone()]);
    assert_eq!(*fallback.calls.lock().unwrap(), 0);
    assert_eq!(
        *filesystem.0.lock().unwrap(),
        vec![path],
        "authorization failure must not retry with ordinary privileges"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn still_denied_authorization_retry_reports_failure_without_fallback() {
    assert_failed_authorization_retry(io::ErrorKind::PermissionDenied).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interrupted_authorization_retry_reports_failure_without_fallback() {
    assert_failed_authorization_retry(io::ErrorKind::Interrupted).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_failed_authorization_retry_reports_failure_without_fallback() {
    assert_failed_authorization_retry(io::ErrorKind::Other).await;
}

/// An installation whose retry cannot ask for permission: the availability is checked once
/// per denial, never reads or prompts, and yields no retry receipt.
struct Unavailable {
    checks: Mutex<usize>,
    reads: Mutex<usize>,
}
impl ElevatedDirectoryService for Unavailable {
    fn read_directory(
        &self,
        _: &Path,
        _: &Cancellation,
        _: &mut dyn FnMut(Entry) -> bool,
    ) -> Result<(), FsError> {
        *self.reads.lock().unwrap() += 1;
        panic!("an unavailable authorization must never be started")
    }
    fn availability(&self) -> ElevationAvailability {
        *self.checks.lock().unwrap() += 1;
        ElevationAvailability::Unavailable {
            reason: "No prompt can be shown.".into(),
            details: "helper.exe is missing.".into(),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unavailable_authorization_explains_the_denial_without_a_retry_receipt() {
    let path = std::env::current_dir().unwrap().join("denied-unavailable");
    let (sender, mut events) = mpsc::channel(32);
    let service = Arc::new(Unavailable {
        checks: Mutex::new(0),
        reads: Mutex::new(0),
    });
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        Arc::new(Denied::default()),
        sender,
    );
    let (commands, receiver) = engine.command_channel(16).unwrap();
    engine
        .configure_elevated_directories()
        .unwrap()
        .install(service.clone());
    let task = tokio::spawn(engine.run(receiver));
    commands
        .send(Command::Navigate {
            pane: PaneId::Left,
            navigation: NavigationId(1),
            path: path.clone(),
            sort: SortSpec::default(),
        })
        .await
        .unwrap();
    let mut failed = false;
    loop {
        match next(&mut events).await {
            Event::ListingFailed {
                navigation: NavigationId(1),
                ..
            } => failed = true,
            Event::DirectoryElevationAvailable {
                pane,
                navigation,
                path: offered,
                availability,
            } => {
                assert!(failed, "the availability follows the reported failure");
                assert_eq!((pane, navigation), (PaneId::Left, NavigationId(1)));
                assert_eq!(offered, path);
                assert_eq!(
                    availability,
                    ElevationAvailability::Unavailable {
                        reason: "No prompt can be shown.".into(),
                        details: "helper.exe is missing.".into(),
                    }
                );
                break;
            }
            Event::ListingFallback { .. } => panic!("a denial explained here is not redirected"),
            _ => {}
        }
    }
    // No receipt was kept: an explicit retry starts nothing.
    commands
        .send(Command::RetryDirectoryWithElevation {
            pane: PaneId::Left,
            denied_navigation: NavigationId(1),
            navigation: NavigationId(2),
        })
        .await
        .unwrap();
    commands.send(Command::Shutdown).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
    while let Ok(event) = events.try_recv() {
        assert!(
            !matches!(
                event,
                Event::ListingStarted {
                    navigation: NavigationId(2),
                    ..
                }
            ),
            "an unavailable authorization has no retry"
        );
    }
    assert_eq!(*service.checks.lock().unwrap(), 1);
    assert_eq!(*service.reads.lock().unwrap(), 0);
}

/// A native watch of a folder that this process may not read is refused too, as
/// `ReadDirectoryChangesW` refuses it.
#[derive(Default)]
struct DeniedWatch(Mutex<Vec<PathBuf>>);
impl WatchService for DeniedWatch {
    fn watch_directory(
        &self,
        path: &Path,
        _: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Box<dyn WatchSubscription>, FsError> {
        self.0.lock().unwrap().push(path.to_owned());
        Err(FsError::from_io(
            "watch directory",
            path,
            io::ErrorKind::PermissionDenied.into(),
        ))
    }
}

/// The rows of the listing dispatched as `navigation`.
async fn finished(events: &mut mpsc::Receiver<Event>, navigation: u64) -> Arc<[Entry]> {
    loop {
        match next(events).await {
            Event::ListingFinished {
                navigation: finished,
                entries,
                ..
            } if finished == NavigationId(navigation) => break entries,
            Event::ListingFailed { error, .. } => panic!("{error}"),
            _ => {}
        }
    }
}

/// Events until `deadline`; a hint or a recovery to another folder fails the test.
async fn quiet_until(events: &mut mpsc::Receiver<Event>, deadline: tokio::time::Instant) {
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.recv()).await {
        match event {
            Event::DirectoryChanged { navigation, .. } => panic!(
                "the authorized rows of navigation {navigation:?} were checked with ordinary \
                 rights, and the denial was hinted as a change (its re-read moved the pane \
                 to the parent folder)"
            ),
            Event::ListingFallback { path, .. } => panic!("the pane moved to {path:?}"),
            _ => {}
        }
    }
}

/// The panel showed an authorized listing and then went back to the previous folder:
/// the pane's watch checked the folder with this process's own rights, counted the
/// denied check as a change and hinted it; the hint's re-read was denied and recovered
/// to the parent. The rows the authorization helper read, and a re-sort of them, are
/// neither subscribed nor checked. Listing the folder again (the UI's Refresh sends a
/// Navigate) asks with ordinary rights first and offers authorization again; only the
/// explicit retry prompts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_authorized_listing_is_neither_watched_nor_checked_with_ordinary_rights() {
    let path = std::env::current_dir().unwrap().join("denied-watched-監視");
    let (sender, mut events) = mpsc::channel(32);
    let filesystem = Arc::new(Denied::default());
    let service = Arc::new(Authorized::default());
    let watch = Arc::new(DeniedWatch::default());
    let fallback = Arc::new(Fallback {
        root: path.ancestors().last().unwrap().to_owned(),
        calls: Mutex::new(0),
    });
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        filesystem.clone(),
        sender,
    );
    let (commands, receiver) = engine.command_channel(16).unwrap();
    engine
        .configure_elevated_directories()
        .unwrap()
        .install(service.clone());
    engine
        .configure_navigation_fallback()
        .unwrap()
        .install(fallback.clone());
    engine.configure_watch().unwrap().install(watch.clone());
    let task = tokio::spawn(engine.run(receiver));
    let navigate = |navigation| Command::Navigate {
        pane: PaneId::Left,
        navigation: NavigationId(navigation),
        path: path.clone(),
        sort: SortSpec::default(),
    };
    commands.send(navigate(1)).await.unwrap();
    while !matches!(
        next(&mut events).await,
        Event::DirectoryElevationAvailable {
            navigation: NavigationId(1),
            ..
        }
    ) {}
    commands
        .send(Command::RetryDirectoryWithElevation {
            pane: PaneId::Left,
            denied_navigation: NavigationId(1),
            navigation: NavigationId(2),
        })
        .await
        .unwrap();
    let entries = finished(&mut events, 2).await;
    let visible = |navigation, entries| {
        Command::PaneCommitted(VisibleDirectory {
            pane: PaneId::Left,
            navigation: NavigationId(navigation),
            path: path.clone(),
            entries,
        })
    };
    commands.send(visible(2, entries.clone())).await.unwrap();
    // A re-sort shows the same rows without reading the folder.
    commands
        .send(Command::Resort {
            pane: PaneId::Left,
            navigation: NavigationId(3),
            path: path.clone(),
            sort: SortSpec::default(),
            source: Some(VisibleDirectory {
                pane: PaneId::Left,
                navigation: NavigationId(2),
                path: path.clone(),
                entries,
            }),
        })
        .await
        .unwrap();
    let resorted = finished(&mut events, 3).await;
    commands.send(visible(3, resorted)).await.unwrap();
    // A folder without notifications is checked about a second after acceptance;
    // the denied check was hinted about 150 ms later.
    quiet_until(
        &mut events,
        tokio::time::Instant::now() + Duration::from_millis(2_500),
    )
    .await;
    // Refresh: ordinary rights first, then the offer, never another folder.
    commands.send(navigate(4)).await.unwrap();
    let mut failed = false;
    loop {
        match next(&mut events).await {
            Event::ListingFailed {
                navigation: NavigationId(4),
                error,
                ..
            } => {
                assert_eq!(error.kind, io::ErrorKind::PermissionDenied);
                failed = true;
            }
            Event::DirectoryElevationAvailable {
                navigation: NavigationId(4),
                availability,
                ..
            } => {
                assert!(failed, "the offer follows the reported denial");
                assert_eq!(availability, ElevationAvailability::Available);
                break;
            }
            Event::ListingFallback { path, .. } => panic!("Refresh moved the pane to {path:?}"),
            Event::DirectoryChanged { .. } => panic!("authorized rows were hinted"),
            _ => {}
        }
    }
    assert_eq!(
        service.0.lock().unwrap().len(),
        1,
        "only the explicit retry prompts"
    );
    commands
        .send(Command::RetryDirectoryWithElevation {
            pane: PaneId::Left,
            denied_navigation: NavigationId(4),
            navigation: NavigationId(5),
        })
        .await
        .unwrap();
    finished(&mut events, 5).await;
    commands.send(Command::Shutdown).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(*service.0.lock().unwrap(), vec![path.clone(), path.clone()]);
    assert_eq!(
        *filesystem.0.lock().unwrap(),
        vec![path.clone(), path],
        "only the two navigations read the folder with ordinary rights"
    );
    assert!(
        watch.0.lock().unwrap().is_empty(),
        "an authorized listing's folder is never subscribed"
    );
}

/// A denied folder reached through a link: the offer is followed by the folder that the
/// authorization would cover, so that the notice names it before the user consents. A
/// folder that is no link reports none, although Windows canonicalizes it to its verbatim
/// (`\\?\C:\...`) spelling.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_denied_link_reports_the_folder_that_authorization_covers() {
    let base = tempfile::tempdir().unwrap();
    // The ordinary spelling of the canonical folder, as panes show it.
    let canonical = base.path().canonicalize().unwrap();
    let root = canonical
        .to_str()
        .and_then(|text| text.strip_prefix(r"\\?\"))
        .map_or_else(|| canonical.clone(), PathBuf::from);
    let target = root.join("target");
    std::fs::create_dir(&target).unwrap();
    let link = root.join("link");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();
    #[cfg(windows)]
    midnight_platform_windows::new_junction(&link, &target).unwrap();
    let (sender, mut events) = mpsc::channel(32);
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        Arc::new(Denied::default()),
        sender,
    );
    let (commands, receiver) = engine.command_channel(16).unwrap();
    engine
        .configure_elevated_directories()
        .unwrap()
        .install(Arc::new(Authorized::default()));
    let task = tokio::spawn(engine.run(receiver));
    for (navigation, path, expected) in [(1, &target, None), (2, &link, Some(&target))] {
        commands
            .send(Command::Navigate {
                pane: PaneId::Left,
                navigation: NavigationId(navigation),
                path: path.clone(),
                sort: SortSpec::default(),
            })
            .await
            .unwrap();
        while !matches!(
            next(&mut events).await,
            Event::DirectoryElevationAvailable { navigation: id, .. } if id == NavigationId(navigation)
        ) {}
        // Whatever else arrives meanwhile, the target follows within a moment or not at all.
        let deadline = tokio::time::Instant::now() + Duration::from_millis(1500);
        let mut reported = None;
        while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.recv()).await {
            if let Event::DirectoryElevationTarget {
                navigation: id,
                path: link,
                target,
                ..
            } = event
            {
                assert_eq!(id, NavigationId(navigation));
                assert_eq!(&link, path);
                reported = Some(target);
                break;
            }
        }
        assert_eq!(reported.as_ref(), expected, "{}", path.display());
    }
    drop(commands);
    task.await.unwrap();
}
