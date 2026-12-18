#![forbid(unsafe_code)]

mod archive_selection;
mod archive_shared;
mod archive_sizes;
mod archives;
pub use archives::ArchiveCapture;
pub use authorized_sessions::ElevatedReads;
mod authorized_sessions;
mod captured_native;
mod checksum;
mod checksum_actor;
mod clipboard;
mod clipboard_image;
mod clipboard_text;
mod comparator_policy_lifetime;
mod elevated_changes;
pub use comparator_policy_lifetime::{
    ComparisonPolicy, ComparisonPolicyPinError, ComparisonPolicySource,
};
mod comparison;
mod copy_fence;
mod copy_finished;
mod copy_namespace;
mod copy_nested_retirement;
mod copy_operations;
mod copy_services;
mod desktop;
mod desktop_external_compare;
pub use desktop_external_compare::{
    ExternalCompareCaptureError, ExternalCompareNativeCapture, ExternalComparisonFrontDoor,
};
mod diagnostic_text;
mod directory_listing;
use directory_listing::{ListingTask, list_directory};
mod drag_drop;
mod elevation;
#[cfg(test)]
mod engine_command_admission_fixture;
mod engine_commands;
#[cfg(test)]
mod engine_comparator_policy_tests;
#[cfg(test)]
mod test_wait;
pub use engine_commands::{
    CommandChannelError, CommandPermit, CommandReceiver, CommandSendError, CommandSender,
    OwnedCommandPermit,
};
mod engine_configuration;
mod engine_lifetime;
pub use engine_configuration::{
    AuditedLocaleSlot, AuditedTransferSlot, ServiceAlreadyConfigured, ServiceSlot,
};
mod engine_run;
mod report_arena;
pub use report_arena::ReportArena;
mod resident_tasks;
mod retirement;
mod task_lifetime;
pub use engine_lifetime::EngineLifetime;
pub use engine_run::EngineRun;
#[cfg(test)]
mod engine_lifecycle_tests;
#[cfg(test)]
mod engine_resident_tests;
mod entry_sizes;
mod feed_projection;
mod file_list_actor;
mod file_list_output;
mod file_list_records;
mod file_list_worker;
mod file_targets;
mod filename_colors;
mod filters;
mod find;
#[cfg(test)]
mod find_content_speed_measure_tests;
mod find_feed_sizes;
#[cfg(test)]
mod find_name_speed_measure_tests;
mod find_sort;
#[cfg(test)]
mod find_sort_bench_tests;
mod find_worker;
mod folder_presence;
mod folder_size_totals;
mod folder_sizes;
mod fonts;
mod free_space;
mod hidden_entries;
#[cfg(test)]
mod hot_path_measure_tests;
mod installation_notice;
mod license_notices;
mod listing_refresh;
mod mask_selection;
#[cfg(all(test, windows))]
#[path = "../tests/support/checksum_verify_links_windows.rs"]
mod native_test_links;
#[cfg(all(test, target_os = "linux"))]
#[path = "../tests/support/checksum_verify_links_linux.rs"]
mod native_test_links;
mod navigation_fallback;
#[cfg(test)]
mod navigation_fallback_tests;
#[cfg(all(test, unix))]
mod navigation_fallback_unix_tests;
#[cfg(all(test, windows))]
mod navigation_fallback_windows_tests;
mod navigation_ordering;
mod network_neighborhood;
mod not_a_folder;
#[cfg(test)]
mod not_a_folder_tests;
mod operation_throughput;
mod operations;
#[cfg(test)]
mod outbox_tests;
mod path_picker;
mod preferences;
mod preferences_file;
mod private_spool;
pub mod providers;
pub mod reclaim;
mod rectangle_summary;
mod scan_cache;
mod search;
mod search_results;
mod selection;
mod selection_sizes;
mod shell_menu;
mod size_warning_requests;
mod size_warnings;
pub mod snapshot;
mod streaming_selection;
#[cfg(test)]
mod task_service_tests;
mod transfer_composition;
mod transfer_destination;
mod transfer_leases;
mod tree_actor;
mod tree_clipboard;
mod tree_controller;
mod tree_copy;
mod tree_delete;
mod tree_diagnostics;
mod tree_editor;
mod tree_metadata;
mod tree_projection;
mod tree_rename;
mod tree_roots;
mod tree_selection;
mod tree_sizes;
mod user_command_output;
mod user_command_prepare;
mod user_command_runtime;
mod user_commands;
mod verified_output;
mod viewed_image;
mod viewer_plugins;
mod volume_information;
mod volumes;
mod watch;
#[path = "copy_retirement.rs"]
mod worker_retirement;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use midnight_core::{
    Cancellation, Command, DesktopServices, Entry, EntryKind, Event, FileSystem, FolderSize,
    FolderSizeScanId, IconKey, NavigationId, PaneId, SettingsService, SortSpec, WatchService,
    sort_entries_with_sizes,
};
use midnight_work_budget::resident;
use resident_tasks::ResidentTasks;
use tokio::{
    runtime::Handle,
    sync::{Semaphore, mpsc},
    task::{AbortHandle, JoinSet},
};

// The one fill-when-absent rule for localized modification times. The Find worker
// hosts it because tests compile that worker standalone.
use find_worker::localize_metadata;

const BATCH_SIZE: usize = 128;
/// Upper bound for actors and resident workers to finish retirement at shutdown.
const ACTOR_SHUTDOWN: std::time::Duration = std::time::Duration::from_secs(5);

fn spawn_resident(
    spawner: &resident::Spawner,
    actor: &str,
    work: resident::Work,
) -> Option<resident::Ticket> {
    let transient = Handle::current();
    match spawner.spawn(&transient, work) {
        Ok(ticket) => Some(ticket),
        Err(refused) => {
            eprintln!("Engine {actor} worker refused: {:?}", refused.reason());
            // Keep preexisting guarded captures intact if the runtime drops the
            // finite retirement task before it can run.
            let work = refused.into_work();
            transient.spawn_blocking(move || drop(work));
            None
        }
    }
}

#[derive(Clone)]
struct Outbox {
    sender: mpsc::Sender<Event>,
    wakeup: Arc<dyn Fn() + Send + Sync>,
}

/// What a coalescing worker does after [`Outbox::send_if_latest`].
enum Coalesced {
    /// The answer was queued, or dropped as stale: wait for the next request.
    Done,
    /// A newer request arrived first: answer it at once.
    Newer,
    /// The input or the outbox closed: stop.
    Closed,
}

impl Outbox {
    async fn send(&self, event: Event) -> bool {
        if self.sender.send(event).await.is_err() {
            return false;
        }
        (self.wakeup)();
        true
    }

    /// Marks `finished` and queues `event` with no await between them. A task aborted
    /// while it waits for room has not marked itself, so whoever drops it answers in
    /// its place; a marked one has its event queued.
    async fn send_marked(&self, event: Event, finished: &AtomicBool) -> bool {
        let Ok(permit) = self.sender.reserve().await else {
            return false;
        };
        finished.store(true, Ordering::Release);
        permit.send(event);
        (self.wakeup)();
        true
    }

    /// A coalescing worker's answer: queued once there is room if the request it answers is
    /// still the latest in `input`, and dropped otherwise. A newer request that arrives
    /// first wins over the wait for room. The borrow of `input` ends before the wakeup.
    async fn send_if_latest<T>(
        &self,
        input: &mut tokio::sync::watch::Receiver<T>,
        is_latest: impl Fn(&T) -> bool,
        event: Event,
    ) -> Coalesced {
        tokio::select! {
            biased;
            changed = input.changed() => {
                if changed.is_err() { Coalesced::Closed } else { Coalesced::Newer }
            }
            permit = self.sender.reserve() => {
                let Ok(permit) = permit else { return Coalesced::Closed; };
                let sent = {
                    let latest = input.borrow();
                    if is_latest(&latest) {
                        permit.send(event);
                        true
                    } else {
                        false
                    }
                };
                if sent {
                    (self.wakeup)();
                }
                Coalesced::Done
            }
        }
    }

    fn blocking_send(&self, mut event: Event, cancel: &Cancellation) -> bool {
        loop {
            if cancel.is_cancelled() {
                return false;
            }
            match self.sender.try_send(event) {
                Ok(()) => {
                    (self.wakeup)();
                    return !cancel.is_cancelled();
                }
                Err(mpsc::error::TrySendError::Closed(_)) => return false,
                Err(mpsc::error::TrySendError::Full(unsent)) => event = unsent,
            }
            // A full UI queue must not strand a cancelled native worker or its permit.
            std::thread::park_timeout(std::time::Duration::from_millis(10));
        }
    }
}

struct Request {
    navigation: NavigationId,
    cancel: Cancellation,
    tasks: Vec<AbortHandle>,
}

