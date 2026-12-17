use midnight_core::*;
use midnight_engine::Engine;
use std::{
    future::{Future, poll_fn},
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Notify, mpsc};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn network_rejections_apply_backpressure_when_event_consumer_stops() {
    // Independent engines share one 200 ms detection window.
    tokio::join!(
        assert_network_backpressure(false),
        assert_network_backpressure(true)
    );
}

async fn assert_network_backpressure(available: bool) {
    let (sender, mut events) = mpsc::channel(1);
    let services = Arc::new(Services::default());
    let network: Option<Arc<dyn NetworkService>> = if available {
        Some(services.clone())
    } else {
        None
    };
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        services,
        sender,
    );
    let (commands, receiver) = engine.command_channel(2).unwrap();
    if let Some(network) = network {
        engine.configure_network().unwrap().install(network);
    }
    let task = tokio::spawn(engine.run(receiver));
    commands
        .send(Command::ManageNetworkConnections { disconnect: false })
        .await
        .unwrap();
    loop {
        if let Event::NetworkConnectionsFinished(result) = next(&mut events).await {
            assert_eq!(result.is_ok(), available, "{result:?}");
            break;
        }
    }
    let producer = tokio::spawn(async move {
        for _ in 0..32 {
            commands
                .send(Command::ManageNetworkConnections { disconnect: false })
                .await
                .unwrap();
        }
    });
    let mut producer = producer;
    let result = tokio::time::timeout(Duration::from_millis(200), &mut producer).await;
    producer.abort();
    task.abort();
    drop(events);
    assert!(
        result.is_err(),
        "A stopped event consumer must bound queued rejection work"
    );
}

#[derive(Default)]
struct Services {
    launches: Mutex<Vec<TerminalRequest>>,
    properties_entered: Notify,
    release_properties: (Mutex<bool>, Condvar),
    icon_keys: Mutex<Vec<IconKey>>,
    opened: Mutex<Vec<PathBuf>>,
    column_reads: Mutex<Vec<(&'static str, PathBuf, std::thread::ThreadId)>>,
    open_entered: Notify,
    release_open: (Mutex<bool>, Condvar),
}

impl NetworkService for Services {
    fn manage_connections(&self, _: bool) -> Result<(), FsError> {
        Ok(())
    }
}

struct ReleaseOpen(Arc<Services>);
impl Drop for ReleaseOpen {
    fn drop(&mut self) {
        *self
            .0
            .release_open
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        self.0.release_open.1.notify_all();
    }
}

struct ReleaseProperties(Arc<Services>);
impl Drop for ReleaseProperties {
    fn drop(&mut self) {
        *self
            .0
            .release_properties
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        self.0.release_properties.1.notify_all();
    }
}

impl OpenService for Services {
    fn creation_time(&self, path: &Path) -> Result<Option<std::time::SystemTime>, FsError> {
        self.column_reads.lock().unwrap().push((
            "created",
            path.into(),
            std::thread::current().id(),
        ));
        Ok(Some(std::time::UNIX_EPOCH))
    }

    fn read_link_target(&self, path: &Path) -> Result<Option<PathBuf>, FsError> {
        self.column_reads.lock().unwrap().push((
            "target",
            path.into(),
            std::thread::current().id(),
        ));
        Ok(Some("../文档".into()))
    }

    fn directory_destination(&self, path: &Path) -> Result<PathBuf, FsError> {
        assert_eq!(path, Path::new("resolved-link"));
        Ok(std::env::current_dir().unwrap().join("resolved 文档"))
    }

    fn open_entry(&self, path: &Path) -> Result<OpenEntryResult, FsError> {
        self.opened.lock().unwrap().push(path.into());
        if path == Path::new("blocked-open") {
            self.open_entered.notify_one();
            let (lock, condition) = &self.release_open;
            let mut released = lock.lock().unwrap();
            while !*released {
                released = condition.wait(released).unwrap();
            }
        }
        if path == Path::new("missing-open") {
            return Err(FsError::from_io(
                "open entry",
                path,
                io::ErrorKind::NotFound.into(),
            ));
        }
        if path == Path::new("linked-folder") {
            return Ok(OpenEntryResult::Directory);
        }
        if path == Path::new("resolved-link") {
            return Ok(OpenEntryResult::DirectoryTarget {
                path: std::env::current_dir().unwrap().join("resolved 文档"),
            });
        }
        if path == Path::new("helper-error") || path == Path::new("helper-success") {
            // The trusted test harness is an opener stand-in; no desktop app or
            // user file is opened. Invalid harness flags guarantee nonzero exit.
            let argument = if path == Path::new("helper-error") {
                "--__midnight_invalid_probe_option"
            } else {
                "--list"
            };
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .arg(argument)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap();
            return Ok(OpenEntryResult::File {
                process: Some(Box::new(child)),
            });
        }
        Ok(OpenEntryResult::File { process: None })
    }
}

impl DirectoryService for Services {
    fn read_directory(
        &self,
        path: &Path,
        _: &Cancellation,
        emit: &mut dyn FnMut(Entry) -> bool,
    ) -> Result<(), FsError> {
        for i in 0..150 {
            if !emit(Entry::new(
                EntryId(i),
                path.join(format!("文档-{i}.txt")),
                EntryKind::File,
            )) {
                break;
            }
        }
        Ok(())
    }
    fn entry_metadata(&self, _: &Path) -> Result<EntryMetadata, FsError> {
        Ok(EntryMetadata {
            size: Some(17),
            modified: None,
            ..EntryMetadata::default()
        })
    }
}
impl VolumeService for Services {
    fn list_volumes(&self) -> Result<Vec<Volume>, FsError> {
        Ok(vec![])
    }
}
impl StorageService for Services {
    fn space_info(&self, _: &Path) -> Result<SpaceInfo, FsError> {
        Ok(SpaceInfo {
            available: 4,
            total: 8,
        })
    }
}
impl IconService for Services {
    fn load_icon(&self, key: &IconKey) -> Result<Option<IconPixels>, FsError> {
        self.icon_keys.lock().unwrap().push(key.clone());
        Ok(matches!(key.kind, IconKind::Location(_))
            .then(|| IconPixels::new(1, 1, vec![12, 34, 56, 255]).unwrap()))
    }
}
impl LocationService for Services {
    fn locations(&self) -> Result<Vec<NavigationLocation>, FsError> {
        let mut locations = vec![NavigationLocation {
            id: "home".into(),
            label: "Home".into(),
            path: PathBuf::from("文档/🏠"),
            kind: LocationKind::Home,
            drive_letter: None,
        }];
        for kind in [
            LocationKind::Desktop,
            LocationKind::Documents,
            LocationKind::Downloads,
        ] {
            locations.push(NavigationLocation {
                id: format!("{kind:?}"),
                label: format!("{kind:?}"),
                path: PathBuf::from("文档/🏠"),
                kind,
                drive_letter: None,
            });
        }
        for letter in ['C', 'D'] {
            locations.push(NavigationLocation {
                id: format!("drive:{letter}"),
                label: letter.to_string(),
                path: PathBuf::from(format!("{letter}:\\")),
                kind: LocationKind::Volume,
                drive_letter: Some(letter),
            });
        }
        Ok(locations)
    }
}
impl TerminalService for Services {
    fn shell_flavor(&self) -> ShellFlavor {
        ShellFlavor::PowerShell
    }
    fn launch_terminal(
        &self,
        request: &TerminalRequest,
    ) -> Result<Box<dyn TerminalProcess>, FsError> {
        self.launches.lock().unwrap().push(request.clone());
        Err(FsError::from_io(
            "launch terminal",
            &request.working_directory,
            io::Error::from(io::ErrorKind::NotFound),
        ))
    }
}
impl PropertyService for Services {
    fn show_properties(&self, _: &[PathBuf]) -> Result<bool, FsError> {
        self.properties_entered.notify_one();
        let (lock, condition) = &self.release_properties;
        let mut released = lock.lock().unwrap();
        while !*released {
            released = condition.wait(released).unwrap();
        }
        Ok(false)
    }
}
async fn next(events: &mut mpsc::Receiver<Event>) -> Event {
    // Only a failure reaches this bound. Helper children are this (large) test
    // binary; the first launches after a build can wait several seconds for
    // on-access malware scanning.
    tokio::time::timeout(Duration::from_secs(20), events.recv())
        .await
        .unwrap()
        .unwrap()
}
fn navigation() -> Command {
    Command::Navigate {
        pane: PaneId::Right,
        navigation: NavigationId(1),
        path: PathBuf::from("文档"),
        sort: SortSpec::default(),
    }
}

#[tokio::test]
async fn detailed_column_reads_are_scoped_to_the_committed_native_view() {
    let caller = std::thread::current().id();
    let services = Arc::new(Services::default());
    let (sender, mut events) = mpsc::channel(32);
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        services.clone(),
        sender,
    );
    let (commands, receiver) = engine.command_channel(8).unwrap();
    engine
        .configure_desktop()
        .unwrap()
        .install(services.clone());
    let task = tokio::spawn(engine.run(receiver));

