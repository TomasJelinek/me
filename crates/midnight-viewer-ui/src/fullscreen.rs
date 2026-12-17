//! Full screen for every viewer mode: the toggle (the last button of the footer or of the
//! video's controls, `viewer.fullscreen`, Alt+Enter, and a double click on an image, a PDF
//! page or a video) and Escape's order, which closes the Find bar and leaves full screen
//! before it closes the viewer.
//!
//! The window stays in full screen when it shows another mode or the next file, and in a
//! window opened in full screen because the main window was. Slint's
//! `Window::set_fullscreen` asks winit for borderless full screen on the window's monitor,
//! and winit or the window manager restores the window's bounds when it leaves (Windows
//! restores the saved window placement, X11 the position and the manager the size, a
//! Wayland compositor its own). The viewer saves no window geometry of its own, and full
//! screen is no viewer preference, so nothing is saved from it. UI thread only.
use super::{OpenWindow, close, end_zoom_edit, photo_panel, send_input};
use midnight_core::ViewerInput;
use slint::ComponentHandle;
use std::rc::Rc;

#[cfg(test)]
#[path = "fullscreen_tests.rs"]
pub(crate) mod tests;

/// The window's buttons call back here.
pub(super) fn bind(open: &Rc<OpenWindow>) {
    let weak = Rc::downgrade(open);
    open.window.on_toggle_fullscreen(move || {
        if let Some(open) = weak.upgrade() {
            toggle(&open);
        }
    });
}

/// Enter full screen, or leave it (also one the window was opened with from a main window
/// in full screen). False, changing nothing, once the viewer has closed.
pub(super) fn toggle(open: &OpenWindow) -> bool {
    if open.closed.get() {
        return false;
    }
    let window = open.window.window();
    window.set_fullscreen(!window.is_fullscreen());
    true
}

/// Escape, whatever has the keyboard (the page of an HTML document too): it ends the
/// innermost thing first. The typed zoom field closes and keeps the zoom, then an open
/// Exif panel closes, then an open Find bar (as in the file comparison), then a whole-file
/// Copy in progress stops (as `viewer.close` stops it), then the window leaves full
/// screen, whoever entered it, and only then the viewer closes.
pub(super) fn escape(open: &OpenWindow) {
    if !crate::host_requests::answer(open, false)
        && !end_zoom_edit(open)
        && !photo_panel::close(open)
        && !close_find(open)
        && !cancel_copy(open)
        && !leave(open)
    {
        close(open);
    }
}

/// Close the Find bar; the text gets the keyboard. False when the bar does not show.
fn close_find(open: &OpenWindow) -> bool {
    if !open.window.get_find_shown() {
        return false;
    }
    open.window.invoke_close_find();
    true
}

/// Stop a whole-file Copy in progress. False, sending nothing, while none runs. The
/// copy counts as running until the worker accepts the cancel, so a refused one leaves
/// the next Escape to cancel again rather than close the viewer.
pub(super) fn cancel_copy(open: &OpenWindow) -> bool {
    if !open.copying.get() {
        return false;
    }
    if send_input(open, ViewerInput::CancelCopy) {
        open.copying.set(false);
    }
    true
}

/// Leave full screen. False when the window is not in it.
fn leave(open: &OpenWindow) -> bool {
    let window = open.window.window();
    if !window.is_fullscreen() {
        return false;
    }
    window.set_fullscreen(false);
    true
}
