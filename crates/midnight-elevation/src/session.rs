//! The requester's side of an authorization session: one consent starts the helper, which
//! lists the authorized folder and then, without another prompt, that folder or folders
//! inside it, until the session ends. This side ends it a little before the helper would
//! (`MARGIN`), so a request never races the helper's own idle or lifetime limit.
use crate::{
    HelperDigest, cancelled, helper, native,
    protocol::{self, Failure, FailureKind, Request, WireEntry},
    trusted_helper,
};
use midnight_core::{
    Cancellation, ElevatedChangeSession, ElevatedListingSession, Entry, EntryId, EntryKind,
    FsError, SessionListingError,
};
use std::{
    ffi::OsStr,
    io,
    path::{Component, Path, PathBuf},
    sync::{Mutex, MutexGuard, TryLockError},
    time::{Duration, Instant, UNIX_EPOCH},
};

/// The operation of listing failures.
const OPERATION: &str = "authorized directory listing";
/// The operation of file opening failures.
const READ: &str = "authorized file read";

/// The helper's handle as a file, only when it is a regular file. The helper duplicated it
/// with read access only (`FILE_READ_DATA`, `FILE_READ_ATTRIBUTES`, `SYNCHRONIZE`).
#[cfg(windows)]
fn read_only_file(handle: std::os::windows::io::OwnedHandle) -> io::Result<std::fs::File> {
    let file = std::fs::File::from(handle);
    if !file.metadata()?.is_file() {
        return Err(protocol::invalid(
            "The authorization helper returned an unexpected file",
        ));
    }
    Ok(file)
}

/// The helper's descriptor as a file, only when it is a regular file open for reading only.
#[cfg(target_os = "linux")]
fn read_only_file(descriptor: std::os::fd::OwnedFd) -> io::Result<std::fs::File> {
    use std::os::fd::AsRawFd;
    // SAFETY: a query of an owned, open descriptor's status flags.
    let flags = unsafe { libc::fcntl(descriptor.as_raw_fd(), libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    let file = std::fs::File::from(descriptor);
    if flags & libc::O_ACCMODE != libc::O_RDONLY || !file.metadata()?.is_file() {
        return Err(protocol::invalid(
            "The authorization helper returned an unexpected file",
        ));
    }
    Ok(file)
}
/// How much earlier than the helper this side considers an idle or old session ended.
const MARGIN: Duration = Duration::from_secs(15);

/// Ask for authorization, list `path` and keep the session if the helper offers one.
pub(crate) fn open(
    path: &Path,
    cancel: &Cancellation,
    emit: &mut dyn FnMut(Entry) -> bool,
    shipped: Option<&HelperDigest>,
) -> io::Result<Option<Box<dyn ElevatedListingSession>>> {
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    if !path.is_absolute() {
        return Err(protocol::invalid("Directory path must be absolute"));
    }
    let helper = trusted_helper(shipped)?;
    // Measured before the consent prompt: the helper's lifetime starts later.
    let started = Instant::now();
    let request = Request::List(native::encode_path(path));
    let (connection, reply) = native::start(&helper, &request, cancel, shipped)?;
    let entries = reply.result.map_err(failure_error)?;
    emit_entries(path, entries, cancel, emit)?;
    if !reply.session {
        return Ok(None);
    }
    Ok(Some(Box::new(AuthorizedSession::new(
        path,
        connection,
        started + protocol::LIFETIME.saturating_sub(MARGIN),
        protocol::IDLE_TIMEOUT.saturating_sub(MARGIN),
    ))))
}

/// Ask for authorization to rename and delete items in `root` and the folders inside it,
/// and keep it as a change session.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn open_changes(
    root: &Path,
    cancel: &Cancellation,
    shipped: Option<&HelperDigest>,
) -> io::Result<Box<dyn ElevatedChangeSession>> {
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    if !root.is_absolute() {
        return Err(protocol::invalid("The authorized folder must be absolute"));
    }
    let helper = trusted_helper(shipped)?;
    let started = Instant::now();
    let request = Request::Change(native::encode_path(root));
    let (connection, reply) = native::start(&helper, &request, cancel, shipped)?;
    reply.result.map_err(failure_error)?;
    if !reply.session {
        return Err(io::Error::other(
            "The authorization helper did not keep the authorization.",
        ));
    }
    Ok(Box::new(ChangeSession {
        session: AuthorizedSession::new(
            root,
            connection,
            started + protocol::LIFETIME.saturating_sub(MARGIN),
            protocol::IDLE_TIMEOUT.saturating_sub(MARGIN),
        ),
    }))
}

/// A change session over an already connected helper, for in-process tests of both ends.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn connected_changes(
    root: &Path,
    connection: native::Connection,
) -> Box<dyn ElevatedChangeSession> {
    Box::new(ChangeSession {
        session: AuthorizedSession::new(
            root,
            connection,
            Instant::now() + protocol::LIFETIME,
            protocol::IDLE_TIMEOUT,
        ),
    })
}

