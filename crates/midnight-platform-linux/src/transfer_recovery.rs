//! Recoverable replacement exchanges names, not expected identities. Displaced
//! objects stay in a private directory until verified. Unexpected entries are always kept.
use super::*;
use midnight_core::{TransferRecovery, TransferRevisionPolicy};
use rustix::fs::{RenameFlags, renameat_with};
use std::ffi::OsString;

impl Directory {
    #[cfg(test)]
    pub(in crate::transfer) fn source_stage(&self, cancel: &Cancellation) -> Result<Self, FsError> {
        namespace::change(cancel, |mut change| {
            self.source_stage_in(cancel, &mut change)
        })
    }
    pub(in crate::transfer) fn remove_empty_stage(&self, stage: Self) -> Result<(), FsError> {
        namespace::change(&Cancellation::default(), |mut change| {
            self.remove_empty_stage_in(stage, &mut change)
        })
    }
    pub(in crate::transfer) fn native_file(&self) -> &File {
        &self.file
    }

    /// Ends a replacement that failed before anything entered `recovery`, the private
    /// directory a change created for it in this directory: removes that empty
    /// directory, or reports it as a residual instead of leaking it silently, and
    /// returns `failure`. A directory removed before this directory's sync failed is no
    /// residual.
    pub(in crate::transfer) fn remove_unused_recovery(
        &self,
        recovery: Self,
        failure: FsError,
        change: &mut namespace::Change<'_>,
    ) -> Result<TransferPublication, FsError> {
        match self.discard_empty_recovery(recovery, failure, change) {
            (failure, None) => Err(failure),
            (failure, Some(residual)) => Ok(TransferPublication::RecoveryRequired {
                published: None,
                recovery: vec![residual],
                error: failure,
            }),
        }
    }

    /// Removes `recovery`, a private directory in this directory that holds nothing
    /// (again). Returns `failure` with any cleanup problem added, and the directory as a
    /// residual if it may remain.
    fn discard_empty_recovery(
        &self,
        recovery: Self,
        mut failure: FsError,
        change: &mut namespace::Change<'_>,
    ) -> (FsError, Option<TransferRecovery>) {
        let residual = TransferRecovery {
            path: recovery.path.clone(),
            identity: Some(recovery.identity),
        };
        match self.remove_empty_stage_checked(recovery, change) {
            Ok(()) => (failure, None),
            Err(StageRemovalError::Unsynced(sync)) => {
                failure.message.push_str(&format!(
                    "; the empty recovery directory was removed, but that removal may not \
                     be durable: {sync}"
                ));
                (failure, None)
            }
            Err(StageRemovalError::Retained(cleanup, _)) => {
                failure
                    .message
                    .push_str(&format!("; empty recovery directory cleanup: {cleanup}"));
                (failure, Some(residual))
            }
        }
    }
}

pub(in crate::transfer) fn supported(directory: &Directory) -> bool {
    rustix::fs::fstatfs(&*directory.file)
        .map(|stat| supported_type(stat.f_type as u64))
        .unwrap_or(false)
}

/// Whether a Move may take its source out of `directory` and remove it once its copy is
/// verified: a local filesystem whose renames and unlinks commit or fail where they run
/// and that grants read leases (ext2/3/4, XFS, Btrfs, tmpfs, and F2FS while its mount
/// keeps fsync durable), as `native_location::local_filesystem` decides. Network and FUSE
/// mounts are left out, where a failed request can have executed on the server.
pub(in crate::transfer) fn move_source_supported(directory: &Directory) -> bool {
    native_location::local_filesystem(&directory.file, &directory.path).unwrap_or(false)
}

