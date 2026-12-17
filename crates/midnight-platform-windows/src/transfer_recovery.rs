//! Recoverable Windows replacement intentionally has a namespace gap: capture the
//! guarded original, then publish without replacement. A gap winner is never removed.
use super::*;
use midnight_core::{TransferRecovery, TransferRevisionPolicy};
use std::{mem::size_of, os::windows::ffi::OsStrExt, ptr};
use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_OPEN_REPARSE_POINT, FILE_RENAME_INFORMATION, FILE_SYNCHRONOUS_IO_NONALERT,
            FileRenameInformation, NtCreateFile, NtSetInformationFile,
        },
    },
    Win32::{
        Foundation::{RtlNtStatusToDosError, UNICODE_STRING},
        Security::*,
        System::{
            IO::IO_STATUS_BLOCK,
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    },
};

impl Directory {
    pub(in crate::transfer) fn remove_empty_stage(self) -> Result<(), FsError> {
        let cancel = Cancellation::default();
        super::super::namespace::change(&cancel, |mutation| self.remove_empty_stage_in(mutation))
    }
    pub(in crate::transfer) fn remove_empty_stage_in(
        self,
        mutation: &mut super::super::namespace::Mutation<'_>,
    ) -> Result<(), FsError> {
        self.remove_empty_in(mutation)
    }
    /// `remove_empty_stage_in` whose caller keeps the handle: it closes the handle in the
    /// turn once the removal succeeded, and may try again after a failure.
    pub(in crate::transfer) fn remove_empty_in(
        &self,
        mutation: &mut super::super::namespace::Mutation<'_>,
    ) -> Result<(), FsError> {
        self.revalidate(&Cancellation::default())?;
        // Exact directory handle; the kernel refuses nonempty directories. Never
        // enumerate/delete children, reopen a path or weaken the private ACL.
        mutation
            .remove(&self.file, &Cancellation::default(), || {
                native::remove(&self.file)
            })
            .map_err(|e| error(&self.path, e))
    }
    pub(in crate::transfer) fn capture_handle(
        &self,
        source: &File,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<PathBuf, FsError> {
        super::super::namespace::change(cancel, |mutation| {
            self.capture_handle_in(source, name, cancel, mutation)
        })
    }
    pub(in crate::transfer) fn capture_handle_in(
        &self,
        source: &File,
        name: &OsStr,
        cancel: &Cancellation,
        mutation: &mut super::super::namespace::Mutation<'_>,
    ) -> Result<PathBuf, FsError> {
        self.revalidate(cancel)?;
        validate_name(name).map_err(|e| error(&self.path, e))?;
        let path = self.path.join(name);
        mutation
            .rename(source, &self.file, name, cancel)
            .map_err(|e| error(&path, e))?;
        Ok(path)
    }
    pub(in crate::transfer) fn check_recovery_parent(
        &self,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        self.revalidate(cancel)?;
        if !supported(self) {
            return Err(unsupported(
                &self.path,
                "Verified Move recovery requires local fixed NTFS",
            ));
        }
        // Native rename needs no DACL-query rights. Acquire them only for the
        // cross-volume recovery path. ReOpenFile cannot reopen directories, so reopen
        // the retained object through an empty handle-relative name: never the display
        // path, which may end in a junction or symbolic link to this directory. Compare
        // the new handle to the retained identity before trusting its DACL.
        let held = native::reopen(
            &self.file,
            READ_CONTROL | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        )
        .map_err(|e| error(&self.path, e))?;
        if identity(&held, &self.path)? != self.identity {
            return Err(invalid(
                &self.path,
                "recovery parent changed before DACL check",
            ));
        }
        trusted_recovery_parent(&held).map_err(|failure| unsupported(&self.path,
            &format!("Move needs a protected source parent: {failure}. Choose Copy to retain the source; no Move fallback is performed.")))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::transfer) struct Revision {
    size: u64,
    modified: u64,
    created: u64,
    attributes: u32,
    changed: i64,
}
impl Revision {
    /// Whether `current` is still this pinned revision under `policy`. Accepting a moved
    /// ChangeTime (VIEW-05) still requires the same length, LastWriteTime, creation time
    /// and attributes; the caller checks the file ID separately.
    pub(in crate::transfer) fn matches(
        self,
        current: Self,
        policy: TransferRevisionPolicy,
    ) -> bool {
        match policy {
            TransferRevisionPolicy::Exact => self == current,
            TransferRevisionPolicy::AcceptChangeTimeOnly => {
                Self {
                    changed: current.changed,
                    ..self
                } == current
            }
        }
    }
    pub(in crate::transfer) fn of(file: &File, path: &Path) -> Result<Self, FsError> {
        let metadata = file.metadata().map_err(|e| error(path, e))?;
        let mut basic = FILE_BASIC_INFO::default();
        // SAFETY: a live file handle and a writable fixed-size native metadata structure.
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                (&mut basic as *mut FILE_BASIC_INFO).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            )
        } == 0
        {
            return Err(error(path, io::Error::last_os_error()));
        }
        Ok(Self {
            size: metadata.file_size(),
            modified: metadata.last_write_time(),
            created: metadata.creation_time(),
            attributes: metadata.file_attributes(),
            changed: basic.ChangeTime,
        })
    }
}

