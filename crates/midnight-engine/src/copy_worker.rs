//! Resumable traversal and one verified file at a time. Every method runs on a worker.
use super::*;
use midnight_platform_common::transfer::{CopyPhase, VerifiedFileCopy};
use std::{
    collections::{HashSet, VecDeque},
    ffi::{OsStr, OsString},
    path::PathBuf,
};
#[path = "copy_archive_durability.rs"]
mod archive_durability;
#[path = "copy_archive_lookahead.rs"]
mod archive_lookahead;
#[path = "copy_job_construction.rs"]
mod construction;
#[cfg(test)]
#[path = "copy_constructor_seal_tests.rs"]
mod constructor_seal_tests;
#[path = "copy_discovery.rs"]
mod discovery;
#[path = "copy_failures.rs"]
mod failures;
#[path = "copy_link_worker.rs"]
mod link_job;
#[path = "copy_metadata_worker.rs"]
mod metadata_job;
#[path = "move_worker.rs"]
mod move_job;
#[path = "move_native.rs"]
mod native_move;
#[path = "copy_preserve_worker.rs"]
mod preserve_job;
#[path = "copy_streamed_roots.rs"]
mod streamed;
#[path = "copy_work_budget.rs"]
mod work_budget;

pub(super) enum Step {
    Continue,
    Conflict(Arc<CopyConflict>),
    Failure(Arc<CopyFailure>),
    Done,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum EntryRemoval {
    Copy,
    Ordinary,
    DirectoryLink(TransferIdentity),
}

impl EntryRemoval {
    fn native_move_identity(self, effective: Option<TransferIdentity>) -> Option<TransferIdentity> {
        match self {
            Self::Copy => None,
            Self::Ordinary => effective,
            Self::DirectoryLink(original) => Some(original),
        }
    }
}

struct Frame {
    removal: EntryRemoval,
    source: Box<dyn TransferSource>,
    destination: Arc<dyn TransferDirectory>,
    retain_source: bool,
    enumeration_complete: bool,
    failed_before: u64,
    skipped_before: u64,
    /// The source folder's times and attributes for the folder this job created.
    preserved: preserve_job::Preserved,
}
struct RootCompletion {
    source: CompletedCopySource,
    /// The selected item's own path, which the links below it are counted from.
    path: std::path::PathBuf,
    failed: u64,
    skipped: u64,
}
#[derive(Default)]
struct NativeRoots {
    directories: usize,
    has_unidentified_source: bool,
    has_unidentified_directory: bool,
}
impl NativeRoots {
    fn observe(&mut self, source: &dyn TransferSource) {
        let unidentified = source.requires_copy_directory_guard();
        self.has_unidentified_source |= unidentified;
        if source.entry().item.kind == EntryKind::Directory && copy_binding(source).is_some() {
            self.directories += 1;
            self.has_unidentified_directory |= unidentified;
        }
    }
}
struct EntryWork {
    removal: EntryRemoval,
    entry: TransferEntry,
    /// Where progress shows this entry (`TransferSource::display_path`).
    shown: PathBuf,
    native_identity: Option<TransferIdentity>,
    unidentified_source: bool,
    source: Option<Box<dyn TransferSource>>,
    copy: Option<VerifiedFileCopy>,
    link: Option<link_job::LinkCopy>,
    destination: Arc<dyn TransferDirectory>,
    name: OsString,
    target: Option<Arc<dyn TransferTarget>>,
    consent: Option<Consent>,
    replacement_prepared: bool,
    native_fallback: bool,
    move_preflight_done: bool,
    /// The last attempt failed while a Move took or checked the source, before any
    /// copying, so its failure is not reported as creating a destination folder.
    source_move_failed: bool,
    force_prompt: bool,
    /// The source file's times and attributes, read before its first byte.
    preserved: preserve_job::Preserved,
    uncarried: preserve_job::Uncarried,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Consent {
    Replace,
    Merge,
}
impl EntryWork {
    fn new(
        source: Box<dyn TransferSource>,
        destination: Arc<dyn TransferDirectory>,
        name: OsString,
        removal: EntryRemoval,
    ) -> Self {
        Self {
            removal,
            entry: source.entry().clone(),
            shown: source
                .display_path()
                .unwrap_or(&source.entry().item.path)
                .to_path_buf(),
            native_identity: source.native_identity(),
            unidentified_source: source.requires_copy_directory_guard(),
            source: Some(source),
            copy: None,
            link: None,
            destination,
            name,
            target: None,
            consent: None,
            replacement_prepared: false,
            native_fallback: false,
            move_preflight_done: false,
            source_move_failed: false,
            force_prompt: false,
            preserved: None,
            uncarried: preserve_job::Uncarried::default(),
        }
    }

    fn native_identity(&self) -> Option<TransferIdentity> {
        self.native_identity
    }
    fn entry(&self) -> &TransferEntry {
        &self.entry
    }
}

pub(super) struct Job {
    retirement_witness: Option<crate::transfer_composition::TransferRetirementWitness>,
    /// Formats only the two entries of a displayed conflict prompt. The native
    /// adapters report raw times for every enumerated or inspected entry.
    locale: Option<crate::transfer_composition::QualifiedLocaleInstallation>,
    status: Status,
    progress: CopyProgress,
    tracker: Arc<Mutex<Tracker>>,
    pass_ids: crate::operation_throughput::PassIds,
    finish_started: bool,
    namespace_busy: Option<crate::copy_namespace::Blockers>,
    /// The last final-name operation of the current entry step (publication, replacement
    /// binding, directory creation, native rename) failed with `AlreadyExists`.
    final_name_collision: bool,
    cancel: Cancellation,
    destination: Arc<dyn TransferDirectory>,
    roots: VecDeque<Box<dyn TransferSource>>,
    /// The namespace claim's count of `roots` not taken yet: the job's close probes only
    /// the pins of the roots it took (`copy_namespace::Claim::revalidate_before_close`).
    unstarted: Option<crate::copy_namespace::Unstarted>,
    /// The items of a selection too large to prepare before the job starts, which the
    /// job takes one at a time after `roots` (`streamed`).
    streamed: Option<streamed::StreamedRoots>,
    /// A conflict's target that waits until every streamed item's identity is read
    /// (`Job::identities_ready`); `current` holds its entry meanwhile.
    awaiting_identities: Option<TransferEntry>,
    protected_roots: HashSet<TransferIdentity>,
    native_roots: NativeRoots,
    stack: Vec<Frame>,
    /// The name of a child that the top folder's enumeration reached but could not
    /// open (or, in a Move, prepare for Move), while its failure waits for a decision
    /// (`failures::Context::Child`).
    failed_child: Option<OsString>,
    /// The child that Retry opened again; the top folder's enumeration takes it next.
    reopened_child: Option<Box<dyn TransferSource>>,
    /// The Move child that Retry prepared again; the top folder takes it next.
    reprepared_child: Option<PreparedTransferMoveEntry>,
    current: Option<EntryWork>,
    conflict: Option<CopyConflict>,
    failure: Option<CopyFailure>,
    failure_context: failures::Context,
    /// An uncertain commit or cleanup, already recorded, that the job asks about before
    /// its next step and while that question waits (`failures::Context::Committed`).
    committed: Option<failures::Committed>,
    /// An item copied without all of its times or attributes, which the job asks about
    /// before its next step (`failures::Context::Warning`).
    warning: Option<failures::Committed>,
    archive_publication: Option<archive_durability::Pending>,
    archive_lookahead: Option<archive_lookahead::Next>,
    /// `TransferMetadataPolicy::PreserveTimesAndAttributes`, frozen with the request.
    preserve: bool,
    /// The dialog's switches (`TransferExtras`), frozen with the request.
    extras: TransferExtras,
    /// `CopyChoice::Accept { all: true }`: later files lose what they cannot carry
    /// without asking.
    uncarried_all: bool,
    /// The name the only root's copy takes instead of its own (`set_root_name`).
    root_name: Option<OsString>,
    /// The name mask every root's copy takes its name through (`set_root_mask`).
    root_mask: Option<String>,
    skipped_errors: HashSet<failures::Scope>,
    halt: bool,
    decision: Option<CopyChoice>,
    version: u64,
    skip_all: bool,
    replace_all: bool,
    merge_all: bool,
    move_work: Option<move_job::MoveWork>,
    metadata: Option<metadata_job::MetadataWork>,
    verification: TransferVerification,
    links: CopyLinkPolicy,
    work_budget: work_budget::Budget,
    active_root: Option<RootCompletion>,
    completed_root: Option<CompletedCopySource>,
    // Native sources, captures and cleanup authority close before
    // the provider registration and shared capture permit are released.
    drop_retention: Option<Arc<crate::drag_drop::Retention>>,
    drop_completions: Option<Arc<HashMap<std::path::PathBuf, TreeCopyOccurrence>>>,
    // Last: cleanup-bearing link work retains the admitted Copy I/O guard
    // through actual cleanup and every stage/source/provider destruction.
    link_retirement: Arc<link_job::LinkRetirement>,
}
/// The longest one call of `Job::steps` continues an entry before it returns to the copy
/// actor. A small file's steps take well under it, so they cost one blocking hop instead
/// of 6-8 (WIN-8); a large file's chunks still return to the actor every 5 ms. Cancel and
/// pause end a call at the next step boundary, so the limit adds nothing to their latency;
/// what it bounds is how long one job keeps the disk slot before the actor checks it.
const STEP_BUDGET: std::time::Duration = std::time::Duration::from_millis(5);

#[cfg(test)]
thread_local! {
    /// Steps `Job::step` began on this thread, for the tests of `Job::steps`.
    pub(super) static STEPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The copy actor's wait for its job's blocking calls (`Job::steps`). Dropped with the
/// actor, or by its abort, it ends a running batch after the step in flight; a batch
/// that begins later runs no step, and the job starts none (`is_awaited`).
pub(super) struct Awaited(Arc<std::sync::atomic::AtomicBool>);
impl Awaited {
    pub(super) fn new() -> Self {
        Self(Arc::new(std::sync::atomic::AtomicBool::new(true)))
    }
    /// The flag a blocking call checks before each step.
    pub(super) fn flag(&self) -> Arc<std::sync::atomic::AtomicBool> {
        self.0.clone()
    }
    /// False once either twin is dropped: the actor no longer awaits the job's calls.
    pub(super) fn is_awaited(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Acquire)
    }
    /// A second guard on the same flag; whichever is dropped first ends the batch. The
    /// copy actor keeps one for each job it runs: its abort drops the jobs' tasks only
    /// later, when the runtime gets to them, while a batch could go on stepping.
    pub(super) fn twin(&self) -> Self {
        Self(self.0.clone())
    }
    /// Whether anything besides this guard still holds the flag (a running job).
    pub(super) fn is_shared(&self) -> bool {
        Arc::strong_count(&self.0) > 1
    }
}
impl Drop for Awaited {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Release);
    }
}

