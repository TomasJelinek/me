//! Native dialog presentation lifetime; backend identities remain in typed adapters.
use crate::{dialog_focus::FocusReturn, dialog_native};
use i_slint_core::window::WindowInner;
use slint::{ComponentHandle, PlatformError, winit_030::WinitWindowAccessor};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

#[cfg(test)]
#[path = "dialog_host_tests.rs"]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct DialogSession(u64);

#[derive(Default)]
pub(crate) struct DialogSessions {
    next: u64,
}
impl DialogSessions {
    pub(crate) fn allocate(&mut self) -> Result<DialogSession, String> {
        self.next = self
            .next
            .checked_add(1)
            .ok_or("Dialog session identities exhausted")?;
        Ok(DialogSession(self.next))
    }
}

/// Every shipped native tool window is `Modeless`; modal flows are embedded
/// popups in the main window (docs/developer/dialog-ergonomics.md).
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum DialogModality {
    Modeless,
    /// Test-only today, retained deliberately: the tested path for a future
    /// native owner-modal window. While shown it holds a lease that disables
    /// the owner natively and through its Slint input gate. Production never
    /// takes a lease, so `dialog_input_blocked` stays false there. Removing
    /// this also removes MainWindow `dialog-input-blocked`, which input
    /// bridges and integration tests still read.
    OwnerModal,
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum CloseDisposition {
    KeepOpen,
    Hide,
}

/// When a new dialog is shown active: it takes the keyboard and comes to the front.
#[derive(Clone)]
pub(crate) enum Activation {
    /// While its owner has the keyboard: a window the user opened from its owner.
    WithOwner,
    /// While any window of the application has the keyboard: a question that a job
    /// asks, wherever the user works in the application. Another application's
    /// foreground is never taken.
    WithApplication,
    /// While this window has the keyboard: a window the user opened from another
    /// window than its owner (the Find Log, opened from its Find window).
    FromOpener(DialogOwner),
}

type WindowAccess = dyn Fn(&mut dyn FnMut(&slint::Window));
type InputGate = Rc<dyn Fn(bool)>;
struct OwnerState {
    access: Box<WindowAccess>,
    leases: Cell<usize>,
    input_gate: RefCell<Option<InputGate>>,
    focus_fallback: RefCell<Option<Rc<dyn Fn()>>>,
    /// The window this one was shown as a dialog of, when it is one.
    #[cfg(any(test, feature = "acceptance-seams"))]
    parent: RefCell<Weak<OwnerState>>,
}
thread_local! {
    static OWNERS: RefCell<Vec<Weak<OwnerState>>> = RefCell::default();
    /// The window the application last asked the platform to activate, as tests and
    /// the acceptance harness (whose software windows have no platform) observe it.
    #[cfg(any(test, feature = "acceptance-seams"))]
    static ACTIVATION_REQUEST: RefCell<Weak<OwnerState>> = RefCell::default();
}

/// Weak component access, shared modal counts, and an optional Slint input gate.
#[derive(Clone)]
pub(crate) struct DialogOwner(Rc<OwnerState>);
impl DialogOwner {
    pub(crate) fn new<C: ComponentHandle + 'static>(component: &C) -> Self {
        if let Some(owner) = find_owner(component.window()) {
            return Self(owner);
        }
        let weak = component.as_weak();
        let state = Rc::new(OwnerState {
            access: Box::new(move |callback| {
                if let Some(component) = weak.upgrade() {
                    callback(component.window());
                }
            }),
            leases: Cell::new(0),
            input_gate: RefCell::new(None),
            focus_fallback: RefCell::new(None),
            #[cfg(any(test, feature = "acceptance-seams"))]
            parent: RefCell::default(),
        });
        OWNERS.with(|owners| owners.borrow_mut().push(Rc::downgrade(&state)));
        Self(state)
    }

    /// Whether both handles name the same window.
    pub(crate) fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// Whether the window is minimized; a dialog of a minimized window would be hidden
    /// with it.
    pub(crate) fn is_minimized(&self) -> bool {
        self.with_window(slint::Window::is_minimized) == Some(true)
    }

    pub(crate) fn with_window<T>(&self, f: impl FnOnce(&slint::Window) -> T) -> Option<T> {
        let mut callback = Some(f);
        let mut result = None;
        (self.0.access)(&mut |window| {
            if let Some(callback) = callback.take() {
                result = Some(callback(window));
            }
        });
        result
    }

    /// The callback must capture its component weakly. It gates Slint pointer and keyboard input.
    /// Only `DialogModality::OwnerModal` leases (exercised by tests, never by a
    /// shipped dialog) ever invoke it with `true`.
    pub(crate) fn set_input_gate(&self, gate: impl Fn(bool) + 'static) {
        let gate: Rc<dyn Fn(bool)> = Rc::new(gate);
        *self.0.input_gate.borrow_mut() = Some(gate.clone());
        gate(self.0.leases.get() > 0);
    }

    /// Register a safe default focus action, capturing its component weakly.
    pub(crate) fn set_focus_fallback(&self, fallback: impl Fn() + 'static) {
        *self.0.focus_fallback.borrow_mut() = Some(Rc::new(fallback));
    }

    /// True once the live owner can own a native dialog (or a visible software test adapter).
    pub(crate) fn is_ready(&self) -> bool {
        self.with_window(|window| {
            window.is_visible() && (!dialog_native::uses_native_hook() || window.has_winit_window())
        }) == Some(true)
    }

    fn set_blocked(&self, blocked: bool) {
        self.with_window(|window| {
            window.with_winit_window(|native| dialog_native::set_enabled(native, !blocked));
        });
        // Release the RefCell borrow before invoking application callbacks.
        let gate = self.0.input_gate.borrow().clone();
        if let Some(gate) = gate {
            gate(blocked);
        }
    }

    fn acquire(&self) -> Result<bool, PlatformError> {
        let count = self.0.leases.get();
        let next = count.checked_add(1).ok_or("Too many modal dialogs")?;
        self.0.leases.set(next);
        Ok(count == 0)
    }

    fn release(&self) {
        let count = self.0.leases.get();
        if count == 0 {
            return;
        }
        self.0.leases.set(count - 1);
        if count == 1 {
            self.set_blocked(false);
        }
    }
}

