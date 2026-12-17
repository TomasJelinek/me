//! The compared text's own choices: its font size, whether every line ending shows and
//! whether its syntax is coloured. Each window keeps its own; a choice made in one is
//! saved through the preference listener, and windows opened later start with it.
use super::*;
use midnight_core::ViewerPreferenceChange;

/// Persists a comparator text choice through the application's preferences backend.
pub type PreferenceListener = Rc<dyn Fn(ViewerPreferenceChange)>;

/// The sizes the Size field offers, in logical pixels.
const SIZES: std::ops::RangeInclusive<u16> = 8..=48;

/// What windows opened from now on start with, shared by a manager's windows.
pub(super) struct TextChoices {
    /// The last chosen size; without one a window opens in its appearance's size.
    font_size: Cell<Option<u16>>,
    line_endings: Cell<bool>,
    highlighting: Cell<bool>,
    listener: RefCell<Option<PreferenceListener>>,
}

impl Default for TextChoices {
    fn default() -> Self {
        Self {
            font_size: Cell::new(None),
            line_endings: Cell::new(false),
            highlighting: Cell::new(true),
            listener: RefCell::new(None),
        }
    }
}

impl TextChoices {
    pub(super) fn set_listener(&self, listener: PreferenceListener) {
        *self.listener.borrow_mut() = Some(listener);
    }

    /// The loaded choices, for windows opened from now on; nothing is saved.
    pub(super) fn restore(&self, font_size: Option<u16>, line_endings: bool, highlighting: bool) {
        self.font_size
            .set(font_size.filter(|size| SIZES.contains(size)));
        self.line_endings.set(line_endings);
        self.highlighting.set(highlighting);
    }

    /// The opening window's text size: the last chosen one, else the appearance's.
    pub(super) fn opening_size(&self, appearance: &mut ViewerAppearance) {
        if let Some(size) = self.font_size.get() {
            appearance.font_size = f32::from(size);
        }
    }

    fn save(&self, change: ViewerPreferenceChange) {
        // No borrow is held while the host saves.
        let listener = self.listener.borrow().clone();
        if let Some(listener) = listener {
            listener(change);
        }
    }
}

/// Show an opening window's choices; its worker paints in `appearance`'s size already.
/// The window's worker reads them before it starts colouring the syntax.
pub(super) fn present(open: &OpenWindow, choices: &TextChoices, appearance: &ViewerAppearance) {
    let size = appearance
        .font_size
        .round()
        .clamp(f32::from(*SIZES.start()), f32::from(*SIZES.end()));
    open.window.set_text_font_size(size as i32);
    show_line_endings(open, choices.line_endings.get());
    highlight(open, choices.highlighting.get());
}

/// Apply loaded choices to an open window, as `restore_font` applies the loaded family:
/// nothing is saved.
pub(super) fn restore(open: &OpenWindow, choices: &TextChoices) {
    if let Some(size) = choices.font_size.get()
        && open.window.get_text_font_size() != i32::from(size)
    {
        change_size(open, size);
    }
    show_line_endings(open, choices.line_endings.get());
    highlight(open, choices.highlighting.get());
}

/// The Size field is bound to the window's size, so it already holds `size` when it
/// reports an edit: the worker is told in any case.
fn change_size(open: &OpenWindow, size: u16) {
    open.window.set_text_font_size(i32::from(size));
    open.send(Input::FontSize(f32::from(size)));
}

fn show_line_endings(open: &OpenWindow, show: bool) {
    if open.window.get_line_endings() == show {
        return;
    }
    open.window.set_line_endings(show);
    open.send(Input::LineEndings(show));
}

fn highlight(open: &OpenWindow, on: bool) {
    if open.window.get_highlighting() == on {
        return;
    }
    open.window.set_highlighting(on);
    open.send(Input::Highlighting(on));
}

pub(super) fn bind(open: &Rc<OpenWindow>, choices: Rc<TextChoices>) {
    let weak = Rc::downgrade(open);
    let chosen = choices.clone();
    open.window.on_change_font_size(move |size| {
        let Some(open) = weak.upgrade() else {
            return;
        };
        let Some(size) = u16::try_from(size).ok().filter(|size| SIZES.contains(size)) else {
            return;
        };
        change_size(&open, size);
        chosen.font_size.set(Some(size));
        chosen.save(ViewerPreferenceChange::ComparisonFontSize(size));
    });
    let weak = Rc::downgrade(open);
    let chosen = choices.clone();
    open.window.on_show_line_endings(move |show| {
        let Some(open) = weak.upgrade() else {
            return;
        };
        show_line_endings(&open, show);
        chosen.line_endings.set(show);
        chosen.save(ViewerPreferenceChange::ComparisonLineEndings(show));
    });
    let weak = Rc::downgrade(open);
    open.window.on_highlight_syntax(move |on| {
        let Some(open) = weak.upgrade() else {
            return;
        };
        highlight(&open, on);
        choices.highlighting.set(on);
        choices.save(ViewerPreferenceChange::ComparisonHighlighting(on));
    });
}