impl Job {
    pub(super) fn set_retirement_witness(
        &mut self,
        witness: crate::transfer_composition::TransferRetirementWitness,
    ) {
        self.retirement_witness = Some(witness);
    }
    pub(super) fn retirement_is_checked(&self) -> bool {
        self.retirement_witness.is_some()
    }
    pub(super) fn set_locale(
        &mut self,
        locale: crate::transfer_composition::QualifiedLocaleInstallation,
    ) {
        self.locale = Some(locale);
    }
    pub(super) fn set_drop_completions(
        &mut self,
        completions: Arc<HashMap<std::path::PathBuf, TreeCopyOccurrence>>,
    ) {
        self.drop_completions = Some(completions);
    }
    pub(super) fn take_drop_retention(&mut self) -> Option<Arc<crate::drag_drop::Retention>> {
        self.drop_retention.take()
    }
    pub(super) fn set_verification(&mut self, verification: TransferVerification) {
        self.verification = verification;
        self.progress.verification = verification;
    }

    /// The only root's copy takes `name` instead of its own name. Preparation sets it
    /// once it has seen that there is one root and it is not a folder.
    pub(super) fn set_root_name(&mut self, name: Option<OsString>) {
        self.root_name = name;
    }

    /// Every root's copy takes the name `mask` makes of its own name
    /// (`midnight_core::masked_name`).
    pub(super) fn set_root_mask(&mut self, mask: Option<String>) {
        self.root_mask = mask;
    }

    /// The name the copy of the root `path` (named `name`) takes in `destination`: its
    /// own, the one new name, or the one its mask makes. An error leaves the root out: a
    /// mask that makes no name, or a name that is the root itself (the same file in the
    /// same folder), which nothing may copy over or move onto.
    fn root_target_name(
        &self,
        path: &Path,
        name: &OsStr,
        destination: &Path,
    ) -> Result<OsString, FsError> {
        let made = match (&self.root_name, &self.root_mask) {
            (Some(new), _) => new.clone(),
            (None, Some(mask)) => midnight_core::masked_name(mask, name).ok_or_else(|| {
                error(
                    path,
                    io::ErrorKind::InvalidInput,
                    &format!(
                        "The name mask \u{201c}{mask}\u{201d} makes no file name of this \
                         item's name; it was left as it is."
                    ),
                )
            })?,
            (None, None) => return Ok(name.to_owned()),
        };
        let moved = self.progress.intent == TransferIntent::Move;
        if midnight_core::is_the_source_itself(destination, &made, path, moved) {
            return Err(error(
                path,
                io::ErrorKind::AlreadyExists,
                "The new name is the item's own name in its own folder; it was left as it is.",
            ));
        }
        Ok(made)
    }

    pub(super) fn attach_tracker(&mut self, tracker: Arc<Mutex<Tracker>>) {
        self.tracker = tracker;
    }

    /// From now on, keep the namespace claim's count of the roots this job has not taken.
    pub(super) fn report_unstarted(&mut self, unstarted: crate::copy_namespace::Unstarted) {
        unstarted.set(self.unstarted_roots());
        self.unstarted = Some(unstarted);
    }

    fn start_verification_pass(&mut self) -> Result<(), FsError> {
        self.progress.verification_pass_id = self.pass_ids.next().map_err(|message| {
            error(
                &self.progress.destination_directory,
                io::ErrorKind::InvalidData,
                message,
            )
        })?;
        Ok(())
    }

    pub(super) fn accept_decision(&mut self, decision: CopyDecision) -> bool {
        let conflict = self.conflict.as_ref().is_some_and(|conflict| {
            conflict.id == decision.id
                && conflict.version == decision.version
                && match decision.choice {
                    CopyChoice::Retry => {
                        self.links.recreates_links()
                            && self.move_work.is_none()
                            && self
                                .current
                                .as_ref()
                                .is_some_and(|work| link_job::is_link_kind(work.entry.item.kind))
                    }
                    CopyChoice::SkipAllErrors | CopyChoice::Accept { .. } => false,
                    CopyChoice::ReplaceRecoverable { .. } => conflict.can_replace,
                    CopyChoice::Merge { .. } => conflict.can_merge,
                    _ => true,
                }
        });
        let failure = self.failure.as_ref().is_some_and(|failure| {
            failure.id == decision.id
                && failure.version == decision.version
                && match decision.choice {
                    CopyChoice::Retry => failure.can_retry,
                    CopyChoice::Skip | CopyChoice::SkipAllErrors => failure.can_skip,
                    CopyChoice::Accept { .. } => failure.stage == CopyErrorStage::LosingData,
                    CopyChoice::Cancel => true,
                    _ => false,
                }
        });
        if conflict || failure {
            self.decision = Some(decision.choice);
            true
        } else {
            false
        }
    }

    /// Set when granted peers' namespace refused this step's change before any mutation:
    /// the work is retained, and the async owner repeats the step once a refusing peer
    /// changes (or is removed) instead of asking the user.
    pub(super) fn take_namespace_busy(&mut self) -> Option<crate::copy_namespace::Blockers> {
        self.namespace_busy.take()
    }
    /// Steps of the current entry for at most `STEP_BUDGET`, while `awaited` holds: the
    /// copy actor runs each call on a blocking worker and checks pause, Cancel and the
    /// disk slot between calls, so a small file's 6-8 quick steps take one hop instead
    /// of one each (WIN-8). Returns at every boundary the actor acts on, as each step
    /// does, and after the step in flight once the actor no longer awaits the call
    /// (`awaited` cleared when it is dropped or aborted), as a single step would. A call
    /// that begins after that runs no step at all.
    pub(super) fn steps(&mut self, awaited: &std::sync::atomic::AtomicBool) -> Step {
        self.steps_within(awaited, STEP_BUDGET)
    }
    /// `steps` with another time limit: the tests of its boundaries use one that no
    /// batch reaches, so that only the boundaries end it.
    pub(super) fn steps_within(
        &mut self,
        awaited: &std::sync::atomic::AtomicBool,
        budget: std::time::Duration,
    ) -> Step {
        let started = std::time::Instant::now();
        let awaits = || awaited.load(std::sync::atomic::Ordering::Acquire);
        // Checked before the first step too: nothing begins after the actor's abort.
        if !awaits() {
            return Step::Continue;
        }
        let mut lookahead = started;
        loop {
            let was_pending = self.archive_publication.is_some();
            let step = self.step_with_directory_sync(true);
            let pending = self.archive_publication.is_some();
            if pending && !was_pending {
                lookahead = std::time::Instant::now();
            }
            // One publication can wait for the next file's stage sync. Every return
            // to the actor still confirms it, including pause, abort and conflict.
            let batch_ended = if pending && self.warning.is_none() {
                lookahead.elapsed() >= budget
            } else {
                self.current.is_none() || started.elapsed() >= budget
            };
            if !matches!(step, Step::Continue)
                || self.completed_root.is_some()
                || self.namespace_busy.is_some()
                || self.cancel.is_cancelled()
                || self.cancel.pause_requested()
                || !awaits()
                || batch_ended
            {
                if pending {
                    let saved = self.confirm_archive_publication();
                    self.store_progress();
                    if !saved {
                        return Step::Done;
                    }
                }
                return step;
            }
        }
    }

    #[cfg(test)]
    pub(super) fn step(&mut self) -> Step {
        self.step_with_directory_sync(false)
    }

    fn step_with_directory_sync(&mut self, allow_deferred: bool) -> Step {
        #[cfg(test)]
        STEPS.with(|steps| steps.set(steps.get() + 1));
        crate::copy_namespace::clear_peer_refusal();
        self.namespace_busy = None;
        let step = self.advance(allow_deferred);
        // Completion is a root boundary, never an inferred percentage. In Move,
        // pending proof/finalization work must finish before reporting success.
        if self.current.is_none()
            && self.stack.is_empty()
            && self
                .move_work
                .as_ref()
                .is_none_or(|work| !work.has_pending())
            && let Some(root) = self.active_root.take()
            && root.failed == self.progress.failed
            && root.skipped == self.progress.skipped
        {
            self.progress.completed_roots += 1;
            self.completed_root = Some(root.source);
        }
        self.progress.state = if self.cancel.is_cancelled() {
            CopyOperationState::CancelRequested
        } else {
            CopyOperationState::Running
        };
        self.store_progress();
        step
    }