/// Runs for every input event (`dialog_input_blocked`); avoid allocating. The
/// access closures only upgrade a component handle and never touch `OWNERS`.
fn find_owner(window: &slint::Window) -> Option<Rc<OwnerState>> {
    OWNERS.with(|owners| {
        let mut owners = owners.borrow_mut();
        owners.retain(|owner| owner.strong_count() > 0);
        owners.iter().filter_map(Weak::upgrade).find(|owner| {
            let mut matched = false;
            (owner.access)(&mut |candidate| matched = std::ptr::eq(window, candidate));
            matched
        })
    })
}

/// Consult before native shortcut handling; Slint controls also use the owner's input gate.
/// Without an `OwnerModal` lease (all shipped dialogs) this is a short,
/// allocation-free scan of the live owners that returns false.
pub(crate) fn dialog_input_blocked(window: &slint::Window) -> bool {
    find_owner(window).is_some_and(|owner| owner.leases.get() > 0)
}

/// Whether a window of this application has the keyboard: the main window or any
/// window shown through a [`DialogHost`].
pub(crate) fn application_has_focus() -> bool {
    let owners: Vec<_> =
        OWNERS.with(|owners| owners.borrow().iter().filter_map(Weak::upgrade).collect());
    owners.iter().any(|owner| {
        let mut focused = false;
        (owner.access)(&mut |window| {
            focused = window.is_visible() && dialog_native::has_focus(window);
        });
        focused
    })
}

/// Ask the platform to activate `window`, and note the request for observers.
fn request_activation(window: &slint::Window) -> bool {
    #[cfg(any(test, feature = "acceptance-seams"))]
    note_activation_request(window);
    dialog_native::activate(window)
}

