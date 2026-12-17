//! The installation folder: whether this copy can update itself, the `.update` work
//! folder inside it, the instance lock, the staged release and the update markers.
//!
//! Layout of `<installation>/.update/`:
//! - `instances.lock`: every running copy holds a shared lock; the updater waits for an
//!   exclusive one, so no copy runs from the folder while its files move.
//! - `staging/<release folder>/`: the verified new version, `staging/ready.json` names it.
//! - `backup/`: the previous version's files while the new one proves it starts.
//! - `failed/`: a new version's files after a rollback, removed at the next start.
//! - `updater/`: a copy of the previous executable that runs the swap.
//! - `pending.json`, `confirmed`, `result.json`, `update.log`: see `apply`.
use crate::{
    archive::{BUILD_INFO, BuildInfo},
    release::Platform,
};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub const WORK_FOLDER: &str = ".update";

/// Where the running copy is installed and whether it can replace itself.
#[derive(Clone, Debug)]
pub struct Installation {
    pub folder: PathBuf,
    pub build: BuildInfo,
}

/// Why this copy cannot install an update itself; the release page is offered instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotUpdatable {
    /// No `BUILD-INFO.json` beside the executable: a development build or a package
    /// that another installer manages.
    NotAReleaseFolder,
    /// `BUILD-INFO.json` names another target or executable.
    Mismatch(String),
    /// The folder cannot be changed by this user (installed by an administrator).
    ReadOnly(PathBuf),
    /// A package manager installed this copy ([`PACKAGE_MARKER`] beside the executable):
    /// `deb`, `rpm`, `appimage`, or `unknown` for a marker that cannot be read. Only that
    /// package manager (or a new AppImage) replaces it.
    PackageManaged(String),
}

impl std::fmt::Display for NotUpdatable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotAReleaseFolder => write!(
                f,
                "This copy is not an extracted release folder, so it cannot update itself."
            ),
            Self::Mismatch(detail) => write!(f, "This copy cannot update itself: {detail}"),
            Self::ReadOnly(folder) => write!(
                f,
                "This copy is installed in a folder you cannot change ({}). Download the new version from the release page, or ask an administrator to replace it.",
                folder.display()
            ),
            Self::PackageManaged(manager) => match manager.as_str() {
                "deb" => write!(
                    f,
                    "This copy was installed by the Midnight Explorer .deb package, so your package manager updates it: download the new version's .deb from the release page and install it with apt."
                ),
                "rpm" => write!(
                    f,
                    "This copy was installed by the Midnight Explorer .rpm package, so your package manager updates it: download the new version's .rpm from the release page and install it with dnf or zypper."
                ),
                "appimage" => write!(
                    f,
                    "This copy runs from an AppImage, which does not update itself: download the new version's AppImage from the release page and use it instead of this one."
                ),
                _ => write!(
                    f,
                    "This copy was installed by a package manager, which updates it. Download the new version from the release page."
                ),
            },
        }
    }
}

/// The marker that the `.deb`, `.rpm` and AppImage packages (`scripts/package-linux.py`)
/// put beside the executable: `{"schema": 1, "manager": "deb" | "rpm" | "appimage", ...}`.
/// Such a copy never updates itself, and no update work folder is made in it.
pub const PACKAGE_MARKER: &str = "package-manager.json";

/// The package manager that the marker in `folder` names; `unknown` for a marker that is
/// not a small regular file with a plain `manager` name. `None` without a marker.
pub fn package_manager(folder: &Path) -> Option<String> {
    use std::io::Read;
    let path = folder.join(PACKAGE_MARKER);
    let metadata = fs::symlink_metadata(&path).ok()?;
    let unknown = || Some("unknown".to_string());
    if !metadata.is_file() || metadata.len() > 4096 {
        return unknown();
    }
    let mut text = Vec::new();
    if File::open(&path)
        .and_then(|file| file.take(4097).read_to_end(&mut text))
        .is_err()
    {
        return unknown();
    }
    let manager = serde_json::from_slice::<serde_json::Value>(&text)
        .ok()
        .and_then(|value| value.get("manager")?.as_str().map(str::to_owned))
        .filter(|name| {
            (1..=32).contains(&name.len())
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        });
    manager.or_else(unknown)
}

impl Installation {
    /// The installation of `executable`: its folder must hold a `BUILD-INFO.json`
    /// for this platform that names this executable, and must be writable.
    pub fn detect(executable: &Path, platform: &Platform) -> Result<Self, NotUpdatable> {
        let folder = executable
            .parent()
            .ok_or(NotUpdatable::NotAReleaseFolder)?
            .to_path_buf();
        // Before the write test below, which would create `.update` in the package's folder
        // when root runs the copy.
        if let Some(manager) = package_manager(&folder) {
            return Err(NotUpdatable::PackageManaged(manager));
        }
        if !folder.join(BUILD_INFO).is_file() {
            return Err(NotUpdatable::NotAReleaseFolder);
        }
        let build =
            BuildInfo::read(&folder).map_err(|error| NotUpdatable::Mismatch(error.to_string()))?;
        if build.target != platform.target {
            return Err(NotUpdatable::Mismatch(format!(
                "it was built for {}",
                build.target
            )));
        }
        let running = executable.file_name().and_then(|name| name.to_str());
        if running != Some(build.binary.as_str()) {
            return Err(NotUpdatable::Mismatch(format!(
                "BUILD-INFO.json names {}, not the running executable",
                build.binary
            )));
        }
        if !writable(&folder) {
            return Err(NotUpdatable::ReadOnly(folder));
        }
        Ok(Self { folder, build })
    }

