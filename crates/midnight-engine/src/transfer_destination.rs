//! One worker answers whether a typed Copy/Move destination is an existing folder (and
//! creates a missing one the user agreed to), and another what the dialog's destination
//! does with links. A newer question supersedes a pending one of its kind; nothing here
//! blocks the command loop.
use crate::{Outbox, task_lifetime::TaskLifetime};
use midnight_core::{
    Cancellation, DestinationCheckRequest, DestinationCheckResult, Event, FileSystem, FsError,
    MutationService, TransferLinkFacts, TransferLinksRequest, TransferLinksResult, TransferService,
};
use std::{io, path::Path, sync::Arc, time::Duration};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, watch},
    task::JoinSet,
};

pub(crate) struct Controller {
    requests: watch::Sender<Option<DestinationCheckRequest>>,
    links: watch::Sender<Option<TransferLinksRequest>>,
}

impl Controller {
    /// `mutations` and `gate` create a missing folder the user agreed to (a request's
    /// `create`), holding every share of the namespace gate as F7 does, so that it never
    /// runs beside a transfer or another file operation.
    pub(crate) fn new(
        scope: TaskLifetime,
        filesystem: Arc<dyn FileSystem>,
        transfers: Option<Arc<dyn TransferService>>,
        creation: Creation,
        outbox: Outbox,
        tasks: &mut JoinSet<()>,
    ) -> Self {
        let links = spawn_link_inspection(scope.clone(), transfers.clone(), outbox.clone(), tasks);
        let (requests, mut receiver) = watch::channel::<Option<DestinationCheckRequest>>(None);
        let worker_scope = scope.clone();
        tasks.spawn(scope.future(async move {
            while receiver.changed().await.is_ok() {
                let Some(request) = receiver.borrow_and_update().clone() else {
                    continue;
                };
                let filesystem = filesystem.clone();
                let transfers = transfers.clone();
                let worker_outbox = outbox.clone();
                let fallback = request.clone();
                // Creating waits for the whole gate first; a newer question cancels it.
                let permit = if request.create {
                    let Some(permit) = creation.acquire(&request.cancel).await else {
                        continue;
                    };
                    Some(permit)
                } else {
                    None
                };
                let mutations = creation.mutations.clone();
                let completed = tokio::task::spawn_blocking(worker_scope.blocking(move || {
                    if request.cancel.is_cancelled() {
                        return;
                    }
                    let created = match permit {
                        Some(permit) => {
                            let created = create_folder(
                                filesystem.as_ref(),
                                mutations.as_deref(),
                                &request.path,
                                &request.cancel,
                            );
                            drop(permit);
                            created
                        }
                        None => Ok(()),
                    };
                    // Links are followed: a link to a folder is a destination folder.
                    let result = created.and_then(|()| {
                        filesystem
                            .browse_directory_identity(&request.path, &request.cancel)
                            .map(|identity| identity.is_some())
                    });
                    // What an existing folder does with links, when the dialog asks.
                    let links = (request.links && matches!(result, Ok(true)))
                        .then(|| {
                            link_facts(
                                transfers.as_deref(),
                                &TransferLinksRequest {
                                    request: request.request,
                                    destination: request.path.clone(),
                                    source: request.source.clone(),
                                    cancel: request.cancel.clone(),
                                },
                            )
                            .ok()
                        })
                        .flatten();
                    worker_outbox.blocking_send(
                        Event::TransferDestinationChecked(Box::new(DestinationCheckResult {
                            request: request.request,
                            path: request.path,
                            result,
                            links,
                        })),
                        &request.cancel,
                    );
                }))
                .await;
                if completed.is_err() && !fallback.cancel.is_cancelled() {
                    let error = FsError::from_io(
                        "check destination folder",
                        &fallback.path,
                        io::Error::other("The destination check failed."),
                    );
                    let outbox = outbox.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        outbox.blocking_send(
                            Event::TransferDestinationChecked(Box::new(DestinationCheckResult {
                                request: fallback.request,
                                path: fallback.path,
                                result: Err(error),
                                links: None,
                            })),
                            &fallback.cancel,
                        );
                    })
                    .await;
                }
            }
        }));
        Self { requests, links }
    }

    pub(crate) fn check(&self, request: DestinationCheckRequest) {
        self.requests.send_modify(|previous| {
            if let Some(previous) = previous {
                previous.cancel.cancel();
            }
            *previous = Some(request);
        });
    }

    pub(crate) fn inspect_links(&self, request: TransferLinksRequest) {
        self.links.send_modify(|previous| {
            if let Some(previous) = previous {
                previous.cancel.cancel();
            }
            *previous = Some(request);
        });
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        if let Some(request) = self.requests.borrow().as_ref() {
            request.cancel.cancel();
        }
        if let Some(request) = self.links.borrow().as_ref() {
            request.cancel.cancel();
        }
    }
}

