//! Extended attributes and the owner (`TransferExtras::extended_metadata`): read from the
//! source's retained descriptor, an `O_PATH` one too (through its `/proc/self/fd` name),
//! and set on the copy through its own descriptor before its times and mode.
//!
//! Which attributes a copy leaves behind without the switch, and so asks about first:
//! `user.*` and `trusted.*`. POSIX ACLs (`system.posix_acl_*`) are permissions, which a
//! copy has never carried without the switch; `security.*` (an SELinux label, file
//! capabilities, integrity hashes) belongs to the destination's own system, and is never
//! copied.
use super::*;
use midnight_core::TransferExtendedMetadata;
use rustix::{
    fs::{XattrFlags, fchown, fsetxattr, getxattr, getxattr_query, listxattr, listxattr_query},
    io::Errno,
    process::{Gid, Uid},
};
use std::{
    os::fd::AsRawFd,
    sync::atomic::{AtomicBool, Ordering},
};

// Metadata resource limits only, as `preservation`'s.
const MAX_ATTRIBUTE_BYTES: usize = 64 * 1024;
const MAX_METADATA_BYTES: usize = 8 * 1024 * 1024;

fn is_system(name: &[u8]) -> bool {
    name.starts_with(b"security.")
}

/// An attribute a copy without the switch would lose, and so asks about.
fn is_data(name: &[u8]) -> bool {
    name.starts_with(b"user.") || name.starts_with(b"trusted.")
}

/// Where a download came from (freedesktop.org's `user.xdg.origin.*` and
/// `user.xdg.referrer.*`), as Windows' `Zone.Identifier` stream: left behind unasked.
fn is_discardable(name: &[u8]) -> bool {
    name.starts_with(b"user.xdg.origin.") || name.starts_with(b"user.xdg.referrer.")
}

fn shown(name: &[u8]) -> String {
    format!("extended attribute \"{}\"", name.escape_ascii())
}

fn descriptor(file: &File) -> String {
    format!("/proc/self/fd/{}", file.as_raw_fd())
}

/// The attribute names of the object `file` refers to; none where its filesystem keeps
/// none.
fn names(file: &File, path: &Path) -> Result<Vec<Vec<u8>>, FsError> {
    let proc = descriptor(file);
    let count = match listxattr_query(proc.as_str()) {
        Ok(count) => count,
        Err(Errno::NOTSUP) => return Ok(Vec::new()),
        Err(failure) => return Err(error(path, failure.into())),
    };
    if count == 0 {
        return Ok(Vec::new());
    }
    if count > MAX_ATTRIBUTE_BYTES {
        return Err(unsupported(
            path,
            "Its extended attribute names exceed the metadata budget.",
        ));
    }
    let mut list = vec![0_u8; count];
    let read = listxattr(proc.as_str(), list.as_mut_slice()).map_err(|e| error(path, e.into()))?;
    list.truncate(read);
    Ok(list
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(<[u8]>::to_vec)
        .collect())
}

/// What a copy of the regular file `file` without extended metadata leaves behind: the
/// attributes it asks about, and those it drops unasked (`TransferUncarried`).
pub(super) fn uncarried(file: &File, path: &Path) -> (Vec<String>, Vec<String>) {
    // A list that cannot be read names nothing; the removal check reads it again.
    let names = names(file, path).unwrap_or_default();
    let (dropped, asked): (Vec<_>, Vec<_>) = names
        .iter()
        .filter(|name| is_data(name))
        .partition(|name| is_discardable(name));
    (
        asked.into_iter().map(|name| shown(name)).collect(),
        dropped.into_iter().map(|name| shown(name)).collect(),
    )
}

