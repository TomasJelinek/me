//! Exact-handle regular-file disposition after independent per-file proof checks.
use super::super::destination::recovery::Revision;
use super::*;
use midnight_core::{
    TransferDurabilityConfirmation, TransferMoveFinalizeOutcome, TransferMoveFinalizer,
    TransferSourceRemoval,
};
use std::{
    mem::{offset_of, size_of},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{ERROR_HANDLE_EOF, ERROR_IO_PENDING, INVALID_HANDLE_VALUE},
    System::{
        IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED},
        Ioctl::*,
        Threading::CreateEventW,
    },
};

/// Whether a Move may remove the copied regular file `file` once its copy is verified:
/// only where the copy carries all of its data. A file with named alternate data streams
/// keeps them, which Copy does not copy, so it is refused (the Move leaves it in place).
/// A read-only file is removed as Delete removes one, and a file with other names (hard
/// links) loses only the name the Move took, as Delete does: neither loses data.
pub(super) fn qualify(file: &File, path: &Path) -> Result<(), FsError> {
    let standard = crate::file_standard::standard_info(file).map_err(|e| error(path, e))?;
    if standard.directory {
        return Err(unsupported(
            path,
            "Verified Move removal requires a regular file. Choose Copy to retain the source.",
        ));
    }
    check_streams(file, path, false)
}

pub(super) fn qualify_directory(file: &File, path: &Path) -> Result<(), FsError> {
    let metadata = file.metadata().map_err(|e| error(path, e))?;
    // A cloud placeholder or other non-surrogate reparse directory is an ordinary
    // directory; a link (junction, symbolic link, mount point) never qualifies.
    let native = Native::of(file, metadata.file_attributes()).map_err(|e| error(path, e))?;
    // A read-only folder is removed once emptied, as Delete removes one.
    if !native.directory() || native.link() {
        return Err(unsupported(
            path,
            "Directory Move requires an ordinary directory.",
        ));
    }
    check_streams(file, path, true)
}

/// `GetVolumeInformation`'s flag of a volume that can store named streams.
const FILE_NAMED_STREAMS: u32 = 0x0004_0000;

fn check_streams(file: &File, path: &Path, directory: bool) -> Result<(), FsError> {
    // Fixed bound: inability to enumerate every stream is refusal, never omission.
    let mut buffer = vec![0u8; 64 * 1024];
    // SAFETY: live handle; byte buffer remains writable for its stated size.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileStreamInfo,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
        )
    } == 0
    {
        let failure = io::Error::last_os_error();
        // Ordinary NTFS directories have no unnamed data stream. EOF explicitly
        // reports an empty stream list; other errors never authorize removal.
        if directory && failure.raw_os_error() == Some(ERROR_HANDLE_EOF as i32) {
            return Ok(());
        }
        // A volume that cannot store named streams at all (FAT, exFAT) has none to lose.
        if super::super::link_destination::volume_facts(file)
            .is_ok_and(|(_, flags, _)| flags & FILE_NAMED_STREAMS == 0)
        {
            return Ok(());
        }
        return Err(unsupported(
            path,
            &format!(
                "Cannot establish that all source streams are verified: {}",
                failure
            ),
        ));
    }
    let mut offset = 0usize;
    loop {
        let header = buffer
            .get(offset..offset.saturating_add(size_of::<FILE_STREAM_INFO>()))
            .ok_or_else(|| invalid(path, "invalid native stream information"))?;
        // SAFETY: checked size, read_unaligned accepts byte-buffer alignment.
        let info = unsafe { ptr::read_unaligned(header.as_ptr().cast::<FILE_STREAM_INFO>()) };
        let start = offset + offset_of!(FILE_STREAM_INFO, StreamName);
        let name = buffer
            .get(start..start.saturating_add(info.StreamNameLength as usize))
            .ok_or_else(|| invalid(path, "native stream name exceeds bound"))?;
        let expected: Vec<u8> = "::$DATA"
            .encode_utf16()
            .flat_map(u16::to_ne_bytes)
            .collect();
        if directory || name != expected {
            return Err(unsupported(
                path,
                "The source has alternate data streams that were not copied and verified. Choose Copy to retain every original stream.",
            ));
        }
        if info.NextEntryOffset == 0 {
            return Ok(());
        }
        let next = info.NextEntryOffset as usize;
        if next < size_of::<FILE_STREAM_INFO>() || next > buffer.len() - offset {
            return Err(invalid(path, "invalid native stream chain"));
        }
        offset += next;
    }
}

