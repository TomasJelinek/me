//! Backend-owned confirmation and FIFO mutation jobs, independent of pane navigation.
use crate::copy_fence::{CopyFence, Predecessors};
use crate::{Outbox, Snapshots};
use midnight_core::*;
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Semaphore, mpsc},
    task::JoinSet,
};

#[path = "operation_input.rs"]
mod input;
use crate::worker_retirement::{ActorRetirement, WorkerOwned};
use input::{DeleteScope, Input};

#[path = "operation_metadata.rs"]
mod metadata;
#[path = "operation_rename.rs"]
mod rename;
#[path = "operation_worker.rs"]
mod worker;
type Status = Arc<Mutex<OperationProgress>>;
type Registry = Arc<Mutex<HashMap<OperationId, Registered>>>;
struct Registered {
    cancel: Cancellation,
    status: Status,
    confirmation: Option<Arc<Predecessors>>,
}
struct ConfirmationDelivery {
    registry: Registry,
    id: OperationId,
    queued: bool,
}
impl Drop for ConfirmationDelivery {
    fn drop(&mut self) {
        if !self.queued {
            release_confirmation(&self.registry, self.id);
        }
    }
}
type Running = (
    Status,
    Result<OperationProgress, tokio::task::JoinError>,
    Option<Arc<MetadataResult>>,
);
pub(crate) const MAX_JOBS: usize = 32;

enum Message {
    Prepare(WorkerOwned<Input>, Cancellation, Status),
    /// Only a confirmed empty-file creation can authorize replacement.
    Confirm(
        OperationId,
        Option<String>,
        FileOverwrite,
        Arc<Predecessors>,
    ),
    PreviewMetadata(OperationId, u64, MetadataPatch),
    ConfirmMetadata(OperationId, u64, MetadataConflictPolicy, Arc<Predecessors>),
    ResolveMetadataConflict(OperationId, u64, MetadataConflictPolicy),
    DecideRename(CopyDecision),
    DecideDelete(CopyDecision),
    Wake,
}

pub(crate) struct Controller {
    sender: mpsc::Sender<Message>,
    registry: Registry,
    highest: AtomicU64,
    cancel: Cancellation,
    snapshots: Snapshots,
    outbox: Outbox,
    copies: CopyFence,
    retirement: tokio::sync::Mutex<crate::retirement::RetirementWaiter>,
}

impl Controller {
    pub(crate) fn new(
        retirement: ActorRetirement,
        services: Services,
        snapshots: Snapshots,
        outbox: Outbox,
        mutation_gate: Arc<Semaphore>,
        copies: CopyFence,
        tasks: &mut JoinSet<()>,
    ) -> Self {
        let ActorRetirement {
            intake,
            service: service_lease,
            ..
        } = retirement;
        let services = service_lease.own(services);
        let (sender, receiver) = mpsc::channel(64);
        let registry = Registry::default();
        let cancel = Cancellation::default();
        tasks.spawn(run(
            receiver,
            services,
            registry.clone(),
            cancel.clone(),
            outbox.clone(),
            mutation_gate,
        ));
        Self {
            sender,
            registry,
            highest: AtomicU64::new(0),
            cancel,
            snapshots,
            outbox,
            copies,
            retirement: tokio::sync::Mutex::new(intake),
        }
    }

    pub(crate) async fn prepare(&self, request: PrepareOperation) {
        let valid = {
            let snapshots = self.snapshots.lock().unwrap_or_else(|e| e.into_inner());
            let state = &snapshots[request.source.pane.index()];
            state.has_native_view()
                && state.pending.is_none()
                && state.visible.as_ref().is_some_and(|visible| {
                    visible.navigation == request.source.navigation
                        && visible.path == request.source.path
                        && Arc::ptr_eq(&visible.entries, &request.source.entries)
                })
        };
        self.admit(
            Input::Flat(request),
            (!valid).then_some("The directory changed. Try the operation again."),
        )
        .await;
    }

    pub(crate) async fn prepare_captured_metadata(&self, request: PrepareCapturedMetadata) {
        let scope = input::MetadataScope::capture(request.sources.as_ref());
        let rejection = (!scope.valid()).then_some("The captured metadata scope is invalid.");
        self.admit(Input::Metadata(request, scope), rejection).await;
    }

