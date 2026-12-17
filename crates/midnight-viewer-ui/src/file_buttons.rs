//! The previous and next file buttons at the start of every viewer's footer
//! (`viewer-file-buttons.slint`), the visible form of Backspace and Space. Salamander's
//! viewers offer the same as menu items (the text viewer's File › Other Files) and as
//! image viewer toolbar buttons whose tips name the keys.
//!
//! - A press does what the key does (`dispatch_key`), in every mode: text, Hex, Source,
//!   Markdown, image, PDF, HTML, Office and video.
//! - The worker says with every opening whether its order holds another file
//!   (`ViewerOutput::Viewing`); the order wraps as Space does, so both buttons are enabled
//!   or neither. A generated list, a clipboard image or a lone file has no other file.
//! - With a panel or Find window as the source (`SourceMark`), the tips also name
//!   Ctrl+Space and Ctrl+Backspace, which open the next or previous selected file there.
use super::*;

#[cfg(test)]
#[path = "file_buttons_layout_tests.rs"]
mod layout_tests;
#[cfg(test)]
#[path = "file_buttons_tests.rs"]
mod tests;

pub(super) fn bind(open: &Rc<OpenWindow>, source: bool) {
    open.window.set_selected_keys(source);
    let weak = Rc::downgrade(open);
    open.window.on_open_other_file(move |backwards| {
        if let Some(open) = weak.upgrade() {
            press(&open, backwards);
        }
    });
}

/// The worker opened a file; `others` says whether its order holds another one.
pub(super) fn viewing(open: &OpenWindow, others: bool) {
    open.window.set_other_files(others);
}

/// A button was pressed (`backwards`: Previous). False when there is no other file or the
/// worker did not take the request.
pub(super) fn press(open: &OpenWindow, backwards: bool) -> bool {
    if !open.window.get_other_files() {
        return false;
    }
    dispatch_key(
        open,
        if backwards {
            "viewer.previous-file"
        } else {
            "viewer.next-file"
        },
    )
}