/// `tolerate_unsupported`: where the volume grants no oplock at all (FAT, exFAT, some
/// shares) the probe cannot run; a source removed in place relies on its held handle,
/// which denies new writers, instead.
fn probe_mapped_writers(
    file: &File,
    path: &Path,
    tolerate_unsupported: bool,
) -> Result<(), FsError> {
    // SAFETY: reopens the exact retained native file object, never its pathname.
    let handle = unsafe {
        ReOpenFile(
            file.as_raw_handle(),
            FILE_READ_DATA | FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_FLAG_OVERLAPPED | FILE_FLAG_OPEN_REPARSE_POINT,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(error(path, io::Error::last_os_error()));
    }
    // SAFETY: ownership starts only after successful native handle creation.
    let held = unsafe { File::from_raw_handle(handle) };
    // SAFETY: unnamed manual-reset event, no inherited handle/security override.
    let event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if event.is_null() {
        return Err(error(path, io::Error::last_os_error()));
    }
    // SAFETY: ownership starts only after successful native handle creation.
    let event = unsafe { OwnedHandle::from_raw_handle(event) };
    let input = REQUEST_OPLOCK_INPUT_BUFFER {
        StructureVersion: REQUEST_OPLOCK_CURRENT_VERSION as u16,
        StructureLength: size_of::<REQUEST_OPLOCK_INPUT_BUFFER>() as u16,
        RequestedOplockLevel: OPLOCK_LEVEL_CACHE_READ,
        Flags: REQUEST_OPLOCK_INPUT_FLAG_REQUEST,
    };
    let mut output = REQUEST_OPLOCK_OUTPUT_BUFFER::default();
    let mut overlapped = OVERLAPPED {
        hEvent: event.as_raw_handle(),
        ..Default::default()
    };
    // SAFETY: pinned stack buffers/OVERLAPPED and event outlive the pending IO;
    // completion is drained below before any buffer/handle is dropped.
    let result = unsafe {
        DeviceIoControl(
            held.as_raw_handle(),
            FSCTL_REQUEST_OPLOCK,
            (&input as *const REQUEST_OPLOCK_INPUT_BUFFER).cast(),
            size_of::<REQUEST_OPLOCK_INPUT_BUFFER>() as u32,
            (&mut output as *mut REQUEST_OPLOCK_OUTPUT_BUFFER).cast(),
            size_of::<REQUEST_OPLOCK_OUTPUT_BUFFER>() as u32,
            ptr::null_mut(),
            &mut overlapped,
        )
    };
    let failure = io::Error::last_os_error();
    if result == 0
        && tolerate_unsupported
        && matches!(
            failure.raw_os_error().map(|code| code as u32),
            Some(
                windows_sys::Win32::Foundation::ERROR_NOT_SUPPORTED
                    | windows_sys::Win32::Foundation::ERROR_INVALID_FUNCTION
                    | windows_sys::Win32::Foundation::ERROR_INVALID_PARAMETER
            )
        )
    {
        return Ok(());
    }
    if result != 0 || failure.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
        return Err(unsupported(
            path,
            &format!(
                "Source mapped-writer quiescence could not be established: {failure}. Source removal refused."
            ),
        ));
    }
    // A Read grant rejects existing writable sections. The ORIGINAL retained source
    // handle denies write sharing, so new writable handles cannot appear after this
    // probe. The advisory oplock itself is not treated as an immutable snapshot.
    let mut bytes = 0;
    // SAFETY: cancel only this owned pending request, then synchronously drain it.
    // Even ERROR_NOT_FOUND means completion raced; GetOverlappedResult still drains.
    unsafe {
        CancelIoEx(held.as_raw_handle(), &overlapped);
        GetOverlappedResult(held.as_raw_handle(), &overlapped, &mut bytes, 1);
    }
    Ok(())
}

