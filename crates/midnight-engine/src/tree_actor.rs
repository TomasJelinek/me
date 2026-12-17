//! Backend-owned inline-tree session and bounded branch work.
//!
//! Construction, projection rebuilding and final destruction run on backend
//! workers. Only branch jobs enumerate; never hold a session lock while they run.
use crate::{
    providers::{
        FilesystemProvider, OpenedLocation, ProviderError, ProviderRegistry,
        tree::{
            BranchId, BranchResult, BranchWork, DirectoryTree, Disclosure, TreeLimits, TreeRequest,
        },
    },
    tree_projection::{ProjectionOptions, ProjectionState},
    tree_selection::Selection,
};
use midnight_core::{
    Cancellation, ProviderId, ProviderInstanceId, SelectionRevision, StoredLocation,
    TreeProjection, TreePublication, TreeRequestId, TreeRootSelection, TreeRootSnapshot, TreeRowId,
    TreeSelectionRequest, TreeSessionId, TreeViewStamp,
};
use std::{
    collections::{HashMap, VecDeque},
    num::NonZeroU32,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, TryAcquireError};

pub(crate) use midnight_core::TreeBranchAction as BranchAction;

#[path = "tree_action_capture.rs"]
mod action_capture;
#[path = "tree_checksums.rs"]
mod checksums;
#[path = "tree_navigation.rs"]
mod navigation;
#[path = "tree_recursive.rs"]
mod recursive;
#[path = "tree_refresh.rs"]
mod refresh;
#[path = "tree_user_commands.rs"]
mod user_command_capture;
#[path = "tree_watch_scope.rs"]
mod watch_scope;
use refresh::Maintenance;
pub(crate) use refresh::{NAMESPACE_POLL, Wait};
#[cfg(test)]
#[path = "tree_clipboard_capture_tests.rs"]
mod clipboard_capture_tests;
#[cfg(test)]
#[path = "tree_sizes_capture_tests.rs"]
mod size_capture_tests;
#[cfg(test)]
#[path = "tree_sizes_runtime_tests.rs"]
mod size_runtime_tests;
#[cfg(test)]
pub(crate) use action_capture::covering_chain;
pub(crate) use action_capture::{
    CapturedSelection, capture_failure, covering_ancestor, validate_native_leaf,
};

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);
const QUEUE_CAPACITY: usize = 8;
const VIEWPORT_CAPACITY: usize = 256;

pub(crate) struct Session {
    reports: crate::ReportArena,
    tree: DirectoryTree,
    registration: Arc<RootRegistrationLease>,
    budget: WorkerBudget,
    lifetime: Cancellation,
    projection_state: ProjectionState,
    projection: Arc<TreeProjection>,
    selection: Selection,
    selection_seeded: bool,
    accepted: Option<Arc<TreeProjection>>,
    options: ProjectionOptions,
    // Size lookup the current projection was sorted with; a size invalidation
    // replaces `options.sizes` without rebuilding. Compared by content.
    built_sizes: Arc<HashMap<TreeRowId, midnight_core::FolderSize>>,
    // The hidden-files choice the current projection was built with.
    built_hide_hidden: bool,
    queue: VecDeque<PendingBranch>,
    versions: HashMap<BranchId, u64>,
    next_work: u64,
    pub(crate) last_request: TreeRequestId,
    maintenance: Option<Maintenance>,
    // An accepted refresh waiting for the in-flight branch job to be installed.
    refresh_pending: Option<(TreeViewStamp, TreeRequestId)>,
    prefer_maintenance: bool,
    recursive: Option<recursive::Walk>,
    recursive_batch: Option<recursive::Batch>,
    recursive_notice: Option<midnight_core::TreeEvent>,
    // Explicit branch requests that could not start or be installed, oldest
    // first. Row diagnostics, never session failures. A completion and the next
    // request can both add one before the worker flushes them.
    branch_notices: VecDeque<midnight_core::TreeEvent>,
    recursive_publication: bool,
    watch_cache: HashMap<BranchId, (u64, Arc<crate::watch::tree::ScopeTarget>)>,
    watch_failure: Option<watch_scope::Failure>,
}

/// Retain this per-pane owner across navigation/session replacement: a blocked
/// old provider must not admit a second branch call when its session is cancelled.
#[derive(Clone)]
pub(crate) struct WorkerBudget {
    listing: Arc<Semaphore>,
    branch: Arc<Semaphore>,
    mutation: Arc<Semaphore>,
}

struct WorkerPermit {
    _listing: OwnedSemaphorePermit,
    _branch: OwnedSemaphorePermit,
    // The exclusive transfer-namespace grant, held only by maintenance listings.
    _mutation: Option<OwnedSemaphorePermit>,
}

enum WorkOrigin {
    User {
        row: TreeRowId,
    },
    Recursive {
        walk: TreeRequestId,
        #[cfg(test)]
        row: TreeRowId,
    },
    Maintenance,
}

