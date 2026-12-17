//! A denied Rename or permanent Delete asks for root permission once and is then done with
//! it; a refused prompt is asked about as any other failure, and a Trash never uses it.
use super::*;
use midnight_core::{ElevatedChangeSession, ElevatedDirectoryService, ElevationAvailability};
use std::sync::atomic::AtomicBool;

/// What the stand-in for the root helper was asked to do.
#[derive(Default)]
struct Elevated {
    /// Folders a change session was asked for (one system prompt each).
    opened: Mutex<Vec<PathBuf>>,
    deleted: Mutex<Vec<PathBuf>>,
    renamed: Mutex<Vec<(PathBuf, String)>>,
    /// The system prompt is dismissed.
    refuse: AtomicBool,
    /// No authorization can be asked for in this installation.
    unavailable: AtomicBool,
}
struct Service(Arc<Elevated>);
struct Session(Arc<Elevated>, PathBuf);

impl ElevatedDirectoryService for Service {
    fn read_directory(
        &self,
        path: &Path,
        _: &Cancellation,
        _: &mut dyn FnMut(Entry) -> bool,
    ) -> Result<(), FsError> {
        Err(FsError::from_io(
            "list",
            path,
            std::io::ErrorKind::Unsupported.into(),
        ))
    }
    fn availability(&self) -> ElevationAvailability {
        if self.0.unavailable.load(Ordering::Acquire) {
            ElevationAvailability::Unavailable {
                reason:
                    "Opening it needs root permission, which this installation cannot ask for: \
                         its authorization helper is missing."
                        .into(),
                details: String::new(),
            }
        } else {
            ElevationAvailability::Available
        }
    }
    fn changes_supported(&self) -> bool {
        true
    }
    fn open_change_session(
        &self,
        root: &Path,
        _: &Cancellation,
    ) -> Result<Option<Box<dyn ElevatedChangeSession>>, FsError> {
        self.0.opened.lock().unwrap().push(root.to_owned());
        if self.0.refuse.load(Ordering::Acquire) {
            return Err(FsError::from_io(
                "authorize changes",
                root,
                std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "Authorization helper exited (exit status: 126)",
                ),
            ));
        }
        Ok(Some(Box::new(Session(self.0.clone(), root.to_owned()))))
    }
}

impl ElevatedChangeSession for Session {
    fn root(&self) -> &Path {
        &self.1
    }
    fn is_live(&self) -> bool {
        true
    }
    fn rename(&self, path: &Path, name: &OsStr, _: &Cancellation) -> Result<(), FsError> {
        self.0
            .renamed
            .lock()
            .unwrap()
            .push((path.to_owned(), name.to_string_lossy().into_owned()));
        Ok(())
    }
    fn delete(&self, path: &Path, _: &Cancellation) -> Result<(), FsError> {
        self.0.deleted.lock().unwrap().push(path.to_owned());
        Ok(())
    }
}

/// A Delete (`mode`) of `names` with root permission available, each name denied
/// `denials` times inside it.
fn deleting(mode: DeleteMode, names: &[&str], denials: &[usize]) -> (Harness, Arc<Elevated>) {
    let path = std::env::temp_dir().join("midnight-elevated-change-fixture");
    let entries: Arc<[Entry]> = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            Entry::new(EntryId(index as u64 + 1), path.join(name), EntryKind::File)
        })
        .collect();
    let elevated = Arc::new(Elevated::default());
    let mut h = Harness::serving_elevated(
        MutationKind::Delete(mode),
        None,
        None,
        path,
        entries.clone(),
        Some(Arc::new(Service(elevated.clone()))),
    );
    h.request.selection = Arc::new(
        SelectionSnapshot::from_bits(h.request.view.clone(), vec![(1u64 << entries.len()) - 1])
            .unwrap(),
    );
    h.request.focused = None;
    for (entry, count) in entries.iter().zip(denials) {
        if *count > 0 {
            h.calls
                .entry_failures
                .lock()
                .unwrap()
                .insert(entry.path.clone(), *count);
        }
    }
    (h, elevated)
}

async fn run(
    h: &mut Harness,
    choice: CopyChoice,
) -> (Arc<OperationProgress>, Vec<Arc<DeleteFailure>>) {
    h.controller.prepare(h.request.clone()).await;
    h.preview().await;
    h.controller.confirm(h.request.id, None).await;
    h.finished_deciding(choice).await
}

/// Denied items of a permanent Delete are deleted with root permission after one prompt
/// for their folder, without a question; the others are deleted as usual.
#[tokio::test]
async fn denied_items_of_a_permanent_delete_are_deleted_with_one_authorization() {
    let (mut h, elevated) = deleting(DeleteMode::Permanent, &["a", "b", "c"], &[1, 0, 2]);
    let (done, asked) = run(&mut h, CopyChoice::Cancel).await;
    assert!(asked.is_empty(), "{asked:?}");
    assert_eq!(done.state, OperationState::Completed, "{done:?}");
    assert_eq!((done.completed, done.failed), (3, 0));
    let folder = h.request.source.path.clone();
    assert_eq!(*elevated.opened.lock().unwrap(), [folder.as_path()]);
    assert_eq!(
        *elevated.deleted.lock().unwrap(),
        [folder.join("a"), folder.join("c")]
    );
    // The provider deleted only the item that was not denied.
    let deleted: Vec<_> = h
        .calls
        .deleted
        .lock()
        .unwrap()
        .iter()
        .map(|(path, _)| path.clone())
        .collect();
    assert_eq!(deleted, [folder.join("b")]);
}