pub(super) fn prepare(
    capture: &Capture,
    cancel: &Cancellation,
) -> Result<Box<dyn TransferMoveFinalizer>, FsError> {
    checked(cancel, &capture.entry.item.path)?;
    let state = capture.state.lock().unwrap_or_else(|e| e.into_inner());
    let Some(TransferMoveCaptureOutcome::Captured { source, recovery }) = &state.outcome else {
        return Err(invalid(
            &capture.entry.item.path,
            "source has no successful matching temporary staging",
        ));
    };
    // A source removed where it is (`Capture::direct`) is checked in its own folder.
    let direct = state.direct == Some(true) && state.retained.is_none();
    let directory = match &state.retained {
        Some(directory) => directory.clone(),
        None if direct => capture.parent.clone(),
        None => return Err(invalid(source, "temporary source authority missing")),
    };
    qualify(&capture.file, source)?;
    probe_mapped_writers(&capture.file, source, direct)?;
    let finalizer = Finalizer {
        source: source.clone(),
        receipt: recovery.clone(),
        directory,
        name: capture.name.clone(),
        file: capture.file.clone(),
        revision: Revision::of(&capture.file, source)?,
        direct,
        outcome: None,
        confirmation: None,
        _namespace_owner: super::super::namespace::owner(&[capture.entry.identity]),
    };
    finalizer.revalidate(cancel)?;
    Ok(Box::new(finalizer))
}

