//! The update check in the application (docs/developer/updates.md): the update service
//! runs on its own thread; this module connects it to the toolbar button, the dialog and
//! the Options choices, runs the startup check and confirms a new version's start, and
//! hands "Restart now" to the updater (an extracted release folder) or "Install now" to
//! the Windows Installer hand-off (an installed MSI) once the window has closed.
use crate::startup_gate::{Gate, WaitError};
use midnight_ui::{MainWindow, Presenter, UpdatePhase, UpdateState, UpdateView};
use midnight_update::{
    NoInstanceLock, SystemTransport, apply,
    archive::BuildInfo,
    client::{Endpoints, UpdateClient},
    controller::{Environment, Phase, STARTUP_INTERVAL, Snapshot, UpdateController},
    install::{Installation, InstanceLock, NotUpdatable, Staged},
    installer::{self, InstalledCopy, ReadyInstaller},
    release::{PLATFORM, current_version},
    trust::TrustAnchor,
};
use slint::ComponentHandle;
use std::{
    cell::RefCell,
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

/// The startup check waits this long after the window shows.
const STARTUP_DELAY: Duration = Duration::from_secs(5);
/// A run whose settings have not been read this long after its window showed makes no
/// startup check (the check follows the user's choice, which only the settings hold).
const PREFERENCES_WAIT: Duration = Duration::from_secs(120);

/// The startup check of the update service, ticked by a timer from the event loop.
struct StartupSchedule {
    /// False for smoke and probe runs, which never check on their own.
    automatic: bool,
    shown_at: Option<Instant>,
    /// The startup check ran, or will not run in this process.
    checked: bool,
}

/// What one tick asks of the update service.
#[derive(Debug, Default)]
struct Tick {
    /// Run the startup check with these choices.
    check: Option<midnight_core::UpdatePreferences>,
    /// Nothing remains to do: the timer stops.
    stop: bool,
}

impl StartupSchedule {
    fn new(automatic: bool) -> Self {
        Self {
            automatic,
            shown_at: None,
            checked: false,
        }
    }
    /// `revealed`: the main window shows. The check follows the user's choice, which only
    /// the settings hold; a read slower than `PREFERENCES_WAIT` skips it for this run.
    fn tick(
        &mut self,
        now: Instant,
        revealed: bool,
        preferences: Option<midnight_core::UpdatePreferences>,
    ) -> Tick {
        if !revealed {
            return Tick::default();
        }
        let shown = *self.shown_at.get_or_insert(now);
        let waited = now.saturating_duration_since(shown);
        let mut check = None;
        if !self.checked {
            match preferences {
                _ if !self.automatic => self.checked = true,
                Some(updates) if waited >= STARTUP_DELAY => {
                    self.checked = true;
                    check = updates.check_at_startup.then_some(updates);
                }
                None if waited >= PREFERENCES_WAIT => self.checked = true,
                _ => {}
            }
        }
        Tick {
            check,
            stop: self.checked,
        }
    }
}

/// What the process learns about updates before its window exists: where it runs from
/// and which instance locks it holds. What an update left is read only once the window
/// shows ([`report_when_shown`]).
#[derive(Clone)]
pub(crate) struct AtStart {
    installation: Option<PathBuf>,
    /// This copy holds the release folder's instance lock.
    locked: bool,
    /// The private folder where a Windows Installer copy's hand-off leaves its outcome.
    installer_private: Option<PathBuf>,
}

impl AtStart {
    /// Reads what an update left, and removes it: an outcome is reported once.
    fn read(&self) -> apply::StartupReport {
        let mut report = match (&self.installation, self.locked) {
            (Some(folder), true) => {
                // The installed release's own version: the updater put this
                // BUILD-INFO.json in place with the executable it describes (checked
                // against its `binary_sha256`).
                let version = BuildInfo::read(folder)
                    .map(|info| info.version)
                    .unwrap_or_else(|_| current_version());
                apply::startup(folder, &version.to_string())
            }
            _ => apply::StartupReport::default(),
        };
        if let (Some(private), Some(folder)) = (&self.installer_private, &self.installation) {
            report.installer = installer::startup(private, folder);
        }
        report
    }
}

/// The startup report, read on the update thread once the first window shows; the new
/// version's start is confirmed then, whether or not its settings have been read. A
/// process whose window never shows reads nothing and confirms nothing: the updater rolls
/// back, and the outcome an update left (a rollback, say) stays for the copy the user sees,
/// such as the software-rendering process that a failed native start hands over to.
fn report_when_shown(
    shown: &Gate,
    read: impl FnOnce() -> apply::StartupReport,
    confirm: impl FnOnce(&str),
) -> apply::StartupReport {
    loop {
        match shown.wait(Duration::from_secs(60)) {
            Ok(()) => break,
            // A slow settings read keeps the window hidden for a bounded time only.
            Err(WaitError::TimedOut) => {}
            Err(WaitError::Aborted) => return apply::StartupReport::default(),
        }
    }
    let report = read();
    if let Some(version) = &report.confirm {
        confirm(version);
    }
    report
}

/// The instance locks that the process holds for its whole life.
pub(crate) struct Instance {
    _folder: Option<InstanceLock>,
    _installer: Option<installer::InstanceLock>,
}

/// A start while an update replaces the installation (the swap or the Windows Installer
/// hand-off holds its instance lock): it must not run from that folder, and the update
/// starts the application itself when it has finished.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct UpdateInProgress;

/// A lock that a start takes if it can, unless an update holds it.
fn admitted<T>(lock: Result<T, NoInstanceLock>) -> Result<Option<T>, UpdateInProgress> {
    match lock {
        Ok(lock) => Ok(Some(lock)),
        Err(NoInstanceLock::Updating) => Err(UpdateInProgress),
        Err(NoInstanceLock::Unavailable) => Ok(None),
    }
}

/// Takes the instance lock, which the caller holds for the life of the process (the
/// updater waits until no copy runs from the folder). What an update left is read later,
/// once the window shows. Before any plugin loads: while an update holds the lock, the
/// start ends here.
pub(crate) fn at_start() -> Result<(Instance, AtStart), UpdateInProgress> {
    let executable = std::env::current_exe().ok();
    let installation = executable
        .as_deref()
        .and_then(|executable| executable.parent().map(Path::to_path_buf));
    let instance = match installation.as_deref() {
        Some(folder) => admitted(InstanceLock::acquire(folder))?,
        None => None,
    };
    // A copy that Windows Installer may manage (no BUILD-INFO.json): its instance lock
    // lives in the private folder, where the hand-off also leaves its outcome. Whether
    // Windows Installer really manages it is asked later, on the update thread.
    let mut installer_lock = None;
    let mut installer_private = None;
    if let (Some(executable), Some(folder)) = (&executable, &installation)
        && msi_candidate(executable, folder)
        && let Some(private) = midnight_update::private_folder()
    {
        installer_lock = admitted(installer::InstanceLock::acquire(&private, folder))?;
        installer_private = Some(private);
    }
    let locked = instance.is_some();
    Ok((
        Instance {
            _folder: instance,
            _installer: installer_lock,
        },
        AtStart {
            installation,
            locked,
            installer_private,
        },
    ))
}

/// Whether `executable` may be an MSI installation's: Windows, the MSI's executable
/// name, and no `BUILD-INFO.json` beside it.
fn msi_candidate(executable: &Path, folder: &Path) -> bool {
    cfg!(windows)
        && executable
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case(installer::EXECUTABLE))
        && !folder.join(midnight_update::archive::BUILD_INFO).exists()
}

