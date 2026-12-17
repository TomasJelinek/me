//! Atomic publication of a small file (the preferences, a dismissed-notices list, a command
//! icon snapshot): a fresh temporary file in the destination's folder is written, flushed
//! to disk and renamed over the destination, so a crash leaves the old or the new
//! contents, never a mix. Native adapters supply the exclusive create and the destination
//! check, and so own the folder's path and security policy.
use super::{MAX_PREFERENCES_BYTES, invalid};
use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime},
};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix::sync_folder;

/// Windows needs no flush after the rename. NTFS journals the rename itself, so after a
/// crash the destination holds the old or the new contents (the new ones were flushed
/// before the rename); the newest save can be lost, the file is never torn.
/// `MOVEFILE_WRITE_THROUGH`, the only rename flag that asks for more, is documented to
/// wait for a move that copies the file to another volume, which a rename within one
/// folder never is.
#[cfg(not(unix))]
fn sync_folder(_: &Path) -> io::Result<()> {
    Ok(())
}

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

const TEMPORARY_PREFIX: &str = ".midnight-preferences-";
const TEMPORARY_SUFFIX: &str = ".tmp";
/// A temporary file that a crashed or killed process left between creating and renaming
/// it is removed by a later publication into the same folder once it is this old. A
/// publication lasts milliseconds, so a younger one may still be another running
/// instance's.
const ORPHAN_AGE: Duration = Duration::from_secs(24 * 60 * 60);
/// The most folder entries one sweep for orphans examines.
const SWEEP_ENTRIES: usize = 4096;

/// `.midnight-preferences-<process ID>-<sequence>.tmp`.
fn temporary_name(process: u32, sequence: u64) -> String {
    format!("{TEMPORARY_PREFIX}{process}-{sequence}{TEMPORARY_SUFFIX}")
}

/// A name that [`temporary_name`] makes, and no other.
fn is_temporary_name(name: &OsStr) -> bool {
    let Some((process, sequence)) = name
        .to_str()
        .and_then(|name| name.strip_prefix(TEMPORARY_PREFIX))
        .and_then(|name| name.strip_suffix(TEMPORARY_SUFFIX))
        .and_then(|numbers| numbers.split_once('-'))
    else {
        return false;
    };
    process
        .parse::<u32>()
        .is_ok_and(|value| value.to_string() == process)
        && sequence
            .parse::<u64>()
            .is_ok_and(|value| value.to_string() == sequence)
}

/// Best effort: removes the orphaned temporary files in `folder`, regular files of this
/// module's own name pattern at least [`ORPHAN_AGE`] old, examining at most
/// [`SWEEP_ENTRIES`] entries. Links and other entries are left alone.
fn sweep_orphans(folder: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.take(SWEEP_ENTRIES) {
        let Ok(entry) = entry else {
            return;
        };
        if !is_temporary_name(&entry.file_name()) {
            continue;
        }
        let path = entry.path();
        let orphaned = fs::symlink_metadata(&path).is_ok_and(|metadata| {
            metadata.file_type().is_file()
                && metadata
                    .modified()
                    .ok()
                    .and_then(|modified| now.duration_since(modified).ok())
                    .is_some_and(|age| age >= ORPHAN_AGE)
        });
        if orphaned {
            let _ = fs::remove_file(&path);
        }
    }
}

