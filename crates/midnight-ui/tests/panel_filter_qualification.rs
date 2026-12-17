//! Filter-specific input and layout boundaries across supported presentation modes.
#[path = "support/embedded_form.rs"]
mod form;
#[path = "support/window_input.rs"]
mod input;
use crate::support::modeless;

use i_slint_core::{
    accessibility::AccessibleStringProperty,
    item_tree::{ItemRc, ParentItemTraversalMode},
    items::{
        AccessibleRole, BasicBorderRectangle, ClippedImage, ComplexText, Flickable, ImageItem,
        SimpleText,
    },
    window::WindowInner,
};
use midnight_ui::{
    HelpWindow, MainWindow, PanelFilterHistoryItem, PanelFilterPresentation, PanelFilterView,
};
use slint::{
    ComponentHandle,
    platform::{Key, WindowAdapter, WindowEvent, software_renderer::MinimalSoftwareWindow},
};
use std::{cell::RefCell, rc::Rc};

type Windows = Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>;

fn platform() -> Windows {
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(modeless::Windows(windows.clone()))).unwrap();
    windows
}

fn model() -> PanelFilterView {
    PanelFilterView {
        open: true,
        enabled: true,
        expression: "*.old".into(),
        history: Rc::new(slint::VecModel::from(vec![
            PanelFilterHistoryItem {
                label: "Masks: *.txt".into(),
                mode: 0,
                expression: "*.txt".into(),
                case_sensitive: false,
            },
            PanelFilterHistoryItem {
                label: "Expression (case sensitive): name like \"文档*\"".into(),
                mode: 2,
                expression: "name like \"文档*\"".into(),
                case_sensitive: true,
            },
        ]))
        .into(),
        history_labels: Rc::new(slint::VecModel::from(vec![
            HISTORY[0].into(),
            HISTORY[1].into(),
        ]))
        .into(),
        ..Default::default()
    }
}

/// The history list's rows, newest first.
const HISTORY: [&str; 2] = [
    "Masks: *.txt",
    "Expression (case sensitive): name like \"文档*\"",
];

/// The embedded Filter of a bare main window, closed by Cancel/Escape as the adapter
/// closes it.
fn filter_host() -> form::Host {
    let host = form::Host::new();
    let weak = host.main.as_weak();
    host.main
        .global::<PanelFilterPresentation>()
        .on_dismiss(move |_| {
            if let Some(main) = weak.upgrade() {
                main.global::<PanelFilterPresentation>()
                    .set_token("".into());
            }
        });
    host
}

/// Open a new Filter occurrence with this appearance.
fn open(host: &form::Host, scheme: i32, density: i32) {
    host.apply_preferences(scheme, density, "Segoe UI", 12, 15);
    let presentation = host.main.global::<PanelFilterPresentation>();
    presentation.set_model(model());
    presentation.set_token(format!("filter-{scheme}-{density}").into());
    host.draw(564, 384, "filter-qualification-initial");
    assert!(host.is_open());
}

/// The filter control is visible inside the dialog body and every scroll viewport.
fn form_inside(host: &form::Host, role: AccessibleRole, label: &str) -> ItemRc {
    let item = host
        .try_item(role, label)
        .unwrap_or_else(|| panic!("Missing filter control: {label}"));
    form::assert_unclipped(&item, label);
    item
}

fn form_property(
    host: &form::Host,
    role: AccessibleRole,
    label: &str,
    property: AccessibleStringProperty,
) -> String {
    host.item(role, label)
        .accessible_string_property(property)
        .unwrap()
        .to_string()
}

/// The visible images inside `item` (an aligned or tinted `Image` is a `ClippedImage`).
fn visible_images(item: ItemRc, found: &mut Vec<ItemRc>) {
    if item.is_visible()
        && (item.downcast::<ImageItem>().is_some() || item.downcast::<ClippedImage>().is_some())
    {
        found.push(item.clone());
    }
    let mut child = item.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        visible_images(item, found);
    }
}

/// `inner` lies within `outer`, both in window coordinates.
fn lies_within(inner: &ItemRc, outer: &ItemRc) -> bool {
    let (at, size) = (
        inner.map_to_native_window(inner.geometry().origin),
        inner.geometry().size,
    );
    let (bounds, limit) = (
        outer.map_to_native_window(outer.geometry().origin),
        outer.geometry().size,
    );
    at.x >= bounds.x - 0.5
        && at.y >= bounds.y - 0.5
        && at.x + size.width <= bounds.x + limit.width + 0.5
        && at.y + size.height <= bounds.y + limit.height + 0.5
}