#[cfg(any(test, feature = "acceptance-seams"))]
fn note_activation_request(window: &slint::Window) {
    let requested = find_owner(window)
        .as_ref()
        .map(Rc::downgrade)
        .unwrap_or_default();
    ACTIVATION_REQUEST.with(|slot| *slot.borrow_mut() = requested);
}

/// Whether `window` is the window the application last asked to activate.
#[cfg(any(test, feature = "acceptance-seams"))]
pub(crate) fn activation_requested(window: &slint::Window) -> bool {
    let requested = ACTIVATION_REQUEST.with(|slot| slot.borrow().upgrade());
    requested.is_some_and(|requested| {
        find_owner(window).is_some_and(|owner| Rc::ptr_eq(&owner, &requested))
    })
}

/// Call `f` with every live window of the application (Linux desktop tests).
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn for_each_window(mut f: impl FnMut(&slint::Window)) {
    let owners: Vec<_> =
        OWNERS.with(|owners| owners.borrow().iter().filter_map(Weak::upgrade).collect());
    for owner in owners {
        (owner.access)(&mut f);
    }
}

/// Whether `dialog` was shown as a dialog of `owner`, which keeps it in front of
/// `owner` (Windows' owned windows, X11's transient windows).
#[cfg(any(test, feature = "acceptance-seams"))]
pub(crate) fn shown_over(dialog: &slint::Window, owner: &slint::Window) -> bool {
    let parent = find_owner(dialog).and_then(|dialog| dialog.parent.borrow().upgrade());
    parent.is_some_and(|parent| find_owner(owner).is_some_and(|owner| Rc::ptr_eq(&owner, &parent)))
}

pub(crate) struct DialogHost {
    session: DialogSession,
    owner: DialogOwner,
    child: DialogOwner,
    modality: DialogModality,
    life: Rc<DialogLife>,
    focus: FocusReturn,
    role: dialog_native::WindowRole,
    /// Shown active (decided at creation; see [`Activation`]).
    active: bool,
    owner_window_id: Option<slint::winit_030::winit::window::WindowId>,
    /// The window's other native event observers (`observe_native`).
    native: midnight_ui_input::NativeObservers,
}

struct DialogLife {
    open: Cell<bool>,
    shown: Cell<bool>,
    leased: Cell<bool>,
    realized: Cell<bool>,
    readiness: slint::Timer,
    /// Called once when a later event-loop turn realizes the window.
    on_realized: RefCell<Option<Box<dyn FnOnce()>>>,
}

#[derive(Clone, Copy)]
struct InitialGeometry {
    position: slint::PhysicalPosition,
    size: slint::PhysicalSize,
}
impl InitialGeometry {
    fn capture(child: &slint::Window) -> Self {
        Self {
            position: child.position(),
            size: child.size(),
        }
    }
    fn unchanged(&self, child: &slint::Window) -> bool {
        self.position == child.position() && self.size == child.size()
    }
}

struct Showing<'a> {
    host: &'a DialogHost,
    child: &'a slint::Window,
    complete: bool,
}
impl Drop for Showing<'_> {
    fn drop(&mut self) {
        if !self.complete {
            self.host.close(self.child);
        }
    }
}

