//! Real settings callbacks preserve literal argv while list selection follows edits.
#[path = "support/popup_scroll.rs"]
mod popup_scroll;
#[path = "support/render.rs"]
mod render;
use crate::support::ui;

use i_slint_core::{
    accessibility::{AccessibilityAction, AccessibleStringProperty},
    items::AccessibleRole,
};
use midnight_core::*;
use midnight_ui::{EditorOptionsView, Presenter, UserCommandSettingsView, install, refresh};
use slint::{
    ComponentHandle, LogicalPosition, Model,
    platform::{Key, PointerEventButton, WindowEvent},
};
use std::{cell::RefCell, rc::Rc, sync::Arc};

fn values(test: &ui::TestUi, command: bool) -> Vec<String> {
    let model = if command {
        test.window
            .global::<UserCommandSettingsView>()
            .get_argument_rows()
    } else {
        test.window
            .global::<EditorOptionsView>()
            .get_argument_rows()
    };
    model.iter().map(|value| value.to_string()).collect()
}

fn open_options(command: bool) -> (ui::TestUi, Rc<RefCell<Vec<Command>>>) {
    open_with_preferences(command, UserPreferences::default())
}

fn open_with_preferences(
    command: bool,
    preferences: UserPreferences,
) -> (ui::TestUi, Rc<RefCell<Vec<Command>>>) {
    let mut test = ui::TestUi::new();
    let executable = std::env::current_exe().unwrap();
    let placeholder = if command { "${file.path}" } else { "{file}" };
    let original = vec![
        placeholder.to_owned(),
        String::new(),
        "文档 two words".into(),
    ];
    let preferences = UserPreferences {
        editor: EditorPreferences {
            rules: Vec::new(),
            executable: Some(executable.clone()),
            arguments: original.clone(),
        },
        user_commands: Arc::new(vec![UserCommand {
            output: Default::default(),
            id: UserCommandId::new("argument-list").unwrap(),
            name: "Argument list".into(),
            enabled: true,
            toolbar_label: None,
            icon: None,
            working_directory: "${active.path}".into(),
            launch: UserCommandLaunch::Single,
            invocation: UserCommandInvocation::Program {
                executable,
                arguments: original,
            },
        }]),
        ..preferences
    };
    let presenter = Rc::new(RefCell::new(Presenter::new("left".into(), "right".into())));
    let sent = Rc::new(RefCell::new(Vec::new()));
    let commands = sent.clone();
    install(
        &test.window,
        presenter.clone(),
        Rc::new(move |command| {
            commands.borrow_mut().push(command);
            true
        }),
    );
    presenter
        .borrow_mut()
        .apply(Event::PreferencesLoaded(Ok(Box::new(
            midnight_core::AcceptedPreferences {
                preferences,
                comparators: midnight_core::FileComparatorSnapshot::default(),
            },
        ))));
    refresh(&test.window, &presenter.borrow());
    test.window.invoke_show_options();
    test.window
        .set_options_topic_index(if command { 9 } else { 4 });
    test.draw();
    (test, sent)
}

fn action(test: &mut ui::TestUi, name: &str) {
    ui::popup_item(&test.window, name, AccessibleRole::Button)
        .accessible_action(&AccessibilityAction::Default);
    test.draw();
}

fn field_value(test: &ui::TestUi, label: &str) -> String {
    ui::popup_item(&test.window, label, AccessibleRole::TextInput)
        .accessible_string_property(AccessibleStringProperty::Value)
        .unwrap()
        .to_string()
}

fn is_selected(test: &ui::TestUi, label: &str) -> bool {
    ui::popup_item(&test.window, label, AccessibleRole::ListItem)
        .accessible_string_property(AccessibleStringProperty::ItemSelected)
        .as_deref()
        == Some("true")
}

#[test]
fn selected_argument_wraps_actions_and_preserves_its_caret_at_touch_font_16() {
    check_touch_argument_reflow(16);
}

#[test]
fn selected_argument_wraps_actions_and_preserves_its_caret_at_touch_font_18() {
    check_touch_argument_reflow(18);
}

