//! Bounded operations with operating-system authorization: an elevated directory reader whose
//! one consent lists a folder and, for a while, the folders inside it; on Linux, a change
//! session whose one consent renames and deletes items in a folder and the folders inside it
//! for a while; and, on Linux, installing the HTML viewer's AppArmor profile
//! ([`SandboxProfile`]).
#![deny(unsafe_op_in_unsafe_fn)]

mod helper;
#[cfg(windows)]
#[path = "windows.rs"]
mod native;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod native;
mod protocol;
#[cfg(target_os = "linux")]
#[path = "sandbox_profile_linux.rs"]
mod sandbox_profile;
#[cfg(not(target_os = "linux"))]
#[path = "sandbox_profile_other.rs"]
mod sandbox_profile;
mod session;
pub use sandbox_profile::SandboxProfile;

/// Why installing a [`SandboxProfile`] did not complete.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SandboxProfileError {
    /// The administrator dismissed or refused the authorization; nothing changed.
    Declined,
    /// No trusted system authorization is available (any more), so the profile can only
    /// be installed as described in the system requirements.
    Unavailable,
    /// No polkit authentication agent runs in this session, so nobody can be asked for the
    /// authorization here: asking again cannot help, and the profile can only be installed
    /// as described in the system requirements.
    NoAgent,
    /// The installation could not complete; the text says why.
    Failed(String),
}

use midnight_core::{
    Cancellation, ElevatedChangeSession, ElevatedDirectoryService, ElevatedListingSession,
    ElevationAvailability, Entry, FsError,
};
use native::requirement;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fmt,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// SHA-256 of the authorization helper that a build shipped with.
pub type HelperDigest = [u8; 32];

/// Parent adapter. Installation and channel I/O happen only in the listing worker.
///
/// With the shipped helper's digest (recorded in the application executable at build time),
/// a helper is trusted by its content: exactly those bytes, read through a handle that keeps
/// it from changing, in a folder that only the current user and administrators (on Linux,
/// root) can change. Without a digest only an administrator-managed installation qualifies.
#[derive(Default)]
pub struct ElevatedDirectories {
    shipped: Option<HelperDigest>,
    /// A definite availability answer; the installation does not change while it runs.
    availability: OnceLock<ElevationAvailability>,
}

impl ElevatedDirectories {
    /// `shipped`: the SHA-256 of the helper this build shipped with, if the build recorded it.
    pub fn new(shipped: Option<HelperDigest>) -> Self {
        Self {
            shipped,
            availability: OnceLock::new(),
        }
    }
}

impl ElevatedDirectoryService for ElevatedDirectories {
    fn read_directory(
        &self,
        path: &Path,
        cancel: &Cancellation,
        emit: &mut dyn FnMut(Entry) -> bool,
    ) -> Result<(), FsError> {
        self.open_session(path, cancel, emit).map(drop)
    }

    /// Ask for authorization, list `path`, and keep the helper as a session that lists
    /// `path` and the folders inside it without another prompt.
    fn open_session(
        &self,
        path: &Path,
        cancel: &Cancellation,
        emit: &mut dyn FnMut(Entry) -> bool,
    ) -> Result<Option<Box<dyn ElevatedListingSession>>, FsError> {
        session::open(path, cancel, emit, self.shipped.as_ref())
            .map_err(|error| FsError::from_io("authorized directory listing", path, error))
    }