/// What creates a destination folder: the native mutation service F7 uses, and the
/// namespace gate whose every share a creation holds.
pub(crate) struct Creation {
    pub(crate) mutations: Option<Arc<dyn MutationService>>,
    pub(crate) gate: Arc<Semaphore>,
}

impl Creation {
    /// Every share of the gate, waited for in FIFO order; None once `cancel` is set or
    /// the gate closed.
    async fn acquire(&self, cancel: &Cancellation) -> Option<OwnedSemaphorePermit> {
        let acquire = self
            .gate
            .clone()
            .acquire_many_owned(crate::transfer_leases::NAMESPACE_WEIGHT);
        tokio::pin!(acquire);
        loop {
            if cancel.is_cancelled() {
                return None;
            }
            tokio::select! {
                permit = &mut acquire => return permit.ok(),
                // Cancellation is a polled flag; check it while queued.
                () = tokio::time::sleep(Duration::from_millis(25)) => {}
            }
        }
    }
}

/// Create the folder `path` and every missing folder above it, from the nearest folder
/// that exists, as F7 creates a nested path: that folder is pinned first and no link
/// below it is followed. Nothing is created when a file is in the way, or when the
/// folder already exists (made since the dialog asked).
fn create_folder(
    filesystem: &dyn FileSystem,
    mutations: Option<&dyn MutationService>,
    path: &Path,
    cancel: &Cancellation,
) -> Result<(), FsError> {
    let refused = |at: &Path, kind: io::ErrorKind, message: &str| {
        FsError::from_io(
            "create destination folder",
            at,
            io::Error::new(kind, message),
        )
    };
    let mutations = mutations.ok_or_else(|| {
        refused(
            path,
            io::ErrorKind::Unsupported,
            "Folders cannot be created here.",
        )
    })?;
    let mut base = None;
    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            break;
        }
        match filesystem.browse_directory_identity(ancestor, cancel) {
            Ok(Some(_)) if ancestor == path => return Ok(()),
            Ok(Some(_)) => {
                base = Some(ancestor);
                break;
            }
            Ok(None) => {
                return Err(refused(
                    ancestor,
                    io::ErrorKind::NotADirectory,
                    "A file is in the way of the new folder.",
                ));
            }
            Err(error) if error.kind == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    let base = base.ok_or_else(|| {
        refused(
            path,
            io::ErrorKind::NotFound,
            "No folder above the new one exists.",
        )
    })?;
    mutations
        .prepare_create(base, cancel)?
        .create(path, cancel)
        .map(|_| ())
}

/// The worker that answers `Command::InspectTransferLinks`, one question at a time.
fn spawn_link_inspection(
    scope: TaskLifetime,
    transfers: Option<Arc<dyn TransferService>>,
    outbox: Outbox,
    tasks: &mut JoinSet<()>,
) -> watch::Sender<Option<TransferLinksRequest>> {
    let (requests, mut receiver) = watch::channel::<Option<TransferLinksRequest>>(None);
    let worker_scope = scope.clone();
    tasks.spawn(scope.future(async move {
        while receiver.changed().await.is_ok() {
            let Some(request) = receiver.borrow_and_update().clone() else {
                continue;
            };
            let transfers = transfers.clone();
            let worker_outbox = outbox.clone();
            let fallback = request.clone();
            let completed = tokio::task::spawn_blocking(worker_scope.blocking(move || {
                if request.cancel.is_cancelled() {
                    return;
                }
                let result = link_facts(transfers.as_deref(), &request);
                worker_outbox.blocking_send(
                    Event::TransferLinksInspected(Box::new(TransferLinksResult {
                        request: request.request,
                        destination: request.destination,
                        result,
                    })),
                    &request.cancel,
                );
            }))
            .await;
            if completed.is_err() && !fallback.cancel.is_cancelled() {
                let error = FsError::from_io(
                    "inspect destination links",
                    &fallback.destination,
                    io::Error::other("The destination's link support could not be checked."),
                );
                let outbox = outbox.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    outbox.blocking_send(
                        Event::TransferLinksInspected(Box::new(TransferLinksResult {
                            request: fallback.request,
                            destination: fallback.destination,
                            result: Err(error),
                        })),
                        &fallback.cancel,
                    );
                })
                .await;
            }
        }
    }));
    requests
}