    fn store_progress(&mut self) {
        if let Some(work) = &self.current {
            // Reuse both path buffers across blocks. A retry or renamed
            // destination must still publish the current spelling.
            self.progress
                .current_path
                .get_or_insert_default()
                .clone_from(&work.shown);
            let destination = self.progress.current_destination.get_or_insert_default();
            work.destination.path().clone_into(destination);
            destination.push(&work.name);
        } else {
            self.progress.current_destination = None;
        }
        // Derive both fields from the same retained work item. Skip, Retry, native
        // rename and terminal cleanup cannot leave bytes associated with another path.
        self.progress.current_file_size = self
            .current
            .as_ref()
            .and_then(|work| work.copy.as_ref().and(work.entry.item.metadata.size));
        self.progress.current_file_copied = self
            .current
            .as_ref()
            .and_then(|work| work.copy.as_ref())
            .map_or(0, VerifiedFileCopy::copied_bytes);
        self.progress.current_file_verified = self
            .current
            .as_ref()
            .and_then(|work| work.copy.as_ref())
            .map_or(0, VerifiedFileCopy::verified_bytes);
        self.check_discovery_progress();
        let proof_credit = self
            .move_work
            .as_ref()
            .map_or(Some(0), |work| work.active_proof_credit(self.verification));
        self.progress.remaining_work = self.work_budget.remaining(&self.progress, proof_credit);
        let mut status = self.status.lock().unwrap_or_else(|e| e.into_inner());
        self.progress.throughput = status.throughput.clone();
        self.progress.wait_reason = status.wait_reason;
        self.progress.pause_requested = self.cancel.pause_requested();
        self.progress.paused = self.cancel.is_paused();
        if self.cancel.is_cancelled() {
            self.progress.state = CopyOperationState::CancelRequested;
            crate::operation_throughput::stop(&mut self.progress.throughput);
        }
        // Actor ticks and worker boundaries share one sampler and one lock order.
        self.tracker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .verification(&mut self.progress);
        *status = self.progress.clone();
    }
    pub(super) fn take_completed_root(&mut self) -> Option<CompletedCopySource> {
        self.completed_root.take()
    }
    fn advance(&mut self, allow_deferred: bool) -> Step {
        if self.cancel.is_cancelled() {
            return Step::Done;
        }
        if self.failure.is_some() {
            return self.advance_failure();
        }
        if self.committed.is_some() {
            return self.wait_for_committed();
        }
        if self.warning.is_some() {
            return self.wait_for_warning();
        }
        if let Some(choice) = self.decision.take() {
            let conflict = self.conflict.take();
            if conflict.is_some() {
                // The conflict prompt is answered; its text must not outlive it.
                self.progress.message.clear();
            }
            match choice {
                CopyChoice::Retry | CopyChoice::SkipAllErrors | CopyChoice::Accept { .. } => {
                    return Step::Continue;
                }
                CopyChoice::Cancel => {
                    self.cancel.cancel();
                    return Step::Done;
                }
                CopyChoice::Skip | CopyChoice::SkipAll => {
                    self.skip_all |= matches!(choice, CopyChoice::SkipAll);
                    self.skip_current();
                    return Step::Continue;
                }
                CopyChoice::ReplaceRecoverable { all } | CopyChoice::Merge { all } => {
                    let consent = if matches!(choice, CopyChoice::Merge { .. }) {
                        Consent::Merge
                    } else {
                        Consent::Replace
                    };
                    let allowed = conflict.is_some_and(|value| match consent {
                        Consent::Replace => value.can_replace,
                        Consent::Merge => value.can_merge,
                    });
                    if !allowed {
                        self.record(error(
                            &self.progress.destination_directory,
                            io::ErrorKind::Unsupported,
                            "This conflict action is unavailable.",
                        ));
                        self.drop_current();
                        return Step::Continue;
                    }
                    let Some(work) = self.current.take() else {
                        return Step::Continue;
                    };
                    let mut work = ownership::Armed::new(work);
                    if work
                        .target
                        .as_ref()
                        .is_none_or(|target| target.revalidate(&self.cancel).is_err())
                    {
                        return self.refresh_conflict(work.into_inner());
                    }
                    work.consent = Some(consent);
                    work.replacement_prepared = false;
                    work.force_prompt = false;
                    match consent {
                        Consent::Replace => self.replace_all |= all,
                        Consent::Merge => self.merge_all |= all,
                    }
                    self.current = Some(work.into_inner());
                }
                CopyChoice::Rename(name) => {
                    let valid = input::is_plain_basename(&name);
                    // The destination decides which basenames it can represent (Windows:
                    // reserved names, ':' or trailing dots; every platform: overlong
                    // names). Probe before accepting, so a typo never reaches
                    // publication of a verified stage.
                    let refused = if valid {
                        self.current.as_ref().and_then(|work| {
                            match work.destination.inspect(&name, &self.cancel) {
                                Err(error)
                                    if matches!(
                                        error.kind,
                                        io::ErrorKind::InvalidInput
                                            | io::ErrorKind::InvalidFilename
                                    ) =>
                                {
                                    Some(error.message)
                                }
                                _ => None,
                            }
                        })
                    } else {
                        Some("Enter one native basename without dot or path components.".into())
                    };
                    if let Some(reason) = refused {
                        // Keep the entry (and any verified stage) and ask again.
                        if let Some(mut again) = conflict
                            && let Some(version) = self.version.checked_add(1)
                        {
                            self.version = version;
                            again.version = version;
                            self.progress.message = format!(
                                "The name {} cannot be used here: {reason} Choose another name or action.",
                                Path::new(&name).display()
                            );
                            self.conflict = Some(again.clone());
                            return Step::Conflict(Arc::new(again));
                        }
                        self.record(error(
                            &self.progress.destination_directory,
                            io::ErrorKind::InvalidInput,
                            &reason,
                        ));
                        self.drop_current();
                        return Step::Continue;
                    }
                    if let Some(work) = self.current.as_mut() {
                        work.name = name;
                        work.target = None;
                        work.consent = None;
                        work.replacement_prepared = false;
                    }
                }
            }
        }
        if let Some(conflict) = &self.conflict {
            return Step::Conflict(Arc::new(conflict.clone()));
        }
        if self.halt {
            return Step::Done;
        }
        if let Some(target) = self.awaiting_identities.take()
            && let Some(work) = self.current.take()
        {
            return self.wait_for_conflict(work, target);
        }
        let verifying = self
            .current
            .as_ref()
            .and_then(|work| work.copy.as_ref())
            .is_some_and(|copy| copy.phase() == CopyPhase::Verifying);
        if verifying && self.sync_archive_sibling() {
            return Step::Continue;
        }
        if let Some(work) = self.current.take() {
            return self.process(work, allow_deferred);
        }
        if self
            .move_work
            .as_ref()
            .is_some_and(move_job::MoveWork::has_pending)
            || (self.move_work.is_some() && !self.roots_left() && self.stack.is_empty())
        {
            return self.advance_move();
        }
        if let Some(step) = self.resume_archive_sibling(allow_deferred) {
            return step;
        }
        let cached_child = self.take_archive_child();
        self.progress.phase = CopyOperationPhase::Planning;
        self.progress.current_path = None;
        let next = if let Some(frame) = self.stack.last_mut() {
            let next = if frame.enumeration_complete {
                Ok(None)
            } else if frame.removal == EntryRemoval::Ordinary {
                let move_work = self.move_work.as_mut().expect("ordinary Move frame");
                // Retry prepared the child whose failure paused this folder again.
                let child = match self.reprepared_child.take() {
                    Some(prepared) => Ok(Some(Ok(prepared))),
                    None => frame
                        .source
                        .next_move_child_or_failure(self.links, &self.cancel),
                };
                child.and_then(|child| match child {
                    None => Ok(None),
                    // A child that cannot be prepared for Move fails alone; the folder's
                    // own failures (`Err`) still end its enumeration.
                    Some(Err(failed)) => Ok(Some(Err(failed))),
                    Some(Ok(prepared)) => {
                        if !self.links.materializes_directory_links()
                            && matches!(&prepared, PreparedTransferMoveEntry::DirectoryLink { .. })
                        {
                            return Err(error(
                                &frame.source.entry().item.path,
                                io::ErrorKind::InvalidData,
                                "Provider offered link removal without an explicit policy.",
                            ));
                        }
                        move_work
                            .admit_entry(prepared, &frame.source.entry().item.path, &self.cancel)
                            .map(|child| Some(Ok(child)))
                    }
                })
            } else {
                // Retry opened the child whose failure paused this folder again.
                let child = cached_child.unwrap_or_else(|| match self.reopened_child.take() {
                    Some(source) => Ok(Some(Ok(source))),
                    None => frame.source.next_child_or_failure(&self.cancel),
                });
                child.and_then(|child| match child {
                    None => Ok(None),
                    Some(Err(failed)) => Ok(Some(Err(failed))),
                    Some(Ok(source)) => {
                        // Followed contents use Copy readers and cannot produce Move
                        // captures, even if an ordinary provider could grant them.
                        if let Some(move_work) = self.move_work.as_mut() {
                            move_work
                                .admit_projected_child(&*source, &frame.source.entry().item.path)?;
                        }
                        Ok(Some(Ok((source, EntryRemoval::Copy))))
                    }
                })
            };
            match next {
                Ok(Some(Ok((source, removal)))) => {
                    Some((source, frame.destination.clone(), removal))
                }
                // Only this child pauses; Skip continues with the next one.
                Ok(Some(Err(failed))) => {
                    self.failed_child = Some(failed.name);
                    return self.wait_for_failure(failed.error, failures::Context::Child);
                }
                Ok(None) => {
                    if !self.confirm_archive_publication() {
                        return Step::Done;
                    }
                    // Removal retries must not advance an already consumed iterator.
                    // This remains true even if its provider is not fused after EOF.
                    self.stack
                        .last_mut()
                        .expect("completed traversal frame")
                        .enumeration_complete = true;
                    let frame = self.stack.last().expect("completed traversal frame");
                    let mode = frame.removal;
                    let completed_before = (frame.failed_before, frame.skipped_before);
                    let retaining = frame.retain_source
                        || matches!(mode, EntryRemoval::DirectoryLink(_))
                            && completed_before != (self.progress.failed, self.progress.skipped);
                    // The emptied folder's removal, counted once this frame is dropped.
                    let mut removal = None;
                    if mode != EntryRemoval::Copy
                        && let Some(move_work) = self.move_work.take()
                    {
                        let mut move_work = ownership::Armed::new(move_work);
                        let entry = frame.source.entry().clone();
                        let result = if retaining {
                            move_work.discard_entry(mode, entry.identity)
                        } else {
                            frame
                                .source
                                .revalidate(&self.cancel)
                                .and_then(|()| frame.destination.revalidate(&self.cancel))
                                .and_then(|()| match mode {
                                    EntryRemoval::Ordinary => move_work
                                        .remove_directory(&entry, self)
                                        .map(|removed| removal = Some(removed)),
                                    EntryRemoval::DirectoryLink(original) => {
                                        move_work.remove_materialized_link(original, &entry, self)
                                    }
                                    EntryRemoval::Copy => {
                                        unreachable!("read-only directory has no removal")
                                    }
                                })
                        };
                        self.move_work = Some(move_work.into_inner());
                        if let Err(error) = result {
                            if retaining {
                                self.record(error);
                                return Step::Done;
                            }
                            // The exhausted frame stays on the stack, so the next step
                            // repeats exactly this removal.
                            let error = match self.peer_refusal(&error) {
                                Refused::Retry(blockers) => {
                                    self.namespace_busy = Some(blockers);
                                    return Step::Continue;
                                }
                                Refused::Report(refused) => refused,
                                Refused::No => error,
                            };
                            return self
                                .wait_for_failure(error, failures::Context::DirectoryRemoval);
                        }
                    }
                    // A folder this copy created stayed private while its contents were
                    // written; now it gets the source folder's permissions, or those of
                    // any new folder (0777 before the umask) for a source without them.
                    let frame = self.stack.last().expect("completed traversal frame");
                    let mode = frame.source.entry().item.metadata.unix_mode;
                    if let Err(error) = frame
                        .destination
                        .set_published_permissions(mode.unwrap_or(0o777), &self.cancel)
                    {
                        self.record_decided_error(error);
                    }
                    // The job stages nothing more in this folder.
                    let frame = self.stack.last().expect("completed traversal frame");
                    if let Err(error) = frame.destination.finish_staging() {
                        self.record_cleanup_error(error);
                    }
                    // Nothing the job does changes the folder after this.
                    self.preserve_folder();
                    if completed_before == (self.progress.failed, self.progress.skipped) {
                        self.progress.completed_directories += 1;
                    }
                    // The frame's source holds the folder's own handle: Windows removes
                    // a folder by delete disposition only once it is dropped here.
                    self.stack.pop();
                    if let Some(removal) = removal {
                        removal.count(&mut self.progress);
                    }
                    return Step::Continue;
                }
                Err(error) => {
                    return self.wait_for_failure(error, failures::Context::Enumeration);
                }
            }
        } else {
            let taken = match self.roots.pop_front() {
                Some(source) => Some(source),
                None => match self.take_streamed_root() {
                    streamed::Taken::Root(source) => Some(source),
                    streamed::Taken::Done => None,
                    streamed::Taken::Waiting | streamed::Taken::Repeated => {
                        return Step::Continue;
                    }
                    streamed::Taken::Failed(error) => {
                        return self.wait_for_failure(error, failures::Context::Root);
                    }
                },
            };
            taken.map(|source| {
                // Streamed items not taken yet are unstarted too (`unstarted_roots`).
                let remaining = self.unstarted_roots();
                if let Some(unstarted) = &self.unstarted {
                    unstarted.set(remaining);
                }
                self.active_root = Some(RootCompletion {
                    source: source
                        .tree_copy_occurrence()
                        .or_else(|| {
                            self.drop_completions
                                .as_ref()?
                                .get(&source.entry().item.path)
                                .copied()
                        })
                        .map_or_else(
                            || {
                                source.virtual_identity().map_or_else(
                                    || {
                                        CompletedCopySource::Native(
                                            source.entry().item.path.clone(),
                                        )
                                    },
                                    CompletedCopySource::Archive,
                                )
                            },
                            CompletedCopySource::Tree,
                        ),
                    path: source.entry().item.path.clone(),
                    failed: self.progress.failed,
                    skipped: self.progress.skipped,
                });
                let removal = self
                    .move_work
                    .as_ref()
                    .map_or(EntryRemoval::Copy, |work| work.entry_removal(&*source));
                (source, self.destination.clone(), removal)
            })
        };
        let Some((source, destination, removal)) = next else {
            return self.advance_move();
        };
        let path = &source.entry().item.path;
        let Some(name) = path.file_name() else {
            self.record(error(
                path,
                io::ErrorKind::InvalidInput,
                "A source basename is required.",
            ));
            return Step::Continue;
        };
        // A root copied under a name of its own (preparation admitted only one root) or
        // through a name mask. Only a selected item (no folder is open) takes the new
        // name; what a copied folder holds keeps its names. A root that cannot take it
        // is skipped as the user's Skip would, below.
        let (name, refused) = if self.stack.is_empty() {
            match self.root_target_name(path, name, destination.path()) {
                Ok(name) => (name, None),
                Err(error) => (name.to_owned(), Some(error)),
            }
        } else {
            (name.to_owned(), None)
        };
        self.current = Some(EntryWork::new(source, destination, name, removal));
        if let Some(error) = refused {
            // Left where it is: a Move releases it as for any skipped item.
            self.record_decided_error(error);
            self.skip_current();
        }
        Step::Continue
    }

