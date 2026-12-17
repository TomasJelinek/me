//! Existing-output metadata. A stage is born private before any captured ACL is applied.
//! Access-control preservation includes owner, group, DACL and mandatory integrity labels.
//! Privileged auditing policy is administered by Windows, not copied by this capability.
use super::*;
use std::{
    mem::{offset_of, size_of},
    ptr,
};
use windows_sys::{
    Wdk::Storage::FileSystem::{
        FILE_EA_INFORMATION, FileEaInformation, NtQueryEaFile, NtQueryInformationFile,
    },
    Win32::{
        Foundation::RtlNtStatusToDosError,
        Security::*,
        System::{
            IO::{DeviceIoControl, IO_STATUS_BLOCK},
            Ioctl::FSCTL_SET_COMPRESSION,
        },
    },
};

const SECURITY: u32 = OWNER_SECURITY_INFORMATION
    | GROUP_SECURITY_INFORMATION
    | DACL_SECURITY_INFORMATION
    | LABEL_SECURITY_INFORMATION;
/// Attributes the replacement takes over exactly, through `FILE_BASIC_INFO`. The user
/// confirmed the replacement of this very file, so read-only, hidden and system are kept,
/// not reasons to refuse it.
const ATTRIBUTES: u32 = FILE_ATTRIBUTE_ARCHIVE
    | FILE_ATTRIBUTE_HIDDEN
    | FILE_ATTRIBUTE_SYSTEM
    | FILE_ATTRIBUTE_READONLY
    | FILE_ATTRIBUTE_NORMAL
    | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED;
/// How the original is stored, which the replacement follows by its own means: it is
/// compressed exactly when the original was (whatever its folder does to new files),
/// encrypted when the original was (created so) or when its folder encrypts new files,
/// and written as ordinary data whatever the original's sparse ranges.
const STORAGE: u32 =
    FILE_ATTRIBUTE_COMPRESSED | FILE_ATTRIBUTE_ENCRYPTED | FILE_ATTRIBUTE_SPARSE_FILE;
/// The original's contents may not be on this computer (offline storage, cloud files).
const REMOTE: u32 =
    FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
/// The attributes a readback compares with the original's.
const COMPARED: u32 = (ATTRIBUTES & !FILE_ATTRIBUTE_NORMAL) | FILE_ATTRIBUTE_COMPRESSED;

pub(super) struct Snapshot {
    security: Vec<u64>,
    attributes: u32,
    creation: i64,
    accessed: i64,
}