/// What the destination's volume reports about links, and whether the selection's folder
/// is on that volume. Without a transfer service nothing is known.
fn link_facts(
    transfers: Option<&dyn TransferService>,
    request: &TransferLinksRequest,
) -> Result<TransferLinkFacts, FsError> {
    move_facts(
        transfers,
        request.source.as_deref(),
        &request.destination,
        &request.cancel,
    )
}

/// What `destination` does with links, and whether the folder `source` is on its volume
/// as a rename sees it (`TransferLinkDestination::same_volume_as`): the one determination
/// that the Copy/Move dialog's facts (O-1), a drop's admission and a Move job's admission
/// share (`move_refusal`). A source folder that cannot be read is not known to share the
/// volume.
pub(crate) fn move_facts(
    transfers: Option<&dyn TransferService>,
    source: Option<&std::path::Path>,
    destination: &std::path::Path,
    cancel: &Cancellation,
) -> Result<TransferLinkFacts, FsError> {
    let Some(transfers) = transfers else {
        return Ok(TransferLinkFacts::default());
    };
    let destination = transfers.link_destination(destination, cancel)?;
    let source = source.and_then(|source| transfers.link_destination(source, cancel).ok());
    Ok(TransferLinkFacts::new(destination, source.as_ref()))
}

/// The same destination read that can refuse a Move also tells drag and drop
/// whether to suggest confirmation for a network folder.
#[derive(Default)]
pub(crate) struct MoveAdmission {
    pub(crate) network: bool,
    pub(crate) refusal: Option<String>,
}

/// Why a Move of the items at `sources` to `destination` must not start, as the
/// Copy/Move dialog says it (`move_facts`): the folder of one of them is not on the
/// destination's volume, and the destination refuses a Move from another volume. None
/// where the Move may start, and where the destination's facts cannot be read (the job
/// then decides). Each folder's facts are read once. A folder whose facts cannot be read
/// is not taken for another drive: its read error is the answer. A cancelled check ends
/// as cancelled.
pub(crate) fn move_refusal<'a>(
    transfers: &dyn TransferService,
    sources: impl IntoIterator<Item = &'a std::path::Path>,
    destination: &std::path::Path,
    cancel: &Cancellation,
) -> Result<Option<String>, FsError> {
    Ok(move_admission(transfers, sources, destination, cancel)?.refusal)
}

pub(crate) fn move_admission<'a>(
    transfers: &dyn TransferService,
    sources: impl IntoIterator<Item = &'a std::path::Path>,
    destination: &std::path::Path,
    cancel: &Cancellation,
) -> Result<MoveAdmission, FsError> {
    let facts = transfers.link_destination(destination, cancel);
    admission_current(cancel, destination, &facts)?;
    let Ok(destination) = facts else {
        return Ok(MoveAdmission::default());
    };
    let mut admission = MoveAdmission {
        network: destination.network,
        refusal: None,
    };
    // Only a destination that refuses such a Move can refuse this one.
    if destination.cross_volume_move_refusal().is_none() {
        return Ok(admission);
    }
    // Each distinct folder is read once, however many selected items it holds.
    let mut folders = std::collections::HashSet::new();
    for source in sources {
        let folder = source.parent().unwrap_or(source);
        if !folders.insert(folder) {
            continue;
        }
        let facts = transfers.link_destination(folder, cancel);
        admission_current(cancel, folder, &facts)?;
        admission.refusal =
            TransferLinkFacts::new(destination.clone(), Some(&facts?)).move_refusal();
        if admission.refusal.is_some() {
            break;
        }
    }
    Ok(admission)
}

