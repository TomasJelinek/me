//! Settings pages fit a narrow viewport; actions remain inside their real clips.
#[path = "support/render.rs"]
mod render;
use crate::support::ui;

use i_slint_core::{
    item_tree::{ItemRc, ParentItemTraversalMode},
    items::{AccessibleRole, ComplexText, Flickable, SimpleText},
    layout::Orientation,
};
use midnight_ui::{
    ColorOptionsView, EditorOptionsDraft, EditorOptionsView, KeyboardEditorView, ShortcutCommandRow,
};
use slint::{
    ComponentHandle,
    platform::{Key, WindowAdapter, WindowEvent},
};
use std::{cell::RefCell, rc::Rc};

fn bounds(item: &ItemRc) -> (f32, f32, f32, f32) {
    let rect = item.geometry();
    let origin = item.map_to_native_window(rect.origin);
    (
        origin.x,
        origin.y,
        origin.x + rect.width(),
        origin.y + rect.height(),
    )
}

fn scroll_parent(item: &ItemRc) -> ItemRc {
    let mut parent = item.parent_item(ParentItemTraversalMode::StopAtPopups);
    loop {
        let item = parent.expect("settings control must have a scrolling viewport");
        if item.downcast::<Flickable>().is_some() {
            return item;
        }
        parent = item.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
}

#[track_caller]
fn inside_clips(item: &ItemRc, width: usize, height: usize) {
    let area = bounds(item);
    assert!(
        area.0 >= 0.0
            && area.1 >= 0.0
            && area.2 <= width as f32 + 1.0
            && area.3 <= height as f32 + 1.0,
        "control outside window: {area:?}"
    );
    let mut parent = item.parent_item(ParentItemTraversalMode::StopAtPopups);
    while let Some(item) = parent {
        if item.downcast::<Flickable>().is_some() {
            let clip = bounds(&item);
            assert!(
                area.0 >= clip.0 - 1.0
                    && area.1 >= clip.1 - 1.0
                    && area.2 <= clip.2 + 1.0
                    && area.3 <= clip.3 + 1.0,
                "control {area:?} is clipped by its scrolling ancestor {clip:?}"
            );
        }
        parent = item.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
}

#[test]
fn options_navigation_grows_with_its_labels_and_keeps_selected_captions_unclipped() {
    fn caption(item: ItemRc) -> Option<ItemRc> {
        if item.downcast::<SimpleText>().is_some() || item.downcast::<ComplexText>().is_some() {
            return Some(item);
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            child = item.next_sibling();
            if let Some(found) = caption(item) {
                return Some(found);
            }
        }
        None
    }

    let mut test = ui::TestUi::new();
    test.resize(1600, 1050);
    test.window.invoke_show_options();
    let mut previous_width = 0.0;
    for (density, family, font) in [
        (0, "", 12),
        (0, "", 16),
        (0, "", 24),
        (1, "", 24),
        (0, "monospace", 24),
    ] {
        test.window.invoke_apply_preferences(0, density);
        test.window.invoke_apply_fonts(family.into(), font, font);
        let mut navigation_width: Option<f32> = None;
        for (topic, label) in [
            (0, "General"),
            (1, "Appearance"),
            (3, "Keyboard"),
            (4, "Editors"),
            (5, "Plugins"),
            (6, "Previews"),
            (7, "Archives"),
            (8, "Colors"),
            (9, "Custom Commands"),
        ] {
            test.window.set_options_topic_index(topic);
            for _ in 0..3 {
                test.draw();
            }
            let row = ui::popup_item(&test.window, label, AccessibleRole::Button);
            let text = caption(row.clone()).expect("topic button's actual painted caption");
            let adapter: Rc<dyn WindowAdapter> = test.native.clone();
            let required = text.borrow().as_ref().layout_info(
                Orientation::Horizontal,
                text.geometry().height(),
                &adapter,
                &text,
            );
            assert!(
                text.geometry().width() + 0.5 >= required.preferred,
                "{label} is elided: density={density}, family={family}, font={font}, \
                 available={}, required={}",
                text.geometry().width(),
                required.preferred
            );
            inside_clips(&row, test.width, test.height);
            let width = row.geometry().width();
            if let Some(previous) = navigation_width {
                assert!(
                    (previous - width).abs() < 0.5,
                    "selection must not resize navigation"
                );
            }
            navigation_width = Some(width);
        }
        let width = navigation_width.unwrap();
        if density == 0 && family.is_empty() {
            assert!(
                width > previous_width,
                "larger font must grow the navigation"
            );
            previous_width = width;
        }
        render::snapshot(
            &test,
            &format!("options-navigation-{density}-{family}-{font}"),
        );
    }
    test.resize(960, 520);
    test.window.set_options_topic_index(0);
    test.draw();
    test.window.set_options_topic_index(9);
    for _ in 0..3 {
        test.draw();
    }
    inside_clips(
        &ui::popup_item(&test.window, "Custom Commands", AccessibleRole::Button),
        960,
        520,
    );
    test.window.invoke_apply_fonts("".into(), 32, 32);
    test.draw();
    ui::popup_item(&test.window, "Options topic", AccessibleRole::Combobox);
    inside_clips(
        &ui::popup_item(&test.window, "Cancel", AccessibleRole::Button),
        960,
        520,
    );
}

#[test]
fn narrow_options_keep_slider_values_and_cache_action_clear_of_the_scrollbar() {
    fn find_value(item: &ItemRc, value: &str) -> Option<ItemRc> {
        let text = item
            .downcast::<ComplexText>()
            .map(|text| text.as_pin_ref().text())
            .or_else(|| {
                item.downcast::<SimpleText>()
                    .map(|text| text.as_pin_ref().text())
            });
        if text.is_some_and(|text| text.as_str() == value) {
            return Some(item.clone());
        }
        let mut child = item.first_child();
        while let Some(next) = child {
            if let Some(found) = find_value(&next, value) {
                return Some(found);
            }
            child = next.next_sibling();
        }
        None
    }

    let mut test = ui::TestUi::new();
    test.window.invoke_apply_fonts("".into(), 32, 32);
    test.window.invoke_apply_preferences(0, 1);
    test.window.set_scroll_glide_index(1);
    test.window.set_wheel_speed_index(4);
    test.window.set_thumbnail_size(512);
    test.resize(320, 600);
    test.window.invoke_show_options();
    for (topic, label, value) in [
        (1, "Scrolling glide", "Very short"),
        (1, "Scrolling speed", "Very fast"),
        (6, "Thumbnail size", "512 px"),
    ] {
        test.window.set_options_topic_index(topic);
        for height in [600, 200] {
            test.resize(320, height);
            let slider = ui::popup_item(&test.window, label, AccessibleRole::Slider);
            let viewport = scroll_parent(&slider);
            let right = bounds(&viewport).2 - 14.0;
            let caption = find_value(&viewport, value).expect("painted slider value");
            let (left, _, end, _) = bounds(&caption);
            assert!(slider.geometry().width() >= 79.0, "{label}");
            assert!(
                left >= bounds(&slider).2 + 7.0 && end <= right + 1.0,
                "{label}"
            );
            if topic == 6 {
                let clear = ui::popup_item(
                    &test.window,
                    "Clear thumbnail cache",
                    AccessibleRole::Button,
                );
                assert!(bounds(&clear).2 <= right + 1.0);
            }
        }
    }
}

#[test]
fn every_options_page_keeps_cancel_inside_its_clips_at_the_minimum_size() {
    let mut test = ui::TestUi::new();
    for (density, font) in [(0, 11), (1, 32)] {
        test.window.invoke_apply_preferences(0, density);
        test.window.invoke_apply_fonts("".into(), font, font);
        test.resize(320, 200);
        test.window.invoke_show_options();
        for topic in [0, 1, 3, 4, 5, 6, 7, 8, 9] {
            test.window.set_options_topic_index(topic);
            test.draw();
            inside_clips(
                &ui::popup_item(&test.window, "Cancel", AccessibleRole::Button),
                320,
                200,
            );
            render::snapshot(
                &test,
                &format!("settings-reflow-{topic}-{density}-{font}-320"),
            );
        }
        ui::key(&test.window, Key::Escape);
    }
}

#[test]
fn narrow_appearance_uses_vertical_scrolling_and_its_theme_picker_remains_interactive() {
    let mut test = ui::TestUi::new();
    let changed = Rc::new(RefCell::new(Vec::new()));
    let captured = changed.clone();
    test.window
        .on_preferences_changed(move |theme, density, field| {
            captured.borrow_mut().push((theme, density, field));
        });
    test.window.invoke_apply_fonts("".into(), 32, 32);
    test.window.invoke_apply_preferences(0, 1);
    test.resize(320, 600);
    test.window.invoke_show_options();
    test.window.set_options_topic_index(1);
    for _ in 0..3 {
        test.draw();
    }
    let picker = ui::popup_item(&test.window, "Dark theme", AccessibleRole::Combobox);
    let viewport = scroll_parent(&picker);
    let clip = bounds(&viewport);
    let content_width = viewport
        .downcast::<Flickable>()
        .unwrap()
        .as_pin_ref()
        .content_width()
        .get();
    assert!(
        content_width <= clip.2 - clip.0 + 1.0,
        "Appearance must reflow instead of imposing a horizontal canvas: {content_width}, {clip:?}"
    );
    let area = bounds(&picker);
    test.window
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(clip.0 + 4.0, clip.1 + 4.0),
            delta_x: 0.0,
            delta_y: (area.1 - clip.1).min(0.0),
        });
    test.draw();
    inside_clips(&picker, 320, 600);
    ui::click_popup(&test.window, "Dark theme", AccessibleRole::Combobox);
    ui::key(&test.window, Key::DownArrow);
    ui::key(&test.window, Key::Return);
    assert!(
        !changed.borrow().is_empty(),
        "the visible picker must still accept input"
    );
    render::snapshot(&test, "settings-appearance-reflow-320-font32");
}

