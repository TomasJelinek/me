//! Ctrl+Insert copies and Shift+Insert pastes in an edit field itself, as Ctrl+C and
//! Ctrl+V do (`classic-clipboard.slint`): the field's own key handler calls its Copy or
//! Paste, so the keys never reach the panel's file Copy and Paste.
use crate::support::{modeless, ui};
use slint::{
    ComponentHandle,
    platform::{Clipboard, Key, Platform, PlatformError, WindowAdapter, WindowEvent},
};
use std::{cell::RefCell, rc::Rc};

struct ClipboardWindows {
    windows: modeless::Windows,
    clipboard: Rc<RefCell<String>>,
}

impl Platform for ClipboardWindows {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        self.windows.create_window_adapter()
    }
    fn clipboard_text(&self, clipboard: Clipboard) -> Option<String> {
        matches!(clipboard, Clipboard::DefaultClipboard).then(|| self.clipboard.borrow().clone())
    }
    fn set_clipboard_text(&self, text: &str, clipboard: Clipboard) {
        if matches!(clipboard, Clipboard::DefaultClipboard) {
            *self.clipboard.borrow_mut() = text.to_owned();
        }
    }
}

fn main_window_with_clipboard() -> (ui::TestUi, Rc<RefCell<String>>) {
    let windows = Rc::new(RefCell::new(Vec::new()));
    let clipboard = Rc::new(RefCell::new(String::new()));
    slint::platform::set_platform(Box::new(ClipboardWindows {
        windows: modeless::Windows(windows.clone()),
        clipboard: clipboard.clone(),
    }))
    .unwrap();
    let window = midnight_ui::MainWindow::new().unwrap();
    window.set_preferences_ready(true);
    midnight_ui::install_file_keys(&window);
    window.show().unwrap();
    window
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let native = windows.borrow()[0].clone();
    let mut test = ui::TestUi {
        window,
        native,
        pixels: Vec::new(),
        width: 1340,
        height: 820,
    };
    test.resize(1340, 820);
    (test, clipboard)
}

#[test]
fn insert_chords_copy_and_paste_text_in_the_command_line() {
    let (test, clipboard) = main_window_with_clipboard();
    test.window.invoke_set_command("editable text".into(), 13);
    ui::chord(&test.window, &[Key::Control], "a");
    ui::chord(&test.window, &[Key::Control], Key::Insert);
    assert_eq!(*clipboard.borrow(), "editable text", "Ctrl+Insert copies");

    *clipboard.borrow_mut() = " pasted".into();
    ui::key(&test.window, Key::End);
    ui::chord(&test.window, &[Key::Shift], Key::Insert);
    assert_eq!(
        test.window.get_command_text(),
        "editable text pasted",
        "Shift+Insert pastes at the caret"
    );

    // Another modifier with Insert is no clipboard key.
    *clipboard.borrow_mut() = " again".into();
    ui::chord(&test.window, &[Key::Control, Key::Shift], Key::Insert);
    assert_eq!(test.window.get_command_text(), "editable text pasted");
}
