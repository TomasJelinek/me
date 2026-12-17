//! The shown image's photo details (`viewer-photo-panel.slint`): the Exif button with
//! its summary tooltip, the panel of selectable values, the image's tooltip and the
//! panel's Google Maps button. The viewer worker formats the details, the summary lines
//! included (`photo_details.rs` in `midnight-viewer-engine`); the map address goes to
//! the system's browser through the application's link listener, like a link followed
//! in a document, and the outcome shows on the status line.
use super::*;
use midnight_core::{ViewerImageInfo, ViewerLinkRequest, ViewerPhotoDetails};
use std::sync::Arc;

/// The details the window shows, to set its rows only when another image brings others.
#[derive(Default)]
pub(super) struct Photo(RefCell<Option<Arc<ViewerPhotoDetails>>>);

pub(super) fn bind(open: &Rc<OpenWindow>) {
    let weak = Rc::downgrade(open);
    open.window.on_open_photo_map(move || {
        let Some(open) = weak.upgrade() else {
            return;
        };
        let url = open
            .photo
            .0
            .borrow()
            .as_ref()
            .and_then(|photo| photo.map_url());
        if let Some(url) = url {
            links::request(&open, ViewerLinkRequest::OpenExternal(url));
        }
    });
}

/// Show the details of a frame's image; text, HTML and video frames have none. The panel
/// stays open from one photo to the next and closes for an image without details.
pub(super) fn show(open: &OpenWindow, image: Option<&ViewerImageInfo>) {
    let photo = image.and_then(|image| image.photo.clone());
    let tip = image
        .filter(|image| image.page == 0)
        .map(|image| tip(image.width, image.height, photo.as_deref()))
        .unwrap_or_default();
    if open.window.get_image_tip().as_str() != tip {
        open.window.set_image_tip(tip.into());
    }
    let summary = photo
        .as_ref()
        .map(|photo| photo.summary.join("\n"))
        .unwrap_or_default();
    if open.window.get_photo_tip().as_str() != summary {
        open.window.set_photo_tip(summary.into());
    }
    let mut shown = open.photo.0.borrow_mut();
    let same = match (&*shown, &photo) {
        (Some(shown), Some(photo)) => Arc::ptr_eq(shown, photo),
        (None, None) => true,
        _ => false,
    };
    if same {
        return;
    }
    let fields: Vec<PhotoField> = photo
        .iter()
        .flat_map(|photo| &photo.fields)
        .map(|field| PhotoField {
            label: field.label.as_str().into(),
            value: field.value.as_str().into(),
        })
        .collect();
    open.window
        .set_photo_fields(Rc::new(slint::VecModel::from(fields)).into());
    open.window
        .set_photo_located(photo.as_ref().is_some_and(|photo| photo.location.is_some()));
    if photo.is_none() {
        open.window.set_photo_open(false);
    }
    *shown = photo;
}

/// Escape hides an open panel first; true when it did. The keyboard goes back to the
/// content, as from the zoom field: a focused panel button goes with the panel, and the
/// next Escape must still reach the viewer.
pub(super) fn close(open: &OpenWindow) -> bool {
    let shown = open.window.get_photo_open();
    if shown {
        open.window.set_photo_open(false);
        open.window.invoke_focus_content();
    }
    shown
}

/// `4000 × 3000 pixels`, and ` · Taken 2024-05-17 09:05:03` after it when the photo
/// records it.
pub(super) fn tip(width: u32, height: u32, photo: Option<&ViewerPhotoDetails>) -> String {
    let size = format!("{width} × {height} pixels");
    match photo.and_then(|photo| photo.captured.as_deref()) {
        Some(taken) => format!("{size} · Taken {taken}"),
        None => size,
    }
}

#[cfg(test)]
#[path = "photo_panel_tests.rs"]
mod tests;