/// What "Restart now" or "Install now" hands over once the window has closed.
pub(crate) enum Restart {
    /// The staged release that the updater swaps into the release folder.
    Swap(Installation, Staged),
    /// The verified MSI that the hand-off gives to Windows Installer.
    Installer(ReadyInstaller),
}

/// "Restart now" or "Install now" was chosen.
pub(crate) type RestartRequest = Rc<RefCell<Option<Restart>>>;

pub(crate) struct Updates {
    controller: RefCell<UpdateController>,
    _timer: slint::Timer,
}

fn environment(installation: Option<PathBuf>, report: apply::StartupReport) -> Environment {
    let endpoints = Endpoints::from_environment();
    let transport = Arc::new(SystemTransport::new(endpoints.policy.clone()));
    let executable = std::env::current_exe().ok();
    let installation = match (PLATFORM, &executable, installation) {
        (Some(platform), Some(executable), Some(_)) => Installation::detect(executable, &platform),
        _ => Err(NotUpdatable::NotAReleaseFolder),
    };
    let (installation, copy) = windows_installer(installation, executable.as_deref());
    let private_folder = midnight_update::private_folder()
        .unwrap_or_else(|| std::env::temp_dir().join("midnight-explorer-updates"));
    Environment {
        client: UpdateClient::new(transport, endpoints),
        anchor: TrustAnchor::built_in(),
        current: current_version(),
        platform: PLATFORM,
        installation,
        installer: copy,
        private_folder,
        startup: report,
    }
}