/// A session over an already connected helper, for in-process tests of both ends.
#[cfg(test)]
pub(crate) fn connected(
    root: &Path,
    connection: native::Connection,
    idle: Duration,
) -> Box<dyn ElevatedListingSession> {
    Box::new(AuthorizedSession::new(
        root,
        connection,
        Instant::now() + protocol::LIFETIME,
        idle,
    ))
}

fn failure_error(failure: Failure) -> io::Error {
    io::Error::new(
        match failure.kind {
            FailureKind::Denied | FailureKind::Outside => io::ErrorKind::PermissionDenied,
            FailureKind::Other => io::ErrorKind::Other,
        },
        failure.message,
    )
}

/// Emit the helper's entries of `path`, refusing anything but a plain name.
fn emit_entries(
    path: &Path,
    entries: Vec<WireEntry>,
    cancel: &Cancellation,
    emit: &mut dyn FnMut(Entry) -> bool,
) -> io::Result<()> {
    for (index, wire) in entries.into_iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        let name = native::decode_path(&wire.name)?;
        let mut components = name.components();
        if !matches!(components.next(), Some(Component::Normal(_)))
            || components.next().is_some()
            || name.as_os_str().is_empty()
            || name.file_name() != Some(name.as_os_str())
        {
            return Err(protocol::invalid("Helper returned a non-basename entry"));
        }
        let kind = match wire.kind {
            0 => EntryKind::Directory,
            1 => EntryKind::DirectoryLink,
            2 => EntryKind::File,
            3 => EntryKind::Symlink,
            4 => EntryKind::Other,
            _ => return Err(protocol::invalid("Helper returned an unknown entry kind")),
        };
        let mut entry = Entry::new(EntryId(index as u64 + 1), path.join(name), kind);
        entry.kind = kind;
        entry.metadata.size = wire.size;
        entry.metadata.modified = wire.modified.and_then(|(seconds, nanos)| {
            if seconds >= 0 {
                UNIX_EPOCH.checked_add(Duration::new(seconds as u64, nanos))
            } else {
                UNIX_EPOCH
                    .checked_sub(Duration::from_secs(seconds.unsigned_abs()))
                    .and_then(|time| time.checked_add(Duration::from_nanos(u64::from(nanos))))
            }
        });
        entry.metadata.native_attributes = wire.native_attributes;
        entry.metadata.unix_mode = wire.unix_mode;
        if !emit(entry) {
            return Err(cancelled());
        }
    }
    Ok(())
}

struct State {
    /// `None` once the session ended.
    connection: Option<native::Connection>,
    idle_until: Instant,
}

/// A live session; dropping it closes the helper's channel, which ends the helper.
struct AuthorizedSession {
    root: PathBuf,
    expires: Instant,
    /// How long after a reply this side considers the session idle.
    idle: Duration,
    state: Mutex<State>,
}