struct Finalizer {
    source: std::path::PathBuf,
    receipt: TransferRecovery,
    directory: destination::Directory,
    name: OsString,
    file: Arc<File>,
    revision: Revision,
    /// The source is removed in its own folder (`Capture::direct`), as Delete removes a
    /// file, rather than from the Move's private stage.
    direct: bool,
    outcome: Option<TransferMoveFinalizeOutcome>,
    /// After the disposition: the removal's confirmation, which the engine runs once it has
    /// closed the source's handle (shared with the source and the capture).
    confirmation: Option<super::folder_flush::Removal>,
    // Last: the retained source and recovery-directory handles close before this signal.
    _namespace_owner: super::super::namespace::NativeOwner,
}
impl TransferMoveFinalizer for Finalizer {
    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        checked(cancel, &self.source)?;
        self.directory.revalidate(cancel)?;
        qualify(&self.file, &self.source)?;
        if identity(&self.file, &self.source)?
            != self
                .receipt
                .identity
                .ok_or_else(|| invalid(&self.source, "temporary source identity unknown"))?
            // Move only. The source handle still denies write sharing: a moved ChangeTime
            // alone is no change (VIEW-05).
            || !self.revision.matches(
                Revision::of(&self.file, &self.source)?,
                midnight_core::TransferRevisionPolicy::AcceptChangeTimeOnly,
            )
            || self
                .directory
                .inspect(&self.name, cancel)?
                .map(|entry| entry.identity)
                != self.receipt.identity
        {
            return Err(invalid(
                &self.source,
                "source revision or temporary binding changed; original preserved",
            ));
        }
        Ok(())
    }
    fn finalize(&mut self, cancel: &Cancellation) -> TransferMoveFinalizeOutcome {
        if let Some(outcome) = &self.outcome {
            return outcome.clone();
        }
        let removal = self.revalidate(cancel).and_then(|()| {
            checked(cancel, &self.source)?;
            let direct = self.direct;
            super::super::namespace::change(cancel, |mutation| {
                mutation
                    .remove(&self.file, cancel, || {
                        if direct {
                            // Delete's removal through the held handle: POSIX semantics
                            // ignoring Read-only, or where the volume has none (FAT,
                            // exFAT, a share) the classic disposition.
                            return native::remove_confirmed(&self.file);
                        }
                        let info = FILE_DISPOSITION_INFO_EX {
                            Flags: FILE_DISPOSITION_FLAG_DELETE
                                | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
                                | FILE_DISPOSITION_FLAG_FORCE_IMAGE_SECTION_CHECK
                                | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
                        };
                        // SAFETY: live DELETE-capable source handle, fixed native structure.
                        // As Delete does, the read-only attribute is ignored, never cleared,
                        // so the file's other names keep it. POSIX removes this staged name
                        // when our DELETE owners close; other names and other read handles
                        // may still retain the data.
                        if unsafe {
                            SetFileInformationByHandle(
                                self.file.as_raw_handle(),
                                FileDispositionInfoEx,
                                (&info as *const FILE_DISPOSITION_INFO_EX).cast(),
                                size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
                            )
                        } == 0
                        {
                            return Err(io::Error::last_os_error());
                        }
                        Ok(())
                    })
                    .map_err(|e| error(&self.source, e))
            })
        });
        let outcome = match removal {
            Err(error) => TransferMoveFinalizeOutcome::Retained {
                source: self.source.clone(),
                recovery: self.receipt.clone(),
                error,
            },
            Ok(()) => {
                // The staged name leaves the private stage when the source's handle closes:
                // the engine confirms that, and saves the stage, after closing it.
                self.confirmation = Some(super::folder_flush::Removal::new(
                    self.directory.clone(),
                    &self.name,
                ));
                TransferMoveFinalizeOutcome::Removed {
                    source: self.source.clone(),
                    recovery: self.receipt.clone(),
                    state: TransferSourceRemoval::DeletePending,
                    durability_confirmed: false,
                }
            }
        };
        self.outcome = Some(outcome.clone());
        outcome
    }
    fn take_removal_confirmation(&mut self) -> Option<Box<dyn TransferDurabilityConfirmation>> {
        self.confirmation
            .take()
            .map(|removal| Box::new(removal) as Box<dyn TransferDurabilityConfirmation>)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::*;

    #[test]
    fn read_oplock_probe_refuses_surviving_writable_mapping_and_accepts_after_unmap() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_build/tmp");
        let temp = tempfile::tempdir_in(root).unwrap();
        let path = temp.path().join("mapped-source");
        std::fs::write(&path, vec![42; 4096]).unwrap();
        let writer = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(&path)
            .unwrap();
        // SAFETY: owned writable file; unnamed mapping, no security override.
        let mapping = unsafe {
            CreateFileMappingW(
                writer.as_raw_handle(),
                ptr::null(),
                PAGE_READWRITE,
                0,
                0,
                ptr::null(),
            )
        };
        assert!(!mapping.is_null());
        // SAFETY: starts ownership only for successful native mapping handle.
        let mapping = unsafe { OwnedHandle::from_raw_handle(mapping) };
        // SAFETY: mapping covers the owned file; release exact view below.
        let view = unsafe { MapViewOfFile(mapping.as_raw_handle(), FILE_MAP_WRITE, 0, 0, 4096) };
        assert!(!view.Value.is_null());
        drop(writer);
        let reader = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(&path)
            .unwrap();
        assert!(probe_mapped_writers(&reader, &path, false).is_err());
        // SAFETY: writable owned mapping; edit stays inside its length.
        unsafe {
            view.Value.cast::<u8>().write(99);
        }
        // SAFETY: releases exactly the successful view, no further view accesses.
        assert_ne!(unsafe { UnmapViewOfFile(view) }, 0);
        drop(mapping);
        probe_mapped_writers(&reader, &path, false).unwrap();
        assert_eq!(std::fs::read(path).unwrap()[0], 99);
    }
}

#[cfg(test)]
mod section_tests {
    use super::*;
    use windows_sys::Win32::System::Memory::*;
    #[test]
    fn read_oplock_refuses_a_writable_section_handle_before_any_view_is_mapped() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_build/tmp");
        let temp = tempfile::tempdir_in(root).unwrap();
        let path = temp.path().join("future-mapping");
        std::fs::write(&path, vec![42; 4096]).unwrap();
        let writer = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(&path)
            .unwrap();
        // SAFETY: owned writable regular file; unnamed mapping with default security.
        let mapping = unsafe {
            CreateFileMappingW(
                writer.as_raw_handle(),
                ptr::null(),
                PAGE_READWRITE,
                0,
                0,
                ptr::null(),
            )
        };
        assert!(!mapping.is_null());
        // SAFETY: ownership begins only after successful native handle creation.
        let mapping = unsafe { OwnedHandle::from_raw_handle(mapping) };
        drop(writer);
        let reader = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(&path)
            .unwrap();
        assert!(
            probe_mapped_writers(&reader, &path, false).is_err(),
            "future writable views must not escape source quiescence"
        );
        drop(mapping);
        probe_mapped_writers(&reader, &path, false).unwrap();
    }
}