#[test]
fn application_icon_preview_is_centered_on_the_picker_in_both_layouts() {
    let mut test = ui::TestUi::new();
    test.window.invoke_show_options();
    test.window.set_options_topic_index(1);
    for (width, height, density, font) in [
        (1340, 820, 0, 12),
        (720, 560, 1, 15),
        (640, 520, 0, 12),
        (320, 600, 1, 32),
    ] {
        test.window.invoke_apply_preferences(0, density);
        test.window.invoke_apply_fonts("".into(), font, font);
        test.set_size(width, height);
        test.layout();
        let picker = ui::popup_item(&test.window, "Application icon", AccessibleRole::Combobox);
        let preview = ui::popup_item(
            &test.window,
            "Harvest Navigator icon preview",
            AccessibleRole::Image,
        );
        let field = bounds(&picker);
        let icon = bounds(&preview);
        let cancel = ui::popup_item(&test.window, "Cancel", AccessibleRole::Button);
        let right = bounds(&cancel).2;
        assert!(
            (icon.2 - right).abs() <= 1.0,
            "{width}x{height}, font {font}: preview {icon:?}, footer right {right}"
        );
        assert!(
            ((field.1 + field.3) - (icon.1 + icon.3)).abs() <= 2.0
                && (icon.0 - field.2 - 8.0).abs() <= 1.0,
            "{width}x{height}, font {font}: picker {field:?}, preview {icon:?}"
        );
    }
}