impl Request {
    fn cancel(&self) {
        self.cancel.cancel();
        for task in &self.tasks {
            task.abort();
        }
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub struct Engine {
    services: retirement::WorkerOwned<EngineServices>,
    run: retirement::RetirementLease,
    commands: Option<retirement::RetirementLease>,
    copy_admission: copy_operations::Admission,
    comparator_policies: comparator_policy_lifetime::ComparatorPolicies,
    resources: engine_lifetime::Resources,
}

#[derive(Clone)]
struct EngineServices {
    /// Whether to check the installation at startup (`enable_installation_notice`).
    installation_notice: bool,
    shared_native: Option<midnight_native_filesystem_host::SharedInstalledProvider>,
    qualified_transfers: Option<transfer_composition::QualifiedTransferInstallation>,
    qualified_locale: Option<transfer_composition::QualifiedLocaleInstallation>,
    elevation: Option<Arc<dyn midnight_core::ElevatedDirectoryService>>,
    /// The panes' authorization sessions, shared with the host's content reads
    /// ([`ElevatedReads`]).
    authorized_sessions: authorized_sessions::AuthorizedSessions,
    archive_capture: Option<ArchiveCapture>,
    navigation_fallback: Option<Arc<dyn midnight_core::NavigationFallbackService>>,
    user_commands: Option<Arc<dyn midnight_core::UserCommandService>>,
    find: Option<Arc<dyn midnight_core::FindService>>,
    locale: Option<Arc<dyn midnight_core::LocaleService>>,
    network: Option<Arc<dyn midnight_core::NetworkService>>,
    mutations: Option<Arc<dyn midnight_core::MutationService>>,
    filesystem: Arc<dyn FileSystem>,
    outbox: Outbox,
    desktop: Option<Arc<dyn DesktopServices>>,
    watch: Option<Arc<dyn WatchService>>,
    settings: Option<Arc<dyn SettingsService>>,
    editor: Option<Arc<dyn midnight_core::EditorService>>,
    clipboard: Option<Arc<dyn midnight_core::ClipboardService>>,
    shell_menu: Option<Arc<dyn midnight_core::ShellMenuService>>,
    path_picker: Option<Arc<dyn midnight_core::PathPickerService>>,
    transfers: Option<Arc<dyn midnight_core::TransferService>>,
    drag_drop: Option<Arc<dyn midnight_core::FileDragDropService>>,
}

#[derive(Default)]
struct SnapshotState {
    tree_notify: Option<tree_controller::RootReady>,
    network: Option<(NavigationId, Arc<[Entry]>)>,
    network_navigation: Option<NavigationId>,
    tree_root: Option<Arc<tree_roots::ReadyRoot>>,
    archive: Option<(NavigationId, Arc<[Entry]>)>,
    archive_navigation: Option<NavigationId>,
    archive_sort_sizes: Option<archive_sizes::published::Published>,
    committed: Option<CommittedSnapshot>,
    visible: Option<CommittedSnapshot>,
    pending: Option<NavigationId>,
    /// Later listings and tree projections of this pane leave hidden entries out
    /// (`Command::ShowHiddenEntries`).
    hide_hidden: bool,
    /// Hidden entries the committed listing left out, kept for its re-sorts.
    committed_hidden: usize,
}

impl SnapshotState {
    fn has_native_view(&self) -> bool {
        self.archive.is_none()
            && self.archive_navigation.is_none()
            && self.network.is_none()
            && self.network_navigation.is_none()
    }
}

#[derive(Clone)]
struct CommittedSnapshot {
    navigation: NavigationId,
    path: PathBuf,
    entries: Arc<[Entry]>,
    sizes: SharedSizes,
}

type Snapshots = Arc<retirement::WorkerOwned<Mutex<[SnapshotState; 2]>>>;

#[cfg(test)]
fn test_snapshots(states: [SnapshotState; 2]) -> Snapshots {
    let domain = retirement::RetirementDomain::try_start(1, 0).unwrap();
    Arc::new(domain.try_reserve().unwrap().own(Mutex::new(states)))
}
type SharedSizes = Arc<Mutex<HashMap<PathBuf, FolderSize>>>;

fn listing_failed(snapshots: &Snapshots, pane: PaneId, navigation: NavigationId) {
    let mut snapshots = snapshots.lock().unwrap_or_else(|error| error.into_inner());
    if snapshots[pane.index()].pending == Some(navigation) {
        snapshots[pane.index()].pending = None;
        if let Some(notify) = &snapshots[pane.index()].tree_notify {
            notify.notify(navigation);
        }
    }
}

struct SizeRequest {
    scan: FolderSizeScanId,
    navigation: NavigationId,
    path: PathBuf,
    sizes: SharedSizes,
    cancel: Cancellation,
    task: AbortHandle,
}

impl SizeRequest {
    /// Stops the scan and answers it: the UI keeps a scan running until a
    /// `FolderSizesFinished` names it, so a scan dropped without one would leave
    /// the panel's Calculate folder sizes only ever cancelling a scan that no
    /// longer exists. A scan that already finished has had its answer.
    async fn cancel(self, pane: PaneId, outbox: &Outbox) {
        let unanswered = !self.task.is_finished();
        let (navigation, scan) = (self.navigation, self.scan);
        self.cancel.cancel();
        self.task.abort();
        if unanswered {
            outbox
                .send(Event::FolderSizesFinished {
                    pane,
                    navigation,
                    scan,
                    cancelled: true,
                })
                .await;
        }
    }
}

impl Drop for SizeRequest {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.task.abort();
    }
}

impl Engine {
    /// Start resident workers and reserve cleanup before constructing providers.
    ///
    /// Returns an I/O error if a startup worker cannot start. No provider state
    /// has been accepted, and no Tokio runtime is required.
    pub fn lifetime() -> std::io::Result<EngineLifetime> {
        EngineLifetime::new()
    }

    /// Attach services to an already reserved lifetime; ownership is now protected
    /// even if the engine is discarded before `run` is called.
    pub fn new(
        lifetime: EngineLifetime,
        filesystem: Arc<dyn FileSystem>,
        events: mpsc::Sender<Event>,
    ) -> Self {
        Self::with_wakeup(lifetime, filesystem, events, Arc::new(|| {}))
    }

    /// The wakeup only schedules UI work; it must not touch UI objects directly.
    pub fn with_wakeup(
        lifetime: EngineLifetime,
        filesystem: Arc<dyn FileSystem>,
        events: mpsc::Sender<Event>,
        wakeup: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let services = EngineServices {
            installation_notice: false,
            shared_native: None,
            qualified_transfers: None,
            qualified_locale: None,
            elevation: None,
            authorized_sessions: authorized_sessions::AuthorizedSessions::default(),
            archive_capture: None,
            navigation_fallback: None,
            user_commands: None,
            find: None,
            locale: None,
            network: None,
            mutations: None,
            filesystem,
            desktop: None,
            watch: None,
            settings: None,
            editor: None,
            clipboard: None,
            shell_menu: None,
            path_picker: None,
            transfers: None,
            drag_drop: None,
            outbox: Outbox {
                sender: events,
                wakeup,
            },
        };
        let copy_admission =
            copy_operations::Admission::new(lifetime.resources.copies.domain.clone());
        Self {
            services: lifetime.services.own(services),
            run: lifetime.run,
            commands: Some(lifetime.commands),
            copy_admission,
            comparator_policies: comparator_policy_lifetime::ComparatorPolicies::new(
                lifetime.comparator_policies,
                Arc::new(midnight_core::FileComparatorPolicyStore::default()),
            ),
            resources: lifetime.resources,
        }
    }

    /// Use the host's process-pinned installed-native composition. Ordinary
    /// erased filesystems do not acquire its provider retirement provenance.
    pub fn with_shared_native_filesystem(
        lifetime: EngineLifetime,
        filesystem: midnight_native_filesystem_host::SharedInstalledProvider,
        events: mpsc::Sender<Event>,
        wakeup: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let mut engine = Self::with_wakeup(lifetime, filesystem.service(), events, wakeup);
        engine.services.shared_native = Some(filesystem);
        engine
    }

    /// Create the single admitted FIFO after configuring services. Receiver
    /// ownership is protected immediately, including before the first run poll.
    pub fn command_channel(
        &mut self,
        capacity: usize,
    ) -> Result<(CommandSender, CommandReceiver), CommandChannelError> {
        if capacity == 0 {
            return Err(CommandChannelError::InvalidCapacity);
        }
        let lease = self
            .commands
            .take()
            .ok_or(CommandChannelError::AlreadyConfigured)?;
        let (sender, receiver) =
            CommandSender::channel(capacity, self.copy_admission.clone(), lease);
        Ok((sender.with_external(self.external_comparisons()), receiver))
    }

    /// Synchronous metadata capture admission for the comparator worker.
    pub fn external_comparisons(&self) -> ExternalComparisonFrontDoor {
        self.resources.desktop.external.clone()
    }

    /// Accepted comparator policies shared with admitted comparison sessions.
    /// Kept outside EngineServices so child process lifetimes retain no policy.
    /// Backend composition only: the returned Arc must honor Core's backend
    /// final-drop contract if it outlives Engine/preferences ownership.
    pub fn comparator_policies(&self) -> Arc<midnight_core::FileComparatorPolicyStore> {
        self.comparator_policies.for_composition()
    }