struct Target {
    directory: Directory,
    ids: CopyIds,
    name: OsString,
    file: File,
    // On a name-pinned destination this handle already excludes a source directory
    // open through any alias. Keep ordinary conflict choices available if denied.
    traversal_guard: bool,
    entry: TransferEntry,
    revision: Revision,
    policy: TransferRevisionPolicy,
    // Last: a live conflict/Move guard still retains its own native metadata handle.
    _namespace_owner: super::super::namespace::NativeOwner,
}
impl TransferTarget for Target {
    fn entry(&self) -> &TransferEntry {
        &self.entry
    }
    fn can_check_merge_ancestry(&self) -> bool {
        self.ids != CopyIds::Network && self.directory.stable_ancestry
    }
    fn can_open_merge_directory(&self, unidentified_source: bool) -> bool {
        self.ids.stable()
            || self.traversal_guard
            || (!unidentified_source && self.ids == CopyIds::Fat)
    }
    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        self.directory.revalidate(cancel)?;
        let visible = native::open_relative(
            &self.directory.file,
            &self.name,
            FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            0,
        )
        .map_err(|e| error(&self.entry.item.path, e))?;
        if !self.ids.matches_binding(
            &self.file,
            &visible,
            &self.entry.item.path,
            self.entry.identity,
        )? || !self.revision.matches(
            Revision::of(&self.file, &self.entry.item.path)?,
            self.policy,
        ) {
            return Err(invalid(
                &self.entry.item.path,
                "consented destination changed",
            ));
        }
        Ok(())
    }
    fn open_merge_directory(
        &self,
        parent: &dyn TransferDirectory,
        name: &OsStr,
        unidentified_source: bool,
        cancel: &Cancellation,
    ) -> Result<Arc<dyn TransferDirectory>, FsError> {
        if self.ids.stable() && self.directory.stable_ancestry && !unidentified_source {
            return parent.open_merge_directory(name, self.entry(), cancel);
        }
        // On an ID-less share a saved entry cannot identify a later occupant of the
        // name. Derive the directory from the actual handle held since consent instead.
        if self.entry.item.kind != EntryKind::Directory
            || self.name != name
            || self.directory.path != parent.path()
            || self.directory.identity != parent.identity()
        {
            return Err(invalid(
                &self.entry.item.path,
                "merging requires the consented directory",
            ));
        }
        self.revalidate(cancel)?;
        let file = if self.ids.stable() {
            // The stable-ID target initially allowed delete sharing. Acquire the
            // traversal guard on the exact object, then validate its binding again.
            let file = native::reopen(
                &self.file,
                FILE_TRAVERSE | FILE_READ_ATTRIBUTES | DELETE | SYNCHRONIZE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
            )
            .map_err(|e| error(&self.entry.item.path, e))?;
            self.revalidate(cancel)?;
            file
        } else {
            if !self.can_open_merge_directory(unidentified_source) {
                return Err(unsupported(
                    &self.entry.item.path,
                    "cannot guard the merge directory against copying into itself",
                ));
            }
            self.file
                .try_clone()
                .map_err(|e| error(&self.entry.item.path, e))?
        };
        Ok(Arc::new(
            Directory::from_directory_handle(
                file,
                self.entry.item.path.clone(),
                self.entry.identity,
                self.ids,
            )
            .below(&self.directory),
        ))
    }
}

/// An exact consent pin: user commands, checksum and file-list outputs and Rename.
pub(super) fn prepare_target(
    directory: &Directory,
    name: &OsStr,
    cancel: &Cancellation,
) -> Result<Option<Arc<dyn TransferTarget>>, FsError> {
    prepare_target_with(directory, name, TransferRevisionPolicy::Exact, cancel)
}

