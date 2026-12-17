//! A pane's live authorization ([`ElevatedListingSession`]). After **Retry with
//! authorization** the pane keeps the session its retry opened: a listing of the authorized
//! folder or a folder inside it that this process's own rights are denied is read through
//! the session, without another prompt. Any other dispatch for the pane (a folder outside it,
//! an archive or network view, another retry) ends the session, and so does shutdown. Ending
//! a session drops it, which closes its helper.
use midnight_core::{
    Cancellation, Command, ElevatedDirectoryService, ElevatedListingSession, Entry, FileSystem,
    FsError, NavigationId, PaneId, SessionListingError,
};
use std::{
    cell::Cell,
    path::{Component, Path},
    sync::{Arc, Mutex, MutexGuard},
};

pub(super) type Session = Arc<dyn ElevatedListingSession>;

#[derive(Default)]
struct Slot {
    /// The pane's newest dispatched navigation.
    current: Option<NavigationId>,
    session: Option<Session>,
}

/// Each pane's session, shared by the command loop and its listing workers.
#[derive(Clone, Default)]
pub(super) struct AuthorizedSessions(Arc<Mutex<[Slot; 2]>>);

/// Whether `path` names `root` or a folder below it by ordinary names, as the helper decides
/// by name before it opens anything.
fn inside(root: &Path, path: &Path) -> bool {
    let mut names = path.components();
    root.components().all(|name| names.next() == Some(name))
        && names.all(|name| matches!(name, Component::Normal(_)))
}

impl AuthorizedSessions {
    fn slots(&self) -> MutexGuard<'_, [Slot; 2]> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// The backend dispatched `navigation` for `pane`. The pane keeps a live session only
    /// while the command lists its folder or a folder inside it (a Navigate, Refresh or
    /// Resort, not an authorized `retry`); otherwise the session ends and is returned, for
    /// the caller to drop.
    pub(super) fn dispatched(
        &self,
        pane: PaneId,
        navigation: NavigationId,
        command: Option<&Command>,
        retry: bool,
    ) -> Option<Session> {
        let path = match command {
            Some(
                Command::Navigate { path, .. }
                | Command::Refresh { path, .. }
                | Command::Resort { path, .. },
            ) if !retry => Some(path.as_path()),
            _ => None,
        };
        let mut slots = self.slots();
        let slot = &mut slots[pane.index()];
        slot.current = Some(navigation);
        let keep = slot.session.as_ref().is_some_and(|session| {
            path.is_some_and(|path| inside(session.root(), path)) && session.is_live()
        });
        if keep { None } else { slot.session.take() }
    }

    /// The session that may list `path` for `navigation`, while that is the pane's newest
    /// dispatch.
    fn route(&self, pane: PaneId, navigation: NavigationId, path: &Path) -> Option<Session> {
        let slots = self.slots();
        let slot = &slots[pane.index()];
        slot.session
            .clone()
            .filter(|session| slot.current == Some(navigation) && inside(session.root(), path))
    }

    /// Keep the session that the authorized retry `navigation` opened, unless a newer
    /// dispatch superseded it. Returns what the caller drops: that session, or a replaced one.
    fn install(&self, pane: PaneId, navigation: NavigationId, session: Session) -> Option<Session> {
        let mut slots = self.slots();
        let slot = &mut slots[pane.index()];
        if slot.current != Some(navigation) {
            return Some(session);
        }
        slot.session.replace(session)
    }

    /// `session` reported that it has ended.
    fn ended(&self, pane: PaneId, session: &Session) -> Option<Session> {
        let mut slots = self.slots();
        let slot = &mut slots[pane.index()];
        slot.session
            .take_if(|current| Arc::ptr_eq(current, session))
    }

    /// A live session of `pane` (or of either pane, for `None`) whose folder contains
    /// `path`, whatever navigation lists it: display hints and content reads of the rows
    /// that the authorized listing shows.
    pub(super) fn covering(&self, pane: Option<PaneId>, path: &Path) -> Option<Session> {
        let slots = self.slots();
        slots
            .iter()
            .enumerate()
            .filter(|(index, _)| pane.is_none_or(|pane| pane.index() == *index))
            .filter_map(|(_, slot)| slot.session.clone())
            .find(|session| inside(session.root(), path) && session.is_live())
    }

    /// `session`, of whichever pane, reported that it has ended.
    fn ended_anywhere(&self, session: &Session) -> Option<Session> {
        self.slots().iter_mut().find_map(|slot| {
            slot.session
                .take_if(|current| Arc::ptr_eq(current, session))
        })
    }