    /// Guarded comparison policy composition for services that may outlive Engine.
    /// The dormant source and every session pin keep the guarded store, whose
    /// final drop (with the sets pins referenced) retires independently of Tokio.
    pub fn comparator_policy_source(&self) -> ComparisonPolicySource {
        ComparisonPolicySource::new(self.comparator_policies.clone())
    }

    /// Run commands admitted by this Engine's typed channel. A foreign receiver
    /// is retired without executing commands; it cannot borrow another budget.
    /// Completion follows the run retirement contract. Resident workers still
    /// in native code after the shutdown grace retain their ownership.
    pub fn run(self, commands: CommandReceiver) -> EngineRun {
        let comparator_policies = self.comparator_policies;
        let run = self.run;
        let active = (*self.services).clone();
        let scope = task_lifetime::TaskLifetime::new(Arc::new(self.services));
        if !self.copy_admission.same(&commands.admission) {
            return EngineRun::new(
                run,
                async move {
                    let _comparator_policies = comparator_policies;
                    let _resources = self.resources;
                    let _commands = commands;
                    eprintln!("Engine rejected a command receiver from another Engine.");
                },
                scope,
            );
        }
        EngineRun::new(
            run,
            active.run_inner(
                commands.inbox,
                self.resources,
                scope.clone(),
                self.copy_admission,
                comparator_policies,
            ),
            scope,
        )
    }
}

impl EngineServices {
    async fn run_inner(
        self,
        mut commands: retirement::WorkerOwned<engine_commands::CommandInbox>,
        resources: engine_lifetime::Resources,
        scope: task_lifetime::TaskLifetime,
        copy_admission: copy_operations::Admission,
        comparator_policies: comparator_policy_lifetime::ComparatorPolicies,
    ) {
        // Keep the unique owner outside the services/task graph. On cancellation,
        // later-declared controller stop controls drop before the owner seals.
        let resident_owner = resources.resident_owner;
        let resident = resources.resident;
        // Reserve capacity for each pane even when the other pane accumulates
        // uncancellable OS reads on unavailable media.
        let listing_budgets = [Arc::new(Semaphore::new(2)), Arc::new(Semaphore::new(2))];
        let auxiliary_budget = Arc::new(Semaphore::new(2));
        let network_budget = Arc::new(Semaphore::new(1));
        let mut locale_requested = false;
        let mut requests: [Option<Request>; 2] = [None, None];
        let denied_navigations = elevation::DeniedNavigations::default();
        let authorized_sessions = self.authorized_sessions.clone();
        let mut navigation_high_water: [Option<NavigationId>; 2] = [None, None];
        let mut tasks = JoinSet::new();
        // Copy/Move and mutation actors retire native ownership before the task drain.
        let mut actors = JoinSet::new();
        let mut resident_tasks = ResidentTasks::default();
        let external_comparator_service = self.user_commands.clone();
        let comparison_services = comparison::Services {
            find: self.find.clone(),
            transfer: self.transfers.clone(),
            scope: Some(scope.clone()),
        };
        let find_archives = self.archive_capture.clone().map(|capture| {
            Arc::new(find::InstalledArchives::new(capture)) as Arc<dyn find_worker::ArchiveSearch>
        });
        let mut find = find::Controller::with_archives(
            scope.clone(),
            resources.find,
            self.find.clone(),
            find_archives,
            self.locale.clone(),
            self.outbox.clone(),
            &mut tasks,
        );
        let selection = selection::Controller::new(self.outbox.clone(), &mut tasks);
        let (properties_sender, mut properties_ready) =
            mpsc::channel::<selection::PreparedProperties>(2);
        let properties_budget = Arc::new(Semaphore::new(2));
        let archive_selection_budget = Arc::new(Semaphore::new(2));
        let fonts = fonts::Controller::new(
            scope.clone(),
            self.settings.clone(),
            self.outbox.clone(),
            &mut tasks,
        );
        let license_notices = license_notices::Controller::new(
            scope.clone(),
            midnight_platform_common::license_notices::NoticeSources::beside_executable(),
            self.outbox.clone(),
            &mut tasks,
        );
        let viewer_plugins = viewer_plugins::Controller::new(self.outbox.clone(), &mut tasks);
        let installation = self.installation_notice.then(|| {
            let environment = installation_notice::Environment::installed(self.settings.clone());
            installation_notice::Controller::new(
                scope.clone(),
                self.outbox.clone(),
                environment,
                &mut tasks,
            )
        });
        let settings = self.settings.map(|service| {
            preferences::Controller::new(
                scope.clone(),
                service,
                self.outbox.clone(),
                &mut tasks,
                comparator_policies,
            )
        });
        let volume_notifications = self.watch.clone();
        let watcher = self.watch.map(|native| {
            watch::Controller::new(
                &resident,
                resources.watch,
                scope.clone(),
                self.filesystem.clone(),
                Some(native),
                self.outbox.clone(),
                &mut tasks,
            )
        });
        // Listings read creation times and link targets for a sort by them.
        let listing_desktop = self.desktop.clone();
        let mut desktop = desktop::Desktop::new(
            scope.clone(),
            resources.desktop,
            desktop::Processes {
                terminals: resources.user_command_processes,
                openers: resources.desktop_openers,
            },
            desktop::Services {
                desktop: self.desktop,
                locale: self.locale.clone(),
                capture: self.archive_capture.clone(),
            },
            self.outbox.clone(),
            &mut tasks,
        );
        let mut clipboard = clipboard::Controller::new(
            resident.clone(),
            resources.clipboard,
            scope.clone(),
            self.clipboard,
            self.outbox.clone(),
        );
        let mut size_warning_requests =
            size_warning_requests::Controller::new(resident.clone(), self.outbox.clone());
        let shell_menu = shell_menu::Controller::new(
            scope.clone(),
            resources.shell_menu,
            self.shell_menu,
            self.outbox.clone(),
        );
        let mut path_picker =
            path_picker::Controller::new(scope.clone(), self.path_picker, self.outbox.clone());
        let snapshots: Snapshots =
            Arc::new(resources.snapshots.own(Mutex::new(Default::default())));
        let mutation_gate = transfer_leases::namespace_gate();
        let preferences_files = preferences_file::Controller::new(
            scope.clone(),
            self.transfers.clone(),
            mutation_gate.clone(),
            self.outbox.clone(),
        );
        let trees = tree_controller::Controller::new(
            &resident,
            tree_controller::Services {
                scope: scope.clone(),
                shared_native: self.shared_native.clone(),
                qualified_locale: self.qualified_locale.clone(),
                filesystem: self.filesystem.clone(),
                locale: self.locale.clone(),
                reports: resources.reports.clone(),
                rename: resources.tree_rename,
            },
            listing_budgets.clone(),
            mutation_gate.clone(),
            snapshots.clone(),
            self.outbox.clone(),
            watcher.as_ref().map(watch::Controller::handle),
        );
        let folder_presence = folder_presence::Controller::new(
            &resident,
            scope.clone(),
            resources.reports.clone(),
            self.filesystem.clone(),
            snapshots.clone(),
            listing_budgets.clone(),
            self.outbox.clone(),
            &mut resident_tasks,
        )
        .with_authorizations(authorized_sessions.clone());
        let mut neighborhood = network_neighborhood::Controller::new(
            resources.network,
            scope.clone(),
            self.locale.clone(),
            self.outbox.clone(),
            snapshots.clone(),
            &mut tasks,
        );
        let mut archives = archives::Controller::new(
            resources.archives,
            scope.clone(),
            self.archive_capture,
            self.locale.clone(),
            self.outbox.clone(),
            snapshots.clone(),
            &mut tasks,
        );
        let comparison = comparison::Controller::with_services(
            snapshots.clone(),
            self.outbox.clone(),
            comparison_services,
            &mut tasks,
        );
        let filters = filters::Controller::new(self.outbox.clone(), &mut tasks);
        let filename_colors = filename_colors::Controller::new(self.outbox.clone(), &mut tasks);
        let mut file_lists = file_list_actor::Controller::new(
            resources.file_lists,
            scope.clone(),
            self.transfers.clone(),
            self.locale.clone(),
            mutation_gate.clone(),
            self.outbox.clone(),
            snapshots.clone(),
        );
        let user_commands = user_commands::Controller::new(
            resources.user_commands,
            self.user_commands,
            self.transfers.clone(),
            desktop.command_runtime(),
            self.outbox.clone(),
        );
        let checksums = checksum_actor::Controller::new(
            resources.checksums,
            self.transfers.clone(),
            Some(self.filesystem.clone()),
            self.outbox.clone(),
            mutation_gate.clone(),
        );
        let copies = copy_operations::Controller::with_admission(
            resources.copies,
            copy_admission,
            // `configure_audited_transfers` installs the qualified installation together
            // with every transfer service, so there is no unqualified production path.
            self.qualified_transfers
                .map(|installation| installation.with_locale(self.qualified_locale.clone())),
            self.outbox.clone(),
            mutation_gate.clone(),
            transfer_leases::IoBudget::new(midnight_work_budget::shared_io()),
            &mut actors,
        );
        let destination_creation = transfer_destination::Creation {
            mutations: self.mutations.clone(),
            gate: mutation_gate.clone(),
        };
        let operations = operations::Controller::new(
            resources.operations,
            operations::Services {
                mutation: self.mutations,
                locale: self.locale.clone(),
                transfer: self.transfers.clone(),
                elevation: self.elevation.clone(),
            },
            snapshots.clone(),
            self.outbox.clone(),
            mutation_gate,
            copies.admission().fence(),
            &mut actors,
        );
        // The Copy/Move dialog asks the transfer service what its destination does with links.
        let link_transfers = self.transfers.clone();
        let mut drag_drop = drag_drop::Controller::new(
            resident.clone(),
            resources.drag,
            drag_drop::Services {
                scope: scope.clone(),
                native: self.drag_drop,
                transfers: self.transfers,
            },
            snapshots.clone(),
            copies.admission(),
            self.outbox.clone(),
            &mut tasks,
        );
        let search = search::Controller::new(snapshots.clone(), self.outbox.clone(), &mut tasks);
        let rectangle_summaries =
            rectangle_summary::Controller::new(self.outbox.clone(), &mut tasks);
        let selected_sizes =
            selection_sizes::Controller::new(self.outbox.clone(), snapshots.clone(), &mut tasks);
        let archive_sizes = archive_sizes::Controller::new(
            &resident,
            resources.archive_sizes,
            resources.reports.clone(),
            snapshots.clone(),
            self.outbox.clone(),
        );
        let size_budget = Arc::new(Semaphore::new(2));
        let size_delivery_cancel = Cancellation::default();
        let size_io_budget = Arc::new(folder_sizes::IoBudget::new());
        let mut feed_sizes = find_feed_sizes::Controller::new(
            self.filesystem.clone(),
            self.outbox.clone(),
            size_budget.clone(),
            size_delivery_cancel.clone(),
            size_io_budget.clone(),
            scope.clone(),
            resources.reports.clone(),
        );
        let mut entry_sizes = entry_sizes::Controller::new(
            entry_sizes::Services {
                filesystem: self.filesystem.clone(),
                scope: scope.clone(),
                reports: resources.reports.clone(),
            },
            self.outbox.clone(),
            snapshots.clone(),
            size_budget.clone(),
            size_delivery_cancel.clone(),
            size_io_budget.clone(),
            selected_sizes.observer.clone(),
        );
        let mut size_requests: [Option<SizeRequest>; 2] = [None, None];
        let volumes = volumes::Controller::new(
            scope.clone(),
            self.filesystem.clone(),
            volumes::Services {
                locale: self.locale.clone(),
                notifications: volume_notifications,
            },
            self.outbox.clone(),
            desktop.volume_icon_sender(),
            desktop.context_sender(),
            &mut tasks,
        );
        let volume_information = volume_information::Controller::new(
            scope.clone(),
            self.filesystem.clone(),
            self.outbox.clone(),
            &mut tasks,
        );
        let space = free_space::Controller::new(
            scope.clone(),
            self.filesystem.clone(),
            self.outbox.clone(),
            auxiliary_budget,
            &mut tasks,
        );
        let transfer_destination = transfer_destination::Controller::new(
            scope.clone(),
            self.filesystem.clone(),
            link_transfers,
            destination_creation,
            self.outbox.clone(),
            &mut tasks,
        );

        loop {
            // Drain completions before accepting another continuously-ready command.
            while tasks.try_join_next().is_some() {}
            if feed_sizes.busy() {
                feed_sizes.tick(&mut tasks);
            }
            tokio::select! {
                Some(prepared) = properties_ready.recv() => {
                    desktop.properties(self.filesystem.clone(), prepared.request, prepared.paths, prepared.cancel, &mut tasks).await;
                }
                command = commands.recv() => {
                    let command = match command {
                        Some(engine_commands::Message::GuardedCopy(admitted)) => {
                            copies.enqueue_admitted(admitted);
                            continue;
                        }
                        Some(engine_commands::Message::GuardedExternalComparison(request)) => {
                            desktop.compare_external(external_comparator_service.clone(), request, &mut tasks);
                            continue;
                        }
                        Some(engine_commands::Message::Plain(command)) => Some(command.into_command()),
                        None => None,
                    };
                    let mut elevated = None;
                    let offer_elevation = self.elevation.clone().filter(|_| matches!(&command, Some(Command::Navigate { .. })));
                    let command = match command {
                        Some(Command::RetryDirectoryWithElevation { pane, denied_navigation, navigation }) => {
                            let Some(service) = self.elevation.clone() else { continue; };
                            let Some((path, sort)) = denied_navigations.consume(pane, denied_navigation, navigation) else { continue; };
                            elevated = Some(service);
                            Some(Command::Navigate { pane, navigation, path, sort })
                        }
                        command => command,
                    };
                    let navigation_request = match &command {
                        Some(Command::Navigate { pane, navigation, .. }
                            | Command::Refresh { pane, navigation, .. }
                            | Command::Resort { pane, navigation, .. }
                            | Command::ArchiveNavigate { pane, navigation, .. }
                            | Command::NetworkNavigate { pane, navigation, .. }) => Some((*pane, *navigation)),
                        _ => None,
                    };
                    if let Some((pane, navigation)) = navigation_request {
                        if navigation_high_water[pane.index()].is_some_and(|old| navigation <= old) {
                            if let Some(Command::ArchiveNavigate { action, .. }) = command
                                && let Err(error) = archives.retire_action(action).await {
                                eprintln!("Stale archive input cleanup failed: {error}");
                            }
                            continue;
                        }
                        navigation_high_water[pane.index()] = Some(navigation);
                        denied_navigations.begin(pane, navigation);
                        drop(authorized_sessions.dispatched(pane, navigation, command.as_ref(), elevated.is_some()));
                        if matches!(&command, Some(Command::ArchiveNavigate { .. } | Command::NetworkNavigate { .. })) {
                            space.leave(pane);
                        }
                        folder_presence.cancel(pane);
                        // Before `trees.invalidate` clears the pane's watch scope and
                        // before a listing task can read the directory. A Resort
                        // without the UI's rows lists the directory again.
                        if let Some(watcher) = &watcher {
                            match &command {
                                // This process may not read what the authorization helper lists.
                                Some(Command::Navigate { path, .. }) if elevated.is_some() => watcher.authorized_listing_started(pane, navigation, path),
                                Some(Command::Navigate { path, .. } | Command::Refresh { path, .. }
                                    | Command::Resort { path, source: None, .. }) => watcher.listing_started(pane, navigation, path),
                                Some(Command::Resort { path, source: Some(source), .. }) => {
                                    watcher.resort_started(pane, navigation, path);
                                    watcher.rows_resorted(pane, source.navigation, navigation);
                                }
                                _ => {}
                            }
                        }
                    }
                    let resort = matches!(&command, Some(Command::Resort { .. }));
                    let desired_source = match &command {
                        Some(Command::Resort { source, .. }) => source.clone(),
                        _ => None,
                    };
                    let refresh = matches!(&command, Some(Command::Refresh { .. }));
                    let continued_scan = match &command {
                        Some(Command::Refresh { scan, .. }) => *scan,
                        _ => None,
                    };
                    match command {
                        Some(Command::RetryDirectoryWithElevation { .. }) => unreachable!("normalized above"),
                        Some(Command::RunFileList(request))=>{
                            let (id,generation)=(request.id,request.generation);
                            if let Err(error)=file_lists.start(*request,&mut tasks){
                                self.outbox.send(Event::FileList(Box::new(midnight_core::FileListEvent{id,generation,result:Err(error)}))).await;
                            }
                        }
                        Some(Command::ConfirmFileList{id,generation,keep_original})=>{
                            if let Err(error)=file_lists.confirm(id,keep_original,generation,&mut tasks){
                                self.outbox.send(Event::FileList(Box::new(midnight_core::FileListEvent{id,generation,result:Err(error)}))).await;
                            }
                        }
                        Some(Command::CancelFileList{id,generation})=>file_lists.cancel(id,generation),
                        Some(Command::CopyGeneratedText{request,content,cancel})=>clipboard.copy_generated(request,content,cancel,&mut resident_tasks).await,
                        Some(Command::ReadDiagnosticText { request, content, cancel }) => size_warning_requests.preview(request, content, cancel, &mut resident_tasks).await,
                        Some(Command::OpenSizeWarnings { request, report, cancel }) => size_warning_requests.open(request, report, cancel, &mut resident_tasks).await,
                        Some(Command::PreviewUserCommand(request)) => {
                            let (request_id, command) = (request.id, request.command.clone());
                            if let Err(error) = user_commands.start(*request, true) {
                                self.outbox.send(Event::UserCommand(Box::new(midnight_core::UserCommandEvent { request: request_id, command, update: midnight_core::UserCommandUpdate::Rejected(error) }))).await;
                            }
                        }
                        Some(Command::ExecuteUserCommand(request)) => {
                            let (request_id, command) = (request.id, request.command.clone());
                            if let Err(error) = user_commands.start(*request, false) {
                                self.outbox.send(Event::UserCommand(Box::new(midnight_core::UserCommandEvent { request: request_id, command, update: midnight_core::UserCommandUpdate::Rejected(error) }))).await;
                            }
                        }
                        Some(Command::CancelUserCommand(id)) => user_commands.cancel(id),
                        Some(Command::StartChecksums(request)) => {
                            let (job, generation) = (request.job, request.generation);
                            if let Err(error) = checksums.start(*request) {
                                self.outbox.send(Event::ChecksumRejected(Box::new(midnight_core::ChecksumRejected { job, generation, error }))).await;
                            }
                        }
                        Some(Command::StartSelectedChecksums(request)) => {
                            let (job, generation) = (request.job, request.generation);
                            if let Err(error) = checksums.start_selected(*request) {
                                self.outbox.send(Event::ChecksumRejected(Box::new(midnight_core::ChecksumRejected { job, generation, error }))).await;
                            }
                        }
                        Some(Command::StartCapturedChecksums(request)) => {
                            let (job, generation) = (request.job, request.generation);
                            if let Err(error) = checksums.start_captured(*request).await {
                                self.outbox.send(Event::ChecksumRejected(Box::new(midnight_core::ChecksumRejected { job, generation, error }))).await;
                            }
                        }
                        Some(Command::CancelChecksums { job, generation }) => checksums.cancel(job, generation),
                        Some(Command::VerifyChecksumManifest(request)) => {
                            let (job, generation) = (request.job, request.generation);
                            if let Err(error) = checksums.verify(*request) {
                                self.outbox.send(Event::ChecksumRejected(Box::new(midnight_core::ChecksumRejected { job, generation, error }))).await;
                            }
                        }
                        Some(Command::ReleaseChecksums { job, generation }) => checksums.release(job, generation),
                        Some(Command::SaveChecksumManifest { save_id, job, generation, request }) => {
                            if let Err(error) = checksums.save(save_id, (job, generation), *request) {
                                self.outbox.send(Event::ChecksumManifest(Box::new(midnight_core::ChecksumManifestEvent {
                                    save_id, job, generation, update: midnight_core::ChecksumManifestUpdate::Rejected(error),
                                }))).await;
                            }
                        }
                        Some(Command::CancelChecksumManifest { save_id }) => checksums.cancel_save(save_id),
                        Some(Command::StartFind(request)) => {
                            let session = request.session;
                            let generation = request.generation;
                            if let Err(error) = find.start(*request) {
                                self.outbox.send(Event::FindRejected(Box::new(midnight_core::FindRejected { session, generation, error }))).await;
                            }
                        }
                        Some(Command::CaptureFindFile(request)) => {
                            if let Err(error) = find.capture(request) {
                                self.outbox.send(Event::FindFileCaptured(Box::new(midnight_core::FindFileCaptureResult { request, result: Err(error) }))).await;
                            }
                        }
                        Some(Command::ExecuteFindFile { request, source, action, cancel }) => desktop.execute_find_file(self.editor.clone(), request, source, action, cancel, &mut tasks).await,
                        Some(Command::SortFind(request)) => find.sort(request),
                        Some(Command::CancelFind { session, generation }) => find.cancel(session, generation),
                        Some(Command::CloseFind(session)) => find.close(session),
                        Some(Command::ValidateFindResult(request)) => {
                            if let Err(error) = find.validate(request) {
                                self.outbox.send(Event::FindResultValidated(Box::new(midnight_core::FindValidationResult { request, result: Err(error) }))).await;
                            }
                        }
                        Some(Command::ArchiveSelect { pane, navigation, revision, entries, view, selected, totals, action }) => {
                            let permit = match archive_selection_budget.clone().try_acquire_owned() {
                                Ok(permit) => permit,
                                Err(_) => {
                                    self.outbox.send(Event::ArchiveSelection { pane, navigation, revision, view, result: Err(archive_selection::error("Selection queue is busy. Try again.")) }).await;
                                    continue;
                                }
                            };
                            let outbox = self.outbox.clone();
                            tasks.spawn(async move {
                                let source = view.clone();
                                let result = tokio::task::spawn_blocking(move || archive_selection::apply(&entries, &source, selected, totals, action))
                                    .await.unwrap_or_else(|error| Err(archive_selection::error(error.to_string())));
                                // Released before the result is sent: a selection the UI asks for
                                // after seeing this result must not find the queue still busy.
                                drop(permit);
                                outbox.send(Event::ArchiveSelection { pane, navigation, revision, view, result }).await;
                            });
                        }
                        Some(Command::NetworkNavigate { pane, navigation, action, sort }) => {
                            if requests[pane.index()].as_ref().is_some_and(|old| navigation <= old.navigation) { continue; }
                            trees.invalidate(pane, navigation, sort);
                            if let Some(old) = requests[pane.index()].take() { old.cancel(); }
                            if let Some(old) = size_requests[pane.index()].take() { old.cancel(pane, &self.outbox).await; }
                            entry_sizes.cancel_all(pane).await;
                            search.invalidate(pane);
                            comparison.invalidate(pane);
                            archives.cancel(pane);
                            neighborhood.navigate(pane, navigation, action, sort, &mut tasks);
                        }
                        Some(Command::ArchiveNavigate { pane, navigation, action, sort, replaces }) => {
                            if requests[pane.index()].as_ref().is_some_and(|old| navigation <= old.navigation) {
                                if let Err(error) = archives.retire_action(action).await {
                                    eprintln!("Stale archive input cleanup failed: {error}");
                                }
                                continue;
                            }
                            neighborhood.cancel(pane);
                            trees.invalidate(pane, navigation, sort);
                            if let Some(old) = requests[pane.index()].take() { old.cancel(); }
                            if let Some(old) = size_requests[pane.index()].take() { old.cancel(pane, &self.outbox).await; }
                            entry_sizes.cancel_all(pane).await;
                            search.invalidate(pane);
                            comparison.invalidate(pane);
                            archives.navigate_replacing(pane, navigation, action, sort, replaces, &mut tasks).await;
                        }
                        Some(Command::UnlockArchive { request, mount, password }) => {
                            archives.unlock(request, mount, password, &mut tasks);
                        }
                        Some(Command::LoadLocale) if !locale_requested => {
                            locale_requested = true;
                            let service = self.locale.clone();
                            let outbox = self.outbox.clone();
                            let worker_scope = scope.clone();
                            tasks.spawn(scope.future(async move {
                                let result = tokio::task::spawn_blocking(worker_scope.blocking(move || {
                                    service.map_or_else(|| Ok(midnight_core::NumberLocale::default()), |service| service.number_locale())
                                })).await.unwrap_or_else(|error| Err(midnight_core::FsError::from_io(
                                    "load locale", std::path::Path::new("locale"), std::io::Error::other(error.to_string()))));
                                outbox.send(Event::LocaleLoaded(result)).await;
                            }));
                        }
                        Some(Command::LoadLocale) => {}
                        Some(Command::ManageNetworkConnections { disconnect }) => {
                            let service = self.network.clone();
                            let permit = network_budget.clone().try_acquire_owned();
                            match (service, permit) {
                                (Some(service), Ok(permit)) => {
                                    let outbox = self.outbox.clone();
                                    let worker_scope = scope.clone();
                                    let permit = Arc::new(permit);
                                    let worker_permit = permit.clone();
                                    tasks.spawn(scope.future(async move {
                                        let _permit = permit;
                                        let result = tokio::task::spawn_blocking(worker_scope.blocking(move || {
                                            let _permit = worker_permit;
                                            service.manage_connections(disconnect)
                                        }))
                                            .await.unwrap_or_else(|error| Err(midnight_core::FsError::from_io(
                                                "network dialog", std::path::Path::new("Network"), std::io::Error::other(error.to_string()))));
                                        // Retain the permit through delivery so a stopped UI cannot
                                        // accumulate successful-but-unreported native dialog tasks.
                                        outbox.send(Event::NetworkConnectionsFinished(result)).await;
                                    }));
                                }
                                _ => { self.outbox.send(Event::NetworkConnectionsFinished(Err(
                                    midnight_core::FsError::from_io("network dialog", std::path::Path::new("Network"),
                                        std::io::Error::new(std::io::ErrorKind::WouldBlock, "Network dialogs are unavailable or already open."))
                                ))).await; }
                            }
                        }
                        Some(Command::PrepareOperation(request)) => operations.prepare(request).await,
                        Some(Command::PrepareCapturedDelete(request)) => operations.prepare_captured_delete(request).await,
                        Some(Command::PrepareCapturedRename(request)) => operations.prepare_captured_rename(request).await,
                        Some(Command::PrepareCapturedMetadata(request)) => operations.prepare_captured_metadata(request).await,
                        Some(Command::ConfirmOperation { id, new_name, replace_existing }) => operations.confirm_with(id, new_name, replace_existing).await,
                        Some(Command::CancelOperation(id)) => operations.cancel(id),
                        Some(Command::PreviewMetadata { id, revision, patch }) => operations.preview_metadata(id, revision, patch).await,
                        Some(Command::ConfirmMetadata { id, revision, conflicts }) => operations.confirm_metadata(id, revision, conflicts).await,
                        Some(Command::ResolveMetadataConflict { id, token, choice }) => operations.resolve_metadata_conflict(id, token, choice).await,
                        Some(Command::DecideRename(decision)) => operations.decide_rename(decision).await,
                        Some(Command::DecideDelete(decision)) => operations.decide_delete(decision).await,
                        Some(Command::CompareDirectories(request)) => comparison.compare(request),
                        Some(Command::CancelComparison(id)) => comparison.cancel(id),
                        Some(Command::ValidatePanelFilter(request)) => filters.validate(request),
                        Some(Command::ValidateSelectionMask(request)) => filters.validate_mask(request),
                        Some(Command::ProjectFindFeed(request)) => filters.project_feed(request, self.locale.clone(), self.find.clone(), scope.clone()),
                        Some(Command::BuildFindFeed(request)) => filters.build_feed(request),
                        Some(Command::ComputeFindFeedSizes(request)) => feed_sizes.compute(request,&mut tasks),
                        Some(Command::MeasureFindFeedEntry(request)) => feed_sizes.measure(request,&mut tasks),
                        Some(Command::ValidateFilenameColors(request)) => filename_colors.validate(request),
                        Some(Command::MatchFilenameColors(request)) => filename_colors.matches(request),
                        Some(Command::ClearFilenameColors { pane, id }) => filename_colors.clear(pane, id),
                        Some(Command::EnqueueCopy(_) | Command::EnqueueSelectedCopy(_)
                            | Command::EnqueueMove(_) | Command::EnqueueSelectedMove(_)
                            | Command::EnqueueClipboardMove(_) | Command::EnqueueTransferWithMetadata(_)
                            | Command::EnqueueCopyWithOptions(_) | Command::EnqueueArchiveCopy(_)
                            | Command::EnqueueCapturedTransfer(_)
                            | Command::EnqueueTransferAs(_)) => unreachable!("Copy requires its guarded envelope"),
                        Some(Command::DecideCopy(decision)) => copies.decide(decision).await,
                        Some(Command::CancelCopy(id)) => copies.cancel(id),
                        Some(Command::CopyCancelConfirmation { id, token, action }) =>
                            copies.cancel_confirmation(id, token, action).await,
                        Some(Command::SetCopyPaused { id, paused }) => copies.set_paused(id, paused).await,
                        Some(Command::SetOperationPaused { id, paused }) => operations.set_paused(id, paused).await,
                        Some(Command::AttachDragDrop { host, targets }) => drag_drop.attach(host, targets, &mut resident_tasks).await,
                        Some(Command::DetachDragDrop { host_generation }) => drag_drop.detach(host_generation),
                        Some(Command::PrepareDrag { id, pane, navigation, files }) => drag_drop.prepare(id, pane, navigation, files).await,
                        Some(Command::PrepareCapturedDrag { id, pane, navigation, source }) => drag_drop.prepare_captured(id, pane, navigation, source).await,
                        Some(Command::StartDrag { id, earliest_drop }) => drag_drop.start(id, earliest_drop).await,
                        Some(Command::CancelDrag(id)) => drag_drop.cancel(id).await,
                        Some(Command::AcceptDrop { token, id, verification }) => drag_drop.accept(token, id, verification, &copies).await,
                        Some(Command::AcceptDropWithOptions(options)) => drag_drop.accept_with_options(*options, &copies).await,
                        Some(Command::RejectDrop(token)) => drag_drop.reject(token),
                        Some(Command::InternalDrop(request)) => {
                            if let Some(command) = drag_drop.internal_request(*request).await
                                && let Some(event) = trees.submit(command).await {
                                self.outbox.send(Event::Tree(Box::new(event))).await;
                            }
                        },
                        Some(Command::CompleteInternalDrop { id, target }) => drag_drop.complete_internal(id, target).await,
                        Some(Command::PreviewInternalDrop(request)) => {
                            if let Some(command) = drag_drop.preview_internal(*request).await
                                && let Some(event) = trees.submit(command).await {
                                self.outbox.send(Event::Tree(Box::new(event))).await;
                            }
                        },
                        Some(Command::CompleteInternalDropPreview { id, revision, target }) => drag_drop.complete_preview(id, revision, target).await,
                        Some(Command::ShowHiddenEntries(show)) => {
                            for state in snapshots.lock().unwrap_or_else(|error| error.into_inner()).iter_mut() {
                                state.hide_hidden = !show;
                            }
                            // Checks of a listing's rows leave out what it left out.
                            if let Some(watcher) = &watcher { watcher.set_hide_hidden(!show); }
                        }
                        Some(Command::Search(request)) => search.query(request),
                        Some(Command::CancelSearch { pane, revision }) => search.cancel(pane, revision),
                        None | Some(Command::Shutdown) => break,
                        // The common sender boundary never places this command
                        // in Plain. Defensive refusal keeps its safe owner armed.
                        Some(Command::LaunchExternalComparison(request)) => drop(request),
                        Some(Command::Tree(command)) => {
                            if let Some(event) = trees.submit(*command).await {
                                self.outbox.send(Event::Tree(Box::new(event))).await;
                            }
                        },
                        Some(Command::SummarizeRectangle(request)) => rectangle_summaries.submit(request),
                        Some(Command::ProbeFolderPresence(request)) => folder_presence.submit(request).await,
                        Some(Command::Selection(request)) => selection.submit(request),
                        Some(Command::ListDesktopContext) => desktop.context(),
                        Some(Command::OpenSystemLocation { request, location }) => desktop.open_system_location(request, location, &mut tasks).await,
                        Some(Command::OpenUrl { request, url }) => desktop.open_url(request, url, &mut tasks).await,
                        Some(Command::SetCommandIconView { generation, targets }) => desktop.command_icons(generation, targets),
                        Some(Command::SetFileIconView { generation, targets }) => desktop.file_icons(generation, targets),
                        Some(Command::SetConflictIcons(keys)) => desktop.conflict_icons(keys),
                        Some(Command::SetIconEdges(edges)) => desktop.icon_edges(edges),
                        Some(Command::ListViewerPlugins) => viewer_plugins.refresh(),
                        Some(Command::ListComparatorCapabilities { disabled_plugins }) => {
                            viewer_plugins.comparator_capabilities(disabled_plugins);
                        }
                        Some(Command::ResolveDefaultEditor) => desktop.resolve_editor(self.editor.clone(), &mut tasks).await,
                        Some(Command::EditFile { request, path, editor }) => desktop.edit_file(self.editor.clone(), request, path, editor, &mut tasks).await,
                        Some(Command::EditCapturedFile { request, source, editor, cancel }) => desktop.edit_captured_file(self.editor.clone(), request, source, editor, cancel, &mut tasks).await,
                        Some(Command::ListFontFamilies) => {
                            fonts.list();
                        }
                        Some(Command::ReadLicenseNotice(request)) => license_notices.request(*request),
                        Some(Command::ListLicenseNotices) => license_notices.list(),
                        Some(Command::Installation(request)) => {
                            if let Some(installation) = &installation { installation.request(request, &mut tasks); }
                        }
                        Some(Command::LoadPreferences) => {
                            if let Some(settings) = &settings { settings.load(); }
                            else {
                                self.outbox.send(Event::PreferencesLoaded(Ok(Default::default()))).await;
                            }
                        }
                        Some(Command::SavePreferences { revision, preferences }) => {
                            if let Some(settings) = &settings { settings.save(revision, *preferences); }
                            else {
                                self.outbox.send(Event::PreferencesSaved { revision, result: Err(midnight_core::FsError::from_io("save preferences", std::path::Path::new(""), std::io::Error::from(std::io::ErrorKind::Unsupported)).into()) }).await;
                            }
                        }
                        Some(Command::PaneCommitted(visible)) => {
                            let watch_target = visible.clone();
                            let mut snapshots = snapshots.lock().unwrap_or_else(|error| error.into_inner());
                            let state = &mut snapshots[visible.pane.index()];
                            if !state.has_native_view() { continue; }
                            if state.visible.as_ref().is_some_and(|old| old.navigation > visible.navigation) { continue; }
                            let same_snapshot = |snapshot: &&CommittedSnapshot| snapshot.navigation == visible.navigation && snapshot.path == visible.path && Arc::ptr_eq(&snapshot.entries, &visible.entries);
                            let existing = state.committed.as_ref().filter(same_snapshot).or_else(|| state.visible.as_ref().filter(same_snapshot));
                            state.visible = Some(existing.cloned().unwrap_or_else(|| CommittedSnapshot { navigation: visible.navigation, path: visible.path, entries: visible.entries, sizes: Arc::new(Mutex::new(HashMap::new())) }));
                            drop(snapshots);
                            if let Some(watcher) = &watcher { watcher.set_visible(watch_target); }
                        }
                        Some(Command::LaunchTerminal { request, terminal }) => desktop.launch(request, terminal, &mut tasks).await,
                        Some(Command::CopyText { request, text }) => clipboard.copy(request, text, &mut resident_tasks).await,
                        Some(Command::CopyImage { request, image }) => clipboard.copy_image(request, image, &mut resident_tasks).await,
                        Some(Command::ReadPathClipboardText { request }) => clipboard.read_text(request, &mut resident_tasks).await,
                        Some(Command::ReadClipboardImage { request }) => clipboard.read_image(request, &mut resident_tasks).await,
                        Some(Command::PickPath { request, input }) => path_picker.show(request, input, &mut tasks).await,
                        Some(Command::ExportPreferences(request)) => preferences_files.export(request, &mut tasks).await,
                        Some(Command::ImportPreferences { request, source }) => preferences_files.import(request, source, &mut tasks),
                        Some(Command::SaveUserCommandOutput(request)) => preferences_files.save_output(request, &mut tasks).await,
                        Some(Command::SaveViewedFile(request)) => preferences_files.save_viewed(request, &mut tasks).await,
                        Some(Command::CancelPathPicker { request }) => path_picker.cancel(request),
                        Some(Command::CopyFiles { request, files }) => clipboard.copy_files(request, files, &mut resident_tasks).await,
                        Some(Command::CopyCapturedFiles { request, source, cancel }) => clipboard.copy_captured(request, source, cancel, &mut resident_tasks).await,
                        Some(Command::CutFiles { request, files }) => clipboard.cut_files(request, files, &mut resident_tasks).await,
                        Some(Command::ReadFileClipboard { request, destination }) => clipboard.read_files(request, destination, &mut resident_tasks).await,
                        Some(Command::ShowShellMenu { request, files, owner, position, modifiers, target }) => {
                            shell_menu.show(shell_menu::Input { request, files, owner, position, modifiers, target }, &mut tasks).await;
                        }
                        Some(Command::ShowCapturedShellMenu { request, source, cancel, owner, position, modifiers }) => {
                            shell_menu.show_captured(shell_menu::CapturedInput { request, source, cancel, owner, position, modifiers }, &mut tasks).await;
                        }
                        Some(Command::ShowCapturedProperties { request, source, cancel }) => {
                            desktop.properties_captured(self.filesystem.clone(), request, source, cancel, &mut tasks).await;
                        }
                        Some(Command::OpenCapturedEntry { request, pane, navigation, row, source, cancel }) => {
                            desktop.open_captured_entry(request, (pane, navigation), source, cancel, row, &mut tasks).await;
                        }
                        Some(Command::ReadCapturedFileClipboard { request, source, cancel }) => {
                            clipboard.read_captured_files(request, source, cancel, &mut resident_tasks).await;
                        }
                        Some(Command::ShowProperties { request, paths }) => desktop.properties(self.filesystem.clone(), request, paths, Cancellation::default(), &mut tasks).await,
                        Some(Command::ShowSelectionProperties { request, selection, view, fallback, cancel }) => {
                            selection::prepare_properties(selection::PropertiesInput { request, selection, view, fallback, cancel },
                                properties_budget.clone(), self.outbox.clone(), properties_sender.clone(), &mut tasks).await;
                        }
                        Some(Command::OpenEntry { request, pane, navigation, path }) => desktop.open_entry(request, pane, navigation, path, false, &mut tasks).await,
                        Some(Command::ResolveDirectoryLink { request, pane, navigation, path }) => desktop.open_entry(request, pane, navigation, path, true, &mut tasks).await,
                        Some(Command::ReadDirectoryLinkTarget { request, pane, navigation, path }) => {
                            desktop.read_directory_link_target(request, pane, navigation, path, &snapshots);
                        }
                        Some(Command::ReadDetailedColumnMetadata { request, pane, navigation, creation_time, targets }) => {
                            desktop.read_detailed_column_metadata(request, pane, navigation, creation_time, targets, &snapshots).await;
                        }
                        Some(Command::ArchiveSizes(command)) => archive_sizes.submit(command).await,
                        Some(Command::ComputeFolderSizes { pane, navigation, scan, selection }) => {
                            // Retrying an accepted command must not falsely finish
                            // the still-running scan with the same identity.
                            if size_requests[pane.index()].as_ref().is_some_and(|request| request.navigation == navigation && request.scan == scan) { continue; }
                            let entries = {
                                let snapshots = snapshots.lock().unwrap_or_else(|error| error.into_inner());
                                let state = &snapshots[pane.index()];
                                state.visible.as_ref().filter(|snapshot| snapshot.navigation == navigation)
                                    .or_else(|| state.committed.as_ref().filter(|snapshot| snapshot.navigation == navigation))
                                    .filter(|_| state.pending.is_none() && state.has_native_view()).cloned()
                            };
                            let superseded = size_requests[pane.index()].as_ref().is_some_and(|request| request.navigation == navigation && scan <= request.scan);
                            let Some(entries) = entries.filter(|_| !superseded) else {
                                self.outbox.send(Event::FolderSizesFinished { pane, navigation, scan, cancelled: true }).await;
                                continue;
                            };
                            if let Some(old) = size_requests[pane.index()].take() { old.cancel(pane, &self.outbox).await; }
                            entry_sizes.cancel_all(pane).await;
                            let snapshot = {
                                let old_sizes = entries.sizes.clone();
                                let selected = scan_cache::prepare(entries, &snapshots, pane, selection.as_deref());
                                if let Some(event) = selected_sizes.observer.replaced(pane, &old_sizes, &selected.sizes, &selected.entries) {
                                    selected_sizes.observer.publish(event);
                                }
                                selected
                            };
                            let cancel = Cancellation::default();
                            let worker_cancel = cancel.clone();
                            let filesystem = self.filesystem.clone();
                            let outbox = self.outbox.clone();
                            let budget = size_budget.clone();
                            let delivery_cancel = size_delivery_cancel.clone();
                            let io_budget = size_io_budget.clone();
                            let reports = resources.reports.clone();
                            let size_observer = selected_sizes.observer.clone();
                            let path = snapshot.path.clone();
                            let sizes = snapshot.sizes.clone();
                            let worker_scope = scope.clone();
                            let task = tasks.spawn(scope.future(async move {
                                let Ok(permit) = budget.acquire_owned().await else { return; };
                                if worker_cancel.is_cancelled() { return; }
                                let permit = Arc::new(permit);
                                let worker_permit = permit.clone();
                                let _permit = permit;
                                let final_cancel = worker_cancel.clone();
                                let final_outbox = outbox.clone();
                                let result = tokio::task::spawn_blocking(worker_scope.blocking(move || {
                                    let _permit = worker_permit;
                                    let roots: std::borrow::Cow<'_, [Entry]> = match &selection {
                                        None => std::borrow::Cow::Borrowed(&snapshot.entries),
                                        Some(selection) => std::borrow::Cow::Owned(snapshot.entries.iter()
                                            .filter(|entry| matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink) && selection.contains_path(&entry.path))
                                            .cloned().collect()),
                                    };
                                    let paths: HashMap<_, _> = roots.iter()
                                        .filter(|entry| matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink))
                                        .map(|entry| (entry.id, entry.path.clone())).collect();
                                    folder_sizes::compute_batched(filesystem.as_ref(), &roots, &worker_cancel, &mut |entry, size| {
                                        let Some(path) = paths.get(&entry) else { return false; };
                                        snapshot.sizes.lock().unwrap_or_else(|error| error.into_inner()).insert(path.clone(), size.clone());
                                        if let Some(event) = size_observer.updated(pane, &snapshot.sizes, path) {
                                            size_observer.publish(event);
                                        }
                                        // Cancellation freezes and publishes the last partial report.
                                        // Engine shutdown still interrupts a saturated UI queue.
                                        outbox.blocking_send(Event::FolderSizeUpdated { pane, navigation, scan, entry, size }, &delivery_cancel)
                                    }, &io_budget, &reports);
                                })).await;
                                if !final_cancel.is_cancelled() {
                                    final_outbox.send(Event::FolderSizesFinished { pane, navigation, scan, cancelled: result.is_err() }).await;
                                }
                            }));
                            size_requests[pane.index()] = Some(SizeRequest { scan, navigation, path, sizes, cancel, task });
                        }
                        Some(Command::ComputeEntrySize { pane, navigation, scan, entry }) => {
                            entry_sizes.compute(pane, navigation, scan, entry, &mut tasks).await;
                        }
                        Some(Command::SummarizeSelectedFolders(request)) => selected_sizes.submit(request),
                        Some(Command::CancelFolderSizes { pane, scan }) => {
                            entry_sizes.cancel(pane, scan).await;
                            if size_requests[pane.index()].as_ref().is_some_and(|request| request.scan == scan)
                                && let Some(old) = size_requests[pane.index()].take() {
                                old.cancel(pane, &self.outbox).await;
                            }
                        }
                        Some(Command::QueryVolumeInformation(request)) => volume_information.query(request),
                        Some(Command::CheckTransferDestination(request)) => transfer_destination.check(request),
                        Some(Command::InspectTransferLinks(request)) => transfer_destination.inspect_links(request),
                        Some(Command::ListVolumes) => {
                            volumes.refresh();
                        }
                        Some(Command::RefreshSpace { pane, navigation }) => space.refresh(pane, navigation),
                        Some(Command::SetWindowVisible { visible }) => space.set_visible(visible),
                        Some(Command::Navigate { pane, navigation, path, sort })
                        | Some(Command::Refresh { pane, navigation, path, sort, .. })
                        | Some(Command::Resort { pane, navigation, path, sort, .. }) => {
                            if requests[pane.index()].as_ref().is_some_and(|old| navigation <= old.navigation) { continue; }
                            if snapshots.lock().unwrap_or_else(|e| e.into_inner())[pane.index()].archive_navigation.is_some_and(|old| navigation <= old) { continue; }
                            trees.invalidate(pane, navigation, sort);
                            archives.cancel(pane);
                            neighborhood.cancel(pane);
                            let continued_entry_sizes = (refresh || resort)
                                .then(|| entry_sizes.continued_sizes(pane, &path, continued_scan)).flatten();
                            entry_sizes.navigate(pane, &path, refresh || resort).await;
                            search.invalidate(pane);
                            comparison.invalidate(pane);
                            let keep_scan = size_requests[pane.index()].as_ref().is_some_and(|request|
                                request.path == path && (resort || (refresh && continued_scan == Some(request.scan))));
                            let continued_sizes = keep_scan.then(|| size_requests[pane.index()].as_ref().expect("validated scan").sizes.clone()).or(continued_entry_sizes);
                            if !keep_scan && let Some(old) = size_requests[pane.index()].take() { old.cancel(pane, &self.outbox).await; }
                            if let Some(old) = requests[pane.index()].take() { old.cancel(); }
                            let (source, shown, hide_hidden, source_hidden) = {
                                let mut snapshots = snapshots.lock().unwrap_or_else(|error| error.into_inner());
                                let state = &mut snapshots[pane.index()];
                                let source = if resort {
                                    desired_source.filter(|desired| desired.pane == pane && desired.path == path && desired.navigation < navigation)
                                        .map(|desired| {
                                            let exact = |snapshot: &&CommittedSnapshot|
                                                snapshot.navigation == desired.navigation && snapshot.path == desired.path
                                                    && Arc::ptr_eq(&snapshot.entries, &desired.entries);
                                            state.visible.as_ref().filter(exact).or_else(|| state.committed.as_ref().filter(exact))
                                                .cloned().unwrap_or_else(|| CommittedSnapshot {
                                                    navigation: desired.navigation, path: desired.path, entries: desired.entries,
                                                    sizes: continued_sizes.clone().unwrap_or_else(|| Arc::new(Mutex::new(HashMap::new()))),
                                                })
                                        })
                                } else { None };
                                // A re-read of the rows the UI shows (`listing_refresh`).
                                let shown = refresh.then(|| state.visible.as_ref().filter(|visible| visible.path == path)
                                    .map(|visible| visible.entries.clone())).flatten();
                                state.pending = Some(navigation);
                                (source, shown, state.hide_hidden, state.committed_hidden)
                            };
                            let cancel = Cancellation::default();
                            let filesystem = self.filesystem.clone();
                            let outbox = self.outbox.clone();
                            let budget = listing_budgets[pane.index()].clone();
                            let locale = self.locale.clone();
                            let sort_facts = listing_desktop.clone();
                            let request_cancel = cancel.clone();
                            let listing_path = path.clone();
                            let icons = desktop.icon_sender();
                            let listing_snapshots = snapshots.clone();
                            let selection_stream = selection.streaming.clone();
                            let navigation_fallback = self.navigation_fallback.clone();
                            let denied_navigations = denied_navigations.clone();
                            let sessions = authorized_sessions.clone();
                            let worker_scope = scope.clone();
                            let listing_watch = watcher.as_ref().map(watch::Controller::reporter);
                            let watch = listing_watch.clone();
                            let listing = tasks.spawn(scope.future(async move {
                                if !outbox.send(Event::ListingStarted { pane, navigation, path: listing_path.clone() }).await { return; }
                                let Ok(permit) = budget.acquire_owned().await else { return; };
                                if request_cancel.is_cancelled() { return; }
                                let error_outbox = outbox.clone();
                                let error_cancel = request_cancel.clone();
                                let error_path = listing_path.clone();
                                let error_snapshots = listing_snapshots.clone();
                                let result = tokio::task::spawn_blocking(worker_scope.blocking(move || {
                                    // The blocking worker owns its permit until it really finishes,
                                    // including when its async parent has been superseded.
                                    let _permit = permit;
                                    list_directory(ListingTask { elevated, offer_elevation, denied_navigations, sessions, filesystem, locale, desktop: sort_facts, outbox, pane, navigation, path: listing_path, sort, cancel: request_cancel, icons, snapshots: listing_snapshots, source, source_hidden, hide_hidden, shown, continued_sizes, selection_stream, navigation_fallback, watch });
                                })).await;
                                if let Err(error) = result
                                    && !error_cancel.is_cancelled() {
                                    let failure = midnight_core::FsError::from_io("listing worker", &error_path, std::io::Error::other(error.to_string()));
                                    listing_failed(&error_snapshots, pane, navigation);
                                    error_outbox.send(Event::ListingFailed { pane, navigation, error: failure }).await;
                                }
                                if let Some(watch) = listing_watch {
                                    // Read before checking the cancellation: a newer navigation cancels
                                    // this listing before another one can commit. Without a commit this
                                    // listing failed, offered elevation or fell back; the pane keeps its rows.
                                    let committed = error_snapshots.lock().unwrap_or_else(|e| e.into_inner())[pane.index()]
                                        .committed.as_ref().is_some_and(|snapshot| snapshot.navigation == navigation);
                                    if !committed && !error_cancel.is_cancelled() { watch.listing_failed(pane, navigation); }
                                }
                            }));
                            space.navigate(pane, navigation, path, cancel.clone());
                            requests[pane.index()] = Some(Request { navigation, cancel, tasks: vec![listing] });
                        }
                    }
                }
                _ = tasks.join_next(), if !tasks.is_empty() => {}
                _ = resident_tasks.join_next(), if !resident_tasks.is_empty() => {}
            }
        }

        commands.close();
        drag_drop.shutdown();
        drop(folder_presence);
        user_commands.stop();
        find.shutdown();
        drop(filters);
        operations.shutdown();
        copies.shutdown();
        drop(neighborhood);
        drop(archives);
        trees.shutdown().await;
        // Queued commands may retain provider captures. Final release belongs to a
        // reserved cleanup worker even when Shutdown precedes them in the queue.
        retire_commands(commands).await;
        archive_sizes.shutdown().await;
        feed_sizes.cancel_all();
        size_delivery_cancel.cancel();
        for request in requests.into_iter().flatten() {
            request.cancel();
        }
        drop(authorized_sessions.end_all());
        // Shutting down: no answers, dropping a request stops its scan.
        drop(size_requests);
        if let Some(watcher) = watcher {
            watcher.shutdown();
        }
        drop(selection);
        drop(selected_sizes);
        entry_sizes.shutdown();
        clipboard.shutdown();
        size_warning_requests.shutdown();
        file_lists.shutdown();
        shell_menu.shutdown();
        path_picker.shutdown();
        preferences_files.shutdown();
        drop(search);
        fonts.shutdown();
        license_notices.shutdown();
        drop(volume_information);
        drop(space);
        drop(transfer_destination);
        desktop.cancel_detailed_column_reads();
        if let Some(settings) = settings {
            settings.shutdown();
            let _ =
                tokio::time::timeout(std::time::Duration::from_secs(2), settings.finished()).await;
        }
        checksums.shutdown().await;
        user_commands.shutdown().await;
        // Let copy and mutation actors retire their native and captured owners, and
        // let the resident clipboard worker close its thread-affine session. Both
        // kinds of workers share the shutdown deadline.
        let drained = tokio::time::timeout(ACTOR_SHUTDOWN, async {
            while !actors.is_empty() || !resident_tasks.is_empty() {
                tokio::select! {
                    _ = actors.join_next(), if !actors.is_empty() => {}
                    _ = resident_tasks.join_next(), if !resident_tasks.is_empty() => {}
                }
            }
        })
        .await;
        if drained.is_err() {
            actors.abort_all();
            while actors.join_next().await.is_some() {}
        }
        // Dropping the remaining tickets aborts unclaimed work. The resident owner
        // still tracks claimed work, which exits through the controls stopped above.
        drop(resident_tasks);
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
        tree_roots::shutdown(snapshots).await;
        let transient = Handle::current();
        match tokio::time::timeout(
            std::time::Duration::from_millis(200),
            resident_owner.shutdown(&transient),
        )
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(error)) => eprintln!("Engine resident worker shutdown failed: {error}"),
            Err(_) => eprintln!("Engine resident worker shutdown remains unconfirmed"),
        }
    }
}

async fn retire_commands(commands: retirement::WorkerOwned<engine_commands::CommandInbox>) {
    let _ = commands.retire().await;
}

#[cfg(test)]
mod native_output_test_fixture;
