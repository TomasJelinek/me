//! The helper's folder access on Linux. A requested folder is opened as a directory,
//! following symbolic links as a navigation would; its location is the path and mount that
//! the kernel reports for that open descriptor; and it is listed through the same
//! descriptor, so nothing can exchange the folder between the containment check and the
//! listing.
use crate::{
    helper::Entries,
    protocol::{self, WireEntry},
};
use midnight_core::Cancellation;
use std::{
    ffi::CString,
    fs::{self, DirEntry},
    io::{self, Read},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

/// Longest `/proc` text read for a descriptor.
const MAX_PROC_TEXT: u64 = 64 * 1024;

/// A folder opened for listing.
pub(crate) struct Directory(OwnedFd);

/// Where an opened folder is: the mount it is on and its path there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Location {
    pub(super) mount: u64,
    pub(super) path: PathBuf,
}

impl Location {
    /// Whether `other` is this folder or below it on the same mount: a filesystem mounted
    /// on a folder inside it is not.
    pub(crate) fn contains(&self, other: &Self) -> bool {
        self.mount == other.mount && other.path.starts_with(&self.path)
    }

    /// The folder's path, as the kernel reports it for the open folder.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

/// Open the folder at `path` for listing; anything but a directory is refused without being
/// opened (a FIFO or device is never opened).
pub(crate) fn open_directory(path: &Path) -> io::Result<Directory> {
    let name = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| protocol::invalid("NUL in native path"))?;
    // SAFETY: a terminated path; ownership is taken only after success.
    let raw = unsafe {
        libc::open(
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOCTTY,
        )
    };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: open returned a new owned descriptor.
    Ok(Directory(unsafe { OwnedFd::from_raw_fd(raw) }))
}

fn proc_text(path: &str) -> io::Result<Vec<u8>> {
    let mut text = Vec::new();
    fs::File::open(path)?
        .take(MAX_PROC_TEXT + 1)
        .read_to_end(&mut text)?;
    if text.len() as u64 > MAX_PROC_TEXT {
        return Err(protocol::invalid("Oversized descriptor information"));
    }
    Ok(text)
}

/// The mount identifier in a descriptor's `/proc/self/fdinfo` text.
fn parse_mount(text: &[u8]) -> io::Result<u64> {
    text.split(|byte| *byte == b'\n')
        .find_map(|line| line.strip_prefix(b"mnt_id:"))
        .and_then(|value| std::str::from_utf8(value).ok())
        .and_then(|value| value.trim().parse().ok())
        .ok_or_else(|| protocol::invalid("Missing folder mount"))
}

/// The identifier of the mount through which `descriptor` was opened. A bind mount of a
/// folder has its own, though its device is that of the folder it shows.
pub(super) fn mount_id(descriptor: std::os::fd::BorrowedFd<'_>) -> io::Result<u64> {
    parse_mount(&proc_text(&format!(
        "/proc/self/fdinfo/{}",
        descriptor.as_raw_fd()
    ))?)
}