/// Whether a filesystem of `statfs` type `magic` keeps a replaced file recoverable, as
/// Replace needs (`TransferCapabilities::recoverable_replacement`).
pub(in crate::transfer) fn supported_type(magic: u64) -> bool {
    // Qualify local ext filesystems first. Never extend local commit/error claims to
    // NFS/SMB/unknown mounts, where a failed request can have executed on the server.
    magic == EXT4_MAGIC
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::transfer) struct Revision {
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
    mode: u32,
}
impl Revision {
    /// Whether `current` is still this pinned revision under `policy`. Accepting a moved
    /// ctime (VIEW-05) still requires the same length, mtime and mode; the caller checks
    /// the device and inode separately.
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
        Ok(Self {
            size: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
            mode: metadata.mode(),
        })
    }
    pub(in crate::transfer) fn after_rename_matches(self, other: Self) -> bool {
        // Our exchange itself updates ctime. It cannot be a post-exchange version token.
        self.size == other.size && self.modified == other.modified && self.mode == other.mode
    }
    /// Whether a Move source's `current` revision is still this pinned one. Under the
    /// transfer policy its permissions (mode, and so ctime) may change before a Retry,
    /// as the user may fix them; the length and mtime must hold. Exact keeps everything.
    fn same_source(self, current: Self, policy: TransferRevisionPolicy) -> bool {
        match policy {
            TransferRevisionPolicy::Exact => self == current,
            TransferRevisionPolicy::AcceptChangeTimeOnly => {
                self.size == current.size && self.modified == current.modified
            }
        }
    }
}

struct Target {
    directory: Directory,
    name: OsString,
    file: File,
    entry: TransferEntry,
    revision: Revision,
    policy: TransferRevisionPolicy,
}
impl TransferTarget for Target {
    fn entry(&self) -> &TransferEntry {
        &self.entry
    }
    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        self.directory.revalidate(cancel)?;
        let visible = open_target(&self.directory, &self.name)?;
        if identity(&visible, &self.entry.item.path)? != self.entry.identity
            || !self.revision.matches(
                Revision::of(&self.file, &self.entry.item.path)?,
                self.policy,
            )
        {
            return Err(invalid(
                &self.entry.item.path,
                "consented destination changed",
            ));
        }
        Ok(())
    }
}

/// Open `name` in `directory` as the entry itself, never following it.
pub(in crate::transfer) fn open_target(
    directory: &Directory,
    name: &OsStr,
) -> Result<File, FsError> {
    let path = directory.path.join(name);
    openat2(
        &*directory.file,
        name,
        OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
        RESOLVE,
    )
    .map(File::from)
    .map_err(|e| error(&path, e.into()))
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
/// conflict pins accept a moved ctime (VIEW-05). Move sources use [`SourcePin`].
pub(super) fn prepare_target_with(
    directory: &Directory,
    name: &OsStr,
    policy: TransferRevisionPolicy,
    cancel: &Cancellation,
) -> Result<Option<Arc<dyn TransferTarget>>, FsError> {
    Ok(pin(directory, name, policy, cancel)?
        .map(|target| Arc::new(target) as Arc<dyn TransferTarget>))
}

fn pin(
    directory: &Directory,
    name: &OsStr,
    policy: TransferRevisionPolicy,
    cancel: &Cancellation,
) -> Result<Option<Target>, FsError> {
    directory.revalidate(cancel)?;
    validate_name(name, &directory.path)?;
    let file = match open_target(directory, name) {
        Ok(file) => file,
        Err(failure) if failure.kind == io::ErrorKind::NotFound => return Ok(None),
        Err(failure) => return Err(failure),
    };
    let path = directory.path.join(name);
    let (entry, revision) = target_snapshot(&file, &path, policy, || {})?;
    Ok(Some(Target {
        entry,
        revision,
        policy,
        file,
        name: name.to_owned(),
        directory: directory.clone(),
    }))
}

/// A Move source at its name. Like a consented destination it must stay the same
/// object with the same content. Under the transfer policy its permissions (mode and
/// ctime) may change between attempts, as the user may make a refused source writable
/// and retry; under Exact (Rename's capture) nothing may change.
pub(in crate::transfer) struct SourcePin(Target);
impl SourcePin {
    pub(in crate::transfer) fn prepare(
        directory: &Directory,
        name: &OsStr,
        policy: TransferRevisionPolicy,
        cancel: &Cancellation,
    ) -> Result<Option<Self>, FsError> {
        Ok(pin(directory, name, policy, cancel)?.map(Self))
    }
    pub(in crate::transfer) fn entry(&self) -> &TransferEntry {
        &self.0.entry
    }
    pub(in crate::transfer) fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        let Target {
            directory,
            name,
            file,
            entry,
            revision,
            policy,
        } = &self.0;
        let path = &entry.item.path;
        directory.revalidate(cancel)?;
        if identity(&open_target(directory, name)?, path)? != entry.identity {
            return Err(invalid(path, "the source was replaced after it was chosen"));
        }
        if !revision.same_source(Revision::of(file, path)?, *policy) {
            return Err(invalid(path, "the source changed after it was chosen"));
        }
        Ok(())
    }
}

