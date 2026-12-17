//! Thin UI adapters. Reading, parsing, search, layout and selection run on the backend.
#![deny(unsafe_code)]

#[cfg(feature = "acceptance-seams")]
pub mod acceptance_seams;
mod appearance;
#[cfg(test)]
mod control_sync_tests;
#[cfg(test)]
mod document_layout_tests;
mod find;
#[cfg(test)]
mod find_action_tests;
mod fullscreen;
mod host_requests;
#[cfg(test)]
mod host_requests_tests;
mod image_camera;
#[cfg(test)]
mod image_key_tests;
mod image_motion;
#[cfg(test)]
mod image_presentation_tests;
#[cfg(test)]
mod image_seek_tests;
mod image_tiles;
mod image_zoom;
#[cfg(test)]
mod kinetic_tests;
#[cfg(test)]
mod layout_handshake_tests;
mod links;
#[cfg(test)]
mod links_tests;
mod media_controls;
#[cfg(test)]
mod media_layout_tests;
#[cfg(test)]
mod opening_retirement_tests;
#[cfg(test)]
mod opening_tests;
mod photo_panel;
mod pixel_delivery;
mod pixel_preparation;
mod preferences;
mod raster_camera;
#[cfg(test)]
mod raster_frontier_tests;
mod raster_motion;
mod raster_presentation;
#[cfg(test)]
mod raster_presentation_tests;
mod raster_rebase;
#[cfg(test)]
mod raster_rebase_tests;
#[cfg(test)]
mod raster_render_tests;
#[cfg(test)]
mod raster_strip_tests;
mod sandbox_notice;
#[cfg(test)]
mod sandbox_notice_tests;
#[cfg(test)]
mod scrollbar_drag_tests;
mod scrolling;
mod source_mark;
#[cfg(test)]
mod source_mark_tests;
mod text_position;
#[cfg(test)]
mod text_presentation_tests;
mod tick;
mod tooltip;
mod web_cursor;
mod web_input;
#[cfg(test)]
mod web_input_tests;
#[cfg(test)]
mod web_popup_tests;
#[cfg(test)]
mod web_wheel_tests;
mod wheel_setting;
#[cfg(test)]
mod whole_copy_tests;
mod zoom_entry;
mod zoom_field;
use zoom_field::{begin_zoom_edit, end_zoom_edit, enter_zoom};
#[cfg(test)]
mod zoom_entry_ui_tests;

use midnight_core::*;
use midnight_viewer_engine::{Service, WindowSession};
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, Timer, TimerMode};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

#[allow(unsafe_code)]
mod generated {
    slint::include_modules!();
}
pub use generated::{
    MediaControlsState, PhotoField, ViewerImageTile, ViewerRasterTile, ViewerWindow,
};
pub use midnight_ui_input::WindowPlacement;

pub type KeyResolver = Rc<dyn Fn(&ShortcutChord, bool) -> Option<String>>;
/// Called once after initial backend content is ready, fails, or closes before readiness.
///
/// Closing a window that has not displayed content reports `Err` synchronously
/// from inside the close call (`ViewerWindows::close_all`, Escape or the window's
/// close button). The callback may re-enter `ViewerWindows`; no manager state is
/// borrowed while it runs.
pub type OpenReady = Box<dyn FnOnce(Result<(), String>)>;
pub use host_requests::{HostListener, ViewerHandle, ViewerHostRequest};
pub use links::LinkListener;
pub use source_mark::SourceMark;
type PreferencesListener = Rc<dyn Fn(ViewerPreferenceChange)>;
type PreferencesRelay = Rc<RefCell<PreferencesListener>>;
/// Whether the system asks for less motion, as the host reads it (`set_motion_preference`).
type MotionPreference = Rc<RefCell<Rc<dyn Fn() -> bool>>>;
/// A window's native observer: the closure winit's events reach (`on_winit_window_event`).
type NativeObserver =
    Rc<RefCell<dyn FnMut(&slint::winit_030::winit::event::WindowEvent) -> EventResult>>;
type InputSender = Rc<dyn Fn(ViewerInput) -> bool>;

#[derive(Default)]
struct LayoutState {
    token: u64,
    mode: u16,
    generation_floor: u64,
    pending_ack: bool,
    awaiting_frame: bool,
}