/// Window-space left, top, right and bottom of `item`.
fn bounds(item: &ItemRc) -> (f32, f32, f32, f32) {
    let at = item.map_to_native_window(item.geometry().origin);
    let size = item.geometry().size;
    (at.x, at.y, at.x + size.width, at.y + size.height)
}

/// The expression is the dialogs' shared edit line (`HintedLineEdit`, the
/// `ThemedLineEdit` that Find's file name masks and Create folder use), not a box with
/// controls beside it: there is no separate Clear button or history picker, its frame
/// is 2 px (the theme's focus colour) while it has the keyboard and 1 px without it, and
/// while it has the keyboard and text its clear × is its only icon, at its right end.
/// Without the keyboard it shows none.
fn assert_shared_edit_line(host: &form::Host, focused: bool) -> ItemRc {
    assert!(
        host.try_item(AccessibleRole::Button, "Clear filter expression")
            .is_none(),
        "the clear is the edit line's own, not a separate button"
    );
    assert!(
        host.try_item(AccessibleRole::Combobox, "Filter history")
            .is_none(),
        "recent filters open from the edit line, not from a picker beside it"
    );
    let line = form_inside(host, AccessibleRole::TextInput, "File filter expression");
    let (_, _, right, _) = bounds(&line);
    let frame = line
        .downcast::<BasicBorderRectangle>()
        .expect("the edit line is the theme's framed field")
        .as_pin_ref()
        .border_width()
        .get();
    assert_eq!(
        frame,
        if focused { 2.0 } else { 1.0 },
        "the edit line's own frame shows the keyboard"
    );
    let mut images = Vec::new();
    visible_images(line.clone(), &mut images);
    if focused {
        assert_eq!(images.len(), 1, "the inline clear is the line's only icon");
        assert!(
            lies_within(&images[0], &line) && right - bounds(&images[0]).2 <= 14.0,
            "the inline clear sits inside the line at its right end"
        );
    } else {
        assert!(
            images.is_empty(),
            "the line shows its clear only with the keyboard"
        );
    }
    line
}

/// Give the edit line the keyboard, as a click into it does.
fn focus_line(host: &form::Host, width: u32, height: u32) {
    let line = form_inside(host, AccessibleRole::TextInput, "File filter expression");
    input::click(&host.native, &line);
    host.layout(width, height);
}

/// Click the edit line's inline clear ×.
fn click_inline_clear(host: &form::Host) {
    let line = host.item(AccessibleRole::TextInput, "File filter expression");
    let mut images = Vec::new();
    visible_images(line, &mut images);
    let clear = images.pop().expect("the inline clear is shown");
    input::click(&host.native, &clear);
}

/// The history list's row with this label, while the list is open.
fn history_row(host: &form::Host, label: &str) -> Option<ItemRc> {
    host.try_item(AccessibleRole::Button, label)
}