/// The attributes, POSIX ACLs included, and the owner and group of the object `file`
/// refers to, without `security.*`.
pub(super) fn read(file: &File, path: &Path) -> Result<TransferExtendedMetadata, FsError> {
    let proc = descriptor(file);
    let mut total = 0_usize;
    let mut attributes = Vec::new();
    for name in names(file, path)?
        .into_iter()
        .filter(|name| !is_system(name))
    {
        let native = OsStr::from_bytes(&name);
        let count = match getxattr_query(proc.as_str(), native) {
            Ok(count) => count,
            // Removed since the list was read.
            Err(Errno::NODATA) => continue,
            Err(failure) => return Err(error(path, failure.into())),
        };
        total = total.saturating_add(name.len()).saturating_add(count);
        if count > MAX_ATTRIBUTE_BYTES || total > MAX_METADATA_BYTES {
            return Err(unsupported(
                path,
                "Its extended attributes exceed the metadata budget.",
            ));
        }
        let mut value = vec![0_u8; count];
        let read = getxattr(proc.as_str(), native, value.as_mut_slice())
            .map_err(|e| error(path, e.into()))?;
        value.truncate(read);
        attributes.push((name, value));
    }
    let metadata = file.metadata().map_err(|e| error(path, e))?;
    Ok(TransferExtendedMetadata {
        attributes,
        security: None,
        owner: Some((metadata.uid(), metadata.gid())),
    })
}

/// Set `metadata`'s attributes, then its owner and group, on the copy `file` (before its
/// mode: a changed owner clears set-user-ID and set-group-ID bits). Everything that can
/// be set is; the first refusal is returned. Without root only the group can change, to
/// one of this user's groups, so a copy of another user's file keeps this user as owner.
pub(super) fn apply(
    file: &File,
    path: &Path,
    metadata: &TransferExtendedMetadata,
) -> Result<(), FsError> {
    let mut first = None;
    for (name, value) in &metadata.attributes {
        if let Err(failure) = fsetxattr(file, OsStr::from_bytes(name), value, XattrFlags::empty()) {
            first.get_or_insert_with(|| {
                unsupported(
                    path,
                    &format!(
                        "The {} could not be set: {}.",
                        shown(name),
                        io::Error::from(failure)
                    ),
                )
            });
        }
    }
    if let Some((uid, gid)) = metadata.owner {
        let current = file.metadata().map_err(|e| error(path, e))?;
        if (current.uid(), current.gid()) != (uid, gid)
            && fchown(file, Some(Uid::from_raw(uid)), Some(Gid::from_raw(gid))).is_err()
        {
            if current.gid() != gid {
                let _ = fchown(file, None, Some(Gid::from_raw(gid)));
            }
            let now = file.metadata().map_err(|e| error(path, e))?;
            let refused = if now.uid() != uid {
                Some("The owner could not be set: only root can give a copy another owner.")
            } else if now.gid() != gid {
                Some("The group could not be set: this user is not a member of it.")
            } else {
                None
            };
            if let Some(refused) = refused {
                first.get_or_insert_with(|| unsupported(path, refused));
            }
        }
    }
    first.map_or(Ok(()), Err)
}

/// Whether a Move's source may lose what its copy did not carry: set once the job asked
/// (`TransferSource::uncarried`) and nothing was left to ask about, the copy carried it
/// (`extended_metadata`), or the user accepted leaving it behind. Shared by a Move's
/// source and its capture.
#[derive(Default)]
pub(super) struct Settled(AtomicBool);

impl Settled {
    pub(super) fn settle(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Refuse to remove `file` while it has attributes the job never settled: a caller
    /// that did not ask keeps the source.
    pub(super) fn check(&self, file: &File, path: &Path) -> Result<(), FsError> {
        if self.0.load(Ordering::Acquire) {
            return Ok(());
        }
        let names = names(file, path)?;
        if names
            .iter()
            .any(|name| is_data(name) && !is_discardable(name))
        {
            return Err(unsupported(
                path,
                "The source has extended attributes that were not copied; it stays where it \
                 is. Choose Copy, or copy extended attributes and permissions",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "transfer_extended_tests.rs"]
mod tests;