    let navigation = NavigationId(3);
    let root = std::env::temp_dir().join("native-columns");
    commands
        .send(Command::Navigate {
            pane: PaneId::Left,
            navigation,
            path: root.clone(),
            sort: SortSpec::default(),
        })
        .await
        .unwrap();
    while !matches!(
        next(&mut events).await,
        Event::ListingFinished {
            pane: PaneId::Left,
            navigation: NavigationId(3),
            ..
        }
    ) {}
    assert!(services.column_reads.lock().unwrap().is_empty());

    let link = root.join("expanded").join("link");
    let ordinary = root.join("文档-1.txt");
    for (id, requested_navigation) in [(1, NavigationId(2)), (2, navigation)] {
        let request = DesktopRequestId(id);
        commands
            .send(Command::ReadDetailedColumnMetadata {
                request,
                pane: PaneId::Left,
                navigation: requested_navigation,
                creation_time: true,
                targets: vec![
                    DetailedColumnTarget {
                        path: link.clone(),
                        link_target: true,
                    },
                    DetailedColumnTarget {
                        path: root.join("../outside"),
                        link_target: true,
                    },
                    DetailedColumnTarget {
                        path: ordinary.clone(),
                        link_target: false,
                    },
                ],
            })
            .await
            .unwrap();
        let values = loop {
            if let Event::DetailedColumnMetadataRead {
                pane: PaneId::Left,
                navigation: completed_navigation,
                request: completed,
                values,
            } = next(&mut events).await
                && completed == request
            {
                assert_eq!(completed_navigation, requested_navigation);
                break values;
            }
        };
        if requested_navigation == navigation {
            let created = Some(std::time::UNIX_EPOCH);
            assert_eq!(
                values,
                [
                    DetailedColumnMetadata {
                        created,
                        link_target: Some("../文档".into()),
                        ..Default::default()
                    },
                    DetailedColumnMetadata::default(),
                    DetailedColumnMetadata {
                        created,
                        ..Default::default()
                    },
                ]
            );
        } else {
            assert!(values.is_empty());
        }
    }
    let calls = services.column_reads.lock().unwrap().clone();
    assert_eq!(calls.len(), 3);
    assert_eq!(
        calls
            .iter()
            .map(|(kind, path, _)| (*kind, path))
            .collect::<Vec<_>>(),
        [
            ("created", &link),
            ("target", &link),
            ("created", &ordinary)
        ]
    );
    assert!(calls.iter().all(|(_, _, thread)| *thread != caller));

    commands.send(Command::Shutdown).await.unwrap();
    drop(events);
    task.await.unwrap();
}

#[tokio::test]
async fn empty_terminal_launch_reaches_adapter_but_whitespace_and_nul_do_not() {
    let services = Arc::new(Services::default());

    let (sender, mut events) = mpsc::channel(32);
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        services.clone(),
        sender,
    );
    let (commands, receiver) = engine.command_channel(8).unwrap();
    engine
        .configure_desktop()
        .unwrap()
        .install(services.clone());
    let task = tokio::spawn(engine.run(receiver));
    let directory = std::env::current_dir().unwrap().join("文档 👩🏽‍💻");
    for (index, text) in ["", " \t\n", "\0", "echo before\0after", "echo exact"]
        .iter()
        .enumerate()
    {
        let request = DesktopRequestId(index as u64 + 1);
        commands
            .send(Command::LaunchTerminal {
                request,
                terminal: TerminalRequest {
                    command: (*text).into(),
                    working_directory: directory.clone(),
                    shell: ShellFlavor::Posix,
                    mode: TerminalMode::Elevated,
                },
            })
            .await
            .unwrap();
        loop {
            if let Event::DesktopActionFinished {
                request: completed,
                result,
            } = next(&mut events).await
                && completed == request
            {
                // The external-service double reports a missing terminal after capture.
                assert!(result.is_err());
                break;
            }
        }
    }
    commands.send(Command::Shutdown).await.unwrap();
    drop(events);
    task.await.unwrap();
    let launches = services.launches.lock().unwrap();
    let texts: Vec<_> = launches
        .iter()
        .map(|launch| launch.command.as_str())
        .collect();
    assert_eq!(texts, ["", "echo exact"]);
    for launch in launches.iter() {
        assert_eq!(launch.working_directory, directory);
        assert_eq!(launch.shell, ShellFlavor::Posix);
        assert_eq!(launch.mode, TerminalMode::Elevated);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn desktop_context_and_background_icons_never_launch_commands() {
    let services = Arc::new(Services::default());

    let (sender, mut events) = mpsc::channel(16);
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        services.clone(),
        sender,
    );
    let (commands, receiver) = engine.command_channel(8).unwrap();
    engine
        .configure_desktop()
        .unwrap()
        .install(services.clone());
    let task = tokio::spawn(engine.run(receiver));
    commands.send(Command::ListDesktopContext).await.unwrap();
    commands.send(navigation()).await.unwrap();
    let (mut context, mut listed, mut folder_icon) = (false, false, false);
    while !(context && listed && folder_icon) {
        match next(&mut events).await {
            Event::DesktopContext {
                shell, locations, ..
            } => {
                assert_eq!(shell, ShellFlavor::PowerShell);
                let home = locations
                    .iter()
                    .find(|location| location.kind == LocationKind::Home)
                    .unwrap();
                assert_eq!(home.path, Path::new("文档/🏠"));
                context = true;
            }
            Event::ListingFinished { entries, .. } => {
                assert_eq!(entries.len(), 150);
                listed = true;
            }
            Event::IconLoaded { key, pixels } if key == IconKey::folder() => {
                assert_eq!(
                    pixels.rgba.len(),
                    (pixels.width * pixels.height * 4) as usize
                );
                folder_icon = true;
            }
            _ => {}
        }
    }
    assert!(services.launches.lock().unwrap().is_empty());
    commands.send(Command::Shutdown).await.unwrap();
    drop(events);
    task.await.unwrap();
}

