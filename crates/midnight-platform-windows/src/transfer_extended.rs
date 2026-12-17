//! Extended attributes and permissions of a copied file or folder
//! (`TransferExtras::extended_metadata`): its NTFS extended attributes (EAs), and its
//! owner, group and access list (DACL). The `$KERNEL.*` EAs only Windows itself sets
//! (security software's verdicts, purge caches, code-integrity claims) are neither read
//! nor asked about. The integrity label and auditing (SACL) are Windows' to administer.
//!
//! A source whose access list is protected gives the copy that exact list. One that
//! inherits gives the copy its own explicit entries, followed by the entries the copy
//! inherited from its new folder, as File Explorer's and Open Salamander's Copy do. The
//! owner can be set only to the user (or a group of theirs that may own files) unless the
//! process holds the restore privilege; otherwise the rest is set and the owner is
//! reported as not preserved.
use super::*;
use midnight_core::TransferExtendedMetadata;
use std::{mem::size_of, ptr};
use windows_sys::{
    Wdk::Storage::FileSystem::{
        FILE_EA_INFORMATION, FileEaInformation, NtQueryEaFile, NtQueryInformationFile, NtSetEaFile,
    },
    Win32::{
        Foundation::RtlNtStatusToDosError,
        Security::{
            DACL_SECURITY_INFORMATION, EqualSid, GROUP_SECURITY_INFORMATION,
            GetKernelObjectSecurity, GetSecurityDescriptorControl, GetSecurityDescriptorDacl,
            GetSecurityDescriptorGroup, GetSecurityDescriptorOwner, INHERITED_ACE,
            InitializeSecurityDescriptor, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
            SE_DACL_AUTO_INHERITED, SE_DACL_PROTECTED, SECURITY_DESCRIPTOR,
            SetKernelObjectSecurity, SetSecurityDescriptorControl, SetSecurityDescriptorDacl,
            SetSecurityDescriptorGroup, SetSecurityDescriptorOwner,
        },
        System::IO::IO_STATUS_BLOCK,
    },
};

/// An EA set is at most 64 KiB; a security descriptor is far smaller than this bound.
const MAX_EA_BYTES: usize = 70 * 1024;
const MAX_SECURITY_BYTES: u32 = 1024 * 1024;
const SECURITY: u32 =
    OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
const ERROR_INSUFFICIENT_BUFFER: i32 = 122;

/// Whether an EA is one that only Windows sets and that describes this very file
/// (`$KERNEL.*`): a copy can neither carry nor lose it.
fn is_system(name: &[u8]) -> bool {
    const KERNEL: &[u8] = b"$KERNEL.";
    name.len() >= KERNEL.len() && name[..KERNEL.len()].eq_ignore_ascii_case(KERNEL)
}

/// One EA of a `FILE_FULL_EA_INFORMATION` list: its name and value.
struct Ea<'a> {
    name: &'a [u8],
    value: &'a [u8],
}

/// The entries of a `FILE_FULL_EA_INFORMATION` list as `NtQueryEaFile` returns it; None
/// when an entry does not fit the buffer or its chain does not move forward.
fn parse(buffer: &[u8]) -> Option<Vec<Ea<'_>>> {
    let mut entries = Vec::new();
    let mut offset = 0_usize;
    loop {
        let header = buffer.get(offset..offset.checked_add(8)?)?;
        let next = u32::from_le_bytes(header[0..4].try_into().ok()?) as usize;
        let name_length = usize::from(header[5]);
        let value_length = usize::from(u16::from_le_bytes(header[6..8].try_into().ok()?));
        let name_start = offset + 8;
        let name = buffer.get(name_start..name_start.checked_add(name_length)?)?;
        let value_start = name_start + name_length + 1;
        let value = buffer.get(value_start..value_start.checked_add(value_length)?)?;
        entries.push(Ea { name, value });
        if next == 0 {
            return Some(entries);
        }
        if next < 8 {
            return None;
        }
        offset = offset.checked_add(next)?;
    }
}