struct PendingBranch {
    branch: BranchId,
    origin: WorkOrigin,
    kind: TreeRequest,
    version: u64,
    request: TreeRequestId,
}

pub(crate) struct BranchJob {
    stamp: TreeViewStamp,
    pending: PendingBranch,
    work: BranchWork,
    permit: WorkerPermit,
    registration: Arc<RootRegistrationLease>,
}

pub(crate) struct BranchCompletion {
    stamp: TreeViewStamp,
    pending: PendingBranch,
    result: BranchResult,
    _registration: Arc<RootRegistrationLease>,
    _permit: WorkerPermit,
}

/// Accepted action ownership. Navigation drops its session without revoking
/// this target; the operation service must still establish its mutation proof.
pub(crate) struct CapturedTarget {
    pub(crate) target: crate::providers::MountedTarget,
    // Ownership only: keep the registration valid until the target resources
    // above have been destroyed, including after the original session closes.
    pub(crate) _registration: Arc<RootRegistrationLease>,
}

impl CapturedTarget {
    /// Releases the provider target before its registration. A step that cannot run
    /// (the context is already quarantined) gives the target up instead of forgetting
    /// it with its archive references.
    pub(crate) fn release_on_worker(self) -> Result<(), ProviderError> {
        use crate::copy_nested_retirement::{self as nested, Retained};
        nested::provider_release(
            self,
            |owner| {
                let mut registration = Retained::new(owner._registration);
                owner.target.release_on_worker()?;
                registration.take().release_on_worker()
            },
            Self::give_up,
        )
    }
    /// Decrement-only: the provider target gives up only what it holds
    /// (`MountedTarget::give_up`), and the tree registration stays retained.
    pub(crate) fn give_up(self) {
        let _registration = crate::copy_nested_retirement::Retained::new(self._registration);
        self.target.give_up();
    }
}
impl CapturedSelection {
    /// Releases the targets in order. A failed release leaves this retirement
    /// unconfirmed, so every later target is given up instead of released or forgotten;
    /// a step that cannot run gives the whole selection up.
    pub(crate) fn release_on_worker(self) -> Result<(), ProviderError> {
        use crate::copy_nested_retirement::{self as nested, Retained};
        nested::provider_release(
            self,
            |owner| {
                let mut targets = Retained::new(owner.targets.into_iter());
                let mut result = Ok(());
                while let Some(target) = targets.get_mut().next() {
                    if result.is_ok() {
                        result = target.captured.release_on_worker();
                    } else {
                        target.captured.give_up();
                    }
                }
                drop(targets.take());
                result
            },
            Self::give_up,
        )
    }
    /// Decrement-only: gives up every target; the view and selection are plain memory.
    pub(crate) fn give_up(self) {
        use crate::copy_nested_retirement::Retained;
        let mut targets = Retained::new(self.targets.into_iter());
        while let Some(target) = targets.get_mut().next() {
            target.captured.give_up();
        }
        drop(targets.take());
    }
}

pub(crate) struct RootRegistrationLease {
    registry: Option<Arc<ProviderRegistry>>,
    provider: ProviderId,
    instance: ProviderInstanceId,
}

impl RootRegistrationLease {
    fn release(&mut self) -> Result<(), ProviderError> {
        use crate::copy_nested_retirement::Retained;
        let Some(registry) = self.registry.take() else {
            return Ok(());
        };
        let mut registry = Retained::new(registry);
        registry
            .get()
            .unregister_on_worker(&self.provider, self.instance)?;
        registry.take().release_on_worker()
    }
    pub(crate) fn release_on_worker(self: Arc<Self>) -> Result<(), ProviderError> {
        crate::copy_nested_retirement::provider_step(|| {
            let Some(mut owner) = Arc::into_inner(self) else {
                return Ok(());
            };
            owner.release()
        })
    }
}

impl Drop for RootRegistrationLease {
    fn drop(&mut self) {
        if let Some(context) = crate::copy_nested_retirement::current() {
            if let Err(error) = self.release() {
                context.record(crate::copy_nested_retirement::fs_error(error));
            }
        } else if let Some(registry) = &self.registry {
            let _ = registry.unregister(&self.provider, self.instance);
        }
    }
}

struct CapturedRootProvider {
    address: StoredLocation,
    opened: Mutex<Option<OpenedLocation>>,
}

