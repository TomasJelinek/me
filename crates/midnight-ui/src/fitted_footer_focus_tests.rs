//! A fitted dialog footer (`DialogFooter` with `footer-actions`) keeps a focused button
//! focused while it changes between its caption and its glyph alone, and a focused button
//! that leaves the row (a footer narrower than its glyphs, or the dialog hid its action)
//! hands the keyboard to a control that stays. Slint would keep the removed button as the
//! window's focus, where no key arrives and Escape no longer closes the window. The
//! Checksums window uses the footer's default, its Close button (checked in the
//! integration tests, where its Copy can be enabled); the Find windows hand it to their
//! lists (`find_window_focus_tests`).
use crate::test_harness::Harness;
use i_slint_core::{
    accessibility::AccessibleStringProperty,
    item_tree::{ItemRc, ParentItemTraversalMode},
    window::WindowInner,
};
use midnight_core::{PaneId, UserPreferences};
use slint::{
    SharedString,
    platform::{Key, WindowAdapter, WindowEvent, software_renderer::MinimalSoftwareWindow},
};
use std::rc::Rc;

pub(crate) fn resize(h: &mut Harness, window: &MinimalSoftwareWindow, width: u32, height: u32) {
    window.set_size(slint::PhysicalSize::new(width, height));
    window.window().dispatch_event(WindowEvent::Resized {
        size: slint::LogicalSize::new(width as f32, height as f32),
    });
    // The new layout's controls, as the next frame builds them: the removed button goes.
    WindowInner::from_pub(window.window()).ensure_tree_instantiated();
    h.settle();
}

pub(crate) fn key(h: &mut Harness, window: &MinimalSoftwareWindow, key: Key) {
    let text = SharedString::from(key);
    window
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    h.settle();
}

pub(crate) fn focus(window: &MinimalSoftwareWindow) -> Option<ItemRc> {
    WindowInner::from_pub(window.window())
        .focus_item
        .borrow()
        .upgrade()
}

/// The label of the focused control: the focused item's or its nearest labelled
/// ancestor's.
pub(crate) fn focused_label(window: &MinimalSoftwareWindow) -> Option<String> {
    let mut item = focus(window)?;
    loop {
        if let Some(label) = item
            .accessible_string_property(AccessibleStringProperty::Label)
            .filter(|label| !label.is_empty())
        {
            return Some(label.to_string());
        }
        item = item.parent_item(ParentItemTraversalMode::StopAtPopups)?;
    }
}

/// Tab until the control labelled `label` has the keyboard.
pub(crate) fn tab_to(h: &mut Harness, window: &MinimalSoftwareWindow, label: &str) {
    let mut tabs = 0;
    while focused_label(window).as_deref() != Some(label) {
        assert!(
            tabs < 40,
            "Tab never reached {label}: {:?}",
            focused_label(window)
        );
        key(h, window, Key::Tab);
        tabs += 1;
    }
}

/// A Checksums window on the left panel's folder, on its Calculate page.
fn open_checksums(h: &mut Harness) -> Rc<MinimalSoftwareWindow> {
    let before = h.children.borrow().len();
    h.presenter
        .borrow_mut()
        .request_checksums(PaneId::Left, &|_| true);
    h.refresh();
    assert_eq!(h.children.borrow().len(), before + 1, "a Checksums window");
    let window = h.children.borrow().last().cloned().unwrap();
    assert!(window.window().is_visible());
    window
}

/// The focus is on a control that is still there, and Escape closes the window.
fn assert_escape_closes(h: &mut Harness, window: &MinimalSoftwareWindow, home: &str) {
    assert!(
        focus(window).is_some_and(|item| item.is_visible()),
        "the window kept no focus: {:?}",
        focused_label(window)
    );
    assert_eq!(focused_label(window).as_deref(), Some(home));
    key(h, window, Key::Escape);
    h.refresh();
    assert!(!window.window().is_visible(), "Escape closes the window");
}

#[test]
fn widening_a_focused_glyph_only_button_keeps_it_focused_and_escape_closing_checksums() {
    let mut h = Harness::new(UserPreferences::default());
    let checksums = open_checksums(&mut h);
    // So narrow that every action and Close show their glyphs alone; Calculate, the one
    // action a fresh window enables, is the one Tab reaches.
    resize(&mut h, &checksums, 160, 300);
    tab_to(&mut h, &checksums, "Calculate");
    // Wide enough for every caption: Calculate shows its caption and keeps the keyboard.
    resize(&mut h, &checksums, 1300, 900);
    assert_escape_closes(&mut h, &checksums, "Calculate");
}

#[test]
fn narrowing_the_focused_calculate_to_its_glyph_keeps_it_focused_and_escape_closing() {
    let mut h = Harness::new(UserPreferences::default());
    let checksums = open_checksums(&mut h);
    resize(&mut h, &checksums, 1300, 900);
    tab_to(&mut h, &checksums, "Calculate");
    // The footer's last step (at 120 px with the default font): the actions of rank 1 and
    // up leave the row, but Calculate, of rank 0, stays as its glyph with the keyboard.
    resize(&mut h, &checksums, 120, 300);
    assert_escape_closes(&mut h, &checksums, "Calculate");
}

#[test]
fn a_focused_glyph_only_button_stays_focused_while_it_stays() {
    let mut h = Harness::new(UserPreferences::default());
    let checksums = open_checksums(&mut h);
    resize(&mut h, &checksums, 320, 300);
    tab_to(&mut h, &checksums, "Calculate");
    for (width, height) in [(240, 360), (160, 300), (640, 480), (320, 300)] {
        resize(&mut h, &checksums, width, height);
        assert_eq!(
            focused_label(&checksums).as_deref(),
            Some("Calculate"),
            "{width}x{height}"
        );
    }
}