/// A copy without a release folder that Windows Installer installed updates with the
/// release's MSI; a recorded mismatch replaces the generic reason.
#[cfg(windows)]
fn windows_installer(
    installation: Result<Installation, NotUpdatable>,
    executable: Option<&Path>,
) -> (Result<Installation, NotUpdatable>, Option<InstalledCopy>) {
    match (installation, executable) {
        (Err(NotUpdatable::NotAReleaseFolder), Some(executable)) => {
            match installer::detect_system(executable, &current_version()) {
                Ok(copy) => (Err(NotUpdatable::NotAReleaseFolder), Some(copy)),
                Err(reason) => (Err(reason), None),
            }
        }
        (installation, _) => (installation, None),
    }
}

#[cfg(not(windows))]
fn windows_installer(
    installation: Result<Installation, NotUpdatable>,
    _executable: Option<&Path>,
) -> (Result<Installation, NotUpdatable>, Option<InstalledCopy>) {
    (installation, None)
}

/// The view of a snapshot, as the button and dialog show it.
pub(crate) fn view(snapshot: &Snapshot) -> UpdateView {
    let (phase, received, total, message) = match &snapshot.phase {
        Phase::Idle => (UpdatePhase::Idle, 0, 0, String::new()),
        Phase::Checking => (UpdatePhase::Checking, 0, 0, String::new()),
        Phase::UpToDate => (UpdatePhase::UpToDate, 0, 0, String::new()),
        Phase::Available => (UpdatePhase::Available, 0, 0, String::new()),
        Phase::Downloading { received, total } => {
            (UpdatePhase::Downloading, *received, *total, String::new())
        }
        Phase::Verifying => (UpdatePhase::Verifying, 0, 0, String::new()),
        Phase::Ready => (UpdatePhase::Ready, 0, 0, String::new()),
        Phase::Failed { message } => (UpdatePhase::Failed, 0, 0, message.clone()),
    };
    let offer = snapshot.offer.as_ref();
    let blocked = snapshot
        .unavailable
        .clone()
        .or_else(|| offer.and_then(|offer| offer.blocked.clone()))
        .unwrap_or_default();
    UpdateView {
        phase,
        current_version: snapshot.current.clone(),
        latest_version: offer.map(|offer| offer.version.clone()).unwrap_or_default(),
        notes: offer.map(|offer| offer.notes.clone()).unwrap_or_default(),
        notes_cut: offer.is_some_and(|offer| offer.notes_cut),
        preview: offer.is_some_and(|offer| offer.preview),
        skipped: offer.is_some_and(|offer| offer.skipped),
        published: offer
            .map(|offer| offer.published.clone())
            .unwrap_or_default(),
        last_checked: snapshot.last_checked,
        message,
        blocked,
        notice: snapshot.notice.clone().unwrap_or_default(),
        received,
        total,
        page_url: offer
            .map(|offer| offer.page_url.clone())
            .unwrap_or_default(),
        windows_installer: snapshot.installer.is_some(),
        needs_approval: snapshot.installer == Some(installer::Scope::Machine),
    }
}