    fn process(&mut self, work: EntryWork, allow_deferred: bool) -> Step {
        let mut work = ownership::Armed::new(work);
        if work.entry.item.kind != EntryKind::File && !self.confirm_archive_publication() {
            self.current = Some(work.into_inner());
            return Step::Done;
        }
        self.progress
            .current_path
            .get_or_insert_default()
            .clone_from(&work.shown);
        self.final_name_collision = false;
        let result = if work.link.is_some() {
            self.link_step(&mut work)
        } else if work.copy.is_some() {
            self.copy_step(&mut work, allow_deferred)
        } else {
            self.prepare_entry(&mut work)
        };
        match result {
            Ok(Action::Keep) => {
                self.current = Some(work.into_inner());
                Step::Continue
            }
            Ok(Action::Done) => {
                drop(work.into_inner());
                Step::Continue
            }
            Ok(Action::Directory(destination, preserved)) => {
                self.stack.push(Frame {
                    removal: work.removal,
                    source: work.source.take().expect("directory source"),
                    destination,
                    retain_source: false,
                    enumeration_complete: false,
                    failed_before: self.progress.failed,
                    skipped_before: self.progress.skipped,
                    preserved,
                });
                drop(work.into_inner());
                Step::Continue
            }
            Ok(Action::Conflict(target)) => self.wait_for_conflict(work.into_inner(), target),
            Err(failure) => {
                // A refused change is never a late collision: repeat it automatically,
                // or report it as an ordinary failure when it cannot be repeated.
                match self.peer_refusal(&failure) {
                    Refused::Retry(blockers) => {
                        let resumed = self.resume_refused_entry(&mut work);
                        self.current = Some(work.into_inner());
                        if resumed {
                            self.namespace_busy = Some(blockers);
                            return Step::Continue;
                        }
                        return self.wait_for_failure(failure, failures::Context::Entry);
                    }
                    Refused::Report(error) => {
                        self.current = Some(work.into_inner());
                        return self.wait_for_failure(error, failures::Context::Entry);
                    }
                    Refused::No => {}
                }
                // Only the user's final name can collide late. Any other AlreadyExists
                // (a private stage or recovery name) is an ordinary failure, never a
                // silent immediate retry.
                if failure.kind != io::ErrorKind::AlreadyExists
                    || !std::mem::take(&mut self.final_name_collision)
                {
                    self.current = Some(work.into_inner());
                    return self.wait_for_failure(failure, failures::Context::Entry);
                }
                // A late collision needs a new target pin and fresh consent.
                work.consent = None;
                work.replacement_prepared = false;
                work.force_prompt = true;
                match self.observe_target(&mut work) {
                    Ok(Some(target)) => self.wait_for_conflict(work.into_inner(), target),
                    Ok(None) => {
                        self.current = Some(work.into_inner());
                        Step::Continue
                    }
                    Err(error) => {
                        self.current = Some(work.into_inner());
                        self.wait_for_failure(error, failures::Context::Entry)
                    }
                }
            }
        }
    }