    pub(crate) async fn prepare_captured_rename(&self, request: PrepareCapturedRename) {
        let scope = input::RenameScope::capture(request.source.as_ref());
        self.admit(
            Input::Rename(request, scope),
            (!scope.valid()).then_some("The captured Rename scope is invalid."),
        )
        .await;
    }

    pub(crate) async fn prepare_captured_delete(&self, request: PrepareCapturedDelete) {
        let scope = DeleteScope::capture(request.sources.as_ref());
        self.admit(
            Input::Delete(request, scope),
            (!scope.valid()).then_some("The captured Delete scope is invalid."),
        )
        .await;
    }

    async fn admit(&self, input: Input, rejection: Option<&str>) {
        // EngineRun owns incoming state while this single intake waits for its slot.
        // Keep intake serialized until admission/rejection finishes.
        let mut intake = self.retirement.lock().await;
        let lease = intake.reserve().await;
        let input = lease.own(input);
        let mut progress = input.initial();
        // A shared high-water mark makes flat/captured replay idempotent without an ID set.
        if progress.id.0 <= self.highest.fetch_max(progress.id.0, Ordering::Relaxed) {
            let _ = input.retire().await;
            return;
        }
        let rejection = rejection.or_else(|| {
            if self.cancel.is_cancelled() {
                Some("The application is closing.")
            } else if self
                .registry
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .len()
                >= MAX_JOBS
            {
                Some("The operation queue is full (32 jobs).")
            } else {
                None
            }
        });
        if let Some(message) = rejection {
            let _ = input.retire().await;
            progress.state = OperationState::Failed;
            progress.message = message.into();
            publish(&self.outbox, &progress).await;
            return;
        }
        let cancel = if matches!(progress.kind, MutationKind::Delete(_)) {
            self.cancel.pausable_child()
        } else {
            self.cancel.child()
        };
        let status = Arc::new(Mutex::new(progress.clone()));
        self.registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                progress.id,
                Registered {
                    cancel: cancel.clone(),
                    status: status.clone(),
                    confirmation: None,
                },
            );
        publish(&self.outbox, &progress).await;
        if let Err(rejected) = self
            .sender
            .try_send(Message::Prepare(input, cancel, status))
        {
            // A returned queued input still owns its capture; normal rejection awaits disposal.
            let Message::Prepare(input, _, _) = rejected.into_inner() else {
                unreachable!()
            };
            let _ = input.retire().await;
            self.registry
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&progress.id);
            progress.state = OperationState::Failed;
            progress.message = "The operation queue is unavailable.".into();
            publish(&self.outbox, &progress).await;
        }
    }

    #[cfg(test)] // Tests confirm without replacing.
    pub(crate) async fn confirm(&self, id: OperationId, name: Option<String>) {
        self.confirm_with(id, name, FileOverwrite::Refuse).await;
    }

    pub(crate) async fn confirm_with(
        &self,
        id: OperationId,
        name: Option<String>,
        replace_existing: FileOverwrite,
    ) {
        if let Some(predecessors) = self.capture_confirmation(id, replace_existing.allowed()) {
            self.send_confirmation(
                id,
                Message::Confirm(id, name, replace_existing, predecessors),
            )
            .await;
        }
    }

    async fn send_confirmation(&self, id: OperationId, message: Message) {
        // A cancelled send must allow retry without retaining a phantom confirmation.
        let mut delivery = ConfirmationDelivery {
            registry: self.registry.clone(),
            id,
            queued: false,
        };
        delivery.queued = self.sender.send(message).await.is_ok();
    }

    /// `replaces` marks a confirmed new file that replaces an existing one: like every
    /// change of an existing entry, it waits for the copies outstanding now.
    fn capture_confirmation(&self, id: OperationId, replaces: bool) -> Option<Arc<Predecessors>> {
        let mut registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
        let job = registry.get_mut(&id)?;
        let status = job.status.lock().unwrap_or_else(|e| e.into_inner());
        if job.confirmation.is_some() || status.state != OperationState::AwaitingConfirmation {
            return None;
        }
        let predecessors = Arc::new(
            if !replaces
                && matches!(
                    status.kind,
                    MutationKind::CreateDirectory | MutationKind::CreateFile
                )
            {
                Predecessors::default()
            } else {
                self.copies.snapshot()
            },
        );
        job.confirmation = Some(predecessors.clone());
        Some(predecessors)
    }
    pub(crate) async fn preview_metadata(
        &self,
        id: OperationId,
        revision: u64,
        patch: MetadataPatch,
    ) {
        let _ = self
            .sender
            .send(Message::PreviewMetadata(id, revision, patch))
            .await;
    }
    pub(crate) async fn confirm_metadata(
        &self,
        id: OperationId,
        revision: u64,
        conflicts: MetadataConflictPolicy,
    ) {
        if let Some(predecessors) = self.capture_confirmation(id, false) {
            self.send_confirmation(
                id,
                Message::ConfirmMetadata(id, revision, conflicts, predecessors),
            )
            .await;
        }
    }
    pub(crate) async fn resolve_metadata_conflict(
        &self,
        id: OperationId,
        token: u64,
        choice: MetadataConflictPolicy,
    ) {
        let _ = self
            .sender
            .send(Message::ResolveMetadataConflict(id, token, choice))
            .await;
    }
    pub(crate) async fn decide_rename(&self, decision: CopyDecision) {
        let _ = self.sender.send(Message::DecideRename(decision)).await;
    }
    pub(crate) async fn decide_delete(&self, decision: CopyDecision) {
        let _ = self.sender.send(Message::DecideDelete(decision)).await;
    }
    pub(crate) async fn set_paused(&self, id: OperationId, paused: bool) {
        let progress = {
            let registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
            let Some(job) = registry.get(&id) else { return };
            let mut progress = job.status.lock().unwrap_or_else(|e| e.into_inner());
            if !matches!(progress.kind, MutationKind::Delete(_))
                || progress.state.is_terminal()
                || job.cancel.is_cancelled()
            {
                return;
            }
            job.cancel.set_pause_requested(paused);
            progress.pause_requested = job.cancel.pause_requested();
            progress.paused = job.cancel.is_paused();
            progress.clone()
        };
        publish(&self.outbox, &progress).await;
    }
    pub(crate) fn cancel(&self, id: OperationId) {
        if let Some(job) = self
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
        {
            job.cancel.cancel();
        }
        let _ = self.sender.try_send(Message::Wake);
    }
    pub(crate) fn shutdown(&self) {
        self.cancel.cancel();
        // The actor has no idle timer: wake it to dispose queued work and exit. A
        // full queue already holds messages that wake it.
        let _ = self.sender.try_send(Message::Wake);
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        self.shutdown();
    }
}