#[tokio::test]
async fn desktop_context_publishes_choices_before_loading_each_drive_and_special_icon() {
    let services = Arc::new(Services::default());

    let (sender, mut events) = mpsc::channel(16);
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        services.clone(),
        sender,
    );
    let (commands, receiver) = engine.command_channel(8).unwrap();
    engine
        .configure_desktop()
        .unwrap()
        .install(services.clone());
    let task = tokio::spawn(engine.run(receiver));
    commands.send(Command::ListDesktopContext).await.unwrap();
    let mut context_published = false;
    let mut roots = std::collections::HashSet::new();
    let mut locations = std::collections::HashSet::new();
    while roots.len() < 2 || locations.len() < 4 {
        match next(&mut events).await {
            Event::DesktopContext { .. } => context_published = true,
            Event::IconLoaded { key, pixels } if key.drive_root.is_some() => {
                assert!(context_published, "drive icons arrived before locations");
                assert!(
                    pixels
                        .rgba
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|pixel| pixel[3] != 0)
                );
                roots.insert(key.drive_root.unwrap());
            }
            Event::IconLoaded { key, .. } => {
                if let IconKind::Location(kind) = key.kind {
                    assert!(context_published, "special icons arrived before locations");
                    locations.insert(kind);
                }
            }
            _ => {}
        }
    }
    assert!(roots.contains(Path::new("C:\\")));
    assert!(roots.contains(Path::new("D:\\")));
    assert!(services.launches.lock().unwrap().is_empty());
    assert!(services.opened.lock().unwrap().is_empty());
    commands.send(Command::Shutdown).await.unwrap();
    drop(events);
    task.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn modal_properties_do_not_block_navigation_or_explicit_terminal_errors() {
    let services = Arc::new(Services::default());
    let _release = ReleaseProperties(services.clone());

    let (sender, mut events) = mpsc::channel(32);
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        services.clone(),
        sender,
    );
    let (commands, receiver) = engine.command_channel(8).unwrap();
    engine
        .configure_desktop()
        .unwrap()
        .install(services.clone());
    let task = tokio::spawn(engine.run(receiver));
    commands
        .send(Command::ShowProperties {
            request: DesktopRequestId(1),
            paths: vec![PathBuf::from("文档/📁")],
        })
        .await
        .unwrap();
    tokio::time::timeout(
        Duration::from_secs(4),
        services.properties_entered.notified(),
    )
    .await
    .unwrap();
    commands.send(navigation()).await.unwrap();
    let terminal = TerminalRequest {
        command: "echo 'Žluťoučký 👩🏽‍💻'; $x".into(),
        working_directory: PathBuf::from("文档"),
        shell: ShellFlavor::PowerShell,
        mode: TerminalMode::Standard,
    };
    commands
        .send(Command::LaunchTerminal {
            request: DesktopRequestId(2),
            terminal: terminal.clone(),
        })
        .await
        .unwrap();
    let (mut listed, mut launched) = (false, false);
    while !(listed && launched) {
        match next(&mut events).await {
            Event::ListingFinished { .. } => listed = true,
            Event::DesktopActionFinished {
                request: DesktopRequestId(2),
                result: Err(_),
            } => launched = true,
            _ => {}
        }
    }
    {
        let recorded = services.launches.lock().unwrap();
        assert_eq!(recorded[0].command, terminal.command);
        assert_eq!(recorded[0].working_directory, terminal.working_directory);
    }
    *services.release_properties.0.lock().unwrap() = true;
    services.release_properties.1.notify_all();
    loop {
        if let Event::DesktopActionFinished {
            request: DesktopRequestId(1),
            result: Ok(DesktopActionResult::PropertiesInfo { body, .. }),
        } = next(&mut events).await
        {
            assert!(body.contains("17"));
            break;
        }
    }
    commands.send(Command::Shutdown).await.unwrap();
    drop(events);
    task.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blocked_default_open_does_not_block_navigation_and_keeps_the_exact_path() {
    let services = Arc::new(Services::default());
    let _release = ReleaseOpen(services.clone());

    let (sender, mut events) = mpsc::channel(32);
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        services.clone(),
        sender,
    );
    let (commands, receiver) = engine.command_channel(8).unwrap();
    engine
        .configure_desktop()
        .unwrap()
        .install(services.clone());
    let task = tokio::spawn(engine.run(receiver));
    commands
        .send(Command::OpenEntry {
            request: DesktopRequestId(7),
            pane: PaneId::Left,
            navigation: NavigationId(1),
            path: "blocked-open".into(),
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(4), services.open_entered.notified())
        .await
        .unwrap();
    commands.send(navigation()).await.unwrap();
    loop {
        if matches!(
            next(&mut events).await,
            Event::ListingFinished {
                pane: PaneId::Right,
                ..
            }
        ) {
            break;
        }
    }
    let path = PathBuf::from("文档/Žluťoučký & echo $(never-execute);👩🏽‍💻.txt");
    commands
        .send(Command::OpenEntry {
            request: DesktopRequestId(8),
            pane: PaneId::Right,
            navigation: NavigationId(1),
            path: path.clone(),
        })
        .await
        .unwrap();
    loop {
        if matches!(
            next(&mut events).await,
            Event::DesktopActionFinished {
                request: DesktopRequestId(8),
                result: Ok(DesktopActionResult::FileOpened)
            }
        ) {
            break;
        }
    }
    assert!(services.opened.lock().unwrap().contains(&path));
    assert!(
        services.launches.lock().unwrap().is_empty(),
        "Opening a path must not use the command shell"
    );
    *services.release_open.0.lock().unwrap() = true;
    services.release_open.1.notify_all();
    loop {
        if matches!(
            next(&mut events).await,
            Event::DesktopActionFinished {
                request: DesktopRequestId(7),
                result: Ok(DesktopActionResult::FileOpened)
            }
        ) {
            break;
        }
    }
    commands.send(Command::Shutdown).await.unwrap();
    drop(events);
    task.await.unwrap();
}