impl FilesystemProvider for CapturedRootProvider {
    fn release_on_worker(self: Arc<Self>) -> Result<(), ProviderError> {
        crate::copy_nested_retirement::provider_step(|| {
            let Some(mut owner) = Arc::into_inner(self) else {
                return Ok(());
            };
            let opened = owner
                .opened
                .get_mut()
                .unwrap_or_else(|error| error.into_inner())
                .take();
            if let Some(opened) = opened {
                crate::copy_nested_retirement::release_mount(opened.mount)?;
            }
            Ok(())
        })
    }
    fn resolve(
        &self,
        address: &StoredLocation,
        cancel: &Cancellation,
    ) -> Result<OpenedLocation, ProviderError> {
        check_cancel(cancel)?;
        if address != &self.address {
            return Err(ProviderError::StaleReference);
        }
        self.opened
            .lock()
            .map_err(|_| ProviderError::Failed("Captured root is unavailable.".into()))?
            .take()
            .ok_or(ProviderError::StaleReference)
    }
}

impl WorkerBudget {
    pub(crate) fn listing(&self) -> Arc<Semaphore> {
        self.listing.clone()
    }

    pub(crate) fn new(listing: Arc<Semaphore>) -> Self {
        Self {
            listing,
            branch: Arc::new(Semaphore::new(1)),
            mutation: crate::transfer_leases::namespace_gate(),
        }
    }

    pub(crate) fn with_mutation_gate(mut self, mutation: Arc<Semaphore>) -> Self {
        self.mutation = mutation;
        self
    }

    /// Maintenance reconciles state after transfers, so it excludes all of them
    /// (every share of the namespace gate) through its list/apply step. Explicit,
    /// recursive and probe listings show the live namespace and take no share:
    /// browsing never waits for, or delays, a transfer.
    fn acquire(&self, maintenance: bool) -> Result<Option<WorkerPermit>, ProviderError> {
        let mutation = if maintenance {
            match self
                .mutation
                .clone()
                .try_acquire_many_owned(crate::transfer_leases::NAMESPACE_WEIGHT)
            {
                Ok(permit) => Some(permit),
                Err(TryAcquireError::NoPermits) => return Ok(None),
                Err(TryAcquireError::Closed) => return Err(ProviderError::Unavailable),
            }
        } else {
            None
        };
        let branch = match self.branch.clone().try_acquire_owned() {
            Ok(permit) => permit,
            Err(TryAcquireError::NoPermits) => return Ok(None),
            Err(TryAcquireError::Closed) => return Err(ProviderError::Unavailable),
        };
        let listing = match self.listing.clone().try_acquire_owned() {
            Ok(permit) => permit,
            Err(TryAcquireError::NoPermits) => return Ok(None),
            Err(TryAcquireError::Closed) => return Err(ProviderError::Unavailable),
        };
        Ok(Some(WorkerPermit {
            _listing: listing,
            _branch: branch,
            _mutation: mutation,
        }))
    }
}

impl Session {
    /// Later builds leave hidden rows out, or list them again. The next build
    /// (a maintenance refresh, reprojection or branch change) publishes it.
    pub(crate) fn set_hide_hidden(&mut self, hide: bool) {
        self.options.hide_hidden = hide;
    }
    pub(crate) fn retains_row(&self, row: TreeRowId) -> bool {
        self.projection_state.branch(row).is_some()
    }
    pub(crate) fn size_sort(
        &mut self,
        sizes: Arc<HashMap<TreeRowId, midnight_core::FolderSize>>,
    ) -> Arc<HashMap<TreeRowId, midnight_core::FolderSize>> {
        std::mem::replace(&mut self.options.sizes, sizes)
    }
    pub(crate) fn reproject_request(
        &mut self,
        request: &midnight_core::TreeReprojectRequest,
        cancel: &Cancellation,
    ) -> Result<TreePublication, ProviderError> {
        let cancel = self.lifetime.linked(cancel);
        check_cancel(&cancel)?;
        self.check_view(&request.view)?;
        if request.request.0 == 0
            || request.request.0 <= self.last_request.0
            || request.selection_revision != self.selection.revision
            || !Arc::ptr_eq(&request.selection, &self.selection.snapshot)
            || !Arc::ptr_eq(request.selection.basis(), &request.view)
        {
            return Err(ProviderError::StaleReference);
        }
        request
            .options
            .filter
            .validate_bounds()
            .map_err(ProviderError::InvalidResponse)?;
        request
            .options
            .search
            .validate_bounds()
            .map_err(ProviderError::InvalidResponse)?;
        let options = ProjectionOptions {
            sizes: self.options.sizes.clone(),
            sort: request.options.sort,
            filter: request.options.filter.clone(),
            search: request.options.search.clone(),
            locale: self.options.locale.clone(),
            hide_hidden: self.options.hide_hidden,
        };
        // build() also updates occurrence records and locale keys. Keep that
        // bounded bookkeeping private until the complete replacement succeeds.
        let mut state = self.projection_state.clone();
        let projection = state.build(
            &self.tree,
            &self.projection.root,
            self.projection.stamp.session,
            Some(&self.projection),
            &options,
            &cancel,
        )?;
        let selection = self.selection.rebased(projection.clone())?;
        let publication = TreePublication::new(
            projection.clone(),
            selection.revision,
            selection.snapshot.clone(),
        )
        .map_err(ProviderError::InvalidResponse)?;
        check_cancel(&cancel)?;
        self.projection_state = state;
        self.projection = projection;
        self.selection = selection;
        self.built_sizes = options.sizes.clone();
        self.built_hide_hidden = options.hide_hidden;
        self.options = options;
        self.last_request = request.request;
        self.selection_seeded = true;
        Ok(publication)
    }

