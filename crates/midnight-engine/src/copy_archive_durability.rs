//! Confirm archive publications in one folder when the provider has no job-wide sync.
use super::*;

pub(super) struct Pending {
    destination: Arc<dyn TransferDirectory>,
    directory_sync: Box<dyn TransferCopyDirectorySync>,
    files: Vec<Published>,
}

struct Published {
    path: PathBuf,
    size: Option<u64>,
}

impl Job {
    pub(super) fn can_defer_archive_publication(
        &self,
        destination: &Arc<dyn TransferDirectory>,
    ) -> bool {
        self.is_archive_folder_copy()
            && self.archive_publication.as_ref().is_none_or(|pending| {
                Arc::ptr_eq(&pending.destination, destination)
                    && pending.files.len() < archive_lookahead::GROUP_FILES
            })
    }

    pub(super) fn defer_archive_publication(
        &mut self,
        work: &mut EntryWork,
        path: PathBuf,
        directory_sync: Box<dyn TransferCopyDirectorySync>,
    ) {
        let file = Published {
            path,
            size: work.entry.item.metadata.size,
        };
        // A single sync on the same held directory confirms all names after
        // their metadata changes. Each file has already passed its own data sync.
        let pending = self.archive_publication.get_or_insert_with(|| Pending {
            destination: work.destination.clone(),
            directory_sync,
            files: Vec::new(),
        });
        pending.files.push(file);
        let full = pending.files.len() == archive_lookahead::GROUP_FILES;
        self.note_uncarried(work);
        self.preserve_file(work);
        if full {
            self.confirm_archive_publication();
        }
    }

    pub(super) fn is_archive_folder_copy(&self) -> bool {
        self.move_work.is_none()
            && self.metadata.is_none()
            && !self.stack.is_empty()
            && self
                .active_root
                .as_ref()
                .is_some_and(|root| matches!(root.source, CompletedCopySource::Archive(_)))
    }

    pub(super) fn account_published_bytes(&mut self, size: Option<u64>) -> Result<(), FsError> {
        self.work_budget.published(size, self.verification);
        self.progress.completed_bytes = self
            .progress
            .completed_bytes
            .checked_add(size.unwrap_or(0))
            .ok_or_else(|| {
                error(
                    &self.progress.destination_directory,
                    io::ErrorKind::InvalidData,
                    "Completed logical byte total overflow.",
                )
            })?;
        Ok(())
    }

