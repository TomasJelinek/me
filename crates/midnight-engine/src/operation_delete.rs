//! Delete jobs pause on each failure until the user decides, then go on with every
//! remaining entry and target. A permanent Delete that is denied asks the system for root
//! permission first (Linux, `elevated_changes.rs`): granted, it deletes the rest of that
//! target with it, and later denials of the job use the same permission; refused or not
//! available, the failure is asked about as any other. Retry repeats the failed step. Skip leaves that entry
//! (the provider then keeps the folders that contain it, and the target says so once,
//! not as more errors). Skip all errors skips the job's later failures without asking.
//! Cancel ends the job and keeps what is left. The last target failing as a whole in a
//! way Retry cannot change is only reported: no decision is left to make.
//!
//! A Trash that refuses an item mid-job (its setting changed after preparation checked
//! it, or the item is too large for it) is such a failure too: the item stays, and
//! Retry, Skip or Cancel decide. A Delete never deletes permanently what the user
//! confirmed for the Trash; preparation turns a Trash delete that no Trash can take
//! into a permanent one before it is confirmed (`operation_worker.rs`).
use super::*;
use std::{
    cell::RefCell,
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

    /// Publishes `failure` and waits for its decision: Cancel once the job is cancelled
    /// or the failure cannot be published.
    fn ask(
        &self,
        mut failure: DeleteFailure,
        outbox: &Outbox,
        cancel: &Cancellation,
    ) -> CopyChoice {
        let Ok(previous) = self
            .next
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
        else {
            return CopyChoice::Cancel;
        };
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
        let choice = if sent {
            loop {
                if cancel.is_cancelled() {
                    break CopyChoice::Cancel;
                }
                match receiver.recv_timeout(Duration::from_millis(25)) {
                    Ok(choice) => break choice,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(_) => break CopyChoice::Cancel,
                }
            }
        } else {
            CopyChoice::Cancel
        };
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = None;
        choice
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

/// The job's decisions and the errors they leave.
struct Decider<'a> {
    job: &'a Job,
    outbox: &'a Outbox,
    mode: DeleteMode,
    skip_all: bool,
    /// Failures inside the current target that were skipped.
    skipped_inside: bool,
}

/// What one decision did.
enum Decided {
    Retry,
    Skip,
    Cancel,
}

impl Decider<'_> {
    /// Asks about `error` (or skips it after Skip all errors). A skipped or cancelling
    /// failure is one error of the job; a retried one is not.
    fn decide(
        &mut self,
        progress: &RefCell<&mut OperationProgress>,
        error: FsError,
        can_retry: bool,
    ) -> Decided {
        let id = progress.borrow().id;
        let choice = if self.skip_all {
            CopyChoice::Skip
        } else {
            {
                // While the job waits, its window shows the counts so far and why.
                let mut shown = progress.borrow_mut();
                shown.message = error.to_string();
                self.job.store_progress(&mut shown);
            }
            let choice = self.job.delete_decisions.ask(
                DeleteFailure {
                    id,
                    version: 0,
                    mode: self.mode,
                    error: error.clone(),
                    can_retry,
                    can_skip: true,
                },
                self.outbox,
                &self.job.cancel,
            );
            progress.borrow_mut().message.clear();
            choice
        };
        let decided = match choice {
            CopyChoice::Retry if can_retry => return Decided::Retry,
            CopyChoice::Cancel => {
                self.job.cancel.cancel();
                Decided::Cancel
            }
            CopyChoice::SkipAllErrors => {
                self.skip_all = true;
                Decided::Skip
            }
            // Skip, and any choice this failure did not offer.
            _ => Decided::Skip,
        };
        let mut progress = progress.borrow_mut();
        progress.failed += 1;
        if progress.errors.len() < 16 {
            progress.errors.push(error);
        }
        self.job.store_progress(&mut progress);
        decided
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
    // Targets kept only because they still contain skipped items: named up to the
    // bound the errors use, then counted, so a selection of up to a million targets
    // with Skip all errors cannot build a message of tens of megabytes.
    let mut kept = Vec::new();
    let mut kept_more = 0_usize;
    let mut decided = false;
    // A Trash is never emptied with root permission: only a permanent Delete uses it.
    let mut authorization = crate::elevated_changes::Authorization::new(
        job.elevation
            .clone()
            .filter(|_| mode == DeleteMode::Permanent),
    );
    // Targets deleted with root permission report no removed entries.
    let mut elevated = false;
    let mut decider = Decider {
        job: &job,
        outbox: &outbox,
        mode,
        skip_all: false,
        skipped_inside: false,
    };
    let mut targets = job.targets.iter();
    'targets: loop {
        if !job.cancel.wait_if_paused() {
            break;
        }
        let Some(target) = targets.next() else {
            break;
        };
        let last = targets.as_slice().is_empty();
        let path = target.item().path.clone();
        progress.current_path = Some(path.clone());
        job.store_progress(&mut progress);
        decider.skipped_inside = false;
        loop {
            // A denial inside the target that root permission may overcome: the provider
            // stops this target, and the rest of it is deleted with that permission. Not
            // once an item inside it was skipped: deleting the whole target as root would
            // delete what the user chose to keep, so the denial is asked about instead.
            let mut denied = None;
            let shared = RefCell::new(&mut progress);
            let mut cadence = StatusCadence::default();
            let result = target.delete_with_decisions(
                mode,
                &job.cancel,
                &mut |removed| {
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
                        && !decider.skipped_inside
                        && !job.cancel.is_cancelled()
                    {
                        denied = Some(failure.error);
                        return DeleteFailureChoice::Cancel;
                    }
                    decided = true;
                    let inside = failure.error.path != path;
                    match decider.decide(&shared, failure.error, failure.can_retry) {
                        Decided::Retry => DeleteFailureChoice::Retry,
                        Decided::Skip => {
                            decider.skipped_inside |= inside;
                            DeleteFailureChoice::Skip
                        }
                        Decided::Cancel => DeleteFailureChoice::Cancel,
                    }
                },
            );
            let denied = match denied {
                Some(denied) if !job.cancel.is_cancelled() => Some(denied),
                _ => match &result {
                    Err(error)
                        if authorization.applies(error)
                            && !decider.skipped_inside
                            && !job.cancel.is_cancelled() =>
                    {
                        Some(error.clone())
                    }
                    _ => None,
                },
            };
            if let Some(denied) = denied {
                match authorization.delete(&path, &denied, &job.cancel) {
                    Ok(()) => {
                        progress.completed += 1;
                        elevated = true;
                        break;
                    }
                    Err(error) if job.cancel.is_cancelled() => {
                        progress.failed += 1;
                        if progress.errors.len() < 16 {
                            progress.errors.push(error);
                        }
                        break 'targets;
                    }
                    Err(error) => {
                        decided = true;
                        let can_retry = retryable(&error);
                        match decider.decide(&RefCell::new(&mut progress), error, can_retry) {
                            Decided::Retry => continue,
                            Decided::Skip => break,
                            Decided::Cancel => break 'targets,
                        }
                    }
                }
            }
            match result {
                Ok(done) => {
                    if done.skipped == 0 {
                        progress.completed += 1;
                    } else if decider.skipped_inside {
                        if kept.len() < KEPT_NAMED {
                            kept.push(format!(
                                "{} was not deleted because it still contains skipped items.",
                                path.display()
                            ));
                        } else {
                            kept_more += 1;
                        }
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
                        progress.failed += 1;
                        if progress.errors.len() < 16 {
                            progress.errors.push(residue_issue(&done, &residue));
                        }
                    }
                    break;
                }
                // Native cancellation can follow already-reported deletions.
                Err(error)
                    if error.kind == io::ErrorKind::Interrupted && job.cancel.is_cancelled() =>
                {
                    break 'targets;
                }
                // Nothing to retry and nothing left after it: no decision to make.
                Err(error) if last && !retryable(&error) => {
                    progress.failed += 1;
                    if progress.errors.len() < 16 {
                        progress.errors.push(error);
                    }
                    break;
                }
                // A failure that ended this target: offered for the whole target.
                Err(error) => {
                    decided = true;
                    let can_retry = retryable(&error);
                    match decider.decide(&RefCell::new(&mut progress), error, can_retry) {
                        Decided::Retry => continue,
                        Decided::Skip => break,
                        Decided::Cancel => break 'targets,
                    }
                }
            }
        }
        job.store_progress(&mut progress);
    }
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