    /// Classify a failed step by the namespace refusal its last reservation recorded (see
    /// `copy_namespace::take_peer_refusal`), whatever error kind the adapter reported:
    /// granted peers (opaque, latched or intersecting) refused the change before any
    /// native mutation, so the step can be repeated once one of them changes. A refusal
    /// by a quarantined peer never clears: it becomes the non-retryable restart error.
    fn peer_refusal(&self, failure: &FsError) -> Refused {
        match crate::copy_namespace::take_peer_refusal() {
            None => Refused::No,
            Some(crate::copy_namespace::Refusal::Peer(_)) if self.cancel.is_cancelled() => {
                Refused::Report(failure.clone())
            }
            Some(crate::copy_namespace::Refusal::Peer(blockers)) => Refused::Retry(blockers),
            Some(crate::copy_namespace::Refusal::Quarantined) => {
                Refused::Report(crate::copy_namespace::refused_by_quarantine(&failure.path))
            }
        }
    }
    /// Restore the refused entry's retry checkpoint. The refusal mutated nothing, so this
    /// automatic retry repeats the refused publication, stage or directory creation.
    fn resume_refused_entry(&self, work: &mut EntryWork) -> bool {
        if work.link.as_ref().is_some_and(|link| !link.can_retry()) {
            return false;
        }
        match work.copy.as_mut() {
            Some(copy) if copy.phase() == CopyPhase::Failed => {
                copy.can_retry() && copy.retry(&self.cancel).is_ok()
            }
            _ => true,
        }
    }
    /// A Move source capture refused by peers captured nothing: repeat the capture (the
    /// After proof still rehashes both files before removal). A refused source removal
    /// rebuilds the finalizer through the ordinary rehashing Retry (the proof stays
    /// required after any wait). Other Move phases have no automatic retry checkpoint and
    /// take the ordinary failure path.
    fn resume_refused_move(&mut self) -> Result<bool, FsError> {
        if self
            .move_work
            .as_mut()
            .is_some_and(move_job::MoveWork::resume_refused_capture)
        {
            return Ok(true);
        }
        if !self
            .move_work
            .as_ref()
            .is_some_and(move_job::MoveWork::can_retry)
        {
            return Ok(false);
        }
        let mut work =
            ownership::Armed::new(self.move_work.take().expect("failed move remains owned"));
        let result = work.retry(self);
        self.move_work = Some(work.into_inner());
        result.map(|()| true)
    }
    /// Record that `result` came from an operation on the user's final name; only its
    /// `AlreadyExists` is a late collision that asks for fresh consent.
    fn at_final_name<T>(&mut self, result: Result<T, FsError>) -> Result<T, FsError> {
        self.final_name_collision =
            matches!(&result, Err(error) if error.kind == io::ErrorKind::AlreadyExists);
        result
    }

    fn prepare_entry(&mut self, work: &mut EntryWork) -> Result<Action, FsError> {
        work.source_move_failed = false;
        // A decision can return here only for an entry whose source is still owned; a
        // consumed source (for example after a Move proof) must fail, not panic in the seal.
        work.source
            .as_ref()
            .ok_or_else(|| {
                error(
                    &work.entry.item.path,
                    io::ErrorKind::InvalidInput,
                    "This entry's source was already consumed and cannot be prepared again.",
                )
            })
            .and_then(|source| source.revalidate(&self.cancel))?;
        self.reject_followed_ancestor(work)?;
        // Copy recreates a link from its representation. Move moves the link itself
        // through its own capture (a rename, or a recreation across volumes).
        let link = link_job::is_link_kind(work.entry.item.kind);
        if link && self.move_work.is_none() {
            return self.prepare_link(work);
        }
        // What the job details say about a link that the Move moves as a link, read while
        // the link is still where it was.
        let link_notes = if link {
            let source = work.source.as_ref().expect("unstarted link source");
            let representation = source.link_representation(&self.cancel)?;
            // Across volumes the link is recreated, possibly in another form (a Windows
            // junction for a symbolic link this process may not create): say which.
            let recreated = work
                .native_identity()
                .is_some_and(|source| source.device != work.destination.identity().device);
            let planned = recreated
                .then(|| {
                    work.destination
                        .plan_link(&representation, &self.cancel)
                        .ok()
                        .and_then(|plan| plan.note)
                })
                .flatten();
            self.link_notes(work, source.as_ref(), &representation, planned.as_deref())
        } else {
            Vec::new()
        };
        if work.consent.is_none()
            && let Some(target) = self.observe_target(work)?
        {
            // The provider distinguishes an exact same-name no-op, a case-only
            // rename, and a distinct hard-link alias without inferring from text.
            if work.removal.native_move_identity(work.native_identity()) == Some(target.identity) {
                let moved = self.try_native_move(work);
                work.source_move_failed = moved.is_err();
                if self.at_final_name(moved)? {
                    return Ok(Action::Done);
                }
            }
            return Ok(Action::Conflict(target));
        }
        let moved = self.try_native_move(work);
        work.source_move_failed = moved.is_err();
        if self.at_final_name(moved)? {
            for note in link_notes {
                self.progress.add_note(note);
            }
            return Ok(Action::Done);
        }
        if link {
            // A link has no content to copy and verify; there is no fallback.
            work.source_move_failed = true;
            return Err(error(
                &work.entry.item.path,
                io::ErrorKind::Unsupported,
                "This location cannot move the link itself; the link was left in place.",
            ));
        }
        let prepared_identity = work.native_identity();
        let prepared = self.prepare_move_copy(work);
        work.source_move_failed = prepared.is_err();
        prepared?;
        if prepared_identity != work.native_identity() {
            self.reject_followed_ancestor(work)?;
        }
        let source = work.source.as_ref().expect("unstarted entry source");
        // A source prepared without its read guard opens it now, before anything is
        // created for it in the destination: one that cannot be opened (another program
        // holds it without sharing) leaves no stage or folder behind while its question
        // waits, and Retry comes back here.
        source.open_for_reading(&self.cancel)?;
        // Ask about what the copy would leave behind before anything is staged.
        if source.entry().item.kind == EntryKind::File {
            self.settle_uncarried(work)?;
        }
        let source = work.source.as_ref().expect("unstarted entry source");
        // Before the first byte or the listing, which can change the access time.
        let preserved = self.read_preserved(source.as_ref());
        match source.entry().item.kind {
            EntryKind::Directory => {
                if let Some(identity) = copy_binding(source.as_ref()) {
                    work.destination
                        .reject_source_ancestor(identity, &self.cancel)?;
                }
                let created = work.consent != Some(Consent::Merge);
                let destination = if !created {
                    let target = work.target.as_ref().expect("consented target pin");
                    target.revalidate(&self.cancel)?;
                    let merged = target.open_merge_directory(
                        work.destination.as_ref(),
                        &work.name,
                        source.requires_copy_directory_guard(),
                        &self.cancel,
                    )?;
                    // A nested merge can enter a followed referent belonging
                    // to an active frame or another selected root.
                    if self.links.follows_directory_links() {
                        for identity in self
                            .stack
                            .iter()
                            .filter_map(|frame| copy_binding(frame.source.as_ref()))
                        {
                            merged.reject_source_ancestor(identity, &self.cancel)?;
                        }
                    }
                    for pending in self
                        .roots
                        .iter()
                        .filter(|root| root.entry().item.kind == EntryKind::Directory)
                    {
                        let identity =
                            match (copy_binding(pending.as_ref()), self.move_work.as_mut()) {
                                (Some(identity), _) => Some(identity),
                                (None, Some(moves)) => {
                                    moves.pending_link_identity(pending.as_ref(), &self.cancel)?
                                }
                                (None, None) => None,
                            };
                        if let Some(identity) = identity {
                            merged.reject_source_ancestor(identity, &self.cancel)?;
                        }
                    }
                    self.reject_streamed_ancestors(merged.as_ref())?;
                    merged
                } else {
                    let created = work.destination.create_copy_directory(
                        &work.name,
                        source.requires_copy_directory_guard(),
                        &self.cancel,
                    );
                    let created = self.at_final_name(created)?;
                    self.progress.directories_created += 1;
                    created
                };
                if let Some(identity) = copy_binding(source.as_ref()) {
                    destination.reject_source_ancestor(identity, &self.cancel)?;
                }
                // A merged folder keeps its own times and attributes.
                let mut preserved = preserved.filter(|_| created);
                self.preserve_created_folder(source.as_ref(), destination.as_ref(), &mut preserved);
                Ok(Action::Directory(destination, preserved))
            }
            EntryKind::File => {
                if source.entry().item.metadata.size.is_none() {
                    return Err(error(
                        &source.entry().item.path,
                        io::ErrorKind::InvalidData,
                        "A regular source file with known length is required.",
                    ));
                }
                // Validate optional metadata before consuming a prepared stage/source.
                if let Some(metadata) = self.metadata.as_ref() {
                    metadata
                        .pins
                        .get(&source.entry().identity)
                        .ok_or_else(|| {
                            error(
                                &source.entry().item.path,
                                io::ErrorKind::InvalidData,
                                "Prepared source metadata pin is missing",
                            )
                        })?
                        .revalidate(&self.cancel)?;
                }
                // Reserve before taking a source or creating a cleanup-bearing stage.
                self.start_verification_pass()?;
                let stages_metadata = self.stages_metadata();
                let stage = if work.removal == EntryRemoval::Ordinary
                    && let Some(move_work) = self.move_work.as_mut()
                {
                    let mut stage = if let Some(stage) =
                        move_work.stages.remove(&source.entry().identity)
                    {
                        stage
                    } else if move_work.metadata_policy == TransferMetadataPolicy::ContentOnly {
                        // Staged as Copy stages: in the job's staging folder where the
                        // destination has one (`stage_job_file`).
                        preserve_job::job_stage(stages_metadata, &work.destination, &self.cancel)?
                    } else {
                        work.destination
                            .stage_file_with_metadata(move_work.metadata_policy, &self.cancel)?
                    };
                    if let Err(failure) = stage
                        .rewind_for_validation(&self.cancel)
                        .and_then(|guard| guard.revalidate(&self.cancel))
                    {
                        // Retain this exact owned stage through Retry. Discarding
                        // it here can hide a cleanup refusal and accumulate a new
                        // orphan on every attempt. Skip/Cancel use normal cleanup.
                        move_work.stages.insert(source.entry().identity, stage);
                        return Err(failure);
                    }
                    stage
                } else {
                    if let Some(metadata) = self.metadata.as_mut() {
                        metadata
                            .stages
                            .remove(&source.entry().identity)
                            .ok_or_else(|| {
                                error(
                                    &source.entry().item.path,
                                    io::ErrorKind::InvalidData,
                                    "Prepared metadata stage is missing",
                                )
                            })?
                    } else {
                        preserve_job::job_stage(stages_metadata, &work.destination, &self.cancel)?
                    }
                };
                let source = work.source.take().expect("regular source");
                work.preserved = preserved;
                work.copy = Some(if let Some(metadata) = self.metadata.as_mut() {
                    let pin = metadata
                        .pins
                        .remove(&source.entry().identity)
                        .ok_or_else(|| {
                            error(
                                &source.entry().item.path,
                                io::ErrorKind::InvalidData,
                                "Prepared source metadata pin is missing",
                            )
                        })?;
                    VerifiedFileCopy::new_with_options(source, stage, Some(pin), self.verification)?
                } else {
                    VerifiedFileCopy::new_with_verification(source, stage, self.verification)?
                });
                self.progress.phase = CopyOperationPhase::Copying;
                Ok(Action::Keep)
            }
            _ => Err(error(
                &source.entry().item.path,
                io::ErrorKind::Unsupported,
                "Copying links and special entries is unsupported.",
            )),
        }
    }