    pub(crate) fn new(
        root: TreeRootSnapshot,
        opened: OpenedLocation,
        registry: Arc<ProviderRegistry>,
        budget: WorkerBudget,
        options: ProjectionOptions,
        cancel: &Cancellation,
        reports: crate::ReportArena,
    ) -> Result<Self, ProviderError> {
        preflight_root(&root, cancel)?;
        let session = next_session(&NEXT_SESSION)?;
        let provider = ProviderId::new(&format!("inline-tree.{}", session.0))
            .map_err(|_| ProviderError::ResourceLimited)?;
        let address = StoredLocation::new(
            provider.clone(),
            NonZeroU32::MIN,
            Arc::from(session.0.to_le_bytes()),
        );
        let instance = registry.register(
            provider.clone(),
            Arc::new(CapturedRootProvider {
                address: address.clone(),
                opened: Mutex::new(Some(opened)),
            }),
        )?;
        let registration = Arc::new(RootRegistrationLease {
            registry: Some(registry.clone()),
            provider,
            instance,
        });
        let location = registry.resolve(&address, cancel)?;
        let mut tree = DirectoryTree::new(location, TreeLimits::default(), reports.clone())?;
        let work = tree
            .request(tree.root(), TreeRequest::Expand)?
            .with_cancellation(cancel);
        if !tree.apply(work.run()) {
            return Err(ProviderError::StaleReference);
        }
        if let Some(error) = tree.state(tree.root()).and_then(|root| root.error) {
            return Err(error);
        }
        check_cancel(cancel)?;
        let mut projection_state = ProjectionState::new(&tree, &root)?;
        let projection = projection_state.build(&tree, &root, session, None, &options, cancel)?;
        let selection = Selection::from_root(
            projection.clone(),
            SelectionRevision(0),
            &TreeRootSelection::Empty,
        )?;
        Ok(Self {
            reports,
            tree,
            registration,
            budget,
            lifetime: cancel.child(),
            projection_state,
            projection,
            selection,
            selection_seeded: false,
            accepted: None,
            built_sizes: options.sizes.clone(),
            built_hide_hidden: options.hide_hidden,
            options,
            queue: VecDeque::new(),
            versions: HashMap::new(),
            next_work: 1,
            last_request: TreeRequestId(0),
            maintenance: None,
            refresh_pending: None,
            prefer_maintenance: true,
            recursive: None,
            recursive_batch: None,
            recursive_notice: None,
            branch_notices: VecDeque::new(),
            recursive_publication: false,
            watch_cache: HashMap::new(),
            watch_failure: None,
        })
    }

    pub(crate) fn projection(&self) -> &Arc<TreeProjection> {
        &self.projection
    }

    /// Migrate the flat selection before its first publication/acknowledgment.
    pub(crate) fn seed_selection(
        &mut self,
        revision: SelectionRevision,
        selected: &TreeRootSelection,
    ) -> Result<(), ProviderError> {
        if self.accepted.is_some() || revision < self.selection.revision {
            return Err(ProviderError::StaleReference);
        }
        let selection = Selection::from_root(self.projection.clone(), revision, selected)?;
        if self.selection_seeded && revision == self.selection.revision {
            return if selection.snapshot.bits() == self.selection.snapshot.bits() {
                Ok(())
            } else {
                Err(ProviderError::StaleReference)
            };
        }
        self.selection = selection;
        self.selection_seeded = true;
        Ok(())
    }

    /// The current projection and selection. Reading them sends nothing, so a
    /// recursive batch's publication stays due (`take_recursive_publication`);
    /// a publication that is sent is made by [`Session::publish`].
    pub(crate) fn publication(&mut self) -> Result<TreePublication, ProviderError> {
        let publication = TreePublication::new(
            self.projection.clone(),
            self.selection.revision,
            self.selection.snapshot.clone(),
        )
        .map_err(|message| ProviderError::Failed(message.into()))?;
        // Publishing the initial empty selection establishes revision zero too.
        self.selection_seeded = true;
        Ok(publication)
    }

    /// The publication to send as `Published`: it shows the current projection,
    /// so it includes a recursive batch's publication that was still due.
    pub(crate) fn publish(&mut self) -> Result<TreePublication, ProviderError> {
        let publication = self.publication()?;
        self.recursive_publication = false;
        Ok(publication)
    }

