#[path = "support/bitmap.rs"]
mod bitmap;
use crate::support::ui;
use i_slint_core::items::{AccessibleRole, ComplexText, SimpleText};
use midnight_ui::{ComparatorOptionsView, EditorOptionsView};
use slint::{
    ComponentHandle, LogicalPosition, ModelRc, SharedString, VecModel,
    platform::{Key, PointerEventButton, WindowEvent},
};
use std::{cell::RefCell, ops::ControlFlow, rc::Rc};

fn point(test: &ui::TestUi, label: &str, role: AccessibleRole) -> LogicalPosition {
    let item = ui::popup_item(&test.window, label, role);
    let rect = item.geometry();
    let origin = item.map_to_native_window(rect.origin);
    LogicalPosition::new(
        origin.x + rect.width() / 2.0,
        origin.y + rect.height() / 2.0,
    )
}

fn move_pointer(test: &mut ui::TestUi, position: LogicalPosition) {
    test.window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    test.draw();
}

fn press(test: &mut ui::TestUi, position: LogicalPosition) {
    move_pointer(test, position);
    ui::pointer_button(&test.window, position, PointerEventButton::Left, true);
    test.draw();
}

fn release(test: &mut ui::TestUi, position: LogicalPosition) {
    ui::pointer_button(&test.window, position, PointerEventButton::Left, false);
    test.draw();
}

fn exercise_rule_drag(topic: i32, rule: &str) {
    let mut test = ui::TestUi::new();
    let window = test.window.clone_strong();
    let labels: ModelRc<SharedString> = ModelRc::new(VecModel::from(
        ["First", "Second", "Third", "Fallback"]
            .map(SharedString::from)
            .to_vec(),
    ));
    let calls = Rc::new(RefCell::new(Vec::new()));
    let recorded = calls.clone();
    let on_drop = move |from, to| recorded.borrow_mut().push((from, to));
    let selections = Rc::new(RefCell::new(Vec::new()));
    let selected = selections.clone();
    let on_select = move |index| selected.borrow_mut().push(index);
    if topic == 4 {
        let view = window.global::<EditorOptionsView>();
        view.set_labels(labels);
        view.set_rule_count(3);
        view.set_selected(0);
        view.on_reorder(on_drop);
        view.on_select(on_select);
    } else {
        let view = window.global::<ComparatorOptionsView>();
        view.set_ready(true);
        view.set_labels(labels);
        view.set_rule_count(3);
        view.set_selected(0);
        view.on_reorder(on_drop);
        view.on_select(on_select);
    }
    test.window.invoke_show_options();
    test.window.set_options_topic_index(topic);
    test.draw();
    test.draw();
    let row = AccessibleRole::ListItem;
    let button = AccessibleRole::Button;
    let start = point(&test, "Reorder 1. First", button);
    let end = point(&test, "3. Third", row);
    let first_y = point(&test, "1. First", row).y;
    let fixed = point(&test, "Fallback", row);
    assert!(ui::try_popup_item(&window, "Reorder Fallback", button).is_none());
    let remove = point(&test, &format!("Remove {rule}"), button);
    let glyph_is_red = (-8..=8).any(|dy| {
        (-8..=8).any(|dx| {
            let p = test.pixels
                [(remove.y as i32 + dy) as usize * test.width + (remove.x as i32 + dx) as usize];
            p.r.saturating_sub(p.g) > 25 && p.r.saturating_sub(p.b) > 20
        })
    });
    assert!(glyph_is_red, "the remove glyph uses the theme's error red");
    bitmap::snapshot(
        &test.pixels,
        test.width,
        test.height,
        &format!("{rule}-actions"),
    );
    press(&mut test, start);
    move_pointer(&mut test, end);
    assert_eq!(point(&test, "3. First", row).y, end.y);
    assert_eq!(point(&test, "1. Second", row).y, first_y);
    assert_eq!(point(&test, "Fallback", row), fixed);
    assert!(calls.borrow().is_empty());
    bitmap::snapshot(
        &test.pixels,
        test.width,
        test.height,
        &format!("{rule}-drag"),
    );
    ui::key(&window, Key::Escape);
    release(&mut test, end);
    assert!(test.window.get_options_open());
    assert_eq!(point(&test, "1. First", row).y, first_y);
    assert!(calls.borrow().is_empty());

    let second = point(&test, "Reorder 2. Second", button);
    press(&mut test, second);
    move_pointer(&mut test, end);
    move_pointer(&mut test, second);
    release(&mut test, second);
    assert_eq!(*selections.borrow(), [1]);
    assert!(calls.borrow().is_empty());

    press(&mut test, start);
    move_pointer(&mut test, end);
    release(&mut test, LogicalPosition::new(start.x, first_y - 40.0));
    assert!(calls.borrow().is_empty());
    press(&mut test, start);
    move_pointer(&mut test, end);
    if topic == 4 {
        window
            .global::<EditorOptionsView>()
            .set_revision("changed".into());
    } else {
        window
            .global::<ComparatorOptionsView>()
            .set_rule_revision("changed".into());
    }
    release(&mut test, end);
    assert!(calls.borrow().is_empty());

    press(&mut test, start);
    move_pointer(&mut test, end);
    release(&mut test, end);
    assert_eq!(*calls.borrow(), [(0, 2)]);

    test.resize(320, 600);
    window.invoke_apply_preferences(0, 1);
    window.invoke_apply_fonts("".into(), 32, 32);
    test.draw();
    let item = ui::popup_item(&window, "1. First", row);
    let caption = item
        .visit_descendants(|child| {
            if child.is_visible()
                && (child.downcast::<SimpleText>().is_some()
                    || child.downcast::<ComplexText>().is_some())
                && ui::visible_text_values(child.clone())
                    .iter()
                    .any(|text| text == "1. First")
            {
                ControlFlow::Break(child.clone())
            } else {
                ControlFlow::Continue(())
            }
        })
        .expect("the selected rule renders its caption");
    let rect = caption.geometry();
    let top = caption.map_to_native_window(rect.origin).y;
    assert!(
        rect.width() >= 4.0 * 32.0,
        "the selected rule keeps a readable caption"
    );
    for action in ["Move", "Duplicate", "Remove"] {
        let label = if action == "Move" {
            format!("Move {rule} down")
        } else {
            format!("{action} {rule}")
        };
        let control = ui::popup_item(&window, &label, button);
        let area = control.geometry();
        let at = control.map_to_native_window(area.origin);
        assert!(
            at.y >= top + rect.height() - 1.0,
            "{label} clears the caption"
        );
        assert!(
            area.width() >= 40.0 && area.height() >= 40.0,
            "{label} keeps its touch target"
        );
    }
}

