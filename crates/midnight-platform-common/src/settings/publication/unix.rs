//! Linux: a rename survives a crash only once its folder is flushed too. Flushing the
//! file flushes its contents, not the name that points at them.
use rustix::fs::{Mode, OFlags, open};
use std::{fs::File, io, path::Path};

/// Flushes the entries of `folder`. A file system that cannot flush a folder (`EINVAL`)
/// is no failure: it has nothing to wait for. Nor is a folder this account may write but
/// not read (`EACCES`), which cannot be opened to flush: saves there worked before
/// folders were flushed, and the rename stands.
pub(super) fn sync_folder(folder: &Path) -> io::Result<()> {
    #[cfg(test)]
    record(folder);
    let descriptor = match open(
        folder,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(descriptor) => descriptor,
        Err(rustix::io::Errno::ACCESS) => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    match File::from(descriptor).sync_all() {
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => Ok(()),
        result => result,
    }
}

#[cfg(test)]
type Synced = Vec<(std::path::PathBuf, Vec<std::ffi::OsString>)>;

#[cfg(test)]
thread_local! {
    /// Each folder flushed on this thread, with the names it held then.
    pub(super) static SYNCED: std::cell::RefCell<Synced> = const {
        std::cell::RefCell::new(Vec::new())
    };
}

#[cfg(test)]
fn record(folder: &Path) {
    let mut names: Vec<_> = std::fs::read_dir(folder)
        .map(|entries| {
            entries
                .filter_map(|entry| Some(entry.ok()?.file_name()))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    SYNCED.with(|synced| synced.borrow_mut().push((folder.to_owned(), names)));
}