    pub(crate) fn select(&mut self, request: &TreeSelectionRequest) -> Result<(), ProviderError> {
        self.rollback_unpublished();
        self.check_view(&request.view)?;
        self.selection.apply(request)
    }

    pub(crate) fn reproject(
        &mut self,
        options: ProjectionOptions,
        cancel: &Cancellation,
    ) -> Result<(), ProviderError> {
        let mut state = self.projection_state.clone();
        let projection = match state.build(
            &self.tree,
            &self.projection.root,
            self.projection.stamp.session,
            Some(&self.projection),
            &options,
            cancel,
        ) {
            Ok(projection) => projection,
            Err(error) => {
                self.projection_state.advance_high_water(&state);
                return Err(error);
            }
        };
        let selection = match self.selection.rebased(projection.clone()) {
            Ok(selection) => selection,
            Err(error) => {
                self.projection_state.advance_high_water(&state);
                return Err(error);
            }
        };
        self.built_sizes = options.sizes.clone();
        self.built_hide_hidden = options.hide_hidden;
        self.options = options;
        self.projection_state = state;
        self.projection = projection;
        self.selection = selection;
        Ok(())
    }

    pub(crate) fn update_projection(&mut self, cancel: &Cancellation) -> Result<(), ProviderError> {
        self.reproject(self.options.clone(), cancel)
    }

    pub(crate) fn commit(&mut self, projection: &Arc<TreeProjection>) -> bool {
        if !Arc::ptr_eq(&self.projection, projection) {
            return false;
        }
        self.accepted = Some(projection.clone());
        true
    }

    /// The UI has acknowledged the exact current projection.
    pub(crate) fn projection_accepted(&self) -> bool {
        self.accepted
            .as_ref()
            .is_some_and(|accepted| Arc::ptr_eq(accepted, &self.projection))
    }

    /// The controller proves this Arc was emitted and has not yet been acknowledged.
    /// A provider completion may have advanced the private projection meanwhile.
    pub(crate) fn acknowledge_emitted(&mut self, view: &Arc<TreeProjection>) -> bool {
        let stamp = self.projection.stamp;
        if view.stamp.pane != stamp.pane
            || view.stamp.navigation != stamp.navigation
            || view.stamp.session != stamp.session
            || view.stamp.revision.0 > stamp.revision.0
            || self
                .accepted
                .as_ref()
                .is_some_and(|accepted| accepted.stamp.revision.0 > view.stamp.revision.0)
        {
            return false;
        }
        self.accepted = Some(view.clone());
        true
    }

    /// Single-row gestures retain exact acknowledged occurrence authority across
    /// unrelated background publications. Replaced/removed/hidden rows never rebind.
    fn check_row_view(
        &self,
        view: &Arc<TreeProjection>,
        row: TreeRowId,
    ) -> Result<(), ProviderError> {
        if self
            .accepted
            .as_ref()
            .is_none_or(|accepted| !Arc::ptr_eq(accepted, view))
        {
            return Err(ProviderError::StaleReference);
        }
        let before = view
            .index
            .row_positions
            .get(&row)
            .and_then(|position| view.rows.get(*position))
            .ok_or(ProviderError::StaleReference)?;
        let current = self
            .projection
            .index
            .row_positions
            .get(&row)
            .and_then(|position| self.projection.rows.get(*position))
            .ok_or(ProviderError::StaleReference)?;
        if before.parent != current.parent
            || before.entry.kind != current.entry.kind
            || before.context_only != current.context_only
        {
            return Err(ProviderError::StaleReference);
        }
        self.visible_branch(row)?;
        Ok(())
    }

    fn check_stamp(&self, stamp: TreeViewStamp) -> Result<(), ProviderError> {
        if stamp != self.projection.stamp
            || self
                .accepted
                .as_ref()
                .is_none_or(|view| !Arc::ptr_eq(view, &self.projection))
        {
            return Err(ProviderError::StaleReference);
        }
        Ok(())
    }

    fn visible_branch(&self, row: TreeRowId) -> Result<BranchId, ProviderError> {
        if !self.projection.index.row_positions.contains_key(&row) {
            return Err(ProviderError::StaleReference);
        }
        self.projection_state
            .branch(row)
            .ok_or(ProviderError::StaleReference)
    }

    fn check_view(&self, view: &Arc<TreeProjection>) -> Result<(), ProviderError> {
        self.check_stamp(view.stamp)?;
        if !Arc::ptr_eq(view, &self.projection) {
            return Err(ProviderError::StaleReference);
        }
        Ok(())
    }