    fn copy_step(&mut self, work: &mut EntryWork, allow_deferred: bool) -> Result<Action, FsError> {
        if work.consent == Some(Consent::Replace)
            && (!work.replacement_prepared
                || work
                    .copy
                    .as_ref()
                    .is_some_and(|copy| copy.phase() == CopyPhase::ReadyToPublish))
        {
            let target = work.target.as_ref().expect("consented target pin").clone();
            if target.revalidate(&self.cancel).is_err() {
                work.consent = None;
                work.replacement_prepared = false;
                work.force_prompt = true;
                if let Some(target) = self.observe_target(work)? {
                    return Ok(Action::Conflict(target));
                }
            } else if !work.replacement_prepared {
                let prepared = work
                    .copy
                    .as_mut()
                    .expect("started copy")
                    .prepare_replacement(
                        &work.name,
                        target,
                        TransferReplacementPolicy::RecoverableCurrentEntry,
                        &self.cancel,
                    );
                self.at_final_name(prepared)?;
                work.replacement_prepared = true;
            }
        }
        let copy = work.copy.as_mut().expect("started copy");
        if copy.phase() == CopyPhase::ReadyToPublish {
            self.progress.phase = CopyOperationPhase::Publishing;
            let publication = if work.consent == Some(Consent::Replace) {
                copy.publish_replace(&work.name, &self.cancel)
            } else if allow_deferred && self.can_defer_archive_publication(&work.destination) {
                let deferred = copy.publish_deferred(&work.name, &self.cancel);
                match self.at_final_name(deferred)? {
                    TransferCopyPublication::Pending {
                        path,
                        directory_sync,
                    } => {
                        self.defer_archive_publication(work, path, directory_sync);
                        return Ok(Action::Done);
                    }
                    TransferCopyPublication::Finished(publication) => Ok(publication),
                }
            } else {
                copy.publish(&work.name, &self.cancel)
            };
            let publication = self.at_final_name(publication)?;
            let proof_eligible = matches!(
                &publication,
                TransferPublication::Published(_) | TransferPublication::Replaced { .. }
            );
            // The copy is in place and verified: its times and attributes come last, before
            // a Move's proof reads it. An uncertain publication keeps it as it is.
            if !matches!(publication, TransferPublication::RecoveryRequired { .. }) {
                self.preserve_file(work);
            }
            let completed_before = self.progress.files_completed;
            match publication {
                TransferPublication::Published(_) => self.progress.files_completed += 1,
                TransferPublication::Replaced { recovery, .. } => {
                    self.progress.files_completed += 1;
                    self.record_recovery(recovery.path);
                }
                // An uncertain commit is never repeated. The job asks whether to go on:
                // the file and its recovery data stay where they are, and a Move keeps
                // its source.
                TransferPublication::RecoveryRequired {
                    published,
                    recovery,
                    error,
                } => {
                    if published.is_some() {
                        self.progress.files_completed += 1;
                    }
                    for item in recovery {
                        self.record_recovery(item.path);
                    }
                    let committed = self.committed_entry(work, error, CopyErrorStage::Publishing);
                    self.pause_committed(committed);
                }
                TransferPublication::PublishedDurabilityUnconfirmed { path, mut error } => {
                    // The file was published, so it counts as completed (never as a
                    // Move proof); the unconfirmed durability remains an error.
                    self.progress.files_completed += 1;
                    // A Move keeps this file's source, so "copied" holds for both.
                    error.message = format!(
                        "Copied to {}; durability is unconfirmed: {}",
                        path.display(),
                        error.message
                    );
                    let committed = self.committed_entry(work, error, CopyErrorStage::Publishing);
                    self.pause_committed(committed);
                }
            }
            if self.progress.files_completed > completed_before {
                self.note_uncarried(work);
                self.account_published_bytes(work.entry.item.metadata.size)?;
            }
            if proof_eligible
                && work.removal == EntryRemoval::Ordinary
                && let Some(move_work) = self.move_work.as_mut()
            {
                let proof = work
                    .copy
                    .take()
                    .expect("published copy")
                    .into_published_proof(&self.cancel)?;
                self.protected_roots.insert(proof.destination_identity());
                move_work.proofs.push(proof);
                move_work.published = Some(work.destination.path().join(&work.name));
            }
            // A Move copying what links point to: the file a link pointed to is copied and
            // verified; now only the link goes, never that file.
            if proof_eligible && let EntryRemoval::DirectoryLink(original) = work.removal {
                self.remove_copied_link(original, work);
            }
            return Ok(Action::Done);
        }
        if copy.phase() == CopyPhase::Syncing
            && work.consent.is_none()
            && self.stage_archive_sibling(copy, work.entry.item.metadata.size)?
        {
            return Ok(Action::Keep);
        }
        let before_copy = copy.copied_bytes();
        let before_verify = copy.verified_bytes();
        let syncing = copy.phase() == CopyPhase::Syncing;
        let result = copy.step(&self.cancel);
        self.progress.copied_bytes = self
            .progress
            .copied_bytes
            .checked_add(copy.copied_bytes() - before_copy)
            .ok_or_else(|| {
                error(
                    &self.progress.destination_directory,
                    io::ErrorKind::InvalidData,
                    "Copied byte total overflow.",
                )
            })?;
        self.progress.verified_bytes = self
            .progress
            .verified_bytes
            .checked_add(copy.verified_bytes() - before_verify)
            .ok_or_else(|| {
                error(
                    &self.progress.destination_directory,
                    io::ErrorKind::InvalidData,
                    "Verified byte total overflow.",
                )
            })?;
        if syncing && !self.confirm_archive_publication() {
            if let Err(failure) = result {
                self.record_decided_error(failure);
            }
            return Ok(Action::Keep);
        }
        self.progress.phase = match result? {
            CopyPhase::Copying => CopyOperationPhase::Copying,
            CopyPhase::Syncing => CopyOperationPhase::Syncing,
            CopyPhase::Verifying => CopyOperationPhase::Verifying,
            CopyPhase::ReadyToPublish | CopyPhase::Published => CopyOperationPhase::Publishing,
            CopyPhase::Failed | CopyPhase::RecoveryRequired => {
                return Err(error(
                    &self.progress.destination_directory,
                    io::ErrorKind::InvalidData,
                    "The copy failed verification.",
                ));
            }
        };
        Ok(Action::Keep)
    }