/// A consent pin whose revalidation compares its revision under `policy`; Copy and Move
/// conflict pins and Move sources accept a moved ChangeTime (VIEW-05).
pub(super) fn prepare_target_with(
    directory: &Directory,
    name: &OsStr,
    policy: TransferRevisionPolicy,
    cancel: &Cancellation,
) -> Result<Option<Arc<dyn TransferTarget>>, FsError> {
    directory.revalidate(cancel)?;
    validate_name(name).map_err(|e| error(&directory.path, e))?;
    let path = directory.path.join(name);
    let file = match native::open_relative(
        &directory.file,
        name,
        FILE_READ_ATTRIBUTES | SYNCHRONIZE,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        FILE_OPEN,
        0,
    ) {
        Ok(file) => file,
        Err(failure) if failure.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(failure) => return Err(error(&path, failure)),
    };
    let (ids, observed) = directory.ids.child(&file, &path)?;
    let (file, traversal_guard) = if ids.stable() {
        (file, false)
    } else {
        // An ID-less target cannot be looked up again after its name is released.
        // Reopen the retained object with access that participates in share checks,
        // and keep its name pinned for the lifetime of the consent. For a directory,
        // also try to exclude source listing handles for a possible guarded merge.
        let ordinary_dir =
            Native::query(&file).map_err(|e| error(&path, e))?.kind() == EntryKind::Directory;
        let access = FILE_READ_ATTRIBUTES
            | SYNCHRONIZE
            | if ordinary_dir {
                FILE_TRAVERSE
            } else {
                FILE_READ_DATA
            };
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
        if ordinary_dir && let Ok(guard) = native::reopen(&file, access | DELETE, share) {
            (guard, true)
        } else {
            (
                native::reopen(&file, access, share).map_err(|e| error(&path, e))?,
                false,
            )
        }
    };
    let (entry, revision) = target_snapshot(
        &file,
        &path,
        policy,
        || {
            classified_using(&file, &path, |file, path| {
                if ids.stable() {
                    Ok(observed)
                } else {
                    ids.identity(file, path)
                }
            })
            .map(|(entry, _, _)| entry)
        },
        || {},
    )?;
    let namespace_owner = if directory.ids != CopyIds::Native {
        Default::default()
    } else {
        super::super::namespace::owner(&[entry.identity])
    };
    Ok(Some(Arc::new(Target {
        ids,
        entry,
        revision,
        policy,
        file,
        traversal_guard,
        name: name.to_owned(),
        directory: directory.clone(),
        _namespace_owner: namespace_owner,
    })))
}

/// The displayed entry has no ChangeTime; under `AcceptChangeTimeOnly` one that moved
/// while the entry was read still describes the same version.
fn target_snapshot(
    file: &File,
    path: &Path,
    policy: TransferRevisionPolicy,
    read_entry: impl FnOnce() -> Result<TransferEntry, FsError>,
    after_display_read: impl FnOnce(),
) -> Result<(TransferEntry, Revision), FsError> {
    let before = Revision::of(file, path)?;
    let display = read_entry()?;
    after_display_read();
    let revision = Revision::of(file, path)?;
    if !before.matches(revision, policy) {
        return Err(invalid(
            path,
            "destination changed while capturing conflict metadata",
        ));
    }
    Ok((display, revision))
}

pub(super) fn open_merge(
    directory: &Directory,
    name: &OsStr,
    expected: &TransferEntry,
    cancel: &Cancellation,
) -> Result<Arc<dyn TransferDirectory>, FsError> {
    directory.revalidate(cancel)?;
    validate_name(name).map_err(|e| error(&directory.path, e))?;
    let path = directory.path.join(name);
    if expected.item.kind != EntryKind::Directory || expected.item.path != path {
        return Err(invalid(
            &path,
            "merging requires the consented ordinary directory",
        ));
    }
    // An existing network folder with an ID still needs a physical traversal
    // guard if the server omitted the ID of an ancestor.
    let guard_access = if directory.ids.network() && !directory.stable_ancestry {
        DELETE
    } else {
        0
    };
    let file = native::open_relative(
        &directory.file,
        name,
        FILE_READ_ATTRIBUTES | FILE_TRAVERSE | SYNCHRONIZE | guard_access,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        FILE_OPEN,
        FILE_DIRECTORY_FILE,
    )
    .map_err(|e| error(&path, e))?;
    let (ids, id) = directory.ids.child(&file, &path)?;
    if ids == CopyIds::Network {
        return Err(unsupported(
            &path,
            "merging on this share requires the retained target handle",
        ));
    }
    if id != expected.identity
        || Native::query(&file).map_err(|e| error(&path, e))?.kind() != EntryKind::Directory
    {
        return Err(invalid(&path, "merge destination identity or type changed"));
    }
    Ok(Arc::new(
        Directory::from_directory_handle(file, path, id, ids).below(directory),
    ))
}

pub(in crate::transfer) fn supported(directory: &Directory) -> bool {
    directory.ids == CopyIds::Native && supported_volume(&directory.file)
}