    /// Whether `path` lies below a folder of `pane` that a live session covers and the
    /// session lists it; `None` when no session covers it. Display only: the folder presence
    /// hint of a row that the authorized listing shows.
    pub(super) fn has_subfolders(
        &self,
        pane: PaneId,
        path: &Path,
        cancel: &Cancellation,
    ) -> Option<Result<bool, FsError>> {
        let session = self.covering(Some(pane), path)?;
        let mut present = false;
        let result = session.read_directory(path, cancel, &mut |entry| {
            present = matches!(
                entry.kind,
                midnight_core::EntryKind::Directory | midnight_core::EntryKind::DirectoryLink
            );
            !present
        });
        match result {
            Ok(()) => Some(Ok(present)),
            // Stopped at the first folder found.
            Err(_) if present => Some(Ok(true)),
            Err(SessionListingError::Failed(error) | SessionListingError::Outside(error)) => {
                Some(Err(error))
            }
            Err(SessionListingError::Ended) => {
                drop(self.ended_anywhere(&session));
                None
            }
        }
    }

    /// `pane` keeps `session`, as after its authorized retry (tests of its users).
    #[cfg(test)]
    pub(crate) fn authorized(pane: PaneId, session: Session) -> Self {
        let sessions = Self::default();
        drop(sessions.dispatched(pane, NavigationId(1), None, true));
        drop(sessions.install(pane, NavigationId(1), session));
        sessions
    }

    /// Every session, for the caller to drop at shutdown.
    pub(super) fn end_all(&self) -> Vec<Session> {
        self.slots()
            .iter_mut()
            .filter_map(|slot| slot.session.take())
            .collect()
    }
}

/// Reads of file content through the panes' live authorizations: after **Retry with
/// authorization** a viewer, thumbnail or other host read of a file inside the authorized
/// folder, which this process may not open itself, opens it through the authorization
/// helper (on Linux), which hands this process a read-only descriptor. The host reads it and
/// hands plugins only its content. Cloning shares the same sessions.
#[derive(Clone, Default)]
pub struct ElevatedReads(AuthorizedSessions);

impl ElevatedReads {
    pub(super) fn new(sessions: AuthorizedSessions) -> Self {
        Self(sessions)
    }

    /// Open the regular file `path` for reading through a live authorization whose folder
    /// contains it (of either pane). `None` when none does (or it has just ended): the
    /// caller's own denial stands. Call it only after this process's own open was denied,
    /// and from a worker thread: it waits for the helper.
    pub fn open_file(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Option<Result<std::fs::File, FsError>> {
        let session = self.0.covering(None, path)?;
        match session.open_file(path, cancel) {
            Ok(file) => Some(Ok(file)),
            Err(SessionListingError::Failed(error) | SessionListingError::Outside(error)) => {
                Some(Err(error))
            }
            Err(SessionListingError::Ended) => {
                drop(self.0.ended_anywhere(&session));
                None
            }
        }
    }

    /// Whether a live authorization's folder contains `path`. No I/O.
    pub fn covers(&self, path: &Path) -> bool {
        self.0.covering(None, path).is_some()
    }
}

/// How a pane's native listing reads its folder.
pub(super) struct Reader<'a> {
    /// The authorized retry's service, which opens a session.
    pub elevated: Option<&'a dyn ElevatedDirectoryService>,
    pub filesystem: &'a dyn FileSystem,
    pub sessions: &'a AuthorizedSessions,
    pub pane: PaneId,
    pub navigation: NavigationId,
    /// Set while, and once, the rows come from the authorization helper: the retry's, or the
    /// pane's session's. This process may not read the folder itself.
    pub authorized: &'a Cell<bool>,
}

