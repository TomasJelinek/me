//! Private terminal requests. Some terminals rewrite their command's arguments: Ptyxis
//! expands `$NAME` and `${NAME}` in every one, systemd style. So the wrapper script and
//! each launch's data are files in the account's private runtime folder
//! (`$XDG_RUNTIME_DIR/midnight-explorer/terminal`), and the terminal receives only
//! fixed options and paths made of characters no terminal reinterprets.
use rustix::{
    fs::{self as native, AtFlags, Dir, Mode, OFlags},
    io::Errno,
    process::geteuid,
};
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Read, Write},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// The constant wrapper: it reads its data, then sets the prompt and opens the shell.
pub(crate) const WRAPPER: &str = concat!(
    include_str!("terminal_request.sh"),
    include_str!("terminal_prompt.sh"),
);
/// The first line of a request file; the wrapper refuses any other.
const HEADER: &[u8] = b"midnight-terminal-request-1\n";
/// A request older than this was never read (its terminal did not start, or sudo's
/// password prompt was abandoned); the next launch deletes it.
pub(crate) const STALE_REQUEST: Duration = Duration::from_secs(30 * 60);
/// At most this many folder entries are examined for stale requests per launch.
const SCANNED_ENTRIES: usize = 1024;
const REQUEST_PREFIX: &str = "request-";
const TEMPORARY_PREFIX: &str = ".wrapper-";
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// What the wrapper does, with the data it needs.
#[derive(Debug)]
pub(crate) enum TerminalPayload {
    /// Open `shell` interactively.
    Shell { shell: PathBuf },
    /// Evaluate the submitted `command`, then open `shell`.
    Command { command: String, shell: PathBuf },
    /// Run the executable `program` without arguments, then open `shell`.
    Program { program: PathBuf, shell: PathBuf },
    /// Replace the wrapper with `arguments[0]`, given the rest as its arguments.
    Run { arguments: Vec<OsString> },
}

impl TerminalPayload {
    /// The wrapper's MODE FIELD... data.
    pub(crate) fn fields(&self) -> Vec<&OsStr> {
        match self {
            Self::Shell { shell } => vec![OsStr::new("shell"), shell.as_os_str()],
            Self::Command { command, shell } => vec![
                OsStr::new("command"),
                OsStr::new(command),
                shell.as_os_str(),
            ],
            Self::Program { program, shell } => vec![
                OsStr::new("program"),
                program.as_os_str(),
                shell.as_os_str(),
            ],
            Self::Run { arguments } => std::iter::once(OsStr::new("run"))
                .chain(arguments.iter().map(OsString::as_os_str))
                .collect(),
        }
    }
}

/// True for an absolute path of only ASCII letters, digits, `/`, `.`, `_` and `-`:
/// no terminal expands, splits or unescapes such an argument.
pub(crate) fn is_plain_argument(argument: &OsStr) -> bool {
    argument.as_bytes().first() == Some(&b'/')
        && argument
            .as_bytes()
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._-".contains(byte))
}

/// The request file's content: the header, then one line per field with every byte
/// as a three-digit octal escape, which the wrapper decodes with `printf`.
pub(crate) fn encode_request<'a>(fields: impl IntoIterator<Item = &'a OsStr>) -> Vec<u8> {
    let mut content = HEADER.to_vec();
    for field in fields {
        for byte in field.as_bytes() {
            let digit = |shift: u8| b'0' + ((byte >> shift) & 7);
            content.extend_from_slice(&[b'\\', digit(6), digit(3), digit(0)]);
        }
        content.push(b'\n');
    }
    content
}

/// The account's private terminal folder, opened without following links below the
/// runtime folder and verified to be its own and mode 0700.
pub(crate) struct TerminalStaging {
    directory: File,
    path: PathBuf,
}

impl TerminalStaging {
    /// The folder below `$XDG_RUNTIME_DIR`, or `None` when that is unset or unusable;
    /// the launch then passes its data as arguments.
    pub(crate) fn current() -> Option<Self> {
        Self::open(Path::new(&std::env::var_os("XDG_RUNTIME_DIR")?)).ok()
    }