#[tokio::test]
async fn linked_directory_is_internal_and_missing_file_is_a_contextual_error() {
    let services = Arc::new(Services::default());

    let (sender, mut events) = mpsc::channel(16);
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        services.clone(),
        sender,
    );
    let (commands, receiver) = engine.command_channel(8).unwrap();
    engine.configure_desktop().unwrap().install(services);
    let task = tokio::spawn(engine.run(receiver));
    for (id, path) in [(3, "linked-folder"), (4, "missing-open")] {
        commands
            .send(Command::OpenEntry {
                request: DesktopRequestId(id),
                pane: PaneId::Right,
                navigation: NavigationId(42),
                path: path.into(),
            })
            .await
            .unwrap();
    }
    let mut done = 0;
    while done < 2 {
        match next(&mut events).await {
            Event::DesktopActionFinished {
                request: DesktopRequestId(3),
                result:
                    Ok(DesktopActionResult::OpenDirectory {
                        pane,
                        navigation,
                        path,
                    }),
            } => {
                assert_eq!(
                    (pane, navigation, path),
                    (PaneId::Right, NavigationId(42), "linked-folder".into())
                );
                done += 1;
            }
            Event::DesktopActionFinished {
                request: DesktopRequestId(4),
                result: Err(error),
            } => {
                assert_eq!(error.kind, io::ErrorKind::NotFound);
                assert_eq!(error.path, Path::new("missing-open"));
                done += 1;
            }
            _ => {}
        }
    }
    commands.send(Command::Shutdown).await.unwrap();
    drop(events);
    task.await.unwrap();
}

#[tokio::test]
async fn resolved_directory_target_keeps_the_original_activation_identity() {
    let services = Arc::new(Services::default());

    let (sender, mut events) = mpsc::channel(16);
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        services.clone(),
        sender,
    );
    let (commands, receiver) = engine.command_channel(8).unwrap();
    engine
        .configure_desktop()
        .unwrap()
        .install(services.clone());
    let task = tokio::spawn(engine.run(receiver));
    commands
        .send(Command::ResolveDirectoryLink {
            request: DesktopRequestId(81),
            pane: PaneId::Right,
            navigation: NavigationId(42),
            path: "resolved-link".into(),
        })
        .await
        .unwrap();
    loop {
        if let Event::DesktopActionFinished {
            request: DesktopRequestId(81),
            result,
        } = next(&mut events).await
        {
            let DesktopActionResult::OpenDirectoryTarget {
                pane,
                navigation,
                path,
                target,
            } = result.unwrap()
            else {
                panic!("missing resolved directory result");
            };
            assert_eq!(pane, PaneId::Right);
            assert_eq!(navigation, NavigationId(42));
            assert_eq!(path, Path::new("resolved-link"));
            assert_eq!(
                target,
                std::env::current_dir().unwrap().join("resolved 文档")
            );
            break;
        }
    }
    assert!(
        services.opened.lock().unwrap().is_empty(),
        "directory-only intent cannot launch associations"
    );
    commands.send(Command::Shutdown).await.unwrap();
    drop(events);
    task.await.unwrap();
}

#[tokio::test]
async fn desktop_helpers_are_reaped_and_nonzero_status_is_reported() {
    let services = Arc::new(Services::default());

    let (sender, mut events) = mpsc::channel(16);
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        services.clone(),
        sender,
    );
    let (commands, receiver) = engine.command_channel(8).unwrap();
    engine.configure_desktop().unwrap().install(services);
    let task = tokio::spawn(engine.run(receiver));
    for (id, path) in [(1, "helper-success"), (2, "helper-error")] {
        commands
            .send(Command::OpenEntry {
                request: DesktopRequestId(id),
                pane: PaneId::Left,
                navigation: NavigationId(1),
                path: path.into(),
            })
            .await
            .unwrap();
    }
    let mut completed = 0;
    while completed < 2 {
        match next(&mut events).await {
            Event::DesktopActionFinished {
                request: DesktopRequestId(1),
                result: Ok(DesktopActionResult::FileOpened),
            } => completed += 1,
            Event::DesktopActionFinished {
                request: DesktopRequestId(2),
                result: Err(error),
            } => {
                assert_eq!(error.path, Path::new("helper-error"));
                assert!(error.message.contains("Desktop opener exited"));
                completed += 1;
            }
            _ => {}
        }
    }
    commands.send(Command::Shutdown).await.unwrap();
    drop(events);
    task.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn native_open_capacity_is_bounded_and_rejects_excess_without_dispatch() {
    let services = Arc::new(Services::default());
    let _release = ReleaseOpen(services.clone());

    let (sender, mut events) = mpsc::channel(32);
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        services.clone(),
        sender,
    );
    let (commands, receiver) = engine.command_channel(16).unwrap();
    engine
        .configure_desktop()
        .unwrap()
        .install(services.clone());
    let task = tokio::spawn(engine.run(receiver));
    for id in 1..=4 {
        commands
            .send(Command::OpenEntry {
                request: DesktopRequestId(id),
                pane: PaneId::Left,
                navigation: NavigationId(1),
                path: "blocked-open".into(),
            })
            .await
            .unwrap();
    }
    tokio::time::timeout(Duration::from_secs(4), async {
        while services.opened.lock().unwrap().len() < 4 {
            services.open_entered.notified().await;
        }
    })
    .await
    .unwrap();
    commands
        .send(Command::OpenEntry {
            request: DesktopRequestId(5),
            pane: PaneId::Left,
            navigation: NavigationId(1),
            path: "must-not-dispatch".into(),
        })
        .await
        .unwrap();
    loop {
        if let Event::DesktopActionFinished {
            request: DesktopRequestId(5),
            result: Err(error),
        } = next(&mut events).await
        {
            assert!(error.message.contains("busy"));
            break;
        }
    }
    assert_eq!(services.opened.lock().unwrap().len(), 4);
    *services.release_open.0.lock().unwrap() = true;
    services.release_open.1.notify_all();
    let mut finished = 0;
    while finished < 4 {
        if matches!(
            next(&mut events).await,
            Event::DesktopActionFinished {
                result: Ok(DesktopActionResult::FileOpened),
                ..
            }
        ) {
            finished += 1;
        }
    }
    commands.send(Command::Shutdown).await.unwrap();
    drop(events);
    task.await.unwrap();
}