/// Whether the volume that holds `folder` keeps a replaced file recoverable, as Replace
/// needs (`TransferCapabilities::recoverable_replacement`): NTFS or ReFS on a fixed drive.
/// Both give every file a stable 128-bit ID, rename within a volume without replacing,
/// and remove a name with POSIX delete semantics, which the capture, the publication and
/// the recovery's cleanup rely on (the platform's transfer tests run on both).
pub(in crate::transfer) fn supported_volume(folder: &File) -> bool {
    // The volume GUID root names the volume that holds the directory even when it is
    // mounted in a folder of another drive (a DOS path's drive letter would not).
    // Shares have no volume GUID; their DOS root reports a remote drive.
    let Ok(path) =
        final_path(folder, VOLUME_NAME_GUID).or_else(|_| final_path(folder, VOLUME_NAME_DOS))
    else {
        return false;
    };
    let Some(root) = path
        .ancestors()
        .find(|ancestor| ancestor.parent().is_none())
    else {
        return false;
    };
    let root: Vec<_> = root.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut filesystem = [0u16; 32];
    // SAFETY: the root is a terminated native handle-derived path; the output array
    // is writable. Unknown/remote/removable filesystems do not get recovery capability.
    unsafe {
        // DRIVE_FIXED is the documented GetDriveType value 3. Keeping this local
        // avoids enabling an unrelated WindowsProgramming feature for one constant.
        GetDriveTypeW(root.as_ptr()) == 3
            && GetVolumeInformationByHandleW(
                folder.as_raw_handle(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                filesystem.as_mut_ptr(),
                filesystem.len() as u32,
            ) != 0
            && recoverable_filesystem(&filesystem)
    }
}

/// Whether a volume's file system name (as `GetVolumeInformationByHandleW` returns it,
/// terminated) is one that keeps a replaced file recoverable: NTFS or ReFS.
fn recoverable_filesystem(name: &[u16]) -> bool {
    let end = name
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(name.len());
    matches!(
        String::from_utf16_lossy(&name[..end]).as_str(),
        "NTFS" | "ReFS"
    )
}

pub(super) struct Replacement {
    name: OsString,
    expected: Arc<dyn TransferTarget>,
    policy: TransferReplacementPolicy,
}

/// Keep the same guard that excluded writers and deleters before capture. The
/// receipt is for reporting only, never authority to reopen or delete anything.
pub(in crate::transfer) struct Displaced {
    pub(in crate::transfer) folder: Directory,
    pub(in crate::transfer) original: File,
}

impl Displaced {
    pub(in crate::transfer) fn discard_in(
        self,
        destination: &Directory,
        name: &OsStr,
        published: TransferIdentity,
        receipt: &mut TransferRecovery,
        mutation: &mut super::super::namespace::Mutation<'_>,
    ) -> Result<(), FsError> {
        let settled = Cancellation::default();
        self.folder.revalidate(&settled)?;
        let visible = destination.inspect(name, &settled)?;
        if !visible
            .is_some_and(|entry| entry.item.kind == EntryKind::File && entry.identity == published)
        {
            return Err(invalid(
                &destination.path.join(name),
                "replacement changed before cleanup",
            ));
        }
        // Replace explicitly covers this file even when it is read-only. Use
        // Delete's guarded disposition so surviving hard links keep their attributes.
        mutation
            .remove(&self.original, &settled, || {
                native::remove_confirmed(&self.original)
            })
            .map_err(|e| error(&receipt.path, e))?;
        // The name leaves its folder when the disposition handle closes. Report
        // the folder itself if it cannot be removed, never delete other children.
        drop(self.original);
        *receipt = TransferRecovery {
            path: self.folder.path.clone(),
            identity: Some(self.folder.identity),
        };
        self.folder.remove_empty_stage_in(mutation)
    }
}

impl Stage {
    pub(super) fn bind_replacement(
        &mut self,
        name: &OsStr,
        expected: Arc<dyn TransferTarget>,
        policy: TransferReplacementPolicy,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        if !matches!(
            policy,
            TransferReplacementPolicy::RecoverableCurrentEntry
                | TransferReplacementPolicy::DiscardCurrentEntry
        ) || !supported(&self.directory)
        {
            return Err(unsupported(
                &self.directory.path,
                "recoverable replacement requires local fixed NTFS; identity-conditional replacement is unsupported",
            ));
        }
        if self.published || self.cleaned {
            return Err(invalid(&self.path, "stage is no longer available"));
        }
        validate_name(name).map_err(|e| error(&self.path, e))?;
        let path = self.directory.path.join(name);
        if expected.entry().item.path != path || expected.entry().item.kind != EntryKind::File {
            return Err(unsupported(
                &path,
                "replacement requires a consented ordinary file",
            ));
        }
        self.directory.revalidate(cancel)?;
        expected.revalidate(cancel)?;
        self.replacement = Some(Replacement {
            name: name.to_owned(),
            expected,
            policy,
        });
        Ok(())
    }

    pub(super) fn replace(
        &mut self,
        name: &OsStr,
        cancel: &Cancellation,
        after_capture: impl FnOnce(),
    ) -> Result<TransferPublication, FsError> {
        super::super::namespace::change(cancel, |mutation| {
            self.replace_in(name, cancel, after_capture, mutation)
        })
    }
    fn replace_in(
        &mut self,
        name: &OsStr,
        cancel: &Cancellation,
        after_capture: impl FnOnce(),
        mutation: &mut super::super::namespace::Mutation<'_>,
    ) -> Result<TransferPublication, FsError> {
        if self.published || self.cleaned {
            return Err(invalid(&self.path, "stage is no longer available"));
        }
        let replacement = self
            .replacement
            .as_ref()
            .ok_or_else(|| invalid(&self.path, "stage has no replacement consent"))?;
        if replacement.name != name {
            return Err(invalid(
                &self.path,
                "replacement basename differs from consent",
            ));
        }
        if !supported(&self.directory) {
            return Err(unsupported(
                &self.path,
                "keeping a replaced item recoverable requires a local fixed NTFS volume",
            ));
        }
        self.directory.revalidate(cancel)?;
        replacement.expected.revalidate(cancel)?;
        let path = self.directory.path.join(name);
        // The conflict pin permits updates while a decision is pending. This separate
        // commit guard now excludes writers/deleters; incompatible opens fail safely.
        let original = native::open_relative(
            &self.directory.file,
            name,
            FILE_READ_ATTRIBUTES | DELETE | SYNCHRONIZE,
            FILE_SHARE_READ,
            FILE_OPEN,
            FILE_NON_DIRECTORY_FILE,
        )
        .map_err(|e| error(&path, e))?;
        let original_identity = identity(&original, &path)?;
        if original_identity != replacement.expected.entry().identity
            || entry(&original, &path)?.item.kind != EntryKind::File
        {
            return Err(invalid(
                &path,
                "replacement destination identity or type changed",
            ));
        }
        replacement.expected.revalidate(cancel)?;
        mutation.prepare_rename(&self.file, &self.directory.file, name, cancel)?;
        // DELETE lets a failed capture remove the still-empty private directory again.
        let recovery = create_named_directory_in(
            &self.directory,
            cancel,
            ".midnight-recovery-",
            DELETE,
            mutation,
        )?;
        let staged_path = recovery.path.join("replacement");
        let staged_identity = identity(&self.file, &self.path)?;
        if let Err(failure) = mutation.rename(
            &self.file,
            &recovery.file,
            OsStr::new("replacement"),
            cancel,
        ) {
            // Nothing entered the recovery directory: remove it, or report it as
            // recovery data instead of leaving an unreported hidden directory.
            let mut failure = error(&self.path, failure);
            let receipt = TransferRecovery {
                path: recovery.path.clone(),
                identity: Some(recovery.identity),
            };
            return match recovery.remove_empty_stage_in(mutation) {
                Ok(()) => Err(failure),
                Err(cleanup) => {
                    failure.message.push_str(&format!(
                        "; empty recovery directory cleanup failed: {cleanup}"
                    ));
                    Ok(TransferPublication::RecoveryRequired {
                        published: None,
                        recovery: vec![receipt],
                        error: failure,
                    })
                }
            };
        }
        // From this point, even the verified replacement is persistent recovery data.
        // Drop must close its handle without deleting it if any later step fails.
        self.published = true;
        self.path = staged_path.clone();
        let staged_receipt = TransferRecovery {
            path: staged_path,
            identity: Some(staged_identity),
        };
        let original_path = recovery.path.join("original");
        if let Err(failure) =
            mutation.rename(&original, &recovery.file, OsStr::new("original"), cancel)
        {
            return Ok(TransferPublication::RecoveryRequired {
                published: None,
                recovery: vec![staged_receipt],
                error: error(&path, failure),
            });
        }
        let mut original_receipt = TransferRecovery {
            path: original_path,
            identity: Some(original_identity),
        };
        after_capture();
        // The original is captured: a later cancellation no longer interrupts the
        // commit, which would leave the final name empty. A new final entry created
        // during the explicit gap wins; never remove it.
        let settled = Cancellation::default();
        let commit = self.directory.revalidate(&settled).and_then(|()| {
            mutation
                .rename(&self.file, &self.directory.file, name, &settled)
                .map_err(|e| error(&path, e))
        });
        if let Err(mut failure) = commit {
            // As native Move does: restore the original only into an absent final name.
            // Then only the verified stage remains recovery data; a gap winner keeps
            // both prior objects in recovery.
            let restore = mutation.rename(&original, &self.directory.file, name, &settled);
            let recovery = match restore {
                Ok(()) => vec![staged_receipt],
                Err(restore) => {
                    failure
                        .message
                        .push_str(&format!("; original retained for recovery: {restore}"));
                    vec![original_receipt, staged_receipt]
                }
            };
            return Ok(TransferPublication::RecoveryRequired {
                published: None,
                recovery,
                error: failure,
            });
        }
        self.path = path.clone();
        self.published_name = Some(name.to_owned());
        if replacement.policy == TransferReplacementPolicy::DiscardCurrentEntry {
            let displaced = Displaced {
                folder: recovery,
                original,
            };
            return Ok(
                match displaced.discard_in(
                    &self.directory,
                    name,
                    staged_identity,
                    &mut original_receipt,
                    mutation,
                ) {
                    Ok(()) => TransferPublication::Published(path),
                    Err(error) => TransferPublication::RecoveryRequired {
                        published: Some(path),
                        recovery: vec![original_receipt],
                        error,
                    },
                },
            );
        }
        Ok(TransferPublication::Replaced {
            path,
            recovery: original_receipt,
        })
    }
}

pub(in crate::transfer) fn rename_into_untracked(
    source: &File,
    parent: &File,
    name: &OsStr,
) -> io::Result<()> {
    let wide: Vec<_> = name.encode_wide().collect();
    let length = size_of::<FILE_RENAME_INFORMATION>() + wide.len() * 2;
    let mut buffer = vec![0u64; length.div_ceil(size_of::<u64>())];
    let information = buffer.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: aligned counted-name buffer and live source/parent handles. The name pointer
    // derives from the allocation, not from the one-element FileName field. ReplaceIfExists
    // stays false; RootDirectory anchors both capture and publication without path traversal.
    let code = unsafe {
        (*information).RootDirectory = parent.as_raw_handle();
        (*information).FileNameLength = (wide.len() * 2) as u32;
        ptr::copy_nonoverlapping(
            wide.as_ptr(),
            ptr::addr_of_mut!((*information).FileName).cast::<u16>(),
            wide.len(),
        );
        NtSetInformationFile(
            source.as_raw_handle(),
            &mut status,
            information.cast(),
            length as u32,
            FileRenameInformation,
        )
    };
    if code < 0 {
        // SAFETY: pure translation of a native error returned above.
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(code) } as i32,
        ));
    }
    Ok(())
}