/// The displayed entry has no ctime; under `AcceptChangeTimeOnly` one that moved while the
/// entry was read still describes the same version.
fn target_snapshot(
    file: &File,
    path: &Path,
    policy: TransferRevisionPolicy,
    after_display_read: impl FnOnce(),
) -> Result<(TransferEntry, Revision), FsError> {
    let before = Revision::of(file, path)?;
    let display = entry(file, path)?;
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
    validate_name(name, &directory.path)?;
    let path = directory.path.join(name);
    if expected.item.kind != EntryKind::Directory || expected.item.path != path {
        return Err(invalid(
            &path,
            "merging requires the consented ordinary directory",
        ));
    }
    let file = File::from(
        openat2(
            &*directory.file,
            name,
            DIRECTORY | OFlags::NOFOLLOW,
            Mode::empty(),
            RESOLVE,
        )
        .map_err(|e| error(&path, e.into()))?,
    );
    if identity(&file, &path)? != expected.identity {
        return Err(invalid(&path, "merge destination identity changed"));
    }
    let mut child = Directory::from_file(file, path)?;
    child.copy_dirty = directory.copy_dirty.clone();
    Ok(Arc::new(child))
}

#[derive(Clone, Copy)]
pub(in crate::transfer) struct Displaced {
    pub(in crate::transfer) identity: TransferIdentity,
    pub(in crate::transfer) revision: Revision,
    pub(in crate::transfer) policy: TransferReplacementPolicy,
}

pub(super) struct Replacement {
    name: OsString,
    expected: Arc<dyn TransferTarget>,
    displaced: Displaced,
}

impl Stage {
    pub(super) fn bind_replacement(
        &mut self,
        name: &OsStr,
        expected: Arc<dyn TransferTarget>,
        policy: TransferReplacementPolicy,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        if policy == TransferReplacementPolicy::ConditionalIdentity || !supported(&self.directory) {
            return Err(unsupported(
                &self.directory.path,
                "identity-conditional replacement is unsupported",
            ));
        }
        if self.published || self.file.is_none() {
            return Err(invalid(
                &self.directory.path,
                "stage is no longer available",
            ));
        }
        validate_name(name, &self.directory.path)?;
        let path = self.directory.path.join(name);
        if expected.entry().item.path != path || expected.entry().item.kind != EntryKind::File {
            return Err(unsupported(
                &path,
                "replacement requires a consented ordinary file",
            ));
        }
        self.directory.revalidate(cancel)?;
        expected.revalidate(cancel)?;
        let visible = open_target(&self.directory, name)?;
        if identity(&visible, &path)? != expected.entry().identity {
            return Err(invalid(&path, "replacement destination identity changed"));
        }
        let revision = Revision::of(&visible, &path)?;
        expected.revalidate(cancel)?;
        self.replacement = Some(Replacement {
            name: name.to_owned(),
            displaced: Displaced {
                identity: expected.entry().identity,
                revision,
                policy,
            },
            expected,
        });
        Ok(())
    }

    pub(super) fn replace(
        &mut self,
        name: &OsStr,
        cancel: &Cancellation,
        before_exchange: impl FnOnce(),
    ) -> Result<TransferPublication, FsError> {
        namespace::change(cancel, |mut change| {
            self.replace_in(name, cancel, before_exchange, &mut change)
        })
    }
}

pub(super) fn create_recovery(
    directory: &Directory,
    cancel: &Cancellation,
    change: &mut namespace::Change<'_>,
) -> Result<Directory, FsError> {
    create_named_directory(directory, cancel, ".midnight-recovery-", change)
}

