//! Freedesktop home trash, on the source device only. Metadata is reserved with
//! O_EXCL and flushed, its content and then its name in info/, before the
//! no-replace move into files/. No copying or permanent-delete fallback is
//! performed. All trash directories are opened without symlinks and must be owned
//! by the effective uid with mode 0700. Their identities are excluded from trash
//! operations before reservation.
//! See https://specifications.freedesktop.org/trash/1.0/ (sections 5 and 6).
//! The two-directory update is not crash-atomic: interrupted operations can
//! leave orphan metadata or private staging, never an intentional data purge. The
//! move itself is not flushed, as no Rename or Delete is: after a crash the item is
//! in files/ with its metadata, or still beside its folder (at its name or in its
//! private staging) with orphan metadata, never in files/ without its metadata.
//! A completed move whose staging directory cannot be removed afterwards is
//! reported as completed with that directory as its residue.
use super::*;
use std::{io::Write, os::unix::ffi::OsStringExt, path::Component};

pub(super) fn home_trash(home: Option<&Path>, data_home: Option<OsString>) -> Option<PathBuf> {
    if let Some(data_home) = data_home.filter(|value| Path::new(value).is_absolute()) {
        return Some(PathBuf::from(data_home).join("Trash"));
    }
    home.filter(|path| path.is_absolute())
        .map(|home| home.join(".local/share/Trash"))
}

/// Whether `move_entry` can take an entry of `prepared`'s folder, asked before a Trash
/// delete is confirmed: the home trash, on the folder's filesystem. Read only: the trash
/// folders are created only by a move.
pub(super) fn support(prepared: &Prepared) -> TrashSupport {
    support_with(
        prepared.trash_root.as_deref(),
        &prepared.parent_path,
        prepared.parent_identity.device,
        &|path| {
            statat(CWD, path, AtFlags::SYMLINK_NOFOLLOW)
                .ok()
                .map(|stat| (stat.st_dev, FileType::from_raw_mode(stat.st_mode)))
        },
    )
}

/// `support` with the filesystem as `stat` reports it: a path's device and type, without
/// following a final link.
pub(super) fn support_with(
    trash_root: Option<&Path>,
    folder: &Path,
    device: u64,
    stat: &dyn Fn(&Path) -> Option<(u64, FileType)>,
) -> TrashSupport {
    let Some(root) = trash_root else {
        return TrashSupport::Unavailable(
            "There is no Trash, because the home folder is unknown".into(),
        );
    };
    // A move creates what is missing of the trash below its nearest existing folder,
    // so on that folder's filesystem.
    let files = root.join("files");
    let mut existing = files.as_path();
    let (trash_device, kind) = loop {
        if let Some(found) = stat(existing) {
            break found;
        }
        match existing.parent() {
            Some(parent) => existing = parent,
            None => return TrashSupport::Available,
        }
    };
    // A link or a file there: the move reports what is wrong.
    if kind != FileType::Directory || trash_device == device {
        return TrashSupport::Available;
    }
    // The top folder of the entry's filesystem names it.
    let mut mount = folder;
    while let Some(parent) = mount.parent()
        && stat(parent).is_some_and(|(parent_device, _)| parent_device == device)
    {
        mount = parent;
    }
    TrashSupport::Unavailable(format!("There is no Trash on {}", mount.display()))
}