#[test]
fn editors_preview_a_grip_move_and_keep_the_fallback_fixed() {
    exercise_rule_drag(4, "editor rule");
}

#[test]
fn comparators_preview_a_grip_move_and_keep_the_fallback_fixed() {
    exercise_rule_drag(10, "comparator rule");
}

#[test]
fn holding_a_rule_grip_at_the_lower_edge_reaches_rules_beyond_the_viewport() {
    let (mut test, clock) = ui::TestUi::with_virtual_clock();
    let window = test.window.clone_strong();
    let view = window.global::<EditorOptionsView>();
    let mut labels: Vec<SharedString> = (0..15).map(|i| format!("Rule {i}").into()).collect();
    labels.push("Fallback".into());
    view.set_labels(ModelRc::new(VecModel::from(labels)));
    view.set_rule_count(15);
    view.set_selected(0);
    let drops = Rc::new(RefCell::new(Vec::new()));
    let recorded = drops.clone();
    view.on_reorder(move |from, to| recorded.borrow_mut().push((from, to)));
    window.invoke_show_options();
    window.set_options_topic_index(4);
    test.draw();
    let start = point(&test, "Reorder 1. Rule 0", AccessibleRole::Button);
    let row = ui::popup_item(&window, "4. Rule 3", AccessibleRole::ListItem);
    let rect = row.geometry();
    let at = row.map_to_native_window(rect.origin);
    let edge = LogicalPosition::new(start.x, at.y + rect.height() - 3.0);
    press(&mut test, start);
    move_pointer(&mut test, edge);
    for _ in 0..12 {
        ui::advance(&clock, std::time::Duration::from_millis(40));
        test.draw();
    }
    assert!(drops.borrow().is_empty());
    release(&mut test, edge);
    assert!(matches!(drops.borrow().as_slice(), [(0, 4..=14)]));
}