fn fstat(descriptor: std::os::fd::BorrowedFd<'_>) -> io::Result<libc::stat> {
    let mut status = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: an open descriptor and writable output storage, read only after success.
    if unsafe { libc::fstat(descriptor.as_raw_fd(), status.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fstat succeeded and initialized the structure.
    Ok(unsafe { status.assume_init() })
}

/// The POSIX access ACL entry tags that grant a named user or any group access.
const ACL_USER: u16 = 0x02;
const ACL_GROUP: u16 = 0x08;
const ACL_WRITE: u16 = 0x02;

/// Whether the folder's access ACL lets `invoker`, or any group (whose members this helper
/// does not look up), add entries to it. A folder without an ACL grants nothing extra.
fn acl_lets_write(folder: std::os::fd::BorrowedFd<'_>, invoker: u32) -> io::Result<bool> {
    let mut value = [0u8; 4096];
    // SAFETY: an open descriptor, a terminated attribute name and a writable buffer of the
    // length given.
    let length = unsafe {
        libc::fgetxattr(
            folder.as_raw_fd(),
            c"system.posix_acl_access".as_ptr(),
            value.as_mut_ptr().cast(),
            value.len(),
        )
    };
    if length < 0 {
        let error = io::Error::last_os_error();
        return match error.raw_os_error() {
            Some(libc::ENODATA | libc::EOPNOTSUPP) => Ok(false),
            // An ACL too large to inspect is treated as granting write access.
            Some(libc::ERANGE) => Ok(true),
            _ => Err(error),
        };
    }
    Ok(acl_entries_let_write(&value[..length as usize], invoker))
}

/// The decision of [`acl_lets_write`] on the attribute's bytes: a version 2 header, then
/// entries of tag (u16), permissions (u16) and identifier (u32), little-endian. Malformed
/// text grants write access.
pub(crate) fn acl_entries_let_write(value: &[u8], invoker: u32) -> bool {
    let Some((header, entries)) = value.split_first_chunk::<4>() else {
        return true;
    };
    if u32::from_le_bytes(*header) != 2 || entries.len() % 8 != 0 {
        return true;
    }
    entries.as_chunks::<8>().0.iter().any(|entry| {
        let tag = u16::from_le_bytes([entry[0], entry[1]]);
        let permissions = u16::from_le_bytes([entry[2], entry[3]]);
        let id = u32::from_le_bytes([entry[4], entry[5], entry[6], entry[7]]);
        permissions & ACL_WRITE != 0 && (tag == ACL_GROUP || (tag == ACL_USER && id == invoker))
    })
}

/// Why a file must not be read with authorization although the session covers it: the
/// account that asked (`invoker`) could have put it there. Its folder belongs to that
/// account, or the folder's group, other users or an ACL may add entries to it (a file moved
/// or hard-linked in); or the file has other names and another owner than its folder (a
/// hard link made elsewhere). `None` when it may be read.
pub(crate) fn planted_file(
    folder_owner: u32,
    folder_mode: u32,
    folder_acl_writable: bool,
    file_owner: u32,
    file_links: u64,
    invoker: u32,
) -> Option<&'static str> {
    if folder_owner == invoker {
        Some("its folder belongs to you")
    } else if folder_mode & 0o022 != 0 || folder_acl_writable {
        Some("other accounts, possibly yours, may add files to its folder")
    } else if file_links > 1 && file_owner != folder_owner {
        Some("it has other names (hard links) and another owner than its folder")
    } else {
        None
    }
}

/// Open the regular file `name`, a plain name, in the opened `folder` for reading on behalf
/// of the account `invoker`. The name is opened as a path only and without following a link
/// (`O_PATH | O_NOFOLLOW`, which never opens a FIFO or device and reads nothing): a link is
/// refused. A file that `invoker` could have placed there ([`planted_file`]) is refused.
/// Only then is that very descriptor reopened read-only (`O_NOATIME` where permitted, so the
/// read leaves the file's access time alone). Nothing is read.
pub(crate) fn open_file_in(folder: &Directory, name: &[u8], invoker: u32) -> io::Result<OwnedFd> {
    use std::os::fd::AsFd;
    if name.is_empty() || name == b"." || name == b".." || name.contains(&b'/') {
        return Err(protocol::invalid("Not a plain item name"));
    }
    let name = CString::new(name).map_err(|_| protocol::invalid("NUL in an item name"))?;
    let directory = fstat(folder.descriptor())?;
    // SAFETY: an open descriptor and a terminated name; ownership is taken only after success.
    let raw = unsafe {
        libc::openat(
            folder.descriptor().as_raw_fd(),
            name.as_ptr(),
            libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat returned a new owned descriptor.
    let probe = unsafe { OwnedFd::from_raw_fd(raw) };
    let before = fstat(probe.as_fd())?;
    if before.st_mode & libc::S_IFMT != libc::S_IFREG {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Only a regular file, not a link, can be opened with authorization.",
        ));
    }
    if let Some(reason) = planted_file(
        directory.st_uid,
        directory.st_mode,
        acl_lets_write(folder.descriptor(), invoker)?,
        before.st_uid,
        before.st_nlink,
        invoker,
    ) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("This file is not opened with authorization: {reason}."),
        ));
    }
    // The descriptor's /proc link names exactly the examined file, not the name.
    let reopen = CString::new(format!("/proc/self/fd/{}", probe.as_raw_fd()))
        .map_err(|_| protocol::invalid("NUL in descriptor path"))?;
    let flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOCTTY | libc::O_NONBLOCK;
    // SAFETY: a terminated path; ownership is taken only after success.
    let mut raw = unsafe { libc::open(reopen.as_ptr(), flags | libc::O_NOATIME) };
    if raw < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) {
        // Only the owner or root may ask for O_NOATIME; the helper runs as root.
        // SAFETY: as above.
        raw = unsafe { libc::open(reopen.as_ptr(), flags) };
    }
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: open returned a new owned descriptor.
    let file = unsafe { OwnedFd::from_raw_fd(raw) };
    let after = fstat(file.as_fd())?;
    if after.st_mode & libc::S_IFMT != libc::S_IFREG
        || (after.st_dev, after.st_ino) != (before.st_dev, before.st_ino)
    {
        return Err(protocol::invalid("The file changed while it was opened"));
    }
    Ok(file)
}