impl Updates {
    /// Connects the update service to `window`. `automatic` is false for smoke and probe
    /// runs, which never contact GitHub on their own. `shown` opens once the first window
    /// shows, or aborts when it never will.
    pub(crate) fn install(
        window: &MainWindow,
        presenter: Rc<RefCell<Presenter>>,
        at_start: AtStart,
        shown: Arc<Gate>,
        automatic: bool,
        revealed: Rc<dyn Fn() -> bool>,
        restart: RestartRequest,
    ) -> Rc<Self> {
        let weak = window.as_weak();
        let controller = UpdateController::start_with(
            move || {
                let report = report_when_shown(
                    &shown,
                    || at_start.read(),
                    |version| {
                        let Some(folder) = &at_start.installation else {
                            return;
                        };
                        if let Err(error) = apply::confirm(folder, version) {
                            eprintln!("Midnight Explorer: cannot confirm the update: {error}");
                        }
                    },
                );
                environment(at_start.installation, report)
            },
            Box::new(move |snapshot| {
                let view = view(&snapshot);
                let _ = weak.upgrade_in_event_loop(move |window| {
                    midnight_ui::show_update(&window, &view);
                });
            }),
        );
        let updates = Rc::new(Self {
            controller: RefCell::new(controller),
            _timer: slint::Timer::default(),
        });
        updates.connect(window, &presenter, restart);
        updates.schedule_startup(presenter, automatic, revealed);
        updates
    }

    fn previews(presenter: &Rc<RefCell<Presenter>>) -> bool {
        presenter
            .try_borrow()
            .ok()
            .and_then(|p| p.loaded_update_preferences())
            .unwrap_or_default()
            .previews
    }

    fn connect(
        self: &Rc<Self>,
        window: &MainWindow,
        presenter: &Rc<RefCell<Presenter>>,
        restart: RestartRequest,
    ) {
        let state = window.global::<UpdateState>();
        let this = Rc::downgrade(self);
        let weak = window.as_weak();
        let preferences = presenter.clone();
        state.on_open_dialog(move |check| {
            let (Some(this), Some(window)) = (this.upgrade(), weak.upgrade()) else {
                return;
            };
            midnight_ui::open_update_dialog(&window);
            if check {
                this.controller
                    .borrow()
                    .check(true, Self::previews(&preferences));
            }
        });
        let this = Rc::downgrade(self);
        let preferences = presenter.clone();
        state.on_check_now(move || {
            if let Some(this) = this.upgrade() {
                this.controller
                    .borrow()
                    .check(true, Self::previews(&preferences));
            }
        });
        let this = Rc::downgrade(self);
        state.on_download(move || {
            if let Some(this) = this.upgrade() {
                this.controller.borrow().download();
            }
        });
        let this = Rc::downgrade(self);
        state.on_skip(move || {
            if let Some(this) = this.upgrade() {
                this.controller.borrow().skip();
            }
        });
        let this = Rc::downgrade(self);
        let weak = window.as_weak();
        state.on_restart(move || {
            let (Some(this), Some(window)) = (this.upgrade(), weak.upgrade()) else {
                return;
            };
            let controller = this.controller.borrow();
            let chosen = match (controller.staged(), controller.installer_ready()) {
                (Some((installation, staged)), _) => Restart::Swap(installation, staged),
                (None, Some(ready)) => Restart::Installer(ready),
                (None, None) => return,
            };
            drop(controller);
            *restart.borrow_mut() = Some(chosen);
            midnight_ui::close_update_dialog(&window);
            // The ordinary close: running jobs are offered first, the session is saved.
            window.invoke_exit();
        });
    }

    fn schedule_startup(
        self: &Rc<Self>,
        presenter: Rc<RefCell<Presenter>>,
        automatic: bool,
        revealed: Rc<dyn Fn() -> bool>,
    ) {
        let this = Rc::downgrade(self);
        let schedule = RefCell::new(StartupSchedule::new(automatic));
        self._timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(500),
            move || {
                let Some(this) = this.upgrade() else {
                    return;
                };
                let preferences = presenter
                    .try_borrow()
                    .ok()
                    .and_then(|p| p.loaded_update_preferences());
                let tick = schedule
                    .borrow_mut()
                    .tick(Instant::now(), revealed(), preferences);
                if let Some(updates) = tick.check {
                    this.controller
                        .borrow()
                        .startup_check(updates.previews, STARTUP_INTERVAL);
                }
                if tick.stop {
                    this._timer.stop();
                }
            },
        );
    }

    /// Stops a download in progress; the process is about to exit.
    pub(crate) fn stop(&self) {
        self.controller.borrow_mut().stop();
    }
}

