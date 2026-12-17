//! Conflicts wait aside while Copy and Move go on with everything that needs no answer.
use super::*;

fn answer(job: &mut worker::Job, conflict: &CopyConflict, choice: CopyChoice) {
    assert!(
        job.accept_decision(CopyDecision {
            id: conflict.id,
            version: conflict.version,
            choice,
        }),
        "{conflict:?}"
    );
}

/// While the first conflict's question is shown, the Copy goes on with the items that
/// need no answer and asks nothing else; Skip all or Replace all then settles every
/// item that waits, without another question.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn copy_goes_on_while_one_question_waits_and_an_answer_to_all_settles_the_queue() {
    for choice in [
        CopyChoice::SkipAll,
        CopyChoice::Replace {
            all: true,
            keep_original: false,
        },
    ] {
        let temp = fixture();
        let destination = temp.path().join("destination");
        fs::create_dir(&destination).unwrap();
        let mut sources = Vec::new();
        for name in ["a", "b", "c", "d"] {
            let path = temp.path().join(name);
            fs::write(&path, format!("new {name}")).unwrap();
            sources.push(path);
            if name != "d" {
                fs::write(destination.join(name), format!("old {name}")).unwrap();
            }
        }
        let mut h = Harness::native();
        h.controller
            .enqueue(request(1, &sources, &destination))
            .await;
        let conflict = h.conflict(1).await;
        assert!(conflict.can_replace, "{conflict:?}");
        assert_eq!(conflict.destination, destination.join("a"));
        // Everything else is done before the job waits for the answer.
        h.wait_status(1, |status| {
            status.state == CopyOperationState::WaitingForDecision
        })
        .await;
        assert_eq!(fs::read(destination.join("d")).unwrap(), b"new d");
        h.controller
            .decide(CopyDecision {
                id: conflict.id,
                version: conflict.version,
                choice: choice.clone(),
            })
            .await;
        let done = loop {
            match h.next().await {
                CopyEvent::Conflict(other) => panic!("a second question: {other:?}"),
                CopyEvent::Progress(progress)
                    if progress.id == OperationId(1) && progress.state.is_terminal() =>
                {
                    break progress;
                }
                _ => {}
            }
        };
        let replaced = matches!(choice, CopyChoice::Replace { .. });
        assert_eq!(done.state, CopyOperationState::Completed, "{done:?}");
        assert_eq!(done.skipped, if replaced { 0 } else { 3 }, "{done:?}");
        for name in ["a", "b", "c"] {
            let kept = if replaced { "new" } else { "old" };
            assert_eq!(
                fs::read(destination.join(name)).unwrap(),
                format!("{kept} {name}").as_bytes()
            );
        }
        h.close().await;
    }
}

/// A Move sets aside a folder whose entry waits for an answer, moves the selected item
/// after it meanwhile, and finishes the folder only once the entry is settled: Skip
/// leaves the folder with the skipped file in it, Replace moves the file and removes
/// the folder.
#[test]
fn a_moved_folder_waits_for_its_entry_while_the_items_after_it_move() {
    for skip in [true, false] {
        let (_temp, parent) = tree_fixture();
        let source = parent.join("tree");
        let after = parent.join("after");
        let destination = parent.join("destination");
        fs::create_dir(&source).unwrap();
        fs::create_dir_all(destination.join("tree")).unwrap();
        fs::write(source.join("clash"), b"new").unwrap();
        fs::write(source.join("free"), b"free").unwrap();
        fs::write(&after, b"after").unwrap();
        fs::write(destination.join("tree/clash"), b"old").unwrap();
        let (mut job, _) = prepare(
            &[source.clone(), after.clone()],
            &destination,
            Cancellation::default(),
        );
        let mut asked = Vec::new();
        let mut waited = false;
        for _ in 0..10000 {
            match admitted_step(&mut job) {
                worker::Step::Done => break,
                worker::Step::Continue => {}
                worker::Step::Failure(failure) => decide_failure(&mut job, &failure),
                worker::Step::Conflict(conflict)
                    if conflict.source.kind == EntryKind::Directory =>
                {
                    asked.push(conflict.version);
                    answer(&mut job, &conflict, CopyChoice::Merge { all: false });
                }
                // Shown once; the job goes on without the answer.
                worker::Step::Conflict(conflict) if !asked.contains(&conflict.version) => {
                    asked.push(conflict.version);
                }
                // Asked again: nothing else is left to do.
                worker::Step::Conflict(conflict) => {
                    assert!(!after.exists(), "the item after the folder moved first");
                    assert_eq!(fs::read(destination.join("after")).unwrap(), b"after");
                    assert!(!source.join("free").exists());
                    assert!(
                        source.join("clash").exists(),
                        "the folder waits for its entry"
                    );
                    waited = true;
                    let choice = if skip {
                        CopyChoice::Skip
                    } else {
                        CopyChoice::Replace {
                            all: false,
                            keep_original: false,
                        }
                    };
                    answer(&mut job, &conflict, choice);
                }
            }
        }
        assert!(waited, "the job waited for the answer");
        assert_eq!(asked.len(), 2, "one question for each conflict: {asked:?}");
        let done = job.finish();
        assert_eq!(done.state, CopyOperationState::Completed, "{done:?}");
        assert_eq!(done.skipped, u64::from(skip), "{done:?}");
        assert_eq!(fs::read(destination.join("tree/free")).unwrap(), b"free");
        if skip {
            assert_eq!(fs::read(source.join("clash")).unwrap(), b"new");
            assert_eq!(fs::read(destination.join("tree/clash")).unwrap(), b"old");
        } else {
            assert!(!source.exists(), "the emptied folder is removed");
            assert_eq!(fs::read(destination.join("tree/clash")).unwrap(), b"new");
        }
    }
}