fn check_touch_argument_reflow(font: u16) {
    let (mut test, _) = open_with_preferences(
        false,
        UserPreferences {
            density: UiDensity::Touch,
            touch_font_size: font,
            ..UserPreferences::default()
        },
    );
    for (topic, label) in [(4, "Editor argument 2"), (9, "Command argument 2")] {
        test.window.set_options_topic_index(topic);
        test.draw();
        let field = ui::popup_item(&test.window, label, AccessibleRole::TextInput);
        popup_scroll::click(&mut test, label, AccessibleRole::TextInput);
        ui::key(&test.window, "abc");
        ui::key(&test.window, Key::LeftArrow);
        let window = test.window.clone_strong();
        let focus = &i_slint_core::window::WindowInner::from_pub(window.window()).focus_item;
        let editing = focus.borrow().upgrade().expect("argument has focus");
        for (width, height) in [(320, 400), (520, 400), (1340, 820)] {
            test.resize(width, height);
            assert_eq!(focus.borrow().upgrade().as_ref(), Some(&editing));
            assert_eq!(
                field,
                ui::popup_item(&test.window, label, AccessibleRole::TextInput)
            );
            let (left, top, right, bottom) = popup_scroll::bounds(&field);
            assert!(
                right - left >= 12.0 + 3.0 * f32::from(font),
                "{label} at {width}px and font {font}: field only {}px wide",
                right - left
            );
            let button = |name| {
                popup_scroll::bounds(&ui::popup_item(&test.window, name, AccessibleRole::Button))
            };
            let remove = button("Remove argument 2");
            assert!(remove.0 >= right && remove.1 < bottom && remove.3 > top);
            for name in [
                "Move argument 2 up",
                "Move argument 2 down",
                "Duplicate argument 2",
            ] {
                let action = button(name);
                if width == 320 {
                    assert!(action.1 >= bottom - 1.0, "{name} belongs below {label}");
                } else {
                    assert!(
                        action.0 >= right
                            && action.2 <= remove.0 + 1.0
                            && action.1 < bottom
                            && action.3 > top
                    );
                }
            }
        }
        ui::key(&test.window, "X");
        assert_eq!(
            field_value(&test, label),
            "abXc",
            "resize must preserve the edit caret"
        );
    }
}

#[test]
fn editor_argument_list_preserves_empty_unicode_and_reordered_selection() {
    let (mut test, sent) = open_options(false);
    let button = AccessibleRole::Button;
    let input = AccessibleRole::TextInput;
    let placeholder = "{file}";
    let literal = " \"literal 文档\" & ";
    assert_eq!(field_value(&test, "Editor argument 2"), "");
    assert!(is_selected(&test, "Editor argument 1"));
    assert!(ui::try_popup_item(&test.window, "Move argument 2 up", button).is_none());
    assert!(ui::try_popup_item(&test.window, "Duplicate argument 2", button).is_none());

    popup_scroll::click(&mut test, "Editor argument 2", input);
    assert!(is_selected(&test, "Editor argument 2"));
    assert!(ui::try_popup_item(&test.window, "Move argument 1 down", button).is_none());
    action(&mut test, "Move argument 2 up");
    assert_eq!(values(&test, false), ["", placeholder, "文档 two words"]);
    assert!(is_selected(&test, "Editor argument 1"));
    ui::popup_item(&test.window, "Editor argument 1", input)
        .accessible_action(&AccessibilityAction::SetValue(literal.into()));
    test.draw();
    action(&mut test, "Duplicate argument 1");
    assert_eq!(
        values(&test, false),
        [literal, literal, placeholder, "文档 two words"]
    );
    assert!(is_selected(&test, "Editor argument 2"));
    // The copy takes keyboard focus. Editing it leaves the original intact.
    ui::key(&test.window, Key::End);
    ui::key(&test.window, "!");
    test.draw();
    assert_eq!(
        field_value(&test, "Editor argument 2"),
        format!("{literal}!")
    );
    assert_eq!(field_value(&test, "Editor argument 1"), literal);
    action(&mut test, "Remove argument 2");
    action(&mut test, "Add argument");
    assert_eq!(values(&test, false).len(), 3);
    ui::popup_item(&test.window, "Editor new argument", input)
        .accessible_action(&AccessibilityAction::SetValue("new literal".into()));
    test.draw();
    assert_eq!(values(&test, false).last().unwrap(), "new literal");
    action(&mut test, "Remove argument 4");

    action(&mut test, "Add argument");
    ui::key(&test.window, Key::Escape);
    test.draw();
    assert!(test.window.get_options_open());
    assert!(ui::try_popup_item(&test.window, "Editor new argument", input).is_none());
    assert_eq!(
        values(&test, false),
        [literal, placeholder, "文档 two words"]
    );
    action(&mut test, "Add argument");
    // Enter explicitly adds one empty argument.
    ui::key(&test.window, Key::Return);
    test.draw();
    assert!(is_selected(&test, "Editor argument 4"));
    assert_eq!(values(&test, false).last().unwrap(), "");
    ui::chord(&test.window, &[Key::Alt], Key::UpArrow);
    test.draw();
    assert!(is_selected(&test, "Editor argument 3"));
    assert_eq!(field_value(&test, "Editor argument 3"), "");
    action(&mut test, "Remove argument 3");
    action(&mut test, "Insert editor file argument");
    assert!(is_selected(&test, "Editor argument 4"));
    assert_eq!(
        values(&test, false),
        [literal, placeholder, "文档 two words", placeholder]
    );
    assert!(sent.borrow().iter().all(|command| !matches!(
        command,
        Command::SavePreferences { .. } | Command::ExecuteUserCommand(_) | Command::EditFile { .. }
    )));
    render::snapshot(&test, "editor-argument-list");
}

