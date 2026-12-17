//! The zoom field of images, PDF documents and HTML: a click on the shown percentage
//! (or `viewer.zoom-to`) opens it with the percentage selected, and a typed percentage
//! is applied as one zoom command.
use super::{
    OpenWindow, image_viewport, media_controls, send_input, show_zoom, show_zoom_hint, web_input,
    zoom_decimals, zoom_entry,
};
use midnight_core::*;

/// Open the zoom field with the shown percentage selected (a click on the percentage or
/// `viewer.zoom-to`), for images, PDF documents and HTML.
pub(super) fn begin_zoom_edit(open: &OpenWindow) -> bool {
    let web = open.window.get_web_mode();
    if open.closed.get()
        || media_controls::is_active(&open.window)
        || !(web || (open.window.get_image_mode() && open.image_info.borrow().is_some()))
    {
        return false;
    }
    let shown = zoom_entry::format(
        f64::from(open.window.get_zoom_percent()),
        zoom_decimals(open),
        &zoom_entry::locale(),
    );
    open.window.set_zoom_entry(shown.into());
    open.window.set_zoom_hint(Default::default());
    open.window.set_zoom_editing(true);
    true
}

/// Close the zoom field without applying anything; false when it was not open.
pub(super) fn end_zoom_edit(open: &OpenWindow) -> bool {
    if !open.window.get_zoom_editing() {
        return false;
    }
    open.window.set_zoom_editing(false);
    open.window.invoke_focus_content();
    true
}

/// Apply a typed percentage. Text without a number keeps the field open with a hint; a
/// value outside the range is applied at its limit and the hint says so.
pub(super) fn enter_zoom(open: &OpenWindow, text: &str) {
    if !open.window.get_zoom_editing() {
        return;
    }
    let web = open.window.get_web_mode();
    let range = if web {
        zoom_entry::WEB_RANGE
    } else {
        zoom_entry::RASTER_RANGE
    };
    let locale = zoom_entry::locale();
    let entry = zoom_entry::parse(text, &locale, range);
    let zoom_entry::Entry::Value { percent, .. } = entry else {
        show_zoom_hint(open, zoom_entry::hint(entry, range, &locale));
        return;
    };
    let applied = if web {
        let sent = web_input::send(open, viewer_web::CommandKind::Zoom(percent / 100.0));
        if sent {
            show_zoom(open, percent as f32);
        }
        sent
    } else {
        apply_image_zoom(open, percent / 100.0)
    };
    end_zoom_edit(open);
    show_zoom_hint(
        open,
        if applied {
            zoom_entry::hint(entry, range, &locale)
        } else {
            "The view is changing; type the zoom again".into()
        },
    );
}

/// The typed zoom as one accepted zoom command anchored at the view's centre, saved like
/// the other zoom commands.
fn apply_image_zoom(open: &OpenWindow, scale: f64) -> bool {
    let Some(info) = open.image_info.borrow().clone() else {
        return false;
    };
    let current =
        open.image_zoom
            .borrow()
            .scale(open.frame_generation.get(), &info, image_viewport(open));
    if !current.is_finite() || current <= 0.0 {
        return false;
    }
    send_input(
        open,
        ViewerInput::Image {
            frame: open.frame.get(),
            input: ViewerImageInput::Zoom {
                factor: scale / current,
                anchor: None,
            },
        },
    )
}