/// Starts the updater or the Windows Installer hand-off for `restart` and returns; the
/// caller exits right after.
pub(crate) fn start_updater(
    restart: Restart,
    arguments: Vec<OsString>,
    working_folder: PathBuf,
) -> Result<(), String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let (installation, staged) = match restart {
        Restart::Swap(installation, staged) => (installation, staged),
        Restart::Installer(ready) => {
            let private = midnight_update::private_folder()
                .ok_or_else(|| "The private update folder cannot be used.".to_owned())?;
            let (helper, request) =
                installer::prepare(&ready, &executable, &private, working_folder, arguments)
                    .map_err(|error| format!("The installation cannot be started: {error}"))?;
            return installer::start(&helper, &request)
                .map_err(|error| format!("The installation cannot be started: {error}"));
        }
    };
    let (updater, request) = apply::prepare_restart(
        &installation,
        &staged.folder,
        &executable,
        working_folder,
        arguments,
    )
    .map_err(|error| format!("The update cannot be started: {error}"))?;
    apply::start_updater(&updater, &request)
        .map_err(|error| format!("The updater cannot be started: {error}"))
}

#[cfg(test)]
mod startup_tests {
    use super::*;
    use crate::startup_gate::Owner;
    use midnight_core::UpdatePreferences;
    use std::sync::mpsc;

    const TICK: Duration = Duration::from_millis(500);
    const VERSION: &str = "0.5.2";