#[test]
fn argument_list_keys_navigate_rows_and_edit_keys_retain_native_caret_behavior() {
    let (mut test, _) = open_options(false);
    popup_scroll::click(&mut test, "Editor argument 1", AccessibleRole::TextInput);
    ui::chord(&test.window, &[Key::Shift], Key::Tab);
    ui::key(&test.window, Key::End);
    test.draw();
    assert!(
        is_selected(&test, "Editor argument 3"),
        "Shift+Tab from the first field reaches the argument list"
    );
    for (key, selected) in [(Key::Home, 1), (Key::DownArrow, 2), (Key::UpArrow, 1)] {
        ui::key(&test.window, key);
        test.draw();
        assert!(is_selected(&test, &format!("Editor argument {selected}")));
    }

    action(&mut test, "Drag argument 3");
    ui::chord(&test.window, &[Key::Alt], Key::UpArrow);
    test.draw();
    assert_eq!(values(&test, false), ["{file}", "文档 two words", ""]);
    assert!(is_selected(&test, "Editor argument 2"));
    ui::key(&test.window, Key::DownArrow);
    ui::key(&test.window, Key::Delete);
    test.draw();
    assert_eq!(values(&test, false), ["{file}", "文档 two words"]);
    assert!(is_selected(&test, "Editor argument 2"));

    ui::key(&test.window, Key::Home);
    ui::key(&test.window, Key::Return);
    test.draw();
    ui::key(&test.window, Key::Home);
    ui::key(&test.window, Key::Delete);
    ui::key(&test.window, Key::End);
    ui::key(&test.window, "!");
    test.draw();
    assert_eq!(values(&test, false), ["file}!", "文档 two words"]);
    ui::popup_item(&test.window, "Editor argument 1", AccessibleRole::ListItem)
        .accessible_action(&AccessibilityAction::Default);
    ui::key(&test.window, Key::End);
    test.draw();
    assert!(is_selected(&test, "Editor argument 2"));
}

#[test]
fn command_arguments_are_independently_editable_and_each_row_removes_its_own_value() {
    let (mut test, sent) = open_options(true);
    let button = AccessibleRole::Button;
    let input = AccessibleRole::TextInput;
    let add = ui::popup_item(&test.window, "Add argument", button);
    assert!(
        ui::visible_text_values(add)
            .iter()
            .any(|caption| caption.contains("Add argument"))
    );
    // Edit the third row while the first and the explicit empty second row remain intact.
    let literal = r#"two words "文档" &"#;
    ui::popup_item(&test.window, "Command argument 3", input)
        .accessible_action(&AccessibilityAction::SetValue(literal.into()));
    test.draw();
    assert_eq!(values(&test, true), ["${file.path}", "", literal]);
    render::snapshot(&test, "command-argument-list");

    test.resize(320, 500);
    popup_scroll::click(&mut test, "Move argument 3 up", button);
    assert_eq!(values(&test, true), ["${file.path}", literal, ""]);
    popup_scroll::click(&mut test, "Command argument 2", input);
    ui::chord(&test.window, &[Key::Alt], Key::DownArrow);
    test.draw();
    assert_eq!(values(&test, true), ["${file.path}", "", literal]);

    assert!(
        ui::popup_item(&test.window, "Remove argument 2", button)
            .geometry()
            .width()
            <= 60.0,
        "each row has a compact removal button"
    );
    popup_scroll::click(&mut test, "Remove argument 2", button);
    assert_eq!(values(&test, true), ["${file.path}", literal]);
    assert_eq!(
        ui::popup_item(&test.window, "Command argument 2", input)
            .accessible_string_property(AccessibleStringProperty::Value)
            .as_deref(),
        Some(literal)
    );

    popup_scroll::click(&mut test, "Add argument", button);
    assert_eq!(values(&test, true).len(), 2);
    ui::key(&test.window, Key::Escape);
    test.draw();
    assert!(test.window.get_options_open());
    assert!(ui::try_popup_item(&test.window, "Command argument 3", input).is_none());
    popup_scroll::click(&mut test, "Add argument", button);
    ui::key(&test.window, Key::Return);
    test.draw();
    assert_eq!(values(&test, true), ["${file.path}", literal, ""]);

    popup_scroll::click(&mut test, "Insert file or folder", AccessibleRole::Combobox);
    popup_scroll::click(&mut test, "File name", button);
    assert_eq!(
        values(&test, true),
        ["${file.path}", literal, "", "${file.name}"]
    );
    assert!(sent.borrow().iter().all(|command| !matches!(
        command,
        Command::SavePreferences { .. } | Command::ExecuteUserCommand(_) | Command::EditFile { .. }
    )));
}