    pub(crate) fn branch(
        &mut self,
        view: &Arc<TreeProjection>,
        request: TreeRequestId,
        row: TreeRowId,
        action: BranchAction,
    ) -> Result<(), ProviderError> {
        self.rollback_unpublished();
        self.check_row_view(view, row)?;
        if request.0 == 0 || request.0 <= self.last_request.0 {
            return Err(ProviderError::StaleReference);
        }
        let branch = self.visible_branch(row)?;
        let display = &self.projection.rows[self.projection.index.row_positions[&row]];
        if display.disclosure == midnight_core::TreeDisclosure::None
            || (action == BranchAction::Probe && display.expanded)
        {
            return Err(ProviderError::Unsupported);
        }
        self.last_request = request;
        if action == BranchAction::ExpandRecursive {
            self.start_recursive(branch, row, request);
            return Ok(());
        }
        if action == BranchAction::Collapse {
            self.exclude_recursive(branch);
            self.queue
                .retain(|pending| !in_subtree(&self.tree, pending.branch, branch));
            self.versions
                .retain(|id, _| !in_subtree(&self.tree, *id, branch));
            self.tree.collapse(branch);
            return Ok(());
        }
        let kind = match action {
            BranchAction::Probe => TreeRequest::Probe,
            BranchAction::Expand => TreeRequest::Expand,
            BranchAction::Refresh => TreeRequest::Refresh,
            BranchAction::ExpandRecursive | BranchAction::Collapse => unreachable!(),
        };
        self.enqueue(branch, row, kind, request)
    }

    fn enqueue(
        &mut self,
        branch: BranchId,
        row: TreeRowId,
        kind: TreeRequest,
        request: TreeRequestId,
    ) -> Result<(), ProviderError> {
        let existing = self
            .queue
            .iter()
            .position(|pending| pending.branch == branch);
        if let Some(position) = existing {
            if kind == TreeRequest::Probe {
                return Ok(());
            }
            self.queue.remove(position);
        } else if self.queue.len() >= QUEUE_CAPACITY {
            // Viewport probes are optional read-ahead. Each completed publication
            // requests the visible range again, so defer excess checks instead of
            // reporting ordinary backpressure as a filesystem failure.
            if kind == TreeRequest::Probe {
                return Ok(());
            }
            // A user's expansion must not be rejected because speculative probes
            // filled the queue. Preserve all explicit commands and the hard bound.
            let position = self
                .queue
                .iter()
                .rposition(|pending| pending.kind == TreeRequest::Probe)
                .ok_or(ProviderError::ResourceLimited)?;
            if let Some(retired) = self.queue.remove(position) {
                self.versions.remove(&retired.branch);
            }
        }
        let version = self.next_work;
        self.next_work = version
            .checked_add(1)
            .ok_or(ProviderError::ResourceLimited)?;
        self.versions.insert(branch, version);
        self.queue.push_back(PendingBranch {
            branch,
            origin: WorkOrigin::User { row },
            kind,
            version,
            request,
        });
        Ok(())
    }

    pub(crate) fn viewport(
        &mut self,
        view: &Arc<TreeProjection>,
        visible: &[TreeRowId],
    ) -> Result<(), ProviderError> {
        self.check_view(view)?;
        if visible.len() > VIEWPORT_CAPACITY {
            return Err(ProviderError::ResourceLimited);
        }
        self.queue
            .retain(|pending| pending.kind != TreeRequest::Probe);
        for row in visible {
            let branch = self.visible_branch(*row)?;
            if self.tree.disclosure(branch) == Some(Disclosure::Unknown) {
                self.enqueue(branch, *row, TreeRequest::Probe, TreeRequestId(0))?;
            }
        }
        Ok(())
    }

    pub(crate) fn queued(&self) -> usize {
        self.queue.len()
            + usize::from(self.recursive_ready())
            + usize::from(self.refresh_pending.is_some())
            + self
                .maintenance
                .as_ref()
                .map_or(0, |maintenance| maintenance.remaining.len())
    }