/// A `FILE_FULL_EA_INFORMATION` list of `attributes` for `NtSetEaFile`: each entry
/// aligned to four bytes, the last one ending the chain.
fn build(attributes: &[(Vec<u8>, Vec<u8>)]) -> Option<Vec<u8>> {
    let mut buffer = Vec::new();
    let mut last = None;
    for (name, value) in attributes {
        let (Ok(name_length), Ok(value_length)) =
            (u8::try_from(name.len()), u16::try_from(value.len()))
        else {
            return None;
        };
        while !buffer.len().is_multiple_of(4) {
            buffer.push(0);
        }
        let start = buffer.len();
        if let Some(previous) = last {
            let next = u32::try_from(start - previous).ok()?;
            buffer[previous..previous + 4].copy_from_slice(&next.to_le_bytes());
        }
        buffer.extend_from_slice(&0_u32.to_le_bytes());
        buffer.push(0);
        buffer.push(name_length);
        buffer.extend_from_slice(&value_length.to_le_bytes());
        buffer.extend_from_slice(name);
        buffer.push(0);
        buffer.extend_from_slice(value);
        last = Some(start);
    }
    (buffer.len() <= MAX_EA_BYTES).then_some(buffer)
}

fn status_error(path: &Path, code: i32) -> FsError {
    // SAFETY: pure conversion of a returned native error status.
    error(
        path,
        io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(code) } as i32),
    )
}

/// The EA list of `file`, which must have FILE_READ_EA; empty without EAs.
fn read_eas(file: &File, path: &Path) -> Result<Vec<u8>, FsError> {
    let mut information = FILE_EA_INFORMATION::default();
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: synchronous query into the exact writable native structure of a live handle.
    let code = unsafe {
        NtQueryInformationFile(
            file.as_raw_handle(),
            &mut status,
            (&mut information as *mut FILE_EA_INFORMATION).cast(),
            size_of::<FILE_EA_INFORMATION>() as u32,
            FileEaInformation,
        )
    };
    if code < 0 {
        return Err(status_error(path, code));
    }
    if information.EaSize == 0 {
        return Ok(Vec::new());
    }
    let mut buffer = vec![0_u64; (information.EaSize as usize + 1024).min(MAX_EA_BYTES) / 8];
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: synchronous query of a live handle into a writable, 8-byte aligned buffer of
    // the length given; no EA list or index is passed, and the scan restarts.
    let code = unsafe {
        NtQueryEaFile(
            file.as_raw_handle(),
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
        return Err(status_error(path, code));
    }
    // SAFETY: byte view of the initialized, aligned allocation, cut to what was returned.
    let bytes =
        unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), buffer.len() * 8) };
    Ok(bytes[..status.Information.min(bytes.len())].to_vec())
}

/// A second handle on the very object `file` refers to.
fn reopen(file: &File, path: &Path, access: u32) -> Result<File, FsError> {
    native::reopen(file, access | SYNCHRONIZE, SHARE_ALL).map_err(|e| error(path, e))
}

/// The names of the EAs of `file` a copy without `extended_metadata` leaves behind.
pub(crate) fn ea_names(file: &File, path: &Path) -> Result<Vec<String>, FsError> {
    // Most files have no EAs, which the source's own handle reports; only a list to read
    // needs a handle with FILE_READ_EA.
    let list = match read_eas(file, path) {
        Ok(list) => list,
        Err(_) => read_eas(&reopen(file, path, FILE_READ_EA)?, path)?,
    };
    if list.is_empty() {
        return Ok(Vec::new());
    }
    let entries = parse(&list).ok_or_else(|| invalid(path, "invalid native EA list"))?;
    Ok(entries
        .iter()
        .filter(|entry| !is_system(entry.name))
        .map(|entry| String::from_utf8_lossy(entry.name).into_owned())
        .collect())
}

/// The owner, group and DACL of `file` (READ_CONTROL) as a self-relative descriptor.
fn security(file: &File, path: &Path) -> Result<Vec<u64>, FsError> {
    let mut needed = 0;
    // SAFETY: live READ_CONTROL handle; zero-length query writes only `needed`.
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
        let failure = io::Error::last_os_error();
        if failure.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER) {
            return Err(error(path, failure));
        }
    }
    if needed == 0 || needed > MAX_SECURITY_BYTES {
        return Err(unsupported(path, "The permissions are too large to copy."));
    }
    let length = needed as usize;
    let mut storage = vec![0_u64; length.div_ceil(8)];
    // SAFETY: aligned writable storage covers the queried size.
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
    super::descriptor::checked(&storage, length).map_err(|e| error(path, e))?;
    Ok(storage)
}

/// The extended attributes and permissions of `file` that a copy carries.
pub(crate) fn read(file: &File, path: &Path) -> Result<TransferExtendedMetadata, FsError> {
    let reader = reopen(file, path, FILE_READ_EA | READ_CONTROL)?;
    let list = read_eas(&reader, path)?;
    let attributes = if list.is_empty() {
        Vec::new()
    } else {
        parse(&list)
            .ok_or_else(|| invalid(path, "invalid native EA list"))?
            .into_iter()
            .filter(|entry| !is_system(entry.name) && !entry.value.is_empty())
            .map(|entry| (entry.name.to_vec(), entry.value.to_vec()))
            .collect()
    };
    let storage = security(&reader, path)?;
    // SAFETY: byte view of the validated, initialized descriptor storage.
    let bytes =
        unsafe { std::slice::from_raw_parts(storage.as_ptr().cast::<u8>(), storage.len() * 8) };
    Ok(TransferExtendedMetadata {
        attributes,
        security: Some(bytes.to_vec()),
        owner: None,
    })
}