pub(super) fn move_entry(
    prepared: &Prepared,
    cancel: &Cancellation,
    progress: &mut dyn FnMut(&Path),
) -> Result<DeleteCompletion, FsError> {
    let root = prepared.trash_root.as_ref().ok_or_else(|| {
        FsError::trash_unavailable(&prepared.item.path, "home trash is unavailable")
    })?;
    check_cancel(cancel, &prepared.item.path)?;
    let trash = Trash::open(root, prepared.identity)?;
    // Directories report their filesystem's device; a non-directory may report an
    // overlayfs layer's device instead (see `filesystem_root`).
    if Identity::of(&trash.files, root)?.device != prepared.parent_identity.device {
        return Err(FsError::trash_unavailable(
            &prepared.item.path,
            "home trash is on another filesystem; cross-filesystem trash is unsupported",
        ));
    }
    let reservation = trash.reserve(prepared)?;
    let staged = match Staged::create(prepared) {
        Ok(staged) => staged,
        Err(failure) => return Err(reservation.remove(&trash, failure)),
    };
    if let Err(failure) = staged.capture(prepared, cancel) {
        return Err(reservation.remove(&trash, failure));
    }
    let result = check_cancel(cancel, &prepared.item.path).and_then(|()| {
        prepared.identity.verify(
            &staged.directory,
            OsStr::new(STAGED_NAME),
            &prepared.item.path,
        )?;
        renameat_with(
            &*staged.directory,
            STAGED_NAME,
            &trash.files,
            &reservation.name,
            RenameFlags::NOREPLACE,
        )
        .map_err(|e| {
            if e == rustix::io::Errno::XDEV {
                FsError::trash_unavailable(
                    &prepared.item.path,
                    "trash crosses a mount boundary; cross-filesystem trash is unsupported",
                )
            } else {
                native_error(&prepared.item.path, e)
            }
        })
    });
    match result {
        Ok(()) => {
            progress(&prepared.item.path);
            Ok(DeleteCompletion {
                residue: staged.cleanup().err(),
                skipped: 0,
            })
        }
        Err(failure) => Err(reservation.remove(&trash, staged.restore(prepared, failure))),
    }
}

struct Trash {
    files: File,
    info: File,
    path: PathBuf,
}

