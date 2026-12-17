//! The privileged side of an authorization session. The first request names the folder that
//! the user authorized; later requests are served only for that folder or a folder inside it,
//! and nothing else. Containment is decided twice: by name, before anything is opened, and on
//! the opened folder's final location, so a link, junction or mount point inside the folder
//! cannot lead elsewhere. Folders are listed from enumeration metadata through the open
//! handle. A listing session also opens a regular file inside the authorized folder for
//! reading (`Open`), checked the same way on the opened file's folder, and hands the
//! requester a read-only descriptor (Linux) or handle (Windows); the helper itself never
//! reads a file. The process has no plugin or shell entry point.
//!
//! A change session (Linux) begins with `Change` instead: it lists nothing, and renames or
//! deletes only items named by a plain name in a folder that it covers, through that folder's
//! open descriptor (`native::rename_in`, `native::delete_in`).
use crate::{
    native,
    protocol::{self, Failure, FailureKind, Reply, Request, WireEntry},
};
use midnight_core::Cancellation;
use std::{
    fmt, io,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

/// How long a session waits and lives (`protocol`); tests shorten them.
pub(crate) struct Limits {
    pub request: Duration,
    pub idle: Duration,
    pub lifetime: Duration,
}
impl Limits {
    pub(crate) const SESSION: Self = Self {
        request: protocol::REQUEST_TIMEOUT,
        idle: protocol::IDLE_TIMEOUT,
        lifetime: protocol::LIFETIME,
    };
}

/// The authorized folder: as requested, where the system resolved it, and where that is
/// when the requested path led elsewhere (a link): then no file is opened.
struct Root {
    requested: PathBuf,
    location: native::Location,
    elsewhere: Option<String>,
}

impl Root {
    fn new(requested: PathBuf, directory: &native::Directory) -> io::Result<Self> {
        let location = directory.location()?;
        let elsewhere = reached_elsewhere(directory, &location, &requested);
        Ok(Self {
            requested,
            location,
            elsewhere,
        })
    }
}

/// Where the folder opened for `requested` resolved, when that is not `requested` itself.
#[cfg(target_os = "linux")]
fn reached_elsewhere(
    _: &native::Directory,
    location: &native::Location,
    requested: &Path,
) -> Option<String> {
    (location.path() != requested).then(|| location.path().display().to_string())
}

/// See the Linux variant; a final path that cannot be read counts as elsewhere.
#[cfg(windows)]
fn reached_elsewhere(
    directory: &native::Directory,
    _: &native::Location,
    requested: &Path,
) -> Option<String> {
    directory
        .reached_elsewhere(requested)
        .unwrap_or_else(|_| Some("a location that cannot be determined".into()))
}

/// One session's state: no folder until the first listing (or change request) succeeded.
#[derive(Default)]
pub(crate) struct Session {
    root: Option<Root>,
    /// A change session: it renames and deletes, and lists nothing.
    changes: bool,
    /// The file that the last `Open` opened, handed to the requester after the reply.
    opened: Option<native::Opened>,
    /// The account that asked for the authorization, for whom files are opened: its user ID
    /// (`PKEXEC_UID`, Linux) or an identification token of the requester (Windows); `None`
    /// opens no file.
    invoker: Option<native::Invoker>,
}

/// A request for a folder that is not the authorized folder or inside it.
#[derive(Debug)]
struct Outside;
impl fmt::Display for Outside {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("The folder is not the authorized folder or inside it.")
    }
}
impl std::error::Error for Outside {}
fn outside() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, Outside)
}
/// Whether `path` names `root` or a folder below it through ordinary names only: no `.` or
/// `..`, no other drive, share or prefix. Names are compared exactly, as the requester's
/// routing compares them.
pub(crate) fn within_by_name(root: &Path, path: &Path) -> bool {
    let mut names = path.components();
    for expected in root.components() {
        if names.next() != Some(expected) {
            return false;
        }
    }
    names.all(|name| matches!(name, Component::Normal(_)))
}

/// A request that this session's kind does not serve.
fn wrong_kind() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "This authorization does not cover that operation.",
    )
}

/// The failure that a reply carries for `error`.
fn failure(error: io::Error) -> Failure {
    Failure {
        kind: if error.get_ref().is_some_and(|inner| inner.is::<Outside>()) {
            FailureKind::Outside
        } else if error.kind() == io::ErrorKind::PermissionDenied {
            FailureKind::Denied
        } else {
            FailureKind::Other
        },
        message: error.to_string().chars().take(2048).collect(),
    }
}

impl Session {
    /// Whether the first listing established the session.
    pub(crate) fn established(&self) -> bool {
        self.root.is_some()
    }