async fn publish(outbox: &Outbox, progress: &OperationProgress) {
    outbox
        .send(Event::Operation(OperationEvent::Progress(Arc::new(
            progress.clone(),
        ))))
        .await;
}
fn release_confirmation(registry: &Registry, id: OperationId) {
    if let Some(job) = registry
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_mut(&id)
    {
        job.confirmation = None;
    }
}
async fn finish(registry: &Registry, outbox: &Outbox, progress: OperationProgress) {
    registry
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&progress.id);
    publish(outbox, &progress).await;
}

pub(crate) struct Services {
    pub(crate) mutation: Option<Arc<dyn MutationService>>,
    pub(crate) locale: Option<Arc<dyn LocaleService>>,
    /// Safe replacement for a confirmed empty file over an existing one.
    pub(crate) transfer: Option<Arc<dyn TransferService>>,
    /// Root permission for a denied Rename or permanent Delete (`elevated_changes.rs`).
    pub(crate) elevation: Option<Arc<dyn midnight_core::ElevatedDirectoryService>>,
}

async fn run(
    mut receiver: mpsc::Receiver<Message>,
    services: WorkerOwned<Services>,
    registry: Registry,
    cancel: Cancellation,
    outbox: Outbox,
    mutation_gate: Arc<Semaphore>,
) {
    let budget = Arc::new(Semaphore::new(2));
    let metadata_budget = Arc::new(Semaphore::new(MAX_METADATA_TARGETS));
    let mut preparing = Tracked::<Preparation>::default();
    let mut running = Tracked::<Running>::default();
    let mut disposing = Tracked::<OperationProgress>::default();
    let mut prepared = HashMap::<OperationId, WorkerOwned<worker::Job>>::new();
    let mut drafts = HashMap::<OperationId, (u64, MetadataPatch)>::new();
    let mut conflict_states = HashMap::<OperationId, Arc<metadata::ConflictState>>::new();
    let mut queued = VecDeque::<WorkerOwned<worker::Job>>::new();
    // Cancellation and pause requests are polled flags, so registered jobs are
    // rescanned periodically. An idle actor (no registered job) has no timer;
    // admission, `cancel` and `shutdown` send it a message instead.
    let mut timer = tokio::time::interval(Duration::from_millis(50));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut rename_states: HashMap<OperationId, Arc<rename::ConflictState>> = HashMap::new();
    let mut delete_states: HashMap<OperationId, Arc<worker::delete::DecisionState>> =
        HashMap::new();
    let mut accepting = true;
    loop {
        let idle = registry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .is_empty();
        tokio::select! {
            message = receiver.recv(), if accepting => match message {
                Some(Message::Prepare(request, job_cancel, status)) => {
                    let budget = budget.clone();
                    let (input, lease) = request.into_parts();
                    let request = lease.own((input, services.mutation.clone(), services.locale.clone()));
                    let metadata_budget = metadata_budget.clone();
                    preparing.spawn(status.clone(), async move {
                        let original = status.clone();
                        let permit = budget.acquire_owned().await.expect("operation semaphore stays open");
                        let result = tokio::task::spawn_blocking(move || {
                            let _permit = permit;
                            prepare_on_worker(request, job_cancel, status, metadata_budget)
                        }).await;
                        (original, result)
                    });
                }
                Some(Message::Confirm(id, name, replace_existing, predecessors)) => {
                    if let Some(mut job) = prepared.remove(&id) {
                        if let Err(error) = job.confirm_with(name, replace_existing, services.transfer.clone()) {
                            disposing.spawn(job.status.clone(), job.failure(error));
                        } else {
                            job.elevation = services.elevation.clone();
                            // Empty unless the confirmed change touches an existing entry.
                            job.predecessors = predecessors;
                            job.set_state(OperationState::Queued);
                            publish(&outbox, &job.progress()).await;
                            queued.push_back(job);
                        }
                    } else { release_confirmation(&registry, id); }
                }
                Some(Message::PreviewMetadata(id, revision, patch)) => {
                    let awaiting = registry.lock().unwrap_or_else(|e| e.into_inner()).get(&id)
                        .is_some_and(|job| {
                            let progress = job.status.lock().unwrap_or_else(|e| e.into_inner());
                            progress.kind == MutationKind::EditMetadata && matches!(progress.state, OperationState::Preparing | OperationState::AwaitingConfirmation)
                        });
                    if awaiting && revision > 0 && drafts.get(&id).is_none_or(|(latest, _)| revision > *latest) {
                        if let Some(job) = prepared.remove(&id) {
                            if job.metadata.as_ref().is_some_and(|edit| revision > edit.preview.revision) {
                                spawn_preview(&mut preparing, job, revision, patch, budget.clone(), services.locale.clone());
                            } else { prepared.insert(id, job); }
                        } else { drafts.insert(id, (revision, patch)); }
                    }
                }
                Some(Message::ConfirmMetadata(id, revision, conflicts, predecessors)) => {
                    let valid = !drafts.contains_key(&id) && prepared.get(&id).is_some_and(|job|
                        job.metadata.as_ref().is_some_and(|edit| edit.preview.revision == revision && !edit.preview.patch.is_empty()
                            && edit.preview.unsupported == 0));
                    if valid && let Some(mut job) = prepared.remove(&id) {
                        if conflicts == MetadataConflictPolicy::Cancel && job.metadata.as_ref().is_some_and(|edit| edit.preview.conflicts > 0) {
                            disposing.spawn(job.status.clone(), job.cancelled());
                            continue;
                        }
                        job.metadata.as_mut().expect("validated metadata job").conflicts = conflicts;
                        job.predecessors = predecessors;
                        job.set_state(OperationState::Queued);
                        publish(&outbox, &job.progress()).await;
                        queued.push_back(job);
                    } else { release_confirmation(&registry, id); }
                }
                Some(Message::ResolveMetadataConflict(id, token, choice)) => {
                    if let Some(state) = conflict_states.get(&id) { state.resolve(token, choice); }
                }
                Some(Message::DecideRename(decision)) => {
                    if let Some(state) = rename_states.get(&decision.id) { state.resolve(decision); }
                }
                Some(Message::DecideDelete(decision)) => {
                    if let Some(state) = delete_states.get(&decision.id) { state.resolve(decision); }
                }
                Some(Message::Wake) => {}
                None => { accepting = false; cancel.cancel(); }
            },
            Some(result) = preparing.join_next(), if !preparing.is_empty() => {
                let (status, result) = match result {
                    Ok(prepared) => prepared,
                    Err(progress) => {
                        finish(&registry, &outbox, progress).await;
                        continue;
                    }
                };
                match result {
                    Ok(Ok(job)) if !job.cancel.is_cancelled() => {
                        let id = job.progress().id;
                        if let Some((revision, patch)) = drafts.remove(&id)
                            && job.metadata.as_ref().is_some_and(|edit| revision > edit.preview.revision) {
                            spawn_preview(&mut preparing, job, revision, patch, budget.clone(), services.locale.clone());
                            continue;
                        }
                        job.set_state(OperationState::AwaitingConfirmation);
                        publish(&outbox, &job.progress()).await;
                        outbox.send(Event::Operation(OperationEvent::Preview(Arc::new(job.preview())))).await;
                        if let Some(edit) = &job.metadata {
                            conflict_states.insert(id, edit.conflict_state.clone());
                            outbox.send(Event::Operation(OperationEvent::MetadataPreview(Arc::new(edit.preview.clone())))).await;
                        }
                        if job.progress().kind == MutationKind::Rename {
                            rename_states.insert(id, job.rename_conflicts.clone());
                        }
                        if matches!(job.progress().kind, MutationKind::Delete(_)) {
                            delete_states.insert(id, job.delete_decisions.clone());
                        }
                        prepared.insert(job.progress().id, job);
                    }
                    Ok(Ok(job)) => { disposing.spawn(job.status.clone(), job.cancelled()); }
                    Ok(Err(error)) => {
                        let id = status.lock().unwrap_or_else(|e| e.into_inner()).id;
                        let cancel_requested = registry
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .get(&id)
                            .is_some_and(|job| job.cancel.is_cancelled());
                        let progress = worker::failed_status(&status, error, cancel_requested);
                        finish(&registry, &outbox, progress).await;
                    }
                    Err(error) => {
                        let progress = worker::panicked(&status, error.to_string());
                        finish(&registry, &outbox, progress).await;
                    }
                }
            },
            Some(result) = running.join_next(), if !running.is_empty() => {
                let progress = match result {
                    Ok((status, result, metadata_result)) => {
                        if let Some(result) = metadata_result {
                            outbox.send(Event::Operation(OperationEvent::MetadataResult(result))).await;
                        }
                        result.unwrap_or_else(|error| worker::panicked(&status, error.to_string()))
                    }
                    Err(progress) => progress,
                };
                finish(&registry, &outbox, progress).await;
            },
            Some(result) = disposing.join_next(), if !disposing.is_empty() => {
                finish(&registry, &outbox, result.unwrap_or_else(|progress| progress)).await;
            },
            _ = timer.tick(), if !idle => {}
        }
        let cancelled: Vec<_> = prepared
            .iter()
            .filter(|(_, job)| job.cancel.is_cancelled())
            .map(|(id, _)| *id)
            .collect();
        for id in cancelled {
            drafts.remove(&id);
            if let Some(job) = prepared.remove(&id) {
                disposing.spawn(job.status.clone(), job.cancelled());
            }
        }
        let mut remaining = VecDeque::new();
        while let Some(job) = queued.pop_front() {
            if job.cancel.is_cancelled() {
                disposing.spawn(job.status.clone(), job.cancelled());
            } else {
                remaining.push_back(job);
            }
        }
        queued = remaining;
        let updates: Vec<_> = registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter_map(|job| {
                let mut progress = job.status.lock().unwrap_or_else(|e| e.into_inner());
                // A disposal stores Cancelled before `finish` removes the job; only
                // `finish` publishes that terminal state, so each job reports it once.
                if progress.state.is_terminal() {
                    return None;
                }
                let requested = job.cancel.pause_requested();
                let paused = requested && job.cancel.is_paused();
                let changed = (progress.pause_requested, progress.paused) != (requested, paused);
                progress.pause_requested = requested;
                progress.paused = paused;
                if job.cancel.is_cancelled() && progress.state == OperationState::Running {
                    progress.state = OperationState::CancelRequested;
                    crate::operation_throughput::stop(&mut progress.throughput);
                    Some(progress.clone())
                } else if changed {
                    Some(progress.clone())
                } else {
                    None
                }
            })
            .collect();
        for progress in updates {
            publish(&outbox, &progress).await;
        }
        // Failed/panicked preparation and cancelled in-flight previews also retire drafts.
        // Keep this cleanup independent of which terminal path removed the registry entry.
        drafts.retain(|id, _| {
            registry
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(id)
        });
        conflict_states.retain(|id, _| {
            registry
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(id)
        });
        rename_states.retain(|id, _| {
            registry
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(id)
        });
        delete_states.retain(|id, _| {
            registry
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(id)
        });
        if running.is_empty()
            && let Some(job) = queued.pop_front()
        {
            let status = job.status.clone();
            let output = outbox.clone();
            let gate = mutation_gate.clone();
            running.spawn(status.clone(), async move {
                let job = match acquire_mutation(job, gate).await {
                    Ok(job) => job,
                    Err(progress) => return (status, Ok(*progress), None),
                };
                job.set_state(OperationState::Running);
                publish(&output, &job.progress()).await;
                let result_slot = job.metadata.as_ref().map(|edit| edit.result.clone());
                let mut throughput = crate::operation_throughput::Tracker::default();
                throughput.deletion(&mut status.lock().unwrap_or_else(|e| e.into_inner()));
                let worker_output = output.clone();
                let worker_cancel = job.cancel.clone();
                let pending = tokio::task::spawn_blocking(move || {
                    let (job, lease) = job.into_parts();
                    let result = job.execute(worker_output);
                    drop(lease);
                    result
                });
                tokio::pin!(pending);
                let mut timer = tokio::time::interval(crate::operation_throughput::CADENCE);
                timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                let result = loop {
                    tokio::select! {
                        result = &mut pending => {
                            let mut progress = result.unwrap_or_else(|error| worker::panicked(&status, error.to_string()));
                            progress.pause_requested = false;
                            progress.paused = false;
                            throughput.deletion(&mut progress);
                            break Ok(progress);
                        },
                        _ = timer.tick() => {
                            let progress = {
                                let mut progress = status.lock().unwrap_or_else(|e| e.into_inner());
                                let previous = progress.throughput.clone();
                                let requested = worker_cancel.pause_requested();
                                let paused = requested && worker_cancel.is_paused();
                                let changed = (progress.pause_requested, progress.paused) != (requested, paused);
                                progress.pause_requested = requested;
                                progress.paused = paused;
                                throughput.deletion(&mut progress);
                                (changed || !Arc::ptr_eq(&previous, &progress.throughput)).then(|| progress.clone())
                            };
                            if let Some(progress) = progress
                                && output.sender.try_send(Event::Operation(OperationEvent::Progress(Arc::new(progress)))).is_ok()
                            {
                                (output.wakeup)();
                            }
                        },
                    }
                };
                let metadata_result = result_slot
                    .and_then(|slot| slot.lock().unwrap_or_else(|e| e.into_inner()).take());
                (status, result, metadata_result)
            });
        }
        if cancel.is_cancelled()
            && preparing.is_empty()
            && running.is_empty()
            && disposing.is_empty()
            && registry
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .is_empty()
        {
            break;
        }
    }
}