    fn wait_for_conflict(&mut self, work: EntryWork, target: TransferEntry) -> Step {
        // Neither Replace nor Merge may reach a selected item: a streamed selection reads
        // every item's identity first, a slice per step.
        if !self.skip_all && !self.identities_ready() {
            self.current = Some(work);
            self.awaiting_identities = Some(target);
            return Step::Continue;
        }
        self.current = Some(work);
        if self.skip_all {
            self.skip_current();
            return Step::Continue;
        }
        let Some(version) = self.version.checked_add(1) else {
            self.record(error(
                &self.progress.destination_directory,
                io::ErrorKind::InvalidData,
                "Conflict version exhausted.",
            ));
            self.drop_current();
            return Step::Continue;
        };
        self.version = version;
        let work = self.current.as_ref().expect("conflicting entry");
        let capabilities = work.destination.capabilities();
        let native_replacement = work.removal == EntryRemoval::Ordinary
            && !work.native_fallback
            && work.copy.is_none()
            && work.native_identity().is_some_and(|identity| {
                work.destination.supports_native_move_replacement(identity)
            });
        let source_binding = work
            .native_identity()
            .or(work.unidentified_source.then_some(work.entry.identity));
        let distinct = source_binding != Some(target.identity)
            && !self.protected_roots.contains(&target.identity)
            && !self
                .streamed
                .as_ref()
                .is_some_and(|roots| roots.protects(target.identity));
        let guarded = work.target.is_some()
            && distinct
            && self
                .streamed
                .as_ref()
                .is_none_or(|roots| roots.protects_all());
        let target_kind = target.item.kind;
        let source_kind = work.entry().item.kind;
        // A link replaces a file or another link (never a folder): Move by its own
        // native rename or recreation, Copy by a recoverable link publication.
        let replaceable = if link_job::is_link_kind(source_kind) {
            matches!(target_kind, EntryKind::File | EntryKind::Symlink)
                && if self.move_work.is_some() {
                    capabilities.recoverable_replacement || native_replacement
                } else {
                    capabilities.link_replacement
                }
        } else {
            source_kind == EntryKind::File
                && target_kind == EntryKind::File
                && (capabilities.recoverable_replacement || native_replacement)
        };
        let roots = self
            .streamed
            .as_ref()
            .map_or(&self.native_roots, |streamed| &streamed.native_roots);
        let can_merge = guarded
            && capabilities.directory_merge
            && source_kind == EntryKind::Directory
            && target_kind == EntryKind::Directory
            && work.target.as_ref().is_some_and(|pin| {
                if !pin.can_open_merge_directory(work.unidentified_source) {
                    return false;
                }
                let active_native = self
                    .stack
                    .first()
                    .map_or(source_binding.is_some(), |frame| {
                        copy_binding(frame.source.as_ref()).is_some()
                    });
                // The output's sharing guard protects the directory being copied now.
                // A different selected folder would need a reliable ancestry comparison.
                roots.directories <= usize::from(active_native)
                    || (!roots.has_unidentified_directory && pin.can_check_merge_ancestry())
            });
        let mut conflict = CopyConflict {
            id: self.progress.id,
            version,
            source: work.entry().item.clone(),
            target: target.item,
            destination: work.destination.path().join(&work.name),
            // Without an ID, an existing target may be an alias of a selected source.
            can_replace: guarded
                && replaceable
                && !work.unidentified_source
                && !roots.has_unidentified_source,
            can_merge,
        };
        let automatic = !work.force_prompt;
        if automatic && self.replace_all && conflict.can_replace {
            self.conflict = Some(conflict);
            self.decision = Some(CopyChoice::ReplaceRecoverable { all: true });
            return Step::Continue;
        }
        if automatic && self.merge_all && conflict.can_merge {
            self.conflict = Some(conflict);
            self.decision = Some(CopyChoice::Merge { all: true });
            return Step::Continue;
        }
        // Only a prompt the user sees formats its entries' times. The stored copy
        // is the one any re-prompt (refused name, resume) publishes again.
        if let Some(locale) = &self.locale {
            locale.localize(&mut conflict.source);
            locale.localize(&mut conflict.target);
        }
        self.conflict = Some(conflict.clone());
        self.progress.message =
            "The destination exists. Choose how to resolve the conflict.".into();
        Step::Conflict(Arc::new(conflict))
    }
    fn reject_followed_ancestor(&self, work: &EntryWork) -> Result<(), FsError> {
        if self.links.follows_directory_links()
            && work.entry.item.kind == EntryKind::Directory
            && let Some(identity) = work.native_identity()
            && self
                .stack
                .iter()
                .any(|frame| frame.source.native_identity() == Some(identity))
        {
            return Err(error(
                &work.entry.item.path,
                io::ErrorKind::InvalidData,
                "Directory link would revisit an active physical ancestor.",
            ));
        }
        Ok(())
    }

    fn observe_target(&self, work: &mut EntryWork) -> Result<Option<TransferEntry>, FsError> {
        work.target = None;
        match work
            .destination
            .prepare_target_with(&work.name, TRANSFER_REVISIONS, &self.cancel)
        {
            Ok(target) => {
                let entry = target.as_ref().map(|target| target.entry().clone());
                work.target = target;
                Ok(entry)
            }
            Err(failure) if failure.kind == io::ErrorKind::Unsupported => {
                work.destination.inspect(&work.name, &self.cancel)
            }
            Err(failure) => Err(failure),
        }
    }
    fn refresh_conflict(&mut self, work: EntryWork) -> Step {
        let mut work = ownership::Armed::new(work);
        work.consent = None;
        work.replacement_prepared = false;
        work.force_prompt = true;
        match self.observe_target(&mut work) {
            Ok(Some(target)) => self.wait_for_conflict(work.into_inner(), target),
            Ok(None) => {
                self.current = Some(work.into_inner());
                Step::Continue
            }
            Err(failure) => {
                self.current = Some(work.into_inner());
                self.wait_for_failure(failure, failures::Context::Entry)
            }
        }
    }
    /// Removes the link whose target file a Move copied (FollowLinks), once that copy is
    /// verified and published. A removal that fails leaves the link and the copy where
    /// they are; the job asks whether to go on (Skip, Skip all, Cancel).
    fn remove_copied_link(&mut self, original: TransferIdentity, work: &EntryWork) {
        let Some(move_work) = self.move_work.take() else {
            return;
        };
        let mut move_work = ownership::Armed::new(move_work);
        let result = move_work.remove_materialized_link(original, &work.entry, self);
        self.move_work = Some(move_work.into_inner());
        if let Err(error) = result {
            let committed = self.committed_entry(work, error, CopyErrorStage::RemovingSource);
            self.pause_committed(committed);
        }
    }
    /// The path of the selected item the job is in, while it is in one.
    fn active_root_path(&self) -> Option<&Path> {
        self.active_root.as_ref().map(|root| root.path.as_path())
    }
    /// The uncertain commit `error` of `work`'s entry, at `stage`.
    fn committed_entry(
        &self,
        work: &EntryWork,
        error: FsError,
        stage: CopyErrorStage,
    ) -> failures::Committed {
        failures::Committed {
            error,
            stage,
            source: Some(work.entry.item.path.clone()),
            destination: work.destination.path().join(&work.name),
            entry: self
                .move_work
                .is_some()
                .then_some((work.removal, work.entry.identity)),
            // A Move keeps an entry whose publication or cleanup is uncertain.
            leaves_source: true,
        }
    }
    fn record(&mut self, error: FsError) {
        self.halt |= self.move_work.is_some();
        self.record_decided_error(error);
    }
    fn record_decided_error(&mut self, error: FsError) {
        retain_error(&mut self.progress, error, false);
    }
    fn record_cleanup_error(&mut self, error: FsError) {
        self.halt |= self.move_work.is_some();
        retain_error(&mut self.progress, error, true);
    }
    fn record_recovery(&mut self, path: std::path::PathBuf) {
        self.progress.recovery_count += 1;
        if self.progress.recovery_paths.len() < 16 {
            self.progress.recovery_paths.push(path);
        }
    }
    /// Cleans up an entry that the job leaves (Skip, or a refused choice). What remains
    /// is reported with its recovery data; a Move, and a link's stage, then ask whether
    /// to go on instead of ending the job.
    fn cleanup_work(&mut self, work: &mut EntryWork) {
        if let Some(copy) = &mut work.copy
            && let Err(error) = copy.cleanup()
        {
            if self.move_work.is_some() {
                let committed = failures::Committed {
                    entry: None,
                    ..self.committed_entry(work, error, CopyErrorStage::Cleanup)
                };
                self.pause_committed(committed);
            } else {
                self.record_cleanup_error(error);
            }
        }
        if let Some(link) = &mut work.link
            && let Err(failure) = link.cleanup()
        {
            let error = link_job::retain_link_recovery(&mut self.progress, failure);
            let committed = failures::Committed {
                entry: None,
                ..self.committed_entry(work, error, CopyErrorStage::Cleanup)
            };
            self.pause_committed(committed);
        }
    }
    fn drop_current(&mut self) {
        if let Some(work) = self.current.take() {
            let mut work = ownership::Armed::new(work);
            self.cleanup_work(&mut work);
            drop(work.into_inner());
        }
        self.progress.current_path = None;
    }
    fn skip_current(&mut self) {
        if let Some(move_work) = self.move_work.as_mut() {
            for frame in &mut self.stack {
                frame.retain_source = true;
            }
            if let Some(current) = &self.current
                && let Err(error) =
                    move_work.discard_entry(current.removal, current.entry().identity)
            {
                // A stage of the skipped entry that remains; nothing else changed.
                let committed = failures::Committed {
                    entry: None,
                    ..self.committed_entry(current, error, CopyErrorStage::Cleanup)
                };
                self.pause_committed(committed);
            }
        }
        self.drop_current();
        self.progress.skipped += 1;
        self.progress.phase = CopyOperationPhase::Planning;
    }
    pub(super) fn completion(&self) -> Completion {
        Completion {
            status: self.status.clone(),
            cancel: self.cancel.clone(),
            link_diagnostics: self.link_retirement.diagnostics(),
        }
    }
    pub(super) fn finish_abandoned(&mut self) {
        if !self.finish_started {
            self.cancel.cancel();
        }
        self.finish_in_place();
    }
    pub(super) fn finish_in_place(&mut self) {
        if self.finish_started {
            return;
        }
        // A panicking cleanup is never retried; its surrounding Scope retains it.
        self.finish_started = true;
        self.confirm_archive_publication();
        if let Some(failure) = self.failure.take()
            && !matches!(
                self.failure_context,
                failures::Context::Committed | failures::Context::Warning
            )
        {
            self.record_decided_error(failure.error);
        }
        // Its error (or warning) is already recorded.
        self.committed = None;
        self.warning = None;
        // Clean and drop the active native object in the same order as normal
        // disposal. Keep only its diagnostic until the unused stages and Move
        // recovery finish, so they cannot evict the current partial's path.
        let (current_cleanup, current_link_cleanup) =
            self.current.as_mut().map_or((None, None), |work| {
                let file = work.copy.as_mut().and_then(|copy| copy.cleanup().err());
                let link = work.link.as_mut().and_then(|copy| copy.cleanup().err());
                (file, link)
            });
        drop(self.current.take());
        self.cleanup_archive_sibling();
        self.progress.current_path = None;
        // The current copied-file owner is gone; later metadata/Move cleanup
        // must not keep sampling that completed attempt as a live file.
        self.store_progress();
        if let Some(metadata) = self.metadata.as_mut() {
            for failure in metadata.cleanup() {
                self.record_cleanup_error(failure);
            }
        }
        if let Some(move_work) = self.move_work.take() {
            let mut move_work = ownership::Armed::new(move_work);
            for error in move_work.cleanup(self) {
                self.record_cleanup_error(error);
            }
            drop(move_work.into_inner());
        }
        // The unpublished stages are gone: remove the staging folders they were in.
        let staging: Vec<_> = self
            .stack
            .iter()
            .rev()
            .map(|frame| frame.destination.finish_staging())
            .chain([self.destination.finish_staging()])
            .filter_map(Result::err)
            .collect();
        for error in staging {
            self.record_cleanup_error(error);
        }
        if let Some(error) = current_cleanup {
            self.record_cleanup_error(error);
        }
        if let Some(failure) = current_link_cleanup {
            self.record_link_cleanup(failure);
        }
        self.finish_discovery();
        // Keep heartbeat status nonterminal until owned native resources finish
        // dropping. The async caller publishes the returned terminal state only
        // after this worker and its I/O/mutation permits have been released.
        self.store_progress();
    }
    // Direct Job fixtures have no admission envelope. Runtime callers use Scope.
    #[cfg(test)]
    pub(super) fn finish(self) -> CopyProgress {
        let mut job = ownership::Armed::new(self);
        let completion = job.completion();
        if ownership::seal::checked(|| job.finish_in_place()).is_err() {
            panic!("Copy cleanup is quarantined");
        }
        if ownership::seal::checked(|| drop(job.into_inner())).is_err() {
            panic!("Copy destruction is quarantined");
        }
        completion.finish()
    }
    fn advance_move(&mut self) -> Step {
        let Some(work) = self.move_work.take() else {
            return Step::Done;
        };
        let mut work = ownership::Armed::new(work);
        let result = work.advance(self);
        self.move_work = Some(work.into_inner());
        match result {
            Ok(false) => Step::Continue,
            Ok(true) if !self.roots_left() && self.stack.is_empty() => Step::Done,
            Ok(true) => Step::Continue,
            Err(error) => {
                let error = match self.peer_refusal(&error) {
                    Refused::Retry(blockers) => match self.resume_refused_move() {
                        Ok(true) => {
                            self.namespace_busy = Some(blockers);
                            return Step::Continue;
                        }
                        Ok(false) => error,
                        Err(retry) => retry,
                    },
                    Refused::Report(refused) => refused,
                    Refused::No => error,
                };
                self.wait_for_failure(error, failures::Context::Move)
            }
        }
    }
}
/// Contains no provider, native handle or execution permit.
pub(super) struct Completion {
    status: Status,
    cancel: Cancellation,
    link_diagnostics: Arc<link_job::Diagnostics>,
}
impl Completion {
    /// The completion of a shared status without a Job, for fixtures.
    #[cfg(test)]
    pub(super) fn detached(status: Status, cancel: Cancellation) -> Self {
        Self {
            status,
            cancel,
            link_diagnostics: Arc::default(),
        }
    }
    pub(super) fn retain_errors(&self, errors: Vec<FsError>) {
        let mut status = self
            .status
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for error in errors {
            status.failed = status.failed.saturating_add(1);
            if status.errors.len() < MAX_ERROR_DETAILS {
                status.errors.push(error);
            }
        }
    }
    /// Store the terminal state in the shared status, so pause and cancel requests
    /// that arrive later see a finished job, and return it. Only delivery publishes
    /// it; progress publication skips terminal states (`publish_intermediate`).
    pub(super) fn finish(self) -> CopyProgress {
        let mut status = self
            .status
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut progress = status.clone();
        self.link_diagnostics.drain(&mut progress);
        let progress = terminal_progress(progress, &self.cancel);
        *status = progress.clone();
        progress
    }
}
fn terminal_progress(mut progress: CopyProgress, cancel: &Cancellation) -> CopyProgress {
    progress.pause_requested = false;
    progress.paused = false;
    progress.wait_reason = None;
    let completed_cleanly = progress.requested_roots != 0
        && progress.completed_roots == progress.requested_roots
        && progress.failed == 0
        && progress.skipped == 0;
    let cancelled = cancel.is_cancelled() && !completed_cleanly;
    // A skip the user chose (an existing destination left as it is) is not an error:
    // only failures decide between success and errors. A failure the user then
    // skipped is still counted in `failed`.
    progress.state = if cancelled {
        CopyOperationState::Cancelled
    } else if progress.failed == 0 {
        CopyOperationState::Completed
    } else if progress.files_completed == 0
        && progress.directories_created == 0
        && progress.native_entries_moved == 0
    {
        CopyOperationState::Failed
    } else {
        CopyOperationState::CompletedWithErrors
    };
    // One line each, so no notice built from it starts with an empty line.
    let mut lines: Vec<String> = progress.errors.iter().map(ToString::to_string).collect();
    let omitted = progress.failed.saturating_sub(progress.errors.len() as u64);
    if omitted > 0 {
        lines.push(format!(
            "{omitted} earlier error details omitted from the bounded diagnostic history."
        ));
    }
    if progress.skipped > 0 {
        lines.push(super::decisions::skipped_line(progress.skipped));
    }
    match progress.metadata_not_preserved {
        0 => {}
        1 => lines.push(
            "1 item was copied without all of its times or attributes; the job details name it."
                .into(),
        ),
        count => lines.push(format!(
            "{count} items were copied without all of their times or attributes; the job details name each."
        )),
    }
    match progress.links_left_out {
        0 => {}
        1 => lines
            .push("1 link left out where no links are created; the job details name it.".into()),
        count => lines.push(format!(
            "{count} links left out where no links are created; the job details name each."
        )),
    }
    if cancelled {
        lines.push(
            if progress.intent == TransferIntent::Move {
                "Move cancelled; completed moves remain, and files already copied to the destination are kept."
            } else {
                "Copy cancelled; files already copied are kept."
            }
            .into(),
        );
    }
    if progress.recovery_count > 0 {
        lines.push(format!(
            "{} recovery files retained. See the recovery locations in job details.",
            progress.recovery_count
        ));
    }
    if progress.intent == TransferIntent::Move {
        lines.push(format!("{} entries moved by native rename; {} verified source files removed; {} temporary source locations need attention. Unfinished sources were restored unless an error above reports otherwise. Earlier completed moves remain after later errors or cancellation. Open readers can delay storage reclamation. Merged source directories are removed only after completed children and an empty-directory check.", progress.native_entries_moved, progress.source_files_removed, progress.source_residual_count));
    }
    progress.message = lines.join("\n");
    progress.clone()
}