/// The selected folder, whose listing fails once after its last entry.
struct FailingListing {
    inner: Box<dyn TransferSource>,
    failed: bool,
}

impl TransferSource for FailingListing {
    fn native_namespace_scope(
        &self,
        cancel: &Cancellation,
    ) -> Result<Option<Arc<dyn TransferNamespacePin>>, FsError> {
        self.inner.native_namespace_scope(cancel)
    }
    fn entry(&self) -> &TransferEntry {
        self.inner.entry()
    }
    fn native_identity(&self) -> Option<TransferIdentity> {
        self.inner.native_identity()
    }
    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        self.inner.revalidate(cancel)
    }
    fn discover(
        &self,
        cancel: &Cancellation,
        visit: &mut dyn FnMut(&MutationItem),
    ) -> Result<(), FsError> {
        self.inner.discover(cancel, visit)
    }
    fn read_chunk(&mut self, buffer: &mut [u8], cancel: &Cancellation) -> Result<usize, FsError> {
        self.inner.read_chunk(buffer, cancel)
    }
    fn next_child(
        &mut self,
        cancel: &Cancellation,
    ) -> Result<Option<Box<dyn TransferSource>>, FsError> {
        match self.inner.next_child(cancel)? {
            None if !self.failed => {
                self.failed = true;
                Err(FsError::from_io(
                    "list",
                    &self.inner.entry().item.path,
                    io::Error::other("injected listing failure"),
                ))
            }
            child => Ok(child),
        }
    }
    fn open_child(
        &self,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<Box<dyn TransferSource>, FsError> {
        self.inner.open_child(name, cancel)
    }
    fn rewind_for_validation(
        &mut self,
        cancel: &Cancellation,
    ) -> Result<Box<dyn TransferReadGuard>, FsError> {
        self.inner.rewind_for_validation(cancel)
    }
    fn prepare_modified_time(
        &self,
        cancel: &Cancellation,
    ) -> Result<Box<dyn TransferModifiedTimePin>, FsError> {
        self.inner.prepare_modified_time(cancel)
    }
}

struct FailingListings(midnight_platform::LocalFileSystem);