impl Reader<'_> {
    /// Read `path`. An authorized retry asks for authorization and keeps its session for the
    /// pane. Otherwise the folder is read with this process's rights and, when that is denied
    /// before anything was listed and the pane's session covers `path`, through the session:
    /// a session that ended reports the original denial, which offers a retry as before; a
    /// folder the helper finds outside the authorized one is a denial of its own.
    pub(super) fn read(
        &self,
        path: &Path,
        cancel: &Cancellation,
        emit: &mut dyn FnMut(Entry) -> bool,
    ) -> Result<(), FsError> {
        if let Some(service) = self.elevated {
            self.authorized.set(true);
            let session = service.open_session(path, cancel, emit)?;
            if let Some(session) = session {
                drop(
                    self.sessions
                        .install(self.pane, self.navigation, Arc::from(session)),
                );
            }
            return Ok(());
        }
        let mut emitted = false;
        let denied = match self.filesystem.read_directory(path, cancel, &mut |entry| {
            emitted = true;
            emit(entry)
        }) {
            Err(error) if error.kind == std::io::ErrorKind::PermissionDenied && !emitted => error,
            other => return other,
        };
        let Some(session) = self.sessions.route(self.pane, self.navigation, path) else {
            return Err(denied);
        };
        self.authorized.set(true);
        match session.read_directory(path, cancel, emit) {
            Ok(()) => Ok(()),
            Err(SessionListingError::Failed(error)) => Err(error),
            Err(SessionListingError::Outside(error)) => {
                self.authorized.set(false);
                Err(error)
            }
            Err(SessionListingError::Ended) => {
                self.authorized.set(false);
                drop(self.sessions.ended(self.pane, &session));
                Err(denied)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    /// A session whose folder is `root`: it opens `root/file.txt` and refuses other files.
    struct Opens {
        root: std::path::PathBuf,
        live: AtomicBool,
        opened: AtomicUsize,
        file: std::path::PathBuf,
    }
    impl ElevatedListingSession for Opens {
        fn root(&self) -> &Path {
            &self.root
        }
        fn is_live(&self) -> bool {
            self.live.load(Ordering::Acquire)
        }
        fn read_directory(
            &self,
            _: &Path,
            _: &Cancellation,
            _: &mut dyn FnMut(Entry) -> bool,
        ) -> Result<(), SessionListingError> {
            Ok(())
        }
        fn open_file(
            &self,
            path: &Path,
            _: &Cancellation,
        ) -> Result<std::fs::File, SessionListingError> {
            self.opened.fetch_add(1, Ordering::AcqRel);
            if !self.is_live() {
                return Err(SessionListingError::Ended);
            }
            if path != self.root.join("file.txt") {
                return Err(SessionListingError::Outside(
                    FsError::outside_authorization(path, &self.root, ""),
                ));
            }
            std::fs::File::open(&self.file).map_err(|error| {
                SessionListingError::Failed(FsError::from_io("authorized file read", path, error))
            })
        }
    }

    /// Content reads use a live session of either pane whose folder contains the file;
    /// nothing else is asked, and a session that ended is forgotten.
    #[test]
    fn content_reads_use_a_live_session_that_covers_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("content");
        std::fs::write(&file, b"content").unwrap();
        let root = std::env::temp_dir().join("authorized");
        let session = Arc::new(Opens {
            root: root.clone(),
            live: AtomicBool::new(true),
            opened: AtomicUsize::new(0),
            file,
        });
        let reads = ElevatedReads::new(AuthorizedSessions::authorized(
            PaneId::Right,
            session.clone(),
        ));
        let cancel = Cancellation::default();
        assert!(reads.covers(&root.join("file.txt")));
        let mut text = String::new();
        std::io::Read::read_to_string(
            &mut reads
                .open_file(&root.join("file.txt"), &cancel)
                .unwrap()
                .unwrap(),
            &mut text,
        )
        .unwrap();
        assert_eq!(text, "content");
        let refused = reads
            .open_file(&root.join("link"), &cancel)
            .unwrap()
            .unwrap_err();
        assert!(refused.is_outside_authorization(), "{refused}");
        // Outside the folder by name: not asked at all.
        assert!(!reads.covers(&root.with_file_name("other").join("file.txt")));
        assert!(
            reads
                .open_file(&root.with_file_name("other").join("file.txt"), &cancel)
                .is_none()
        );
        assert_eq!(session.opened.load(Ordering::Acquire), 2);
        // A session that ended is not asked any more.
        session.live.store(false, Ordering::Release);
        assert!(!reads.covers(&root.join("file.txt")));
        assert!(reads.open_file(&root.join("file.txt"), &cancel).is_none());
        assert_eq!(session.opened.load(Ordering::Acquire), 2);
    }

    #[test]
    fn only_ordinary_names_below_the_authorized_folder_are_inside_it() {
        let root = std::env::temp_dir().join("authorized");
        assert!(inside(&root, &root));
        assert!(inside(&root, &root.join("a").join("b")));
        for outside in [
            root.parent().unwrap().to_owned(),
            root.join(".."),
            root.join("a").join("..").join(".."),
            root.with_file_name("authorized-sibling"),
            root.with_file_name("authorize"),
        ] {
            assert!(!inside(&root, &outside), "{}", outside.display());
        }
    }
}