#[test]
fn restore_shortcuts_reveals_both_answers_and_the_next_page_starts_at_the_top() {
    let mut test = ui::TestUi::new();
    test.window.invoke_apply_preferences(0, 1);
    test.resize(320, 200);
    test.window.invoke_show_options();
    let button = AccessibleRole::Button;
    for font in [15, 32] {
        test.window.invoke_apply_fonts("".into(), font, font);
        test.window.set_options_topic_index(3);
        test.draw();
        let restore = ui::popup_item(&test.window, "Restore all defaults", button);
        let clip = bounds(&scroll_parent(&restore));
        test.window
            .window()
            .dispatch_event(WindowEvent::PointerScrolled {
                position: slint::LogicalPosition::new(clip.0 + 4.0, clip.1 + 4.0),
                delta_x: 0.0,
                delta_y: -10_000.0,
            });
        test.draw();
        inside_clips(&restore, 320, 200);
        ui::click_popup(&test.window, "Restore all defaults", button);
        test.draw();
        test.layout();
        for label in ["Keep custom shortcuts", "Reset all shortcuts"] {
            inside_clips(&ui::popup_item(&test.window, label, button), 320, 200);
        }
        test.resize(1180, 840);
        test.layout();
        test.resize(320, 200);
        test.layout();
        for label in ["Keep custom shortcuts", "Reset all shortcuts"] {
            inside_clips(&ui::popup_item(&test.window, label, button), 320, 200);
        }
        let question = ui::popup_item(
            &test.window,
            "Replace all custom shortcuts with the defaults?",
            AccessibleRole::Text,
        );
        let message = scroll_parent(&question);
        inside_clips(&message, 320, 200);
        assert!(message.geometry().height() >= font as f32);
        render::snapshot(&test, &format!("keyboard-reset-font{font}"));
        ui::key(&test.window, Key::Return);
        test.draw();
        assert!(ui::try_popup_item(&test.window, "Reset all shortcuts", button).is_none());
        inside_clips(&restore, 320, 200);

        test.options_topic(6);
        test.layout();
        let first = ui::popup_item(
            &test.window,
            "Show image and video previews",
            AccessibleRole::Checkbox,
        );
        assert!((bounds(&first).1 - bounds(&scroll_parent(&first)).1).abs() <= 1.0);
    }
}