    /// An installation folder with an update in progress.
    fn installation(name: &str) -> PathBuf {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../_build/tmp")
            .join(format!("update-start-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(midnight_update::install::work_folder(&folder)).unwrap();
        folder
    }

    /// Whether the updater, which reads `confirmed` while it waits, sees this start
    /// confirmed.
    fn confirmed(folder: &Path) -> bool {
        std::fs::read_to_string(midnight_update::install::work_folder(folder).join("confirmed"))
            .is_ok_and(|text| text.trim() == VERSION)
    }

    /// What this copy learns at start about the release folder `folder`, whose instance
    /// lock it holds.
    fn locked(folder: &Path) -> AtStart {
        AtStart {
            installation: Some(folder.to_owned()),
            locked: true,
            installer_private: None,
        }
    }

    /// A failed native start hands over to a software-rendering process. The first process
    /// never shows its window, so the outcome an update left (here: not installed) stays
    /// for the process the user sees, which reports it once.
    #[test]
    fn an_update_outcome_waits_for_the_process_whose_window_shows() {
        let folder = installation("outcome");
        let result = midnight_update::install::work_folder(&folder).join("result.json");
        std::fs::write(
            &result,
            r#"{"outcome":"not-applied","reason":"The download was incomplete."}"#,
        )
        .unwrap();
        let confirms = std::cell::Cell::new(0);

        // The native attempt: its window never shows.
        let failed = Owner::new();
        let at_start = locked(&folder);
        let gate = failed.gate();
        drop(failed);
        let report = report_when_shown(&gate, || at_start.read(), |_| confirms.set(1));
        assert_eq!(report, apply::StartupReport::default());
        assert!(result.is_file(), "the failed attempt consumed the outcome");

        // The software-rendering child shows its window.
        let shown = Owner::new();
        shown.gate().reveal();
        let at_start = locked(&folder);
        let report = report_when_shown(&shown.gate(), || at_start.read(), |_| confirms.set(1));
        assert_eq!(
            report.outcome,
            Some(apply::Outcome::NotApplied {
                reason: "The download was incomplete.".into()
            })
        );
        assert!(!result.exists(), "an outcome is reported once");
        assert_eq!(confirms.get(), 0, "no update was in progress");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The new version confirms its start as soon as its window shows, however late its
    /// settings arrive, and never when its window does not show: the updater rolls back.
    #[test]
    fn a_start_is_confirmed_when_its_window_shows_and_only_then() {
        let folder = installation("confirm");
        let in_progress = || apply::StartupReport {
            confirm: Some(VERSION.into()),
            ..Default::default()
        };
        let confirm = |version: &str| apply::confirm(&folder, version).unwrap();

        let never = Owner::new();
        let gate = never.gate();
        drop(never);
        report_when_shown(&gate, in_progress, confirm);
        assert!(!confirmed(&folder));

        let owner = Owner::new();
        let gate = owner.gate();
        let (done, finished) = mpsc::channel();
        std::thread::scope(|scope| {
            let waiter = gate.clone();
            scope.spawn(move || {
                let report = report_when_shown(&waiter, in_progress, confirm);
                let _ = done.send(report);
            });
            // Unblock the waiter whatever happens below, so the scope always ends.
            struct Release<'a>(&'a Gate);
            impl Drop for Release<'_> {
                fn drop(&mut self) {
                    self.0.abort();
                }
            }
            let _release = Release(&gate);
            assert!(
                finished.recv_timeout(Duration::from_millis(40)).is_err(),
                "the start was confirmed before the window showed"
            );
            assert!(!confirmed(&folder));
            gate.reveal();
            let report = finished
                .recv_timeout(Duration::from_secs(5))
                .expect("the shown window did not release the update thread");
            assert_eq!(report.confirm.as_deref(), Some(VERSION));
        });
        assert!(confirmed(&folder));
        drop(owner);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Ticks the timer every 500 ms for `span`, as the event loop does: the window shows
    /// from `shown` on and the settings are read from `read` on (`None`: never). Returns
    /// when the startup check ran and when the timer stopped, as times since the first
    /// tick.
    struct Run {
        checked: Option<Duration>,
        stopped: Option<Duration>,
    }
    fn simulate(
        automatic: bool,
        span: Duration,
        shown: Option<Duration>,
        read: Option<Duration>,
    ) -> Run {
        let start = Instant::now();
        let mut schedule = StartupSchedule::new(automatic);
        let mut result = Run {
            checked: None,
            stopped: None,
        };
        let mut elapsed = Duration::ZERO;
        while elapsed <= span {
            let preferences = read
                .filter(|read| elapsed >= *read)
                .map(|_| UpdatePreferences {
                    check_at_startup: true,
                    previews: true,
                });
            let revealed = shown.is_some_and(|shown| elapsed >= shown);
            let tick = schedule.tick(start + elapsed, revealed, preferences);
            if tick.check.is_some() {
                assert!(result.checked.is_none(), "checked twice");
                result.checked = Some(elapsed);
            }
            if tick.stop {
                result.stopped = Some(elapsed);
                break;
            }
            elapsed += TICK;
        }
        result
    }

    #[test]
    fn settings_read_after_the_wait_skip_the_startup_check() {
        let late = Duration::from_secs(10) + PREFERENCES_WAIT + Duration::from_secs(20);
        let run = simulate(true, late * 2, Some(Duration::from_secs(10)), Some(late));
        assert_eq!(run.checked, None);
        assert_eq!(
            run.stopped,
            Some(Duration::from_secs(10) + PREFERENCES_WAIT)
        );
        // Read within the wait, they decide the startup check as before.
        let read = Duration::from_secs(60);
        let run = simulate(true, late, Some(Duration::from_secs(10)), Some(read));
        assert_eq!(run.checked, Some(read));
        assert_eq!(run.stopped, Some(read));
    }

    #[test]
    fn a_start_ends_only_while_an_update_holds_the_installation() {
        assert_eq!(admitted(Ok(7)), Ok(Some(7)));
        assert_eq!(
            admitted::<()>(Err(NoInstanceLock::Updating)),
            Err(UpdateInProgress)
        );
        // A folder that no update replaces runs without the lock.
        assert_eq!(admitted::<()>(Err(NoInstanceLock::Unavailable)), Ok(None));
    }

    #[test]
    fn a_window_that_never_shows_makes_no_startup_check() {
        let run = simulate(true, PREFERENCES_WAIT * 2, None, Some(Duration::ZERO));
        assert_eq!(run.checked, None);
        assert_eq!(run.stopped, None);
    }

    #[test]
    fn the_timer_stops_even_when_the_settings_never_arrive() {
        let run = simulate(true, Duration::from_secs(3600), Some(Duration::ZERO), None);
        assert_eq!(run.checked, None);
        assert_eq!(run.stopped, Some(PREFERENCES_WAIT));
        // A run that never checks on its own stops at once.
        let run = simulate(false, Duration::from_secs(60), Some(Duration::ZERO), None);
        assert_eq!(run.stopped, Some(Duration::ZERO));
    }
}