pub(super) fn create_named_directory(
    directory: &Directory,
    cancel: &Cancellation,
    prefix: &str,
    change: &mut namespace::Change<'_>,
) -> Result<Directory, FsError> {
    for _ in 0..16 {
        let mut random = [0u8; 16];
        File::open("/dev/urandom")
            .and_then(|mut file| file.read_exact(&mut random))
            .map_err(|e| error(&directory.path, e))?;
        let suffix: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let name = OsString::from(format!("{prefix}{suffix}"));
        if let Some(transaction) = change.as_mut() {
            let pin = match directory.namespace.private_pin(
                &directory.file,
                &directory.path,
                &name,
                directory.link_mount.as_ref(),
                cancel,
            ) {
                Ok(pin) => pin,
                Err(failure) if failure.kind == io::ErrorKind::AlreadyExists => continue,
                Err(failure) => return Err(failure),
            };
            if !transaction.reserve_private_child(Some(pin), cancel)? {
                continue;
            }
        }
        // The created directory is pinned, owned and exactly owner-only; it is used
        // directly rather than reopened and rebuilt.
        match directory.create_child_directory(&name, cancel, change, NewDirectory::Private) {
            Ok(created) => {
                change.created_private(created.identity);
                return Ok(created);
            }
            Err(failure) if failure.kind == io::ErrorKind::AlreadyExists => continue,
            Err(failure) => return Err(failure),
        }
    }
    Err(invalid(
        &directory.path,
        "exclusive recovery directory names collided",
    ))
}

#[cfg(test)]
#[path = "transfer_recovery_tests.rs"]
mod tests;

impl Directory {
    pub(in crate::transfer) fn source_stage_in(
        &self,
        cancel: &Cancellation,
        change: &mut namespace::Change<'_>,
    ) -> Result<Self, FsError> {
        create_named_directory(self, cancel, ".midnight-move-", change)
    }
}

/// Why an empty stage was not cleanly removed.
pub(in crate::transfer) enum StageRemovalError {
    /// The stage was not removed and may remain. Its handle comes back, so that its
    /// owner can still use it, or remove or report it later, instead of dropping it.
    Retained(FsError, Box<Directory>),
    /// The stage was removed; only syncing its parent failed, so the removal may
    /// not survive a crash.
    Unsynced(FsError),
}

impl Directory {
    pub(in crate::transfer) fn remove_empty_stage_in(
        &self,
        stage: Self,
        change: &mut namespace::Change<'_>,
    ) -> Result<(), FsError> {
        self.remove_empty_stage_checked(stage, change)
            .map_err(|failure| match failure {
                StageRemovalError::Retained(error, _) | StageRemovalError::Unsynced(error) => error,
            })
    }

    /// `remove_empty_stage_in`, telling a stage that may remain (handed back) apart
    /// from one that was removed before syncing its parent failed.
    pub(in crate::transfer) fn remove_empty_stage_checked(
        &self,
        stage: Self,
        change: &mut namespace::Change<'_>,
    ) -> Result<(), StageRemovalError> {
        self.remove_empty_stage_syncing(stage, change, true)
    }

    /// `remove_empty_stage_checked` without syncing this directory, for a caller that
    /// syncs it right after together with other folders; never `Unsynced`.
    pub(in crate::transfer) fn remove_empty_stage_unsynced(
        &self,
        stage: Self,
        change: &mut namespace::Change<'_>,
    ) -> Result<(), StageRemovalError> {
        self.remove_empty_stage_syncing(stage, change, false)
    }

