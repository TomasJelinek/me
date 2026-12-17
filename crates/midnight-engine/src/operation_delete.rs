//! A Delete does not stop at a failure. The provider leaves the failed item for now and
//! goes on with the rest of the tree, and the job with its other targets, while the
//! failure is asked about in a window that does not hold the job up. One question is
//! shown at a time; later failures wait for their turn. Retry goes over what is left of
//! that target again (an entry skipped in it is skipped again if it still fails), Skip
//! leaves that entry (the provider keeps the folders that contain it, and the target
//! says so once, not as more errors), Skip all errors skips the job's other failures
//! without asking, and Cancel ends the job at once and keeps what is left. Once
//! everything else is done, the job waits for the questions still open.
//!
//! A permanent Delete that is denied asks the system for root permission first (Linux,
//! `elevated_changes.rs`): granted, it deletes the rest of that target with it, and later
//! denials of the job use the same permission; refused or not available, the failure is
//! asked about as any other. The last target failing as a whole in a way Retry cannot
//! change is only reported: no decision is left to make.
//!
//! A Trash that refuses an item mid-job (its setting changed after preparation checked
//! it, or the item is too large for it) is such a failure too: the item stays, and
//! Retry, Skip or Cancel decide. A Delete never deletes permanently what the user
//! confirmed for the Trash; preparation turns a Trash delete that no Trash can take
//! into a permanent one before it is confirmed (`operation_worker.rs`).
use super::*;
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashSet, VecDeque},
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

/// How often a Delete hands its entry counters to the progress timer at most. The
/// timer samples at 8 Hz, so 40 Hz keeps every sample current.
const STATUS_INTERVAL: Duration = Duration::from_millis(25);

/// When a Delete call hands its entry counters to the progress timer: for its first
/// removed entry, when discovery changed, and otherwise at most every [`STATUS_INTERVAL`].
#[derive(Default)]
struct StatusCadence(Option<Instant>);
impl StatusCadence {
    fn due(&mut self, now: Instant, changed: bool) -> bool {
        if !changed
            && self
                .0
                .is_some_and(|last| now.duration_since(last) < STATUS_INTERVAL)
        {
            return false;
        }
        self.0 = Some(now);
        true
    }
}

/// Decision routing only: the actor indexes it by job, like Rename's conflicts.
#[derive(Default)]
pub(crate) struct DecisionState {
    next: AtomicU64,
    pending: Mutex<Option<Pending>>,
}

struct Pending {
    version: u64,
    sender: mpsc::SyncSender<CopyChoice>,
}

impl DecisionState {
    pub(crate) fn resolve(&self, decision: CopyDecision) {
        let pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pending) = pending.as_ref()
            && pending.version == decision.version
        {
            let _ = pending.sender.try_send(decision.choice);
        }
    }

    /// Publishes `failure` without waiting: its answer arrives on the receiver. `None`
    /// when it cannot be published (the job is cancelled or the app is closing).
    fn publish(
        &self,
        mut failure: DeleteFailure,
        outbox: &Outbox,
        cancel: &Cancellation,
    ) -> Option<mpsc::Receiver<CopyChoice>> {
        let previous = self
            .next
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
            .ok()?;
        failure.version = previous + 1;
        let (sender, receiver) = mpsc::sync_channel(1);
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = Some(Pending {
            version: failure.version,
            sender,
        });
        let sent = outbox.blocking_send(
            Event::Operation(OperationEvent::DeleteFailure(Arc::new(failure))),
            cancel,
        );
        if !sent {
            self.finish();
            return None;
        }
        Some(receiver)
    }

    /// The question shown is answered or abandoned: later answers to it are ignored.
    fn finish(&self) {
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// Retrying cannot change these: the target or its request is no longer valid. A Trash
/// that refused an item may take it on a retry, once its setting is changed back.
fn retryable(error: &FsError) -> bool {
    error.is_trash_unavailable()
        || !matches!(
            error.kind,
            io::ErrorKind::InvalidInput
                | io::ErrorKind::InvalidData
                | io::ErrorKind::Unsupported
                | io::ErrorKind::AlreadyExists
        )
}

/// How many targets kept for their skipped items the message names; the rest are counted
/// (the same bound as the job's errors).
const KEPT_NAMED: usize = 16;

/// A failure the provider left for now, waiting for the user's answer.
struct Deferred {
    /// The job target it belongs to, and which run of that target left it: an answer
    /// for an earlier run, which Retry has gone over again since, decides nothing.
    target: usize,
    run: u32,
    error: FsError,
    can_retry: bool,
    /// Whether the failed entry is inside the target, not the target itself.
    inside: bool,
}

/// The question on screen and where its answer arrives.
struct Asked {
    failure: Deferred,
    answer: mpsc::Receiver<CopyChoice>,
}

/// The job's questions, their answers and the errors they leave.
struct Decider<'a> {
    job: &'a Job,
    outbox: &'a Outbox,
    mode: DeleteMode,
    skip_all: bool,
    asked: Option<Asked>,
    queue: VecDeque<Deferred>,
    answered: Vec<(Deferred, CopyChoice)>,
    /// How many times each target ran; see [`Deferred::run`].
    runs: Vec<u32>,
    /// Targets deleted completely: nothing more about them is asked or retried.
    done: Vec<bool>,
    /// Entries the user chose to keep: a Retry of their target skips them again.
    skipped: HashSet<PathBuf>,
    /// Targets kept because they still contain skipped entries.
    kept: BTreeSet<usize>,
}