impl AuthorizedSession {
    fn new(root: &Path, connection: native::Connection, expires: Instant, idle: Duration) -> Self {
        Self {
            root: root.to_owned(),
            expires,
            idle,
            state: Mutex::new(State {
                connection: Some(connection),
                idle_until: Instant::now() + idle,
            }),
        }
    }

    /// The state, with an idle or expired session ended.
    fn state(&self) -> MutexGuard<'_, State> {
        self.expire(self.state.lock().unwrap_or_else(|error| error.into_inner()))
    }

    fn expire<'a>(&self, mut state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        let now = Instant::now();
        if now >= self.expires || now >= state.idle_until {
            state.connection = None;
        }
        state
    }
}

/// A change session: the same channel and limits as a listing session, other requests.
struct ChangeSession {
    session: AuthorizedSession,
}

/// The operation of change session failures.
const CHANGE: &str = "change with root permission";

impl ChangeSession {
    /// Send `request` about `path` and wait for its reply.
    fn change(&self, path: &Path, request: Request, cancel: &Cancellation) -> Result<(), FsError> {
        let failed = |error| FsError::from_io(CHANGE, path, error);
        if cancel.is_cancelled() {
            return Err(failed(cancelled()));
        }
        let folder = path.parent().unwrap_or(path);
        if !helper::within_by_name(&self.session.root, folder) {
            return Err(FsError::outside_authorization(path, &self.session.root, ""));
        }
        let mut state = self.session.state();
        let Some(connection) = state.connection.as_mut() else {
            return Err(failed(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "The root permission for this folder has ended.",
            )));
        };
        let reply = match connection.exchange(&request, cancel) {
            Ok(reply) => reply,
            Err(error) => {
                // Out of step or gone: the session ends, and so may the change.
                state.connection = None;
                return Err(failed(io::Error::new(
                    error.kind(),
                    format!("The change may be incomplete: {error}"),
                )));
            }
        };
        if reply.session {
            state.idle_until = Instant::now() + self.session.idle;
        } else {
            state.connection = None;
        }
        drop(state);
        match reply.result {
            Ok(_) => Ok(()),
            Err(failure) if failure.kind == FailureKind::Outside => Err(
                FsError::outside_authorization(path, &self.session.root, &failure.message),
            ),
            Err(failure) => Err(failed(failure_error(failure))),
        }
    }
}

/// The folder and name of the item `path`, as the helper takes them.
fn split(path: &Path) -> io::Result<(Vec<u8>, Vec<u8>)> {
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) if path.is_absolute() => Ok((
            native::encode_path(folder),
            native::encode_path(Path::new(name)),
        )),
        _ => Err(protocol::invalid("Not an item in a folder")),
    }
}

impl ElevatedChangeSession for ChangeSession {
    fn root(&self) -> &Path {
        &self.session.root
    }

    fn is_live(&self) -> bool {
        self.session.is_live()
    }

    fn rename(&self, path: &Path, new_name: &OsStr, cancel: &Cancellation) -> Result<(), FsError> {
        let (folder, from) = split(path).map_err(|error| FsError::from_io(CHANGE, path, error))?;
        let to = native::encode_path(Path::new(new_name));
        self.change(path, Request::Rename { folder, from, to }, cancel)
    }

    fn delete(&self, path: &Path, cancel: &Cancellation) -> Result<(), FsError> {
        let (folder, name) = split(path).map_err(|error| FsError::from_io(CHANGE, path, error))?;
        self.change(path, Request::Delete { folder, name }, cancel)
    }
}

impl ElevatedListingSession for AuthorizedSession {
    fn root(&self) -> &Path {
        &self.root
    }