#[test]
fn empty_command_list_reserves_enough_height_for_wrapped_text() {
    let mut test = ui::TestUi::new();
    test.resize(320, 600);
    test.window.invoke_apply_preferences(0, 1);
    test.window.invoke_apply_fonts("".into(), 32, 32);
    test.window.invoke_show_options();
    test.window.set_options_topic_index(3);
    test.window
        .global::<KeyboardEditorView>()
        .set_commands(Default::default());
    test.layout();
    let empty = ui::popup_item(&test.window, "No matching commands", AccessibleRole::Text);
    let adapter: Rc<dyn WindowAdapter> = test.native.clone();
    let required = empty.borrow().as_ref().layout_info(
        Orientation::Vertical,
        empty.geometry().width(),
        &adapter,
        &empty,
    );
    assert!(empty.geometry().height() + 0.5 >= required.preferred);
    inside_clips(&empty, test.width, test.height);
}

#[test]
fn editor_resize_preserves_the_field_instance_its_caret_and_the_complete_draft() {
    let mut test = ui::TestUi::new();
    let window = test.window.clone_strong();
    let editor = window.global::<EditorOptionsView>();
    editor.set_draft(EditorOptionsDraft {
        executable: "ABC".into(),
        arguments: "[\"文档 two words\",\"\"]".into(),
        use_default: false,
        ..Default::default()
    });
    test.window.invoke_show_options();
    test.window.set_options_topic_index(4);
    test.draw();
    ui::click_popup(&test.window, "Editor executable", AccessibleRole::TextInput);
    ui::key(&test.window, Key::Home);
    ui::key(&test.window, Key::RightArrow);
    test.resize(320, 600);
    ui::key(&test.window, "X");
    assert_eq!(
        editor.get_draft().executable.as_str(),
        "AXBC",
        "reflow must preserve the caret in the existing field"
    );
    assert_eq!(
        editor.get_draft().arguments.as_str(),
        "[\"文档 two words\",\"\"]"
    );
    test.resize(1340, 820);
    ui::key(&test.window, "Y");
    assert_eq!(editor.get_draft().executable.as_str(), "AXYBC");
}

#[test]
fn argument_lists_reserve_space_for_their_actual_rows_up_to_a_practical_cap() {
    let mut test = ui::TestUi::new();
    let window = test.window.clone_strong();
    let editor = window.global::<EditorOptionsView>();
    editor.set_draft(EditorOptionsDraft {
        use_default: false,
        ..Default::default()
    });
    test.window.invoke_show_options();
    test.window.set_options_topic_index(4);
    for count in [1, 2, 20] {
        editor.set_argument_rows(slint::ModelRc::new(slint::VecModel::from(
            (0..count)
                .map(|index| format!("Argument {index}").into())
                .collect::<Vec<slint::SharedString>>(),
        )));
        for _ in 0..3 {
            test.draw();
        }
        let row = ui::popup_item(&test.window, "Editor argument 1", AccessibleRole::ListItem);
        let viewport = scroll_parent(&row);
        assert!(
            viewport.geometry().height() <= row.geometry().height() * count.min(4) as f32 + 4.0,
            "a short argument list must not reserve unused rows"
        );
        render::snapshot(&test, &format!("settings-arguments-{count}-rows"));
    }

    test.window.invoke_apply_preferences(0, 1);
    test.window.invoke_apply_fonts("".into(), 32, 32);
    test.resize(320, 600);
    let button = AccessibleRole::Button;
    let grip = bounds(&ui::popup_item(&test.window, "Drag argument 1", button));
    let field = bounds(&ui::popup_item(
        &test.window,
        "Editor argument 1",
        AccessibleRole::TextInput,
    ));
    let remove = bounds(&ui::popup_item(&test.window, "Remove argument 1", button));
    let row = bounds(&ui::popup_item(
        &test.window,
        "Editor argument 1",
        AccessibleRole::ListItem,
    ));
    assert!(grip.2 <= field.0 && field.2 - field.0 >= 48.0 && field.2 <= remove.0);
    for label in [
        "Move argument 1 up",
        "Move argument 1 down",
        "Duplicate argument 1",
    ] {
        let icon = bounds(&ui::popup_item(&test.window, label, button));
        assert!(
            icon.0 >= row.0
                && icon.2 <= row.2 + 1.0
                && icon.1 >= field.3 - 1.0
                && icon.3 <= row.3 + 1.0,
            "{label} must fit below the field at the largest UI font: field {field:?}, icon {icon:?}, row {row:?}"
        );
    }
}