impl Snapshot {
    pub(super) fn capture(
        directory: &Directory,
        name: &OsStr,
        expected: &dyn TransferTarget,
        cancel: &Cancellation,
    ) -> Result<Self, FsError> {
        directory.revalidate(cancel)?;
        validate_name(name).map_err(|e| error(&directory.path, e))?;
        let path = directory.path.join(name);
        if expected.entry().item.path != path || expected.entry().item.kind != EntryKind::File {
            return Err(invalid(
                &path,
                "preservation requires the consented regular file",
            ));
        }
        expected.revalidate(cancel)?;
        let file = native::open_relative(
            &directory.file,
            name,
            FILE_READ_ATTRIBUTES | READ_CONTROL | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            FILE_NON_DIRECTORY_FILE,
        )
        .map_err(|e| error(&path, e))?;
        if identity(&file, &path)? != expected.entry().identity {
            return Err(invalid(
                &path,
                "existing output changed before metadata capture",
            ));
        }
        let basic = basic(&file, &path)?;
        let attributes = basic.FileAttributes;
        // Replacing such a file downloads nothing, but its original would be kept for
        // recovery as a placeholder of contents that may exist nowhere else.
        if attributes & REMOTE != 0 {
            return Err(unsupported(
                &path,
                "Existing output is a cloud or offline file whose contents may not be on this \
                 computer; it was not replaced. Make it available on this device first.",
            ));
        }
        if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(unsupported(
                &path,
                "Existing output is a link or another special file; it was not replaced.",
            ));
        }
        let other = attributes & !(ATTRIBUTES | STORAGE);
        if other != 0 {
            return Err(unsupported(
                &path,
                &format!(
                    "Existing output has attributes that its replacement could not keep \
                     ({other:#x}); it was not replaced."
                ),
            ));
        }
        require_single_stream(&file, &path)?;
        require_no_extended_attributes(&file, &path, directory, name)?;
        let snapshot = Self {
            security: security(&file, &path)?,
            attributes: basic.FileAttributes,
            creation: basic.CreationTime,
            accessed: basic.LastAccessTime,
        };
        expected.revalidate(cancel)?;
        Ok(snapshot)
    }

    pub(super) fn initialize(&self, file: &File, path: &Path) -> Result<(), FsError> {
        let mut protected = self.security.clone();
        let descriptor = protected.as_mut_ptr().cast();
        // SAFETY: this owned descriptor copy is writable and initialized by Windows.
        // SetKernelObjectSecurity consumes descriptor control bits; the information
        // mask alone does not prevent an unprotected source from re-enabling inheritance.
        if unsafe { SetSecurityDescriptorControl(descriptor, SE_DACL_PROTECTED, SE_DACL_PROTECTED) }
            == 0
        {
            return Err(error(path, io::Error::last_os_error()));
        }
        let mut present = 0;
        let mut defaulted = 0;
        let mut acl = ptr::null_mut();
        // SAFETY: the native snapshot owns a valid descriptor and borrowed SACL output.
        if unsafe { GetSecurityDescriptorSacl(descriptor, &mut present, &mut acl, &mut defaulted) }
            == 0
        {
            return Err(error(path, io::Error::last_os_error()));
        }
        // Setting a missing label manufactures an explicit NULL SACL. Leave it absent
        // instead; readback still rejects an unexpected inherited mandatory label.
        let information = if present != 0 && !acl.is_null() {
            SECURITY
        } else {
            SECURITY & !LABEL_SECURITY_INFORMATION
        };
        // SAFETY: the owned empty stage has WRITE_DAC/WRITE_OWNER; the initialized
        // descriptor stays live. Protected DACL excludes permissive parent inheritance.
        if unsafe {
            SetKernelObjectSecurity(
                file.as_raw_handle(),
                information | PROTECTED_DACL_SECURITY_INFORMATION,
                descriptor,
            )
        } == 0
        {
            return Err(error(path, io::Error::last_os_error()));
        }
        self.match_compression(file, path)?;
        self.apply_attributes(file, path)?;
        self.verify(file, path)
    }

    /// Whether the replacement takes the original's read-only attribute.
    pub(super) fn read_only(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_READONLY != 0
    }

    /// Attributes the stage is created with: encryption, which only creation applies.
    pub(super) fn creation_attributes(&self) -> u32 {
        self.attributes & FILE_ATTRIBUTE_ENCRYPTED
    }

    /// Compresses the empty stage when the original was compressed, and leaves it plain
    /// when the original was not, whatever its folder gives new files.
    fn match_compression(&self, file: &File, path: &Path) -> Result<(), FsError> {
        let wanted = self.attributes & FILE_ATTRIBUTE_COMPRESSED != 0;
        if (basic(file, path)?.FileAttributes & FILE_ATTRIBUTE_COMPRESSED != 0) == wanted {
            return Ok(());
        }
        // COMPRESSION_FORMAT_DEFAULT or COMPRESSION_FORMAT_NONE.
        let format: u16 = if wanted { 1 } else { 0 };
        let mut returned = 0;
        // SAFETY: the owned stage has read and write data access; the fixed-size input
        // stays live for this synchronous control call.
        if unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_SET_COMPRESSION,
                (&format as *const u16).cast(),
                size_of::<u16>() as u32,
                ptr::null_mut(),
                0,
                &mut returned,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(error(path, io::Error::last_os_error()));
        }
        Ok(())
    }

    pub(super) fn apply_attributes(&self, file: &File, path: &Path) -> Result<(), FsError> {
        // Zero would leave the stage's attributes as they are; NORMAL clears them.
        let attributes = match self.attributes & ATTRIBUTES & !FILE_ATTRIBUTE_NORMAL {
            0 => FILE_ATTRIBUTE_NORMAL,
            kept => kept,
        };
        let information = FILE_BASIC_INFO {
            CreationTime: self.creation,
            LastAccessTime: self.accessed,
            FileAttributes: attributes,
            ..Default::default()
        };
        // SAFETY: the owned stage has WRITE_ATTRIBUTES; this fixed-size structure is live.
        // Zero last-write/change fields retain the new output's actual write timestamps.
        if unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FileBasicInfo,
                (&information as *const FILE_BASIC_INFO).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            )
        } == 0
        {
            return Err(error(path, io::Error::last_os_error()));
        }
        Ok(())
    }

    pub(super) fn verify(&self, file: &File, path: &Path) -> Result<(), FsError> {
        let current = security(file, path)?;
        let mut control = 0;
        let mut revision = 0;
        // SAFETY: initialized descriptor and writable scalar outputs remain live.
        if unsafe {
            GetSecurityDescriptorControl(
                current.as_ptr().cast_mut().cast(),
                &mut control,
                &mut revision,
            )
        } == 0
        {
            return Err(error(path, io::Error::last_os_error()));
        }
        if control & SE_DACL_PROTECTED == 0 {
            return Err(unsupported(
                path,
                "The output stage DACL is not protected against inheritance.",
            ));
        }
        let names = [
            "owner",
            "group",
            "DACL presence",
            "DACL",
            "label presence",
            "label",
        ];
        for ((actual, expected), name) in security_parts(&current, path)?
            .iter()
            .zip(security_parts(&self.security, path)?)
            .zip(names)
        {
            if actual != &expected {
                return Err(unsupported(
                    path,
                    &format!(
                        "Existing output {name} could not be preserved exactly ({} versus {} bytes).",
                        actual.len(),
                        expected.len()
                    ),
                ));
            }
        }
        let actual = basic(file, path)?.FileAttributes;
        if self.attributes & FILE_ATTRIBUTE_ENCRYPTED != 0 && actual & FILE_ATTRIBUTE_ENCRYPTED == 0
        {
            return Err(unsupported(
                path,
                "Existing output is encrypted, and its replacement could not be encrypted; it \
                 was not replaced.",
            ));
        }
        if actual & COMPARED != self.attributes & COMPARED {
            return Err(unsupported(
                path,
                &format!(
                    "Existing output attributes could not be preserved exactly ({actual:#x} versus {:#x}).",
                    self.attributes
                ),
            ));
        }
        Ok(())
    }
}

