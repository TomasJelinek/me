//! The viewed file's mark in the panel or Find window the viewer was opened from, as in
//! Salamander's image viewer ("Select/Unselect Opened File in Panel or Find"):
//!
//! - Insert (`viewer.select-file`) and the status line's mark button toggle the mark of
//!   the file shown now, which the worker names on every opening (`ViewerOutput::Viewing`,
//!   also a followed link's target). The viewer stays on that file.
//! - The button shows whether the file is selected there. The host answers from its own
//!   state, so the answer is asked again when the shown file changes and when the window
//!   is activated (the panel may have changed meanwhile).
//! - Without a source (an archive member, a generated list, a file no longer shown where
//!   the viewer came from) the button is hidden and Insert does nothing.
//! - Ctrl+Space and Ctrl+Backspace (`viewer.next-selected`, `viewer.previous-selected`)
//!   open the next and previous file of the viewer's order that is selected there, from
//!   the host's snapshot of the selected paths taken at the key.
//! - The footer's previous and next file buttons (`file_buttons.rs`) are bound here too:
//!   their tips name those keys only where there is a source.
use super::*;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[path = "file_buttons.rs"]
mod file_buttons;

/// The viewed file's mark at `path`, toggled first when the flag is true. None when the
/// file is not shown in the source any more (another folder, a closed Find window).
pub type MarkFile = Rc<dyn Fn(&Path, bool) -> Option<bool>>;
/// The paths of the files selected in the source now; None while it shows something else.
pub type SelectedFiles = Rc<dyn Fn() -> Option<Arc<HashSet<PathBuf>>>>;

/// The panel or Find window a viewer was opened from, as the application sees it.
pub struct SourceMark {
    /// Where the mark is, for the button's tip: "left panel", "Find window".
    pub label: String,
    pub mark: MarkFile,
    pub selected: SelectedFiles,
}

#[derive(Default)]
pub(super) struct State {
    source: Option<SourceMark>,
    viewing: Option<PathBuf>,
}

pub(super) fn install(open: &Rc<OpenWindow>, source: Option<SourceMark>) {
    file_buttons::bind(open, source.is_some());
    open.source_mark.borrow_mut().source = source;
    let weak = Rc::downgrade(open);
    open.window.on_toggle_source_mark(move || {
        if let Some(open) = weak.upgrade() {
            toggle(&open);
        }
    });
    present(open, None);
}

pub(super) fn shortcut(open: &OpenWindow, action: &str) -> Option<bool> {
    (action == "viewer.select-file").then(|| toggle(open))
}

pub(super) fn resolve_key(
    open: &OpenWindow,
    chord: &midnight_core::ShortcutChord,
    outside_content: bool,
) -> Option<String> {
    let resolve = open.key_resolver.borrow();
    let action = resolve(chord, outside_content);
    if action.is_some() || !outside_content || !crate::media_controls::is_active(&open.window) {
        return action;
    }
    // Transport controls keep their own shortcuts, but the panel mark still
    // belongs to the video while a control has focus.
    resolve(chord, false).filter(|action| action == "viewer.select-file")
}

/// Ctrl+Space or Ctrl+Backspace: the input that opens the next (previous) selected file;
/// None without a source.
pub(super) fn selected_file(open: &OpenWindow, backwards: bool) -> Option<ViewerInput> {
    let selected = open.source_mark.borrow().source.as_ref()?.selected.clone();
    Some(ViewerInput::SelectedFile {
        backwards,
        selected: selected()?,
    })
}

/// The worker opened `path`; `others` says whether its order holds another file.
pub(super) fn viewing(open: &OpenWindow, path: &Path, others: bool) {
    file_buttons::viewing(open, others);
    open.source_mark.borrow_mut().viewing = Some(path.to_path_buf());
    refresh(open);
}

/// Ask the source again, for example when the window is activated.
pub(super) fn refresh(open: &OpenWindow) {
    let state = ask(open, false);
    present(open, state);
}

fn toggle(open: &OpenWindow) -> bool {
    let state = ask(open, true);
    present(open, state);
    state.is_some()
}

/// The answer is taken outside the state's borrow: the host may call back into viewers.
fn ask(open: &OpenWindow, toggle: bool) -> Option<bool> {
    let (mark, path) = {
        let state = open.source_mark.borrow();
        let source = state.source.as_ref()?;
        (source.mark.clone(), state.viewing.clone()?)
    };
    mark(&path, toggle)
}

fn present(open: &OpenWindow, state: Option<bool>) {
    let label = open
        .source_mark
        .borrow()
        .source
        .as_ref()
        .map(|source| source.label.clone())
        .unwrap_or_default();
    open.window.set_source_mark(match state {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    });
    open.window.set_source_mark_tip(
        match state {
            None => String::new(),
            Some(true) => format!("Selected in the {label}. Insert unselects it."),
            Some(false) => format!("Insert selects this file in the {label}."),
        }
        .into(),
    );
}