    fn availability(&self) -> ElevationAvailability {
        if let Some(known) = self.availability.get() {
            return known.clone();
        }
        let checked = midnight_plugin_host::installed_executable()
            .map_err(io::Error::other)
            .and_then(|executable| authorization_beside(&executable, self.shipped.as_ref()));
        // A refusal that the user can fix while the application runs (a folder made
        // writable by a umask) is checked again next time, so the fix takes effect at once.
        let definite = checked.as_ref().is_err_and(|error| {
            refusal_fix(error).is_none()
                && (refusal_cause(error).is_some()
                    || matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
                    ))
        });
        let availability = match checked {
            Ok(()) => ElevationAvailability::Available,
            Err(error) => ElevationAvailability::Unavailable {
                reason: with_fix(
                    unavailable_reason(refusal_cause(&error), self.shipped.is_some()),
                    refusal_fix(&error),
                ),
                details: error.to_string(),
            },
        };
        // Transient failures, such as a scanner holding the helper open, are asked again.
        if availability == ElevationAvailability::Available || definite {
            let _ = self.availability.set(availability.clone());
        }
        availability
    }

    fn changes_supported(&self) -> bool {
        cfg!(target_os = "linux")
    }

    /// Ask for authorization and keep it as a change session for `root` (Linux).
    fn open_change_session(
        &self,
        root: &Path,
        cancel: &Cancellation,
    ) -> Result<Option<Box<dyn ElevatedChangeSession>>, FsError> {
        if !self.changes_supported() {
            return Ok(None);
        }
        session::open_changes(root, cancel, self.shipped.as_ref())
            .map(Some)
            .map_err(|error| FsError::from_io("authorize changes", root, error))
    }
}

/// Every check that an authorized listing runs before it asks for permission, without
/// starting anything: the helper beside `executable`, and on Linux the system's pkexec.
fn authorization_beside(executable: &Path, shipped: Option<&HelperDigest>) -> io::Result<()> {
    helper_beside(executable, shipped)?;
    native::system_authorization()
}

/// Why a helper was refused, for the user-facing explanation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cause {
    /// No helper beside the application.
    Missing,
    /// A helper whose content differs from the shipped one.
    Altered,
    /// A helper or folder that another account could change, or that is no ordinary local
    /// file or folder.
    Location,
    /// The system offers no trusted authorization program (Linux pkexec).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    System,
    /// Running from an AppImage: its files are on a temporary user mount that root does not
    /// own, so the package ships no helper there.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    AppImage,
}

#[derive(Debug)]
struct Refusal {
    cause: Cause,
    message: String,
    /// A command that removes the refusal's reason, for the user to run.
    fix: Option<String>,
}
impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}
impl std::error::Error for Refusal {}

/// A refusal whose text is `message` and whose cause the availability check reports.
pub(crate) fn refusal(kind: io::ErrorKind, cause: Cause, message: String) -> io::Error {
    io::Error::new(
        kind,
        Refusal {
            cause,
            message,
            fix: None,
        },
    )
}
/// A refusal that the command `fix` removes, such as `chmod go-w` on a folder that other
/// accounts may change.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn refusal_with_fix(
    kind: io::ErrorKind,
    cause: Cause,
    message: String,
    fix: String,
) -> io::Error {
    io::Error::new(
        kind,
        Refusal {
            cause,
            message,
            fix: Some(fix),
        },
    )
}
fn refusal_fix(error: &io::Error) -> Option<String> {
    error
        .get_ref()?
        .downcast_ref::<Refusal>()
        .and_then(|refusal| refusal.fix.clone())
}
/// `reason` followed by the command that removes it, when there is one.
fn with_fix(reason: String, fix: Option<String>) -> String {
    match fix {
        Some(fix) => format!("{reason} To fix it now, run {fix} in a terminal and try again."),
        None => reason,
    }
}
fn refusal_cause(error: &io::Error) -> Option<Cause> {
    error
        .get_ref()?
        .downcast_ref::<Refusal>()
        .map(|refusal| refusal.cause)
}