#[tokio::test]
async fn plugin_refresh_delivers_all_three_catalog_results_through_a_bounded_channel() {
    let (sender, mut events) = mpsc::channel(1);
    let filesystem = Arc::new(midnight_platform::LocalFileSystem::new(None));
    let mut command_engine_1 = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        filesystem,
        sender,
    );
    let (commands, receiver) = command_engine_1.command_channel(1).unwrap();
    let task = tokio::spawn(command_engine_1.run(receiver));
    commands.send(Command::ListViewerPlugins).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        let mut slot = 0;
        while slot < 3 {
            let event = events
                .recv()
                .await
                .expect("all plugin catalogs must finish");
            // Unrelated startup icons and availability share this bounded event channel.
            let catalog = match event {
                Event::ViewerPluginsListed(_) => 0,
                Event::FilesystemPluginsListed(_) => 1,
                Event::ThumbnailerPluginsListed(_) => 2,
                _ => continue,
            };
            assert_eq!(
                catalog, slot,
                "unexpected plugin catalog order or duplicate"
            );
            slot += 1;
        }
    })
    .await
    .expect("plugin refresh must deliver all three terminal events");
    drop(commands);
    tokio::time::timeout(Duration::from_secs(10), async {
        // Shutdown drains other actors while their terminal messages arrive.
        while events.recv().await.is_some() {}
        task.await.unwrap();
    })
    .await
    .expect("catalog refresh must not prevent shutdown");
}

#[derive(Clone, Copy, Debug)]
enum RejectedWork {
    Terminal,
    Open,
    SystemOpen,
    Link,
    LoadPreferences,
    SavePreferences,
    FolderScan,
    EntryScan,
    Clipboard,
    SelectionProperties,
}

impl RejectedWork {
    fn command(self, id: u64) -> Command {
        let request = DesktopRequestId(id);
        match self {
            Self::Terminal => Command::LaunchTerminal {
                request,
                terminal: TerminalRequest {
                    command: "literal".into(),
                    working_directory: "captured".into(),
                    shell: ShellFlavor::Posix,
                    mode: TerminalMode::Standard,
                },
            },
            Self::Open => Command::OpenEntry {
                request,
                pane: PaneId::Left,
                navigation: NavigationId(1),
                path: "captured/file".into(),
            },
            Self::SystemOpen => Command::OpenSystemLocation {
                request,
                location: SystemLocation::RecycleBin,
            },
            Self::Link => Command::OpenUrl {
                request,
                url: ExternalUrl::parse("https://example.com/").unwrap(),
            },
            Self::LoadPreferences => Command::LoadPreferences,
            Self::SavePreferences => Command::SavePreferences {
                revision: PreferencesRevision(id),
                preferences: Box::default(),
            },
            Self::FolderScan => Command::ComputeFolderSizes {
                pane: PaneId::Left,
                navigation: NavigationId(1),
                scan: FolderSizeScanId(id),
                selection: None,
            },
            Self::EntryScan => Command::ComputeEntrySize {
                pane: PaneId::Left,
                navigation: NavigationId(1),
                scan: FolderSizeScanId(id),
                entry: EntryId(1),
            },
            Self::Clipboard => Command::CopyText {
                request,
                text: "literal".into(),
            },
            Self::SelectionProperties => Command::ShowSelectionProperties {
                request,
                selection: Arc::default(),
                view: Arc::default(),
                fallback: Some("captured/file".into()),
                cancel: Cancellation::default(),
            },
        }
    }
}

#[test]
fn rejected_work_cannot_accumulate_unbounded_responses_behind_a_stopped_consumer() {
    let cases = [
        RejectedWork::Terminal,
        RejectedWork::Open,
        RejectedWork::SystemOpen,
        RejectedWork::Link,
        RejectedWork::LoadPreferences,
        RejectedWork::SavePreferences,
        RejectedWork::FolderScan,
        RejectedWork::EntryScan,
        RejectedWork::Clipboard,
        RejectedWork::SelectionProperties,
    ];
    // Independent engines share one detection window. Each case runs on a current-thread
    // runtime and thread of its own, as when the cases ran one after another, so an
    // unbounded case's engine and producer hand its commands over within one thread.
    let checks = cases.map(|case| {
        std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(rejected_work_is_bounded(case))
        })
    });
    let mut unbounded = Vec::new();
    for (case, check) in cases.into_iter().zip(checks) {
        let bounded = check
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        if !bounded {
            unbounded.push(case);
        }
    }
    assert!(
        unbounded.is_empty(),
        "Unbounded pending responses: {unbounded:?}"
    );
}

/// Twice the 200 ms that each case had when the cases ran one after another: running
/// together, they share the CPUs while their engines start. A bounded case never sends
/// all its commands, so a longer window cannot fail it.
const REJECTED_WORK_WINDOW: Duration = Duration::from_millis(400);

/// Whether 2048 commands of `case` stay blocked for [`REJECTED_WORK_WINDOW`] behind a
/// full event output.
async fn rejected_work_is_bounded(case: RejectedWork) -> bool {
    let (sender, events) = mpsc::channel(1);
    sender.try_send(Event::VolumesUpdated(Vec::new())).unwrap();
    let mut command_engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        Arc::new(Services::default()),
        sender,
    );
    let (commands, receiver) = command_engine.command_channel(2).unwrap();
    let engine = tokio::spawn(command_engine.run(receiver));
    let mut producer = tokio::spawn(async move {
        for id in 1..=2048 {
            commands.send(case.command(id)).await.unwrap();
        }
    });
    let result = tokio::time::timeout(REJECTED_WORK_WINDOW, &mut producer).await;
    producer.abort();
    engine.abort();
    // Release blocking clipboard/output workers before any assertion can panic.
    drop(events);
    let _ = engine.await;
    match result {
        Ok(result) => {
            result.unwrap();
            false
        }
        Err(_) => true,
    }
}