impl Decider<'_> {
    /// Records one failure of the job.
    fn error(progress: &mut OperationProgress, error: FsError) {
        progress.failed += 1;
        if progress.errors.len() < 16 {
            progress.errors.push(error);
        }
    }

    /// Leaves `failure` for the user to answer while the job goes on. After Skip all
    /// errors it is never asked: `settle` counts it, in turn, as one error.
    fn defer(&mut self, progress: &RefCell<&mut OperationProgress>, failure: Deferred) {
        self.queue.push_back(failure);
        self.ask_next(progress);
    }

    /// Shows the next waiting failure once no other question is on screen.
    fn ask_next(&mut self, progress: &RefCell<&mut OperationProgress>) {
        // After Skip all errors, those in turn are skipped by `settle`, never asked.
        while self.asked.is_none() && !self.skip_all {
            let Some(failure) = self.queue.pop_front() else {
                return;
            };
            if self.stale(&failure) {
                continue;
            }
            let id = progress.borrow().id;
            let answer = self.job.delete_decisions.publish(
                DeleteFailure {
                    id,
                    version: 0,
                    mode: self.mode,
                    error: failure.error.clone(),
                    can_retry: failure.can_retry,
                    can_skip: true,
                },
                self.outbox,
                &self.job.cancel,
            );
            let Some(answer) = answer else {
                self.answered.push((failure, CopyChoice::Cancel));
                self.job.cancel.cancel();
                return;
            };
            // The job's window says why it waits, as well as what it does meanwhile.
            let mut shown = progress.borrow_mut();
            shown.message = failure.error.to_string();
            self.job.store_progress(&mut shown);
            self.asked = Some(Asked { failure, answer });
        }
    }

    /// Takes the answer to the question on screen if there is one, without waiting.
    /// Cancel takes effect at once, even inside a target.
    fn poll(&mut self, progress: &RefCell<&mut OperationProgress>) {
        let Some(asked) = &self.asked else {
            return;
        };
        let choice = match asked.answer.try_recv() {
            Ok(choice) => choice,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => CopyChoice::Cancel,
        };
        self.answer(progress, choice);
    }

    /// Waits for the answer to the question on screen: Cancel once the job is cancelled.
    fn wait(&mut self, progress: &RefCell<&mut OperationProgress>) {
        let Some(asked) = &self.asked else {
            return;
        };
        let choice = loop {
            if self.job.cancel.is_cancelled() {
                break CopyChoice::Cancel;
            }
            match asked.answer.recv_timeout(Duration::from_millis(25)) {
                Ok(choice) => break choice,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break CopyChoice::Cancel,
            }
        };
        self.answer(progress, choice);
    }

    fn answer(&mut self, progress: &RefCell<&mut OperationProgress>, choice: CopyChoice) {
        let asked = self.asked.take().expect("a question on screen");
        self.job.delete_decisions.finish();
        {
            let mut shown = progress.borrow_mut();
            shown.message.clear();
            self.job.store_progress(&mut shown);
        }
        match choice {
            CopyChoice::Cancel => self.job.cancel.cancel(),
            CopyChoice::SkipAllErrors => self.skip_all = true,
            _ => {}
        }
        self.answered.push((asked.failure, choice));
        if !self.job.cancel.is_cancelled() {
            self.ask_next(progress);
        }
    }

    /// Whether a question still waits for its answer, on screen or in turn.
    fn waiting(&self) -> bool {
        self.asked.is_some() || !self.queue.is_empty()
    }

    /// An answer to an earlier run of a target that Retry went over since, or to a
    /// target deleted completely meanwhile.
    fn stale(&self, failure: &Deferred) -> bool {
        self.done[failure.target] || self.runs[failure.target] != failure.run
    }

    fn keep(&mut self, failure: &Deferred) {
        if failure.inside {
            self.kept.insert(failure.target);
        }
        self.skipped.insert(failure.error.path.clone());
    }

    /// Applies the answers so far and returns the targets to go over again, in the
    /// order they were answered. A skipped or cancelling failure is one error of the
    /// job; a retried one is not. After Skip all errors, every failure in turn is one.
    fn settle(&mut self, progress: &mut OperationProgress) -> Vec<usize> {
        let mut retry = Vec::new();
        for (failure, choice) in std::mem::take(&mut self.answered) {
            if self.stale(&failure) {
                continue;
            }
            match choice {
                CopyChoice::Retry if failure.can_retry => {
                    if !retry.contains(&failure.target) {
                        retry.push(failure.target);
                    }
                }
                // Skip, Skip all errors, Cancel, and any choice this failure did not offer.
                _ => {
                    self.keep(&failure);
                    Self::error(progress, failure.error);
                }
            }
        }
        if self.skip_all || self.job.cancel.is_cancelled() {
            for failure in std::mem::take(&mut self.queue) {
                if !self.stale(&failure) {
                    self.keep(&failure);
                    Self::error(progress, failure.error);
                }
            }
        }
        retry
    }

    /// A cancelled job leaves its question unanswered: it is one error, as the
    /// failures still in turn are.
    fn abandon(&mut self, progress: &mut OperationProgress) {
        if let Some(asked) = self.asked.take() {
            self.job.delete_decisions.finish();
            self.answered.push((asked.failure, CopyChoice::Cancel));
        }
        let retry = self.settle(progress);
        debug_assert!(retry.is_empty() || self.job.cancel.is_cancelled());
        progress.message.clear();
    }
}