impl DialogHost {
    pub(crate) fn create<C: ComponentHandle + 'static>(
        session: DialogSession,
        owner: DialogOwner,
        modality: DialogModality,
        create: impl FnOnce() -> Result<C, PlatformError>,
    ) -> Result<(C, Self), PlatformError> {
        Self::create_with_role(
            session,
            owner,
            modality,
            dialog_native::WindowRole::Dialog,
            Activation::WithOwner,
            create,
        )
    }

    /// A modeless question that a job asks: a dialog of `owner`, in front of it, that
    /// takes the keyboard while the application has it ([`Activation::WithApplication`]).
    pub(crate) fn create_question<C: ComponentHandle + 'static>(
        session: DialogSession,
        owner: DialogOwner,
        create: impl FnOnce() -> Result<C, PlatformError>,
    ) -> Result<(C, Self), PlatformError> {
        Self::create_with_role(
            session,
            owner,
            DialogModality::Modeless,
            dialog_native::WindowRole::Dialog,
            Activation::WithApplication,
            create,
        )
    }

    /// Working tools retain a taskbar entry and a logical owner, while remaining modeless.
    pub(crate) fn create_tool<C: ComponentHandle + 'static>(
        session: DialogSession,
        owner: DialogOwner,
        create: impl FnOnce() -> Result<C, PlatformError>,
    ) -> Result<(C, Self), PlatformError> {
        Self::create_with_role(
            session,
            owner,
            DialogModality::Modeless,
            dialog_native::WindowRole::WorkingTool,
            Activation::WithOwner,
            create,
        )
    }

    /// A working tool the user opens from `opener`, another window of the application
    /// than its owner: it takes the keyboard while `opener` has it, as one opened from
    /// its owner does while the owner has it.
    pub(crate) fn create_tool_from<C: ComponentHandle + 'static>(
        session: DialogSession,
        owner: DialogOwner,
        opener: DialogOwner,
        create: impl FnOnce() -> Result<C, PlatformError>,
    ) -> Result<(C, Self), PlatformError> {
        Self::create_with_role(
            session,
            owner,
            DialogModality::Modeless,
            dialog_native::WindowRole::WorkingTool,
            Activation::FromOpener(opener),
            create,
        )
    }

    fn create_with_role<C: ComponentHandle + 'static>(
        session: DialogSession,
        owner: DialogOwner,
        modality: DialogModality,
        role: dialog_native::WindowRole,
        activation: Activation,
        create: impl FnOnce() -> Result<C, PlatformError>,
    ) -> Result<(C, Self), PlatformError> {
        if !owner.is_ready() {
            return Err("The dialog owner is closed or has no native window".into());
        }
        let focus = owner.with_window(FocusReturn::capture).unwrap_or_default();
        let owner_window_id = owner
            .with_window(|window| window.with_winit_window(|native| native.id()))
            .flatten();
        let active = match activation {
            Activation::WithOwner => owner.with_window(dialog_native::has_focus) == Some(true),
            Activation::WithApplication => application_has_focus(),
            Activation::FromOpener(opener) => {
                opener.with_window(dialog_native::has_focus) == Some(true)
            }
        };
        let creation = dialog_native::Creation {
            owner: owner.clone(),
            role,
            active,
        };
        // Slint snapshots the attributes during adapter construction, before later realization.
        let _scope = dialog_native::CreationScope::enter(creation);
        let component = create()?;
        if let Some(child) = WindowInner::from_pub(component.window()).window_item() {
            // The owner's Slint icon already tracks startup, preview and rollback. Read it
            // through the weak component access so Slint invalidates this binding on change.
            let owner = owner.clone();
            child.icon.set_binding(move || {
                owner
                    .with_window(|window| WindowInner::from_pub(window).window_item())
                    .flatten()
                    .map(|item| item.as_pin_ref().icon())
                    .unwrap_or_default()
            });
        }
        let native = midnight_ui_input::install_native_scroll(&component, dialog_input_blocked);
        let child = DialogOwner::new(&component);
        #[cfg(any(test, feature = "acceptance-seams"))]
        {
            *child.0.parent.borrow_mut() = Rc::downgrade(&owner.0);
        }
        let host = Self {
            session,
            owner,
            child,
            modality,
            life: Rc::new(DialogLife {
                open: Cell::new(true),
                shown: Cell::new(false),
                leased: Cell::new(false),
                realized: Cell::new(false),
                readiness: slint::Timer::default(),
                on_realized: RefCell::default(),
            }),
            focus,
            role,
            active,
            owner_window_id,
            native,
        };
        Ok((component, host))
    }

    /// Show this dialog's native (Winit) events to `observer` as well. Slint keeps one
    /// native event filter per window, which the dialog's native scroll owns: another
    /// `on_winit_window_event` would replace it and end the dialog's native scrolling.
    pub(crate) fn observe_native(
        &self,
        observer: impl FnMut(&slint::Window, &slint::winit_030::winit::event::WindowEvent) + 'static,
    ) {
        self.native.add(observer);
    }

    /// This window as the owner of its own dialogs.
    pub(crate) fn as_owner(&self) -> DialogOwner {
        self.child.clone()
    }

    /// Call `realized` once when a later event-loop turn realizes the window. A window
    /// that [`Self::show`] realizes at once does not call it: the caller already knows.
    pub(crate) fn when_realized(&self, realized: impl FnOnce() + 'static) {
        *self.life.on_realized.borrow_mut() = Some(Box::new(realized));
    }

    pub(crate) fn show(&self, child: &slint::Window) -> Result<(), PlatformError> {
        if !self.life.open.get() || !self.owner.is_ready() {
            return Err("The dialog or its owner is closed".into());
        }
        let current_owner = self
            .owner
            .with_window(|window| window.with_winit_window(|native| native.id()))
            .flatten();
        if self.role == dialog_native::WindowRole::Dialog && current_owner != self.owner_window_id {
            return Err("The dialog owner's native window was replaced".into());
        }
        if self.life.shown.get() {
            return Ok(());
        }
        let mut showing = Showing {
            host: self,
            child,
            complete: false,
        };
        let _scope = dialog_native::CreationScope::enter(dialog_native::Creation {
            owner: self.owner.clone(),
            role: self.role,
            active: self.active,
        });
        self.owner
            .with_window(|owner| dialog_native::place_initial(owner, child));
        if let Err(error) = child.show() {
            self.close(child);
            return Err(error);
        }
        #[cfg(any(test, feature = "acceptance-seams"))]
        if self.active {
            note_activation_request(child);
        }
        if self.modality == DialogModality::OwnerModal {
            let first_lease = self.owner.acquire()?;
            self.life.leased.set(true);
            if first_lease {
                self.owner.set_blocked(true);
            }
        }
        self.life.shown.set(true);
        self.finish_or_schedule_realization(child);
        showing.complete = true;
        Ok(())
    }

    fn finish_or_schedule_realization(&self, child: &slint::Window) {
        let initial_geometry = InitialGeometry::capture(child);
        let shown = Shown {
            role: self.role,
            active: self.active,
            initial_geometry,
        };
        if finish_realization(&self.life, &self.owner, child, shown) {
            repaint_realized(&self.child);
            return;
        }
        let weak_life = Rc::downgrade(&self.life);
        let owner = self.owner.clone();
        let child = self.child.clone();
        let role = self.role;
        let owner_window_id = self.owner_window_id;
        // Slint can realize a Winit window only in a later event-loop turn. The
        // callback never shows a window and owns no component or native Window Arc.
        self.life.readiness.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(16),
            move || {
                let Some(life) = weak_life.upgrade() else {
                    return;
                };
                if !life.open.get() || !life.shown.get() {
                    life.readiness.stop();
                    return;
                }
                let current_owner = owner
                    .with_window(|window| window.with_winit_window(|native| native.id()))
                    .flatten();
                let owner_changed =
                    role == dialog_native::WindowRole::Dialog && current_owner != owner_window_id;
                let valid = owner.is_ready() && !owner_changed;
                if child
                    .with_window(|window| {
                        if !valid || !window.is_visible() {
                            close_presentation(&life, &owner, window);
                        } else {
                            finish_realization(&life, &owner, window, shown);
                        }
                    })
                    .is_none()
                {
                    life.readiness.stop();
                    life.open.set(false);
                    life.shown.set(false);
                    if life.leased.replace(false) {
                        owner.release();
                    }
                }
                // Outside the component borrow: the callback may open other windows.
                if life.realized.get() {
                    repaint_realized(&child);
                    let realized = life.on_realized.borrow_mut().take();
                    if let Some(realized) = realized {
                        realized();
                    }
                }
            },
        );
    }

    /// Background-safe closure. Explicit user dismissal uses `request_close` for focus return.
    pub(crate) fn close(&self, child: &slint::Window) {
        close_presentation(&self.life, &self.owner, child);
    }

    /// Explicit user reactivation only; ordinary refreshes must continue to call `show`.
    /// It draws again too, so a window brought back to the front never stays blank.
    pub(crate) fn activate(&self, child: &slint::Window) -> bool {
        let activated = self.is_realized()
            && self.life.shown.get()
            && child.is_visible()
            && !dialog_input_blocked(child)
            && request_activation(child);
        if activated {
            child.request_redraw();
        }
        activated
    }

    pub(crate) fn request_close(
        &self,
        child: &slint::Window,
        semantic_close: impl FnOnce() -> CloseDisposition,
    ) {
        if !self.life.open.get() {
            return;
        }
        let focused = dialog_native::has_focus(child);
        if semantic_close() == CloseDisposition::Hide {
            self.close(child);
            if focused && self.owner.0.leases.get() == 0 {
                self.owner.with_window(|owner| {
                    if owner.is_visible() {
                        request_activation(owner);
                        if !self.focus.restore(owner) {
                            let fallback = self.owner.0.focus_fallback.borrow().clone();
                            if let Some(fallback) = fallback {
                                fallback();
                            }
                        }
                    }
                });
            }
        }
    }

    pub(crate) fn is_current(&self, session: DialogSession) -> bool {
        self.life.open.get() && self.session == session
    }

    /// The first native placement/ownership pass has completed for this live occurrence.
    pub(crate) fn is_realized(&self) -> bool {
        self.life.open.get() && self.life.realized.get()
    }
}

