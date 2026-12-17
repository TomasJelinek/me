//! Display kind only: keep the original link path and no-follow metadata.
use midnight_core::{Cancellation, Entry, EntryKind};
use rustix::fs::{AtFlags, CWD, FileType, StatxFlags, statx};
use std::path::Path;

pub(super) fn classify(entry: &mut Entry, cancel: &Cancellation) {
    if entry.kind != EntryKind::Symlink || cancel.is_cancelled() {
        return;
    }
    let directory = target_is_directory(&entry.path);
    if !cancel.is_cancelled() && directory {
        entry.kind = EntryKind::DirectoryLink;
    }
}

/// Whether the link at `path` points to a folder. Only the target's type is read: nothing
/// is opened, a target that is an automount point is not mounted, and network
/// filesystems answer from cached attributes. Intermediate automounts and unresponsive
/// servers along the link's path can still delay the lookup. A broken or inaccessible
/// target is not a folder.
pub(crate) fn target_is_directory(path: &Path) -> bool {
    let target = statx(
        CWD,
        path,
        AtFlags::NO_AUTOMOUNT | AtFlags::STATX_DONT_SYNC,
        StatxFlags::TYPE,
    );
    target.is_ok_and(|stat| {
        StatxFlags::from_bits_retain(stat.stx_mask).contains(StatxFlags::TYPE)
            && FileType::from_raw_mode(u32::from(stat.stx_mode)) == FileType::Directory
    })
}