    /// Keep a published name on a sync failure and stop before publishing anything else.
    /// Finalization runs without the cancelled token because the link already succeeded.
    pub(super) fn confirm_archive_publication(&mut self) -> bool {
        let Some(pending) = self.archive_publication.take() else {
            return true;
        };
        let sync = pending.directory_sync.sync();
        for published in pending.files {
            self.progress.files_completed += 1;
            let accounting = self.account_published_bytes(published.size);
            if let Err(failure) = accounting {
                self.record_decided_error(failure);
                self.halt = true;
            }
            if let Err(mut failure) = sync.clone() {
                failure.message = format!(
                    "Copied to {}; durability is unconfirmed: {}",
                    published.path.display(),
                    failure.message
                );
                failure.path = published.path;
                self.record_decided_error(failure);
                self.halt = true;
            }
        }
        if self.halt {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Sync {
        called: Arc<AtomicBool>,
        fail: bool,
    }

    impl TransferCopyDirectorySync for Sync {
        fn sync(self: Box<Self>) -> Result<(), FsError> {
            self.called.store(true, Ordering::Relaxed);
            if self.fail {
                return Err(error(Path::new(""), io::ErrorKind::Other, "sync failed"));
            }
            Ok(())
        }
    }

    #[test]
    fn copy_sync_runs_once_after_verified_publication_even_on_cancellation() {
        for cancelled in [false, true] {
            for fail in [false, true] {
                let folder = tempfile::tempdir().unwrap();
                let destination = folder.path().join("target");
                std::fs::create_dir(&destination).unwrap();
                let paths = ["first", "second"].map(|name| folder.path().join(name));
                for path in &paths {
                    std::fs::write(path, b"verified").unwrap();
                }
                let cancel = Cancellation::default();
                let request = CopyRequest {
                    id: OperationId(1),
                    destination: destination.clone(),
                    start_policy: TransferStartPolicy::Immediate,
                    verification: TransferVerification::FullSha256,
                    clipboard: FileClipboard {
                        paths: paths.into(),
                        intent: FileClipboardIntent::Copy,
                    },
                };
                let status = Arc::new(Mutex::new(CopyProgress::queued(
                    request.id,
                    destination.clone(),
                    2,
                    TransferIntent::Copy,
                )));
                let mut job = Job::prepare(
                    request,
                    &midnight_platform::LocalFileSystem::new(None),
                    cancel.clone(),
                    status,
                )
                .unwrap();
                let called = Arc::new(AtomicBool::new(false));
                job.copy_sync = Some(Box::new(Sync {
                    called: called.clone(),
                    fail,
                }));
                while matches!(job.step(), Step::Continue) {
                    assert!(!called.load(Ordering::Relaxed));
                    if cancelled && job.progress.files_completed == 1 {
                        cancel.cancel();
                    }
                }
                let count = if cancelled { 1 } else { 2 };
                assert_eq!(job.progress.verified_bytes, count * 8);
                assert_eq!(job.progress.files_completed, count);
                assert!(!called.load(Ordering::Relaxed));
                job.finish_in_place();
                assert!(called.load(Ordering::Relaxed));
                let progress = job.finish();
                assert_eq!(progress.failed, u64::from(fail));
                assert_eq!(
                    progress.state,
                    if cancelled {
                        CopyOperationState::Cancelled
                    } else if fail {
                        CopyOperationState::CompletedWithErrors
                    } else {
                        CopyOperationState::Completed
                    }
                );
                if fail {
                    assert!(progress.message.contains("Durability is unconfirmed"));
                }
                assert_eq!(
                    std::fs::read(destination.join("first")).unwrap(),
                    b"verified"
                );
                assert_eq!(destination.join("second").exists(), !cancelled);
            }
        }
    }

    #[test]
    fn cancellation_confirms_the_published_file_and_reports_a_sync_failure() {
        for (count, fail) in [(1, false), (1, true), (16, false), (16, true)] {
            let folder = tempfile::tempdir().unwrap();
            let cancel = Cancellation::default();
            let progress = CopyProgress::queued(
                OperationId(1),
                folder.path().to_owned(),
                1,
                TransferIntent::Copy,
            );
            let status = Arc::new(Mutex::new(progress));
            let mut job = Job::prepare_archive(
                folder.path().to_owned(),
                VecDeque::new(),
                &midnight_platform::LocalFileSystem::new(None),
                cancel.clone(),
                status.clone(),
            )
            .unwrap();
            let called = Arc::new(AtomicBool::new(false));
            let path = |index: u64| folder.path().join(format!("published-{index}"));
            job.archive_publication = Some(Pending {
                destination: job.destination.clone(),
                files: (0..count)
                    .map(|i| Published {
                        path: path(i),
                        size: Some(7),
                    })
                    .collect(),
                directory_sync: Box::new(Sync {
                    called: called.clone(),
                    fail,
                }),
            });
            assert_eq!(job.progress.files_completed, 0);
            cancel.cancel();

            assert!(matches!(job.steps(&AtomicBool::new(true)), Step::Done));
            assert!(called.load(Ordering::Relaxed));
            let progress = job.finish();
            assert_eq!(progress.files_completed, count);
            assert_eq!(progress.completed_bytes, 7 * count);
            assert_eq!(progress.failed, count * u64::from(fail));
            if fail {
                assert_eq!(progress.errors.len(), count as usize);
                for (i, error) in progress.errors.iter().enumerate() {
                    assert_eq!(error.path, path(i as u64));
                    assert!(error.message.contains("durability is unconfirmed"));
                }
            }
        }
    }
}
