//! Identity-pinned Windows mutations. Only worker threads call this module.
use crate::WindowsFileSystem;
use midnight_core::{
    Cancellation, CompressionStatus, DeleteCompletion, DeleteEntryFailure, DeleteFailureChoice,
    DeleteMode, EntryKind, EntryMetadata, FsError, MutationItem, MutationService,
    PreparedDirectory, PreparedMutation, RenameCompletion, TrashSupport,
};
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf, Prefix},
    sync::Arc,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_REPARSE_POINT,
};

#[path = "mutation_discovery.rs"]
pub(crate) mod discovery;

#[path = "mutation_create.rs"]
mod create;
#[path = "mutation_metadata.rs"]
mod metadata;
#[path = "mutation_native.rs"]
pub(crate) mod native;
#[path = "mutation_trash.rs"]
mod trash;
#[path = "mutation_trash_support.rs"]
mod trash_support;

struct WindowsMutation {
    item: MutationItem,
    parent: File,
    source: File,
    name: OsString,
    identity: native::Identity,
}

impl MutationService for WindowsFileSystem {
    fn prepare_create(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<Arc<dyn PreparedDirectory>, FsError> {
        create::prepare(path, cancel)
    }
    fn prepare(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<Arc<dyn PreparedMutation>, FsError> {
        checked(cancel, path)?;
        validate_path(path, false)?;
        let parent_path = path
            .parent()
            .ok_or_else(|| invalid(path, "a parent directory is required"))?;
        let name = path
            .file_name()
            .ok_or_else(|| invalid(path, "a basename is required"))?
            .to_owned();
        let parent =
            native::open_parent(parent_path).map_err(|e| failure("open parent", path, e))?;
        let source = native::open_child(&parent, &name, false)
            .map_err(|e| failure("prepare mutation", path, e))?;
        let identity =
            native::local_identity(&source).map_err(|e| failure("read identity", path, e))?;
        let metadata = source
            .metadata()
            .map_err(|e| failure("read metadata", path, e))?;
        // Only name-surrogate reparse points are links; cloud placeholders and other
        // filter-backed entries are ordinary files and directories.
        let native = crate::reparse::Native::of(&source, metadata.file_attributes())
            .map_err(|e| failure("read reparse tag", path, e))?;
        let attributes = native.attributes;
        let directory = native.directory();
        let reparse = attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0;
        let kind = native.kind();
        checked(cancel, path)?;
        Ok(Arc::new(WindowsMutation {
            item: MutationItem {
                path: path.to_owned(),
                kind,
                metadata: EntryMetadata {
                    size: (!directory).then_some(metadata.len()),
                    modified: metadata.modified().ok(),
                    localized_modified: metadata.modified().ok().and_then(crate::locale::modified),
                    compression: if attributes & FILE_ATTRIBUTE_COMPRESSED != 0 {
                        CompressionStatus::Compressed
                    } else if reparse {
                        CompressionStatus::Unknown
                    } else {
                        CompressionStatus::Uncompressed
                    },
                    native_attributes: Some(attributes),
                    unix_mode: None,
                },
            },
            parent,
            source,
            name,
            identity,
        }))
    }
}

impl WindowsMutation {
    fn revalidate(&self, exclusive: bool) -> Result<File, FsError> {
        let path = &self.item.path;
        // Reopening the visible parent catches replacement before acquiring the relative source.
        // Subsequent operations use retained handles even if ancestors are concurrently renamed.
        let parent_path = path
            .parent()
            .ok_or_else(|| invalid(path, "missing parent"))?;
        let visible_parent =
            native::open_parent(parent_path).map_err(|e| failure("revalidate parent", path, e))?;
        if native::local_identity(&visible_parent)
            .map_err(|e| failure("read parent identity", path, e))?
            != native::local_identity(&self.parent)
                .map_err(|e| failure("read parent identity", path, e))?
        {
            return Err(changed(path));
        }
        let source = native::open_child(&self.parent, &self.name, exclusive)
            .map_err(|e| failure("revalidate source", path, e))?;
        if native::local_identity(&source).map_err(|e| failure("read identity", path, e))?
            != self.identity
        {
            return Err(changed(path));
        }
        // Keep the original handle alive across confirmation so file IDs cannot be recycled.
        let _retained = &self.source;
        Ok(source)
    }
}

impl PreparedMutation for WindowsMutation {
    fn discover(
        &self,
        cancel: &Cancellation,
        visit: &mut dyn FnMut(&MutationItem),
    ) -> Result<(), FsError> {
        checked(cancel, &self.item.path)?;
        let source = self.revalidate(false)?;
        discovery::walk(
            &self.parent,
            &source,
            &self.name,
            &self.item.path,
            cancel,
            visit,
        )?;
        self.revalidate(false).map(|_| ())
    }
    fn item(&self) -> &MutationItem {
        &self.item
    }

    fn metadata_snapshot(
        &self,
        cancel: &Cancellation,
    ) -> Result<midnight_core::MetadataSnapshot, FsError> {
        metadata::snapshot(self, cancel)
    }
    fn metadata_children(
        &self,
        cancel: &Cancellation,
        max_names: usize,
        max_bytes: usize,
    ) -> Result<Box<dyn midnight_core::MetadataChildren>, FsError> {
        metadata::children(self, cancel, max_names, max_bytes)
    }
    fn metadata_name_available(&self, name: &OsStr, cancel: &Cancellation) -> Result<(), FsError> {
        metadata::name_available(self, name, cancel)
    }
    fn edit_metadata(
        &self,
        patch: &midnight_core::MetadataPatch,
        name: Option<&OsStr>,
        cancel: &Cancellation,
    ) -> midnight_core::MetadataOutcome {
        metadata::edit(self, patch, name, cancel)
    }

    fn prepare_rename_replacement(
        &self,
        new_name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<midnight_core::PreparedRenameReplacement, FsError> {
        use midnight_core::{TransferIdentity, TransferService};
        checked(cancel, &self.item.path)?;
        validate_name(new_name)
            .map_err(|e| failure("prepare Rename replacement", &self.item.path, e))?;
        if self.item.kind != EntryKind::File {
            return Err(invalid(
                &self.item.path,
                "Rename replacement requires two ordinary files",
            ));
        }
        let _source = self.revalidate(false)?;
        let parent = native::identity(&self.parent)
            .map_err(|e| failure("read parent identity", &self.item.path, e))?;
        let service = WindowsFileSystem::new(None);
        let directory = service
            .prepare_move_destination(self.item.path.parent().expect("prepared parent"), cancel)?;
        if directory.identity()
            != (TransferIdentity {
                device: parent.volume,
                object: parent.id,
            })
        {
            return Err(changed(&self.item.path));
        }
        let movement = service.prepare_move_source(&self.item.path, cancel)?;
        if movement.capture.entry().identity
            != (TransferIdentity {
                device: self.identity.volume,
                object: self.identity.id,
            })
        {
            return Err(changed(&self.item.path));
        }
        let target = directory.prepare_target(new_name, cancel)?.ok_or_else(|| {
            failure(
                "prepare Rename replacement",
                &self.item.path,
                io::ErrorKind::NotFound.into(),
            )
        })?;
        if target.entry().item.kind != EntryKind::File
            || target.entry().identity == movement.capture.entry().identity
        {
            return Err(invalid(
                &target.entry().item.path,
                "Cannot replace a directory, link, source itself or hard-link alias",
            ));
        }
        if !directory.supports_native_move_replacement(movement.capture.entry().identity) {
            return Err(failure(
                "prepare Rename replacement",
                &target.entry().item.path,
                io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Recoverable Rename replacement requires a supported local fixed NTFS or ReFS destination.",
                ),
            ));
        }
        self.revalidate(false)?;
        Ok(midnight_core::PreparedRenameReplacement {
            movement,
            directory,
            target,
        })
    }
    // Windows mutates through retained handles without staging, so a completed
    // change never leaves a residue.
    fn rename(&self, new_name: &OsStr, cancel: &Cancellation) -> Result<RenameCompletion, FsError> {
        let path = &self.item.path;
        checked(cancel, path)?;
        validate_name(new_name).map_err(|e| failure("rename", path, e))?;
        let source = self.revalidate(true)?;
        // NT can accept a no-replace rename onto a distinct hard-link alias.
        // Check the entry name while this handle denies concurrent delete/rename.
        metadata::name_available(self, new_name, cancel)?;
        checked(cancel, path)?;
        native::rename(&source, &self.parent, new_name, cancel)
            .map_err(|e| failure("rename", path, e))?;
        Ok(RenameCompletion {
            destination: path.with_file_name(new_name),
            residue: None,
        })
    }

    fn delete(
        &self,
        mode: DeleteMode,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(&Path),
    ) -> Result<DeleteCompletion, FsError> {
        // Without a caller to decide, the first failure ends the deletion.
        self.delete_decided(mode, cancel, progress, &mut |failure| Err(failure.error))
    }

    fn delete_with_decisions(
        &self,
        mode: DeleteMode,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(&Path),
        failed: &mut dyn FnMut(DeleteEntryFailure) -> DeleteFailureChoice,
    ) -> Result<DeleteCompletion, FsError> {
        self.delete_decided(mode, cancel, progress, &mut |failure| Ok(failed(failure)))
    }
    /// The Recycle Bin of the folder's volume, as `trash_support` reads its settings.
    fn trash_support(&self) -> TrashSupport {
        self.item
            .path
            .parent()
            .map_or(TrashSupport::Available, |folder| {
                trash_support::support(folder, &self.parent)
            })
    }
}

impl WindowsMutation {
    /// A Trash move is one Shell call for the whole item, so its failure ends it and the
    /// caller offers it for the item, as on Linux. A permanent deletion offers each
    /// entry it cannot remove to `decide` ([`native::delete_tree`]); what a Skip leaves
    /// stays under its own name with the folders that contain it.
    fn delete_decided(
        &self,
        mode: DeleteMode,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(&Path),
        decide: &mut native::Decide<'_>,
    ) -> Result<DeleteCompletion, FsError> {
        checked(cancel, &self.item.path)?;
        if mode == DeleteMode::Trash {
            return trash::recycle(self, cancel, progress).map(|()| DeleteCompletion::default());
        }
        let source = self.revalidate(true)?;
        let skipped = native::delete_tree(
            source,
            &self.parent,
            self.item.path.clone(),
            cancel,
            progress,
            decide,
        )?;
        Ok(DeleteCompletion {
            residue: None,
            skipped,
        })
    }
}

pub(crate) fn validate_path(path: &Path, allow_root: bool) -> Result<(), FsError> {
    reject_dot_components(path)?;
    if !path.is_absolute() || (!allow_root && path.file_name().is_none()) {
        return Err(invalid(
            path,
            "an absolute non-root filesystem path is required",
        ));
    }
    for component in path.components() {
        match component {
            Component::Prefix(prefix)
                if !matches!(
                    prefix.kind(),
                    Prefix::Disk(_)
                        | Prefix::VerbatimDisk(_)
                        | Prefix::UNC(_, _)
                        | Prefix::VerbatimUNC(_, _)
                ) =>
            {
                return Err(invalid(
                    path,
                    "device and special namespaces are not accepted",
                ));
            }
            Component::ParentDir | Component::CurDir => {
                return Err(invalid(path, "dot path components are not accepted"));
            }
            Component::Normal(name) => {
                validate_name(name).map_err(|e| failure("prepare mutation", path, e))?
            }
            _ => {}
        }
    }
    Ok(())
}

fn reject_dot_components(path: &Path) -> Result<(), FsError> {
    let units: Vec<_> = path.as_os_str().encode_wide().collect();
    if units
        .split(|u| *u == b'/' as u16 || *u == b'\\' as u16)
        .any(|part| part == [b'.' as u16] || part == [b'.' as u16, b'.' as u16])
    {
        return Err(invalid(path, "dot path components are not accepted"));
    }
    Ok(())
}

pub(crate) fn validate_name(name: &OsStr) -> io::Result<()> {
    // Borrowed unless the name holds an unpaired surrogate, which becomes U+FFFD: no
    // rule names either.
    if midnight_core::is_windows_file_name(&name.to_string_lossy()) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a valid Windows basename is required; paths, streams and reserved device names are not accepted",
        ))
    }
}

fn checked(cancel: &Cancellation, path: &Path) -> Result<(), FsError> {
    if !cancel.wait_if_paused() {
        Err(failure("mutate", path, cancelled()))
    } else {
        Ok(())
    }
}
fn cancelled() -> io::Error {
    io::Error::new(
        io::ErrorKind::Interrupted,
        "operation cancelled; already processed entries are not restored",
    )
}
fn failure(operation: &'static str, path: &Path, error: io::Error) -> FsError {
    FsError::from_io(operation, path, error)
}
fn invalid(path: &Path, message: &str) -> FsError {
    failure(
        "validate mutation",
        path,
        io::Error::new(io::ErrorKind::InvalidInput, message),
    )
}
/// The captured entry or its parent is no longer the object at its name. Like Linux's
/// "the selected entry changed", this is final (`InvalidInput`): Retry would only repeat
/// the identity check against the replacement, so a Delete does not offer it.
fn changed(path: &Path) -> FsError {
    failure(
        "revalidate mutation",
        path,
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "the selected entry or its parent has been replaced",
        ),
    )
}

#[cfg(test)]
#[path = "mutation_decision_tests.rs"]
mod decision_tests;
#[cfg(test)]
#[path = "mutation_pause_tests.rs"]
mod pause_tests;