impl TransferService for FailingListings {
    fn prepare_transfer_source(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<Box<dyn TransferSource>, FsError> {
        let inner = self.0.prepare_transfer_source(path, cancel)?;
        Ok(Box::new(FailingListing {
            inner,
            failed: false,
        }))
    }
    fn prepare_transfer_destination(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<Arc<dyn TransferDirectory>, FsError> {
        self.0.prepare_transfer_destination(path, cancel)
    }
}

/// A folder whose listing fails while one of its entries waits for an answer: Skip
/// of the listing keeps the folder until the entry is answered, which still copies it,
/// and the job then ends instead of asking about an entry it can no longer finish.
#[test]
fn a_folder_whose_listing_fails_keeps_its_waiting_entry() {
    let temp = fixture();
    let source = temp.path().join("tree");
    let destination = temp.path().join("destination");
    fs::create_dir(&source).unwrap();
    fs::create_dir_all(destination.join("tree")).unwrap();
    for name in ["a", "b", "c"] {
        fs::write(source.join(name), format!("new {name}")).unwrap();
    }
    fs::write(destination.join("tree/a"), b"old a").unwrap();
    let request = request(1, std::slice::from_ref(&source), &destination);
    let status = Arc::new(Mutex::new(initial(&request.clone().into())));
    let service = FailingListings(midnight_platform::LocalFileSystem::new(None));
    let mut job = worker::Job::prepare(request, &service, Cancellation::default(), status).unwrap();
    let mut shown = None;
    let mut listing_skipped = false;
    let mut answered = false;
    for step in 0..10_000 {
        match job.step() {
            worker::Step::Done => break,
            worker::Step::Continue => {}
            worker::Step::Failure(failure) => {
                assert_eq!(failure.stage, CopyErrorStage::Enumerating, "{failure:?}");
                assert!(shown.is_some(), "the entry waits when the listing fails");
                listing_skipped = true;
                answer_failure(&mut job, &failure);
            }
            worker::Step::Conflict(conflict) if conflict.source.kind == EntryKind::Directory => {
                answer(&mut job, &conflict, CopyChoice::Merge { all: false });
            }
            worker::Step::Conflict(conflict) if shown.is_none() => {
                assert_eq!(conflict.destination, destination.join("tree/a"));
                shown = Some(conflict.version);
            }
            // The listing's question took its place; it is asked again after it.
            worker::Step::Conflict(conflict) => {
                assert_eq!(conflict.destination, destination.join("tree/a"));
                assert!(listing_skipped, "{conflict:?}");
                assert!(!answered, "answered once");
                answered = true;
                let choice = CopyChoice::Replace {
                    all: false,
                    keep_original: false,
                };
                answer(&mut job, &conflict, choice);
            }
        }
        assert!(step < 9_999, "the copy did not finish");
    }
    assert!(answered, "the job waited for the entry's answer");
    let done = job.finish();
    assert_eq!(
        done.state,
        CopyOperationState::CompletedWithErrors,
        "{done:?}"
    );
    assert_eq!(done.skipped, 1, "{done:?}");
    for name in ["a", "b", "c"] {
        assert_eq!(
            fs::read(destination.join("tree").join(name)).unwrap(),
            format!("new {name}").as_bytes()
        );
    }
}

fn answer_failure(job: &mut worker::Job, failure: &CopyFailure) {
    assert!(failure.can_skip, "{failure:?}");
    assert!(job.accept_decision(CopyDecision {
        id: failure.id,
        version: failure.version,
        choice: CopyChoice::Skip,
    }));
}

/// Two hard links of one file in a moved folder, both existing at the destination:
/// the first waits for its answer while it keeps their source captured, so the second
/// takes it up first, asking the question shown and waiting for the answer, instead
/// of failing the folder's listing.
#[test]
fn a_hard_link_to_a_waiting_move_entry_waits_for_its_answer() {
    let (_temp, parent) = tree_fixture();
    let source = parent.join("tree");
    let destination = parent.join("destination");
    fs::create_dir(&source).unwrap();
    fs::create_dir_all(destination.join("tree")).unwrap();
    fs::write(source.join("a"), b"linked").unwrap();
    fs::hard_link(source.join("a"), source.join("b")).unwrap();
    for name in ["a", "b"] {
        fs::write(destination.join("tree").join(name), b"old").unwrap();
    }
    let (mut job, _) = prepare(
        std::slice::from_ref(&source),
        &destination,
        Cancellation::default(),
    );
    let mut shown = None;
    let mut answered = false;
    for step in 0..10_000 {
        match admitted_step(&mut job) {
            worker::Step::Done => break,
            worker::Step::Continue => {}
            worker::Step::Failure(failure) => panic!("unexpected failure: {failure:?}"),
            worker::Step::Conflict(conflict) if conflict.source.kind == EntryKind::Directory => {
                answer(&mut job, &conflict, CopyChoice::Merge { all: false });
            }
            worker::Step::Conflict(conflict) if shown.is_none() => {
                shown = Some(conflict.version);
            }
            worker::Step::Conflict(conflict) => {
                assert_eq!(shown, Some(conflict.version), "the shown question");
                assert!(!answered, "Replace all settles the other link");
                answered = true;
                let choice = CopyChoice::Replace {
                    all: true,
                    keep_original: false,
                };
                answer(&mut job, &conflict, choice);
            }
        }
        assert!(step < 9_999, "the Move did not finish");
    }
    assert!(answered, "the job waited for the answer");
    let done = job.finish();
    assert_eq!(done.state, CopyOperationState::Completed, "{done:?}");
    assert!(!source.exists(), "the emptied folder is removed");
    for name in ["a", "b"] {
        assert_eq!(
            fs::read(destination.join("tree").join(name)).unwrap(),
            b"linked"
        );
    }
}