    /// Never waits: a session that is listing right now is live. It only reads the clock
    /// and never closes the channel itself (closing waits up to the helper's close grace):
    /// callers ask this under their own locks, and an expired channel is closed by the
    /// session's next request or when the session is dropped.
    fn is_live(&self) -> bool {
        let state = match self.state.try_lock() {
            Ok(state) => state,
            Err(TryLockError::Poisoned(error)) => error.into_inner(),
            Err(TryLockError::WouldBlock) => return true,
        };
        let now = Instant::now();
        state.connection.is_some() && now < self.expires && now < state.idle_until
    }

    fn read_directory(
        &self,
        path: &Path,
        cancel: &Cancellation,
        emit: &mut dyn FnMut(Entry) -> bool,
    ) -> Result<(), SessionListingError> {
        let failed = |error| SessionListingError::Failed(FsError::from_io(OPERATION, path, error));
        if cancel.is_cancelled() {
            return Err(failed(cancelled()));
        }
        // The helper decides again on the folder it opens; this spares it a request.
        if !helper::within_by_name(&self.root, path) {
            return Err(SessionListingError::Outside(
                FsError::outside_authorization(path, &self.root, ""),
            ));
        }
        let mut state = self.state();
        let Some(connection) = state.connection.as_mut() else {
            return Err(SessionListingError::Ended);
        };
        let request = Request::List(native::encode_path(path));
        let Ok(reply) = connection.exchange(&request, cancel) else {
            // The channel is out of step or gone (also after a cancellation whose reply did
            // not arrive within the grace): the session ends.
            state.connection = None;
            return Err(SessionListingError::Ended);
        };
        if reply.session {
            state.idle_until = Instant::now() + self.idle;
        } else {
            state.connection = None;
        }
        drop(state);
        match reply.result {
            Ok(entries) => emit_entries(path, entries, cancel, emit).map_err(failed),
            Err(failure) if failure.kind == FailureKind::Outside => {
                Err(SessionListingError::Outside(
                    FsError::outside_authorization(path, &self.root, &failure.message),
                ))
            }
            Err(failure) => Err(failed(failure_error(failure))),
        }
    }

    fn open_file(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<std::fs::File, SessionListingError> {
        let failed = |error| SessionListingError::Failed(FsError::from_io(READ, path, error));
        if cancel.is_cancelled() {
            return Err(failed(cancelled()));
        }
        if path == self.root || !helper::within_by_name(&self.root, path) {
            return Err(SessionListingError::Outside(
                FsError::outside_authorization(path, &self.root, ""),
            ));
        }
        let mut state = self.state();
        let Some(connection) = state.connection.as_mut() else {
            return Err(SessionListingError::Ended);
        };
        let request = Request::Open(native::encode_path(path));
        let Ok(reply) = connection.exchange(&request, cancel) else {
            state.connection = None;
            return Err(SessionListingError::Ended);
        };
        #[cfg(target_os = "linux")]
        let received = |connection: &mut native::Connection| connection.receive_descriptor();
        #[cfg(windows)]
        let received = |connection: &mut native::Connection| connection.receive_handle();
        let descriptor = match &reply.result {
            // The descriptor or handle follows the reply; a channel that loses it is out of
            // step.
            Ok(_) => match received(connection) {
                Ok(descriptor) => Some(descriptor),
                Err(_) => {
                    state.connection = None;
                    return Err(SessionListingError::Ended);
                }
            },
            Err(_) => None,
        };
        if reply.session {
            state.idle_until = Instant::now() + self.idle;
        } else {
            state.connection = None;
        }
        drop(state);
        match (reply.result, descriptor) {
            (Ok(_), Some(descriptor)) => read_only_file(descriptor).map_err(failed),
            (Err(failure), _) if failure.kind == FailureKind::Outside => {
                Err(SessionListingError::Outside(
                    FsError::outside_authorization(path, &self.root, &failure.message),
                ))
            }
            (Err(failure), _) => Err(failed(failure_error(failure))),
            (Ok(_), None) => Err(SessionListingError::Ended),
        }
    }
}