#[cfg(test)]
fn create_recovery(directory: &Directory, cancel: &Cancellation) -> Result<Directory, FsError> {
    create_named_directory(directory, cancel, ".midnight-recovery-", 0)
}
pub(in crate::transfer) fn native_move_recovery_in(
    directory: &Directory,
    cancel: &Cancellation,
    mutation: &mut super::super::namespace::Mutation<'_>,
) -> Result<Directory, FsError> {
    create_named_directory_in(directory, cancel, ".midnight-recovery-", DELETE, mutation)
}
#[cfg(test)]
fn create_named_directory(
    directory: &Directory,
    cancel: &Cancellation,
    prefix: &str,
    additional_access: u32,
) -> Result<Directory, FsError> {
    super::super::namespace::change(cancel, |mutation| {
        create_named_directory_in(directory, cancel, prefix, additional_access, mutation)
    })
}
pub(in crate::transfer) fn source_stage_in(
    directory: &Directory,
    cancel: &Cancellation,
    mutation: &mut super::super::namespace::Mutation<'_>,
) -> Result<Directory, FsError> {
    create_named_directory_in(directory, cancel, ".midnight-move-", DELETE, mutation)
}
/// A Copy job's private staging folder in `directory` (`staging`): DELETE lets the job
/// remove it, empty, through this handle.
pub(super) fn staging_folder_in(
    directory: &Directory,
    cancel: &Cancellation,
    mutation: &mut super::super::namespace::Mutation<'_>,
) -> Result<Directory, FsError> {
    create_named_directory_in(directory, cancel, ".midnight-stage-", DELETE, mutation)
}
fn create_named_directory_in(
    directory: &Directory,
    cancel: &Cancellation,
    prefix: &str,
    additional_access: u32,
    mutation: &mut super::super::namespace::Mutation<'_>,
) -> Result<Directory, FsError> {
    for _ in 0..16 {
        checked(cancel, &directory.path)?;
        let mut random = [0u8; 16];
        getrandom::fill(&mut random)
            .map_err(|e| error(&directory.path, io::Error::other(e.to_string())))?;
        let suffix: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let name = OsString::from(format!("{prefix}{suffix}"));
        match mutation.create(
            &directory.file,
            &directory.path,
            &name,
            super::super::namespace::Creation::Private(EntryKind::Directory),
            cancel,
            || create_private_object(&directory.file, &name, additional_access, true, 0),
        ) {
            Ok(file) => return Directory::from_file(file, directory.path.join(name)),
            Err(failure) if failure.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(failure) => return Err(error(&directory.path, failure)),
        }
    }
    Err(invalid(
        &directory.path,
        "exclusive recovery directory names collided",
    ))
}