/// Parts of a security descriptor, borrowed from its storage.
struct Parts {
    owner: *mut core::ffi::c_void,
    group: *mut core::ffi::c_void,
    dacl: Option<*mut windows_sys::Win32::Security::ACL>,
    protected: bool,
}

fn parts(storage: &[u64], path: &Path) -> Result<Parts, FsError> {
    let descriptor: PSECURITY_DESCRIPTOR = storage.as_ptr().cast_mut().cast();
    let (mut owner, mut group, mut dacl) = (ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
    let (mut present, mut defaulted, mut control, mut revision) = (0, 0, 0_u16, 0_u32);
    // SAFETY: the descriptor was validated (`descriptor::checked`); the outputs borrow
    // from its storage, which the caller keeps alive while they are used.
    if unsafe {
        GetSecurityDescriptorOwner(descriptor, &mut owner, &mut defaulted) == 0
            || GetSecurityDescriptorGroup(descriptor, &mut group, &mut defaulted) == 0
            || GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted) == 0
            || GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) == 0
    } {
        return Err(error(path, io::Error::last_os_error()));
    }
    Ok(Parts {
        owner,
        group,
        dacl: (present != 0 && !dacl.is_null()).then_some(dacl),
        protected: control & SE_DACL_PROTECTED != 0,
    })
}

/// The ACEs of `acl` whose inheritance flag is `inherited`, as bytes.
fn aces(acl: *const windows_sys::Win32::Security::ACL, inherited: bool) -> Option<Vec<u8>> {
    // SAFETY: a native-validated ACL inside live descriptor storage.
    let (size, count) = unsafe { ((*acl).AclSize as usize, (*acl).AceCount as usize) };
    // SAFETY: the ACL's own size bounds the bytes viewed; every read below is checked.
    let bytes = unsafe { std::slice::from_raw_parts(acl.cast::<u8>(), size) };
    let mut selected = Vec::new();
    let mut offset = 8;
    for _ in 0..count {
        let header = bytes.get(offset..offset + 4)?;
        let length = usize::from(u16::from_le_bytes([header[2], header[3]]));
        if length < 4 {
            return None;
        }
        let ace = bytes.get(offset..offset + length)?;
        if (u32::from(header[1]) & INHERITED_ACE != 0) == inherited {
            selected.extend_from_slice(ace);
        }
        offset += length;
    }
    Some(selected)
}

/// An ACL of revision `revision` holding the ACE bytes `entries`, 8-byte aligned.
fn acl(revision: u8, entries: &[u8]) -> Option<Vec<u64>> {
    let size = u16::try_from(8 + entries.len()).ok()?;
    let mut count = 0_u16;
    let mut offset = 0;
    while offset < entries.len() {
        offset += usize::from(u16::from_le_bytes([
            entries[offset + 2],
            entries[offset + 3],
        ]));
        count = count.checked_add(1)?;
    }
    let mut bytes = vec![revision, 0];
    bytes.extend_from_slice(&size.to_le_bytes());
    bytes.extend_from_slice(&count.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(entries);
    let mut storage = vec![0_u64; bytes.len().div_ceil(8)];
    // SAFETY: the storage holds at least `bytes.len()` writable bytes.
    unsafe {
        ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            storage.as_mut_ptr().cast::<u8>(),
            bytes.len(),
        )
    };
    Some(storage)
}