    fn remove_empty_stage_syncing(
        &self,
        stage: Self,
        change: &mut namespace::Change<'_>,
        sync: bool,
    ) -> Result<(), StageRemovalError> {
        let cleanup = Cancellation::default();
        let removed = self.stage_name(&stage, &cleanup).and_then(|name| {
            // The parent is held and protected; the private random name is checked
            // without following links. Linux rmdir refuses nonempty directories.
            // As with creation, same-UID/privileged namespace mutation is not isolated.
            // A stage this change created is covered by the reservation made at its
            // creation, as its raw capture, publication and restoration renames are:
            // nothing more is reserved, so no peer can refuse its removal after this
            // change's first mutation. A stage reused from an earlier change
            // (`reuse_stage_in`), or removed by `remove_empty_stage` in a change of its
            // own, is announced again.
            if !change.created_here(stage.identity) {
                self.namespace_announce(&name, change, &cleanup)?;
            }
            if self.link_mount.is_some() {
                self.check_recovery_parent(&cleanup)?;
            }
            rustix::fs::unlinkat(&*self.file, &name, AtFlags::REMOVEDIR)
                .map_err(|e| error(&stage.path, e.into()))?;
            Ok(name)
        });
        let name = match removed {
            Ok(name) => name,
            Err(failure) => return Err(StageRemovalError::Retained(failure, Box::new(stage))),
        };
        // An observer reserved inside the stage (the witness of a replacement's recovery
        // item) can outlive it in the host. Nothing can be bound in the removed stage
        // again, so the observer certifies its removal instead of failing its refresh on
        // the missing parent, and it releases its handle of the stage first: that handle
        // would keep the stage's own retirement below from certifying its close.
        stage.namespace.parent_removed();
        let synced = if sync {
            sync_folder(&self.file, &self.path)
                .map_err(|e| StageRemovalError::Unsynced(error(&stage.path, e)))
        } else {
            Ok(())
        };
        let Directory { file, .. } = stage;
        let closed = match Arc::try_unwrap(file) {
            Ok(file) => {
                drop(file);
                true
            }
            Err(retained) => {
                drop(retained);
                false
            }
        };
        self.namespace_changed(&name);
        self.namespace.retired(&name, closed);
        synced
    }

    /// Announces again, in this turn, an empty stage that its owner kept from an
    /// earlier turn (a `StageRemovalError::Retained` stage), before anything is renamed
    /// into it. As for its removal, the stage must still be this protected directory's
    /// child under its private name.
    pub(in crate::transfer) fn reuse_stage_in(
        &self,
        stage: &Self,
        cancel: &Cancellation,
        change: &mut namespace::Change<'_>,
    ) -> Result<(), FsError> {
        let name = self.stage_name(stage, cancel)?;
        self.namespace_announce(&name, change, cancel)
    }

    /// The private name of `stage`, while this directory is still a protected recovery
    /// parent and `stage` is still its child under that name.
    fn stage_name(&self, stage: &Self, cancel: &Cancellation) -> Result<OsString, FsError> {
        self.check_recovery_parent(cancel)?;
        stage.revalidate(cancel)?;
        let name = stage
            .path
            .file_name()
            .ok_or_else(|| invalid(&stage.path, "temporary directory needs a basename"))?
            .to_owned();
        if stage.path.parent() != Some(self.path.as_path())
            || self.inspect(&name, cancel)?.map(|entry| entry.identity) != Some(stage.identity)
        {
            return Err(invalid(&stage.path, "temporary directory identity changed"));
        }
        Ok(name)
    }
}

