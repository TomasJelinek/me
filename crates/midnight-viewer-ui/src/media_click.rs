//! A left click on a video's picture plays or pauses it, as its Play button does: the
//! click goes through the same `media-toggle` as the button, so the button, the status
//! line and the worker always agree, and at the end of the video it plays it again.
//!
//! A double click on the picture switches full screen (`viewer.slint`), so a click acts
//! only once the double-click interval has passed without a second press: a double
//! click never pauses the video for a moment, and never leaves it in the other state.
//! That is the usual price where a click pauses and a double click is full screen: the
//! click acts up to half a second late.
//!
//! Not a click: a press that is released away from where it began (a drag), a press of
//! any other button, the presses after the first of a double or triple click, and the
//! click that activates the window, whether the window becomes active just before the
//! press (Windows, most X11 window managers) or while it is held (some Wayland
//! compositors). The playback controls, the timeline and the volume are beside the
//! picture, not on it, so their clicks never reach this.
use crate::ViewerWindow;
#[cfg(test)]
#[path = "media_click_tests.rs"]
pub(super) mod tests;
use slint::{ComponentHandle, SharedString, Timer, TimerMode, Weak};
use std::{cell::RefCell, rc::Rc, time::Duration};

/// The double-click interval: Slint's (`Platform::click_interval`, which neither the
/// winit backend nor this application changes), measured from the series' last press.
pub(super) const CLICK_INTERVAL: Duration = Duration::from_millis(500);
/// A press this close to the series' first press continues it, as in Slint: the
/// square of the distance is below 100 logical pixels.
const REPEAT_DISTANCE: f32 = 10.0;
/// A press released this far from where it began, in logical pixels, is a drag: a
/// little more than Windows' 4 pixels, for touch screens, and less than GTK's 8.
pub(super) const DRAG_DISTANCE: f32 = 6.0;
/// A press this soon after the window became active is the click that activated it.
pub(super) const ACTIVATION_GRACE: Duration = Duration::from_millis(200);

#[derive(Clone, Copy)]
struct Press {
    x: f32,
    y: f32,
    /// The press activated the window.
    activating: bool,
    /// The second or a later press of a double click.
    repeat: bool,
}

struct State {
    /// Where the current series of left presses began; None after another button.
    origin: Option<(f32, f32)>,
    /// The left press not yet released.
    press: Option<Press>,
    /// The video whose click waits for the double-click interval to pass.
    pending: Option<SharedString>,
    active: bool,
    /// The window became active less than `ACTIVATION_GRACE` ago.
    activated: bool,
}

struct Inner {
    window: Weak<ViewerWindow>,
    state: RefCell<State>,
    /// Runs for `CLICK_INTERVAL` after every press: while it runs, a left press near
    /// the series' first one is the next press of a double click.
    repeat: Timer,
    activation: Timer,
}

/// The picture's clicks of one viewer window, owned by its `MediaControls`.
pub(super) struct PictureClicks(Rc<Inner>);

impl PictureClicks {
    pub(super) fn install(window: &ViewerWindow) -> Self {
        let inner = Rc::new(Inner {
            window: window.as_weak(),
            state: RefCell::new(State {
                origin: None,
                press: None,
                pending: None,
                active: true,
                activated: false,
            }),
            repeat: Timer::default(),
            activation: Timer::default(),
        });
        let weak = Rc::downgrade(&inner);
        window.on_media_press(move |left, x, y| {
            if let Some(inner) = weak.upgrade() {
                press(&inner, left, x, y);
            }
        });
        let weak = Rc::downgrade(&inner);
        window.on_media_click(move |x, y| {
            if let Some(inner) = weak.upgrade() {
                click(&inner, x, y);
            }
        });
        Self(inner)
    }

    /// The window became active or inactive (winit's `Focused`).
    pub(super) fn activation_changed(&self, active: bool) {
        let inner = &self.0;
        let mut state = inner.state.borrow_mut();
        state.active = active;
        state.activated = active;
        if !active {
            inner.activation.stop();
            return;
        }
        // Becoming active while a press is held: that press activated the window.
        if let Some(press) = &mut state.press {
            press.activating = true;
        }
        drop(state);
        let weak = Rc::downgrade(inner);
        inner
            .activation
            .start(TimerMode::SingleShot, ACTIVATION_GRACE, move || {
                if let Some(inner) = weak.upgrade() {
                    inner.state.borrow_mut().activated = false;
                }
            });
    }

    /// Another video, or none: a waiting click and a held press are forgotten.
    pub(super) fn reset(&self) {
        let mut state = self.0.state.borrow_mut();
        state.press = None;
        state.pending = None;
        state.origin = None;
        drop(state);
        self.0.repeat.stop();
    }
}

fn press(inner: &Rc<Inner>, left: bool, x: f32, y: f32) {
    let mut state = inner.state.borrow_mut();
    let repeat = left
        && inner.repeat.running()
        && state
            .origin
            .is_some_and(|origin| distance(origin, (x, y)) < REPEAT_DISTANCE);
    let earlier = if repeat {
        // The second press of a double click: the first click does not act.
        state.pending = None;
        None
    } else {
        state.origin = left.then_some((x, y));
        state.pending.take()
    };
    state.press = left.then_some(Press {
        x,
        y,
        activating: !state.active || state.activated,
        repeat,
    });
    drop(state);
    let weak = Rc::downgrade(inner);
    inner
        .repeat
        .start(TimerMode::SingleShot, CLICK_INTERVAL, move || {
            if let Some(inner) = weak.upgrade() {
                let pending = inner.state.borrow_mut().pending.take();
                if let Some(session) = pending {
                    toggle(&inner.window, session);
                }
            }
        });
    // An earlier click elsewhere, or before another button, is a click of its own.
    if let Some(session) = earlier {
        toggle(&inner.window, session);
    }
}

fn click(inner: &Rc<Inner>, x: f32, y: f32) {
    let Some(window) = inner.window.upgrade() else {
        return;
    };
    let mut state = inner.state.borrow_mut();
    let Some(press) = state.press.take() else {
        return;
    };
    if press.repeat || press.activating || distance((press.x, press.y), (x, y)) >= DRAG_DISTANCE {
        return;
    }
    let session = window.get_media_controls().session;
    if session.is_empty() {
        return;
    }
    if inner.repeat.running() {
        state.pending = Some(session);
    } else {
        // Held for the whole interval: no second press can make it a double click.
        drop(state);
        toggle(&inner.window, session);
    }
}

/// Play or pause the clicked video as its Play button does, if it is still shown.
fn toggle(window: &Weak<ViewerWindow>, session: SharedString) {
    if let Some(window) = window.upgrade()
        && window.get_media_controls().session == session
    {
        window.invoke_media_toggle(session);
    }
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}
