//! Pin every ancestor without delete sharing; final opens never traverse reparse points.
use super::{Record, valid_name};
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Component, Path, PathBuf},
    ptr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use windows_sys::{
    Wdk::Storage::FileSystem::{
        FILE_RENAME_INFORMATION, FileRenameInformation, NtSetInformationFile,
    },
    Win32::{
        Foundation::{LocalFree, RtlNtStatusToDosError},
        Security::{Authorization::*, *},
        Storage::FileSystem::*,
        System::{
            IO::IO_STATUS_BLOCK,
            SystemServices::ACCESS_ALLOWED_ACE_TYPE,
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    },
};

static TEMPORARIES: AtomicU64 = AtomicU64::new(1);

pub(crate) struct Root {
    path: PathBuf,
    _pins: Vec<File>,
    /// Owner of the folders this root and its buckets create.
    user: Arc<User>,
}
pub(super) struct Temporary {
    pub file: File,
    published: bool,
}
impl Drop for Temporary {
    fn drop(&mut self) {
        if !self.published {
            let _ = delete(&self.file);
        }
    }
}

fn no_reparse(file: &File, directory: bool) -> io::Result<()> {
    let metadata = file.metadata()?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || (directory && !metadata.is_dir())
        || (!directory && !metadata.is_file())
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Cache path is not an ordinary file/directory",
        ));
    }
    Ok(())
}

/// Memory the security API allocated with `LocalAlloc` (a security descriptor, an ACL, a SID
/// string), freed once.
pub(crate) struct Descriptor(pub(crate) *mut std::ffi::c_void);
impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: the security API allocated this for this owner alone and it is freed
        // once; a null pointer is accepted by `LocalFree`.
        unsafe {
            LocalFree(self.0);
        }
    }
}

/// This process's user, kept as the `TOKEN_USER` its token reports. Private folders are
/// owned by and granted to this user by name rather than through Owner Rights: an elevated
/// run's default owner may be the Administrators group, and a folder it made for Owner
/// Rights alone would then refuse the same user's later unelevated runs, as would every
/// file inside that inherited the grant.
struct User(Vec<u64>);