/// The process token's user SID, read once: it cannot change while the process runs, and
/// every staged file of a transfer needs it.
fn current_user() -> io::Result<Vec<u64>> {
    static USER: std::sync::OnceLock<Vec<u64>> = std::sync::OnceLock::new();
    if let Some(user) = USER.get() {
        return Ok(user.clone());
    }
    let user = query_current_user()?;
    Ok(USER.get_or_init(|| user).clone())
}

fn query_current_user() -> io::Result<Vec<u64>> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    let mut token = ptr::null_mut();
    // SAFETY: current process pseudo-handle is valid and token is writable.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful OpenProcessToken transfers a unique handle owned by this guard.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut needed = 0;
    // SAFETY: zero-size probe only writes needed; token handle remains live.
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            ptr::null_mut(),
            0,
            &mut needed,
        );
    }
    let mut user = vec![0u64; (needed as usize).div_ceil(8)];
    // SAFETY: aligned writable allocation has the requested native length.
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            user.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if (needed as usize) < size_of::<TOKEN_USER>() {
        return Err(io::Error::other("invalid token user"));
    }
    Ok(user)
}

fn trusted_recovery_parent(file: &File) -> io::Result<()> {
    let user = current_user()?;
    // SAFETY: current_user initialized the aligned TOKEN_USER and its contained SID.
    let user_sid = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let information = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut needed = 0;
    // SAFETY: a live READ_CONTROL handle and a zero-size output probe.
    unsafe {
        GetKernelObjectSecurity(
            file.as_raw_handle(),
            information,
            ptr::null_mut(),
            0,
            &mut needed,
        );
    }
    if needed == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut storage = vec![0u64; (needed as usize).div_ceil(8)];
    let length = needed as usize;
    let descriptor = storage.as_mut_ptr().cast();
    // SAFETY: the writable aligned allocation covers the probed native length.
    if unsafe {
        GetKernelObjectSecurity(
            file.as_raw_handle(),
            information,
            descriptor,
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    super::descriptor::checked(&storage, length)?;
    let trusted = |sid: PSID| {
        // SAFETY: SID pointers borrow the live descriptor/token buffers. Validate
        // before comparing; administrators/System are outside this isolation boundary.
        !sid.is_null()
            && unsafe {
                IsValidSid(sid) != 0
                    && (EqualSid(sid, user_sid) != 0
                        || IsWellKnownSid(sid, WinLocalSystemSid) != 0
                        || IsWellKnownSid(sid, WinBuiltinAdministratorsSid) != 0)
            }
    };
    let mut owner = ptr::null_mut();
    let mut defaulted = 0;
    let mut present = 0;
    let mut acl = ptr::null_mut();
    // SAFETY: successful security read initialized this descriptor and its borrowed outputs.
    let valid = unsafe {
        GetSecurityDescriptorOwner(descriptor, &mut owner, &mut defaulted) != 0
            && GetSecurityDescriptorDacl(descriptor, &mut present, &mut acl, &mut defaulted) != 0
    };
    if !valid || !trusted(owner) || present == 0 || acl.is_null() {
        return Err(io::Error::other(
            "untrusted owner or unrestricted source-parent DACL",
        ));
    }
    let mutable = DELETE
        | FILE_DELETE_CHILD
        | WRITE_DAC
        | WRITE_OWNER
        | windows_sys::Win32::Foundation::GENERIC_ALL;
    // SAFETY: the native descriptor contains a valid ACL while storage remains live.
    for index in 0..unsafe { (*acl).AceCount } {
        let mut raw = ptr::null_mut();
        // SAFETY: index is bounded by the initialized ACL's native entry count.
        if unsafe { GetAce(acl, u32::from(index), &mut raw) } == 0 || raw.is_null() {
            return Err(io::Error::other("invalid source-parent ACL"));
        }
        // SAFETY: GetAce returned a native ACE within the live descriptor.
        let header = unsafe { &*raw.cast::<ACE_HEADER>() };
        if u32::from(header.AceFlags) & INHERIT_ONLY_ACE != 0 {
            continue;
        }
        match header.AceType {
            1 => {} // ACCESS_DENIED_ACE_TYPE cannot grant a mutation right.
            0 => {
                // ACCESS_ALLOWED_ACE_TYPE
                if usize::from(header.AceSize) < size_of::<ACCESS_ALLOWED_ACE>() {
                    return Err(io::Error::other("short source-parent access ACE"));
                }
                // SAFETY: the checked native access-allowed ACE contains its mask and SID.
                let ace = unsafe { &*raw.cast::<ACCESS_ALLOWED_ACE>() };
                // The variable-length SID extends past the struct's SidStart field: derive
                // its pointer from the GetAce allocation pointer, not from the reference.
                // SAFETY: the offset lies inside the ACE whose size was checked above.
                let sid = unsafe {
                    raw.cast::<u8>()
                        .add(std::mem::offset_of!(ACCESS_ALLOWED_ACE, SidStart))
                        .cast()
                };
                if ace.Mask & mutable != 0 && !trusted(sid) {
                    return Err(io::Error::other(
                        "another identity can replace recovery entries or their parent",
                    ));
                }
            }
            _ => {
                return Err(io::Error::other(
                    "conditional/object source-parent ACL is unsupported",
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(in crate::transfer) fn create_private_directory(
    parent: &File,
    name: &OsStr,
    additional_access: u32,
) -> io::Result<File> {
    let cancel = Cancellation::default();
    super::super::namespace::change(&cancel, |mutation| {
        mutation
            .create_relative(parent, name, EntryKind::Directory, &cancel, || {
                create_private_object(parent, name, additional_access, true, 0)
            })
            .map_err(|e| error(Path::new(""), e))
    })
    .map_err(|error| io::Error::new(error.kind, error))
}

#[cfg(test)]
pub(super) fn create_private_file(parent: &File, name: &OsStr) -> io::Result<File> {
    let cancel = Cancellation::default();
    super::super::namespace::change(&cancel, |mutation| {
        mutation
            .create_relative(parent, name, EntryKind::File, &cancel, || {
                create_private_file_untracked(parent, name)
            })
            .map_err(|e| error(Path::new(""), e))
    })
    .map_err(|error| io::Error::new(error.kind, error))
}
// The namespace regression already owns its mutation turn; do not begin a nested one.
#[cfg(test)]
pub(in crate::transfer) fn create_private_file_for_namespace_test(
    parent: &File,
    name: &OsStr,
) -> io::Result<File> {
    create_private_file_untracked(parent, name)
}

#[cfg(test)]
fn create_private_file_untracked(parent: &File, name: &OsStr) -> io::Result<File> {
    create_private_file_with(parent, name, 0)
}

/// A private file created with `attributes` (encryption, which only creation applies).
pub(super) fn create_private_file_with(
    parent: &File,
    name: &OsStr,
    attributes: u32,
) -> io::Result<File> {
    create_private_object(
        parent,
        name,
        FILE_READ_DATA
            | FILE_WRITE_DATA
            | FILE_WRITE_ATTRIBUTES
            | DELETE
            | READ_CONTROL
            | WRITE_DAC
            | WRITE_OWNER,
        false,
        attributes,
    )
}

fn create_private_object(
    parent: &File,
    name: &OsStr,
    additional_access: u32,
    directory: bool,
    file_attributes: u32,
) -> io::Result<File> {
    use std::os::windows::io::FromRawHandle;
    let user = current_user()?;
    // SAFETY: successful native query initialized TOKEN_USER in the aligned buffer.
    let sid = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    // SAFETY: sid is owned by the live user buffer returned by GetTokenInformation.
    let acl_length = size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() - size_of::<u32>()
        + unsafe { GetLengthSid(sid) } as usize;
    let mut acl = vec![0u64; acl_length.div_ceil(8)];
    let acl_pointer = acl.as_mut_ptr().cast::<ACL>();
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let descriptor_pointer = (&mut descriptor as *mut SECURITY_DESCRIPTOR).cast();
    // SAFETY: descriptor/ACL allocations and token SID remain live through NtCreateFile.
    // A protected DACL grants only this token user access; inherited broad ACEs are excluded.
    let initialized = unsafe {
        InitializeAcl(acl_pointer, acl_length as u32, ACL_REVISION) != 0
            && AddAccessAllowedAce(acl_pointer, ACL_REVISION, FILE_ALL_ACCESS, sid) != 0
            && InitializeSecurityDescriptor(descriptor_pointer, 1) != 0
            && SetSecurityDescriptorDacl(descriptor_pointer, 1, acl_pointer, 0) != 0
            && SetSecurityDescriptorOwner(descriptor_pointer, sid, 0) != 0
            && SetSecurityDescriptorControl(
                descriptor_pointer,
                SE_DACL_PROTECTED,
                SE_DACL_PROTECTED,
            ) != 0
    };
    if !initialized {
        return Err(io::Error::last_os_error());
    }
    let mut wide: Vec<_> = name.encode_wide().collect();
    let bytes =
        u16::try_from(wide.len() * 2).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut unicode = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        Buffer: wide.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &mut unicode,
        SecurityDescriptor: &descriptor,
        ..Default::default()
    };
    let mut handle = ptr::null_mut();
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: relative counted name and private security descriptor outlive this synchronous
    // exclusive native creation; only success transfers ownership of handle to File.
    let code = unsafe {
        NtCreateFile(
            &mut handle,
            FILE_READ_ATTRIBUTES
                | SYNCHRONIZE
                | additional_access
                | if directory { FILE_TRAVERSE } else { 0 },
            &attributes,
            &mut status,
            ptr::null(),
            if directory {
                FILE_ATTRIBUTE_DIRECTORY
            } else if file_attributes != 0 {
                file_attributes
            } else {
                FILE_ATTRIBUTE_NORMAL
            },
            FILE_SHARE_READ | if directory { FILE_SHARE_WRITE } else { 0 },
            FILE_CREATE,
            (if directory {
                FILE_DIRECTORY_FILE
            } else {
                FILE_NON_DIRECTORY_FILE
            }) | FILE_OPEN_REPARSE_POINT
                | FILE_SYNCHRONOUS_IO_NONALERT,
            ptr::null(),
            0,
        )
    };
    if code < 0 {
        // SAFETY: pure native status conversion; no successful handle to release.
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(code) } as i32,
        ));
    }
    // SAFETY: successful exclusive creation transferred a unique live kernel handle.
    Ok(unsafe { File::from_raw_handle(handle) })
}

#[cfg(test)]
#[path = "transfer_recovery_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "transfer_preservation_tests.rs"]
mod preservation_tests;