impl Stage {
    fn replace_in(
        &mut self,
        name: &OsStr,
        cancel: &Cancellation,
        before_exchange: impl FnOnce(),
        change: &mut namespace::Change<'_>,
    ) -> Result<TransferPublication, FsError> {
        if self.published || self.file.is_none() {
            return Err(invalid(
                &self.directory.path,
                "stage is no longer available",
            ));
        }
        let replacement = self
            .replacement
            .as_ref()
            .ok_or_else(|| invalid(&self.directory.path, "stage has no replacement consent"))?;
        if replacement.name != name {
            return Err(invalid(
                &self.directory.path,
                "replacement basename differs from consent",
            ));
        }
        if !supported(&self.directory) {
            return Err(unsupported(
                &self.directory.path,
                "keeping a replaced item recoverable requires a local ext filesystem",
            ));
        }
        self.directory.revalidate(cancel)?;
        replacement.expected.revalidate(cancel)?;
        let displaced = replacement.displaced;
        // Capture X before any recovery mutation. The same observer later retains
        // both X and the replacement Y, including while old read guards remain.
        self.directory
            .namespace_reserve_file(name, change, cancel)?;
        // Announce the displaced selected binding before creating any recovery
        // name. Its private subtree subsequently covers the new "item" binding.
        self.directory.namespace_announce(name, change, cancel)?;
        let recovery = create_recovery(&self.directory, cancel, change)?;
        // A pre-exchange failure can leave the new object only in recovery/item.
        // Its file identity needs an independent observer, not just path coverage
        // by the enclosing private recovery directory. That reservation follows the
        // directory's creation, so a refusal of it or of its announcement (or a
        // cancellation) removes the still-empty directory without another reservation,
        // which also certifies the removal of an observer the host already accepted:
        // the refusal stays this change's last one, and the engine repeats the
        // publication.
        if let Err(failure) = recovery
            .namespace_reserve_file(OsStr::new("item"), change, cancel)
            .and_then(|()| recovery.namespace_announce(OsStr::new("item"), change, cancel))
        {
            return self
                .directory
                .remove_unused_recovery(recovery, failure, change);
        }
        let retained = recovery.path.join("item");
        let linked = (|| {
            let file = self.file().map_err(|e| error(&retained, e))?;
            let staged_identity = identity(file, &retained)?;
            let descriptor = format!("/proc/self/fd/{}", file.as_raw_fd());
            checked(cancel, &retained)?;
            linkat(
                CWD,
                descriptor.as_str(),
                &*recovery.file,
                "item",
                AtFlags::SYMLINK_FOLLOW,
            )
            .map_err(|e| error(&retained, e.into()))?;
            Ok(staged_identity)
        })();
        let staged_identity = match linked {
            Ok(identity) => identity,
            // Nothing was linked, so the private recovery directory is still empty.
            Err(failure) => {
                return self
                    .directory
                    .remove_unused_recovery(recovery, failure, change);
            }
        };
        // The linked verified bytes now belong to persistent recovery. No subsequent error
        // or Drop may silently remove this link. Retrying requires an explicit new job.
        self.published = true;
        recovery.namespace_changed(OsStr::new("item"));
        let path = self.directory.path.join(name);
        let stage_receipt = TransferRecovery {
            path: retained.clone(),
            identity: Some(staged_identity),
        };
        let preparation = self
            .directory
            .revalidate(cancel)
            .and_then(|()| replacement.expected.revalidate(cancel));
        if let Err(error) = preparation {
            return Ok(TransferPublication::RecoveryRequired {
                published: None,
                recovery: vec![stage_receipt],
                error,
            });
        }
        before_exchange();
        if let Err(error) = checked(cancel, &path) {
            return Ok(TransferPublication::RecoveryRequired {
                published: None,
                recovery: vec![stage_receipt],
                error,
            });
        }
        // Unlike O_TMPFILE, renameat2 takes a source name. The private directory
        // excludes other UIDs, not this UID/root. Detect a substituted source link;
        // never report an exchange of an unverified inode as a successful copy.
        let linked_identity =
            open_target(&recovery, OsStr::new("item")).and_then(|file| identity(&file, &retained));
        match linked_identity {
            Ok(linked) if linked == staged_identity => {}
            Ok(linked) => {
                return Ok(TransferPublication::RecoveryRequired {
                    published: None,
                    recovery: vec![TransferRecovery {
                        path: retained,
                        identity: Some(linked),
                    }],
                    error: invalid(&path, "the protected recovery stage identity changed"),
                });
            }
            Err(error) if error.kind == io::ErrorKind::NotFound => {
                // The linked item is gone, so the private recovery directory holds
                // nothing again: remove it, or report it rather than leak it silently.
                let (error, residual) = self
                    .directory
                    .discard_empty_recovery(recovery, error, change);
                return Ok(TransferPublication::RecoveryRequired {
                    published: None,
                    recovery: residual.into_iter().collect(),
                    error,
                });
            }
            Err(error) => {
                return Ok(TransferPublication::RecoveryRequired {
                    published: None,
                    recovery: vec![TransferRecovery {
                        path: retained,
                        identity: None,
                    }],
                    error,
                });
            }
        }
        if let Err(failure) = renameat_with(
            &*recovery.file,
            "item",
            &*self.directory.file,
            name,
            RenameFlags::EXCHANGE,
        ) {
            return Ok(TransferPublication::RecoveryRequired {
                published: None,
                recovery: vec![stage_receipt],
                error: error(&path, failure.into()),
            });
        }
        self.published_name = Some(name.to_owned());
        self.directory.namespace_changed(name);
        recovery.namespace_changed(OsStr::new("item"));
        Ok(displaced.finish_exchange(&self.directory, name, staged_identity, recovery, change))
    }
}