impl Directory {
    /// The open folder, for changes relative to it (`linux_changes.rs`).
    pub(crate) fn descriptor(&self) -> std::os::fd::BorrowedFd<'_> {
        std::os::fd::AsFd::as_fd(&self.0)
    }

    /// The descriptor's own path, through which the folder is listed.
    fn proc_path(&self) -> String {
        format!("/proc/self/fd/{}", self.0.as_raw_fd())
    }

    /// The folder's location now, wherever links led the open.
    pub(crate) fn location(&self) -> io::Result<Location> {
        let path = fs::read_link(self.proc_path())?;
        if !path.is_absolute() {
            return Err(protocol::invalid("Unexpected folder location"));
        }
        let mount = mount_id(self.descriptor())?;
        Ok(Location { mount, path })
    }
}

/// Unix links record no target type. stat follows the link but never opens the target.
fn is_directory_link(entry: &DirEntry) -> bool {
    fs::metadata(entry.path()).is_ok_and(|value| value.is_dir())
}

/// List the opened folder. Its descriptor's `/proc` path names exactly the opened folder;
/// entries come from enumeration and a no-follow stat relative to it, so no entry is opened.
pub(crate) fn list_directory(
    directory: &Directory,
    cancel: &Cancellation,
) -> io::Result<Vec<WireEntry>> {
    let mut entries = Entries::default();
    for entry in fs::read_dir(directory.proc_path())? {
        if cancel.is_cancelled() {
            return Err(crate::cancelled());
        }
        let entry = entry?;
        let file_type = entry.file_type()?;
        let metadata = entry.metadata().ok();
        let kind = if file_type.is_symlink() {
            if is_directory_link(&entry) { 1 } else { 3 }
        } else if file_type.is_dir() {
            0
        } else if file_type.is_file() {
            2
        } else {
            4
        };
        let modified = metadata
            .as_ref()
            .and_then(|value| value.modified().ok())
            .and_then(|time| match time.duration_since(UNIX_EPOCH) {
                Ok(value) => i64::try_from(value.as_secs())
                    .ok()
                    .map(|seconds| (seconds, value.subsec_nanos())),
                Err(error) => {
                    let value = error.duration();
                    let seconds = i64::try_from(value.as_secs()).ok()?;
                    if value.subsec_nanos() == 0 {
                        Some((-seconds, 0))
                    } else {
                        seconds
                            .checked_add(1)
                            .map(|seconds| (-seconds, 1_000_000_000 - value.subsec_nanos()))
                    }
                }
            });
        entries.push(WireEntry {
            name: entry.file_name().as_bytes().to_vec(),
            kind,
            size: metadata
                .as_ref()
                .filter(|_| kind == 2)
                .map(fs::Metadata::len),
            modified,
            native_attributes: None,
            unix_mode: metadata.as_ref().map(MetadataExt::mode),
        })?;
    }
    Ok(entries.into_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locations_contain_their_own_subtree_on_their_own_mount_only() {
        let location = |mount, path: &str| Location {
            mount,
            path: PathBuf::from(path),
        };
        let root = location(7, "/home/other");
        assert!(root.contains(&root));
        assert!(root.contains(&location(7, "/home/other/x/y")));
        for outside in [
            location(7, "/home"),
            location(7, "/home/other2"),
            location(7, "/home/othe"),
            location(8, "/home/other/mounted"),
        ] {
            assert!(!root.contains(&outside), "{outside:?}");
        }
    }

    #[test]
    fn mount_identifiers_are_read_from_descriptor_information() {
        assert_eq!(
            parse_mount(b"pos:\t0\nflags:\t02100000\nmnt_id:\t31\nino:\t5\n").unwrap(),
            31
        );
        assert!(parse_mount(b"pos:\t0\nflags:\t0\n").is_err());
        assert!(parse_mount(b"mnt_id:\tx\n").is_err());
    }
}