#[tokio::test]
async fn closing_full_output_releases_rejected_dispatch_and_allows_shutdown() {
    for case in [
        RejectedWork::Terminal,
        RejectedWork::Open,
        RejectedWork::SystemOpen,
        RejectedWork::Link,
        RejectedWork::LoadPreferences,
        RejectedWork::SavePreferences,
        RejectedWork::FolderScan,
        RejectedWork::EntryScan,
        RejectedWork::Clipboard,
        RejectedWork::SelectionProperties,
    ] {
        let (sender, events) = mpsc::channel(1);
        sender.try_send(Event::VolumesUpdated(Vec::new())).unwrap();
        let mut command_engine = Engine::new(
            Engine::lifetime().expect("engine cleanup worker"),
            Arc::new(Services::default()),
            sender,
        );
        let (commands, receiver) = command_engine.command_channel(33).unwrap();
        for id in 1..=32 {
            commands.try_send(case.command(id)).unwrap();
        }
        commands.try_send(Command::Shutdown).unwrap();
        let mut engine = std::pin::pin!(command_engine.run(receiver));
        // One poll reaches a rejection even for the 16-slot clipboard queue.
        // The full output must block before the queued Shutdown is consumed.
        poll_fn(|context| {
            assert!(engine.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        // Shutdown closes the public FIFO before worker joins. It must still be
        // queued behind this rejection, rather than hidden by a later pending join.
        assert!(!commands.is_closed(), "No output backpressure for {case:?}");
        drop(events);
        tokio::time::timeout(Duration::from_secs(3), engine)
            .await
            .unwrap_or_else(|_| panic!("Closing output stranded {case:?}"));
    }
}

#[derive(Clone, Copy)]
enum SystemOpenMode {
    Direct,
    Failure,
    Blocked,
    Child,
    FailedHelper,
}

#[derive(Default)]
struct SystemChildState {
    done: AtomicBool,
    wait_error: AtomicBool,
    polls: AtomicUsize,
    next_id: AtomicUsize,
    polled_ids: Mutex<std::collections::HashSet<usize>>,
    dropped_count: AtomicUsize,
    dropped: AtomicBool,
    backend_dropped: AtomicBool,
    changed: Notify,
}

struct SystemChild(Arc<SystemChildState>, usize);
impl TerminalProcess for SystemChild {
    fn id(&self) -> u32 {
        707 + self.1 as u32
    }
    fn try_wait(&mut self) -> io::Result<Option<std::process::ExitStatus>> {
        self.0.polls.fetch_add(1, Ordering::SeqCst);
        self.0.polled_ids.lock().unwrap().insert(self.1);
        self.0.changed.notify_one();
        if self.0.wait_error.swap(false, Ordering::SeqCst) {
            return Err(io::Error::other("system helper wait failed"));
        }
        Ok(self
            .0
            .done
            .load(Ordering::SeqCst)
            .then(std::process::ExitStatus::default))
    }
}
impl Drop for SystemChild {
    fn drop(&mut self) {
        assert!(
            self.0.done.load(Ordering::SeqCst),
            "live system child was discarded"
        );
        self.0.dropped.store(true, Ordering::SeqCst);
        self.0.dropped_count.fetch_add(1, Ordering::SeqCst);
        self.0.changed.notify_one();
    }
}

struct ReleaseSystemChild(Arc<SystemChildState>);
impl Drop for ReleaseSystemChild {
    fn drop(&mut self) {
        self.0.done.store(true, Ordering::SeqCst);
    }
}

struct SystemServices {
    base: Services,
    available: bool,
    mode: SystemOpenMode,
    capabilities: Mutex<Vec<std::thread::ThreadId>>,
    calls: Mutex<Vec<(SystemLocation, std::thread::ThreadId)>>,
    entered: Notify,
    release: (Mutex<bool>, Condvar),
    process: Arc<SystemChildState>,
}
impl SystemServices {
    fn new(available: bool, mode: SystemOpenMode) -> Self {
        Self {
            base: Services::default(),
            available,
            mode,
            capabilities: Mutex::default(),
            calls: Mutex::default(),
            entered: Notify::new(),
            release: (Mutex::new(false), Condvar::new()),
            process: Arc::default(),
        }
    }
}
impl Drop for SystemServices {
    fn drop(&mut self) {
        self.process.backend_dropped.store(true, Ordering::SeqCst);
        self.process.changed.notify_one();
    }
}
struct ReleaseSystemOpen(Arc<SystemServices>);
impl Drop for ReleaseSystemOpen {
    fn drop(&mut self) {
        *self.0.release.0.lock().unwrap() = true;
        self.0.release.1.notify_all();
    }
}
impl OpenService for SystemServices {
    fn open_entry(&self, path: &Path) -> Result<OpenEntryResult, FsError> {
        self.base.open_entry(path)
    }
    fn open_system_location(
        &self,
        location: SystemLocation,
    ) -> Result<Option<Box<dyn TerminalProcess>>, FsError> {
        self.calls
            .lock()
            .unwrap()
            .push((location, std::thread::current().id()));
        self.entered.notify_one();
        match self.mode {
            SystemOpenMode::Direct => Ok(None),
            SystemOpenMode::Failure => Err(FsError::from_io(
                "open system location",
                Path::new(""),
                io::Error::new(io::ErrorKind::PermissionDenied, "system dispatch refused"),
            )),
            SystemOpenMode::Blocked => {
                let mut released = self.release.0.lock().unwrap();
                while !*released {
                    released = self.release.1.wait(released).unwrap();
                }
                Ok(None)
            }
            SystemOpenMode::Child => Ok(Some(Box::new(SystemChild(
                self.process.clone(),
                self.process.next_id.fetch_add(1, Ordering::SeqCst),
            )))),
            SystemOpenMode::FailedHelper => {
                // A trusted harness helper exits nonzero; no desktop application is opened.
                let child = std::process::Command::new(std::env::current_exe().unwrap())
                    .arg("--__midnight_invalid_probe_option")
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .unwrap();
                Ok(Some(Box::new(child)))
            }
        }
    }
}
impl LocationService for SystemServices {
    fn locations(&self) -> Result<Vec<NavigationLocation>, FsError> {
        Ok([
            ("drive", "A drive", LocationKind::Volume),
            ("zulu", "Zulu", LocationKind::Documents),
            ("alpha", "Alpha", LocationKind::Home),
        ]
        .into_iter()
        .map(|(id, label, kind)| NavigationLocation {
            id: id.into(),
            label: label.into(),
            path: id.into(),
            kind,
            drive_letter: None,
        })
        .collect())
    }
    fn supports_system_location(&self, location: SystemLocation) -> bool {
        assert_eq!(location, SystemLocation::RecycleBin);
        self.capabilities
            .lock()
            .unwrap()
            .push(std::thread::current().id());
        self.available
    }
}
impl IconService for SystemServices {
    fn load_icon(&self, key: &IconKey) -> Result<Option<IconPixels>, FsError> {
        let pixels = self.base.load_icon(key)?;
        Ok(if *key == IconKey::action(ActionIcon::RecycleBin) {
            Some(IconPixels::new(1, 1, vec![1, 2, 3, 255]).unwrap())
        } else {
            pixels
        })
    }
}
impl TerminalService for SystemServices {
    fn shell_flavor(&self) -> ShellFlavor {
        ShellFlavor::Posix
    }
    fn launch_terminal(&self, _: &TerminalRequest) -> Result<Box<dyn TerminalProcess>, FsError> {
        panic!("system activation must not launch a terminal")
    }
}
impl PropertyService for SystemServices {
    fn show_properties(&self, _: &[PathBuf]) -> Result<bool, FsError> {
        panic!("system activation must not show path properties")
    }
}
impl DirectoryService for SystemServices {
    fn read_directory(
        &self,
        _: &Path,
        _: &Cancellation,
        _: &mut dyn FnMut(Entry) -> bool,
    ) -> Result<(), FsError> {
        panic!("system activation must not enumerate a fabricated path")
    }
    fn entry_metadata(&self, _: &Path) -> Result<EntryMetadata, FsError> {
        panic!("system activation must not stat a fabricated path")
    }
}
impl VolumeService for SystemServices {
    fn list_volumes(&self) -> Result<Vec<Volume>, FsError> {
        Ok(Vec::new())
    }
}
impl StorageService for SystemServices {
    fn space_info(&self, _: &Path) -> Result<SpaceInfo, FsError> {
        panic!("system activation must not query space for a fabricated path")
    }
}

fn start_system_engine(
    services: Arc<SystemServices>,
    install: bool,
) -> (
    midnight_engine::CommandSender,
    mpsc::Receiver<Event>,
    tokio::task::JoinHandle<()>,
) {
    let (sender, events) = mpsc::channel(16);
    let mut engine = Engine::new(Engine::lifetime().unwrap(), services.clone(), sender);
    let (commands, receiver) = engine.command_channel(16).unwrap();
    if install {
        engine.configure_desktop().unwrap().install(services);
    }
    (commands, events, tokio::spawn(engine.run(receiver)))
}
fn system_command(id: u64) -> Command {
    Command::OpenSystemLocation {
        request: DesktopRequestId(id),
        location: SystemLocation::RecycleBin,
    }
}
async fn system_result(
    events: &mut mpsc::Receiver<Event>,
    id: u64,
) -> Result<DesktopActionResult, FsError> {
    loop {
        if let Event::DesktopActionFinished { request, result } = next(events).await {
            assert_eq!(request, DesktopRequestId(id));
            return result;
        }
    }
}
async fn await_system_state(state: &SystemChildState, ready: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            let changed = state.changed.notified();
            if ready() {
                break;
            }
            changed.await;
        }
    })
    .await
    .expect("system helper lifecycle barrier");
}