/// Once an item inside a target was skipped, a later denial in it is asked about instead
/// of deleting the whole target, skipped item included, with root permission.
#[tokio::test]
async fn a_denial_after_a_skip_inside_the_target_is_asked_about_not_deleted_as_root() {
    let (mut h, elevated) = deleting(DeleteMode::Permanent, &["tree"], &[2]);
    *h.calls.first_failure_kind.lock().unwrap() = Some(std::io::ErrorKind::Other);
    let (done, asked) = run(&mut h, CopyChoice::Skip).await;
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!(asked[1].error.kind, std::io::ErrorKind::PermissionDenied);
    assert!(elevated.opened.lock().unwrap().is_empty());
    assert!(elevated.deleted.lock().unwrap().is_empty());
    assert_eq!(done.state, OperationState::CompletedWithErrors);
    assert_eq!((done.completed, done.failed), (0, 2), "{done:?}");
    assert!(
        done.message.contains("still contains skipped items"),
        "{}",
        done.message
    );
}

/// A dismissed prompt is asked about as any other failure, saying so, and the job does
/// not show the prompt again for its later denials.
#[tokio::test]
async fn a_refused_authorization_is_asked_about_and_not_asked_for_again() {
    let (mut h, elevated) = deleting(DeleteMode::Permanent, &["a", "b"], &[1, 1]);
    elevated.refuse.store(true, Ordering::Release);
    let (done, asked) = run(&mut h, CopyChoice::Skip).await;
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(
        asked[0]
            .error
            .message
            .contains("Root permission was not given"),
        "{}",
        asked[0].error
    );
    assert_eq!(asked[0].error.kind, std::io::ErrorKind::PermissionDenied);
    assert_eq!(elevated.opened.lock().unwrap().len(), 1);
    assert!(elevated.deleted.lock().unwrap().is_empty());
    assert_eq!(done.state, OperationState::CompletedWithErrors);
}

/// Without an authorization helper nothing is prompted; the failure says why.
#[tokio::test]
async fn an_unavailable_authorization_explains_itself_once() {
    let (mut h, elevated) = deleting(DeleteMode::Permanent, &["a"], &[1]);
    elevated.unavailable.store(true, Ordering::Release);
    let (_, asked) = run(&mut h, CopyChoice::Skip).await;
    assert_eq!(asked.len(), 1);
    assert!(
        asked[0]
            .error
            .message
            .contains("Changing it needs root permission"),
        "{}",
        asked[0].error
    );
    assert!(elevated.opened.lock().unwrap().is_empty());
}

/// A Trash is never emptied with root permission: its failure is asked about.
#[tokio::test]
async fn a_trash_delete_never_asks_for_root_permission() {
    let (mut h, elevated) = deleting(DeleteMode::Trash, &["a"], &[1]);
    let (done, asked) = run(&mut h, CopyChoice::Skip).await;
    assert_eq!(asked.len(), 1);
    assert!(elevated.opened.lock().unwrap().is_empty());
    assert_eq!(done.state, OperationState::CompletedWithErrors);
}

/// A denied Rename is done with root permission; without it the denial is the result.
#[tokio::test]
async fn a_denied_rename_is_done_with_root_permission() {
    for available in [true, false] {
        let elevated = Arc::new(Elevated::default());
        let mut h = Harness::serving_elevated(
            MutationKind::Rename,
            None,
            None,
            std::env::temp_dir().join("midnight-elevated-rename-fixture"),
            vec![Entry::new(
                EntryId(7),
                std::env::temp_dir()
                    .join("midnight-elevated-rename-fixture")
                    .join("old.txt"),
                EntryKind::File,
            )]
            .into(),
            available.then(|| Arc::new(Service(elevated.clone())) as _),
        );
        *h.calls.rename_failure.lock().unwrap() = Some(FsError::from_io(
            "Rename",
            &h.request.source.entries[0].path,
            std::io::ErrorKind::PermissionDenied.into(),
        ));
        h.controller.prepare(h.request.clone()).await;
        h.preview().await;
        h.controller
            .confirm(h.request.id, Some("new.txt".into()))
            .await;
        let done = h.finished().await;
        let old = h.request.source.entries[0].path.clone();
        if available {
            assert_eq!(done.state, OperationState::Completed, "{done:?}");
            assert_eq!(done.renamed_to, Some(old.with_file_name("new.txt")));
            assert_eq!(
                *elevated.renamed.lock().unwrap(),
                [(old.clone(), "new.txt".to_owned())]
            );
        } else {
            assert_eq!(done.state, OperationState::Failed);
            assert_eq!(done.errors[0].kind, std::io::ErrorKind::PermissionDenied);
        }
    }
}
