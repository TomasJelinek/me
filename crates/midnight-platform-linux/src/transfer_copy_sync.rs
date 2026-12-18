//! One checked writeback barrier for new entries in a verified copy job.
use super::*;
use midnight_core::{TransferCopyBatch, TransferCopyDirectorySync};
use std::sync::atomic::{AtomicBool, Ordering};

struct CopySync {
    file: Arc<File>,
    path: PathBuf,
    dirty: Arc<AtomicBool>,
}

// Only Linux 5.8 and later report filesystem writeback errors through syncfs.
fn reports_writeback_errors(release: &str) -> bool {
    let mut parts = release.split('.');
    let mut next = || parts.next()?.parse::<u32>().ok();
    matches!((next(), next()), (Some(major), Some(minor)) if (major, minor) >= (5, 8))
}

pub(super) fn begin(root: &Directory) -> Option<TransferCopyBatch> {
    if !native_location::local_filesystem(&root.file, &root.path).ok()?
        || !reports_writeback_errors(&std::fs::read_to_string("/proc/sys/kernel/osrelease").ok()?)
    {
        return None;
    }
    // RESOLVE_NO_XDEV keeps every created or merged descendant on this
    // filesystem. Keep the handle from before the first write, never reopen
    // a published name or retain a handle per member.
    let dirty = Arc::new(AtomicBool::new(false));
    let mut directory = root.clone();
    directory.copy_dirty = Some(dirty.clone());
    Some(TransferCopyBatch {
        directory: Arc::new(directory),
        sync: Box::new(CopySync {
            file: root.file.clone(),
            path: root.path.clone(),
            dirty,
        }),
    })
}

impl Directory {
    pub(super) fn defer_copy_sync(&self) -> bool {
        let Some(dirty) = &self.copy_dirty else {
            return false;
        };
        dirty.store(true, Ordering::Relaxed);
        true
    }
}

impl TransferCopyDirectorySync for CopySync {
    fn sync(self: Box<Self>) -> Result<(), FsError> {
        if self.dirty.load(Ordering::Relaxed) {
            #[cfg(test)]
            observe::synced(&self.path);
            rustix::fs::syncfs(&*self.file).map_err(|e| error(&self.path, e.into()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use midnight_core::{TransferCopyPublication, TransferLinkRepresentation};
    use std::{cell::RefCell, fs, rc::Rc};

    #[test]
    fn qualification_requires_kernel_writeback_error_reporting() {
        for release in ["5.7.19", "4.19.123", "unknown", "5"] {
            assert!(!reports_writeback_errors(release));
        }
        for release in ["5.8.0", "5.15.0-generic", "6.1.0"] {
            assert!(reports_writeback_errors(release));
        }
    }

    #[test]
    fn new_and_merged_folders_files_and_links_share_one_final_flush() {
        let temp = crate::test_support::temporary("copy-sync-");
        let parent = temp.path();
        let root = Directory::from_file(File::open(parent).unwrap(), parent.to_owned()).unwrap();
        let Some(batch) = root.begin_copy_batch() else {
            assert!(
                !native_location::local_filesystem(&root.file, parent).unwrap()
                    || !reports_writeback_errors(
                        &fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default()
                    )
            );
            return;
        };
        let observed = Rc::new(RefCell::new(Vec::new()));
        let recorder = observed.clone();
        let cancel = Cancellation::default();
        fs::create_dir(parent.join("existing")).unwrap();
        observe::synced_folders(
            move |path| recorder.borrow_mut().push(path.to_owned()),
            || {
                // An empty batch, including cancellation before the first publication,
                // does not flush unrelated work on this filesystem.
                root.begin_copy_batch().unwrap().sync.sync().unwrap();
                let folder = batch
                    .directory
                    .create_directory(OsStr::new("new"), &cancel)
                    .unwrap();
                let name = OsStr::new("existing");
                let expected = batch.directory.inspect(name, &cancel).unwrap().unwrap();
                let merged = batch
                    .directory
                    .open_merge_directory(name, &expected, &cancel)
                    .unwrap();
                for dir in [&batch.directory, &folder, &merged] {
                    let mut file = dir.stage_file(&cancel).unwrap();
                    file.write_all(b"bytes").unwrap();
                    file.sync(&cancel).unwrap();
                    let result = file
                        .publish_no_replace_deferred(OsStr::new("file"), &cancel)
                        .unwrap();
                    assert!(matches!(
                        result,
                        TransferCopyPublication::Finished(TransferPublication::Published(_))
                    ));
                    file.cleanup().unwrap();
                    let target = TransferLinkRepresentation::linux_symbolic_link(b"file").unwrap();
                    let mut link = dir.stage_link(&target, &cancel).unwrap();
                    link.sync(&cancel).unwrap();
                    link.revalidate_stage(&target, &cancel).unwrap();
                    let published = link
                        .publish_no_replace(OsStr::new("link"), &cancel)
                        .unwrap();
                    assert!(matches!(published, TransferPublication::Published(_)));
                    link.cleanup().unwrap();
                }
                assert!(observed.borrow().is_empty());
                batch.sync.sync().unwrap();
                assert_eq!(observed.borrow().as_slice(), [parent]);
                // Reusing the original directory outside the batch still syncs immediately.
                let mut stage = root.stage_file(&cancel).unwrap();
                stage.sync(&cancel).unwrap();
                let published = stage
                    .publish_no_replace(OsStr::new("other"), &cancel)
                    .unwrap();
                assert!(matches!(published, TransferPublication::Published(_)));
                assert_eq!(observed.borrow().as_slice(), [parent, parent]);
            },
        );
    }
}