impl LayoutState {
    fn accepts_frame(&self, frame: &ViewerFrame) -> bool {
        frame.generation >= self.generation_floor
            && (self.token == 0 || (!self.pending_ack && frame.mode == self.mode))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct DocumentLayoutIntent {
    token: u64,
    layout: DocumentLayout,
    requested_frame: u64,
    submitted_frame: Option<u64>,
}

/// The open viewer windows; a closed one stays until its callbacks have returned.
type WindowList = RefCell<Vec<Rc<OpenWindow>>>;

pub struct ViewerWindows {
    service: Service,
    windows: Rc<WindowList>,
    app_icon: RefCell<slint::Image>,
    preferences_listener: PreferencesRelay,
    appearance: RefCell<Option<appearance::AppAppearance>>,
    motion_preference: MotionPreference,
    link_listener: links::Relay,
    host_listener: host_requests::Relay,
    /// One viewer component constructed ahead of the next opening (`SpareWindow`).
    spare: Rc<SpareWindow>,
    /// This application session's last viewer search, which every new window's Find bar
    /// starts with (`find.rs`). Never saved.
    query: Rc<RefCell<ViewerQuery>>,
}

/// At most one never-shown viewer component, built on the UI thread while it is idle.
///
/// Creating a viewer component also creates its window renderer, and Slint's winit
/// backend checks for a hardware graphics adapter each time it does so by enumerating
/// every adapter: 150-180 ms on the UI thread on Windows, although every window renders
/// with the application's one shared device. The spare moves that cost off the opening.
/// It is built only when the application is idle: no keyboard, pointer, wheel or touch
/// input to any of its windows for `SPARE_QUIET` (`note_user_input_event`), no viewer
/// opening or moving, and the application's gate (its main window shown and not
/// minimized) open. Otherwise it tries again later, at most `SPARE_ATTEMPTS` times
/// until the next opening. It is a component only: no surface, backend session or helper
/// process exists until an opening shows it. Its native window may exist already: under
/// Wayland, winit creates the window's xdg_toplevel with the component, and the desktop
/// lists it (GNOME's dock counts a second window), so the application builds no spare in
/// a Wayland session (`midnight-explorer` `viewers.rs`). Nothing is built before
/// `prepare_spare_window`, not even after an opening; `release_spare_window` drops it
/// and stops refilling.
///
/// When Slint skips that check (`SLINT_WGPU_CPU`, which the application sets on Windows
/// while it shares one hardware device), a component is built in about 0.1 ms (1.6 ms the
/// first time) and an idle spare would only hold 36-39 MB, so none is built
/// (docs/verification/2026-11-28-job-window-opening.md).
struct SpareWindow {
    /// Whether Slint checks for an adapter per window, the cost the spare exists to move.
    useful: bool,
    window: RefCell<Option<ViewerWindow>>,
    timer: Timer,
    /// Off until `prepare_spare_window` and again after `release_spare_window`: an
    /// opening refills the spare only while the application wants one.
    enabled: Cell<bool>,
    attempts: Cell<u32>,
    windows: std::rc::Weak<WindowList>,
    gate: RefCell<Option<Rc<dyn Fn() -> bool>>>,
}

/// Input-free time before the spare is built, and the shortest wait between attempts.
const SPARE_QUIET: Duration = Duration::from_millis(1500);
const SPARE_RETRY: Duration = Duration::from_millis(500);
/// Attempts after one opening (at least 20 s of waiting for idleness), then none until
/// the next opening.
const SPARE_ATTEMPTS: u32 = 40;

thread_local! {
    static LAST_INPUT: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Record user input to any application window; the spare viewer component waits for
/// `SPARE_QUIET` without it. Call from the event loop's window-event observer.
pub fn note_user_input_event(event: &slint::winit_030::winit::event::WindowEvent) {
    use slint::winit_030::winit::event::WindowEvent;
    if matches!(
        event,
        WindowEvent::KeyboardInput { .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::CursorMoved { .. }
            | WindowEvent::Touch(_)
            | WindowEvent::PinchGesture { .. }
            | WindowEvent::PanGesture { .. }
    ) {
        note_user_input_at(Instant::now());
    }
}

fn note_user_input_at(at: Instant) {
    LAST_INPUT.with(|last| last.set(Some(at)));
}

#[derive(Debug, PartialEq, Eq)]
enum SpareAttempt {
    Build,
    Wait(Duration),
    Stop,
}

/// Whether Slint's renderer checks for a hardware adapter each time a window component is
/// built: it skips the check while `SLINT_WGPU_CPU` is set.
fn slint_checks_adapters() -> bool {
    std::env::var_os("SLINT_WGPU_CPU").is_none()
}

impl SpareWindow {
    fn new(windows: std::rc::Weak<WindowList>, useful: bool) -> Self {
        Self {
            useful,
            window: RefCell::default(),
            timer: Timer::default(),
            enabled: Cell::new(false),
            attempts: Cell::new(0),
            windows,
            gate: RefCell::default(),
        }
    }

    /// Start a new series of attempts, the first after `SPARE_QUIET`; none when a spare
    /// would save nothing.
    fn schedule(self: &Rc<Self>) {
        if !self.useful {
            return;
        }
        self.attempts.set(0);
        self.arm(SPARE_QUIET);
    }

    fn arm(self: &Rc<Self>, delay: Duration) {
        if !self.enabled.get() {
            return;
        }
        let spare = Rc::downgrade(self);
        self.timer.start(TimerMode::SingleShot, delay, move || {
            let Some(spare) = spare.upgrade() else {
                return;
            };
            match spare.attempt(Instant::now()) {
                SpareAttempt::Build => {
                    if let Ok(window) = ViewerWindow::new() {
                        *spare.window.borrow_mut() = Some(window);
                    }
                }
                SpareAttempt::Wait(delay) => spare.arm(delay),
                SpareAttempt::Stop => {}
            }
        });
    }

    /// Whether the spare can be built at `now`, or how long to wait before asking again.
    fn attempt(&self, now: Instant) -> SpareAttempt {
        if !self.enabled.get() || self.window.borrow().is_some() {
            return SpareAttempt::Stop;
        }
        let quiet = LAST_INPUT.with(Cell::get).map_or(Duration::ZERO, |at| {
            SPARE_QUIET.saturating_sub(now.saturating_duration_since(at))
        });
        let busy = self.windows.upgrade().is_some_and(|windows| {
            windows.borrow().iter().any(|open| {
                !open.closed.get()
                    && (open.ready.borrow().is_some()
                        || open.raster_redraw.running()
                        || open.image_redraw.running()
                        || web_input::gliding(open))
            })
        });
        let gated = self.gate.borrow().as_ref().is_some_and(|gate| !gate());
        if quiet.is_zero() && !busy && !gated {
            return SpareAttempt::Build;
        }
        if self.attempts.get() >= SPARE_ATTEMPTS {
            return SpareAttempt::Stop;
        }
        self.attempts.set(self.attempts.get() + 1);
        SpareAttempt::Wait(quiet.max(SPARE_RETRY))
    }

    /// The prepared component, or a new one when none is ready; schedules the next.
    fn take(self: &Rc<Self>) -> Result<ViewerWindow, slint::PlatformError> {
        let window = self.window.borrow_mut().take();
        self.schedule();
        window.map_or_else(ViewerWindow::new, Ok)
    }
}

struct OpenWindow {
    window: ViewerWindow,
    /// The manager's list, which releases this window once it is closed.
    windows: std::rc::Weak<WindowList>,
    /// The archive sessions that this viewer of an archive member holds (`sessions_of`).
    archive: Vec<u64>,
    media_controls: media_controls::MediaControls,
    session: Rc<WindowSession>,
    input: RefCell<InputSender>,
    /// The geometry and retry tick (`tick.rs`), running only while it has work.
    timer: Timer,
    /// The tick stopped itself for want of work; `tick::wake` starts it again.
    tick_idle: Cell<bool>,
    closed: Cell<bool>,
    /// Keeps the window's tips inside it (`tooltip.rs`) until it closes.
    tooltip_observer: RefCell<Option<midnight_ui_input::PostWindowEventObserver>>,
    /// A whole-file Copy runs on the backend (`ViewerOutput::Copying`): Escape stops it.
    copying: Cell<bool>,
    ready: RefCell<Option<OpenReady>>,
    opening_succeeded: Cell<bool>,
    preparation: RefCell<Option<pixel_preparation::Preparation>>,
    prepared_pixels: RefCell<Option<pixel_preparation::PreparedPixels>>,
    palette: appearance::PaletteGate,
    /// The application presentation last applied, and whether this window is active:
    /// an inactive window paints its selection with the theme's inactive pair.
    app_appearance: RefCell<Option<appearance::AppAppearance>>,
    active: Cell<bool>,
    last_geometry: Cell<(u32, u32, u32)>,
    layout: RefCell<LayoutState>,
    frame: Cell<u64>,
    frame_generation: Cell<u64>,
    raster_size: Cell<(u32, u32)>,
    modes: RefCell<Vec<u16>>,
    /// Chooser index of the mode presented by the last frame or requested since.
    /// A refused request restores this authoritative value.
    mode_index: Cell<i32>,
    preferences_listener: PreferencesRelay,
    motion_preference: MotionPreference,
    image_info: RefCell<Option<ViewerImageInfo>>,
    photo: photo_panel::Photo,
    document_layout: RefCell<Option<DocumentLayoutIntent>>,
    font_catalog_ready: Cell<bool>,
    image_zoom: RefCell<image_zoom::Intent>,
    image_camera: RefCell<image_camera::Camera>,
    image_textures: RefCell<image_tiles::Textures>,
    image_redraw: Timer,
    raster_redraw: Timer,
    raster_motion: RefCell<raster_motion::Motion>,
    retained_raster: RefCell<raster_presentation::State>,
    raster_rebase: RefCell<raster_rebase::State>,
    image_native: RefCell<image_motion::Native>,
    text_position: RefCell<text_position::TextPosition>,
    web_native: RefCell<web_input::Native>,
    links: RefCell<links::LinkState>,
    host: host_requests::State,
    /// The viewed file's mark in the panel it came from (`source_mark.rs`).
    source_mark: RefCell<source_mark::State>,
    key_resolver: RefCell<KeyResolver>,
    /// The manager's last search of this session (`ViewerWindows::query`).
    query: Rc<RefCell<ViewerQuery>>,
    /// The "Aa" choice this window started with in place of the saved one, until the
    /// user changes it (`ViewerQuery::case_sensitive`).
    case_override: Cell<Option<bool>>,
    /// The native observer and frames of the acceptance seams (`acceptance_seams`).
    #[cfg(feature = "acceptance-seams")]
    seam: acceptance_seams::Seam,
}

impl OpenWindow {
    fn opened(&self, result: Result<(), String>) {
        let ready = self.ready.borrow_mut().take();
        if let Some(ready) = ready {
            ready(result);
        }
    }

    fn acknowledge_opening(&self, result: Option<Result<(), String>>) {
        match result {
            Some(Ok(())) => self.opening_succeeded.set(true),
            Some(Err(error)) => self.opened(Err(error)),
            None => {}
        }
        if self.frame.get() != 0 && self.opening_succeeded.replace(false) {
            self.opened(Ok(()));
        }
    }

    fn enqueue(&self, input: ViewerInput) -> bool {
        if self.closed.get() {
            return false;
        }
        // A refused input may leave a retry (a position, a layout) to the tick.
        tick::wake(self);
        if !self.window.get_web_policy_change_allowed()
            && matches!(
                &input,
                ViewerInput::Web {
                    input: viewer_web::CommandKind::Policy(_),
                    ..
                }
            )
        {
            return false;
        }
        if let ViewerInput::DocumentLayout { frame, .. } = &input
            && (*frame == 0
                || *frame != self.frame.get()
                || !self.text_position.borrow().context_available()
                || self
                    .image_info
                    .borrow()
                    .as_ref()
                    .and_then(|info| info.document_layout)
                    .is_none())
        {
            return false;
        }
        // A refused browser never paints, so its notice's Install… passes too.
        if self.layout.borrow().awaiting_frame
            && !matches!(
                input,
                ViewerInput::LayoutReady { .. }
                    | ViewerInput::Resize(_)
                    | ViewerInput::Mode(_)
                    | ViewerInput::NextFile
                    | ViewerInput::PreviousFile
                    | ViewerInput::SelectedFile { .. }
                    | ViewerInput::RetainedRaster(_)
                    | ViewerInput::InstallSandboxPermission
                    | ViewerInput::CancelCopy
                    | ViewerInput::Close
            )
        {
            return false;
        }
        let sender = self.input.borrow().clone();
        // A hover question (what the pointer is over, `links.rs`) is asked whenever the
        // pointer moves, also while a wheel glide runs: it must not stop the glide.
        let interrupts = !matches!(
            input,
            ViewerInput::Scroll { .. }
                | ViewerInput::RasterRebase { .. }
                | ViewerInput::Raster {
                    input: ViewerRasterInput::PanTo { .. } | ViewerRasterInput::Hover { .. },
                    ..
                }
        );
        let changes_context = matches!(
            input,
            ViewerInput::Mode(_)
                | ViewerInput::NextFile
                | ViewerInput::PreviousFile
                | ViewerInput::SelectedFile { .. }
                | ViewerInput::Resize(_)
                | ViewerInput::Search { .. }
                | ViewerInput::Seek(_)
                | ViewerInput::Pan(_)
                | ViewerInput::Position { .. }
        );
        let retires_document = matches!(
            input,
            ViewerInput::Mode(_)
                | ViewerInput::NextFile
                | ViewerInput::PreviousFile
                | ViewerInput::SelectedFile { .. }
                | ViewerInput::Close
        );
        let replaces_motion =
            retires_document || (changes_context && !matches!(input, ViewerInput::Resize(_)));
        let accepted = sender(input);
        if accepted && replaces_motion {
            raster_motion::retire_raw(self);
        }
        if accepted && retires_document {
            self.document_layout.borrow_mut().take();
        }
        if accepted && interrupts {
            raster_motion::cancel(self);
        }
        if accepted && changes_context {
            raster_rebase::cancel_context(self);
            self.retained_raster.borrow_mut().camera.suspend();
        }
        accepted
    }
}

impl ViewerWindows {
    pub fn new(service: Service) -> Self {
        let windows: Rc<WindowList> = Rc::default();
        Self {
            service,
            app_icon: RefCell::default(),
            preferences_listener: Rc::new(RefCell::new(Rc::new(|_| {}))),
            appearance: RefCell::new(None),
            motion_preference: Rc::new(RefCell::new(Rc::new(|| false))),
            link_listener: links::relay(),
            host_listener: host_requests::relay(),
            spare: Rc::new(SpareWindow::new(
                Rc::downgrade(&windows),
                slint_checks_adapters(),
            )),
            windows,
            query: Rc::default(),
        }
    }

    /// The query the next viewer window's Find bar starts with: the last search of this
    /// session in any viewer, or the last `seed_query`.
    pub fn query(&self) -> ViewerQuery {
        self.query.borrow().clone()
    }

    /// Start the next windows with `query`, such as the containing text of the Find
    /// window whose result is viewed next. An empty query changes nothing.
    pub fn seed_query(&self, query: ViewerQuery) {
        if !query.query.is_empty() {
            *self.query.borrow_mut() = query;
        }
    }

    /// Build one viewer component ahead of the next opening while the UI thread is idle
    /// (`SpareWindow`). Call once the main window is shown; every opening then schedules
    /// the next spare itself. Without this call no spare is ever built.
    pub fn prepare_spare_window(&self) {
        self.spare.enabled.set(true);
        if self.spare.window.borrow().is_none() {
            self.spare.schedule();
        }
    }

    /// The application's own condition for building the spare component, checked with
    /// the idleness above, for example that its main window is shown and not minimized.
    pub fn set_spare_window_gate(&self, gate: Rc<dyn Fn() -> bool>) {
        *self.spare.gate.borrow_mut() = Some(gate);
    }

    /// Drop the spare component and build no other one until `prepare_spare_window`.
    pub fn release_spare_window(&self) {
        self.spare.enabled.set(false);
        self.spare.timer.stop();
        drop(self.spare.window.borrow_mut().take());
    }

    /// What the main window does for a link followed in a viewer: open a folder or
    /// reveal a file in the active panel, or open an address with the system's handler.
    /// It answers with the viewer's status line.
    pub fn set_link_listener(&self, listener: LinkListener) {
        *self.link_listener.borrow_mut() = listener;
    }

    pub fn set_preferences_listener(&self, listener: Rc<dyn Fn(ViewerPreferenceChange)>) {
        *self.preferences_listener.borrow_mut() = listener;
    }

    /// Set the host's icon on current viewers and those opened later.
    pub fn set_app_icon(&self, icon: slint::Image) {
        self.app_icon.replace(icon.clone());
        for open in self
            .windows
            .borrow()
            .iter()
            .filter(|open| !open.closed.get())
        {
            open.window.set_app_icon(icon.clone());
        }
    }

    /// Whether the system asks for less motion (Windows: animation effects off), as the
    /// host reads it. Each window asks with its first native event and whenever it gains
    /// the focus; wheel notches and scroll keys then move at once, without a glide, and
    /// no touchpad momentum is synthesised. Without a source, motion is full.
    pub fn set_motion_preference(&self, source: Rc<dyn Fn() -> bool>) {
        *self.motion_preference.borrow_mut() = source;
    }

    /// The user's number format, read when a zoom percentage is typed: its decimal
    /// separator reads and shows the typed value.
    pub fn set_number_locale(&self, source: Rc<dyn Fn() -> NumberLocale>) {
        zoom_entry::set_locale(source);
    }

    /// Apply the displayed app theme to chrome and the document palette colors (with
    /// the theme's inactive selection pair in inactive windows). Document fonts, zoom,
    /// layout and preference listeners are unaffected.
    pub fn apply_appearance(
        &self,
        appearance: &ViewerAppearance,
        theme: PreferenceTheme,
        density: UiDensity,
        desktop_font_size: u16,
        touch_font_size: u16,
    ) {
        let next = appearance::AppAppearance::new(
            appearance,
            theme,
            density,
            desktop_font_size,
            touch_font_size,
        );
        let changed = self.appearance.borrow().as_ref() != Some(&next);
        if changed {
            *self.appearance.borrow_mut() = Some(next.clone());
        }
        for open in self
            .windows
            .borrow()
            .iter()
            .filter(|open| !open.closed.get())
        {
            if changed {
                next.present(&open.window);
            }
            // Equal app tuples do not resubmit accepted colors. A refused
            // admission remains retryable without rewriting widget properties.
            next.restore_palette(open);
        }
    }

    /// Restore without reporting a user edit or writing application settings.
    pub fn restore_preferences(&self, preferences: std::sync::Arc<ViewerPreferences>) {
        // Release closed windows, and do not hold the list while presenting.
        let windows = {
            let mut windows = self.windows.borrow_mut();
            windows.retain(|window| !window.closed.get());
            windows.clone()
        };
        for open in &windows {
            let previous = open.session.preferences();
            let layout_changed = previous.wrap != preferences.wrap
                || previous.line_numbers != preferences.line_numbers
                || previous.text_font != preferences.text_font
                || previous.source_font != preferences.source_font
                || previous.markdown_font != preferences.markdown_font
                || previous.markdown_preset != preferences.markdown_preset
                || previous.markdown_full_width != preferences.markdown_full_width;
            if let Err(message) = open.session.restore_preferences(preferences.clone()) {
                open.window
                    .set_status(midnight_core::visible_name(&message).as_ref().into());
            } else {
                if layout_changed {
                    raster_rebase::cancel_context(open);
                    raster_motion::cancel(open);
                    open.retained_raster.borrow_mut().camera.suspend();
                }
                preferences::present(open);
            }
        }
    }

    pub fn open(
        &self,
        launch: ViewerLaunch,
        appearance: ViewerAppearance,
        placement: impl Into<WindowPlacement>,
        keys: KeyResolver,
        copy: Rc<dyn Fn(String)>,
    ) -> Result<slint::Weak<ViewerWindow>, String> {
        self.open_with_ready(launch, appearance, placement, keys, copy, Box::new(|_| {}))
    }

    /// Window construction is synchronous; `ready` separately acknowledges initial content.
    /// Synchronous errors are returned without invoking `ready`.
    pub fn open_with_ready(
        &self,
        launch: ViewerLaunch,
        appearance: ViewerAppearance,
        placement: impl Into<WindowPlacement>,
        keys: KeyResolver,
        copy: Rc<dyn Fn(String)>,
        ready: OpenReady,
    ) -> Result<slint::Weak<ViewerWindow>, String> {
        self.open_from(launch, appearance, placement, keys, copy, ready, None)
    }

    /// `open_with_ready` for a file of a panel or Find window: Insert marks the viewed
    /// file there (`SourceMark`).
    #[allow(clippy::too_many_arguments)]
    pub fn open_from(
        &self,
        launch: ViewerLaunch,
        mut appearance: ViewerAppearance,
        placement: impl Into<WindowPlacement>,
        keys: KeyResolver,
        copy: Rc<dyn Fn(String)>,
        ready: OpenReady,
        source: Option<SourceMark>,
    ) -> Result<slint::Weak<ViewerWindow>, String> {
        // Release closed windows. The number of open viewer windows is the user's choice.
        self.windows
            .borrow_mut()
            .retain(|window| !window.closed.get());
        let opening_trace = pixel_preparation::OpeningTrace::new();
        self.service.prepare_catalogs();
        let app_appearance = self.appearance.borrow().clone();
        if let Some(app) = &app_appearance {
            app.merge_palette(&mut appearance);
        }
        let preferences = launch.preferences.clone();
        let archive = sessions_of(&launch);
        let placement = placement.into();
        let size = placement.logical_size();
        // Capture and decoder startup need no window. LayoutReady supplies the actual
        // physical canvas before the first viewport request, including image/PDF Fit.
        let provisional = ViewerGeometry {
            width: physical_extent(size.width, 1.0),
            height: physical_extent(size.height, 1.0),
            scale: 1.0,
        };
        let session = Rc::new(self.service.open_with_layout(
            launch,
            appearance.clone(),
            provisional,
        )?);
        let palette = prepare_session(&session, &appearance)?;
        // A failed native construction/show drops this session. Its Drop closes the
        // worker, which retires its capture and any already-started decoder.
        let window = self.spare.take().map_err(|error| error.to_string())?;
        opening_trace.mark(2, 0, 0, 0); // Slint component and renderer constructed.
        window.set_app_icon(self.app_icon.borrow().clone());
        // The Find bar starts with the session's last search, so F3 searches for it.
        let query = self.query();
        window.set_query(query.query.as_str().into());
        window.set_whole_words(query.whole_words);
        window.set_case_sensitive(query.case_sensitive.unwrap_or(preferences.case_sensitive));
        window.set_wrap_enabled(preferences.wrap);
        apply_window_size(&window, size);
        placement.apply(window.window());
        window.set_foreground(color(appearance.foreground));
        window.set_background_color(color(appearance.background));
        window.set_accent(color(appearance.accent));
        window.set_ui_font_size(appearance.font_size);
        window.set_ui_font_family(appearance.family.as_str().into());
        window.invoke_apply_palette(
            u16::from(appearance.background[0])
                + u16::from(appearance.background[1])
                + u16::from(appearance.background[2])
                > 384,
        );
        if let Some(app) = &app_appearance {
            app.present(&window);
        }
        opening_trace.mark(3, 0, 0, 0); // Native placement and appearance applied.
        if let Err(error) = window.show() {
            let _ = window.hide();
            return Err(error.to_string());
        }
        placement.shown(window.window());
        opening_trace.mark(4, 0, 0, 0); // Native window and surface shown.
        let geometry = window_geometry(&window);
        let input = Rc::downgrade(&session);
        let open = Rc::new_cyclic(|weak: &std::rc::Weak<OpenWindow>| OpenWindow {
            windows: Rc::downgrade(&self.windows),
            media_controls: media_controls::MediaControls::install(
                &window,
                Rc::new({
                    let weak = weak.clone();
                    move |control| {
                        weak.upgrade()
                            .is_some_and(|open| open.enqueue(ViewerInput::MediaControl(control)))
                    }
                }),
                // The level goes straight to the window's audio output: one atomic store,
                // never queued behind other input and never refused for a full queue.
                Rc::new({
                    let weak = weak.clone();
                    move |percent, muted| {
                        weak.upgrade().is_some_and(|open| {
                            !open.closed.get()
                                && open.session.set_media_volume(percent, muted).is_ok()
                        })
                    }
                }),
            ),
            window,
            archive,
            session,
            input: RefCell::new(Rc::new(move |value| {
                input.upgrade().is_some_and(|session| session.send(value))
            })),
            timer: Timer::default(),
            tick_idle: Cell::new(false),
            closed: Cell::new(false),
            tooltip_observer: RefCell::new(None),
            copying: Cell::new(false),
            ready: RefCell::new(Some(ready)),
            opening_succeeded: Cell::new(false),
            preparation: RefCell::new(None),
            prepared_pixels: RefCell::new(None),
            palette,
            app_appearance: RefCell::new(app_appearance),
            active: Cell::new(true),
            last_geometry: Cell::new((geometry.width, geometry.height, geometry.scale.to_bits())),
            layout: RefCell::new(LayoutState::default()),
            frame: Cell::new(0),
            frame_generation: Cell::new(0),
            raster_size: Cell::new((1, 1)),
            modes: RefCell::new(Vec::new()),
            mode_index: Cell::new(0),
            preferences_listener: self.preferences_listener.clone(),
            motion_preference: self.motion_preference.clone(),
            image_info: RefCell::new(None),
            photo: Default::default(),
            document_layout: RefCell::new(None),
            font_catalog_ready: Cell::new(false),
            image_zoom: RefCell::new(Default::default()),
            image_camera: RefCell::new(Default::default()),
            image_textures: RefCell::new(Default::default()),
            image_redraw: Timer::default(),
            raster_redraw: Timer::default(),
            raster_motion: RefCell::new(Default::default()),
            retained_raster: RefCell::new(Default::default()),
            raster_rebase: RefCell::new(Default::default()),
            image_native: RefCell::new(Default::default()),
            text_position: RefCell::new(Default::default()),
            web_native: RefCell::new(Default::default()),
            links: RefCell::new(links::LinkState::new(self.link_listener.clone())),
            host: host_requests::State::new(&self.host_listener),
            source_mark: Default::default(),
            key_resolver: RefCell::new(keys.clone()),
            query: self.query.clone(),
            case_override: Cell::new(query.case_sensitive),
            #[cfg(feature = "acceptance-seams")]
            seam: Default::default(),
        });
        bind(&open);
        host_requests::bind(&open);
        source_mark::install(&open, source);
        fullscreen::bind(&open);
        sandbox_notice::bind_copy(&open, copy.clone());
        preferences::present(&open);
        image_motion::install(&open);
        raster_motion::install(&open);
        if let Err(error) =
            pixel_delivery::bind(&open, self.service.clone(), copy.clone(), opening_trace)
        {
            open.ready.borrow_mut().take();
            close(&open);
            return Err(error);
        }
        if let Err(error) = tooltip::install(&open) {
            open.ready.borrow_mut().take();
            close(&open);
            return Err(error.to_string());
        }
        tick::install(&open, self.service.clone(), copy);
        open.window.invoke_focus_content();
        let weak_window = open.window.as_weak();
        self.windows.borrow_mut().push(open);
        Ok(weak_window)
    }

    /// The archive sessions (`ArchiveMount::id`) that open viewers of archive members
    /// hold, each with every session that encloses it.
    pub fn archive_sessions(&self) -> Vec<u64> {
        // Asked from the panels' callbacks, never while this list is being changed.
        self.windows
            .try_borrow()
            .map(|windows| {
                windows
                    .iter()
                    .filter(|open| !open.closed.get())
                    .flat_map(|open| open.archive.iter().copied())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Close the open viewers of members of archive session `session`, also of an archive
    /// inside it. Returns how many closed.
    pub fn close_archive(&self, session: u64) -> usize {
        // `close` may re-enter this manager: never while the list is borrowed.
        let windows: Vec<_> = self
            .windows
            .borrow()
            .iter()
            .filter(|open| !open.closed.get() && open.archive.contains(&session))
            .cloned()
            .collect();
        for open in &windows {
            close(open);
        }
        windows.len()
    }

    pub fn close_all(&self) {
        // `close` reports cancellation to `OpenReady` callbacks, which may
        // re-enter this manager. Never run them while the list is borrowed.
        let windows = std::mem::take(&mut *self.windows.borrow_mut());
        for open in windows {
            close(&open);
        }
    }
}

/// The archive sessions that a viewer of `launch` holds: its member's archive and every
/// archive that encloses that one.
fn sessions_of(launch: &ViewerLaunch) -> Vec<u64> {
    let Some(archive) = &launch.archive else {
        return Vec::new();
    };
    let mut sessions = vec![archive.mount.id()];
    let mut next = archive.mount.parent();
    while let Some(parent) = next
        && sessions.len() <= midnight_core::MAX_ARCHIVE_DEPTH
    {
        sessions.extend(parent.location.mount_id());
        next = parent.location.parent();
    }
    sessions
}

#[cfg(test)]
#[path = "archive_sessions_tests.rs"]
mod archive_sessions_tests;

/// A canvas need not be a whole number of physical pixels (for example 22.5 px
/// of chrome at 125%). Round to the nearest raster size: presentation maps it 1:1
/// to physical pixels and clips at most half a pixel instead of stretching.
fn physical_extent(logical: f32, scale: f32) -> u32 {
    (logical * scale).round().max(1.0) as u32
}

fn prepare_session(
    session: &WindowSession,
    opening_palette: &ViewerAppearance,
) -> Result<appearance::PaletteGate, String> {
    let palette = appearance::PaletteGate::opening(session, opening_palette);
    if !session.send(ViewerInput::RetainedRaster(true)) {
        return Err("Viewer input is unavailable.".into());
    }
    Ok(palette)
}

fn window_geometry(window: &ViewerWindow) -> ViewerGeometry {
    let scale = geometry_properties(window);
    ViewerGeometry {
        width: physical_extent(window.get_content_width(), scale),
        height: physical_extent(window.get_content_height(), scale),
        scale,
    }
}

fn geometry_properties(window: &ViewerWindow) -> f32 {
    let scale = window.window().scale_factor();
    apply_window_size(window, window.window().size().to_logical(scale));
    window.set_image_pixel_scale(1.0 / scale);
    scale
}

/// The layout choices that follow the window's logical size: compact and narrow
/// controls, and the size that plans the rows around an open Find bar.
fn apply_window_size(window: &ViewerWindow, size: slint::LogicalSize) {
    window.set_compact(size.width < 500.0);
    window.set_narrow_typography(size.width < 680.0);
    window.set_available_width(size.width);
    window.set_available_height(size.height);
}

fn layout_geometry(window: &ViewerWindow) -> Option<ViewerGeometry> {
    let scale = geometry_properties(window);
    i_slint_core::window::WindowInner::from_pub(window.window()).ensure_tree_instantiated();
    let width = window.get_content_width();
    let height = window.get_content_height();
    if !scale.is_finite()
        || scale <= 0.0
        || !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
    {
        return None;
    }
    Some(ViewerGeometry {
        width: physical_extent(width, scale),
        height: physical_extent(height, scale),
        scale,
    })
}

fn apply_mode(open: &OpenWindow, mode: u16, image_mode: bool, reset_policy: bool) {
    let window = &open.window;
    if image_mode != window.get_image_mode() {
        window.set_search_visible(false);
        window.invoke_focus_content();
    }
    window.set_image_mode(image_mode);
    let web_mode = mode == VIEWER_MODE_HTML;
    let web_changed = web_mode != window.get_web_mode();
    if web_changed || reset_policy {
        window.set_web_policy_change_allowed(false);
        web_input::present_policy(open, Default::default());
    }
    if web_changed {
        window.invoke_focus_content();
    }
    window.set_web_mode(web_mode);
    if web_changed {
        // HTML shows whole percentages, images and documents a decimal.
        present_zoom_text(open);
    }
    window.set_whole_words_available(!image_mode && !web_mode && mode != 3);
    window.set_source_mode(mode == 2 && !image_mode);
    window.set_markdown_mode(mode == 4 && !image_mode);
    window.set_font_available(mode != 3 && mode != VIEWER_MODE_VIDEO && !image_mode && !web_mode);
    preferences::present(open);
}

fn select_layout(open: &OpenWindow, token: u64, mode: u16, generation: u64) {
    if open.closed.get() {
        return;
    }
    let mut layout = open.layout.borrow_mut();
    if token == 0
        || token <= layout.token
        || generation < layout.generation_floor
        || generation < open.frame_generation.get()
    {
        return;
    }
    layout.token = token;
    layout.mode = mode;
    layout.generation_floor = generation;
    layout.pending_ack = true;
    layout.awaiting_frame = true;
    drop(layout);
    if mode == VIEWER_MODE_VIDEO {
        open.media_controls.begin(MediaSessionId(generation));
    } else {
        open.media_controls.retire_active();
    }
    raster_motion::retire_raw(open);
    raster_rebase::cancel_context(open);
    raster_motion::cancel(open);
    open.retained_raster.borrow_mut().camera.suspend();
    open.raster_redraw.stop();
    image_motion::stop(open, true);
    open.image_zoom.borrow_mut().clear();
    open.document_layout.borrow_mut().take();
    open.image_redraw.stop();
    open.text_position.borrow_mut().cancel();
    open.window
        .set_position_context(format!("layout:{token}:{generation}").into());
    apply_mode(open, mode, mode == VIEWER_MODE_IMAGE, true);
}

/// Returns true while this pump is owned by a layout acknowledgement, including
/// a refused enqueue. A matching Resize must not overtake or repeat that input.
fn flush_layout_ack(open: &OpenWindow) -> bool {
    if open.closed.get() {
        return false;
    }
    let token = {
        let layout = open.layout.borrow();
        if !layout.pending_ack {
            return false;
        }
        layout.token
    };
    let Some(geometry) = layout_geometry(&open.window) else {
        pixel_delivery::trace_phase(open, 5); // Canvas not settled yet.
        return true;
    };
    pixel_delivery::trace_phase(open, 6); // Layout acknowledged.
    let sender = open.input.borrow().clone();
    if sender(ViewerInput::LayoutReady { token, geometry }) && !open.closed.get() {
        let mut layout = open.layout.borrow_mut();
        if layout.token == token && layout.pending_ack {
            layout.pending_ack = false;
            open.last_geometry
                .set((geometry.width, geometry.height, geometry.scale.to_bits()));
        }
    }
    true
}

fn pump_geometry(open: &OpenWindow) {
    if open.closed.get() || flush_layout_ack(open) {
        return;
    }
    let window = &open.window;
    let geometry = window_geometry(window);
    let key = (geometry.width, geometry.height, geometry.scale.to_bits());
    let sender = open.input.borrow().clone();
    if key != open.last_geometry.get() && sender(ViewerInput::Resize(geometry)) {
        raster_rebase::cancel_context(open);
        raster_motion::cancel(open);
        open.retained_raster.borrow_mut().camera.suspend();
        if window.get_image_mode() {
            open.image_zoom.borrow_mut().clear();
            open.text_position.borrow_mut().cancel();
        } else if open.layout.borrow().mode == VIEWER_MODE_VIDEO {
            // Video pixels scale like images; resizing preserves the media session generation.
            open.text_position.borrow_mut().cancel();
        } else {
            open.text_position.borrow_mut().changing_content();
        }
        window.set_position_context(format!("resize:{}:{}:{}", key.0, key.1, key.2).into());
        open.last_geometry.set(key);
    }
}

fn accept_preference(open: &OpenWindow, change: ViewerPreferenceChange) -> bool {
    match open.session.change_preferences(&change) {
        Ok(changed) => {
            if changed {
                raster_motion::cancel(open);
                if !matches!(
                    change,
                    ViewerPreferenceChange::CaseSensitive(_)
                        | ViewerPreferenceChange::ImageZoom(_)
                        | ViewerPreferenceChange::DocumentZoom(_)
                        | ViewerPreferenceChange::DocumentLayout(_)
                ) {
                    open.text_position.borrow_mut().cancel();
                    raster_rebase::cancel_context(open);
                    open.retained_raster.borrow_mut().camera.suspend();
                }
                let listener = open.preferences_listener.borrow().clone();
                listener(change);
            }
            true
        }
        Err(message) => {
            open.window
                .set_status(midnight_core::visible_name(&message).as_ref().into());
            false
        }
    }
}

fn image_preference(open: &OpenWindow, input: &ViewerImageInput) -> Option<ViewerPreferenceChange> {
    let info = open.image_info.borrow().clone()?;
    let zoom = match input {
        ViewerImageInput::ViewZoom { zoom, .. } => *zoom,
        ViewerImageInput::Fit => ViewerZoomPreference::Fit,
        ViewerImageInput::ActualPixels => ViewerZoomPreference::ActualPixels,
        ViewerImageInput::Zoom { factor, .. } => {
            let scale = open.image_zoom.borrow().scale(
                open.frame_generation.get(),
                &info,
                image_viewport(open),
            );
            ViewerZoomPreference::from_scale((scale * factor).clamp(1.0 / 32768.0, 64.0)).ok()?
        }
        ViewerImageInput::Drag { .. } | ViewerImageInput::PanTo { .. } => return None,
    };
    Some(if info.page > 0 {
        ViewerPreferenceChange::DocumentZoom(zoom)
    } else {
        ViewerPreferenceChange::ImageZoom(zoom)
    })
}

fn image_viewport(open: &OpenWindow) -> [f32; 2] {
    let scale = open.window.window().scale_factor();
    [
        open.window.get_content_width() * scale,
        open.window.get_content_height() * scale,
    ]
}

fn change_document_layout(open: &OpenWindow, layout: DocumentLayout) {
    if open.closed.get()
        || open.layout.borrow().awaiting_frame
        || !open.text_position.borrow().context_available()
    {
        return;
    }
    let Some(current) = open
        .image_info
        .borrow()
        .as_ref()
        .and_then(|info| info.document_layout)
    else {
        return;
    };
    let pending = *open.document_layout.borrow();
    if pending.is_none() && current == layout {
        return;
    }
    if !pending.is_some_and(|pending| pending.layout == layout) {
        *open.document_layout.borrow_mut() = Some(DocumentLayoutIntent {
            token: open.layout.borrow().token,
            layout,
            requested_frame: open.frame.get(),
            submitted_frame: None,
        });
    }
    flush_document_layout(open);
    // The layout chosen last is saved at once, like every viewer preference: the next
    // document, also after a restart, opens in it.
    accept_preference(open, ViewerPreferenceChange::DocumentLayout(layout));
}

fn flush_document_layout(open: &OpenWindow) {
    if open.closed.get()
        || open.layout.borrow().awaiting_frame
        || !open.text_position.borrow().context_available()
    {
        return;
    }
    let Some(mut pending) = *open.document_layout.borrow() else {
        return;
    };
    if pending.token != open.layout.borrow().token
        || open
            .image_info
            .borrow()
            .as_ref()
            .and_then(|info| info.document_layout)
            .is_none()
    {
        open.document_layout.borrow_mut().take();
        return;
    }
    let frame = open.frame.get();
    if pending.submitted_frame == Some(frame) {
        return;
    }
    if open.enqueue(ViewerInput::DocumentLayout {
        frame,
        layout: pending.layout,
    }) {
        let mut slot = open.document_layout.borrow_mut();
        if *slot == Some(pending) {
            pending.submitted_frame = Some(frame);
            *slot = Some(pending);
        }
        open.image_zoom.borrow_mut().clear();
    }
}

fn present_document_layout(open: &OpenWindow, frame: &ViewerFrame) {
    let layout = frame.image.as_ref().and_then(|image| image.document_layout);
    open.window.set_document_layout(match layout {
        None => -1,
        Some(DocumentLayout::Paged) => 0,
        Some(DocumentLayout::Continuous) => 1,
    });
    let mut slot = open.document_layout.borrow_mut();
    // LayoutSelected retires source/route authority. Frame generations may
    // advance within the same document, so they are not pending-intent identity.
    if slot.is_some_and(|pending| {
        layout.is_none()
            || pending.token != open.layout.borrow().token
            || (layout == Some(pending.layout) && frame.revision > pending.requested_frame)
    }) {
        slot.take();
    }
}

fn send_input(open: &OpenWindow, input: ViewerInput) -> bool {
    let preference = match &input {
        ViewerInput::Image { input, .. } => image_preference(open, input),
        _ => None,
    };
    let input = if let ViewerInput::Image {
        frame,
        input: gesture,
    } = &input
        && matches!(
            gesture,
            ViewerImageInput::Fit | ViewerImageInput::ActualPixels | ViewerImageInput::Zoom { .. }
        ) {
        if !open.text_position.borrow().context_available() {
            return false;
        }
        let Some(info) = open.image_info.borrow().clone() else {
            return false;
        };
        let zoom = match preference.as_ref() {
            Some(
                ViewerPreferenceChange::ImageZoom(zoom)
                | ViewerPreferenceChange::DocumentZoom(zoom),
            ) => *zoom,
            _ => return false,
        };
        let viewport = image_viewport(open);
        if !info.zoom.is_finite()
            || info.zoom <= 0.0
            || viewport
                .iter()
                .any(|value| !value.is_finite() || *value <= 0.0)
        {
            return false;
        }
        if zoom != ViewerZoomPreference::Fit
            && (0..2).any(|axis| {
                (info.visible_source[axis] * info.zoom - f64::from(viewport[axis])).abs() > 1.0
            })
        {
            return false;
        }
        let anchor = match gesture {
            ViewerImageInput::Zoom {
                anchor: Some(anchor),
                ..
            } => *anchor,
            _ => viewport.map(|value| value / 2.0),
        };
        if anchor.iter().any(|value| !value.is_finite()) {
            return false;
        }
        let anchor = std::array::from_fn(|axis| anchor[axis].clamp(0.0, viewport[axis]));
        let origin = if open.window.get_tiled() {
            open.image_camera.borrow().origin
        } else {
            info.origin
        };
        let source_anchor =
            std::array::from_fn(|axis| origin[axis] + f64::from(anchor[axis]) / info.zoom);
        if source_anchor.iter().any(|value| !value.is_finite()) {
            return false;
        }
        ViewerInput::Image {
            frame: *frame,
            input: ViewerImageInput::ViewZoom {
                zoom,
                source_anchor,
                viewport_anchor: anchor,
            },
        }
    } else {
        input
    };
    let is_zoom = matches!(
        input,
        ViewerInput::Image {
            input: ViewerImageInput::ViewZoom { .. },
            ..
        }
    );
    let zoom_anchor = match &input {
        ViewerInput::Image {
            input: ViewerImageInput::ViewZoom {
                viewport_anchor, ..
            },
            ..
        } => Some(*viewport_anchor),
        _ => None,
    };
    let accepted = open.enqueue(input);
    if accepted && is_zoom {
        image_motion::stop(open, false);
        open.image_redraw.stop();
    }
    if accepted && let Some(preference) = preference {
        if let Some(info) = open.image_info.borrow().as_ref()
            && let ViewerPreferenceChange::ImageZoom(zoom)
            | ViewerPreferenceChange::DocumentZoom(zoom) = preference
        {
            open.image_zoom.borrow_mut().accepted(
                open.frame_generation.get(),
                info,
                image_viewport(open),
                zoom,
            );
            // Retained tiles take the new zoom at once, scaled, until the new ones arrive.
            let scale = open.image_zoom.borrow().scale(
                open.frame_generation.get(),
                info,
                image_viewport(open),
            );
            if let Some(anchor) = zoom_anchor {
                image_motion::preview_zoom(open, scale, anchor);
            }
        }
        accept_preference(open, preference);
    }
    accepted
}

fn present_output(open: &OpenWindow, service: &Service, copy: &dyn Fn(String)) {
    pixel_delivery::receive(open, service, copy);
}

#[cfg(test)]
fn present_outputs(
    open: &OpenWindow,
    service: &Service,
    copy: &dyn Fn(String),
    outputs: Vec<ViewerOutput>,
) {
    apply_output_controls(open, &outputs);
    present_controlled_outputs(open, service, copy, outputs);
}

fn apply_output_controls(open: &OpenWindow, outputs: &[ViewerOutput]) {
    // A newly selected route fences every frame in this batch, including an old
    // frame prepared before its layout control reached the UI. Settle failed
    // seeks here as well, before the prepared frame's position fence is checked.
    // Closed batches cannot start another opening or acknowledge its canvas.
    if !open.closed.get()
        && !outputs
            .iter()
            .any(|output| matches!(output, ViewerOutput::Closed))
    {
        open.palette.observe(outputs);
        for output in outputs {
            match output {
                ViewerOutput::LayoutSelected {
                    token,
                    mode,
                    content_generation,
                } => select_layout(open, *token, *mode, *content_generation),
                ViewerOutput::MediaRetired { session } => {
                    if open.media_controls.retire(*session) {
                        // A failed replacement may never announce a layout.
                        // Hide the retired actor's picture and accessibility
                        // content before a prepared old frame can be delivered.
                        open.window.set_surface(slint::Image::default());
                        open.window.set_accessible_text(Default::default());
                    }
                }
                ViewerOutput::VerticalPositionUnavailable {
                    generation,
                    sequence,
                } => {
                    // Retained raster motion can advance the displayed camera
                    // independently of the last worker frame.
                    let displayed = open.window.get_displayed_position();
                    let settled = open.text_position.borrow_mut().vertical_unavailable(
                        *generation,
                        *sequence,
                        f64::from(displayed),
                    );
                    if settled {
                        let pending = open.text_position.borrow().has_pending();
                        open.window.set_position(displayed);
                        open.window.set_position_pending(pending);
                    }
                }
                _ => {}
            }
        }
    }
}

fn accepts_frame(open: &OpenWindow, frame: &ViewerFrame) -> bool {
    !open.closed.get()
        && frame.revision > open.frame.get()
        && frame.generation >= open.frame_generation.get()
        && open.layout.borrow().accepts_frame(frame)
        && (frame.mode != VIEWER_MODE_VIDEO
            || open
                .media_controls
                .accepts_frame(MediaSessionId(frame.generation), frame.media_control))
        && open.palette.allows(frame)
        && raster_rebase::allows(open, frame.raster_rebase)
        && open.text_position.borrow().accepts_frame(
            frame.generation,
            frame.position_sequence,
            [frame.position, frame.horizontal_position],
        )
}

/// Controls have already been applied once, including before pixel-error handling.
fn present_controlled_outputs(
    open: &OpenWindow,
    service: &Service,
    copy: &dyn Fn(String),
    outputs: Vec<ViewerOutput>,
) {
    let window = &open.window;
    for output in outputs {
        if open.closed.get() {
            service.retire(output);
            continue;
        }
        // Copied text moves on to the clipboard service: a whole file's is not copied
        // again on this thread. A whole-file copy has ended once its text is here, also
        // when the `Copying(false)` the worker puts after it comes in a later batch: an
        // Escape in between closes the window instead of stopping a finished copy. No
        // other copied text arrives while a whole-file copy runs.
        let output = match output {
            ViewerOutput::CopyText(text) => {
                open.copying.set(false);
                copy(text);
                continue;
            }
            output => output,
        };
        match &output {
            ViewerOutput::LayoutSelected { .. }
            | ViewerOutput::PaletteApplied { .. }
            | ViewerOutput::MediaRetired { .. }
            | ViewerOutput::VerticalPositionUnavailable { .. } => {}
            ViewerOutput::MediaSnapshot(snapshot) => {
                open.media_controls.apply(snapshot.clone());
            }
            ViewerOutput::Frame(frame) => {
                if !accepts_frame(open, frame) {
                    service.retire(output);
                    continue;
                }
                if !open.text_position.borrow_mut().frame(
                    frame.generation,
                    frame.position_sequence,
                    [frame.position, frame.horizontal_position],
                ) {
                    service.retire(output);
                    continue;
                }
                if frame.raster.is_some() {
                    if !raster_presentation::receive(open, frame) {
                        service.retire(output);
                        continue;
                    }
                } else {
                    if frame.image.is_none()
                        && (frame.generation != open.frame_generation.get()
                            || open.raster_size.get() != (frame.width, frame.height)
                            || window.get_image_mode())
                    {
                        let viewport = raster_presentation::logical_viewport(
                            open,
                            [frame.width, frame.height],
                        );
                        window.set_raster_viewport_width(viewport[0]);
                        window.set_raster_viewport_height(viewport[1]);
                    }
                    if window.get_retained_raster() {
                        raster_presentation::clear(open);
                    }
                }
                if let (Some(info), Some(tiles)) = (&frame.image, &frame.tiles) {
                    let incoming = open.image_camera.borrow().incoming(info);
                    let Some((displayed, replace)) = incoming else {
                        service.retire(output);
                        continue;
                    };
                    pixel_delivery::trace_frame(open, 40, frame);
                    let model = open
                        .image_textures
                        .borrow_mut()
                        .receive(tiles, info, displayed, replace);
                    pixel_delivery::trace_frame(open, 41, frame);
                    let Ok(model) = model else {
                        if let Err(message) = model {
                            window
                                .set_status(midnight_core::visible_name(&message).as_ref().into());
                        }
                        service.retire(output);
                        continue;
                    };
                    open.image_camera.borrow_mut().receive(
                        info,
                        window.window().scale_factor(),
                        open.image_textures.borrow().grid(),
                    );
                    window.set_image_tiles(model);
                    image_motion::apply_preview(open, open.image_textures.borrow().preview());
                    window.set_tiled(true);
                    window.set_tile_upload_count(
                        open.image_textures.borrow().uploads.min(i32::MAX as u64) as i32,
                    );
                    window.set_surface(slint::Image::default());
                } else {
                    window.set_tiled(false);
                    window.set_image_tiles(Default::default());
                    image_motion::stop(open, true);
                    open.image_textures.borrow_mut().clear();
                    image_motion::apply_preview(open, open.image_textures.borrow().preview());
                }
                open.image_zoom
                    .borrow_mut()
                    .receive(frame.generation, frame.image.as_ref());
                *open.image_info.borrow_mut() = frame.image.clone();
                if *open.modes.borrow() != frame.modes {
                    *open.modes.borrow_mut() = frame.modes.clone();
                    window.set_modes(slint::ModelRc::new(slint::VecModel::from(
                        frame
                            .modes
                            .iter()
                            .map(|mode| mode_label(*mode).into())
                            .collect::<Vec<slint::SharedString>>(),
                    )));
                }
                let mode_index = frame
                    .modes
                    .iter()
                    .position(|mode| *mode == frame.mode)
                    .unwrap_or(0) as i32;
                open.mode_index.set(mode_index);
                window.set_mode_index(mode_index);
                open.frame.set(frame.revision);
                open.frame_generation.set(frame.generation);
                let image_mode = frame.image.is_some();
                apply_mode(open, frame.mode, image_mode, false);
                photo_panel::show(open, frame.image.as_ref());
                if let Some(info) = &frame.image {
                    // A frame retains its physical viewport while native DPI or
                    // mode-dependent chrome settles. Stretching it to today's
                    // canvas would silently change its declared image zoom.
                    window.set_image_pixel_scale(1.0 / window.window().scale_factor());
                    window.set_image_native_pixels(info.page == 0 && info.raster_scale == 1.0);
                    window.set_image_viewport_width((info.visible_source[0] * info.zoom) as f32);
                    window.set_image_viewport_height((info.visible_source[1] * info.zoom) as f32);
                }
                let web_mode = frame.mode == VIEWER_MODE_HTML;
                window.set_document_page(frame.image.as_ref().map_or(0, |image| image.page as i32));
                window.set_document_pages(
                    frame
                        .image
                        .as_ref()
                        .map_or(0, |image| image.page_count as i32),
                );
                if !web_mode {
                    show_zoom(
                        open,
                        frame
                            .image
                            .as_ref()
                            .map_or(100.0, |image| (image.zoom * 100.0) as f32),
                    );
                }
                window.set_wrap_enabled(frame.wrap_enabled);
                window.set_wrap_available(frame.wrap_available);
                let [width, height] = frame
                    .raster
                    .as_ref()
                    .map_or([frame.width, frame.height], |info| info.viewport);
                open.raster_size.set((width, height));
                if frame.tiles.is_none() && frame.raster.is_none() {
                    match pixel_delivery::pixels(open, frame) {
                        Ok(pixels) => {
                            window.set_surface(slint::Image::from_rgba8_premultiplied(pixels.body))
                        }
                        Err(error) => {
                            window.set_status(midnight_core::visible_name(&error).as_ref().into());
                            service.retire(output);
                            continue;
                        }
                    }
                }
                {
                    let mut layout = open.layout.borrow_mut();
                    layout.generation_floor = layout.generation_floor.max(frame.generation);
                    layout.awaiting_frame = false;
                }
                present_document_layout(open, frame);
                window.set_accessible_text(frame.accessible_text.as_ref().into());
                window.set_position(frame.position as f32);
                window.set_displayed_position(frame.position as f32);
                window.set_vertical_extent(frame.vertical_extent as f32);
                window.set_horizontal_position(frame.horizontal_position as f32);
                window.set_horizontal_extent(frame.horizontal_extent as f32);
                // A file name cannot reorder the window title: explicit bidirectional
                // controls show as escapes, as in the Basic viewer's text.
                window.set_caption(midnight_core::visible_name(&frame.caption).as_ref().into());
                window.set_status(midnight_core::visible_name(&frame.status).as_ref().into());
                if image_mode {
                    if let Some(info) = &frame.image {
                        window.set_position_context(
                            image_camera::position_context(
                                frame.generation,
                                info,
                                [frame.width, frame.height],
                            )
                            .into(),
                        );
                    }
                    if frame.tiles.is_some() {
                        image_motion::present(open);
                    } else {
                        window.set_position_pending(false);
                    }
                } else {
                    window.set_position_context(format!("text:{}", frame.generation).into());
                    present_position(open);
                    if frame.raster.is_some() {
                        raster_presentation::present(open);
                    }
                }
                raster_motion::receive(open, frame);
                raster_rebase::presented(open, frame);
                raster_motion::resume_raw(open);
                let opening_report = pixel_delivery::trace_published(open, frame);
                window.invoke_frame_presented();
                if let Some(report) = opening_report {
                    service.retire(report);
                }
            }
            ViewerOutput::RasterRebase {
                surface,
                transition,
            } => {
                if !open.layout.borrow().awaiting_frame {
                    raster_rebase::receive(open, *surface, *transition);
                }
            }
            ViewerOutput::RasterUnavailable { surface, message } => {
                if !open.layout.borrow().awaiting_frame
                    && (raster_rebase::unavailable(open, *surface)
                        || open
                            .retained_raster
                            .borrow()
                            .camera
                            .info()
                            .is_some_and(|info| info.surface == *surface))
                {
                    // Keep the displayed pixels and settle at the actual camera.
                    // The failed frontier must not replay indefinitely.
                    raster_motion::retire_raw(open);
                    raster_motion::cancel(open);
                    window.set_status(midnight_core::visible_name(message).as_ref().into());
                }
            }
            ViewerOutput::Status(message) => {
                window.set_status(midnight_core::visible_name(message).as_ref().into())
            }
            ViewerOutput::SandboxNotice(notice) => sandbox_notice::present(open, notice.as_ref()),
            ViewerOutput::LinkHover(status) => links::answered(open, status.as_deref()),
            ViewerOutput::LinkFocus { count, focused } => links::focus(open, *count, *focused),
            ViewerOutput::LinkHistory { back, forward } => {
                links::history_state(open, *back, *forward)
            }
            ViewerOutput::WebCursor(cursor) => web_cursor::received(open, *cursor),
            ViewerOutput::LinkRequest(request) => links::request(open, request.clone()),
            ViewerOutput::Save(file) => host_requests::save(open, file.clone()),
            ViewerOutput::CopyImage(pixels) => host_requests::copy_image(open, pixels.clone()),
            ViewerOutput::Viewing { path, others } => source_mark::viewing(open, path, *others),
            ViewerOutput::ImageUnavailable {
                generation,
                surface,
                message,
            } => {
                if *generation >= open.frame_generation.get()
                    && *generation >= open.layout.borrow().generation_floor
                    && (surface.0 == 0
                        || open
                            .image_info
                            .borrow()
                            .as_ref()
                            .is_some_and(|info| info.surface == *surface))
                {
                    open.frame_generation.set(*generation);
                    open.text_position.borrow_mut().changing_content();
                    open.image_zoom.borrow_mut().clear();
                    open.document_layout.borrow_mut().take();
                    image_motion::stop(open, true);
                    open.image_redraw.stop();
                    raster_motion::retire_raw(open);
                    raster_motion::cancel(open);
                    window.set_status(midnight_core::visible_name(message).as_ref().into());
                }
            }
            ViewerOutput::CopyText(_) => {}
            ViewerOutput::Copying(running) => open.copying.set(*running),
            ViewerOutput::WebShortcut(shortcut) => web_input::received(open, *shortcut),
            ViewerOutput::WebState {
                generation,
                policy,
                policy_change_allowed,
                zoom,
                loading,
            } => {
                if *generation >= open.frame_generation.get()
                    && *generation >= open.layout.borrow().generation_floor
                    && !open.layout.borrow().awaiting_frame
                    && open.text_position.borrow().context_available()
                {
                    window.set_web_policy_change_allowed(*policy_change_allowed);
                    window.set_web_loading(*loading);
                    web_input::present_policy(open, *policy);
                    show_zoom(open, (zoom * 100.0) as f32);
                }
            }
            ViewerOutput::Closed => close(open),
        }
        service.retire(output);
    }
    if !open.closed.get() {
        flush_layout_ack(open);
        flush_document_layout(open);
        // A control-only delivery can overtake preparation of the first frame.
        // Do not report successful opening before any pixels were admitted.
        open.acknowledge_opening(open.session.mailbox.take_open_result());
    }
}

fn present_position(open: &OpenWindow) {
    let state = open.text_position.borrow();
    let [vertical, horizontal] = state.positions();
    open.window.set_position_pending(state.has_pending());
    open.window.set_position(vertical as f32);
    open.window.set_horizontal_position(horizontal as f32);
}

fn flush_position(open: &OpenWindow) {
    open.text_position.borrow_mut().flush(|target| {
        open.enqueue(ViewerInput::Position {
            generation: target.generation,
            sequence: target.sequence,
            horizontal: target.horizontal,
            position: target.position,
        })
    });
}

fn observe_native_content(
    open: &OpenWindow,
    event: &slint::winit_030::winit::event::WindowEvent,
    shortcuts: bool,
    ancillary: &mut midnight_ui_input::NativeScroll,
) -> bool {
    if media_controls::is_active(&open.window) {
        ancillary.cancel();
        image_motion::bookkeeping(open, event);
        return false;
    }
    // Every native transition must update auxiliary press/gesture bookkeeping,
    // including a release that the browser or retained image consumes below. It
    // runs first: the ancillary observer delivers touchpad reports to the content
    // itself, and a new gesture must cancel older motion before its first report.
    image_motion::bookkeeping(open, event);
    ancillary.set_wheel_setting(image_motion::wheel_setting(open));
    ancillary.set_reduce_motion(image_motion::reduce_motion(open));
    let ancillary_consumed = ancillary.observe(open.window.window(), event, None);
    // Touchpad lines (X11) reach the content's pixel path without wheel easing.
    let touchpad = ancillary.source() == midnight_ui_input::WheelSource::Touchpad;
    if web_input::observe_native(open, event, shortcuts, touchpad) {
        ancillary.cancel_wheel();
        return true;
    }
    if image_motion::route(open, event, touchpad) {
        ancillary.cancel();
        return true;
    }
    ancillary_consumed
}

/// Touchpad momentum continues only on the viewed content: a browser surface gets it
/// natively and every other mode through the content's scroll handler, like the
/// finger motion before it. Toolbar controls and popups get none.
fn bind_kinetic(open: &Rc<OpenWindow>, scroll: &mut midnight_ui_input::NativeScroll) {
    let weak = Rc::downgrade(open);
    scroll.set_kinetic_sink(Box::new(move |event| {
        weak.upgrade().is_some_and(|open| {
            open.window.get_web_mode() && web_input::observe_native(&open, event, true, true)
        })
    }));
    let contains = Rc::downgrade(open);
    let position = Rc::downgrade(open);
    scroll.set_kinetic_surface(midnight_ui_input::KineticSurface {
        contains: Box::new(move |point| {
            contains.upgrade().is_some_and(|open| {
                let window = &open.window;
                let (left, top) = (window.get_content_left(), window.get_content_top());
                point.x >= left
                    && point.y >= top
                    && point.x < left + window.get_content_width()
                    && point.y < top + window.get_content_height()
                    && !media_controls::is_active(window)
                    && !midnight_ui_input::popup_open(window.window())
            })
        }),
        position: Box::new(move || {
            position.upgrade().map_or([None; 2], |open| {
                if open.window.get_web_mode() {
                    web_input::content_position(&open)
                } else {
                    midnight_ui_input::momentum_position(
                        open.window.get_horizontal_position(),
                        open.window.get_position(),
                    )
                }
            })
        }),
    });
}

fn bind(open: &Rc<OpenWindow>) {
    bind_image(open);
    web_input::bind(open);
    sandbox_notice::bind(open);
    photo_panel::bind(open);
    links::bind(open);
    preferences::bind(open);
    let weak = Rc::downgrade(open);
    open.window.on_change_wrap(move |wrap| {
        if let Some(open) = weak.upgrade() {
            accept_preference(&open, ViewerPreferenceChange::Wrap(wrap));
        }
    });
    let weak = Rc::downgrade(open);
    open.window.on_change_case_sensitive(move |value| {
        if let Some(open) = weak.upgrade() {
            open.case_override.set(None);
            accept_preference(&open, ViewerPreferenceChange::CaseSensitive(value));
        }
    });
    let weak = Rc::downgrade(open);
    open.window.on_change_mode(move |index| {
        let Some(open) = weak.upgrade() else {
            return;
        };
        // Present accepted choices explicitly; a refused request restores the mode in force.
        let current = open.mode_index.get();
        if index == current {
            return;
        }
        let mode = usize::try_from(index)
            .ok()
            .and_then(|index| open.modes.borrow().get(index).copied());
        if let Some(mode) = mode
            && open.enqueue(ViewerInput::Mode(mode))
        {
            open.mode_index.set(index);
            open.window.set_mode_index(index);
            open.text_position.borrow_mut().changing_content();
            open.window
                .set_position_context(format!("mode:{index}").into());
        } else {
            open.window.set_mode_index(current);
        }
    });
    let native = Rc::new(RefCell::new(midnight_ui_input::ShortcutState::default()));
    let weak = Rc::downgrade(open);
    let native_state = native.clone();
    let mut scroll = midnight_ui_input::NativeScroll::new(&open.window);
    bind_kinetic(open, &mut scroll);
    let scroll = Rc::new(RefCell::new(scroll));
    let ancillary = scroll.clone();
    // Native keys make native shortcuts authoritative over Slint's logical keys, so only a
    // window that winit backs takes them: the acceptance seams' wheel and focus events
    // leave a software window's Slint keys alone. Checked with the first event.
    let winit_backed = Cell::new(None);
    // Winit's events reach this observer; the acceptance seams hand it the same events on
    // Slint's software platform, where winit does not run (`acceptance_seams`).
    let observe = move |event: &slint::winit_030::winit::event::WindowEvent| {
        let Some(open) = weak.upgrade() else {
            return EventResult::Propagate;
        };
        // A resize, a DPI change or input can give the tick work: check on the next one.
        if !matches!(
            event,
            slint::winit_030::winit::event::WindowEvent::RedrawRequested
        ) {
            tick::wake(&open);
        }
        let mut ancillary_scroll = ancillary.borrow_mut();
        if let slint::winit_030::winit::event::WindowEvent::Focused(active) = event {
            appearance::activation_changed(&open, *active);
            open.media_controls.activation_changed(*active);
            if *active {
                source_mark::refresh(&open);
            }
        }
        if midnight_ui_input::native_escape_pressed(event) {
            fullscreen::escape(&open);
            ancillary_scroll.cancel();
            return EventResult::PreventDefault;
        }
        let winit = winit_backed.get().unwrap_or_else(|| {
            let backed = open.window.window().has_winit_window();
            winit_backed.set(Some(backed));
            backed
        });
        let consumed = winit
            && native_state.borrow_mut().handle(event, |chord| {
                let action =
                    source_mark::resolve_key(&open, &chord, !open.window.get_content_focused());
                action.is_some_and(|action| dispatch_keyboard_shortcut(&open, &action))
            });
        if consumed {
            ancillary_scroll.cancel();
            return EventResult::PreventDefault;
        }
        if observe_native_content(
            &open,
            event,
            !native_state.borrow().alt_gr(),
            &mut ancillary_scroll,
        ) {
            EventResult::PreventDefault
        } else {
            EventResult::Propagate
        }
    };
    let observer: NativeObserver = Rc::new(RefCell::new(observe));
    #[cfg(feature = "acceptance-seams")]
    acceptance_seams::install(open, observer.clone(), scroll);
    open.window.window().on_winit_window_event(move |_, event| {
        note_user_input_event(event);
        // Winit delivers one event at a time: a nested one would find the observer busy.
        observer
            .try_borrow_mut()
            .map_or(EventResult::Propagate, |mut observe| (*observe)(event))
    });
    let weak = Rc::downgrade(open);
    open.window.on_input_key(move |event, search| {
        let Some(open) = weak.upgrade() else {
            return false;
        };
        if midnight_ui_input::escape_pressed(&event) {
            fullscreen::escape(&open);
            return true;
        }
        let Some(chord) = native.borrow().logical_chord(&event) else {
            return false;
        };
        let action = source_mark::resolve_key(&open, &chord, search);
        action.is_some_and(|action| dispatch_keyboard_shortcut(&open, &action))
    });
    bind_pointer(open);
    find::bind(open);
    let weak = Rc::downgrade(open);
    open.window.window().on_close_requested(move || {
        if let Some(open) = weak.upgrade() {
            close(&open);
        }
        slint::CloseRequestResponse::HideWindow
    });
}

fn dispatch_keyboard_shortcut(open: &OpenWindow, action: &str) -> bool {
    if open.window.get_web_mode() && matches!(action, "viewer.next-file" | "viewer.previous-file") {
        // Only Chromium-arbitrated physical keys may cycle files from browser content.
        // Other custom chords stay page input until generic live-focus arbitration exists.
        return false;
    }
    dispatch_key(open, action)
}

fn dispatch_key(open: &OpenWindow, action: &str) -> bool {
    if let Some(handled) = open.media_controls.shortcut(action) {
        return handled;
    }
    if raster_rebase::waiting(open) && matches!(action, "viewer.copy" | "viewer.select-page") {
        return true;
    }
    if open.window.get_web_mode()
        && let Some(result) = web_input::navigate(open, action)
    {
        return result;
    }
    if let Some(result) = links::shortcut(open, action) {
        return result;
    }
    if let Some(result) = source_mark::shortcut(open, action) {
        return result;
    }
    let input = match action {
        // Escape first stops a whole-file Copy in progress; the next one closes.
        "viewer.close" => {
            if !fullscreen::cancel_copy(open) {
                close(open);
            }
            return true;
        }
        "viewer.find" => {
            if open.window.get_image_mode() {
                return false;
            }
            focus_search(open);
            return true;
        }
        "viewer.fullscreen" => return fullscreen::toggle(open),
        "viewer.paste" => return host_requests::paste(open),
        "viewer.save-as" => ViewerInput::SaveAs,
        "viewer.next-file" => ViewerInput::NextFile,
        "viewer.previous-file" => ViewerInput::PreviousFile,
        "viewer.next-selected" | "viewer.previous-selected" => {
            let backwards = action == "viewer.previous-selected";
            let Some(input) = source_mark::selected_file(open, backwards) else {
                return false;
            };
            input
        }
        "viewer.document-previous" | "viewer.document-next" => {
            if open.window.get_document_page() == 0 {
                return false;
            }
            if action == "viewer.document-next"
                && open.window.get_document_page() >= open.window.get_document_pages()
                || action == "viewer.document-previous" && open.window.get_document_page() <= 1
            {
                return false;
            }
            ViewerInput::DocumentPage {
                frame: open.frame.get(),
                delta: if action == "viewer.document-next" {
                    1
                } else {
                    -1
                },
            }
        }
        "viewer.wrap" => {
            if !open.window.get_wrap_available() {
                return false;
            }
            accept_preference(
                open,
                ViewerPreferenceChange::Wrap(!open.window.get_wrap_enabled()),
            );
            return true;
        }
        "viewer.zoom-to" => return begin_zoom_edit(open),
        "viewer.zoom-in" | "viewer.zoom-out" | "viewer.fit" | "viewer.actual-pixels" => {
            if open.window.get_web_mode() {
                let current = f64::from(open.window.get_zoom_percent()) / 100.0;
                let zoom = match action {
                    "viewer.zoom-in" => current * 1.25,
                    "viewer.zoom-out" => current * 0.8,
                    _ => 1.0,
                }
                .clamp(0.1, 10.0);
                if web_input::send(open, viewer_web::CommandKind::Zoom(zoom)) {
                    show_zoom(open, (zoom * 100.0) as f32);
                    return true;
                }
                return false;
            }
            if !open.window.get_image_mode() {
                return false;
            }
            let input = match action {
                "viewer.fit" => ViewerImageInput::Fit,
                "viewer.actual-pixels" => ViewerImageInput::ActualPixels,
                _ => ViewerImageInput::Zoom {
                    factor: if action == "viewer.zoom-in" {
                        1.25
                    } else {
                        0.8
                    },
                    anchor: None,
                },
            };
            ViewerInput::Image {
                frame: open.frame.get(),
                input,
            }
        }
        "viewer.copy" => raster_presentation::command(open, true).unwrap_or(ViewerInput::Copy {
            frame: open.frame.get(),
        }),
        "viewer.select-page" => {
            raster_presentation::command(open, false).unwrap_or(ViewerInput::SelectPage {
                frame: open.frame.get(),
            })
        }
        "viewer.find-next" | "viewer.find-previous" => {
            if open.window.get_image_mode() {
                return false;
            }
            if open.window.get_query().is_empty() {
                focus_search(open);
                return true;
            }
            find::search(open, action == "viewer.find-previous")
        }
        "viewer.first" => ViewerInput::Seek(0.0),
        "viewer.last" => ViewerInput::Seek(1.0),
        action => match scrolling::keyboard(
            action,
            open.window.get_content_height(),
            open.window.window().scale_factor(),
        ) {
            Some(input) => input,
            None => return false,
        },
    };
    if let ViewerInput::Scroll { x, y } = input
        && let Some(handled) = scrolling::route_key(open, action, x, y)
    {
        return handled;
    }
    if let ViewerInput::Seek(position) = input
        && open.window.get_tiled()
    {
        return image_motion::seek_end(open, position);
    }
    let new_file = input.opens_file();
    let changing = new_file || matches!(input, ViewerInput::DocumentPage { .. });
    let navigation = matches!(
        input,
        ViewerInput::Scroll { .. }
            | ViewerInput::Seek(_)
            | ViewerInput::Pan(_)
            | ViewerInput::Search { .. }
    );
    let accepted = send_input(open, input);
    if changing && accepted {
        end_zoom_edit(open);
        open.image_zoom.borrow_mut().clear();
        if new_file {
            image_motion::stop(open, true);
            open.text_position.borrow_mut().changing_content();
        } else {
            image_motion::stop(open, false);
        }
        open.window
            .set_position_context(format!("changing:{}", open.frame.get()).into());
    }
    if navigation && accepted {
        raster_motion::cancel(open);
        open.text_position.borrow_mut().cancel();
    }
    accepted
}

fn focus_search(open: &OpenWindow) {
    if open.window.get_web_mode() {
        web_input::send(open, viewer_web::CommandKind::Focus(false));
    }
    open.window.invoke_focus_search();
}

fn bind_pointer(open: &Rc<OpenWindow>) {
    let weak = Rc::downgrade(open);
    open.window.on_scroll(move |x, y| {
        let Some(open) = weak.upgrade() else {
            return false;
        };
        if media_controls::is_active(&open.window) {
            return false;
        }
        // Logical/pixel input already includes the platform's own momentum.
        raster_motion::cancel_legacy(&open);
        if open.window.get_tiled() {
            image_motion::push(&open, x, y, true);
            return true;
        }
        if !raster_motion::owns_raw(&open)
            && ((open.window.get_retained_raster() && raster_presentation::push(&open, x, y, true))
                || raster_motion::continue_direct(&open, x, y))
        {
            return true;
        }
        let scale = open.window.window().scale_factor();
        let (x, y) = (x * scale, y * scale);
        if !open.window.get_image_mode() && !open.window.get_web_mode() {
            return raster_motion::admit_raw(&open, x, y);
        }
        if open.enqueue(ViewerInput::Scroll { x, y }) {
            open.text_position.borrow_mut().cancel();
        }
        true
    });
    fn position(open: &OpenWindow, horizontal: bool, value: f32) {
        if !raster_motion::owns_raw(open) {
            if raster_presentation::seek(open, horizontal, f64::from(value)) {
                return;
            }
            raster_rebase::cancel_context(open);
            raster_motion::cancel(open);
        }
        if open.window.get_tiled() {
            image_motion::seek(open, usize::from(!horizontal), f64::from(value));
            return;
        }
        if open.window.get_image_mode() {
            let input = if horizontal {
                ViewerInput::Pan(f64::from(value))
            } else {
                ViewerInput::Seek(f64::from(value))
            };
            if open.enqueue(input) {
                if horizontal {
                    open.window.set_horizontal_position(value);
                } else {
                    open.window.set_position(value);
                }
            }
            return;
        }
        open.text_position
            .borrow_mut()
            .request(horizontal, f64::from(value));
        present_position(open);
        flush_position(open);
    }
    let weak = Rc::downgrade(open);
    open.window.on_drag_seek(move |horizontal, value| {
        if let Some(open) = weak.upgrade() {
            position(&open, horizontal, value);
        }
    });
    let weak = Rc::downgrade(open);
    open.window.on_position_drag_began(move |_| {
        if let Some(open) = weak.upgrade()
            && !raster_motion::owns_raw(&open)
        {
            raster_presentation::begin_seek(&open);
        }
    });
    let weak = Rc::downgrade(open);
    open.window.on_position_drag_ended(move |_| {
        if let Some(open) = weak.upgrade()
            && !raster_motion::owns_raw(&open)
        {
            raster_presentation::end_seek(&open);
        }
    });
    let weak = Rc::downgrade(open);
    open.window.on_select_point(move |x, y, extend| {
        if let Some(open) = weak.upgrade() {
            raster_motion::cancel(&open);
            if raster_rebase::waiting(&open) {
                return;
            }
            if let Some(input) = raster_presentation::select(&open, x, y, extend) {
                open.enqueue(input);
                return;
            }
            let (width, height) = open.raster_size.get();
            open.enqueue(ViewerInput::Select {
                frame: open.frame.get(),
                x: x * width as f32 / open.window.get_raster_viewport_width().max(1.0),
                y: y * height as f32 / open.window.get_raster_viewport_height().max(1.0),
                extend,
            });
        }
    });
}

fn bind_image(open: &Rc<OpenWindow>) {
    let weak = Rc::downgrade(open);
    open.window.on_change_document_layout(move |layout| {
        if let Some(open) = weak.upgrade() {
            let layout = match layout {
                0 => DocumentLayout::Paged,
                1 => DocumentLayout::Continuous,
                _ => return,
            };
            change_document_layout(&open, layout);
        }
    });
    let weak = Rc::downgrade(open);
    open.window.on_document_turn(move |delta| {
        if let Some(open) = weak.upgrade() {
            dispatch_key(
                &open,
                if delta > 0 {
                    "viewer.document-next"
                } else {
                    "viewer.document-previous"
                },
            );
        }
    });
    let weak = Rc::downgrade(open);
    open.window.on_image_command(move |command| {
        if let Some(open) = weak.upgrade() {
            let action = match command {
                0 => "viewer.fit",
                1 => "viewer.actual-pixels",
                2 => "viewer.zoom-in",
                3 => "viewer.zoom-out",
                // The image footer's clipboard and file buttons.
                4 => "viewer.copy",
                5 => "viewer.paste",
                6 => "viewer.save-as",
                _ => return,
            };
            dispatch_key(&open, action);
        }
    });
    let weak = Rc::downgrade(open);
    open.window.on_zoom_edit_begin(move || {
        if let Some(open) = weak.upgrade() {
            begin_zoom_edit(&open);
        }
    });
    let weak = Rc::downgrade(open);
    open.window.on_zoom_entered(move |text| {
        if let Some(open) = weak.upgrade() {
            enter_zoom(&open, &text);
        }
    });
    let weak = Rc::downgrade(open);
    open.window.on_zoom_edit_cancelled(move || {
        if let Some(open) = weak.upgrade() {
            end_zoom_edit(&open);
        }
    });
    let weak = Rc::downgrade(open);
    open.window.on_image_zoom(move |delta, x, y| {
        if let Some(open) = weak.upgrade()
            && delta.is_finite()
            && delta != 0.0
        {
            let scale = open.window.window().scale_factor();
            send_input(
                &open,
                ViewerInput::Image {
                    frame: open.frame.get(),
                    input: ViewerImageInput::Zoom {
                        factor: if delta > 0.0 { 1.25 } else { 0.8 },
                        anchor: Some([x * scale, y * scale]),
                    },
                },
            );
        }
    });
    let weak = Rc::downgrade(open);
    open.window.on_image_drag(move |x, y| {
        if let Some(open) = weak.upgrade() {
            if open.window.get_tiled() {
                image_motion::push(&open, -x, -y, true);
                return;
            }
            let scale = open.window.window().scale_factor();
            send_input(
                &open,
                ViewerInput::Image {
                    frame: open.frame.get(),
                    input: ViewerImageInput::Drag {
                        x: x * scale,
                        y: y * scale,
                    },
                },
            );
        }
    });
}

/// Show `percent` as the zoom in force, and its text (`present_zoom_text`).
fn show_zoom(open: &OpenWindow, percent: f32) {
    open.window.set_zoom_percent(percent);
    present_zoom_text(open);
}

/// The zoom in force as the footer and the HTML row show it: the number the zoom field
/// opens with, in the user's number format (`zoom_entry::format`), and a percent sign.
fn present_zoom_text(open: &OpenWindow) {
    let number = zoom_entry::format(
        f64::from(open.window.get_zoom_percent()),
        zoom_decimals(open),
        &zoom_entry::locale(),
    );
    open.window.set_zoom_text(format!("{number}%").into());
}

/// Decimals of a shown or typed zoom: whole percentages for HTML, one decimal for images
/// and documents.
fn zoom_decimals(open: &OpenWindow) -> usize {
    if open.window.get_web_mode() { 0 } else { 1 }
}

/// Show `hint` above the zoom field for four seconds; an empty hint clears it.
fn show_zoom_hint(open: &OpenWindow, hint: String) {
    open.window.set_zoom_hint(hint.as_str().into());
    if hint.is_empty() {
        return;
    }
    let window = open.window.as_weak();
    slint::Timer::single_shot(Duration::from_secs(4), move || {
        if let Some(window) = window.upgrade()
            && window.get_zoom_hint() == hint.as_str()
        {
            window.set_zoom_hint(Default::default());
        }
    });
}

fn close(open: &OpenWindow) {
    raster_motion::retire_raw(open);
    raster_rebase::cancel_context(open);
    raster_motion::cancel(open);
    if !open.closed.replace(true) {
        open.tooltip_observer.borrow_mut().take();
        open.media_controls.retire_active();
        {
            let mut layout = open.layout.borrow_mut();
            layout.pending_ack = false;
            layout.awaiting_frame = true;
        }
        if let Some(preparation) = open.preparation.borrow().as_ref() {
            preparation.stop();
        }
        open.prepared_pixels.borrow_mut().take();
        open.session.close();
        open.timer.stop();
        open.image_zoom.borrow_mut().clear();
        open.document_layout.borrow_mut().take();
        open.image_redraw.stop();
        open.raster_redraw.stop();
        let _ = open.window.hide();
        open.window.set_surface(slint::Image::default());
        open.window.set_image_tiles(Default::default());
        open.image_textures.borrow_mut().clear();
        raster_presentation::clear(open);
        open.window.set_accessible_text("".into());
        open.opened(Err("Viewer closed before displaying content.".into()));
        // The manager would keep the window, its native window, renderer, session and
        // timers until the next viewer opens. Release it once the callback that closed
        // it has returned.
        let windows = open.windows.clone();
        slint::Timer::single_shot(Duration::ZERO, move || release_closed(&windows));
    }
}

/// Drop the closed windows of the manager's list, after its borrow has ended: dropping a
/// window must not find the list borrowed.
fn release_closed(windows: &std::rc::Weak<WindowList>) {
    let Some(windows) = windows.upgrade() else {
        return;
    };
    // A list in use releases them at the next opening or preference restore.
    let closed: Vec<_> = match windows.try_borrow_mut() {
        Ok(mut windows) => windows.extract_if(.., |open| open.closed.get()).collect(),
        Err(_) => return,
    };
    drop(closed);
}

fn mode_label(mode: u16) -> &'static str {
    match mode {
        VIEWER_MODE_VIDEO => "Video",
        1 => "Text",
        2 => "Source",
        3 => "Binary",
        4 => "Markdown",
        VIEWER_MODE_IMAGE => "Image",
        VIEWER_MODE_HTML => "HTML",
        _ => "Unknown",
    }
}

fn color(value: [u8; 4]) -> slint::Color {
    slint::Color::from_argb_u8(value[3], value[0], value[1], value[2])
}