type PrepareContext = (
    Input,
    Option<Arc<dyn MutationService>>,
    Option<Arc<dyn LocaleService>>,
);

fn prepare_on_worker(
    request: WorkerOwned<PrepareContext>,
    cancel: Cancellation,
    status: Status,
    metadata_budget: Arc<Semaphore>,
) -> Result<WorkerOwned<worker::Job>, FsError> {
    let (context, lease) = request.into_parts();
    // Later bindings unwind before the lease, even if preparation/localization panics.
    let (input, service, locale) = context;
    let job = input.prepare(service, cancel, status, metadata_budget)?;
    let mut job = lease.own(job);
    if let Some(edit) = &mut job.metadata {
        edit.localize(locale.as_deref());
    }
    // A Rename conflict prompt formats its two displayed entries with this locale.
    job.retain_rename_locale(locale);
    Ok(job)
}

async fn acquire_mutation(
    mut job: WorkerOwned<worker::Job>,
    gate: Arc<Semaphore>,
) -> Result<WorkerOwned<worker::Job>, Box<OperationProgress>> {
    if let Err(error) = job
        .predecessors
        .wait(&job.cancel, &job.progress().source_directory)
        .await
    {
        return Err(Box::new(job.failure(error).await));
    }
    let acquire = gate.acquire_many_owned(crate::transfer_leases::NAMESPACE_WEIGHT);
    tokio::pin!(acquire);
    let permit = loop {
        tokio::select! {
            permit = &mut acquire => break permit.expect("mutation gate stays open"),
            _ = tokio::time::sleep(Duration::from_millis(25)) => {
                if job.cancel.is_cancelled() {
                    return Err(Box::new(job.cancelled().await));
                }
            }
        }
    };
    // Holding every gate share, not the dequeue, makes this the only executing job.
    job.hold_mutation_permit(permit);
    Ok(job)
}

