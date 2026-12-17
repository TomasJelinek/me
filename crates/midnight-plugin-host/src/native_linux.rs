//! Linux native boundary: byte paths, no-follow regular files, absolute RTLD_LOCAL modules.
use crate::{Error, api::abi};
use std::{
    ffi::CString,
    fs::File,
    io,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::Path,
};
#[path = "native_linux_files.rs"]
mod files;
pub(crate) use files::open_read;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub length: u64,
    device: u64,
    inode: u64,
    mtime: i64,
    mtime_ns: i64,
    ctime: i64,
    ctime_ns: i64,
}
impl Snapshot {
    /// Whether `current` is still this captured revision under `policy`. Accepting a
    /// change-time-only drift still requires the same device, inode, length and mtime.
    pub(crate) fn matches(&self, current: &Self, policy: crate::RevisionPolicy) -> bool {
        match policy {
            crate::RevisionPolicy::Exact => self == current,
            crate::RevisionPolicy::AcceptChangeTimeOnly => {
                self.device == current.device
                    && self.inode == current.inode
                    && self.length == current.length
                    && self.mtime == current.mtime
                    && self.mtime_ns == current.mtime_ns
            }
        }
    }
    pub(crate) fn version_bytes(&self) -> Vec<u8> {
        let mut bytes = b"linux-file-v1".to_vec();
        for value in [self.device, self.inode, self.length] {
            bytes.extend(value.to_le_bytes());
        }
        for value in [self.mtime, self.mtime_ns, self.ctime, self.ctime_ns] {
            bytes.extend(value.to_le_bytes());
        }
        bytes
    }
}
pub(crate) fn snapshot(file: &File) -> io::Result<Snapshot> {
    let m = file.metadata()?;
    Ok(Snapshot {
        length: m.len(),
        device: m.dev(),
        inode: m.ino(),
        mtime: m.mtime(),
        mtime_ns: m.mtime_nsec(),
        ctime: m.ctime(),
        ctime_ns: m.ctime_nsec(),
    })
}
pub(crate) struct Library(*mut std::ffi::c_void, std::path::PathBuf);
// SAFETY: dlopen handles are backend-thread independent; Arc lifetime pins their code.
unsafe impl Send for Library {}
unsafe impl Sync for Library {}
impl Library {
    pub(crate) fn symbol(
        &self,
        name: &std::ffi::CStr,
    ) -> Result<std::ptr::NonNull<std::ffi::c_void>, Error> {
        // SAFETY: retained module and borrowed NUL-terminated symbol name.
        std::ptr::NonNull::new(unsafe { libc::dlsym(self.0, name.as_ptr()) })
            .ok_or_else(|| Error(format!("Missing plugin export {}", name.to_string_lossy())))
    }
    pub(crate) fn owns_address(&self, address: *const std::ffi::c_void) -> bool {
        // SAFETY: Dl_info contains nullable pointers; dladdr only inspects the
        // supplied address and writes the exact output object.
        let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
        if unsafe { libc::dladdr(address, &mut info) } == 0 || info.dli_fname.is_null() {
            return false;
        }
        // SAFETY: successful dladdr owns this immutable NUL-terminated module name
        // while our loader reference remains alive.
        let bytes = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }.to_bytes();
        let path = Path::new(std::ffi::OsStr::from_bytes(bytes));
        path.canonicalize().is_ok_and(|path| path == self.1)
    }
    pub(crate) fn open(path: &Path) -> Result<Self, Error> {
        let native_path = path.to_path_buf();
        let path = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| Error("NUL in library path".into()))?;
        // SAFETY: validated absolute terminated native path; no global symbol export.
        let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() {
            return Err(Error("dlopen failed for viewer library".into()));
        }
        Ok(Self(handle, native_path))
    }
    pub(crate) fn entry(&self) -> Result<abi::Entry, Error> {
        // SAFETY: live module; fixed export is required to implement the public C signature.
        let pointer = unsafe { libc::dlsym(self.0, c"midnight_plugin_entry_v1".as_ptr()) };
        if pointer.is_null() {
            return Err(Error("Missing midnight_plugin_entry_v1 export".into()));
        }
        // SAFETY: a non-null code address of the exported entry, whose C signature the ABI
        // fixes; data and function pointers have the same size and representation on the
        // supported Linux targets.
        Ok(unsafe { std::mem::transmute::<*mut std::ffi::c_void, abi::Entry>(pointer) })
    }
}
impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: unique owned loader reference; instance/jobs/buffers already quiescent.
        unsafe {
            libc::dlclose(self.0);
        }
    }
}

#[cfg(test)]
mod revision_policy_tests {
    use super::Snapshot;
    use crate::RevisionPolicy::{AcceptChangeTimeOnly, Exact};

    fn snapshot(fields: [i64; 7]) -> Snapshot {
        let [length, device, inode, mtime, mtime_ns, ctime, ctime_ns] = fields;
        Snapshot {
            length: length as u64,
            device: device as u64,
            inode: inode as u64,
            mtime,
            mtime_ns,
            ctime,
            ctime_ns,
        }
    }

    #[test]
    fn only_a_moved_ctime_is_accepted_and_only_when_asked() {
        let fields = [3, 7, 9, 11, 12, 13, 14];
        let captured = snapshot(fields);
        for policy in [Exact, AcceptChangeTimeOnly] {
            assert!(captured.matches(&snapshot(fields), policy));
        }
        for ctime in [5, 6] {
            let mut drifted = fields;
            drifted[ctime] += 1;
            assert!(!captured.matches(&snapshot(drifted), Exact));
            assert!(captured.matches(&snapshot(drifted), AcceptChangeTimeOnly));
        }
        // Length, device, inode and mtime (seconds or nanoseconds) each still count,
        // with or without a moved ctime.
        for field in 0..5 {
            for ctime_moved in [false, true] {
                let mut current = fields;
                current[field] += 1;
                if ctime_moved {
                    current[6] += 1;
                }
                for policy in [Exact, AcceptChangeTimeOnly] {
                    assert!(!captured.matches(&snapshot(current), policy), "{field}");
                }
            }
        }
    }
}
