#![deny(unsafe_code)]
//! Update checks for Midnight Explorer: GitHub's release list, minisign-signed
//! checksums, resumable downloads, staging and the installation swap with rollback.
//! This crate holds the application's only network code; it runs on its own thread
//! and only when the user asks or enabled the startup check. See
//! `docs/developer/updates.md`.

pub mod apply;
pub mod archive;
pub mod client;
pub mod controller;
pub mod install;
pub mod installer;
pub mod notes;
pub mod release;
pub mod state;
pub mod transport;
pub mod trust;

#[cfg(windows)]
#[path = "http_windows.rs"]
mod http;
#[cfg(target_os = "linux")]
#[path = "http_linux.rs"]
mod http;
#[cfg(any(windows, target_os = "linux"))]
pub use http::SystemTransport;

#[cfg(windows)]
mod installer_windows;

#[cfg(windows)]
#[path = "platform_windows.rs"]
mod platform;
#[cfg(unix)]
#[path = "platform_unix.rs"]
mod platform;

pub use controller::{Offer, Phase, Snapshot, UpdateController};

/// The mode of folders that the updater creates for itself (downloads, staging, the work
/// folder and the hand-off copy): only this user may enter them. Applied whatever the
/// umask (`platform::create_folders`); Windows folders inherit their permissions.
pub(crate) const PRIVATE_FOLDER: u32 = 0o700;
/// The mode of folders that become part of an installation (the extracted release):
/// everyone may read them, only this user may change them, as the plugin and authorization
/// helper checks require.
pub(crate) const INSTALLED_FOLDER: u32 = 0o755;

/// Why a start holds no instance lock of its installation (`install::InstanceLock`,
/// `installer::InstanceLock`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoInstanceLock {
    /// An update holds the installation and replaces its files: a start must not run
    /// from it. The update starts the application itself when it has finished.
    Updating,
    /// The folder is not one that an update replaces, or its lock cannot be opened.
    Unavailable,
}

/// Takes the shared lock on an instance lock file: `Updating` while an update holds it
/// exclusively.
pub(crate) fn lock_shared(file: std::fs::File) -> Result<std::fs::File, NoInstanceLock> {
    match file.try_lock_shared() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(NoInstanceLock::Updating),
        Err(std::fs::TryLockError::Error(_)) => Err(NoInstanceLock::Unavailable),
    }
}

/// The user's private folder for downloads and the check state: below the local
/// application data on Windows and the cache folder on Linux, never shared with other
/// accounts. `None` without a usable home.
pub fn private_folder() -> Option<std::path::PathBuf> {
    platform::private_folder()
}