fn basic(file: &File, path: &Path) -> Result<FILE_BASIC_INFO, FsError> {
    let mut value = FILE_BASIC_INFO::default();
    // SAFETY: live handle and exact, writable native structure.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            (&mut value as *mut FILE_BASIC_INFO).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    } == 0
    {
        return Err(error(path, io::Error::last_os_error()));
    }
    Ok(value)
}

fn security(file: &File, path: &Path) -> Result<Vec<u64>, FsError> {
    let mut needed = 0;
    // SAFETY: live READ_CONTROL handle; zero-length query writes only needed.
    let probed = unsafe {
        GetKernelObjectSecurity(
            file.as_raw_handle(),
            SECURITY,
            ptr::null_mut(),
            0,
            &mut needed,
        )
    };
    if probed == 0 {
        // The size probe is expected to fail with ERROR_INSUFFICIENT_BUFFER; any other
        // failure (access denied, an unsupported filesystem) is the real cause.
        let failure = io::Error::last_os_error();
        if failure.raw_os_error() != Some(122) {
            return Err(error(path, failure));
        }
    }
    if needed == 0 || needed > 1024 * 1024 {
        return Err(unsupported(
            path,
            "Existing output security cannot be captured within its metadata budget.",
        ));
    }
    let length = needed as usize;
    let mut storage = vec![0u64; length.div_ceil(8)];
    // SAFETY: aligned writable storage covers the queried size. Races that increase the
    // required size fail this call; they never authorize partial security preservation.
    if unsafe {
        GetKernelObjectSecurity(
            file.as_raw_handle(),
            SECURITY,
            storage.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(error(path, io::Error::last_os_error()));
    }
    // A share's server supplies these offsets and sizes. `initialize` hands the captured
    // descriptor to SetKernelObjectSecurity, which follows them, before `verify` walks it:
    // check it here, once, before anything follows an offset in it.
    super::descriptor::checked(&storage, length).map_err(|e| error(path, e))?;
    Ok(storage)
}

fn security_parts(storage: &[u64], path: &Path) -> Result<Vec<Vec<u8>>, FsError> {
    super::descriptor::checked(storage, size_of_val(storage)).map_err(|e| error(path, e))?;
    let descriptor = storage.as_ptr().cast_mut().cast();
    let mut owner = ptr::null_mut();
    let mut group = ptr::null_mut();
    let mut dacl = ptr::null_mut();
    let mut sacl = ptr::null_mut();
    let mut dacl_present = 0;
    let mut sacl_present = 0;
    let mut defaulted = 0;
    // SAFETY: storage came from successful native security queries, and all output
    // pointers remain borrowed only until their bytes are copied below.
    if unsafe {
        GetSecurityDescriptorOwner(descriptor, &mut owner, &mut defaulted) == 0
            || GetSecurityDescriptorGroup(descriptor, &mut group, &mut defaulted) == 0
            || GetSecurityDescriptorDacl(descriptor, &mut dacl_present, &mut dacl, &mut defaulted)
                == 0
            || GetSecurityDescriptorSacl(descriptor, &mut sacl_present, &mut sacl, &mut defaulted)
                == 0
    } {
        return Err(error(path, io::Error::last_os_error()));
    }
    let mut parts = Vec::with_capacity(6);
    for sid in [owner, group] {
        if sid.is_null() {
            parts.push(Vec::new());
        } else {
            // SAFETY: SID is native-validated and borrowed from live descriptor storage.
            let bytes =
                unsafe { std::slice::from_raw_parts(sid.cast::<u8>(), GetLengthSid(sid) as usize) };
            parts.push(bytes.to_vec());
        }
    }
    for (present, acl) in [(dacl_present, dacl), (sacl_present, sacl)] {
        parts.push(present.to_ne_bytes().to_vec());
        parts.push(if acl.is_null() {
            Vec::new()
        } else {
            // SAFETY: ACL is initialized by Windows and within live descriptor storage.
            unsafe {
                std::slice::from_raw_parts(acl.cast::<u8>(), (*acl).AclSize as usize).to_vec()
            }
        });
    }
    Ok(parts)
}

fn require_single_stream(file: &File, path: &Path) -> Result<(), FsError> {
    let mut storage = vec![0u64; 64 * 1024 / 8];
    // SAFETY: live handle and aligned writable bounded native stream buffer.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileStreamInfo,
            storage.as_mut_ptr().cast(),
            (storage.len() * 8) as u32,
        )
    } == 0
    {
        return Err(unsupported(
            path,
            "Cannot inspect every existing output stream; replacement refused.",
        ));
    }
    // SAFETY: byte view covers exactly the initialized, aligned allocation.
    let bytes =
        unsafe { std::slice::from_raw_parts(storage.as_ptr().cast::<u8>(), storage.len() * 8) };
    match stream_names(bytes) {
        Some(names)
            if names.iter().any(|name| name == "::$DATA")
                && names
                    .iter()
                    .all(|name| name == "::$DATA" || is_scan_verdict(name)) =>
        {
            Ok(())
        }
        _ => Err(unsupported(
            path,
            "Existing output has alternate data streams; replacement would lose them and was refused.",
        )),
    }
}