    /// `base/midnight-explorer/terminal`, creating the two folders mode 0700. `base` must
    /// be a plain absolute path (see `is_plain_argument`), owned by this account and
    /// not writable by others.
    pub(crate) fn open(base: &Path) -> io::Result<Self> {
        let path = base.join("midnight-explorer").join("terminal");
        if !is_plain_argument(path.as_os_str()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The runtime folder's path has characters a terminal could rewrite.",
            ));
        }
        let base = File::from(native::open(
            base,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        owned(&base, 0o022, "The runtime folder is not private.")?;
        let application = private_folder(&base, "midnight-explorer")?;
        let directory = private_folder(&application, "terminal")?;
        Ok(Self { directory, path })
    }

    /// The path of the wrapper script, written (atomically, mode 0600) unless the
    /// folder already holds it unchanged. Its name carries a hash of its content, so
    /// different versions of the application never replace each other's wrapper.
    pub(crate) fn wrapper(&self) -> io::Result<PathBuf> {
        let name = wrapper_name();
        if !self.holds(&name, WRAPPER.as_bytes()) {
            let temporary = format!(
                "{TEMPORARY_PREFIX}{}-{}.tmp",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            );
            let mut file = self.create(&temporary)?;
            let published = file.write_all(WRAPPER.as_bytes()).and_then(|()| {
                native::renameat(&self.directory, &temporary, &self.directory, &name)
                    .map_err(io::Error::from)
            });
            if published.is_err() {
                let _ = native::unlinkat(&self.directory, &temporary, AtFlags::empty());
            }
            published?;
        }
        Ok(self.path.join(name))
    }

    /// A new request file (mode 0600, never an existing name) holding `fields`, after
    /// deleting stale requests. The wrapper deletes it as soon as it has read it.
    pub(crate) fn request<'a>(
        &self,
        fields: impl IntoIterator<Item = &'a OsStr>,
    ) -> io::Result<PathBuf> {
        self.remove_stale(SystemTime::now());
        let content = encode_request(fields);
        for _ in 0..64 {
            let name = format!(
                "{REQUEST_PREFIX}{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            );
            let mut file = match self.create(&name) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                created => created?,
            };
            if let Err(error) = file.write_all(&content) {
                let _ = native::unlinkat(&self.directory, &name, AtFlags::empty());
                return Err(error);
            }
            return Ok(self.path.join(name));
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    /// Delete the request at `path` that no terminal will read.
    pub(crate) fn discard(&self, path: &Path) {
        if let Some(name) = path.file_name()
            && path.parent() == Some(self.path.as_path())
        {
            let _ = native::unlinkat(&self.directory, name, AtFlags::empty());
        }
    }

    /// Delete requests and interrupted wrapper copies last changed before
    /// `now - STALE_REQUEST`. Folders and other names are left alone.
    pub(crate) fn remove_stale(&self, now: SystemTime) {
        let Some(limit) = now
            .checked_sub(STALE_REQUEST)
            .and_then(|limit| limit.duration_since(UNIX_EPOCH).ok())
        else {
            return;
        };
        let Ok(entries) = Dir::read_from(&self.directory) else {
            return;
        };
        for entry in entries.take(SCANNED_ENTRIES).flatten() {
            let name = entry.file_name();
            let bytes = name.to_bytes();
            if !bytes.starts_with(REQUEST_PREFIX.as_bytes())
                && !bytes.starts_with(TEMPORARY_PREFIX.as_bytes())
            {
                continue;
            }
            let Ok(status) = native::statat(&self.directory, name, AtFlags::SYMLINK_NOFOLLOW)
            else {
                continue;
            };
            let directory = native::FileType::from_raw_mode(status.st_mode).is_dir();
            if !directory && i128::from(status.st_mtime) < i128::from(limit.as_secs()) {
                let _ = native::unlinkat(&self.directory, name, AtFlags::empty());
            }
        }
    }

    fn create(&self, name: &str) -> io::Result<File> {
        Ok(File::from(native::openat(
            &self.directory,
            name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )?))
    }

    /// True when `name` is this account's private regular file holding exactly `expected`.
    fn holds(&self, name: &str, expected: &[u8]) -> bool {
        let Ok(file) = native::openat(
            &self.directory,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC,
            Mode::empty(),
        ) else {
            return false;
        };
        let file = File::from(file);
        let private = file.metadata().is_ok_and(|metadata| {
            metadata.is_file()
                && metadata.uid() == geteuid().as_raw()
                && metadata.mode() & 0o077 == 0
        });
        let mut content = Vec::with_capacity(expected.len() + 1);
        private
            && file
                .take(expected.len() as u64 + 1)
                .read_to_end(&mut content)
                .is_ok()
            && content == expected
    }
}

/// `wrapper-<FNV-1a of its content>.sh`.
pub(crate) fn wrapper_name() -> String {
    let hash = WRAPPER
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("wrapper-{hash:016x}.sh")
}

/// `name` in `parent`, created mode 0700 when missing, never through a link, and
/// required to be this account's own with no access for others.
fn private_folder(parent: &File, name: &str) -> io::Result<File> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let directory = match native::openat(parent, name, flags, Mode::empty()) {
        Err(Errno::NOENT) => {
            match native::mkdirat(parent, name, Mode::RWXU) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(error) => return Err(error.into()),
            }
            native::openat(parent, name, flags, Mode::empty())?
        }
        opened => opened?,
    };
    let directory = File::from(directory);
    owned(
        &directory,
        0o077,
        "The private terminal folder is not private.",
    )?;
    Ok(directory)
}

fn owned(directory: &File, forbidden: u32, message: &'static str) -> io::Result<()> {
    let metadata = directory.metadata()?;
    if metadata.uid() != geteuid().as_raw() || metadata.mode() & forbidden != 0 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, message));
    }
    Ok(())
}