    /// Call only while no branch job of this session is in flight.
    pub(crate) fn take_work(&mut self) -> Result<Option<BranchJob>, ProviderError> {
        let batching = self.recursive_batch_active();
        if !batching {
            self.start_pending_refresh();
            self.skip_removed_refresh_branches();
            // A probe is optional read-ahead for a still-unknown row. Expansion,
            // a refresh or a recursive walk may have answered it meanwhile.
            let tree = &self.tree;
            self.queue.retain(|pending| match pending.kind {
                TreeRequest::Probe => tree.disclosure(pending.branch) == Some(Disclosure::Unknown),
                TreeRequest::Expand | TreeRequest::Refresh => tree.contains(pending.branch),
            });
            self.versions.retain(|branch, _| tree.contains(*branch));
        }
        if self.queued() == 0 {
            return Ok(None);
        }
        let maintenance = !batching && self.runnable_maintenance();
        let Some(permit) = self.budget.acquire(maintenance)? else {
            return Ok(None);
        };
        let pending = if maintenance {
            self.take_refresh_branch()?
        } else if (batching
            || !self
                .queue
                .iter()
                .any(|pending| pending.kind != TreeRequest::Probe))
            && self.recursive_ready()
        {
            let Some(pending) = self.take_recursive_branch()? else {
                return Ok(None);
            };
            self.prefer_maintenance = true;
            pending
        } else {
            let position = self
                .queue
                .iter()
                .position(|pending| pending.kind != TreeRequest::Probe)
                .unwrap_or(0);
            let Some(pending) = self.queue.remove(position) else {
                return Ok(None);
            };
            self.prefer_maintenance = true;
            pending
        };
        let work = match self.tree.request(pending.branch, pending.kind) {
            Ok(work) => work.with_cancellation(&self.lifetime),
            Err(error) => {
                match pending.origin {
                    WorkOrigin::Recursive { .. } => {
                        // Pausing publishes the walk's batch; no listing runs for it.
                        drop(permit);
                        self.pause_recursive(&error)?;
                    }
                    WorkOrigin::User { row } => self.reject_branch(pending, row, &error),
                    WorkOrigin::Maintenance => return Err(error),
                }
                return Ok(None);
            }
        };
        Ok(Some(BranchJob {
            stamp: self.projection.stamp,
            pending,
            work,
            permit,
            registration: self.registration.clone(),
        }))
    }

    /// A user's branch request whose listing cannot start (for example while every
    /// request permit of the tree is held) stays local to that row. Probes are
    /// optional and silent.
    fn reject_branch(&mut self, pending: PendingBranch, row: TreeRowId, error: &ProviderError) {
        if self.versions.get(&pending.branch) == Some(&pending.version) {
            self.versions.remove(&pending.branch);
        }
        if pending.kind != TreeRequest::Probe {
            // Bounded like the request queue; the worker drains it after every pump.
            if self.branch_notices.len() >= QUEUE_CAPACITY {
                self.branch_notices.pop_front();
            }
            self.branch_notices
                .push_back(midnight_core::TreeEvent::Rejected {
                    stamp: self.projection.stamp,
                    request: pending.request,
                    row,
                    error: crate::tree_diagnostics::diagnostic(&self.reports, error),
                });
        }
    }

    /// The oldest unreported row rejection.
    pub(crate) fn take_branch_notice(&mut self) -> Option<midnight_core::TreeEvent> {
        self.branch_notices.pop_front()
    }

    pub(crate) fn apply(
        &mut self,
        completion: BranchCompletion,
        cancel: &Cancellation,
    ) -> Result<bool, ProviderError> {
        let failed = completion.result.failed();
        let applied = self.apply_completion(completion, cancel);
        // The completion and its result are gone, and a pane runs one branch job at
        // a time, so no branch work or result of this tree is outstanding (the tree
        // skips otherwise) and no call of the mount is in flight (the lease's reclaim
        // gate skips otherwise). Local checkpoints are committed or restored by now;
        // an unpublished recursive batch could still restore occurrences from its
        // checkpoint, so it defers reclamation until it is published or rolled back.
        if let Ok(published) = applied {
            self.tree.reclaim_after_completion(
                !self.recursive_batch_active(),
                failed || !published,
                &self.lifetime,
            );
        }
        applied
    }

    fn apply_completion(
        &mut self,
        completion: BranchCompletion,
        cancel: &Cancellation,
    ) -> Result<bool, ProviderError> {
        if matches!(completion.pending.origin, WorkOrigin::Maintenance) {
            return self.apply_refresh(completion, cancel);
        }
        if matches!(completion.pending.origin, WorkOrigin::Recursive { .. }) {
            return self.apply_recursive(completion, cancel);
        }
        let current = self.projection.stamp;
        let BranchCompletion {
            stamp,
            pending,
            result,
            ..
        } = completion;
        let branch = pending.branch;
        if stamp.pane != current.pane
            || stamp.navigation != current.navigation
            || stamp.session != current.session
            || self.versions.get(&branch) != Some(&pending.version)
        {
            return Ok(false);
        }
        self.versions.remove(&branch);
        let checkpoint = self.tree.checkpoint(branch);
        if !self.tree.apply(result) {
            return Ok(false);
        }
        let Err(error) = self.reproject(self.options.clone(), cancel) else {
            return Ok(true);
        };
        // The listing fits the tree budget but not the display projection (display
        // rows also carry full paths). Keep the published rows and report the
        // failure on the requested branch, as a refresh does; never end the session.
        self.tree.restore(checkpoint, branch, error.clone());
        if self.update_projection(cancel).is_ok() {
            return Ok(true);
        }
        // Even the diagnostic projection failed: keep the accepted publication.
        if let WorkOrigin::User { row } = pending.origin {
            self.reject_branch(pending, row, &error);
        }
        Ok(false)
    }

