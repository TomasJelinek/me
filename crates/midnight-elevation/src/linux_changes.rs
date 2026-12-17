//! The changes of a change session on Linux: renaming and deleting an item named by a plain
//! name in a folder that the session opened and checked (`helper::Session::changed_folder`).
//! Every step is relative to an open descriptor and follows no link: a link is renamed or
//! deleted itself, never what it points to. A delete removes a folder's contents depth first
//! through descriptors of the folders it opened without following links, and stops at a
//! mount point, which it neither enters nor removes: a folder of another filesystem, or the
//! root of any other mount, a bind mount of a folder of the same filesystem included.
use super::listing::{Directory, mount_id};
use crate::protocol;
use midnight_core::Cancellation;
use std::{
    ffi::{CStr, CString, OsStr},
    fs, io,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
};

/// The deepest folder that a delete enters; each level holds one descriptor.
const MAX_DEPTH: usize = 512;

/// `name` as a plain item name: not empty, `.` or `..`, and without `/` or NUL.
fn item_name(name: &[u8]) -> io::Result<CString> {
    if name.is_empty() || name == b"." || name == b".." || name.contains(&b'/') {
        return Err(protocol::invalid("Not a plain item name"));
    }
    CString::new(name).map_err(|_| protocol::invalid("NUL in an item name"))
}

fn last_error() -> io::Error {
    io::Error::last_os_error()
}

/// In the opened `folder`, give `from` the name `to`, which must not exist yet.
pub(crate) fn rename_in(folder: &Directory, from: &[u8], to: &[u8]) -> io::Result<()> {
    let (from, to) = (item_name(from)?, item_name(to)?);
    let descriptor = folder.descriptor().as_raw_fd();
    // SAFETY: an open descriptor and two terminated names, valid for the call.
    let renamed = unsafe {
        libc::renameat2(
            descriptor,
            from.as_ptr(),
            descriptor,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if renamed == 0 {
        return Ok(());
    }
    let error = last_error();
    if error.raw_os_error() != Some(libc::EINVAL) {
        return Err(error);
    }
    // A filesystem without RENAME_NOREPLACE (some network and FUSE filesystems): refuse an
    // existing name first. renameat replaces only the name itself, never a link's target.
    if stat_at(folder.descriptor(), &to)?.is_some() {
        return Err(io::Error::from_raw_os_error(libc::EEXIST));
    }
    // SAFETY: as above.
    if unsafe { libc::renameat(descriptor, from.as_ptr(), descriptor, to.as_ptr()) } != 0 {
        return Err(last_error());
    }
    Ok(())
}

/// In the opened `folder`, delete `name` permanently: a folder with everything inside it.
pub(crate) fn delete_in(folder: &Directory, name: &[u8], cancel: &Cancellation) -> io::Result<()> {
    let name = item_name(name)?;
    let mount = Mount::of(folder.descriptor())?;
    remove(folder.descriptor(), &name, mount, 0, cancel)
}

/// The filesystem of an opened folder and the mount it was opened through. A bind mount of
/// a folder of the same filesystem has the same device but a mount of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mount {
    device: u64,
    id: u64,
}

impl Mount {
    fn of(descriptor: BorrowedFd<'_>) -> io::Result<Self> {
        Ok(Self {
            device: fstat(descriptor)?.st_dev,
            id: mount_id(descriptor)?,
        })
    }
}

/// The refusal of the folder `name`, a mount point: it is neither entered nor removed.
fn mount_point(name: &CStr) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "{} is a mount point; it was not deleted.",
            name.to_string_lossy()
        ),
    )
}

/// Whether the delete may enter the folder `name`, opened as `found`: only when it is on
/// the mount of the folder above it, `expected`.
fn enter(name: &CStr, expected: Mount, found: Mount) -> io::Result<()> {
    if found == expected {
        Ok(())
    } else {
        Err(mount_point(name))
    }
}