fn grip_position(test: &ui::TestUi, index: usize) -> LogicalPosition {
    let item = ui::popup_item(
        &test.window,
        &format!("Drag argument {index}"),
        AccessibleRole::Button,
    );
    let rect = item.geometry();
    let origin = item.map_to_native_window(rect.origin);
    LogicalPosition::new(
        origin.x + rect.width() / 2.0,
        origin.y + rect.height() / 2.0,
    )
}

fn preview_drag(test: &mut ui::TestUi, from: usize, to: usize) -> LogicalPosition {
    let start = grip_position(test, from);
    let end = grip_position(test, to);
    ui::pointer_button(&test.window, start, PointerEventButton::Left, true);
    test.window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position: end });
    test.draw();
    end
}

#[test]
fn argument_drag_shifts_other_rows_before_release_and_focuses_the_dropped_value() {
    let (mut test, _) = open_options(true);
    popup_scroll::click(&mut test, "Drag argument 3", AccessibleRole::Button);
    let original = values(&test, true);
    let end = preview_drag(&mut test, 1, 3);
    assert_eq!(values(&test, true), original);
    assert_eq!(field_value(&test, "Command argument 1"), "");
    assert_eq!(field_value(&test, "Command argument 2"), "文档 two words");
    assert_eq!(field_value(&test, "Command argument 3"), "${file.path}");
    ui::pointer_button(&test.window, end, PointerEventButton::Left, false);
    test.draw();
    assert_eq!(values(&test, true), ["", "文档 two words", "${file.path}"]);
    assert!(is_selected(&test, "Command argument 3"));
    ui::key(&test.window, Key::End);
    ui::key(&test.window, "!");
    test.draw();
    assert_eq!(field_value(&test, "Command argument 3"), "${file.path}!");
}

#[test]
fn only_a_valid_argument_drop_emits_one_reorder_callback() {
    let (mut test, _) = open_options(true);
    popup_scroll::click(&mut test, "Drag argument 3", AccessibleRole::Button);
    let window = test.window.clone_strong();
    let view = window.global::<UserCommandSettingsView>();
    let commits = Rc::new(RefCell::new(Vec::new()));
    let record = commits.clone();
    view.on_reorder_argument(move |from, to| record.borrow_mut().push((from, to)));
    let initial_token = view.get_token();
    let original = values(&test, true);

    let end = preview_drag(&mut test, 1, 3);
    ui::key(&test.window, Key::Escape);
    test.draw();
    ui::pointer_button(&test.window, end, PointerEventButton::Left, false);
    assert!(test.window.get_options_open());
    assert_eq!(field_value(&test, "Command argument 1"), original[0]);

    preview_drag(&mut test, 1, 3);
    ui::pointer_button(
        &test.window,
        LogicalPosition::new(0.0, 0.0),
        PointerEventButton::Left,
        false,
    );
    test.draw();
    assert_eq!(field_value(&test, "Command argument 1"), original[0]);

    let end = preview_drag(&mut test, 1, 3);
    view.set_token("replacement-draft".into());
    test.draw();
    ui::pointer_button(&test.window, end, PointerEventButton::Left, false);
    test.draw();
    assert_eq!(field_value(&test, "Command argument 1"), original[0]);
    assert!(commits.borrow().is_empty());

    view.set_token(initial_token);
    test.draw();
    let end = preview_drag(&mut test, 1, 3);
    view.set_configuration_revision("replacement-configuration".into());
    ui::pointer_button(&test.window, end, PointerEventButton::Left, false);
    test.draw();
    assert!(commits.borrow().is_empty());

    let end = preview_drag(&mut test, 1, 3);
    ui::pointer_button(&test.window, end, PointerEventButton::Left, false);
    ui::pointer_button(&test.window, end, PointerEventButton::Left, false);
    test.draw();
    assert_eq!(commits.borrow().as_slice(), &[(0, 2)]);
}