/// Whether a named stream is Microsoft Defender for Endpoint DLP's verdict on the
/// contents (`:sec.endpointdlp:$DATA`), which it adds to scanned file types (settings
/// exports' `.json` among them) seconds after they are written. It describes the
/// original's contents, so a replacement must not carry it over: Endpoint DLP scans the
/// new file and writes its own.
fn is_scan_verdict(name: &str) -> bool {
    name.eq_ignore_ascii_case(":sec.endpointdlp:$DATA")
}

/// The stream names of a `FILE_STREAM_INFO` list (`::$DATA`, `:name:$DATA`); None when
/// an entry does not fit the buffer or its chain does not move forward.
fn stream_names(buffer: &[u8]) -> Option<Vec<String>> {
    let start = offset_of!(FILE_STREAM_INFO, StreamName);
    let mut names = Vec::new();
    let mut offset = 0_usize;
    loop {
        let header = buffer.get(offset..offset.checked_add(start)?)?;
        let next = u32::from_ne_bytes(header[0..4].try_into().ok()?) as usize;
        let length = u32::from_ne_bytes(header[4..8].try_into().ok()?) as usize;
        let name_start = offset + start;
        let name = buffer.get(name_start..name_start.checked_add(length)?)?;
        let (pairs, rest) = name.as_chunks::<2>();
        if !rest.is_empty() {
            return None;
        }
        let units: Vec<u16> = pairs.iter().map(|pair| u16::from_ne_bytes(*pair)).collect();
        names.push(String::from_utf16(&units).ok()?);
        if next == 0 {
            return Some(names);
        }
        if next < start {
            return None;
        }
        offset = offset.checked_add(next)?;
    }
}