impl Trash {
    fn open(path: &Path, selected: Identity) -> Result<Self, FsError> {
        if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
            return Err(error(
                path,
                ErrorKind::InvalidInput,
                "trash requires an absolute native path",
            ));
        }
        let mut directory = File::from(
            openat(CWD, "/", DIRECTORY_FLAGS, Mode::empty()).map_err(|e| native_error(path, e))?,
        );
        let mut current_path = PathBuf::from("/");
        for component in path.components() {
            let Component::Normal(name) = component else {
                continue;
            };
            current_path.push(name);
            // Every existing ancestor is opened without following symlinks.
            // Newly needed XDG directories are created privately as well.
            directory = create_directory(&directory, name, &current_path)?;
            if Identity::of(&directory, &current_path)? == selected {
                return Err(error(
                    path,
                    ErrorKind::InvalidInput,
                    "an entry containing the home trash cannot be trashed",
                ));
            }
        }
        verify_private_directory(&directory, path)?;
        let infrastructure = |name: &str| -> Result<File, FsError> {
            let child_path = path.join(name);
            let child = create_directory(&directory, OsStr::new(name), &child_path)?;
            verify_private_directory(&child, &child_path)?;
            if Identity::of(&child, &child_path)? == selected {
                return Err(error(
                    &child_path,
                    ErrorKind::InvalidInput,
                    "trash infrastructure cannot be trashed",
                ));
            }
            Ok(child)
        };
        let files = infrastructure("files")?;
        let info = infrastructure("info")?;
        Ok(Self {
            files,
            info,
            path: path.to_owned(),
        })
    }

    fn reserve(&self, prepared: &Prepared) -> Result<Reservation, FsError> {
        loop {
            // Shorten only the internal trash label, never the native source. A valid
            // UTF-8 name is cut at a character boundary so every trash viewer can
            // decode the label; other names keep their first raw bytes.
            let mut bytes = prepared.name.as_bytes()[..label_length(&prepared.name)].to_vec();
            bytes.extend_from_slice(format!("-{}", unique_name("midnight")).as_bytes());
            let name = OsString::from_vec(bytes);
            let mut info_name = name.clone();
            info_name.push(".trashinfo");
            let info_path = self.path.join("info").join(&info_name);
            let file = match openat(
                &self.info,
                &info_name,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            ) {
                Ok(file) => file,
                Err(rustix::io::Errno::EXIST) => continue,
                Err(e) => return Err(native_error(&info_path, e)),
            };
            let mut file = File::from(file);
            let reservation = Reservation {
                name,
                info_name,
                info_path: info_path.clone(),
                identity: Identity::of(&file, &info_path)?,
            };
            let metadata = format!(
                "[Trash Info]\nPath={}\nDeletionDate={}\n",
                percent_encode(prepared.item.path.as_os_str().as_bytes()),
                chrono::Local::now().format("%Y-%m-%dT%H:%M:%S")
            );
            // The metadata and its name in info/ are both on disk before the item moves
            // into files/: a crash after the move never leaves a trashed item without its
            // metadata, which the specification calls an emergency.
            if let Err(failure) = file
                .write_all(metadata.as_bytes())
                .and_then(|()| file.sync_all())
                .and_then(|()| self.sync_info())
            {
                return Err(
                    reservation.remove(self, FsError::from_io(OPERATION, &info_path, failure))
                );
            }
            return Ok(reservation);
        }
    }

    /// Flushes the names in info/. Its held descriptor is path-only, which `fsync`
    /// refuses, so the folder is opened again through it (`.`), never by path.
    fn sync_info(&self) -> io::Result<()> {
        let info = File::from(openat(
            &self.info,
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        #[cfg(test)]
        observe::synced(&self.path.join("info"));
        info.sync_all()
    }
}

struct Reservation {
    name: OsString,
    info_name: OsString,
    info_path: PathBuf,
    identity: Identity,
}

impl Reservation {
    fn remove(&self, trash: &Trash, mut failure: FsError) -> FsError {
        let removed = self
            .identity
            .verify(&trash.info, &self.info_name, &self.info_path)
            .and_then(|()| {
                unlinkat(&trash.info, &self.info_name, AtFlags::empty())
                    .map_err(|e| native_error(&self.info_path, e))
            });
        if let Err(cleanup) = removed {
            if failure.is_trash_unavailable() {
                failure.kind = ErrorKind::Other;
            }
            failure
                .message
                .push_str(&format!("; unused trash metadata remains: {cleanup}"));
        }
        failure
    }
}

/// Bytes of `name` kept in a trash label: at most 32, never splitting a character.
fn label_length(name: &OsStr) -> usize {
    const MAX_LABEL: usize = 32;
    match name.to_str() {
        Some(text) => {
            let mut length = text.len().min(MAX_LABEL);
            while !text.is_char_boundary(length) {
                length -= 1;
            }
            length
        }
        None => name.len().min(MAX_LABEL),
    }
}

fn create_directory(parent: &File, name: &OsStr, path: &Path) -> Result<File, FsError> {
    match mkdirat(parent, name, Mode::RWXU) {
        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
        Err(e) => return Err(native_error(path, e)),
    }
    Ok(File::from(
        openat(
            parent,
            name,
            DIRECTORY_FLAGS | OFlags::NOFOLLOW,
            Mode::empty(),
        )
        .map_err(|e| native_error(path, e))?,
    ))
}

fn percent_encode(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut encoded = String::new();
    for byte in bytes {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(byte) {
            encoded.push(char::from(*byte));
        } else {
            write!(&mut encoded, "%{byte:02X}").expect("formatting to a string");
        }
    }
    encoded
}

/// Test-only observation of the trash folders this thread flushes.
#[cfg(test)]
pub(super) mod observe {
    use std::{cell::RefCell, path::Path};

    type Observer = Box<dyn FnMut(&Path)>;

    thread_local! {
        static SYNCED: RefCell<Option<Observer>> = const { RefCell::new(None) };
    }

    /// Calls `observer` with each trash folder `run` flushes, as it flushes it.
    pub(in crate::mutation) fn synced_folders<T>(
        observer: impl FnMut(&Path) + 'static,
        run: impl FnOnce() -> T,
    ) -> T {
        SYNCED.with(|hook| *hook.borrow_mut() = Some(Box::new(observer)));
        let result = run();
        SYNCED.with(|hook| hook.borrow_mut().take());
        result
    }

    pub(super) fn synced(folder: &Path) {
        SYNCED.with(|hook| {
            if let Some(observer) = hook.borrow_mut().as_mut() {
                observer(folder);
            }
        });
    }
}