enum Action {
    Keep,
    Done,
    /// A folder to copy into, with its source's times and attributes when this job
    /// created it and preserves them.
    Directory(Arc<dyn TransferDirectory>, preserve_job::Preserved),
    Conflict(TransferEntry),
}

/// How a failed step relates to a namespace refusal by granted peers.
enum Refused {
    /// Not refused by a peer: an ordinary failure (or a late final-name collision).
    No,
    /// Refused before any mutation; repeat the step once one of these peers changes.
    Retry(crate::copy_namespace::Blockers),
    /// Refused, but not repeatable (cancelled, or a quarantined peer that never clears):
    /// report this error as an ordinary failure, never as a collision.
    Report(FsError),
}

#[cfg(test)]
#[path = "copy_directory_link_move_tests.rs"]
mod directory_link_move_tests;
#[cfg(test)]
#[path = "move_follow_links_tests.rs"]
mod follow_links_move_tests;

#[cfg(test)]
#[path = "copy_cleanup_contract_tests.rs"]
mod cleanup_contract;

#[cfg(test)]
mod terminal_tests {
    use super::*;

    #[test]
    fn a_late_cancel_preserves_the_outcome_of_already_committed_roots() {
        let cancel = Cancellation::default();
        cancel.cancel();
        for intent in [TransferIntent::Copy, TransferIntent::Move] {
            let mut progress =
                CopyProgress::queued(OperationId(1), Path::new("target").into(), 2, intent);
            progress.completed_roots = 2;
            let completed = terminal_progress(progress.clone(), &cancel);
            assert_eq!(completed.state, CopyOperationState::Completed);
            assert!(!completed.message.contains("cancelled"));
            progress.completed_roots = 1;
            let incomplete = terminal_progress(progress, &cancel);
            assert_eq!(incomplete.state, CopyOperationState::Cancelled);
            assert!(incomplete.message.contains("cancelled"));
            // Users read "copied" or "moved", never the internal "published".
            assert!(
                incomplete.message.contains("already copied"),
                "{incomplete:?}"
            );
            assert!(!incomplete.message.contains("publish"), "{incomplete:?}");
            assert!(!incomplete.message.starts_with('\n'), "{incomplete:?}");
        }
    }

    #[test]
    fn chosen_skips_complete_the_job_and_only_failures_are_errors() {
        let cancel = Cancellation::default();
        for intent in [TransferIntent::Copy, TransferIntent::Move] {
            let mut progress =
                CopyProgress::queued(OperationId(1), Path::new("target").into(), 2, intent);
            // One root copied; two existing names were skipped at the user's choice.
            progress.completed_roots = 1;
            progress.files_completed = 1;
            progress.skipped = 2;
            let skipped = terminal_progress(progress.clone(), &cancel);
            assert_eq!(skipped.state, CopyOperationState::Completed, "{intent:?}");
            assert!(skipped.message.starts_with("2 entries or subtrees skipped"));
            // A failure, even one the user then skipped, still makes it an error.
            progress.failed = 1;
            progress.errors.push(FsError::from_io(
                "copy file",
                Path::new("target/a"),
                io::ErrorKind::PermissionDenied.into(),
            ));
            let failed = terminal_progress(progress, &cancel);
            assert_eq!(
                failed.state,
                CopyOperationState::CompletedWithErrors,
                "{intent:?}"
            );
            assert!(failed.message.starts_with("copy file:"), "{failed:?}");
        }
    }
}