type Preparation = (
    Status,
    Result<Result<WorkerOwned<worker::Job>, FsError>, tokio::task::JoinError>,
);

/// Actor tasks keyed by their job. A task that panics or is aborted still yields
/// that job's terminal failure, so its registry entry cannot occupy one of the
/// `MAX_JOBS` slots (and block actor exit) forever.
struct Tracked<T> {
    tasks: JoinSet<T>,
    jobs: HashMap<tokio::task::Id, Status>,
}
impl<T> Default for Tracked<T> {
    fn default() -> Self {
        Self {
            tasks: JoinSet::new(),
            jobs: HashMap::new(),
        }
    }
}
impl<T: Send + 'static> Tracked<T> {
    fn spawn(&mut self, status: Status, task: impl Future<Output = T> + Send + 'static) {
        let id = self.tasks.spawn(task).id();
        self.jobs.insert(id, status);
    }
    fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }
    async fn join_next(&mut self) -> Option<Result<T, OperationProgress>> {
        let (id, result) = match self.tasks.join_next_with_id().await? {
            Ok((id, output)) => (id, Ok(output)),
            Err(error) => (error.id(), Err(error)),
        };
        let status = self.jobs.remove(&id).expect("every tracked task has a job");
        Some(result.map_err(|error| worker::panicked(&status, error.to_string())))
    }
}

fn spawn_preview(
    tasks: &mut Tracked<Preparation>,
    job: WorkerOwned<worker::Job>,
    revision: u64,
    patch: MetadataPatch,
    budget: Arc<Semaphore>,
    locale: Option<Arc<dyn LocaleService>>,
) {
    job.set_state(OperationState::Preparing);
    let status = job.status.clone();
    let (job, lease) = job.into_parts();
    let context = lease.own((job, locale));
    tasks.spawn(status.clone(), async move {
        let permit = budget
            .acquire_owned()
            .await
            .expect("operation semaphore stays open");
        let result = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let (context, lease) = context.into_parts();
            let (mut job, locale) = context;
            if let Some(edit) = &mut job.metadata {
                edit.update(revision, patch, &job.targets, &job.cancel);
                edit.localize(locale.as_deref());
            }
            Ok(lease.own(job))
        })
        .await;
        (status, result)
    });
}

#[cfg(test)]
#[path = "operation_metadata_tests.rs"]
mod metadata_tests;
#[cfg(test)]
#[path = "operation_tests.rs"]
mod tests;