/// Draw a realized window again, at once and once more a little later. Its first frame
/// can come before realization places, sizes, attaches and activates the native window;
/// on Windows such a frame was sometimes never shown, and a dialog whose content does
/// not change requested no other, so it stayed white (Jobs' Open, Find).
fn repaint_realized(child: &DialogOwner) {
    child.with_window(slint::Window::request_redraw);
    let child = child.clone();
    slint::Timer::single_shot(std::time::Duration::from_millis(150), move || {
        child.with_window(|window| {
            if window.is_visible() {
                window.request_redraw();
            }
        });
    });
}

/// How a window was shown, for the realization that completes it.
#[derive(Clone, Copy)]
struct Shown {
    role: dialog_native::WindowRole,
    active: bool,
    initial_geometry: InitialGeometry,
}

fn finish_realization(
    life: &DialogLife,
    owner: &DialogOwner,
    child: &slint::Window,
    Shown {
        role,
        active,
        initial_geometry,
    }: Shown,
) -> bool {
    if life.realized.get() {
        return true;
    }
    if !life.open.get()
        || !child.is_visible()
        || (dialog_native::uses_native_hook() && !child.has_winit_window())
    {
        return false;
    }
    life.realized.set(true);
    life.readiness.stop();
    owner.with_window(|owner| {
        // A user/compositor move or resize after show owns that geometry. Never
        // overwrite it merely because the native adapter became available later.
        if initial_geometry.unchanged(child) {
            dialog_native::place_realized(owner, child);
        }
        dialog_native::attach(owner, child, role);
        owner.with_winit_window(|native| {
            dialog_native::set_enabled(native, !dialog_input_blocked(owner));
        });
    });
    if active {
        dialog_native::activate_shown(child);
    }
    true
}

fn close_presentation(life: &DialogLife, owner: &DialogOwner, child: &slint::Window) {
    life.readiness.stop();
    life.open.set(false);
    life.shown.set(false);
    if life.leased.replace(false) {
        // Windows requires enabling the owner before its last modal child is hidden.
        owner.release();
    }
    let _ = child.hide();
}

impl Drop for DialogHost {
    fn drop(&mut self) {
        self.child.with_window(|child| self.close(child));
        // The component may already have been destroyed.
        self.life.readiness.stop();
        self.life.open.set(false);
        if self.life.leased.replace(false) {
            self.owner.release();
        }
    }
}