/// A control of a native window is visible inside it and every scroll viewport.
fn inside(native: &MinimalSoftwareWindow, role: AccessibleRole, label: &str) -> ItemRc {
    let item = modeless::accessible_item(native, role, label)
        .unwrap_or_else(|| panic!("Missing filter control: {label}"));
    let rect = item.geometry();
    let at = item.map_to_native_window(rect.origin);
    let size = native.window().size();
    assert!(
        item.is_visible()
            && rect.width() > 0.0
            && rect.height() > 0.0
            && at.x >= -0.5
            && at.y >= -0.5
            && at.x + rect.width() <= size.width as f32 + 0.5
            && at.y + rect.height() <= size.height as f32 + 0.5,
        "{label} clipped in {size:?}: {at:?}, {rect:?}"
    );
    let mut parent = item.parent_item(ParentItemTraversalMode::StopAtPopups);
    while let Some(ancestor) = parent {
        if ancestor.downcast::<Flickable>().is_some() {
            let clip = ancestor.geometry();
            let origin = ancestor.map_to_native_window(clip.origin);
            assert!(
                at.x >= origin.x - 0.5
                    && at.y >= origin.y - 0.5
                    && at.x + rect.width() <= origin.x + clip.width() + 0.5
                    && at.y + rect.height() <= origin.y + clip.height() + 0.5,
                "{label} is hidden by a scroll viewport"
            );
        }
        parent = ancestor.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
    item
}

fn property(
    native: &MinimalSoftwareWindow,
    role: AccessibleRole,
    label: &str,
    property: AccessibleStringProperty,
) -> String {
    modeless::accessible_item(native, role, label)
        .unwrap()
        .accessible_string_property(property)
        .unwrap()
        .to_string()
}

#[test]
fn filter_controls_and_footer_remain_reachable_at_desktop_12px_and_touch_in_both_themes() {
    let host = filter_host();
    for scheme in [0, 17] {
        for density in [0, 1] {
            open(&host, scheme, density);
            // A 540 px wide dialog body, then a 320×480 body: the user enlarged the
            // dialog to the frame margins of a 328×488 window.
            for (width, height) in [(564, 384), (328, 488)] {
                host.draw(width, height, &format!("filter-layout-{scheme}-{density}"));
                if width == 328 {
                    host.stretch_vertically(&host.item(AccessibleRole::Button, "Cancel"));
                    host.draw(
                        width,
                        height,
                        &format!("filter-layout-tall-{scheme}-{density}"),
                    );
                    let (_, body) = form::body(&host.item(AccessibleRole::Button, "Cancel"));
                    assert_eq!((body.width, body.height), (320.0, 480.0));
                }
                form_inside(&host, AccessibleRole::Combobox, "Filter mode");
                // The draft "*.old" has text: with the keyboard the line shows its clear.
                focus_line(&host, width, height);
                assert_shared_edit_line(&host, true);
                form_inside(&host, AccessibleRole::Checkbox, "Case sensitive");
                for label in ["Help", "Turn off filter", "Apply filter", "Cancel"] {
                    form_inside(&host, AccessibleRole::Button, label);
                }
                let center = |item: &ItemRc| {
                    item.map_to_native_window(item.geometry().origin).y
                        + item.geometry().height() / 2.0
                };
                if width == 564 {
                    let apply = form_inside(&host, AccessibleRole::Button, "Apply filter");
                    let cancel = form_inside(&host, AccessibleRole::Button, "Cancel");
                    let help = host.item(AccessibleRole::Button, "Help");
                    let off = host.item(AccessibleRole::Button, "Turn off filter");
                    let case = host.item(AccessibleRole::Checkbox, "Case sensitive");
                    assert!(bounds(&off).0 - bounds(&help).2 > 16.0);
                    assert!((0.0..=24.0).contains(&(bounds(&apply).1 - bounds(&case).3)));
                    assert!(
                        (center(&apply) - center(&cancel)).abs() <= 1.0,
                        "normal footer is misaligned"
                    );
                }
            }
            host.draw(328, 208, &format!("filter-minimum-{scheme}-{density}"));
            form_inside(&host, AccessibleRole::Button, "Cancel");
            input::key(&host.native, Key::Escape);
            assert!(
                !host.is_open(),
                "minimum filter must accept Escape without pointer repair"
            );
        }
    }
}

#[test]
fn history_recall_and_draft_clear_preserve_applied_filter_and_busy_cancellation() {
    let host = filter_host();
    let presentation = host.main.global::<PanelFilterPresentation>();
    for scheme in [0, 17] {
        for density in [0, 1] {
            open(&host, scheme, density);
            let native = host.native.clone();
            let applies = Rc::new(RefCell::new(Vec::new()));
            let out = applies.clone();
            presentation.on_apply(move |_, enabled, mode, expression, case| {
                out.borrow_mut()
                    .push((enabled, mode, expression.to_string(), case));
            });
            let clears = Rc::new(RefCell::new(0));
            let out = clears.clone();
            presentation.on_clear(move |_| *out.borrow_mut() += 1);
            host.layout(564, 384);
            click_inline_clear(&host);
            assert_eq!(
                form_property(
                    &host,
                    AccessibleRole::TextInput,
                    "File filter expression",
                    AccessibleStringProperty::Value
                ),
                ""
            );
            host.layout(564, 384);
            let mut images = Vec::new();
            visible_images(
                host.item(AccessibleRole::TextInput, "File filter expression"),
                &mut images,
            );
            assert!(images.is_empty(), "an empty draft shows no clear");
            assert!(presentation.get_model().enabled);
            assert_eq!(
                *clears.borrow(),
                0,
                "draft Clear must not remove an applied filter"
            );
            // Clear left the keyboard in the line: the typed draft lands there.
            input::key(&native, "*.文档");
            host.layout(564, 384);
            assert_shared_edit_line(&host, true);
            // Down lists the recent filters; Down browses, Return chooses.
            input::key(&native, Key::DownArrow);
            input::key(&native, Key::DownArrow);
            input::key(&native, Key::Return);
            assert!(
                applies.borrow().is_empty(),
                "confirming history must only fill the draft"
            );
            assert_eq!(
                form_property(
                    &host,
                    AccessibleRole::TextInput,
                    "File filter expression",
                    AccessibleStringProperty::Value
                ),
                "name like \"文档*\""
            );
            let mut status = presentation.get_model();
            status.busy = true;
            presentation.set_model(status);
            host.draw(564, 384, &format!("filter-validating-{scheme}-{density}"));
            for (role, label) in [
                (AccessibleRole::Combobox, "Filter mode"),
                (AccessibleRole::TextInput, "File filter expression"),
                (AccessibleRole::Checkbox, "Case sensitive"),
                (AccessibleRole::Button, "Apply filter"),
            ] {
                assert_eq!(
                    form_property(&host, role, label, AccessibleStringProperty::Enabled),
                    "false",
                    "{label} edits a validating draft"
                );
            }
            modeless::click(&native, "Apply filter");
            assert!(applies.borrow().is_empty());
            modeless::click(&native, "Turn off filter");
            assert_eq!(
                *clears.borrow(),
                1,
                "Turn off filter remains available to cancel pending validation"
            );
            let mut status = presentation.get_model();
            status.busy = false;
            presentation.set_model(status);
            host.draw(564, 384, &format!("filter-recalled-{scheme}-{density}"));
            modeless::click(&native, "Apply filter");
            assert_eq!(
                applies.borrow().as_slice(),
                [(true, 2, "name like \"文档*\"".to_owned(), true)]
            );
            input::key(&native, Key::Escape);
            assert!(!host.is_open());
        }
    }
}

/// The value of the open form's control.
fn value_of(host: &form::Host, role: AccessibleRole, label: &str) -> String {
    form_property(host, role, label, AccessibleStringProperty::Value)
}

/// The owner's request: the expression is the edit line the other dialogs use (Find's
/// file name masks), with its own inline clear and focus frame, not a box with a clear
/// and a history arrow beside it.
#[test]
fn the_expression_is_the_dialogs_shared_edit_line() {
    let host = filter_host();
    open(&host, 0, 0);
    host.draw(564, 384, "filter-shared-line");
    assert_shared_edit_line(&host, true);
    // Tab gives the keyboard to the case box: the line hides its clear, as Find's does.
    input::key(&host.native, Key::Tab);
    host.layout(564, 384);
    assert_shared_edit_line(&host, false);
}

/// Down or Alt+Down in the line lists the recent filters, newest first. Choosing one by
/// Return or a click fills the line, its mode and its case, and applies nothing; Apply filter
/// applies the chosen draft.
#[test]
fn down_lists_recent_filters_and_choosing_fills_the_draft_without_applying() {
    let host = filter_host();
    let presentation = host.main.global::<PanelFilterPresentation>();
    open(&host, 0, 0);
    let native = host.native.clone();
    let applies = Rc::new(RefCell::new(Vec::new()));
    let out = applies.clone();
    presentation.on_apply(move |_, enabled, mode, expression, case| {
        out.borrow_mut()
            .push((enabled, mode, expression.to_string(), case));
    });
    let line = || value_of(&host, AccessibleRole::TextInput, "File filter expression");
    let mode = || value_of(&host, AccessibleRole::Combobox, "Filter mode");
    let case = || {
        form_property(
            &host,
            AccessibleRole::Checkbox,
            "Case sensitive",
            AccessibleStringProperty::Checked,
        )
    };
    input::key(&native, Key::DownArrow);
    host.draw(564, 384, "filter-history-open");
    let rows: Vec<ItemRc> = HISTORY
        .iter()
        .map(|label| history_row(&host, label).unwrap_or_else(|| panic!("{label} is listed")))
        .collect();
    assert!(
        bounds(&rows[0]).1 < bounds(&rows[1]).1,
        "the newest filter is listed first"
    );
    let (_, line_top, _, line_bottom) =
        bounds(&host.item(AccessibleRole::TextInput, "File filter expression"));
    assert!(
        bounds(&rows[0]).1 >= line_bottom - 0.5 || bounds(&rows[1]).3 <= line_top + 0.5,
        "the list opens beside the line, not over it"
    );
    input::key(&native, Key::DownArrow);
    input::key(&native, Key::Return);
    assert!(
        history_row(&host, HISTORY[0]).is_none(),
        "choosing closes the list"
    );
    assert_eq!(line(), "name like \"文档*\"");
    assert_eq!(mode(), "Expression");
    assert_eq!(case(), "true");
    assert!(applies.borrow().is_empty(), "choosing applies nothing");
    // The keyboard is back in the line: Alt+Down lists the filters too, and a click
    // chooses one.
    input::chord(&native, &[Key::Alt], Key::DownArrow);
    host.layout(564, 384);
    let row = history_row(&host, HISTORY[0]).expect("Alt+Down lists the recent filters");
    input::click(&native, &row);
    assert_eq!(line(), "*.txt");
    assert_eq!(mode(), "Masks");
    assert_eq!(case(), "false");
    assert!(applies.borrow().is_empty(), "choosing applies nothing");
    modeless::click(&native, "Apply filter");
    assert_eq!(
        applies.borrow().as_slice(),
        [(true, 0, "*.txt".to_owned(), false)]
    );
}

/// Escape closes the list and keeps the dialog and its draft; the next Escape closes
/// the dialog.
#[test]
fn escape_closes_the_history_list_before_the_dialog() {
    let host = filter_host();
    open(&host, 0, 0);
    input::key(&host.native, Key::DownArrow);
    host.layout(564, 384);
    assert!(
        history_row(&host, HISTORY[0]).is_some(),
        "Down lists the filters"
    );
    input::key(&host.native, Key::Escape);
    host.layout(564, 384);
    assert!(
        history_row(&host, HISTORY[0]).is_none(),
        "Escape closes the list"
    );
    assert!(host.is_open(), "the first Escape keeps the dialog");
    assert_eq!(
        value_of(&host, AccessibleRole::TextInput, "File filter expression"),
        "*.old"
    );
    input::key(&host.native, Key::Escape);
    assert!(!host.is_open(), "the second Escape closes the dialog");
}

/// With 32 px fonts the form fits: at its default size the mode, the edit line and the
/// footer are unclipped and the history list lies inside the window; at the minimum
/// size the dismissal stays reachable and Escape closes the form.
#[test]
fn the_form_and_its_history_list_fit_with_32_px_fonts() {
    let host = filter_host();
    let presentation = host.main.global::<PanelFilterPresentation>();
    for density in [0, 1] {
        host.apply_preferences(0, density, "Segoe UI", 32, 32);
        presentation.set_model(model());
        presentation.set_token(format!("filter-32px-{density}").into());
        host.draw(564, 384, &format!("filter-32px-{density}"));
        assert!(host.is_open());
        form_inside(&host, AccessibleRole::Combobox, "Filter mode");
        focus_line(&host, 564, 384);
        assert_shared_edit_line(&host, true);
        // A glyph-only action still has its full accessible name at this size.
        for label in ["Help", "Turn off filter", "Apply filter", "Cancel"] {
            form_inside(&host, AccessibleRole::Button, label);
        }
        input::key(&host.native, Key::DownArrow);
        host.draw(564, 384, &format!("filter-32px-history-{density}"));
        for label in HISTORY {
            let row = history_row(&host, label).unwrap_or_else(|| panic!("{label} is listed"));
            let (left, top, right, bottom) = bounds(&row);
            assert!(
                left >= -0.5 && top >= -0.5 && right <= 564.5 && bottom <= 384.5,
                "{label} lies inside the window: {left}, {top}, {right}, {bottom}"
            );
        }
        input::key(&host.native, Key::Escape);
        host.draw(328, 208, &format!("filter-32px-minimum-{density}"));
        form_inside(&host, AccessibleRole::Button, "Cancel");
        input::key(&host.native, Key::Escape);
        assert!(
            !host.is_open(),
            "the minimum form accepts Escape at 32 px fonts"
        );
    }
}

#[test]
fn applied_filter_indicator_and_open_action_belong_to_each_panel_even_when_compact() {
    let windows = platform();
    let window = MainWindow::new().unwrap();
    window.invoke_apply_fonts("Segoe UI".into(), 12, 15);
    window.show().unwrap();
    let native = windows.borrow().last().unwrap().clone();
    let opened = Rc::new(RefCell::new(Vec::new()));
    let out = opened.clone();
    window.on_open_panel_filter(move |pane| out.borrow_mut().push(pane));
    for scheme in [0, 17] {
        for density in [0, 1] {
            window.invoke_apply_preferences(scheme, density);
            window.set_left_filter_label("Filter: *.rs".into());
            window.set_right_filter_label("".into());
            modeless::draw(
                &native,
                1280,
                720,
                &format!("filter-indicators-{scheme}-{density}"),
            );
            assert_eq!(
                property(
                    &native,
                    AccessibleRole::Button,
                    "Left panel filter",
                    AccessibleStringProperty::Checked
                ),
                "true"
            );
            assert_eq!(
                property(
                    &native,
                    AccessibleRole::Button,
                    "Right panel filter",
                    AccessibleStringProperty::Checked
                ),
                "false"
            );
            for (pane, label) in [(0, "Left panel filter"), (1, "Right panel filter")] {
                inside(&native, AccessibleRole::Button, label);
                modeless::click(&native, label);
                assert_eq!(opened.borrow().last(), Some(&pane));
                window.set_active_pane(pane);
                modeless::draw(
                    &native,
                    320,
                    200,
                    &format!("filter-indicator-compact-{scheme}-{density}-{pane}"),
                );
                inside(&native, AccessibleRole::Button, label);
                modeless::click(&native, label);
                assert_eq!(opened.borrow().last(), Some(&pane));
                modeless::draw(&native, 1280, 720, "filter-indicator-restored");
            }
            window.set_left_filter_label("".into());
            window.set_right_filter_label("Filter: expression kind = file".into());
            assert_eq!(
                property(
                    &native,
                    AccessibleRole::Button,
                    "Left panel filter",
                    AccessibleStringProperty::Checked
                ),
                "false"
            );
            assert_eq!(
                property(
                    &native,
                    AccessibleRole::Button,
                    "Right panel filter",
                    AccessibleStringProperty::Checked
                ),
                "true"
            );
        }
    }
    window.hide().unwrap();
}

fn help_text(item: ItemRc) -> Option<ItemRc> {
    let text = item
        .downcast::<SimpleText>()
        .map(|text| text.as_pin_ref().text())
        .or_else(|| {
            item.downcast::<ComplexText>()
                .map(|text| text.as_pin_ref().text())
        });
    if text.is_some_and(|text| text.contains("EXPRESSION")) {
        return Some(item);
    }
    let mut child = item.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        if let Some(found) = help_text(item) {
            return Some(found);
        }
    }
    None
}