/// The notice's sentence after "Access to this folder was denied.": why the retry cannot ask
/// for permission and what makes it available.
fn unavailable_reason(cause: Option<Cause>, shipped: bool) -> String {
    let (permission, administrators, protected) = if cfg!(windows) {
        (
            "administrator",
            "administrators",
            "only administrators can change it, such as C:\\Program Files (the installer's \
             For all users choice does this)",
        )
    } else {
        (
            "root",
            "root",
            "only root can change it, such as /opt/midnight-explorer installed with sudo",
        )
    };
    let because = match cause {
        Some(Cause::System) => {
            return format!(
                "Opening it needs {permission} permission, which this system cannot ask for: \
                 the polkit program pkexec is missing or not owned by root."
            );
        }
        Some(Cause::AppImage) => {
            return format!(
                "Opening it needs {permission} permission, which an AppImage cannot ask for: \
                 its files are on a temporary mount that {administrators} does not own. Install \
                 the .deb or .rpm package (or the release archive in /opt/midnight-explorer) \
                 to use Retry with authorization."
            );
        }
        Some(Cause::Missing) => format!(
            "its authorization helper ({HELPER}) is missing. Reinstall Midnight Explorer to \
             restore it."
        ),
        Some(Cause::Altered) => format!(
            "its authorization helper ({HELPER}) is not the one this version shipped with. \
             Reinstall Midnight Explorer to restore it."
        ),
        Some(Cause::Location) if shipped => format!(
            "other accounts on this computer can change its installation folder. Install \
             Midnight Explorer where only you and {administrators} can change it."
        ),
        Some(Cause::Location) => format!("Midnight Explorer must be installed where {protected}."),
        None => "its authorization helper could not be checked.".into(),
    };
    format!(
        "Opening it needs {permission} permission, which this installation cannot ask for: {because}"
    )
}

/// The largest helper whose digest is computed; the shipped helper is far smaller.
const MAX_HELPER_BYTES: u64 = 64 << 20;

/// Read the helper through `file`, an open handle that keeps it from changing, and refuse it
/// unless its content is the shipped helper's.
pub(crate) fn verify_shipped(
    file: &mut impl Read,
    path: &Path,
    shipped: &HelperDigest,
    requirement: &str,
) -> io::Result<()> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        total += read as u64;
        if total > MAX_HELPER_BYTES {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    if total > MAX_HELPER_BYTES || hasher.finalize().as_slice() != shipped.as_slice() {
        return Err(refusal(
            io::ErrorKind::PermissionDenied,
            Cause::Altered,
            format!(
                "{requirement} {} is not the authorization helper this version shipped with.",
                path.display()
            ),
        ));
    }
    Ok(())
}

/// The digest in its 64-digit hexadecimal spelling, as the build records it; `None` for any
/// other text.
pub fn parse_helper_digest(text: &str) -> Option<HelperDigest> {
    let text = text.trim();
    if text.len() != 64 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut digest = [0; 32];
    for (index, byte) in digest.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(digest)
}

const HELPER: &str = if cfg!(windows) {
    "midnight-elevated-listing.exe"
} else {
    "midnight-elevated-listing"
};

/// Locate the helper beside the installed executable and accept it only when no account but
/// the current user and administrators (root) can change it, and, when the build recorded the
/// shipped helper's digest, only with that content. Without a digest only administrators
/// (root) may be able to change it. It runs as Administrator/root: another account that could
/// replace it, or plant a library beside it, would turn one consent prompt into its own code.
pub(crate) fn trusted_helper(shipped: Option<&HelperDigest>) -> io::Result<PathBuf> {
    let executable = midnight_plugin_host::installed_executable().map_err(io::Error::other)?;
    helper_beside(&executable, shipped)
}
/// Apply that policy to the helper beside `executable`.
/// Whether `executable` runs from an AppImage: the AppImage runtime sets `APPIMAGE` (the
/// image file) and `APPDIR` (its mount), and the executable lies inside that mount.
#[cfg(target_os = "linux")]
fn in_appimage(
    executable: &Path,
    appimage: Option<&std::ffi::OsStr>,
    appdir: Option<&std::ffi::OsStr>,
) -> bool {
    match (appimage, appdir) {
        (Some(image), Some(dir)) if !image.is_empty() && !dir.is_empty() => {
            executable.starts_with(dir)
        }
        _ => false,
    }
}