#[tokio::test]
async fn system_location_context_is_capability_filtered_ordered_and_uses_action_icon() {
    for available in [false, true] {
        let caller = std::thread::current().id();
        let services = Arc::new(SystemServices::new(available, SystemOpenMode::Direct));
        let (commands, mut events, task) = start_system_engine(services.clone(), true);
        commands.send(Command::ListDesktopContext).await.unwrap();
        let key = IconKey::action(ActionIcon::RecycleBin);
        let (mut context_seen, mut icon_seen) = (false, false);
        while !(context_seen && icon_seen) {
            match next(&mut events).await {
                Event::DesktopContext {
                    locations,
                    network_position,
                    system_locations,
                    ..
                } => {
                    assert_eq!(network_position, 0);
                    assert_eq!(
                        locations
                            .iter()
                            .map(|item| item.id.as_str())
                            .collect::<Vec<_>>(),
                        ["drive", "alpha", "zulu"]
                    );
                    if available {
                        assert_eq!(system_locations.len(), 1);
                        assert_eq!(system_locations[0].location, SystemLocation::RecycleBin);
                        assert_eq!(system_locations[0].label, "Recycle Bin");
                        assert_eq!(system_locations[0].special_position, 1);
                    } else {
                        assert!(system_locations.is_empty());
                    }
                    context_seen = true;
                }
                Event::IconLoaded { key: loaded, .. } if loaded == key => icon_seen = true,
                Event::DesktopContextFailed(error) => panic!("{error}"),
                _ => {}
            }
        }
        assert!(services.base.icon_keys.lock().unwrap().contains(&key));
        assert!(
            services
                .capabilities
                .lock()
                .unwrap()
                .iter()
                .all(|thread| *thread != caller)
        );
        assert!(services.calls.lock().unwrap().is_empty());
        commands.send(Command::Shutdown).await.unwrap();
        drop(events);
        task.await.unwrap();
    }
}

#[tokio::test]
async fn system_location_dispatch_has_typed_success_and_preserves_native_errors() {
    for mode in [SystemOpenMode::Direct, SystemOpenMode::Failure] {
        let caller = std::thread::current().id();
        let services = Arc::new(SystemServices::new(true, mode));
        let (commands, mut events, task) = start_system_engine(services.clone(), true);
        commands.send(system_command(81)).await.unwrap();
        let result = system_result(&mut events, 81).await;
        match mode {
            SystemOpenMode::Direct => assert!(matches!(
                result,
                Ok(DesktopActionResult::SystemLocationOpened {
                    location: SystemLocation::RecycleBin
                })
            )),
            SystemOpenMode::Failure => {
                let error = result.unwrap_err();
                assert_eq!(error.kind, io::ErrorKind::PermissionDenied);
                assert_eq!(error.message, "system dispatch refused");
                assert!(error.path.as_os_str().is_empty());
            }
            _ => unreachable!(),
        }
        assert_eq!(services.calls.lock().unwrap().len(), 1);
        assert!(
            services
                .calls
                .lock()
                .unwrap()
                .iter()
                .all(|(location, thread)| *location == SystemLocation::RecycleBin
                    && *thread != caller)
        );
        assert!(services.base.opened.lock().unwrap().is_empty());
        commands.send(Command::Shutdown).await.unwrap();
        drop(events);
        task.await.unwrap();
    }
}