    pub(crate) fn capture_target(
        &self,
        view: &Arc<TreeProjection>,
        row: TreeRowId,
        cancel: &Cancellation,
    ) -> Result<CapturedTarget, ProviderError> {
        self.check_view(view)?;
        let branch = self.visible_branch(row)?;
        let position = view.index.row_positions[&row];
        if !view.rows[position].selectable || view.rows[position].context_only {
            return Err(ProviderError::Unsupported);
        }
        Ok(CapturedTarget {
            target: self.tree.resolve_entry_target(branch, cancel)?,
            _registration: self.registration.clone(),
        })
    }
}

impl BranchJob {
    #[cfg(test)]
    pub(crate) fn row(&self) -> TreeRowId {
        match self.pending.origin {
            WorkOrigin::User { row } => row,
            WorkOrigin::Recursive { row, .. } => row,
            WorkOrigin::Maintenance => panic!("maintenance has no visible row"),
        }
    }
    pub(crate) fn maintenance(&self) -> bool {
        matches!(self.pending.origin, WorkOrigin::Maintenance)
    }
    pub(crate) fn recursive(&self) -> bool {
        matches!(self.pending.origin, WorkOrigin::Recursive { .. })
    }
    /// Optional disclosure read-ahead, as opposed to an explicit Expand/Refresh.
    pub(crate) fn probe(&self) -> bool {
        self.pending.kind == TreeRequest::Probe
    }
    #[cfg(test)]
    pub(crate) fn request(&self) -> TreeRequestId {
        self.pending.request
    }

    pub(crate) fn run(self) -> BranchCompletion {
        // Listing every level below a folder is bulk disk work: each of its listings
        // takes a slot of the disk gate (Options › General › Disk I/O concurrency).
        // A folder the user expands lists at once.
        let disk = self.recursive().then(|| self.work.disk_slot()).flatten();
        let Self {
            stamp,
            pending,
            work,
            permit,
            registration,
        } = self;
        let result = work.run();
        drop(disk);
        // Keep admission through provider return, completion projection and cleanup.
        // Aborting an async waiter cannot release a running provider's slot.
        BranchCompletion {
            stamp,
            pending,
            result,
            _registration: registration,
            _permit: permit,
        }
    }
}

/// Call before optional provider capture too, to reject an over-limit tree before
/// allocating adapter caches. Its complete flat listing remains independent.
pub(crate) fn preflight_root(
    root: &TreeRootSnapshot,
    cancel: &Cancellation,
) -> Result<(), ProviderError> {
    check_cancel(cancel)?;
    // The hidden root also consumes one of the model's 10,000 occurrences.
    if !root.within_payload_budget() {
        return Err(ProviderError::ResourceLimited);
    }
    let mut bytes = 0usize;
    for entry in root.entries.iter() {
        check_cancel(cancel)?;
        bytes = bytes
            .saturating_add(std::mem::size_of_val(entry))
            .saturating_add(entry.path.capacity().saturating_mul(3))
            .saturating_add(entry.name.capacity().saturating_mul(2))
            .saturating_add(entry.display_name.capacity().saturating_mul(2))
            // `Entry` boxes its archive node: charge that allocation too.
            .saturating_add(entry.virtual_node.as_ref().map_or(0, |node| {
                std::mem::size_of::<midnight_core::ArchiveNode>()
                    .saturating_add(node.raw_name.len())
                    .saturating_add(node.display_name.capacity())
            }))
            .saturating_add(
                entry
                    .metadata
                    .localized_modified
                    .as_ref()
                    .map_or(0, |value| {
                        value.date.capacity().saturating_add(value.time.capacity())
                    }),
            );
        if bytes > TreeProjection::MAX_BYTES {
            return Err(ProviderError::ResourceLimited);
        }
    }
    Ok(())
}

fn in_subtree(tree: &DirectoryTree, mut branch: BranchId, ancestor: BranchId) -> bool {
    loop {
        if branch == ancestor {
            return true;
        }
        let Some(parent) = tree.state(branch).and_then(|state| state.parent) else {
            return false;
        };
        branch = parent;
    }
}

fn check_cancel(cancel: &Cancellation) -> Result<(), ProviderError> {
    if cancel.is_cancelled() {
        Err(ProviderError::Cancelled)
    } else {
        Ok(())
    }
}

fn next_session(counter: &AtomicU64) -> Result<TreeSessionId, ProviderError> {
    counter
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
            value.checked_add(1)
        })
        .map(TreeSessionId)
        .map_err(|_| ProviderError::ResourceLimited)
}

#[cfg(test)]
#[path = "tree_actor_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tree_actor_selection_tests.rs"]
mod selection_tests;

#[cfg(test)]
#[path = "tree_mask_selection_tests.rs"]
mod mask_selection_tests;

#[cfg(test)]
#[path = "tree_action_capture_tests.rs"]
mod action_capture_tests;

#[cfg(test)]
#[path = "tree_reproject_tests.rs"]
mod reproject_tests;
