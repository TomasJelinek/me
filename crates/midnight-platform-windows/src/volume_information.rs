//! Explicit volume metadata, with dynamic UTF-16 buffers and no media-error dialogs.
use crate::{storage_kind, volume_details};
use midnight_core::{Cancellation, FsError, VolumeCapacity, VolumeInformation, VolumeProperty};
use std::{
    ffi::OsString,
    io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr,
};
use windows::Win32::System::SystemServices::*;
use windows_sys::Win32::Storage::FileSystem::{
    DISK_SPACE_INFORMATION, GetDiskFreeSpaceExW, GetDiskSpaceInformationW, GetVolumeInformationW,
};

pub(crate) fn query(path: &Path, cancel: &Cancellation) -> Result<VolumeInformation, FsError> {
    query_resolved(path, cancel, volume_details::canonical)
}

fn query_resolved(
    path: &Path,
    cancel: &Cancellation,
    canonicalize: impl FnOnce(&Path) -> io::Result<PathBuf>,
) -> Result<VolumeInformation, FsError> {
    let fail = |error| FsError::from_io("query volume information", path, error);
    let _mode = volume_details::ErrorMode::new().map_err(fail)?;
    cancelled(cancel).map_err(fail)?;
    // Like the label and free-space queries, fall back to the lexical path on volumes
    // without a DOS final path; only a missing path stays an error.
    let resolved = volume_details::final_path(path, "query volume information", canonicalize)?;
    let root = volume_details::resolve_root(&resolved, volume_details::native_root)?;
    let mut information = VolumeInformation {
        root: Some(PathBuf::from(OsString::from_wide(&root[..root.len() - 1]))),
        ..Default::default()
    };
    let (mut serial, mut flags) = (0, 0);
    match volume_details::wide_buffer(volume_details::NAME_UNITS, |output| {
        let length = u32::try_from(output.len())
            .map_err(|_| io::Error::other("Volume label buffer overflow"))?;
        // SAFETY: root is terminated; output and scalar pointers are valid for this call.
        if unsafe {
            GetVolumeInformationW(
                root.as_ptr(),
                output.as_mut_ptr(),
                length,
                &mut serial,
                ptr::null_mut(),
                &mut flags,
                ptr::null_mut(),
                0,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }) {
        Ok(label) => {
            information.label = (!label.is_empty()).then(|| OsString::from_wide(&label));
            information.source =
                Some(format!("{:04X}-{:04X}", serial >> 16, serial & 0xffff).into());
            information.read_only = Some(flags & FILE_READ_ONLY_VOLUME != 0);
            information.properties = properties(flags);
        }
        Err(error) => information
            .unavailable
            .push(format!("Volume label and properties: {error}")),
    }
    cancelled(cancel).map_err(fail)?;
    match volume_details::wide_buffer(volume_details::NAME_UNITS, |output| {
        let length = u32::try_from(output.len())
            .map_err(|_| io::Error::other("Filesystem name buffer overflow"))?;
        // SAFETY: root and output have valid lengths; all unused pointers are null.
        if unsafe {
            GetVolumeInformationW(
                root.as_ptr(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                output.as_mut_ptr(),
                length,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }) {
        Ok(name) => information.filesystem = (!name.is_empty()).then(|| OsString::from_wide(&name)),
        Err(error) => information
            .unavailable
            .push(format!("Filesystem name: {error}")),
    }
    cancelled(cancel).map_err(fail)?;
    // Without the label query's flags, quotas are assumed: no fallback total.
    let quotas = information.source.is_none() || flags & FILE_VOLUME_QUOTAS != 0;
    information.capacity = capacity(&root, quotas, &mut information.unavailable);
    cancelled(cancel).map_err(fail)?;
    information.storage = storage_kind::detect(&resolved);
    cancelled(cancel).map_err(fail)?;
    Ok(information)
}

/// The volume's space. The total is the actual one (`GetDiskSpaceInformationW`). ReFS
/// refuses that query (STATUS_INVALID_PARAMETER, measured on Windows 11); there, and on
/// any volume without quotas (`quotas` false), the caller's total of
/// `GetDiskFreeSpaceExW` is the volume's, so it is used instead.
fn capacity(root: &[u16], quotas: bool, unavailable: &mut Vec<String>) -> VolumeCapacity {
    let mut capacity = VolumeCapacity::default();
    let (mut available, mut caller_total, mut free) = (0, 0, 0);
    let mut fallback_total = None;
    // SAFETY: terminated root and writable u64 outputs. The caller's total is limited by
    // quotas, so it is only a fallback for volumes without them.
    if unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut available, &mut caller_total, &mut free) }
        != 0
    {
        capacity.available = Some(available);
        capacity.free = Some(free);
        fallback_total = (!quotas && caller_total != 0).then_some(caller_total);
    } else {
        unavailable.push(format!("Free space: {}", io::Error::last_os_error()));
    }
    let mut measured = DISK_SPACE_INFORMATION::default();
    // SAFETY: writable SDK structure and terminated root. This API is available
    // before the project's Windows 10 22H2 minimum and reports quota-independent total.
    let status = unsafe { GetDiskSpaceInformationW(root.as_ptr(), &mut measured) };
    if status >= 0 {
        let unit = u64::from(measured.SectorsPerAllocationUnit)
            .checked_mul(u64::from(measured.BytesPerSector));
        capacity.total = unit
            .filter(|unit| *unit != 0)
            .and_then(|unit| measured.ActualTotalAllocationUnits.checked_mul(unit));
        if capacity.total.is_none() {
            unavailable
                .push("Total space: native capacity overflow or invalid allocation unit".into());
        }
    } else if let Some(total) = fallback_total {
        capacity.total = Some(total);
    } else {
        unavailable.push(format!(
            "Actual total space: Windows error 0x{:08X}",
            status as u32
        ));
    }
    capacity
}

fn properties(flags: u32) -> Vec<VolumeProperty> {
    [
        (
            FILE_CASE_PRESERVED_NAMES,
            VolumeProperty::CasePreservedNames,
        ),
        (
            FILE_CASE_SENSITIVE_SEARCH,
            VolumeProperty::CaseSensitiveLookup,
        ),
        (FILE_UNICODE_ON_DISK, VolumeProperty::UnicodeNames),
        (FILE_PERSISTENT_ACLS, VolumeProperty::PersistentAcls),
        (FILE_FILE_COMPRESSION, VolumeProperty::FileCompression),
        (FILE_SUPPORTS_SPARSE_FILES, VolumeProperty::SparseFiles),
        (FILE_NAMED_STREAMS, VolumeProperty::NamedStreams),
        (FILE_SUPPORTS_HARD_LINKS, VolumeProperty::HardLinks),
        (FILE_SUPPORTS_REPARSE_POINTS, VolumeProperty::ReparsePoints),
        (FILE_SUPPORTS_ENCRYPTION, VolumeProperty::Encryption),
        (FILE_VOLUME_QUOTAS, VolumeProperty::Quotas),
    ]
    .into_iter()
    .filter_map(|(flag, property)| (flags & flag != 0).then_some(property))
    .collect()
}

fn cancelled(cancel: &Cancellation) -> io::Result<()> {
    if cancel.is_cancelled() {
        Err(io::ErrorKind::Interrupted.into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStrExt;

    #[test]
    fn native_volume_details_report_actual_filesystem_and_capacity() {
        let fixture = crate::test_fixtures::build_temp("fixture-");
        let directory = fixture.path().join("Žluťoučký_磁碟_🦀");
        std::fs::create_dir(&directory).unwrap();
        let details = query(&directory, &Cancellation::default()).unwrap();
        assert!(details.root.as_ref().unwrap().is_absolute());
        assert!(!details.filesystem.as_ref().unwrap().is_empty());
        assert!(details.capacity.total.unwrap() > 0);
        assert!(details.capacity.free.unwrap() <= details.capacity.total.unwrap());
        assert!(details.capacity.available.is_some());
        assert!(details.read_only.is_some());
        assert!(!details.properties.is_empty());
        let raw = directory.join(OsString::from_wide(&[b'r' as u16, 0xd800]));
        std::fs::create_dir(&raw).unwrap();
        assert!(query(&raw, &Cancellation::default()).is_ok());
        let mut long = directory.clone();
        for _ in 0..4 {
            long = long.join("long_資料_".repeat(12));
        }
        std::fs::create_dir_all(&long).unwrap();
        assert!(long.as_os_str().encode_wide().count() > 260);
        assert!(query(&long, &Cancellation::default()).is_ok());
    }

    #[test]
    fn missing_or_cancelled_native_query_does_not_substitute_a_parent_volume() {
        let fixture = crate::test_fixtures::build_temp("fixture-");
        assert!(query(&fixture.path().join("missing"), &Cancellation::default()).is_err());
        let cancelled = Cancellation::default();
        cancelled.cancel();
        assert_eq!(
            query(fixture.path(), &cancelled).unwrap_err().kind,
            io::ErrorKind::Interrupted
        );
    }

    /// A volume without a DOS final path (RAM disk, encrypted container) fails
    /// canonicalization with ERROR_INVALID_FUNCTION; the lexical path still answers.
    #[test]
    fn a_volume_without_a_final_dos_path_still_reports_its_information() {
        let fixture = crate::test_fixtures::build_temp("fixture-");
        let invalid_function =
            |_: &Path| -> io::Result<PathBuf> { Err(io::Error::from_raw_os_error(1)) };
        let lexical =
            query_resolved(fixture.path(), &Cancellation::default(), invalid_function).unwrap();
        let canonical = query(fixture.path(), &Cancellation::default()).unwrap();
        // Canonicalization spells the root in its verbatim form; the volume is the same.
        let plain = |root: Option<PathBuf>| {
            root.map(|root| {
                root.to_string_lossy()
                    .trim_start_matches(r"\\?\")
                    .to_owned()
            })
        };
        assert_eq!(plain(lexical.root), plain(canonical.root));
        assert_eq!(lexical.filesystem, canonical.filesystem);
        assert_eq!(lexical.capacity.total, canonical.capacity.total);
        let missing = |_: &Path| -> io::Result<PathBuf> { Err(io::ErrorKind::NotFound.into()) };
        let error = query_resolved(fixture.path(), &Cancellation::default(), missing).unwrap_err();
        assert_eq!(error.kind, io::ErrorKind::NotFound);
    }

    #[test]
    fn capabilities_are_exactly_reported_flags() {
        assert!(properties(0).is_empty());
        assert_eq!(
            properties(FILE_NAMED_STREAMS | FILE_SUPPORTS_SPARSE_FILES),
            [VolumeProperty::SparseFiles, VolumeProperty::NamedStreams]
        );
    }
}