#[tokio::test]
async fn system_location_unavailable_or_missing_service_never_falls_back_to_paths() {
    for install in [false, true] {
        let services = Arc::new(SystemServices::new(false, SystemOpenMode::Direct));
        let (commands, mut events, task) = start_system_engine(services.clone(), install);
        commands.send(system_command(82)).await.unwrap();
        let error = system_result(&mut events, 82).await.unwrap_err();
        assert_eq!(error.kind, io::ErrorKind::Unsupported);
        assert!(services.calls.lock().unwrap().is_empty());
        assert!(services.base.opened.lock().unwrap().is_empty());
        commands.send(Command::Shutdown).await.unwrap();
        drop(events);
        task.await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn system_location_dispatch_shares_the_four_native_open_launch_slots() {
    let services = Arc::new(SystemServices::new(true, SystemOpenMode::Blocked));
    let release = ReleaseSystemOpen(services.clone());
    let (commands, mut events, task) = start_system_engine(services.clone(), true);
    for id in 1..=4 {
        commands.send(system_command(id)).await.unwrap();
    }
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            let entered = services.entered.notified();
            if services.calls.lock().unwrap().len() == 4 {
                break;
            }
            entered.await;
        }
    })
    .await
    .unwrap();
    commands
        .send(Command::OpenEntry {
            request: DesktopRequestId(5),
            pane: PaneId::Left,
            navigation: NavigationId(1),
            path: "must-not-dispatch".into(),
        })
        .await
        .unwrap();
    assert!(
        system_result(&mut events, 5)
            .await
            .unwrap_err()
            .message
            .contains("busy")
    );
    commands.send(system_command(6)).await.unwrap();
    assert!(
        system_result(&mut events, 6)
            .await
            .unwrap_err()
            .message
            .contains("busy")
    );
    assert_eq!(services.calls.lock().unwrap().len(), 4);
    assert!(services.base.opened.lock().unwrap().is_empty());
    drop(release);
    let mut finished = std::collections::HashSet::new();
    while finished.len() < 4 {
        if let Event::DesktopActionFinished { request, result } = next(&mut events).await {
            assert!((1..=4).contains(&request.0));
            assert!(matches!(
                result,
                Ok(DesktopActionResult::SystemLocationOpened {
                    location: SystemLocation::RecycleBin
                })
            ));
            assert!(finished.insert(request.0));
        }
    }
    commands.send(Command::Shutdown).await.unwrap();
    drop(events);
    task.await.unwrap();
}

#[tokio::test]
async fn system_location_helper_success_is_typed_and_nonzero_exit_is_visible() {
    for mode in [SystemOpenMode::Child, SystemOpenMode::FailedHelper] {
        let services = Arc::new(SystemServices::new(true, mode));
        services.process.done.store(true, Ordering::SeqCst);
        let (commands, mut events, task) = start_system_engine(services.clone(), true);
        commands.send(system_command(83)).await.unwrap();
        let result = system_result(&mut events, 83).await;
        match mode {
            SystemOpenMode::Child => assert!(matches!(
                result,
                Ok(DesktopActionResult::SystemLocationOpened {
                    location: SystemLocation::RecycleBin
                })
            )),
            SystemOpenMode::FailedHelper => {
                let error = result.unwrap_err();
                assert!(error.message.contains("Desktop opener exited"));
                assert_eq!(error.operation, "open system location");
                assert!(error.path.as_os_str().is_empty());
            }
            _ => unreachable!(),
        }
        commands.send(Command::Shutdown).await.unwrap();
        drop(events);
        task.await.unwrap();
    }
}

#[tokio::test]
async fn system_location_wait_failure_retains_child_until_exit_after_shutdown_and_output_loss() {
    let services = Arc::new(SystemServices::new(true, SystemOpenMode::Child));
    let state = services.process.clone();
    let _release = ReleaseSystemChild(state.clone());
    state.wait_error.store(true, Ordering::SeqCst);
    let weak = Arc::downgrade(&services);
    let (commands, mut events, task) = start_system_engine(services, true);
    commands.send(system_command(84)).await.unwrap();
    let error = system_result(&mut events, 84).await.unwrap_err();
    assert_eq!(error.operation, "wait for system location opener");
    assert!(error.message.contains("system helper wait failed"));
    assert!(!state.dropped.load(Ordering::SeqCst));
    commands.send(Command::Shutdown).await.unwrap();
    drop(events);
    task.await.unwrap();
    assert!(
        weak.upgrade().is_some(),
        "pending child must retain its backend lifetime"
    );
    assert!(!state.dropped.load(Ordering::SeqCst));
    state.done.store(true, Ordering::SeqCst);
    await_system_state(&state, || {
        state.dropped.load(Ordering::SeqCst) && state.backend_dropped.load(Ordering::SeqCst)
    })
    .await;
    assert!(weak.upgrade().is_none());
}

#[tokio::test]
async fn system_location_live_child_survives_closed_outbox_and_shutdown() {
    let services = Arc::new(SystemServices::new(true, SystemOpenMode::Child));
    let state = services.process.clone();
    let _release = ReleaseSystemChild(state.clone());
    let weak = Arc::downgrade(&services);
    let (commands, mut events, task) = start_system_engine(services, true);
    commands.send(system_command(85)).await.unwrap();
    await_system_state(&state, || state.polls.load(Ordering::SeqCst) > 0).await;
    assert!(!state.dropped.load(Ordering::SeqCst));
    while let Ok(event) = events.try_recv() {
        assert!(
            !matches!(event, Event::DesktopActionFinished { .. }),
            "a live helper must not publish dispatch success"
        );
    }
    drop(events);
    commands.send(Command::Shutdown).await.unwrap();
    task.await.unwrap();
    assert!(weak.upgrade().is_some());
    assert!(!state.dropped.load(Ordering::SeqCst));
    state.done.store(true, Ordering::SeqCst);
    await_system_state(&state, || {
        state.dropped.load(Ordering::SeqCst) && state.backend_dropped.load(Ordering::SeqCst)
    })
    .await;
    assert!(weak.upgrade().is_none());
}

#[tokio::test]
async fn system_location_pending_helpers_keep_the_existing_shared_opener_quota() {
    let services = Arc::new(SystemServices::new(true, SystemOpenMode::Child));
    let state = services.process.clone();
    let _release = ReleaseSystemChild(state.clone());
    let (commands, mut events, task) = start_system_engine(services.clone(), true);
    // Each real reaper observation proves a distinct child has left launch work.
    for id in 1..=16 {
        commands.send(system_command(id)).await.unwrap();
        await_system_state(&state, || {
            state.polled_ids.lock().unwrap().len() == id as usize
        })
        .await;
    }
    commands
        .send(Command::OpenEntry {
            request: DesktopRequestId(90),
            pane: PaneId::Left,
            navigation: NavigationId(1),
            path: "must-not-spawn-seventeenth".into(),
        })
        .await
        .unwrap();
    let error = system_result(&mut events, 90).await.unwrap_err();
    assert!(
        error
            .message
            .contains("Too many desktop file-opening helpers")
    );
    assert_eq!(services.calls.lock().unwrap().len(), 16);
    assert!(services.base.opened.lock().unwrap().is_empty());
    assert_eq!(state.dropped_count.load(Ordering::SeqCst), 0);
    state.done.store(true, Ordering::SeqCst);
    let mut completed = std::collections::HashSet::new();
    while completed.len() < 16 {
        if let Event::DesktopActionFinished { request, result } = next(&mut events).await {
            assert!((1..=16).contains(&request.0));
            assert!(matches!(
                result,
                Ok(DesktopActionResult::SystemLocationOpened {
                    location: SystemLocation::RecycleBin
                })
            ));
            assert!(completed.insert(request.0));
        }
    }
    await_system_state(&state, || state.dropped_count.load(Ordering::SeqCst) == 16).await;
    commands.send(Command::Shutdown).await.unwrap();
    drop(events);
    task.await.unwrap();
}