pub(super) fn execute(job: Job, outbox: Outbox) -> OperationProgress {
    let mut progress = job.progress();
    let MutationKind::Delete(mode) = progress.kind else {
        unreachable!("only Delete jobs run here");
    };
    job.discover_deletion(&mut progress);
    // Completed targets that reported an issue (a residue); each is also one error.
    let mut residues = 0;
    let mut decided = false;
    // A Trash is never emptied with root permission: only a permanent Delete uses it.
    let mut authorization = crate::elevated_changes::Authorization::new(
        job.elevation
            .clone()
            .filter(|_| mode == DeleteMode::Permanent),
    );
    // Targets deleted with root permission report no removed entries.
    let mut elevated = false;
    let decider = RefCell::new(Decider {
        job: &job,
        outbox: &outbox,
        mode,
        skip_all: false,
        asked: None,
        queue: VecDeque::new(),
        answered: Vec::new(),
        runs: vec![0; job.targets.len()],
        done: vec![false; job.targets.len()],
        skipped: HashSet::new(),
        kept: BTreeSet::new(),
    });
    // Targets in order; those that Retry goes over again go first.
    let mut work: VecDeque<usize> = (0..job.targets.len()).collect();
    loop {
        if !job.cancel.wait_if_paused() {
            break;
        }
        {
            let retry = decider.borrow_mut().settle(&mut progress);
            for target in retry.into_iter().rev() {
                work.retain(|queued| *queued != target);
                work.push_front(target);
            }
        }
        if job.cancel.is_cancelled() {
            break;
        }
        let Some(index) = work.pop_front() else {
            // Everything else is done: wait for the questions still open.
            if decider.borrow().waiting() {
                decider.borrow_mut().wait(&RefCell::new(&mut progress));
                continue;
            }
            break;
        };
        let target = &job.targets[index];
        let last = work.is_empty();
        let run = {
            let mut decider = decider.borrow_mut();
            decider.runs[index] += 1;
            decider.runs[index]
        };
        let path = target.item().path.clone();
        progress.current_path = Some(path.clone());
        job.store_progress(&mut progress);
        // A denial inside the target that root permission may overcome: the provider
        // stops this target, and the rest of it is deleted with that permission. Not
        // once an item inside it was skipped: deleting the whole target as root would
        // delete what the user chose to keep, so the denial is asked about instead.
        let mut denied = None;
        let mut skipped_inside = false;
        let shared = RefCell::new(&mut progress);
        let mut cadence = StatusCadence::default();
        let result = target.delete_with_decisions(
            mode,
            &job.cancel,
            &mut |removed| {
                // An answer given meanwhile: Cancel stops now, the next question shows.
                decider.borrow_mut().poll(&shared);
                let mut progress = shared.borrow_mut();
                progress.processed_entries += 1;
                let changed = progress.discovery.state == DiscoveryState::Complete
                    && progress
                        .discovery
                        .entries()
                        .is_some_and(|total| progress.processed_entries > total);
                if changed {
                    progress.discovery.unavailable(
                        "The source changed after discovery; total progress is unavailable.",
                    );
                }
                // Publish counters to the timer even if the next native call stalls,
                // but not once per entry of a huge tree. Only the timer builds and
                // sends bounded display snapshots.
                if !cadence.due(Instant::now(), changed) {
                    return;
                }
                progress.current_path = Some(removed.to_owned());
                let mut status = job.status.lock().unwrap_or_else(|e| e.into_inner());
                status.processed_entries = progress.processed_entries;
                if changed {
                    status.discovery = progress.discovery.clone();
                }
                status.current_path = progress.current_path.clone();
            },
            &mut |failure| {
                if authorization.applies(&failure.error)
                    && !skipped_inside
                    && !job.cancel.is_cancelled()
                {
                    denied = Some(failure.error);
                    return DeleteFailureChoice::Cancel;
                }
                let mut decider = decider.borrow_mut();
                decider.poll(&shared);
                if job.cancel.is_cancelled() {
                    return DeleteFailureChoice::Cancel;
                }
                let inside = failure.error.path != path;
                skipped_inside |= inside;
                // An entry the user chose to keep stays without asking again.
                if !decider.skipped.contains(&failure.error.path) {
                    decided = true;
                    decider.defer(
                        &shared,
                        Deferred {
                            target: index,
                            run,
                            error: failure.error,
                            can_retry: failure.can_retry,
                            inside,
                        },
                    );
                }
                DeleteFailureChoice::Skip
            },
        );
        decider.borrow_mut().poll(&shared);
        let denied = match denied {
            Some(denied) if !job.cancel.is_cancelled() => Some(denied),
            _ => match &result {
                Err(error)
                    if authorization.applies(error)
                        && !skipped_inside
                        && !job.cancel.is_cancelled() =>
                {
                    Some(error.clone())
                }
                _ => None,
            },
        };
        // A failure that ended this target, offered for the whole target.
        let mut whole = |progress: &mut OperationProgress, error: FsError| {
            decided = true;
            let can_retry = retryable(&error);
            decider.borrow_mut().defer(
                &RefCell::new(progress),
                Deferred {
                    target: index,
                    run,
                    error,
                    can_retry,
                    inside: false,
                },
            );
        };
        if let Some(denied) = denied {
            match authorization.delete(&path, &denied, &job.cancel) {
                Ok(()) => {
                    progress.completed += 1;
                    elevated = true;
                    decider.borrow_mut().done[index] = true;
                }
                Err(error) if job.cancel.is_cancelled() => {
                    Decider::error(&mut progress, error);
                    break;
                }
                Err(error) => whole(&mut progress, error),
            }
            job.store_progress(&mut progress);
            continue;
        }
        match result {
            Ok(done) => {
                if done.skipped == 0 {
                    progress.completed += 1;
                    let mut decider = decider.borrow_mut();
                    decider.done[index] = true;
                    decider.kept.remove(&index);
                }
                // The change completed; its issue is counted without undoing it.
                if let Some(residue) = done.residue {
                    let done = if mode == DeleteMode::Trash {
                        format!("Moved {} to Trash", path.display())
                    } else if done.skipped == 0 {
                        format!("Deleted {}", path.display())
                    } else {
                        format!("Deleted all but the skipped items of {}", path.display())
                    };
                    residues += 1;
                    Decider::error(&mut progress, residue_issue(&done, &residue));
                }
            }
            // Native cancellation can follow already-reported deletions.
            Err(error) if error.kind == io::ErrorKind::Interrupted && job.cancel.is_cancelled() => {
                break;
            }
            // Nothing to retry and nothing left after it: no decision to make.
            Err(error) if last && !retryable(&error) && !decider.borrow().waiting() => {
                Decider::error(&mut progress, error);
            }
            Err(error) => whole(&mut progress, error),
        }
        job.store_progress(&mut progress);
    }
    let (kept, kept_more) = {
        let mut decider = decider.into_inner();
        decider.abandon(&mut progress);
        let named: Vec<String> = decider
            .kept
            .iter()
            .take(KEPT_NAMED)
            .map(|index| {
                format!(
                    "{} was not deleted because it still contains skipped items.",
                    job.targets[*index].item().path.display()
                )
            })
            .collect();
        let more = decider.kept.len().saturating_sub(KEPT_NAMED);
        (named, more)
    };
    if progress.completed == progress.total
        && progress.failed == residues
        && !elevated
        && progress.discovery.state == DiscoveryState::Complete
        && progress.discovery.scope == DiscoveryScope::Recursive
        && progress.discovery.entries() != Some(progress.processed_entries)
    {
        progress.discovery.unavailable(
            "Completed work differs from the metadata discovery snapshot; the source changed.",
        );
    }
    progress.state = if progress.completed == progress.total {
        // Every target completed; residues alone are its errors.
        if progress.failed == 0 {
            OperationState::Completed
        } else {
            OperationState::CompletedWithErrors
        }
    } else if job.cancel.is_cancelled() {
        OperationState::Cancelled
    } else if progress.completed > 0 || progress.processed_entries > 0 || decided {
        OperationState::CompletedWithErrors
    } else {
        OperationState::Failed
    };
    progress.pause_requested = false;
    progress.paused = false;
    let mut lines: Vec<String> = progress.errors.iter().map(ToString::to_string).collect();
    lines.extend(kept);
    if kept_more > 0 {
        lines.push(format!(
            "{kept_more} more items were not deleted because they still contain skipped items."
        ));
    }
    // A residue undoes nothing; an incomplete target can leave partial work.
    if progress.processed_entries > 0
        && (progress.state == OperationState::Cancelled || progress.failed > residues)
    {
        lines.push("Some changes were already completed and have not been undone.".into());
    }
    progress.message = lines.join("\n");
    progress
}

#[cfg(test)]
mod status_cadence_tests {
    use super::*;

    /// A burst of removed entries publishes once per interval, not once per entry; the
    /// first entry and a changed discovery publish at once (regression: every entry
    /// locked the status and cloned its path and discovery).
    #[test]
    fn a_burst_of_removed_entries_publishes_once_per_interval() {
        let mut cadence = StatusCadence::default();
        let start = Instant::now();
        assert!(cadence.due(start, false), "the first entry is published");
        let burst = (0..100_000)
            .filter(|_| cadence.due(start + Duration::from_millis(1), false))
            .count();
        assert_eq!(burst, 0);
        assert!(
            cadence.due(start + Duration::from_millis(2), true),
            "a changed discovery is published at once"
        );
        assert!(!cadence.due(start + Duration::from_millis(3), false));
        assert!(cadence.due(start + Duration::from_millis(2) + STATUS_INTERVAL, false));
    }
}