/// Give `file` (READ_CONTROL and WRITE_DAC, with `owner` also WRITE_OWNER) the owner,
/// group and access list of the self-relative descriptor `source`. False when Windows
/// refused the owner (or the group) and only the rest was set.
fn apply_security(file: &File, path: &Path, source: &[u8], owner: bool) -> Result<bool, FsError> {
    let mut storage = vec![0_u64; source.len().div_ceil(8)];
    // SAFETY: the storage holds at least `source.len()` writable bytes.
    unsafe {
        ptr::copy_nonoverlapping(
            source.as_ptr(),
            storage.as_mut_ptr().cast::<u8>(),
            source.len(),
        )
    };
    super::descriptor::checked(&storage, source.len()).map_err(|e| error(path, e))?;
    let wanted = parts(&storage, path)?;
    // An inheriting list keeps its own entries and takes the inherited ones of the copy's
    // new folder, which the copy already has.
    let combined = match wanted.dacl {
        Some(dacl) if !wanted.protected => {
            let current = security(file, path)?;
            let now = parts(&current, path)?;
            let mut entries =
                aces(dacl, false).ok_or_else(|| invalid(path, "invalid access list"))?;
            if let Some(inherited) = now.dacl {
                entries.extend(
                    aces(inherited, true).ok_or_else(|| invalid(path, "invalid access list"))?,
                );
            }
            // SAFETY: the source ACL is valid within its storage.
            let revision = unsafe { (*dacl).AclRevision };
            Some(
                acl(revision, &entries)
                    .ok_or_else(|| unsupported(path, "The access list is too large."))?,
            )
        }
        _ => None,
    };
    let dacl = combined
        .as_ref()
        .map_or(wanted.dacl.unwrap_or(ptr::null_mut()), |storage| {
            storage.as_ptr().cast_mut().cast()
        });
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let pointer: PSECURITY_DESCRIPTOR = (&mut descriptor as *mut SECURITY_DESCRIPTOR).cast();
    let control = if wanted.protected {
        SE_DACL_PROTECTED
    } else {
        SE_DACL_AUTO_INHERITED
    };
    let set = |information: u32| -> bool {
        // SAFETY: an absolute descriptor whose SIDs and ACLs borrow from storages that
        // live through this call; the handle has the rights `information` needs.
        unsafe {
            InitializeSecurityDescriptor(pointer, 1) != 0
                && SetSecurityDescriptorOwner(pointer, wanted.owner, 0) != 0
                && SetSecurityDescriptorGroup(pointer, wanted.group, 0) != 0
                && SetSecurityDescriptorDacl(pointer, i32::from(wanted.dacl.is_some()), dacl, 0)
                    != 0
                && SetSecurityDescriptorControl(
                    pointer,
                    SE_DACL_PROTECTED | SE_DACL_AUTO_INHERITED,
                    control,
                ) != 0
                && SetKernelObjectSecurity(file.as_raw_handle(), information, pointer) != 0
        }
    };
    let full = if owner {
        SECURITY
    } else {
        GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION
    };
    if set(full) {
        return Ok(owner);
    }
    if !set(DACL_SECURITY_INFORMATION) {
        return Err(error(path, io::Error::last_os_error()));
    }
    // The access list is set; the owner and group stay unless they already match.
    let current = security(file, path)?;
    let now = parts(&current, path)?;
    // SAFETY: both SIDs are valid within their live descriptor storages, or null.
    let same = |a: *mut core::ffi::c_void, b: *mut core::ffi::c_void| {
        a.is_null() || (!b.is_null() && unsafe { EqualSid(a, b) } != 0)
    };
    Ok(same(wanted.owner, now.owner) && same(wanted.group, now.group))
}

/// Give `file` (any handle on the copy) `metadata`'s EAs and permissions, through a
/// second handle with the rights they need. A part Windows refuses is an error after the
/// others are set, for the job's warning.
pub(super) fn apply(
    file: &File,
    path: &Path,
    metadata: &TransferExtendedMetadata,
) -> Result<(), FsError> {
    let writable = FILE_WRITE_EA | READ_CONTROL | WRITE_DAC;
    let (writer, owner) = match reopen(file, path, writable | WRITE_OWNER) {
        Ok(writer) => (writer, true),
        Err(_) => (reopen(file, path, writable)?, false),
    };
    let mut refused = None;
    if !metadata.attributes.is_empty() {
        let list = build(&metadata.attributes)
            .ok_or_else(|| unsupported(path, "The extended attributes are too large to copy."))?;
        let mut status = IO_STATUS_BLOCK::default();
        // SAFETY: a live FILE_WRITE_EA handle and a complete EA list of the given length.
        let code = unsafe {
            NtSetEaFile(
                writer.as_raw_handle(),
                &mut status,
                list.as_ptr().cast(),
                list.len() as u32,
            )
        };
        if code < 0 {
            refused = Some(status_error(path, code));
        }
    }
    if let Some(security) = &metadata.security
        && !apply_security(&writer, path, security, owner)?
    {
        refused.get_or_insert_with(|| {
            unsupported(
                path,
                "The owner could not be set; administrator rights are needed to give a copy \
                 another owner.",
            )
        });
    }
    refused.map_or(Ok(()), Err)
}

#[cfg(test)]
#[path = "transfer_extended_tests.rs"]
mod tests;