impl User {
    fn current() -> io::Result<Self> {
        let mut token = ptr::null_mut();
        // SAFETY: a read-only query of this process's token; the handle is owned below.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the token handle just opened, owned by nothing else.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        // TOKEN_USER is a SID_AND_ATTRIBUTES and a SID of at most 68 bytes.
        let mut user = vec![0u64; 32];
        let mut needed = 0;
        // SAFETY: a live token handle and a writable, 8-byte aligned buffer of this size.
        if unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                user.as_mut_ptr().cast(),
                (user.len() * size_of::<u64>()) as u32,
                &mut needed,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(user))
    }

    fn sid(&self) -> PSID {
        // SAFETY: GetTokenInformation initialized the aligned TOKEN_USER and the SID it
        // points to inside the same retained buffer.
        unsafe { (*self.0.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }

    /// The SID in SDDL form ("S-1-5-21-…").
    fn sddl(&self) -> io::Result<String> {
        let mut raw = ptr::null_mut();
        // SAFETY: the retained user SID; Win32 allocates a terminated SID string.
        if unsafe { ConvertSidToStringSidW(self.sid(), &mut raw) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let _string = Descriptor(raw.cast());
        let mut length = 0;
        // SAFETY: every unit read lies at or before the terminator Win32 wrote; a SID string
        // is far shorter than the bound.
        while length < 256 && unsafe { *raw.add(length) } != 0 {
            length += 1;
        }
        if length == 256 {
            return Err(io::Error::other("Oversized user SID string"));
        }
        // SAFETY: `length` initialized units precede the terminator found above.
        String::from_utf16(unsafe { std::slice::from_raw_parts(raw, length) })
            .map_err(|_| io::Error::other("Invalid user SID string"))
    }
}

fn private_directory(path: &Path, user: &User) -> io::Result<()> {
    let user = user.sddl()?;
    let sddl: Vec<u16> = format!("O:{user}D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut raw = ptr::null_mut();
    // SAFETY: fixed SDDL and exact native outputs; descriptor retained through CreateDirectory.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut raw,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let descriptor = Descriptor(raw);
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    let mut path = verbatim(path);
    path.push(0);
    // SAFETY: terminated absolute native path; protected ACL exposes no user content before creation.
    if unsafe { CreateDirectoryW(path.as_ptr(), &attributes) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The extended-length UTF-16 form of an absolute path, without a terminator.
pub(crate) fn verbatim(path: &Path) -> Vec<u16> {
    let raw: Vec<u16> = path.as_os_str().encode_wide().collect();
    if raw.starts_with(&[92, 92, 63, 92]) {
        raw
    } else if raw.starts_with(&[92, 92]) {
        "\\\\?\\UNC\\"
            .encode_utf16()
            .chain(raw.into_iter().skip(2))
            .collect()
    } else {
        "\\\\?\\".encode_utf16().chain(raw).collect()
    }
}

fn check_private(file: &File, user: &User) -> io::Result<()> {
    let mut acl = ptr::null_mut();
    let mut raw = ptr::null_mut();
    // SAFETY: live pinned directory; returned descriptor owns its ACL until freed below.
    let result = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut acl,
            ptr::null_mut(),
            &mut raw,
        )
    };
    if result != 0 {
        return Err(io::Error::from_raw_os_error(result as i32));
    }
    let _descriptor = Descriptor(raw);
    if acl.is_null() {
        return Err(io::Error::other("Cache needs a private DACL"));
    }
    // SAFETY (this loop): `acl` is the non-null DACL inside the security descriptor that
    // `_descriptor` keeps allocated until the function returns. `GetAce` hands out pointers
    // into it for indexes below `AceCount` only; every ACE starts with an `ACE_HEADER`, and
    // an `ACCESS_ALLOWED_ACE` is read only after its type and size were checked.
    for index in 0..unsafe { (*acl).AceCount } {
        let mut ace = ptr::null_mut();
        if unsafe { GetAce(acl, index as u32, &mut ace) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let header = unsafe { &*ace.cast::<ACE_HEADER>() };
        // Inherit-only entries are checked too: the cache's files are created with the
        // folder's inheritable entries, so one for Everyone would make them public.
        if u32::from(header.AceType) != ACCESS_ALLOWED_ACE_TYPE
            || usize::from(header.AceSize) < size_of::<ACCESS_ALLOWED_ACE>()
        {
            return Err(io::Error::other("Unsupported cache ACL"));
        }
        let allowed = unsafe { &*ace.cast::<ACCESS_ALLOWED_ACE>() };
        let sid = ptr::addr_of!(allowed.SidStart).cast_mut().cast();
        // Only this user, owner rights (folders made before the user was named) and SYSTEM
        // have access. Existing nonprivate directories are refused.
        if unsafe {
            EqualSid(sid, user.sid()) == 0
                && IsWellKnownSid(sid, WinCreatorOwnerRightsSid) == 0
                && IsWellKnownSid(sid, WinLocalSystemSid) == 0
        } {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Cache directory is not private",
            ));
        }
    }
    Ok(())
}

impl Root {
    /// Valid only while this root keeps every ancestor pinned against replacement.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
    /// The pinned root directory itself, for queries of its own metadata.
    pub(crate) fn directory(&self) -> io::Result<&File> {
        self._pins
            .last()
            .ok_or_else(|| io::Error::other("Cache root is empty"))
    }
    pub fn open(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::Error::other("Cache root must be absolute"));
        }
        let user = Arc::new(User::current()?);
        let mut current = PathBuf::new();
        let mut pins = Vec::new();
        for component in path.components() {
            match component {
                Component::Prefix(_) => {
                    current.push(component.as_os_str());
                    continue;
                }
                Component::RootDir | Component::Normal(_) => current.push(component.as_os_str()),
                _ => {
                    return Err(io::Error::other(
                        "Cache root must not contain traversal components",
                    ));
                }
            }
            let open = || {
                OpenOptions::new()
                    .access_mode(FILE_READ_ATTRIBUTES | READ_CONTROL | FILE_TRAVERSE)
                    .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                    .open(&current)
            };
            let file = match open() {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    match private_directory(&current, &user) {
                        Ok(()) => {}
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(error) => return Err(error),
                    }
                    // Another writer may have created this component. Reopen it
                    // without following reparse points; pin and validate below.
                    open()?
                }
                Err(error) => return Err(error),
            };
            no_reparse(&file, true)?;
            pins.push(file);
        }
        check_private(
            pins.last()
                .ok_or_else(|| io::Error::other("Cache root is empty"))?,
            &user,
        )?;
        Ok(Self {
            // The component walk preserves native UTF-16 while normalizing separators.
            // Reuse exactly the pinned lexical path when constructing child paths;
            // a verbatim Windows path cannot contain ordinary forward separators.
            path: current,
            _pins: pins,
            user,
        })
    }
    pub fn read(&self, name: &str) -> io::Result<File> {
        let file = OpenOptions::new()
            .access_mode(FILE_GENERIC_READ | FILE_WRITE_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.path.join(name))?;
        no_reparse(&file, false)?;
        Ok(file)
    }
    pub fn bucket(&self, name: &str, create: bool) -> io::Result<Option<Self>> {
        // The parent pins every ancestor without delete sharing. The validated
        // basename cannot traverse a path; the final open pins and checks the bucket.
        let path = self.path.join(name);
        let open = || {
            OpenOptions::new()
                .access_mode(FILE_READ_ATTRIBUTES | READ_CONTROL | FILE_TRAVERSE)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&path)
        };
        let directory = match open() {
            Ok(directory) => directory,
            Err(error) if error.kind() == io::ErrorKind::NotFound && create => {
                match private_directory(&path, &self.user) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error),
                }
                open()?
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        no_reparse(&directory, true)?;
        check_private(&directory, &self.user)?;
        let mut pins = self
            ._pins
            .iter()
            .map(File::try_clone)
            .collect::<io::Result<Vec<_>>>()?;
        pins.push(directory);
        Ok(Some(Self {
            path,
            _pins: pins,
            user: self.user.clone(),
        }))
    }
    pub fn lock_file(&self) -> io::Result<(File, bool)> {
        let open = |create| {
            OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(create)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(self.path.join("store.lock"))
        };
        let (file, created) = match open(true) {
            Ok(file) => (file, true),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (open(false)?, false),
            Err(error) => return Err(error),
        };
        no_reparse(&file, false)?;
        Ok((file, created))
    }
    pub(super) fn temporary(&self) -> io::Result<Temporary> {
        for _ in 0..16 {
            let name = format!(
                "owned-{}-{}.tmp",
                std::process::id(),
                TEMPORARIES.fetch_add(1, Ordering::Relaxed)
            );
            match OpenOptions::new()
                .write(true)
                .access_mode(FILE_GENERIC_WRITE | DELETE)
                .share_mode(FILE_SHARE_READ)
                .create_new(true)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(self.path.join(name))
            {
                Ok(file) => {
                    return Ok(Temporary {
                        file,
                        published: false,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::other("Cache temporary names exhausted"))
    }
    pub(super) fn publish(&self, mut temporary: Temporary, name: &str) -> io::Result<()> {
        match self.read(name) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let name: Vec<u16> = name.encode_utf16().collect();
        let bytes = size_of::<FILE_RENAME_INFORMATION>() + name.len() * 2;
        let mut buffer = vec![0u64; bytes.div_ceil(8)];
        let information = buffer.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
        let mut status = IO_STATUS_BLOCK::default();
        // SAFETY: exclusive owned source handle, aligned counted UTF-16 basename. Null root means
        // rename inside the source's pinned parent; replacement never traverses a target reparse point.
        let result = unsafe {
            (*information).Anonymous.ReplaceIfExists = true;
            (*information).FileNameLength = (name.len() * 2) as u32;
            ptr::copy_nonoverlapping(
                name.as_ptr(),
                (*information).FileName.as_mut_ptr(),
                name.len(),
            );
            NtSetInformationFile(
                temporary.file.as_raw_handle(),
                &mut status,
                information.cast(),
                bytes as u32,
                FileRenameInformation,
            )
        };
        if result < 0 {
            return Err(io::Error::from_raw_os_error(
                // SAFETY: a pure conversion of a status value; no memory is involved.
                unsafe { RtlNtStatusToDosError(result) } as i32,
            ));
        }
        temporary.published = true;
        Ok(())
    }
    pub fn records(&self) -> io::Result<Vec<Record>> {
        let mut records = Vec::new();
        for (index, item) in fs::read_dir(&self.path)?.enumerate() {
            if index >= 100_000 {
                return Err(io::Error::other("Cache directory entry limit exceeded"));
            }
            let item = item?;
            let Some(name) = item
                .file_name()
                .to_str()
                .map(str::to_owned)
                .filter(|name| valid_name(name))
            else {
                continue;
            };
            let Ok(file) = self.read(&name) else {
                continue;
            };
            let metadata = file.metadata()?;
            records.push(Record {
                name,
                bytes: metadata.len(),
                modified: metadata.modified()?,
            });
        }
        Ok(records)
    }
    pub fn remove(&self, name: &str) -> io::Result<()> {
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES | DELETE)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.path.join(name))?;
        no_reparse(&file, false)?;
        delete(&file)
    }
}

fn delete(file: &File) -> io::Result<()> {
    let information = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: ownership refers to the opened object, never a possibly substituted temporary pathname.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&information as *const FILE_DISPOSITION_INFO).cast(),
            size_of_val(&information) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
#[path = "store_windows_tests.rs"]
mod tests;