/// A cancelled read during a Move's admission ends the admission as cancelled, whatever
/// the read answered.
fn admission_current<T>(
    cancel: &Cancellation,
    path: &std::path::Path,
    read: &Result<T, FsError>,
) -> Result<(), FsError> {
    let interrupted = matches!(read, Err(error) if error.kind == io::ErrorKind::Interrupted);
    if cancel.is_cancelled() || interrupted {
        return Err(FsError::from_io(
            "admit Move",
            path,
            io::Error::new(io::ErrorKind::Interrupted, "Move cancelled."),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use midnight_core::*;
    use std::{
        path::{Path, PathBuf},
        sync::Mutex,
        time::Duration,
    };

    /// No folder is created: the checks of these tests only read.
    fn reading() -> Creation {
        Creation {
            mutations: None,
            gate: crate::transfer_leases::namespace_gate(),
        }
    }

    /// A folder, a file and nothing else, as `browse_directory_identity` reports them.
    struct Native;
    impl DirectoryService for Native {
        fn read_directory(
            &self,
            _: &Path,
            _: &Cancellation,
            _: &mut dyn FnMut(Entry) -> bool,
        ) -> Result<(), FsError> {
            unreachable!()
        }
        fn entry_metadata(&self, _: &Path) -> Result<EntryMetadata, FsError> {
            unreachable!()
        }
        fn resolve_size_directory(
            &self,
            path: &Path,
            _: &Cancellation,
        ) -> Result<Option<SizeDirectoryTarget>, FsError> {
            match path.file_name().and_then(|name| name.to_str()) {
                Some("folder") => Ok(Some(SizeDirectoryTarget {
                    path: path.to_owned(),
                    identity: SizeDirectoryIdentity {
                        device: 1,
                        object: [2; 16],
                    },
                })),
                Some("file") => Ok(None),
                _ => Err(FsError::from_io(
                    "resolve directory size target",
                    path,
                    io::ErrorKind::NotFound.into(),
                )),
            }
        }
    }
    impl VolumeService for Native {
        fn list_volumes(&self) -> Result<Vec<Volume>, FsError> {
            unreachable!()
        }
    }
    impl StorageService for Native {
        fn space_info(&self, _: &Path) -> Result<SpaceInfo, FsError> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn a_destination_is_a_folder_something_else_or_missing() {
        let native = Arc::new(Native);
        let (sender, mut events) = tokio::sync::mpsc::channel(1);
        let mut tasks = JoinSet::new();
        let controller = Controller::new(
            TaskLifetime::testing(native.clone()),
            native.clone(),
            None,
            reading(),
            Outbox {
                sender,
                wakeup: Arc::new(|| {}),
            },
            &mut tasks,
        );
        for (id, name) in [(1, "folder"), (2, "file"), (3, "missing")] {
            let path = std::env::temp_dir().join(name);
            controller.check(DestinationCheckRequest {
                request: DesktopRequestId(id),
                path: path.clone(),
                links: true,
                source: None,
                create: false,
                cancel: Cancellation::default(),
            });
            let event = tokio::time::timeout(Duration::from_secs(2), events.recv())
                .await
                .unwrap()
                .unwrap();
            let Event::TransferDestinationChecked(checked) = event else {
                panic!("a destination check answers with its own event")
            };
            assert_eq!(checked.request, DesktopRequestId(id));
            assert_eq!(checked.path, path);
            // Without a transfer service a folder's links are unknown, never invented.
            assert_eq!(
                checked.links,
                (name == "folder").then(TransferLinkFacts::default)
            );
            match name {
                "folder" => assert!(matches!(checked.result, Ok(true))),
                "file" => assert!(matches!(checked.result, Ok(false))),
                _ => assert!(
                    matches!(&checked.result, Err(error) if error.kind == io::ErrorKind::NotFound)
                ),
            }
        }
        drop(controller);
        tasks.join_next().await.unwrap().unwrap();
    }

    /// A USB stick (volume 7) and a fixed disk (volume 1), as a native service reports them.
    struct Volumes;
    impl TransferService for Volumes {
        fn link_destination(
            &self,
            path: &Path,
            _: &Cancellation,
        ) -> Result<TransferLinkDestination, FsError> {
            let removable = path.starts_with(std::env::temp_dir().join("stick"));
            if path.ends_with("unreadable") {
                return Err(FsError::from_io(
                    "inspect links",
                    path,
                    io::ErrorKind::PermissionDenied.into(),
                ));
            }
            Ok(TransferLinkDestination {
                storage: TransferLinkStorage::Supported,
                filesystem: None,
                network: false,
                removable,
                volume: Some(if removable { 7 } else { 1 }),
                refuses_cross_volume_move: false,
            })
        }
        fn prepare_transfer_source(
            &self,
            _: &Path,
            _: &Cancellation,
        ) -> Result<Box<dyn TransferSource>, FsError> {
            unreachable!("inspecting links opens no source")
        }
        fn prepare_transfer_destination(
            &self,
            _: &Path,
            _: &Cancellation,
        ) -> Result<Arc<dyn TransferDirectory>, FsError> {
            unreachable!("inspecting links opens no destination")
        }
    }

    #[tokio::test]
    async fn link_facts_name_the_destination_and_whether_the_selection_is_on_its_volume() {
        let native = Arc::new(Native);
        let (sender, mut events) = tokio::sync::mpsc::channel(1);
        let mut tasks = JoinSet::new();
        let controller = Controller::new(
            TaskLifetime::testing(native.clone()),
            native,
            Some(Arc::new(Volumes)),
            reading(),
            Outbox {
                sender,
                wakeup: Arc::new(|| {}),
            },
            &mut tasks,
        );
        let temp = std::env::temp_dir();
        let stick = temp.join("stick").join("backup");
        let cases = [
            // From the fixed disk to the stick: removable, another volume.
            (1, stick.clone(), Some(temp.join("home")), Some(false)),
            // Within the stick: the same volume.
            (
                2,
                stick.clone(),
                Some(temp.join("stick").join("old")),
                Some(true),
            ),
            // No single source folder (a captured tree): not the same volume.
            (3, stick.clone(), None, Some(false)),
            // An unreadable source folder is simply not known to share the volume.
            (4, stick, Some(temp.join("unreadable")), Some(false)),
            // An unreadable destination is the answer's error.
            (5, temp.join("unreadable"), None, None),
        ];
        for (id, destination, source, same_volume) in cases {
            controller.inspect_links(TransferLinksRequest {
                request: DesktopRequestId(id),
                destination: destination.clone(),
                source,
                cancel: Cancellation::default(),
            });
            let event = tokio::time::timeout(Duration::from_secs(2), events.recv())
                .await
                .unwrap()
                .unwrap();
            let Event::TransferLinksInspected(inspected) = event else {
                panic!("a link inspection answers with its own event")
            };
            assert_eq!(inspected.request, DesktopRequestId(id));
            assert_eq!(inspected.destination, destination);
            match same_volume {
                Some(same) => {
                    let facts = inspected.result.unwrap();
                    assert_eq!(facts.same_volume, same, "case {id}");
                    assert_eq!(facts.destination.volume, Some(7));
                    assert!(facts.destination.removable);
                }
                None => assert_eq!(
                    inspected.result.unwrap_err().kind,
                    io::ErrorKind::PermissionDenied
                ),
            }
        }
        drop(controller);
        while let Some(task) = tasks.join_next().await {
            task.unwrap();
        }
    }
    /// Each creation: the existing folder it was prepared from, and the folder made.
    type Made = Arc<Mutex<Vec<(PathBuf, PathBuf)>>>;
    struct Mutations(Made);
    struct Base(Made, PathBuf);
    impl PreparedDirectory for Base {
        fn create(&self, path: &Path, _: &Cancellation) -> Result<PathBuf, FsError> {
            self.0
                .lock()
                .unwrap()
                .push((self.1.clone(), path.to_owned()));
            Ok(path.to_owned())
        }
    }
    impl MutationService for Mutations {
        fn prepare_create(
            &self,
            path: &Path,
            _: &Cancellation,
        ) -> Result<Arc<dyn PreparedDirectory>, FsError> {
            Ok(Arc::new(Base(self.0.clone(), path.to_owned())))
        }
        fn prepare(
            &self,
            _: &Path,
            _: &Cancellation,
        ) -> Result<Arc<dyn PreparedMutation>, FsError> {
            unreachable!("a destination folder is only created")
        }
    }

    /// A missing folder is made from the nearest folder that exists, with every missing
    /// folder between; a folder made meanwhile, a file in the way, no existing folder
    /// above it or no mutation service makes nothing.
    #[test]
    fn a_missing_folder_is_made_from_the_nearest_existing_folder() {
        let temp = std::env::temp_dir();
        let made = Made::default();
        let mutations = Mutations(made.clone());
        let cancel = Cancellation::default();
        // `folder` exists in `Native`; `a` and `b` do not.
        let deep = temp.join("folder").join("a").join("b");
        create_folder(&Native, Some(&mutations), &deep, &cancel).unwrap();
        assert_eq!(*made.lock().unwrap(), [(temp.join("folder"), deep.clone())]);
        made.lock().unwrap().clear();

        create_folder(&Native, Some(&mutations), &temp.join("folder"), &cancel).unwrap();
        assert!(made.lock().unwrap().is_empty(), "it exists already");

        let blocked = temp.join("file").join("new");
        let error = create_folder(&Native, Some(&mutations), &blocked, &cancel).unwrap_err();
        assert_eq!(error.kind, io::ErrorKind::NotADirectory);
        let nowhere = temp.join("missing").join("new");
        let error = create_folder(&Native, Some(&mutations), &nowhere, &cancel).unwrap_err();
        assert_eq!(error.kind, io::ErrorKind::NotFound);
        let error = create_folder(&Native, None, &deep, &cancel).unwrap_err();
        assert_eq!(error.kind, io::ErrorKind::Unsupported);
        assert!(made.lock().unwrap().is_empty());
    }

    /// `Native`, with the folders `Mutations` made.
    struct Creating(Made);
    impl DirectoryService for Creating {
        fn read_directory(
            &self,
            _: &Path,
            _: &Cancellation,
            _: &mut dyn FnMut(Entry) -> bool,
        ) -> Result<(), FsError> {
            unreachable!()
        }
        fn entry_metadata(&self, _: &Path) -> Result<EntryMetadata, FsError> {
            unreachable!()
        }
        fn resolve_size_directory(
            &self,
            path: &Path,
            cancel: &Cancellation,
        ) -> Result<Option<SizeDirectoryTarget>, FsError> {
            if self.0.lock().unwrap().iter().any(|(_, made)| made == path) {
                return Native.resolve_size_directory(&path.join("folder"), cancel);
            }
            Native.resolve_size_directory(path, cancel)
        }
    }
    impl VolumeService for Creating {
        fn list_volumes(&self) -> Result<Vec<Volume>, FsError> {
            unreachable!()
        }
    }
    impl StorageService for Creating {
        fn space_info(&self, _: &Path) -> Result<SpaceInfo, FsError> {
            unreachable!()
        }
    }

    /// A creation waits for every share of the namespace gate, so it never runs beside a
    /// transfer, and then answers as a check of the folder it made. A newer question
    /// cancels a creation still waiting, which then makes nothing.
    #[tokio::test]
    async fn a_creation_waits_for_the_namespace_gate_and_answers_as_a_check() {
        let made = Made::default();
        let native = Arc::new(Creating(made.clone()));
        let gate = crate::transfer_leases::namespace_gate();
        let (sender, mut events) = tokio::sync::mpsc::channel(1);
        let mut tasks = JoinSet::new();
        let controller = Controller::new(
            TaskLifetime::testing(native.clone()),
            native.clone(),
            None,
            Creation {
                mutations: Some(Arc::new(Mutations(made.clone()))),
                gate: gate.clone(),
            },
            Outbox {
                sender,
                wakeup: Arc::new(|| {}),
            },
            &mut tasks,
        );
        let temp = std::env::temp_dir();
        // `folder` exists; `new` and `made` exist only once they are made.
        let target = temp.join("folder").join("new").join("made");
        let ask = |id, cancel: &Cancellation| DestinationCheckRequest {
            request: DesktopRequestId(id),
            path: target.clone(),
            links: false,
            source: None,
            create: true,
            cancel: cancel.clone(),
        };
        // A running transfer holds one share.
        let transfer = gate.clone().acquire_owned().await.unwrap();
        let cancelled = Cancellation::default();
        controller.check(ask(1, &cancelled));
        assert!(
            tokio::time::timeout(Duration::from_millis(100), events.recv())
                .await
                .is_err(),
            "the creation waits for the transfer"
        );
        // A newer question cancels the waiting one.
        controller.check(ask(2, &Cancellation::default()));
        assert!(cancelled.is_cancelled());
        drop(transfer);
        let event = tokio::time::timeout(Duration::from_secs(2), events.recv())
            .await
            .unwrap()
            .unwrap();
        let Event::TransferDestinationChecked(checked) = event else {
            panic!("a creation answers as a destination check")
        };
        assert_eq!(checked.request, DesktopRequestId(2));
        assert!(matches!(checked.result, Ok(true)));
        assert_eq!(
            *made.lock().unwrap(),
            [(temp.join("folder"), target.clone())],
            "made once, for the newer question"
        );
        assert_eq!(
            gate.available_permits(),
            crate::transfer_leases::NAMESPACE_WEIGHT as usize,
            "the creation released the gate"
        );
        drop(controller);
        tasks.join_next().await.unwrap().unwrap();
    }
}

#[cfg(test)]
#[path = "transfer_places_fixture.rs"]
pub(crate) mod places;

#[cfg(test)]
#[path = "transfer_destination_volume_tests.rs"]
mod volume_tests;