    /// Serve one request other than `Close`.
    pub(crate) fn serve(&mut self, request: Request, cancel: &Cancellation) -> Reply {
        let result = match request {
            Request::List(path) if !self.changes => return self.list(&path, cancel),
            Request::Open(path) if !self.changes && self.established() => {
                self.open_file(&path).map(|file| {
                    self.opened = Some(file);
                    Vec::new()
                })
            }
            Request::Change(path) if !self.established() => {
                self.begin_changes(&path).map(|()| Vec::new())
            }
            Request::Rename { folder, from, to } if self.changes => self
                .changed_folder(&folder)
                .and_then(|directory| native::rename_in(&directory, &from, &to))
                .map(|()| Vec::new()),
            Request::Delete { folder, name } if self.changes => self
                .changed_folder(&folder)
                .and_then(|directory| native::delete_in(&directory, &name, cancel))
                .map(|()| Vec::new()),
            _ => Err(wrong_kind()),
        };
        Reply {
            session: self.established(),
            result: result.map_err(failure),
        }
    }

    /// Make the folder named by `path` the change session's root.
    fn begin_changes(&mut self, path: &[u8]) -> io::Result<()> {
        if !cfg!(target_os = "linux") {
            return Err(wrong_kind());
        }
        let path = native::decode_path(path)?;
        if !path.is_absolute() {
            return Err(protocol::invalid("The authorized folder must be absolute"));
        }
        let directory = native::open_directory(&path)?;
        self.root = Some(Root::new(path, &directory)?);
        self.changes = true;
        Ok(())
    }

    /// The folder named by `path`, opened, when the change session covers it.
    fn changed_folder(&self, path: &[u8]) -> io::Result<native::Directory> {
        let root = self.root.as_ref().ok_or_else(wrong_kind)?;
        let path = native::decode_path(path)?;
        if !path.is_absolute() || !within_by_name(&root.requested, &path) {
            return Err(outside());
        }
        let directory = native::open_directory(&path)?;
        if !root.location.contains(&directory.location()?) {
            return Err(outside());
        }
        Ok(directory)
    }

    /// Open the regular file named by `path` for reading, when the listing session covers it:
    /// by name before anything is opened, then on its opened folder's location (a link inside
    /// the folder that leads out of it, or a folder on another mount, is outside), and only
    /// in a session whose folder was not itself reached through a link: the user consented
    /// to the folder whose name the prompt's notice showed, not to wherever a link leads.
    fn open_file(&self, path: &[u8]) -> io::Result<native::Opened> {
        let root = self.root.as_ref().ok_or_else(wrong_kind)?;
        let invoker = self.invoker.as_ref().ok_or_else(wrong_kind)?;
        if let Some(target) = &root.elsewhere {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "The authorized folder is a link to {target}; files are not opened \
                     through a link's authorization."
                ),
            ));
        }
        let path = native::decode_path(path)?;
        if !path.is_absolute() || path == root.requested || !within_by_name(&root.requested, &path)
        {
            return Err(outside());
        }
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(outside());
        };
        let directory = native::open_file_folder(folder)?;
        if !root.location.contains(&directory.location()?) {
            return Err(outside());
        }
        #[cfg(target_os = "linux")]
        return native::open_file_in(
            &directory,
            std::os::unix::ffi::OsStrExt::as_bytes(name),
            *invoker,
        );
        #[cfg(windows)]
        return native::open_file_in(&directory, &native::encode_path(Path::new(name)), invoker);
    }

    /// A session that opens files on behalf of the account `invoker`; a session without
    /// one opens no file.
    pub(crate) fn for_invoker(invoker: native::Invoker) -> Self {
        Self {
            invoker: Some(invoker),
            ..Self::default()
        }
    }

    /// The file that the last request opened, to send after its reply.
    pub(crate) fn take_opened(&mut self) -> Option<native::Opened> {
        self.opened.take()
    }

    /// List the folder named by the native `path`. The first successful listing makes its
    /// folder the session's root, if the system can tell where that folder is.
    pub(crate) fn list(&mut self, path: &[u8], cancel: &Cancellation) -> Reply {
        let result = self.collect(path, cancel).map_err(failure);
        Reply {
            session: self.established(),
            result,
        }
    }

    fn collect(&mut self, path: &[u8], cancel: &Cancellation) -> io::Result<Vec<WireEntry>> {
        if cancel.is_cancelled() {
            return Err(crate::cancelled());
        }
        let path = native::decode_path(path)?;
        if !path.is_absolute() {
            return Err(protocol::invalid("Listing path must be absolute"));
        }
        if let Some(root) = &self.root
            && !within_by_name(&root.requested, &path)
        {
            return Err(outside());
        }
        let directory = native::open_directory(&path)?;
        if let Some(root) = &self.root {
            if !root.location.contains(&directory.location()?) {
                return Err(outside());
            }
            return native::list_directory(&directory, cancel);
        }
        let entries = native::list_directory(&directory, cancel)?;
        // Without a known location the first listing stays a single one.
        if let Ok(root) = Root::new(path, &directory) {
            self.root = Some(root);
        }
        Ok(entries)
    }
}

