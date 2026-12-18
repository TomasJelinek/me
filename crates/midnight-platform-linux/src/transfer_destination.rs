use super::*;
use midnight_core::{
    StagedTransferFile, TransferCapabilities, TransferPublication, TransferReplacementPolicy,
    TransferTarget,
};
use rustix::fs::{AtFlags, linkat, mkdirat};
use std::{
    ffi::OsString,
    io::{Read, Seek, SeekFrom, Write},
    os::fd::AsRawFd,
};

#[path = "transfer_copy_sync.rs"]
mod copy_sync;
#[path = "transfer_link_stage.rs"]
mod link_stage;
#[cfg(test)]
#[path = "transfer_link_stage_tests.rs"]
mod link_stage_tests;
#[cfg(test)]
#[path = "transfer_permissions_tests.rs"]
mod permissions_tests;
#[path = "transfer_preservation.rs"]
mod preservation;
#[path = "transfer_recovery.rs"]
pub(super) mod recovery;

const RECOVERY_PARENT: &str = "Private recovery requires a parent that other users cannot change: owned by you or root, and sticky or writable only by you and your private group. Choose Copy to retain the source; no Move fallback is performed.";
const COPY_PARENT: &str = "Copy creates folders only inside a parent that other users cannot change: owned by you or root, and sticky or writable only by you and your private group.";

/// The mode a copy publishes, as `cp` without `-p` gives it: the source's read, write
/// and execute bits for user, group and other, masked by the process umask.
/// Group inheritance on a directory is handled separately.
fn published_mode(source: u32) -> u32 {
    source & 0o777 & !process_umask()
}

/// The process umask, read once without changing it: setting it to learn it would race
/// with other threads creating files. When it cannot be read, the most private mask.
fn process_umask() -> u32 {
    static UMASK: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *UMASK.get_or_init(|| {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| {
                status
                    .lines()
                    .find_map(|line| line.strip_prefix("Umask:"))
                    .and_then(|value| u32::from_str_radix(value.trim(), 8).ok())
            })
            .unwrap_or(0o077)
    })
}

/// Flushes the names the folder `file` (at `path`) holds to disk.
pub(super) fn sync_folder(file: &File, path: &Path) -> io::Result<()> {
    #[cfg(test)]
    observe::synced(path);
    #[cfg(not(test))]
    let _ = path;
    file.sync_all()
}

/// Lets a test see each folder a transfer flushes (`sync_folder`), as it flushes it.
#[cfg(test)]
pub(super) mod observe {
    use std::{cell::RefCell, path::Path};

    type Observer = Box<dyn FnMut(&Path)>;

    thread_local! {
        static SYNCED: RefCell<Option<Observer>> = const { RefCell::new(None) };
    }

    /// Calls `observer` with each folder this thread flushes while `run` runs.
    pub(in crate::transfer) fn synced_folders<T>(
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

/// The use of a directory created by this provider.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NewDirectory {
    /// A copied folder. Where a filesystem cannot store POSIX modes, its
    /// mount-provided permissions are accepted only while no other user can
    /// write to it (group write only for the user's private group, without an
    /// access ACL); ownership is still required. Copy requires a protected
    /// parent, so the module rule's equally-open-parent case does not apply.
    Copy,
    /// Private Move staging or replacement recovery: exactly mode 0700.
    Private,
}

#[derive(Clone)]
pub(super) struct Directory {
    file: Arc<File>,
    path: PathBuf,
    identity: TransferIdentity,
    namespace: Arc<namespace::Bindings>,
    link_mount: Option<Arc<directory_links::MountAnchor>>,
    /// Created by this provider as a copied folder: only such a folder later takes
    /// the source folder's permissions.
    copied: bool,
    copy_dirty: Option<Arc<std::sync::atomic::AtomicBool>>,
}
impl Directory {
    pub(in crate::transfer) fn namespace_reserve_file(
        &self,
        name: &OsStr,
        change: &mut namespace::Change<'_>,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        self.namespace_reserve_entry(name, EntryKind::File, change, cancel)
    }

