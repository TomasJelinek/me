//! Confirm up to two published files in the same archive destination together.
use super::*;

pub(super) struct Pending {
    destination: Arc<dyn TransferDirectory>,
    directory_sync: Box<dyn TransferCopyDirectorySync>,
    first: Published,
    second: Option<Published>,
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
                Arc::ptr_eq(&pending.destination, destination) && pending.second.is_none()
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
        let pair = if let Some(pending) = &mut self.archive_publication {
            // Both links were made in the same held directory. Its first
            // confirmation will sync both names after the last metadata change.
            pending.second = Some(file);
            true
        } else {
            self.archive_publication = Some(Pending {
                destination: work.destination.clone(),
                directory_sync,
                first: file,
                second: None,
            });
            false
        };
        self.note_uncarried(work);
        self.preserve_file(work);
        if pair {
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
        for published in std::iter::once(pending.first).chain(pending.second) {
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
    fn cancellation_confirms_the_published_file_and_reports_a_sync_failure() {
        for (pair, fail) in [(false, false), (false, true), (true, false), (true, true)] {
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
            let path = folder.path().join("published");
            let second_path = folder.path().join("sibling");
            job.archive_publication = Some(Pending {
                destination: job.destination.clone(),
                first: Published {
                    path: path.clone(),
                    size: Some(7),
                },
                second: pair.then_some(Published {
                    path: second_path.clone(),
                    size: Some(5),
                }),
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
            let published = 1 + u64::from(pair);
            assert_eq!(progress.files_completed, published);
            assert_eq!(progress.completed_bytes, 7 + 5 * u64::from(pair));
            assert_eq!(progress.failed, published * u64::from(fail));
            if fail {
                assert_eq!(progress.errors[0].path, path);
                if pair {
                    assert_eq!(progress.errors[1].path, second_path);
                }
                assert!(
                    progress.errors[0]
                        .message
                        .contains("durability is unconfirmed")
                );
            }
        }
    }
}