/// The entries of one reply, within the protocol's bounds.
#[derive(Default)]
pub(crate) struct Entries {
    entries: Vec<WireEntry>,
    bytes: usize,
}
impl Entries {
    pub(crate) fn push(&mut self, entry: WireEntry) -> io::Result<()> {
        self.bytes = self.bytes.saturating_add(entry.name.len() + 64);
        if self.entries.len() >= protocol::MAX_ENTRIES || self.bytes > protocol::MAX_FRAME - 1024 {
            return Err(protocol::invalid(
                "Directory exceeds elevated listing limits",
            ));
        }
        self.entries.push(entry);
        Ok(())
    }
    pub(crate) fn into_vec(self) -> Vec<WireEntry> {
        self.entries
    }
}

/// The helper's authenticated channel to its requester.
pub(crate) trait Requester: Read + Write {
    /// Watches the requester while a folder is listed.
    type Watch;
    /// Bound the following reads and writes by `deadline`.
    fn set_deadline(&mut self, deadline: Instant);
    /// End this process if the requester exits, closes the channel or sends anything, or
    /// `deadline` passes, until the returned watch is dropped. Ending the process also ends
    /// a native directory read that is stuck.
    fn watch(&self, deadline: Instant, cancel: &Cancellation) -> io::Result<Self::Watch>;
    /// Hand the requester an open descriptor after the reply that announced it (Linux).
    #[cfg(target_os = "linux")]
    fn send_descriptor(&mut self, descriptor: std::os::fd::BorrowedFd<'_>) -> io::Result<()>;
    /// The account that asked for the authorization (`PKEXEC_UID`, Linux).
    #[cfg(target_os = "linux")]
    fn invoker(&self) -> u32;
    /// Hand the requester a read-only duplicate of `file` after the reply that announced it
    /// (Windows).
    #[cfg(windows)]
    fn send_handle(&mut self, file: &native::Opened) -> io::Result<()>;
    /// An identification token of the requesting account, when the helper may query it
    /// (Windows).
    #[cfg(windows)]
    fn invoker(&self) -> Option<native::Invoker>;
}

/// Serve the session's requests until the requester closes it or disconnects, it stays idle
/// for `limits.idle`, or `limits.lifetime` since `started` passes. `first` bounds the first
/// exchange; a failed first listing ends the session.
pub(crate) fn serve_session(
    requester: &mut impl Requester,
    started: Instant,
    first: Instant,
    limits: &Limits,
) -> io::Result<()> {
    let end = started + limits.lifetime;
    #[cfg(target_os = "linux")]
    let mut session = Session::for_invoker(requester.invoker());
    #[cfg(windows)]
    let mut session = requester
        .invoker()
        .map_or_else(Session::default, Session::for_invoker);
    let cancel = Cancellation::default();
    let mut wait = first.min(end);
    loop {
        requester.set_deadline(wait);
        let request = match protocol::read_request(requester) {
            Ok(Request::Close) => return Ok(()),
            Ok(request) => request,
            // Between requests, a requester that left or an idle or expired session ends it.
            Err(error)
                if session.established()
                    && matches!(
                        error.kind(),
                        io::ErrorKind::UnexpectedEof | io::ErrorKind::TimedOut
                    ) =>
            {
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        let deadline = if session.established() {
            (Instant::now() + limits.request).min(end)
        } else {
            wait
        };
        requester.set_deadline(deadline);
        // A change that the requester gives up on ends this process with it; what it already
        // changed stays changed, as after any interrupted delete.
        let watch = requester.watch(deadline, &cancel)?;
        let reply = session.serve(request, &cancel);
        // Stop watching before the reply is written: afterwards the requester may close.
        drop(watch);
        protocol::write_reply(requester, &reply)?;
        // An opened file follows its reply; the descriptor is closed here once sent.
        #[cfg(target_os = "linux")]
        if let Some(file) = session.take_opened() {
            requester.send_descriptor(std::os::fd::AsFd::as_fd(&file))?;
        }
        #[cfg(windows)]
        if let Some(file) = session.take_opened() {
            requester.send_handle(&file)?;
        }
        if !reply.session {
            return Ok(());
        }
        wait = (Instant::now() + limits.idle).min(end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn containment_by_name_accepts_the_root_and_ordinary_names_below_it() {
        let root = if cfg!(windows) {
            Path::new(r"C:\Users\other")
        } else {
            Path::new("/home/other")
        };
        assert!(within_by_name(root, root));
        assert!(within_by_name(root, &root.join("child")));
        assert!(within_by_name(root, &root.join("child").join("grandchild")));
        assert!(within_by_name(
            root,
            &root.join("child").join(".").join("x")
        ));
        for refused in [
            root.join(".."),
            root.join("child").join("..").join(".."),
            root.join("..").join("other").join("child"),
            root.parent().unwrap().to_owned(),
            root.with_file_name("other-sibling"),
            root.with_file_name("othe"),
        ] {
            assert!(!within_by_name(root, &refused), "{}", refused.display());
        }
        if cfg!(windows) {
            for refused in [
                r"D:\Users\other\child",
                r"\\server\share\Users\other",
                r"\\?\C:\Users\other\child",
                r"c:\users\other\child",
            ] {
                assert!(!within_by_name(root, Path::new(refused)), "{refused}");
            }
        } else {
            assert!(!within_by_name(root, Path::new("other/child")));
        }
    }
}