    /// `namespace_reserve_file` for a name that may hold the consented regular file or
    /// link (`kind`) that the publication replaces.
    pub(in crate::transfer) fn namespace_reserve_entry(
        &self,
        name: &OsStr,
        kind: EntryKind,
        change: &mut namespace::Change<'_>,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        if let Some(transaction) = change.as_mut() {
            let pin = self
                .namespace
                .private_entry_pin(&self.file, &self.path, name, kind, cancel)?;
            if !transaction.reserve_private_child(Some(pin), cancel)? {
                return Err(error(
                    &self.path.join(name),
                    io::ErrorKind::WouldBlock.into(),
                ));
            }
        }
        Ok(())
    }

    pub(in crate::transfer) fn namespace_announce(
        &self,
        name: &OsStr,
        change: &mut namespace::Change<'_>,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        self.namespace.announce(
            &self.file,
            &self.path,
            name,
            self.link_mount.as_ref(),
            change,
            cancel,
        )
    }
    pub(in crate::transfer) fn namespace_changed(&self, name: &OsStr) {
        self.namespace.changed(&self.file, &self.path, name);
    }
    pub(super) fn check_recovery_parent(&self, cancel: &Cancellation) -> Result<(), FsError> {
        self.check_protected_parent(cancel, RECOVERY_PARENT)
    }

    pub(super) fn with_link_source(
        mut self,
        original: &directory_links::OriginalLink,
    ) -> Result<Self, FsError> {
        self.link_mount = Some(original.parent_mount(&self.path, self.identity)?);
        Ok(self)
    }
    /// Other users must be unable to replace or remove our names in this
    /// directory; see `crate::ownership::protected_parent` for the exact rule.
    fn check_protected_parent(&self, cancel: &Cancellation, refusal: &str) -> Result<(), FsError> {
        self.revalidate(cancel)?;
        if !crate::ownership::protected_parent(&*self.file).map_err(|e| error(&self.path, e))? {
            return Err(unsupported(&self.path, refusal));
        }
        Ok(())
    }
    pub(super) fn from_file(file: File, path: PathBuf) -> Result<Self, FsError> {
        Self::from_file_with(file, path, None)
    }
    /// `namespace` reuses bindings already computed for this same directory.
    pub(super) fn from_file_with(
        file: File,
        path: PathBuf,
        namespace: Option<Arc<namespace::Bindings>>,
    ) -> Result<Self, FsError> {
        if !file.metadata().map_err(|e| error(&path, e))?.is_dir() {
            return Err(invalid(&path, "destination is not a directory"));
        }
        let file = Arc::new(file);
        let namespace = match namespace {
            Some(namespace) => namespace,
            None => namespace::Bindings::for_parent(&file, &path)?,
        };
        Ok(Self {
            identity: identity(&file, &path)?,
            file,
            path,
            namespace,
            link_mount: None,
            copied: false,
            copy_dirty: None,
        })
    }
}
impl TransferDirectory for Directory {
    fn begin_copy_batch(&self) -> Option<midnight_core::TransferCopyBatch> {
        copy_sync::begin(self)
    }