/// Refuses an original with extended attributes, which its replacement would lose, except
/// the ones security software keeps about its contents ([`is_content_verdict`]). Their
/// names are read only when the original has any, through a second handle with
/// `FILE_READ_EA` on the same file.
fn require_no_extended_attributes(
    file: &File,
    path: &Path,
    directory: &Directory,
    name: &OsStr,
) -> Result<(), FsError> {
    let mut attributes = FILE_EA_INFORMATION::default();
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: synchronous query into the exact writable native structure of a live handle.
    let code = unsafe {
        NtQueryInformationFile(
            file.as_raw_handle(),
            &mut status,
            (&mut attributes as *mut FILE_EA_INFORMATION).cast(),
            size_of::<FILE_EA_INFORMATION>() as u32,
            FileEaInformation,
        )
    };
    if code < 0 {
        // SAFETY: pure conversion of the returned native error status.
        return Err(error(
            path,
            io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(code) } as i32),
        ));
    }
    if attributes.EaSize == 0 {
        return Ok(());
    }
    let refused = || {
        unsupported(
            path,
            "Existing output has extended attributes that cannot be preserved; replacement refused.",
        )
    };
    let reader = native::open_relative(
        &directory.file,
        name,
        FILE_READ_EA | SYNCHRONIZE,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        FILE_OPEN,
        FILE_NON_DIRECTORY_FILE,
    )
    .map_err(|e| error(path, e))?;
    if identity(&reader, path)? != identity(file, path)? {
        return Err(invalid(
            path,
            "existing output changed before metadata capture",
        ));
    }
    // An EA set is at most 64 KiB in either format; the slack covers the alignment of
    // the full format's entries.
    let mut buffer = vec![0_u64; (attributes.EaSize as usize + 1024).min(70 * 1024) / 8];
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: synchronous query of a live handle into a writable, 8-byte aligned buffer of
    // the length given; no EA list or index is passed, and the scan restarts.
    let code = unsafe {
        NtQueryEaFile(
            reader.as_raw_handle(),
            &mut status,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * 8) as u32,
            false,
            ptr::null(),
            0,
            ptr::null(),
            true,
        )
    };
    if code < 0 {
        return Err(refused());
    }
    // SAFETY: byte view of the initialized, aligned allocation, cut to what was returned.
    let bytes =
        unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), buffer.len() * 8) };
    let returned = &bytes[..(status.Information).min(bytes.len())];
    match ea_names(returned) {
        Some(names) if !names.is_empty() && names.iter().all(|name| is_content_verdict(name)) => {
            Ok(())
        }
        _ => Err(refused()),
    }
}

/// Whether an EA is one that security software keeps about the file's contents, which a
/// replacement must not carry over and could not (only the kernel sets `$KERNEL.` EAs):
/// - a kernel-purge cache (`$KERNEL.PURGE.*`, such as `$KERNEL.PURGE.SEC.FILEHASH`),
///   which NTFS deletes when the data changes;
/// - Microsoft Defender for Endpoint DLP's verdict (`$KERNEL.SEC.ENDPOINTDLP`, kept with
///   the `sec.endpointdlp` stream, [`is_scan_verdict`]), which it writes anew for the new
///   file.
///
/// Security software adds them to files seconds after they are written. Any other EA,
/// `$KERNEL.` ones included (an origin claim, for example), is kept by refusing.
fn is_content_verdict(name: &[u8]) -> bool {
    const PURGE: &[u8] = b"$KERNEL.PURGE.";
    (name.len() > PURGE.len() && name[..PURGE.len()].eq_ignore_ascii_case(PURGE))
        || name.eq_ignore_ascii_case(b"$KERNEL.SEC.ENDPOINTDLP")
}

/// The names in a `FILE_FULL_EA_INFORMATION` list as `NtQueryEaFile` returns it; None
/// when an entry does not fit the buffer or its chain does not move forward.
fn ea_names(buffer: &[u8]) -> Option<Vec<&[u8]>> {
    let mut names = Vec::new();
    let mut offset = 0_usize;
    loop {
        let header = buffer.get(offset..offset.checked_add(8)?)?;
        let next = u32::from_le_bytes(header[0..4].try_into().ok()?) as usize;
        let name_length = usize::from(header[5]);
        let start = offset + 8;
        names.push(buffer.get(start..start.checked_add(name_length)?)?);
        if next == 0 {
            return Some(names);
        }
        if next < 8 {
            return None;
        }
        offset = offset.checked_add(next)?;
    }
}

#[cfg(test)]
mod stream_tests {
    use super::{FILE_STREAM_INFO, is_scan_verdict, offset_of, stream_names};

