//! The Jobs window's actions share one footer row with Close. A narrower window shows
//! the focused Clear finished button as its glyph alone, and it keeps the keyboard; one
//! that leaves while it has the keyboard hands it to the job list: a Clear finished button
//! that a window narrower than the footer's glyphs takes out of the row, and Resolve once
//! the selected job needs no decision. Slint 1.18.1 would keep the removed button as the
//! window's focus and deliver no key to it, Escape included.
use crate::support::modeless;
#[path = "support/jobs_form.rs"]
mod ui;
use i_slint_core::{
    accessibility::AccessibleStringProperty,
    item_tree::{ItemRc, ParentItemTraversalMode},
    window::WindowInner,
};
use midnight_ui::{JobsView, OperationRow};
use slint::{ComponentHandle, Model, ModelRc, VecModel, platform::Key};

/// The focused control's label: the focused item's or its nearest labelled ancestor's.
fn focused_label(test: &ui::TestUi) -> Option<String> {
    let mut item: ItemRc = WindowInner::from_pub(test.window.window())
        .focus_item
        .borrow()
        .upgrade()?;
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

fn press(test: &mut ui::TestUi, key: Key) {
    ui::key(&test.window, key);
    test.draw();
}

fn tab_to(test: &mut ui::TestUi, label: &str) {
    let mut tabs = 0;
    while focused_label(test).as_deref() != Some(label) {
        assert!(
            tabs < 40,
            "Tab never reached {label}: {:?}",
            focused_label(test)
        );
        press(test, Key::Tab);
        tabs += 1;
    }
}

/// The list has the keyboard, and Escape closes the window.
fn assert_list_has_the_keyboard(test: &mut ui::TestUi) {
    let focus = WindowInner::from_pub(test.window.window())
        .focus_item
        .borrow()
        .upgrade();
    assert!(
        focus.is_some_and(|item| item.is_visible()),
        "the window kept no focus: {:?}",
        focused_label(test)
    );
    // The list's key scope, which has no label of its own (its list below it has).
    assert_eq!(focused_label(test), None);
    press(test, Key::Escape);
    assert!(!ui::has_popup(&test.window), "Escape closes the window");
}

fn job(id: &str, edit: impl FnOnce(&mut OperationRow)) -> OperationRow {
    let mut row = OperationRow {
        identity: id.into(),
        title: format!("Job {id}").into(),
        cancellable: true,
        active: true,
        ..Default::default()
    };
    edit(&mut row);
    row
}

/// A Jobs window with a running job and a finished one, at 900×600.
fn jobs_window(rows: Vec<OperationRow>) -> ui::TestUi {
    let mut test = ui::TestUi::new();
    test.window
        .global::<JobsView>()
        .on_has_finished(|rows, _| rows.iter().any(|row| !row.active));
    test.window.set_rows(ModelRc::new(VecModel::from(rows)));
    test.resize(900, 600);
    test
}

fn finished(row: &mut OperationRow) {
    row.active = false;
    row.cancellable = false;
}

#[test]
fn every_jobs_action_shares_the_close_buttons_row() {
    let all = [
        "Clear all finished",
        "Clear finished without errors",
        "Open",
        "Copy details",
        "Cancel job",
        "Close",
    ];
    let mut test = jobs_window(vec![job("a", |_| {}), job("b", finished)]);
    // 820×500 is the window's own size at the default font; 300 px is compact.
    for (width, height) in [(820, 500), (900, 600), (900, 300)] {
        test.resize(width, height);
        let case = format!("{width}x{height}");
        assert_eq!(
            modeless::fitted_footer(test.native(), "Close", &case),
            all,
            "{case}"
        );
    }
    test.window
        .set_rows(ModelRc::new(VecModel::from(vec![job("a", |row| {
            row.attention = true;
        })])));
    test.resize(1000, 500);
    let row = modeless::fitted_footer(test.native(), "Close", "attention");
    assert!(row.iter().any(|label| label == "Resolve"), "{row:?}");
}

/// The width of the footer button labelled `label`, if it is on the row.
fn button_width(test: &ui::TestUi, label: &str) -> Option<f32> {
    modeless::footer_row(test.native(), "Close")
        .into_iter()
        .find(|(name, _)| name == label)
        .map(|(_, item)| {
            let (left, _, right, _) = modeless::edges(&item);
            right - left
        })
}

#[test]
fn a_narrower_window_showing_the_focused_clear_button_as_its_glyph_keeps_the_keyboard() {
    let mut test = jobs_window(vec![job("a", |_| {}), job("b", finished)]);
    // It shows its glyph alone first, under about 790 px.
    tab_to(&mut test, "Clear finished without errors");
    test.resize(700, 600);
    let width = button_width(&test, "Clear finished without errors")
        .expect("Clear finished without errors stays a button");
    assert!(width <= 38.5, "it shows its glyph alone: {width}px");
    assert_eq!(
        focused_label(&test).as_deref(),
        Some("Clear finished without errors")
    );
}

#[test]
fn a_window_narrower_than_the_glyphs_taking_the_focused_clear_button_gives_the_keyboard_to_the_list()
 {
    let mut test = jobs_window(vec![job("a", |_| {}), job("b", finished)]);
    tab_to(&mut test, "Clear finished without errors");
    // Five glyphs and Close's do not fit: the first of the order leaves the row.
    test.resize(200, 600);
    assert!(button_width(&test, "Clear finished without errors").is_none());
    assert!(button_width(&test, "Close").is_some());
    assert_list_has_the_keyboard(&mut test);
}

#[test]
fn a_decision_made_under_the_focused_resolve_gives_the_keyboard_to_the_list() {
    let mut test = jobs_window(vec![job("a", |row| row.attention = true)]);
    tab_to(&mut test, "Resolve");
    test.window
        .set_rows(ModelRc::new(VecModel::from(vec![job("a", |_| {})])));
    test.draw();
    assert_list_has_the_keyboard(&mut test);
}

#[test]
fn a_focused_clear_button_that_stays_keeps_the_keyboard() {
    let mut test = jobs_window(vec![job("a", |_| {}), job("b", finished)]);
    tab_to(&mut test, "Clear all finished");
    test.resize(820, 500);
    assert_eq!(focused_label(&test).as_deref(), Some("Clear all finished"));
}