fn helper_beside(executable: &Path, shipped: Option<&HelperDigest>) -> io::Result<PathBuf> {
    let parent = executable
        .parent()
        .ok_or_else(|| protocol::invalid("Missing installation"))?;
    let helper = parent.join(HELPER);
    #[cfg(target_os = "linux")]
    if in_appimage(
        executable,
        std::env::var_os("APPIMAGE").as_deref(),
        std::env::var_os("APPDIR").as_deref(),
    ) {
        // The variables only ever refuse: a forged pair cannot make anything trusted.
        return Err(refusal(
            io::ErrorKind::Unsupported,
            Cause::AppImage,
            format!(
                "Midnight Explorer runs from an AppImage mounted at {}; the authorization \
                 helper is not shipped there. {}",
                parent.display(),
                requirement(shipped.is_some())
            ),
        ));
    }
    for component in helper.ancestors() {
        let metadata = match std::fs::symlink_metadata(component) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound && component == helper => {
                return Err(refusal(
                    io::ErrorKind::NotFound,
                    Cause::Missing,
                    format!(
                        "The authorization helper {HELPER} is not installed beside Midnight \
                         Explorer in {}. {}",
                        parent.display(),
                        requirement(shipped.is_some())
                    ),
                ));
            }
            Err(error) => return Err(error),
        };
        // Canonicalization below must not resolve a link. Any other reparse point is judged
        // by the platform check on pinned handles (Windows accepts only storage-only tags).
        if metadata.file_type().is_symlink() {
            return Err(refusal(
                io::ErrorKind::PermissionDenied,
                Cause::Location,
                format!(
                    "{} {} is a link.",
                    requirement(shipped.is_some()),
                    component.display()
                ),
            ));
        }
    }
    if !std::fs::metadata(&helper)?.is_file() {
        return Err(refusal(
            io::ErrorKind::InvalidData,
            Cause::Location,
            format!(
                "{} {} is not a regular file.",
                requirement(shipped.is_some()),
                helper.display()
            ),
        ));
    }
    let helper = helper.canonicalize()?;
    native::protected_helper(&helper, shipped)?;
    Ok(helper)
}
/// Whether this process may not read `path` for lack of permission (Linux: the kernel's
/// access check with the effective identity; Windows: an open for reading data, sharing
/// everything, refused with `ERROR_ACCESS_DENIED`; a missing file or any other failure is
/// not a denial). Only such a denial is worth asking an authorization about.
pub fn read_denied(path: &Path) -> bool {
    native::read_denied(path)
}