struct TemporaryFile {
    path: PathBuf,
    file: Option<File>,
    published: bool,
}
impl Drop for TemporaryFile {
    fn drop(&mut self) {
        drop(self.file.take());
        if !self.published {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// `create_exclusive` must atomically create a fresh file or return AlreadyExists.
///
/// After the rename the folder is flushed too where a rename is otherwise not durable
/// (Linux); a failure there is returned although the new contents are already in place,
/// because they might not survive a crash. A successful publication then removes the
/// temporary files that interrupted publications left in the folder (see
/// [`ORPHAN_AGE`]).
pub fn publish_atomic(
    path: &Path,
    data: &[u8],
    mut create_exclusive: impl FnMut(&Path) -> io::Result<File>,
    mut validate_destination: impl FnMut(&Path) -> io::Result<()>,
) -> io::Result<()> {
    if data.len() > MAX_PREFERENCES_BYTES {
        return Err(invalid("preferences exceed 4 MiB"));
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "preferences need a parent directory",
            )
        })?;
    validate_destination(path)?;
    let mut temporary = None;
    for _ in 0..16 {
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(temporary_name(std::process::id(), sequence));
        match create_exclusive(&candidate) {
            Ok(file) => {
                temporary = Some(TemporaryFile {
                    path: candidate,
                    file: Some(file),
                    published: false,
                });
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    let mut temporary = temporary.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "preferences temporary-name collision limit reached",
        )
    })?;
    let file = temporary
        .file
        .as_mut()
        .expect("new temporary owns an open file");
    file.write_all(data)?;
    file.flush()?;
    file.sync_all()?;
    drop(temporary.file.take());
    validate_destination(path)?;
    // Same-directory rename atomically replaces an existing regular destination;
    // no existing file is opened with truncation or deleted before publication.
    fs::rename(&temporary.path, path)?;
    temporary.published = true;
    sync_folder(parent)?;
    sweep_orphans(parent, SystemTime::now());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;

    fn create_new(path: &Path) -> io::Result<File> {
        OpenOptions::new().write(true).create_new(true).open(path)
    }
    fn validate(path: &Path) -> io::Result<()> {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_file() => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a regular destination",
            )),
        }
    }

    #[test]
    fn atomic_replace_preserves_exclusive_name_collision_and_leaves_no_own_temp() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("preferences.json");
        fs::write(&target, b"old").unwrap();
        let mut collision = None;
        publish_atomic(
            &target,
            b"new",
            |path| {
                if collision.is_none() {
                    fs::write(path, b"owned by someone else")?;
                    collision = Some(path.to_path_buf());
                }
                create_new(path)
            },
            validate,
        )
        .unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(
            fs::read(collision.unwrap()).unwrap(),
            b"owned by someone else"
        );
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
    }

    #[test]
    fn atomic_failure_before_publish_retains_old_file_and_removes_only_own_temp() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("preferences.json");
        fs::write(&target, b"old").unwrap();
        let mut checks = 0;
        let result = publish_atomic(&target, b"new", create_new, |path| {
            checks += 1;
            if checks == 2 {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "injected publish denial",
                ))
            } else {
                validate(path)
            }
        });
        assert!(result.is_err());
        assert_eq!(checks, 2);
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn atomic_collision_retries_are_bounded_without_truncating_existing_files() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("preferences.json");
        fs::write(&target, b"old").unwrap();
        let mut attempts = 0;
        let result = publish_atomic(
            &target,
            b"new",
            |path| {
                attempts += 1;
                fs::write(path, b"collision")?;
                create_new(path)
            },
            validate,
        );
        assert!(result.is_err());
        assert_eq!(attempts, 16);
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 17);
    }

    #[test]
    fn only_old_temporary_files_of_its_own_pattern_are_swept_after_a_publication() {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path();
        let target = folder.join("preferences.json");
        let two_days_ago = SystemTime::now() - 2 * ORPHAN_AGE;
        let old_file = |name: &str| {
            let file = File::create(folder.join(name)).unwrap();
            file.set_modified(two_days_ago).unwrap();
        };
        // Left by crashed processes: removed.
        old_file(".midnight-preferences-4242-0.tmp");
        old_file(".midnight-preferences-7-18446744073709551615.tmp");
        // Not of the pattern, though old: kept.
        for name in [
            ".midnight-preferences-x-1.tmp",
            ".midnight-preferences-07-1.tmp",
            ".midnight-preferences-7-1.tmp.bak",
            "midnight-preferences-7-1.tmp",
            "notes.tmp",
        ] {
            old_file(name);
        }
        // Of the pattern but young (another instance may be saving) or a folder: kept.
        fs::write(folder.join(".midnight-preferences-4243-0.tmp"), b"saving").unwrap();
        fs::create_dir(folder.join(".midnight-preferences-4244-0.tmp")).unwrap();
        publish_atomic(&target, b"new", create_new, validate).unwrap();
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                ".midnight-preferences-07-1.tmp",
                ".midnight-preferences-4243-0.tmp",
                ".midnight-preferences-4244-0.tmp",
                ".midnight-preferences-7-1.tmp.bak",
                ".midnight-preferences-x-1.tmp",
                "midnight-preferences-7-1.tmp",
                "notes.tmp",
                "preferences.json",
            ]
        );
        assert!(is_temporary_name(OsStr::new(&temporary_name(
            u32::MAX,
            u64::MAX
        ))));
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_is_flushed_after_the_rename() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("preferences.json");
        unix::SYNCED.with(|synced| synced.borrow_mut().clear());
        publish_atomic(&target, b"new", create_new, validate).unwrap();
        // Flushed once the temporary file had its final name.
        unix::SYNCED.with(|synced| {
            assert_eq!(
                *synced.borrow(),
                [(directory.path().to_owned(), vec!["preferences.json".into()])]
            );
        });
    }

    /// A folder this account may write but not list cannot be opened to flush; the save
    /// still succeeds, as it did before folders were flushed.
    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_listed_still_takes_a_save() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().join("unlisted");
        std::fs::create_dir(&folder).unwrap();
        let target = folder.join("preferences.json");
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o300)).unwrap();
        let result = publish_atomic(&target, b"new", create_new, validate);
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
        result.unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
    }
}