#[test]
fn a_single_keyboard_search_result_has_a_complete_row_inside_its_border() {
    let mut test = ui::TestUi::new();
    let window = test.window.clone_strong();
    let keyboard = window.global::<KeyboardEditorView>();
    keyboard.set_commands(slint::ModelRc::new(slint::VecModel::from(vec![
        ShortcutCommandRow {
            id: "files.rename".into(),
            label: "Only matching command".into(),
            selected: true,
            ..Default::default()
        },
    ])));
    test.window.invoke_show_options();
    test.window.set_options_topic_index(3);
    for _ in 0..3 {
        test.draw();
    }
    let row = ui::popup_item(
        &test.window,
        "Only matching command",
        AccessibleRole::ListItem,
    );
    let viewport = scroll_parent(&row);
    assert!(
        viewport.geometry().height() >= row.geometry().height(),
        "the catalog border must not subtract space from the only result row"
    );
}

#[test]
fn increasing_the_font_keeps_the_selected_keyboard_command_inside_the_catalog() {
    let mut test = ui::TestUi::new();
    let window = test.window.clone_strong();
    let keyboard = window.global::<KeyboardEditorView>();
    keyboard.set_commands(slint::ModelRc::new(slint::VecModel::from(
        (0..20)
            .map(|index| ShortcutCommandRow {
                id: format!("command-{index}").into(),
                label: format!("Command {index}").into(),
                selected: index == 7,
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    )));
    test.window.invoke_show_options();
    test.window.set_options_topic_index(3);
    test.draw();
    keyboard.set_selected_row(7);
    for _ in 0..3 {
        test.draw();
    }
    test.window.invoke_apply_fonts("".into(), 32, 32);
    for _ in 0..3 {
        test.draw();
    }
    let row = ui::popup_item(&test.window, "Command 7", AccessibleRole::ListItem);
    let area = bounds(&row);
    let viewport = bounds(&scroll_parent(&row));
    assert!(
        area.1 >= viewport.1 - 1.0 && area.3 <= viewport.3 + 1.0,
        "font preview must keep the selected command visible: {area:?}, {viewport:?}"
    );
}

#[test]
fn empty_color_rules_show_the_whole_wrapped_instruction_at_large_font() {
    let mut test = ui::TestUi::new();
    test.window
        .global::<ColorOptionsView>()
        .set_labels(Default::default());
    test.window.invoke_apply_fonts("".into(), 32, 32);
    test.resize(320, 600);
    test.window.invoke_show_options();
    test.window.set_options_topic_index(8);
    for _ in 0..3 {
        test.draw();
    }
    let message = ui::popup_item(
        &test.window,
        "No rules. Add a rule to choose filename colors.",
        AccessibleRole::Text,
    );
    assert!(
        message.geometry().height() >= 64.0,
        "the empty instruction wraps to multiple lines and cannot fit one control row"
    );
    render::snapshot(&test, "settings-empty-colors-320-font32");
}

#[test]
fn wrapping_checkbox_preserves_a_full_touch_target_and_keyboard_toggle() {
    let mut test = ui::TestUi::new();
    let toggles = Rc::new(RefCell::new(Vec::new()));
    let captured = toggles.clone();
    test.window
        .on_sizes_format_changed(move |checked| captured.borrow_mut().push(checked));
    test.window.invoke_apply_preferences(0, 1);
    test.window.invoke_show_options();
    test.window.set_options_topic_index(0);
    for _ in 0..3 {
        test.draw();
    }
    let checkbox = ui::popup_item(
        &test.window,
        "Always show file sizes in bytes",
        AccessibleRole::Checkbox,
    );
    assert!(
        checkbox.geometry().height() >= 40.0,
        "the native checkbox hit target must fill the touch row"
    );
    let area = bounds(&checkbox);
    ui::click(&test.window, (area.0 + area.2) / 2.0, area.3 - 2.0);
    assert_eq!(toggles.borrow().as_slice(), &[true]);
    ui::key(&test.window, Key::Space);
    assert_eq!(toggles.borrow().as_slice(), &[true, false]);
}

#[test]
fn keyboard_fields_align_with_action_buttons_at_desktop_touch_and_large_fonts() {
    let mut test = ui::TestUi::new();
    test.resize(1640, 1280);
    let window = test.window.clone_strong();
    let keyboard = window.global::<KeyboardEditorView>();
    keyboard.set_selected_label("Rename focused item".into());
    keyboard.set_aliases(slint::ModelRc::new(slint::VecModel::from(vec![
        "F2".into(),
    ])));
    keyboard.set_can_assign(true);
    test.window.invoke_show_options();
    test.window.set_options_topic_index(3);
    let mut horizontal_cases = 0;
    let mut stacked_cases = 0;
    for (density, font) in [(0, 12), (1, 12), (0, 24), (1, 24), (0, 32)] {
        test.window.invoke_apply_preferences(0, density);
        test.window.invoke_apply_fonts("".into(), font, font);
        test.draw();
        if matches!((density, font), (0, 12) | (1, 12) | (0, 32)) {
            render::snapshot(
                &test,
                &format!("keyboard-alignment-density-{density}-font-{font}"),
            );
        }
        let picker = ui::popup_item(
            &test.window,
            "Shortcuts for selected command",
            AccessibleRole::Combobox,
        );
        let capture = ui::popup_item(
            &test.window,
            "Press shortcut keys",
            AccessibleRole::TextInput,
        );
        let remove = ui::popup_item(&test.window, "Remove", AccessibleRole::Button);
        let clear = ui::popup_item(&test.window, "Clear", AccessibleRole::Button);
        let assign = ui::popup_item(&test.window, "Assign", AccessibleRole::Button);
        let height = capture.geometry().height();
        for (label, item) in [
            ("picker", &picker),
            ("Remove", &remove),
            ("Clear", &clear),
            ("Assign", &assign),
        ] {
            assert!(
                (item.geometry().height() - height).abs() <= 1.0,
                "{label} height differs from shortcut edit at density {density}, font {font}"
            );
        }
        let alias = bounds(&picker);
        let edit = bounds(&capture);
        let removing = bounds(&remove);
        let clearing = bounds(&clear);
        let assigning = bounds(&assign);
        eprintln!(
            "keyboard alignment density={density} font={font}: picker={alias:?} edit={edit:?} Remove={removing:?} Clear={clearing:?} Assign={assigning:?}"
        );
        let stacked = removing.1 >= alias.3;
        if font == 12 {
            assert!(
                !stacked,
                "ordinary desktop and touch fields stay beside their actions"
            );
        }
        if stacked {
            stacked_cases += 1;
            assert!((alias.0 - removing.0).abs() <= 1.0);
            assert!((alias.2 - removing.2).abs() <= 1.0);
            assert!((alias.0 - edit.0).abs() <= 1.0);
            assert!((alias.2 - edit.2).abs() <= 1.0);
            assert!((edit.0 - clearing.0).abs() <= 1.0);
            assert!((edit.2 - assigning.2).abs() <= 1.0);
            assert!((clearing.1 - assigning.1).abs() <= 1.0);
            assert!((alias.3 + 8.0 - removing.1).abs() <= 1.0);
            assert!(removing.3 < edit.1);
            assert!((edit.3 + 8.0 - clearing.1).abs() <= 1.0);
            assert!((clearing.2 + 8.0 - assigning.0).abs() <= 1.0);
        } else {
            horizontal_cases += 1;
            assert!((alias.1 - removing.1).abs() <= 1.0);
            assert!((edit.1 - clearing.1).abs() <= 1.0);
            assert!((edit.1 - assigning.1).abs() <= 1.0);
            assert!((alias.0 - edit.0).abs() <= 1.0);
            assert!((removing.0 - assigning.0).abs() <= 1.0);
            assert!((removing.2 - assigning.2).abs() <= 1.0);
            assert!((alias.2 - clearing.2).abs() <= 1.0);
        }
    }
    assert!(horizontal_cases >= 2);
    assert!(stacked_cases >= 1);
}