pub(crate) fn cancelled() -> io::Error {
    io::Error::new(
        io::ErrorKind::Interrupted,
        "Authorized directory listing cancelled",
    )
}
/// Dedicated helper entry point; startup arguments identify only the authenticated local channel.
#[doc(hidden)]
pub fn serve(args: Vec<OsString>) -> io::Result<()> {
    native::serve(&args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_helper_is_refused_with_the_installation_requirement() {
        // Per-user deployments omit the helper. The crate directory exists without one, so
        // the lookup reaches the missing helper without creating or changing anything.
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(!directory.join(HELPER).exists());
        let error = helper_beside(&directory.join("midnight-explorer"), None).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        let message = error.to_string();
        let expected_directory = directory.display().to_string();
        assert!(message.contains(HELPER), "{message}");
        assert!(message.contains(&expected_directory), "{message}");
        assert!(message.ends_with(requirement(false)), "{message}");
        // The same requirement that a refused, unprotected helper location explains.
        let (installer, location) = if cfg!(windows) {
            ("only administrators can change it", r"C:\Program Files")
        } else {
            ("only root can change it", "/opt/midnight-explorer")
        };
        assert!(message.contains(installer), "{message}");
        assert!(message.contains(location), "{message}");
    }

    #[test]
    fn unprotected_helper_refusal_states_the_same_requirement() {
        // Locations that each platform refuses without changing anything: Windows refuses a
        // network path before opening it, and Linux refuses the root folder, which is no
        // executable file.
        let refused = Path::new(if cfg!(windows) {
            r"\\server\share\midnight-elevated-listing.exe"
        } else {
            "/"
        });
        let error = native::protected_helper(refused, None).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
        // The missing-helper message ends with the sentence that this refusal begins with.
        let message = error.to_string();
        assert!(message.starts_with(requirement(false)), "{message}");
    }

    #[test]
    fn helper_digest_spelling_is_exact() {
        let text = "00ff".repeat(16);
        let digest = parse_helper_digest(&text).unwrap();
        assert_eq!(digest[0], 0);
        assert_eq!(digest[1], 0xff);
        assert_eq!(parse_helper_digest(&format!("{text}\n")), Some(digest));
        for refused in ["", "00ff", &format!("{text}0"), &"zz".repeat(32)] {
            assert_eq!(parse_helper_digest(refused), None, "{refused}");
        }
    }

    #[test]
    fn shipped_digest_accepts_the_shipped_bytes_and_refuses_any_other() {
        let shipped: HelperDigest = Sha256::digest(b"shipped helper").into();
        let path = Path::new("helper");
        verify_shipped(&mut &b"shipped helper"[..], path, &shipped, "Requirement.").unwrap();
        for altered in [
            &b"shipped helpe"[..],
            b"shipped helper!",
            b"Shipped helper",
            b"",
        ] {
            let error =
                verify_shipped(&mut &altered[..], path, &shipped, "Requirement.").unwrap_err();
            assert_eq!(refusal_cause(&error), Some(Cause::Altered));
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
            let message = error.to_string();
            assert!(
                message.starts_with("Requirement. helper is not"),
                "{message}"
            );
        }
    }

    /// A test installation in a folder that other accounts can change: the executable and
    /// the helper as the current user created them (on Windows the build folder inherits
    /// write access for other accounts on its drive; on Linux the test makes its folder
    /// writable by everyone), so the retry is unavailable, and the notice says why without
    /// starting anything.
    #[test]
    fn availability_of_a_test_installation_names_the_refusal() {
        let root = tempfile::tempdir().unwrap();
        let executable = root.path().join("midnight-explorer");
        let missing = authorization_beside(&executable, None).unwrap_err();
        assert_eq!(refusal_cause(&missing), Some(Cause::Missing));
        let reason = unavailable_reason(refusal_cause(&missing), true);
        assert!(reason.contains("is missing. Reinstall"), "{reason}");

        let helper = root.path().join(HELPER);
        std::fs::write(&helper, b"test helper").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
            // Writable by other accounts whatever the machine's own temporary folder is:
            // a private build tree would otherwise make this a valid per-user installation.
            std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
        }
        let shipped: HelperDigest = Sha256::digest(b"test helper").into();
        for digest in [None, Some(&shipped)] {
            let error = authorization_beside(&executable, digest).unwrap_err();
            let cause = refusal_cause(&error);
            let details = error.to_string();
            let reason = unavailable_reason(cause, digest.is_some());
            if cfg!(windows) {
                // Without a digest the user-owned helper itself is refused first; with one,
                // the access that other accounts inherit on this drive.
                assert_eq!(cause, Some(Cause::Location), "{details}");
                assert!(
                    details.starts_with(requirement(digest.is_some())),
                    "{details}"
                );
                if digest.is_some() {
                    assert!(details.contains("non-administrative"), "{details}");
                    assert!(
                        reason.contains("other accounts on this computer"),
                        "{reason}"
                    );
                } else {
                    // Refused for its owner where the test runs as a standard user, or,
                    // where files of an administrator account are owned by Administrators
                    // (CI), for the access that other accounts inherit on the drive.
                    assert!(
                        details.contains("is not owned by SYSTEM")
                            || details.contains("non-administrative"),
                        "{details}"
                    );
                    assert!(reason.contains("C:\\Program Files"), "{reason}");
                    assert!(
                        reason.contains("(the installer's For all users choice does this)"),
                        "{reason}"
                    );
                }
            } else {
                assert!(
                    matches!(cause, Some(Cause::Location | Cause::System)),
                    "{details}"
                );
            }
            assert!(reason.starts_with("Opening it needs "), "{reason}");
        }
        // An altered helper: the digest refuses it wherever the folder would be accepted.
        let other: HelperDigest = Sha256::digest(b"another helper").into();
        let error = verify_shipped(
            &mut std::fs::File::open(&helper).unwrap(),
            &helper,
            &other,
            requirement(true),
        )
        .unwrap_err();
        assert_eq!(refusal_cause(&error), Some(Cause::Altered));
        let reason = unavailable_reason(Some(Cause::Altered), true);
        assert!(
            reason.contains("not the one this version shipped with"),
            "{reason}"
        );
    }

    /// An AppImage names itself instead of a missing helper: reinstalling would not help.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_appimage_explains_why_it_cannot_ask_for_root() {
        use std::ffi::OsStr;
        let executable = Path::new("/tmp/.mount_MidnigAbC123/usr/bin/midnight-explorer");
        let image = Some(OsStr::new("/home/me/Midnight.AppImage"));
        let mount = Some(OsStr::new("/tmp/.mount_MidnigAbC123"));
        assert!(in_appimage(executable, image, mount));
        assert!(!in_appimage(executable, None, mount));
        assert!(!in_appimage(executable, image, None));
        assert!(!in_appimage(
            executable,
            image,
            Some(OsStr::new("/elsewhere"))
        ));
        assert!(!in_appimage(
            Path::new("/opt/midnight-explorer/midnight-explorer"),
            image,
            mount
        ));
        let reason = unavailable_reason(Some(Cause::AppImage), true);
        assert!(reason.contains("an AppImage cannot ask for"), "{reason}");
        assert!(reason.contains(".deb or .rpm package"), "{reason}");
        assert!(!reason.contains("Reinstall"), "{reason}");
    }

    /// The user's case: a per-user installation whose folder a umask of 0002 left writable
    /// by the user's group. The notice names the exact command that fixes it, and the answer
    /// is not remembered, so the retry is offered as soon as the folder is fixed.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_group_writable_installation_folder_names_the_command_that_fixes_it() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("it's app");
        std::fs::create_dir(&folder).unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o775)).unwrap();
        let helper = folder.join(HELPER);
        std::fs::write(&helper, b"test helper").unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        let shipped: HelperDigest = Sha256::digest(b"test helper").into();
        let error =
            authorization_beside(&folder.join("midnight-explorer"), Some(&shipped)).unwrap_err();
        assert_eq!(refusal_cause(&error), Some(Cause::Location), "{error}");
        let fix = refusal_fix(&error).expect("a fix command");
        let quoted = folder.display().to_string().replace('\'', "'\\''");
        assert_eq!(fix, format!("chmod go-w '{quoted}'"));
        let reason = with_fix(unavailable_reason(refusal_cause(&error), true), Some(fix));
        assert!(
            reason.contains("other accounts on this computer"),
            "{reason}"
        );
        assert!(
            reason.ends_with(&format!(
                "To fix it now, run chmod go-w '{quoted}' in a terminal and try again."
            )),
            "{reason}"
        );
        // After the fix the folder passes this check (other checks, such as root ownership
        // of the temporary folder's ancestors, may still refuse it, but not for this folder).
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        let after = authorization_beside(&folder.join("midnight-explorer"), Some(&shipped));
        if let Err(error) = after {
            assert!(
                !error
                    .to_string()
                    .contains(&format!("{} is", folder.display())),
                "{error}"
            );
        }
    }

    #[test]
    fn availability_is_remembered_once_definite() {
        let service = ElevatedDirectories::new(None);
        let first = service.availability();
        // The test executable has no helper beside it: a definite answer, remembered.
        assert!(
            matches!(first, ElevationAvailability::Unavailable { .. }),
            "{first:?}"
        );
        assert_eq!(service.availability.get(), Some(&first));
        assert_eq!(service.availability(), first);
    }

    /// Cargo.toml sets `test = false` for the `midnight-elevated-listing` binary, so
    /// `cargo test` builds no harness for it and a unit test there would never run.
    #[test]
    fn listing_binary_has_no_unit_tests() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs");
        let source = std::fs::read_to_string(&path).expect("binary source");
        for line in source.lines().map(str::trim) {
            let words: Vec<_> = line
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .collect();
            let attribute = line.starts_with("#[") || line.starts_with("#![");
            // A module file would hold code that this check does not read.
            let module_file =
                !line.starts_with("//") && words.contains(&"mod") && line.ends_with(';');
            assert!(
                !(attribute && words.contains(&"test")) && !module_file,
                "{}: `{line}`; remove `test = false` from the binary in Cargo.toml",
                path.display()
            );
        }
    }
}