impl Displaced {
    /// File and link publication both exchange the staged "item" with the target.
    pub(super) fn finish_exchange(
        self,
        parent: &Directory,
        name: &OsStr,
        published: TransferIdentity,
        stage: Directory,
        change: &mut namespace::Change<'_>,
    ) -> TransferPublication {
        let path = parent.path.join(name);
        let item = OsStr::new("item");
        let retained = stage.path.join(item);
        let displaced = open_target(&stage, item)
            .and_then(|file| Ok((identity(&file, &retained)?, Revision::of(&file, &retained)?)));
        let (displaced_identity, revision) = match displaced {
            Ok(value) => value,
            Err(error) => {
                return TransferPublication::RecoveryRequired {
                    published: Some(path),
                    recovery: vec![TransferRecovery {
                        path: retained,
                        identity: None,
                    }],
                    error,
                };
            }
        };
        let receipt = TransferRecovery {
            path: retained,
            identity: Some(displaced_identity),
        };
        if displaced_identity != self.identity || !self.revision.after_rename_matches(revision) {
            return TransferPublication::RecoveryRequired {
                published: Some(path.clone()),
                recovery: vec![receipt],
                error: invalid(
                    &path,
                    "a concurrent destination change was retained in recovery",
                ),
            };
        }
        if let Err(failure) = stage.file.sync_all().and_then(|()| parent.file.sync_all()) {
            return TransferPublication::RecoveryRequired {
                published: Some(path.clone()),
                recovery: vec![receipt],
                error: error(&path, failure),
            };
        }
        if self.policy != TransferReplacementPolicy::DiscardCurrentEntry {
            return TransferPublication::Replaced {
                path,
                recovery: receipt,
            };
        }
        let mut recovery = vec![receipt];
        let verified = Self { revision, ..self };
        match verified.discard(
            parent,
            stage,
            item,
            (parent, name, published),
            &mut recovery,
            change,
        ) {
            Ok(()) => TransferPublication::Published(path),
            Err(error) => TransferPublication::RecoveryRequired {
                published: Some(path),
                recovery,
                error,
            },
        }
    }

    /// The exchange has been synced. Recheck both bindings and the exact post-exchange
    /// revision before unlinking the private name. All names are still covered by this
    /// change's reservations. Recovery paths are only for reporting.
    pub(in crate::transfer) fn discard(
        self,
        parent: &Directory,
        stage: Directory,
        item: &OsStr,
        published: (&Directory, &OsStr, TransferIdentity),
        recovery: &mut Vec<TransferRecovery>,
        change: &mut namespace::Change<'_>,
    ) -> Result<(), FsError> {
        let cleanup = Cancellation::default();
        parent.stage_name(&stage, &cleanup)?;
        stage.check_recovery_parent(&cleanup)?;
        let (target, name, published_identity) = published;
        target.revalidate(&cleanup)?;
        let path = target.path.join(name);
        if identity(&open_target(target, name)?, &path)? != published_identity {
            return Err(invalid(&path, "the published destination identity changed"));
        }
        let retained = stage.path.join(item);
        let file = open_target(&stage, item)?;
        let current = identity(&file, &retained)?;
        if current != self.identity || Revision::of(&file, &retained)? != self.revision {
            *recovery = vec![TransferRecovery {
                path: retained.clone(),
                identity: Some(current),
            }];
            return Err(invalid(
                &retained,
                "the displaced entry changed during publication",
            ));
        }
        rustix::fs::unlinkat(&*stage.file, item, AtFlags::empty())
            .map_err(|failure| error(&retained, failure.into()))?;
        stage.namespace_changed(item);
        recovery.clear();
        match parent.remove_empty_stage_checked(stage, change) {
            Ok(()) => Ok(()),
            Err(StageRemovalError::Unsynced(error)) => Err(error),
            Err(StageRemovalError::Retained(error, stage)) => {
                recovery.push(TransferRecovery {
                    path: stage.path.clone(),
                    identity: Some(stage.identity),
                });
                Err(error)
            }
        }
    }
}