    fn native_child_namespace_scope(
        &self,
        name: &OsStr,
        kind: EntryKind,
        cancel: &Cancellation,
    ) -> Result<Option<Arc<dyn midnight_core::TransferNamespacePin>>, FsError> {
        self.revalidate(cancel)?;
        self.namespace
            .pin(&self.file, &self.path, name, kind, false, cancel)
            .map(|pin| Some(pin as Arc<dyn midnight_core::TransferNamespacePin>))
    }
    fn open_read_child(
        &self,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<Box<dyn TransferSource>, FsError> {
        self.revalidate(cancel)?;
        super::source::Source::open(self.file.clone(), self.path.clone(), name, cancel)
            .map(|source| Box::new(source) as Box<dyn TransferSource>)
    }
    fn path(&self) -> &Path {
        &self.path
    }
    fn identity(&self) -> TransferIdentity {
        self.identity
    }
    fn capabilities(&self) -> TransferCapabilities {
        let recoverable = recovery::supported(self);
        TransferCapabilities {
            directory_merge: true,
            conditional_overwrite: false,
            recoverable_replacement: recoverable,
            link_replacement: recoverable,
        }
    }
    fn creates_no_links(&self, cancel: &Cancellation) -> Result<Option<String>, FsError> {
        checked(cancel, &self.path)?;
        Ok(super::link_destination::cannot_store_links(&self.file)
            .map(|filesystem| format!("this drive cannot store links ({filesystem})")))
    }
    fn admit_link(
        &self,
        representation: &midnight_core::TransferLinkRepresentation,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        self.admit_link_representation(representation, cancel)
    }
    fn plan_link(
        &self,
        representation: &midnight_core::TransferLinkRepresentation,
        cancel: &Cancellation,
    ) -> Result<midnight_core::TransferLinkPlan, FsError> {
        self.admit_link(representation, cancel)?;
        Ok(midnight_core::TransferLinkPlan {
            representation: match representation.linux_fifo_mode() {
                Some(mode) => {
                    midnight_core::TransferLinkRepresentation::linux_fifo(published_mode(mode))
                }
                None => representation.clone(),
            },
            note: None,
        })
    }
    fn stage_link(
        &self,
        representation: &midnight_core::TransferLinkRepresentation,
        cancel: &Cancellation,
    ) -> Result<Box<dyn midnight_core::StagedTransferLink>, midnight_core::TransferLinkStageError>
    {
        self.create_link_stage(representation, cancel)
    }
    fn supports_native_move_replacement(&self, source: TransferIdentity) -> bool {
        super::move_source::supports_native_replacement(self, source)
    }
    fn prepare_target(
        &self,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<Option<Arc<dyn TransferTarget>>, FsError> {
        recovery::prepare_target(self, name, cancel)
    }
    fn prepare_target_with(
        &self,
        name: &OsStr,
        revisions: midnight_core::TransferRevisionPolicy,
        cancel: &Cancellation,
    ) -> Result<Option<Arc<dyn TransferTarget>>, FsError> {
        recovery::prepare_target_with(self, name, revisions, cancel)
    }
    fn open_merge_directory(
        &self,
        name: &OsStr,
        expected: &TransferEntry,
        cancel: &Cancellation,
    ) -> Result<Arc<dyn TransferDirectory>, FsError> {
        recovery::open_merge(self, name, expected, cancel)
    }
    fn stage_file_for_target(
        &self,
        name: &OsStr,
        expected: Arc<dyn TransferTarget>,
        policy: TransferReplacementPolicy,
        cancel: &Cancellation,
    ) -> Result<Box<dyn StagedTransferFile>, FsError> {
        let mut stage = self.stage_file(cancel)?;
        stage.prepare_replacement(name, expected, policy, cancel)?;
        Ok(stage)
    }
    fn stage_file_preserving_target(
        &self,
        name: &OsStr,
        expected: Arc<dyn TransferTarget>,
        policy: TransferReplacementPolicy,
        cancel: &Cancellation,
    ) -> Result<Box<dyn StagedTransferFile>, FsError> {
        let preserved = preservation::Snapshot::capture(self, name, expected.as_ref(), cancel)?;
        let mut stage = self.create_stage(false, cancel)?;
        let file = stage.file().map_err(|e| error(&self.path, e))?;
        preserved.initialize(file, &self.path)?;
        expected.revalidate(cancel)?;
        stage.preserved = Some(preserved);
        stage.prepare_replacement(name, expected, policy, cancel)?;
        Ok(Box::new(stage))
    }
    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        checked(cancel, &self.path)?;
        let visible = match &self.link_mount {
            Some(mount) => mount.reopen(&self.path, &self.path)?,
            None => File::from(
                openat(CWD, &self.path, DIRECTORY, Mode::empty())
                    .map_err(|e| error(&self.path, e.into()))?,
            ),
        };
        if identity(&visible, &self.path)? != self.identity {
            return Err(invalid(&self.path, "destination directory changed"));
        }
        Ok(())
    }
    fn inspect(
        &self,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<Option<TransferEntry>, FsError> {
        self.revalidate(cancel)?;
        validate_name(name, &self.path)?;
        let path = self.path.join(name);
        match openat2(
            &*self.file,
            name,
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
            RESOLVE,
        ) {
            Ok(fd) => entry(&File::from(fd), &path).map(Some),
            Err(rustix::io::Errno::NOENT) => Ok(None),
            Err(e) => Err(error(&path, e.into())),
        }
    }
    fn reject_source_ancestor(
        &self,
        source: TransferIdentity,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        self.revalidate(cancel)?;
        let mut current = self.file.try_clone().map_err(|e| error(&self.path, e))?;
        loop {
            checked(cancel, &self.path)?;
            let id = identity(&current, &self.path)?;
            if id == source {
                return Err(invalid(
                    &self.path,
                    "destination is inside the source directory",
                ));
            }
            let parent = File::from(
                openat(&current, "..", DIRECTORY, Mode::empty())
                    .map_err(|e| error(&self.path, e.into()))?,
            );
            if identity(&parent, &self.path)? == id {
                break;
            }
            current = parent;
        }
        self.revalidate(cancel)
    }
    fn ancestor_identities(
        &self,
        cancel: &Cancellation,
    ) -> Result<Option<Vec<TransferIdentity>>, FsError> {
        self.revalidate(cancel)?;
        // The same walk as `reject_source_ancestor`, through `..` from the held folder.
        let mut identities = Vec::new();
        let mut current = self.file.try_clone().map_err(|e| error(&self.path, e))?;
        loop {
            checked(cancel, &self.path)?;
            let id = identity(&current, &self.path)?;
            identities.push(id);
            let parent = File::from(
                openat(&current, "..", DIRECTORY, Mode::empty())
                    .map_err(|e| error(&self.path, e.into()))?,
            );
            if identity(&parent, &self.path)? == id {
                break;
            }
            current = parent;
        }
        self.revalidate(cancel)?;
        Ok(Some(identities))
    }
    fn create_directory(
        &self,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<Arc<dyn TransferDirectory>, FsError> {
        namespace::change(cancel, |mut change| {
            self.create_directory_in(name, cancel, &mut change)
        })
    }
    fn set_published_permissions(
        &self,
        unix_mode: u32,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        self.publish_folder_mode(unix_mode, 0, cancel)
    }
    fn set_archive_permissions(
        &self,
        unix_mode: u32,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        self.publish_folder_mode(unix_mode, unix_mode & 0o2000, cancel)
    }
    fn apply_preserved_metadata(
        &self,
        metadata: &midnight_core::TransferPreservedMetadata,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        checked(cancel, &self.path)?;
        if !self.copied {
            return Err(unsupported(
                &self.path,
                "only a folder this copy created takes its source's times and permissions",
            ));
        }
        // Keep group inheritance from the parent or archive when restoring
        // the unmasked ordinary mode after staging has finished.
        apply_metadata(&self.file, &self.path, metadata, self.group_inheritance()?)
    }
    fn stage_file(&self, cancel: &Cancellation) -> Result<Box<dyn StagedTransferFile>, FsError> {
        self.make_stage(false, cancel)
    }
    fn stage_file_with_metadata(
        &self,
        policy: midnight_core::TransferMetadataPolicy,
        cancel: &Cancellation,
    ) -> Result<Box<dyn StagedTransferFile>, FsError> {
        self.make_stage(
            policy == midnight_core::TransferMetadataPolicy::RequireModifiedTime,
            cancel,
        )
    }
}
impl Directory {
    fn group_inheritance(&self) -> Result<u32, FsError> {
        self.file
            .metadata()
            .map(|stat| stat.mode() & 0o2000)
            .map_err(|e| error(&self.path, e))
    }

    fn publish_folder_mode(
        &self,
        mode: u32,
        archive_setgid: u32,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        checked(cancel, &self.path)?;
        if !self.copied {
            return Ok(());
        }
        let setgid = self.group_inheritance()? | archive_setgid;
        rustix::fs::fchmod(
            &*self.file,
            Mode::from_raw_mode(published_mode(mode) | setgid),
        )
        .map_err(|e| error(&self.path, e.into()))?;
        // Linux can silently clear setgid when the owner is outside the group.
        if archive_setgid != 0 && self.group_inheritance()? == 0 {
            return Err(unsupported(
                &self.path,
                "The extracted folder could not keep its setgid bit.",
            ));
        }
        Ok(())
    }

    fn make_stage(
        &self,
        metadata: bool,
        cancel: &Cancellation,
    ) -> Result<Box<dyn StagedTransferFile>, FsError> {
        self.create_stage(metadata, cancel)
            .map(|stage| Box::new(stage) as Box<dyn StagedTransferFile>)
    }
    fn create_stage(&self, metadata: bool, cancel: &Cancellation) -> Result<Stage, FsError> {
        self.revalidate(cancel)?;
        // O_TMPFILE creates an exclusive unnamed inode on the destination filesystem.
        // The file can never be substituted by a staged-path rename. No EXCL here:
        // O_TMPFILE|EXCL deliberately disables the later linkat publication operation.
        let file = File::from(
            openat(
                &*self.file,
                ".",
                OFlags::RDWR | OFlags::TMPFILE | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            )
            .map_err(|e| match e {
                // EISDIR: a kernel without O_TMPFILE treats it as O_DIRECTORY.
                rustix::io::Errno::OPNOTSUPP | rustix::io::Errno::ISDIR => unsupported(
                    &self.path,
                    "This filesystem cannot create anonymous O_TMPFILE copies; verified Copy on \
                     Linux needs a local filesystem such as ext4, XFS, Btrfs or tmpfs.",
                ),
                e => error(&self.path, e.into()),
            })?,
        );
        Ok(Stage {
            file: Some(file),
            directory: self.clone(),
            published: false,
            published_name: None,
            replacement: None,
            metadata,
            preserved: None,
        })
    }
}

struct Stage {
    metadata: bool,
    preserved: Option<preservation::Snapshot>,
    file: Option<File>,
    directory: Directory,
    published: bool,
    published_name: Option<OsString>,
    replacement: Option<recovery::Replacement>,
}
impl Stage {
    fn file(&self) -> io::Result<&File> {
        self.file
            .as_ref()
            .ok_or_else(|| io::Error::other("stage was cleaned up"))
    }
    fn file_mut(&mut self) -> io::Result<&mut File> {
        self.file
            .as_mut()
            .ok_or_else(|| io::Error::other("stage was cleaned up"))
    }
}
impl Read for Stage {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.file_mut()?.read(b)
    }
}
impl Write for Stage {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.file_mut()?.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file_mut()?.flush()
    }
}
impl Seek for Stage {
    fn seek(&mut self, p: SeekFrom) -> io::Result<u64> {
        self.file_mut()?.seek(p)
    }
}
impl StagedTransferFile for Stage {
    fn set_published_permissions(
        &mut self,
        unix_mode: u32,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        checked(cancel, &self.directory.path)?;
        // A replacement that preserves the replaced output keeps that output's mode.
        if self.published || self.preserved.is_some() {
            return Ok(());
        }
        let file = self.file().map_err(|e| error(&self.directory.path, e))?;
        rustix::fs::fchmod(file, Mode::from_raw_mode(published_mode(unix_mode)))
            .map_err(|e| error(&self.directory.path, e.into()))
    }
    fn apply_preserved_metadata(
        &mut self,
        metadata: &midnight_core::TransferPreservedMetadata,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        checked(cancel, &self.directory.path)?;
        let path = match &self.published_name {
            Some(name) => self.directory.path.join(name),
            None => self.directory.path.clone(),
        };
        // A stage that keeps a replaced output's own mode keeps it.
        if !self.published || self.preserved.is_some() {
            return Err(unsupported(
                &path,
                "times and permissions are set only on a published copy",
            ));
        }
        let file = self.file().map_err(|e| error(&path, e))?;
        apply_metadata(file, &path, metadata, 0)?;
        // A Move's proof reads the copy through this descriptor next.
        super::preserve::keep_access_time(file);
        Ok(())
    }
    fn set_modified_time(
        &mut self,
        expected: std::time::SystemTime,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        if self.published || !self.metadata {
            return Err(unsupported(
                &self.directory.path,
                "modified time can only be set on an owned metadata stage before it gets its final name",
            ));
        }
        super::metadata::set(
            self.file().map_err(|e| error(&self.directory.path, e))?,
            &self.directory.path,
            expected,
            cancel,
        )
    }
    fn modified_time(&self, cancel: &Cancellation) -> Result<std::time::SystemTime, FsError> {
        if !self.metadata {
            return Err(unsupported(
                &self.directory.path,
                "required modified time is unsupported by this stage",
            ));
        }
        super::metadata::modified(
            self.file().map_err(|e| error(&self.directory.path, e))?,
            &self.directory.path,
            cancel,
        )
    }
    fn rewind_for_validation(
        &mut self,
        cancel: &Cancellation,
    ) -> Result<Box<dyn midnight_core::TransferReadGuard>, FsError> {
        super::validation::rewind(
            self.file().map_err(|e| error(&self.directory.path, e))?,
            &self.directory.path,
            cancel,
        )
    }
    fn revalidate_publication(&self, cancel: &Cancellation) -> Result<TransferIdentity, FsError> {
        let name = self
            .published_name
            .as_ref()
            .ok_or_else(|| invalid(&self.directory.path, "the copy has not been put in place"))?;
        let own = identity(
            self.file().map_err(|e| error(&self.directory.path, e))?,
            &self.directory.path,
        )?;
        let visible = self.directory.inspect(name, cancel)?.ok_or_else(|| {
            invalid(
                &self.directory.path,
                "the copied file disappeared from the destination",
            )
        })?;
        if visible.item.kind != EntryKind::File || visible.identity != own {
            return Err(invalid(
                &self.directory.path,
                "the copied file's name at the destination changed",
            ));
        }
        Ok(own)
    }
    fn prepare_replacement(
        &mut self,
        name: &OsStr,
        expected: Arc<dyn TransferTarget>,
        policy: TransferReplacementPolicy,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        self.bind_replacement(name, expected, policy, cancel)
    }
    fn publish_replace(
        &mut self,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<TransferPublication, FsError> {
        if let Some(snapshot) = &self.preserved {
            snapshot.verify(
                self.file().map_err(|e| error(&self.directory.path, e))?,
                &self.directory.path,
            )?;
        }
        // Consent can arrive after the initial sync step (a late conflict).
        if self.directory.copy_dirty.is_some() {
            checked(cancel, &self.directory.path)?;
            self.file()
                .and_then(File::sync_all)
                .map_err(|e| error(&self.directory.path, e))?;
        }
        self.replace(name, cancel, || {})
    }
    fn prepare_writeback(&self, cancel: &Cancellation) -> Result<bool, FsError> {
        checked(cancel, &self.directory.path)?;
        let file = self.file().map_err(|e| error(&self.directory.path, e))?;
        super::writeback::prepare(file).map_err(|failure| error(&self.directory.path, failure))
    }

    fn sync(&mut self, cancel: &Cancellation) -> Result<(), FsError> {
        checked(cancel, &self.directory.path)?;
        if self.directory.copy_dirty.is_some() {
            return Ok(());
        }
        self.file()
            .and_then(File::sync_all)
            .map_err(|e| error(&self.directory.path, e))
    }
    fn len(&self) -> Result<u64, FsError> {
        self.file()
            .and_then(File::metadata)
            .map(|m| m.len())
            .map_err(|e| error(&self.directory.path, e))
    }
    fn publish_no_replace(
        &mut self,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<TransferPublication, FsError> {
        namespace::change(cancel, |mut change| {
            self.publish_no_replace_in(name, cancel, &mut change)
        })
    }
    fn publish_no_replace_deferred(
        &mut self,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<midnight_core::TransferCopyPublication, FsError> {
        if self.directory.copy_dirty.is_some() {
            return self
                .publish_no_replace(name, cancel)
                .map(midnight_core::TransferCopyPublication::Finished);
        }
        let path = namespace::change(cancel, |mut change| {
            self.link_no_replace_in(name, cancel, &mut change)
        })?;
        Ok(midnight_core::TransferCopyPublication::Pending {
            path,
            directory_sync: Box::new(PublishedDirectory {
                file: self.directory.file.clone(),
                path: self.directory.path.clone(),
            }),
        })
    }
    fn cleanup(&mut self) -> Result<(), FsError> {
        self.file.take();
        Ok(())
    }
}

impl Directory {
    pub(super) fn create_directory_in(
        &self,
        name: &OsStr,
        cancel: &Cancellation,
        change: &mut namespace::Change<'_>,
    ) -> Result<Arc<dyn TransferDirectory>, FsError> {
        self.create_child_directory(name, cancel, change, NewDirectory::Copy)
            .map(|directory| Arc::new(directory) as Arc<dyn TransferDirectory>)
    }

    pub(super) fn create_child_directory(
        &self,
        name: &OsStr,
        cancel: &Cancellation,
        change: &mut namespace::Change<'_>,
        purpose: NewDirectory,
    ) -> Result<Self, FsError> {
        self.revalidate(cancel)?;
        validate_name(name, &self.path)?;
        // mkdirat does not return an inode handle. Until openat2 completes, protect
        // the new name against a different unprivileged UID replacing it. A sticky
        // directory is safe only when its owner is us or trusted root. Same-UID and
        // privileged namespace mutation remain outside this provider's contract.
        self.check_protected_parent(
            cancel,
            match purpose {
                NewDirectory::Copy => COPY_PARENT,
                NewDirectory::Private => RECOVERY_PARENT,
            },
        )?;
        let path = self.path.join(name);
        self.namespace_announce(name, change, cancel)?;
        if self.link_mount.is_some() {
            self.check_recovery_parent(cancel)?;
        }
        mkdirat(&*self.file, name, Mode::RWXU).map_err(|e| error(&path, e.into()))?;
        self.namespace_changed(name);
        let mut pinned = None;
        let adopted = (|| {
            let file = File::from(
                openat2(
                    &*self.file,
                    name,
                    DIRECTORY | OFlags::NOFOLLOW,
                    Mode::empty(),
                    RESOLVE,
                )
                .map_err(|e| error(&path, e.into()))?,
            );
            let created = file.metadata().map_err(|e| error(&path, e))?;
            pinned = Some((created.dev(), created.ino()));
            let mode = crate::ownership::check_created_directory(&*self.file, &file).map_err(
                |failure| unsupported(&path, &format!("The new folder cannot be used: {failure}")),
            )?;
            if purpose == NewDirectory::Private
                && mode != crate::ownership::CreatedDirectory::Private
            {
                return Err(unsupported(
                    &path,
                    "Private staging requires a filesystem that stores owner-only permissions.",
                ));
            }
            let mut directory = Self::from_file(file, path.clone())?;
            if purpose == NewDirectory::Private {
                directory.link_mount = self.link_mount.clone();
            }
            directory.copied = purpose == NewDirectory::Copy;
            if directory.copied && self.defer_copy_sync() {
                directory.copy_dirty = self.copy_dirty.clone();
            }
            Ok(directory)
        })();
        adopted.map_err(|mut failure| {
            // Nothing was published into the refused directory this call created. The
            // refusal keeps its kind: a refused final-name folder is not retried.
            if self.link_mount.is_some()
                && let Err(cleanup) = self.check_recovery_parent(&Cancellation::default())
            {
                failure
                    .message
                    .push_str(&format!("\nThe empty new folder remains. {cleanup}"));
                return failure;
            }
            match crate::ownership::remove_refused_directory(&*self.file, name, pinned) {
                Ok(()) => self.namespace_changed(name),
                // Already gone: record the vacant name, or the turn's refresh of the
                // pins bound there fails.
                Err(cleanup) if cleanup.kind() == io::ErrorKind::NotFound => {
                    self.namespace_changed(name)
                }
                // Recording would adopt the entry that took the name.
                Err(cleanup) if cleanup.kind() == io::ErrorKind::InvalidData => failure
                    .message
                    .push_str("; another entry has taken that name and was left untouched"),
                Err(cleanup) => failure
                    .message
                    .push_str(&format!("; the empty new folder remains: {cleanup}")),
            }
            failure
        })
    }
}

struct PublishedDirectory {
    file: Arc<File>,
    path: PathBuf,
}

impl midnight_core::TransferCopyDirectorySync for PublishedDirectory {
    fn sync(self: Box<Self>) -> Result<(), FsError> {
        sync_folder(&self.file, &self.path).map_err(|failure| error(&self.path, failure))
    }
}

impl Stage {
    fn publish_no_replace_in(
        &mut self,
        name: &OsStr,
        cancel: &Cancellation,
        change: &mut namespace::Change<'_>,
    ) -> Result<TransferPublication, FsError> {
        let path = self.link_no_replace_in(name, cancel, change)?;
        if self.directory.defer_copy_sync() {
            return Ok(TransferPublication::Published(path));
        }
        match sync_folder(&self.directory.file, &self.directory.path) {
            Ok(()) => Ok(TransferPublication::Published(path)),
            Err(failure) => Ok(TransferPublication::PublishedDurabilityUnconfirmed {
                error: error(&path, failure),
                path,
            }),
        }
    }

    fn link_no_replace_in(
        &mut self,
        name: &OsStr,
        cancel: &Cancellation,
        change: &mut namespace::Change<'_>,
    ) -> Result<PathBuf, FsError> {
        if self.published {
            return Err(invalid(
                &self.directory.path,
                "the stage already has its final name",
            ));
        }
        self.directory.revalidate(cancel)?;
        validate_name(name, &self.directory.path)?;
        let path = self.directory.path.join(name);
        let file = self.file().map_err(|e| error(&path, e))?;
        // /proc/self/fd identifies our live descriptor, not an untrusted filesystem
        // symlink. This documented O_TMPFILE publication form works without CAP_DAC_READ_SEARCH.
        let descriptor = format!("/proc/self/fd/{}", file.as_raw_fd());
        checked(cancel, &path)?;
        self.directory
            .namespace_reserve_file(name, change, cancel)?;
        self.directory.namespace_announce(name, change, cancel)?;
        linkat(
            CWD,
            descriptor.as_str(),
            &*self.directory.file,
            name,
            AtFlags::SYMLINK_FOLLOW,
        )
        .map_err(|e| error(&path, e.into()))?;
        self.published = true;
        self.published_name = Some(name.to_owned());
        self.directory.namespace_changed(name);
        Ok(path)
    }
}

/// Set `metadata` on the copy `file`: its extended attributes and owner first, then its
/// times and mode (`preserve::apply`). Both are attempted; the first refusal is returned.
fn apply_metadata(
    file: &File,
    path: &Path,
    metadata: &midnight_core::TransferPreservedMetadata,
    extra: u32,
) -> Result<(), FsError> {
    let extended = metadata.extended.as_ref().map_or(Ok(()), |extended| {
        super::extended::apply(file, path, extended)
    });
    let preserved = super::preserve::apply(file, path, metadata, extra);
    extended.and(preserved)
}