    /// One `FILE_STREAM_INFO` entry, padded to 8 bytes when another follows.
    fn entry(name: &str, last: bool) -> Vec<u8> {
        let start = offset_of!(FILE_STREAM_INFO, StreamName);
        let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_ne_bytes).collect();
        let mut bytes = vec![0; start];
        bytes[4..8].copy_from_slice(&(units.len() as u32).to_ne_bytes());
        bytes.extend(units);
        if !last {
            while !bytes.len().is_multiple_of(8) {
                bytes.push(0);
            }
            let next = bytes.len() as u32;
            bytes[0..4].copy_from_slice(&next.to_ne_bytes());
        }
        bytes
    }

    #[test]
    fn every_stream_name_is_read_in_order() {
        let mut list = entry("::$DATA", false);
        list.extend(entry(":sec.endpointdlp:$DATA", true));
        assert_eq!(
            stream_names(&list).unwrap(),
            ["::$DATA", ":sec.endpointdlp:$DATA"]
        );
    }

    #[test]
    fn only_the_endpoint_dlp_verdict_may_be_dropped() {
        assert!(is_scan_verdict(":sec.endpointdlp:$DATA"));
        assert!(is_scan_verdict(":SEC.EndpointDLP:$DATA"));
        for name in [
            "::$DATA",
            ":Zone.Identifier:$DATA",
            ":sec.endpointdlp.notes:$DATA",
            ":user:$DATA",
        ] {
            assert!(!is_scan_verdict(name), "{name}");
        }
    }

    #[test]
    fn a_truncated_or_looping_list_is_refused() {
        let whole = entry("::$DATA", true);
        assert!(stream_names(&whole[..whole.len() - 2]).is_none());
        let mut looping = entry("::$DATA", true);
        looping[0..4].copy_from_slice(&4_u32.to_ne_bytes());
        assert!(stream_names(&looping).is_none());
        assert!(stream_names(&[]).is_none());
    }
}

#[cfg(test)]
mod ea_tests {
    use super::{ea_names, is_content_verdict};

    /// One `FILE_FULL_EA_INFORMATION` entry, padded to 4 bytes when another follows.
    fn entry(name: &[u8], value: &[u8], last: bool) -> Vec<u8> {
        let mut bytes = vec![0; 8];
        bytes[5] = name.len() as u8;
        bytes[6..8].copy_from_slice(&(value.len() as u16).to_le_bytes());
        bytes.extend_from_slice(name);
        bytes.push(0);
        bytes.extend_from_slice(value);
        if !last {
            while !bytes.len().is_multiple_of(4) {
                bytes.push(0);
            }
            let next = bytes.len() as u32;
            bytes[0..4].copy_from_slice(&next.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn the_names_of_an_ea_list_are_read_in_order() {
        let mut list = entry(b"$KERNEL.PURGE.SEC.FILEHASH", &[3; 94], false);
        list.extend(entry(b"USER.NOTE", b"kept", true));
        let names = ea_names(&list).unwrap();
        assert_eq!(
            names,
            [b"$KERNEL.PURGE.SEC.FILEHASH".as_slice(), b"USER.NOTE"]
        );
    }

    #[test]
    fn only_content_verdicts_may_be_dropped() {
        for name in [
            &b"$KERNEL.PURGE.SEC.FILEHASH"[..],
            b"$Kernel.Purge.ESBCache",
            b"$KERNEL.SEC.ENDPOINTDLP",
            b"$kernel.sec.endpointdlp",
        ] {
            assert!(is_content_verdict(name), "{name:?}");
        }
        for name in [
            &b"$KERNEL.PURGE."[..],
            b"$KERNEL.SMARTLOCKER.ORIGINCLAIM",
            b"$KERNEL.SEC.ENDPOINTDLP.EXTRA",
            b"USER.NOTE",
            b"",
        ] {
            assert!(!is_content_verdict(name), "{name:?}");
        }
    }

    #[test]
    fn a_truncated_or_looping_list_is_refused() {
        let whole = entry(b"$KERNEL.PURGE.SEC.FILEHASH", &[1; 10], true);
        assert!(ea_names(&whole[..12]).is_none());
        let mut looping = entry(b"A", b"", true);
        looping[0..4].copy_from_slice(&4_u32.to_le_bytes());
        assert!(ea_names(&looping).is_none());
        assert!(ea_names(&[]).is_none());
    }
}