#[test]
fn expression_help_wraps_and_scrolls_to_the_end_without_losing_close() {
    let windows = platform();
    for scheme in [0, 17] {
        for density in [0, 1] {
            for (width, height) in [(740, 600), (320, 200)] {
                let window = HelpWindow::new().unwrap();
                window.invoke_apply_preferences(scheme, density, "Segoe UI".into(), 12, 15);
                window.set_topic(1);
                let weak = window.as_weak();
                window.on_request_dismiss(move || weak.upgrade().unwrap().hide().unwrap());
                window.show().unwrap();
                let native = windows.borrow().last().unwrap().clone();
                modeless::draw(
                    &native,
                    width,
                    height,
                    &format!("filter-help-start-{scheme}-{density}"),
                );
                inside(&native, AccessibleRole::Button, "Close");
                let root = ItemRc::new_root(WindowInner::from_pub(window.window()).component());
                let text = help_text(root).unwrap();
                let start = text.map_to_native_window(text.geometry().origin);
                let mut parent = text.parent_item(ParentItemTraversalMode::StopAtPopups);
                let clip = loop {
                    let item = parent.expect("Filter help text must have a scroll viewport");
                    if item.downcast::<Flickable>().is_some() {
                        break item;
                    }
                    parent = item.parent_item(ParentItemTraversalMode::StopAtPopups);
                };
                let clip_at = clip.map_to_native_window(clip.geometry().origin);
                assert!(
                    text.geometry().width() <= clip.geometry().width(),
                    "Help text must wrap to its viewport"
                );
                native
                    .window()
                    .dispatch_event(WindowEvent::PointerScrolled {
                        position: slint::LogicalPosition::new(clip_at.x + 4.0, clip_at.y + 4.0),
                        delta_x: 0.0,
                        delta_y: -100_000.0,
                    });
                modeless::draw(
                    &native,
                    width,
                    height,
                    &format!("filter-help-end-{scheme}-{density}"),
                );
                let end = text.map_to_native_window(text.geometry().origin);
                assert!(
                    end.y < start.y,
                    "Expression help must scroll beyond its first page"
                );
                assert!(
                    end.y + text.geometry().height() <= clip_at.y + clip.geometry().height() + 1.0,
                    "The last help paragraph must be reachable"
                );
                inside(&native, AccessibleRole::Button, "Close");
                input::key(&native, Key::Escape);
                assert!(!window.window().is_visible());
            }
        }
    }
}