    pub fn work(&self) -> PathBuf {
        work_folder(&self.folder)
    }

    pub fn staging(&self) -> PathBuf {
        self.work().join("staging")
    }
}

pub fn work_folder(installation: &Path) -> PathBuf {
    installation.join(WORK_FOLDER)
}

/// Whether this user can create and remove files in `folder`, tried for real.
fn writable(folder: &Path) -> bool {
    let work = work_folder(folder);
    if crate::platform::create_folders(&work, crate::PRIVATE_FOLDER).is_err() {
        return false;
    }
    let probe = work.join(format!("write-test-{}", std::process::id()));
    let created = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_ok();
    let _ = fs::remove_file(&probe);
    // The folder itself must allow renaming its entries; a test entry proves it.
    let entry = folder.join(format!(".update-test-{}", std::process::id()));
    let renamed = fs::create_dir(&entry).is_ok() && {
        let moved = work.join("rename-test");
        let ok = fs::rename(&entry, &moved).is_ok();
        let _ = fs::remove_dir(&moved);
        ok
    };
    let _ = fs::remove_dir(&entry);
    created && renamed
}

/// The shared lock every running copy holds on its installation.
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    /// Takes the shared lock in a release folder (one with `BUILD-INFO.json` and without
    /// [`PACKAGE_MARKER`]) that this user can change. `Updating` while an updater holds
    /// the folder, `Unavailable` elsewhere.
    pub fn acquire(installation: &Path) -> Result<Self, crate::NoInstanceLock> {
        let unavailable = |_| crate::NoInstanceLock::Unavailable;
        if !installation.join(BUILD_INFO).is_file() || package_manager(installation).is_some() {
            return Err(crate::NoInstanceLock::Unavailable);
        }
        let work = work_folder(installation);
        crate::platform::create_folders(&work, crate::PRIVATE_FOLDER).map_err(unavailable)?;
        let file = lock_file(&work).map_err(unavailable)?;
        crate::lock_shared(file).map(|file| Self { _file: file })
    }
}

pub(crate) fn lock_file(work: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(work.join("instances.lock"))
}

/// The staged release that is ready to install.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Staged {
    pub version: String,
    /// The release folder's name inside `staging/`.
    pub folder: String,
    pub page_url: String,
}

impl Staged {
    pub fn version(&self) -> Option<Version> {
        Version::parse(&self.version).ok()
    }
}

pub fn read_staged(installation: &Installation) -> Option<Staged> {
    let text = fs::read(installation.staging().join("ready.json")).ok()?;
    let staged: Staged = serde_json::from_slice(&text).ok()?;
    installation
        .staging()
        .join(&staged.folder)
        .is_dir()
        .then_some(staged)
}

pub(crate) fn write_staged(installation: &Installation, staged: &Staged) -> io::Result<()> {
    write_json(&installation.staging().join("ready.json"), staged)
}

/// Writes `value` as JSON to `path` in one step: the text goes to a new file of its own
/// beside `path`, which then replaces `path`. Two processes saving at once never write into
/// each other's file, so `path` always holds one complete save. A failed write removes its
/// partial file.
pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let text = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    let (partial, mut file) = create_partial(path)?;
    let written = file.write_all(&text).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| replace(&partial, path));
    if result.is_err() {
        let _ = fs::remove_file(&partial);
    }
    result
}

/// Rename `partial` over `path`. On Windows a reader that holds `path` at this moment (the
/// other window loading it, or a scanner) can refuse the replacement for a moment: that is
/// tried again for up to about 100 ms rather than losing the save.
fn replace(partial: &Path, path: &Path) -> io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(partial, path) {
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied && attempt < 20 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            result => return result,
        }
    }
}

/// Names the partial files of `write_json` within this process.
static NEXT_PARTIAL: AtomicU64 = AtomicU64::new(0);

/// A new file beside `path` that no other save uses: `<name>.<process>-<sequence>.tmp`,
/// created only if no such file exists yet.
fn create_partial(path: &Path) -> io::Result<(PathBuf, File)> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a file path is needed"))?;
    for _ in 0..16 {
        let sequence = NEXT_PARTIAL.fetch_add(1, Ordering::Relaxed);
        let mut partial = name.to_os_string();
        partial.push(format!(".{}-{sequence}.tmp", std::process::id()));
        let partial = path.with_file_name(partial);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)
        {
            Ok(file) => return Ok((partial, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no unused temporary name for a save",
    ))
}

/// Removes a folder tree, tolerating its absence.
pub(crate) fn remove_tree(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}