/// The no-follow status of `name` in `folder`; `None` when nothing has that name.
fn stat_at(folder: BorrowedFd<'_>, name: &CStr) -> io::Result<Option<libc::stat>> {
    let mut status = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: an open descriptor, a terminated name and writable output storage, read only
    // after success.
    if unsafe {
        libc::fstatat(
            folder.as_raw_fd(),
            name.as_ptr(),
            status.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        let error = last_error();
        return if error.kind() == io::ErrorKind::NotFound {
            Ok(None)
        } else {
            Err(error)
        };
    }
    // SAFETY: fstatat succeeded and initialized the structure.
    Ok(Some(unsafe { status.assume_init() }))
}

fn fstat(descriptor: BorrowedFd<'_>) -> io::Result<libc::stat> {
    let mut status = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: an open descriptor and writable output storage, read only after success.
    if unsafe { libc::fstat(descriptor.as_raw_fd(), status.as_mut_ptr()) } != 0 {
        return Err(last_error());
    }
    // SAFETY: fstat succeeded and initialized the structure.
    Ok(unsafe { status.assume_init() })
}

fn is_directory(status: &libc::stat) -> bool {
    status.st_mode & libc::S_IFMT == libc::S_IFDIR
}

/// Remove `name` in `folder`, which is on `mount`.
fn remove(
    folder: BorrowedFd<'_>,
    name: &CStr,
    mount: Mount,
    depth: usize,
    cancel: &Cancellation,
) -> io::Result<()> {
    if cancel.is_cancelled() {
        return Err(crate::cancelled());
    }
    let status =
        stat_at(folder, name)?.ok_or_else(|| io::Error::from_raw_os_error(libc::ENOENT))?;
    if is_directory(&status) {
        // A folder of another filesystem is refused without being opened.
        if status.st_dev != mount.device {
            return Err(mount_point(name));
        }
        if depth >= MAX_DEPTH {
            return Err(io::Error::other(format!(
                "Folders are nested more than {MAX_DEPTH} deep; the deepest were not deleted."
            )));
        }
        let child = open_child_folder(folder, name)?;
        let opened = fstat(child.as_fd())?;
        // The name must still be the folder that was examined, not one put there since.
        if opened.st_dev != status.st_dev || opened.st_ino != status.st_ino {
            return Err(io::Error::other(format!(
                "{} changed while it was being deleted.",
                name.to_string_lossy()
            )));
        }
        // A bind mount shows a folder of the same filesystem, so only the mount that the
        // open went through tells it apart.
        enter(name, mount, Mount::of(child.as_fd())?)?;
        empty(&child, mount, depth + 1, cancel)?;
        // SAFETY: an open descriptor and a terminated name, valid for the call.
        if unsafe { libc::unlinkat(folder.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) } != 0 {
            return Err(last_error());
        }
        return Ok(());
    }
    // SAFETY: as above.
    if unsafe { libc::unlinkat(folder.as_raw_fd(), name.as_ptr(), 0) } != 0 {
        return Err(last_error());
    }
    Ok(())
}

/// Open the folder `name` in `folder` without following a link.
fn open_child_folder(folder: BorrowedFd<'_>, name: &CStr) -> io::Result<OwnedFd> {
    // SAFETY: an open descriptor and a terminated name; ownership is taken only after success.
    let raw = unsafe {
        libc::openat(
            folder.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY
                | libc::O_DIRECTORY
                | libc::O_NOFOLLOW
                | libc::O_CLOEXEC
                | libc::O_NOCTTY,
        )
    };
    if raw < 0 {
        return Err(last_error());
    }
    // SAFETY: openat returned a new owned descriptor.
    Ok(unsafe { OwnedFd::from_raw_fd(raw) })
}

/// Remove everything inside the opened `folder`.
fn empty(folder: &OwnedFd, mount: Mount, depth: usize, cancel: &Cancellation) -> io::Result<()> {
    // The descriptor's /proc path names exactly the opened folder; the names are read
    // completely before any is removed, so removing does not disturb the enumeration.
    let mut names = Vec::new();
    for entry in fs::read_dir(format!("/proc/self/fd/{}", folder.as_raw_fd()))? {
        if cancel.is_cancelled() {
            return Err(crate::cancelled());
        }
        names.push(entry?.file_name());
    }
    for name in names {
        let name = CString::new(OsStr::as_bytes(&name))
            .map_err(|_| protocol::invalid("NUL in an item name"))?;
        remove(folder.as_fd(), &name, mount, depth, cancel)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "linux_changes_tests.rs"]
mod tests;
