use crate::support::modeless;
#[path = "support/owned_commands.rs"]
mod owned_commands;
#[path = "support/owned_windows.rs"]
mod owned_windows;
use crate::support::ui;

use i_slint_core::{
    accessibility::AccessibleStringProperty,
    item_tree::ItemRc,
    items::AccessibleRole,
    window::{WindowInner, WindowKind},
};
use midnight_core::*;
use midnight_ui::{KeyboardEditorView, Presenter, refresh};
use owned_windows::Windows as NativeWindows;
use slint::{
    ComponentHandle, Model,
    platform::{
        Key, WindowAdapter,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    },
};
use std::{cell::RefCell, rc::Rc, sync::Arc};

struct Harness {
    ui: ui::TestUi,
    presenter: Rc<RefCell<Presenter>>,
    commands: Rc<RefCell<Vec<Command>>>,
}

/// Main on a platform that gives Help its own native adapter.
fn native_help_harness(bindings: &[(&str, &[&str])]) -> (Harness, NativeWindows) {
    let (test, windows) = owned_windows::with_buffer(RepaintBufferType::NewBuffer);
    (Harness::with_ui(bindings, Vec::new(), test), windows)
}

fn native_help(
    windows: &NativeWindows,
    main: &midnight_ui::MainWindow,
    snapshot: &str,
) -> Rc<MinimalSoftwareWindow> {
    assert_eq!(
        windows.borrow().len(),
        2,
        "Help creates its own window adapter"
    );
    assert!(
        !ui::has_popup(main),
        "Help must not open a main-window popup"
    );
    let child = windows.borrow()[1].clone();
    assert!(child.window().is_visible());
    modeless::draw(&child, 740, 600, snapshot);
    child
}

#[test]
fn first_search_character_retires_hovered_command_tooltip_before_removing_rows() {
    let (test, clock) = ui::TestUi::with_virtual_clock();
    let mut h = Harness::with_ui(&[], Vec::new(), test);
    h.open_keyboard();
    let window = h.ui.window.clone_strong();
    let view = window.global::<KeyboardEditorView>();
    view.invoke_move_selection(1_000_000);
    h.draw();
    ui::click_popup(&window, "Search commands", AccessibleRole::TextInput);
    let hovered = {
        let row = ui::popup_item(
            &window,
            view.get_selected_label().as_str(),
            AccessibleRole::ListItem,
        );
        let rect = row.geometry();
        let origin = row.map_to_native_window(rect.origin);
        slint::LogicalPosition::new(
            origin.x + rect.size.width / 2.,
            origin.y + rect.size.height / 2.,
        )
    }; // Release the row handle: the filter must actually destroy its delegate.
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved { position: hovered });
    // Slint shows a tooltip after 500 ms of hover.
    ui::advance(&clock, std::time::Duration::from_millis(650));
    h.draw();
    let tooltip_count = || {
        WindowInner::from_pub(window.window())
            .active_popups()
            .iter()
            .filter(|popup| matches!(popup.window_kind, WindowKind::ToolTip))
            .count()
    };
    assert!(
        tooltip_count() > 0,
        "the command-row tooltip must be visible before typing"
    );
    let selected = view.get_selected_id();
    ui::key(&window, "x");
    h.draw();
    assert_eq!(view.get_filter(), "x");
    assert_eq!(view.get_selected_id(), selected);
    assert_eq!(view.get_selected_row(), -1);
    assert_eq!(tooltip_count(), 0);
    assert!(ui::has_popup(&window), "Options must remain open");
    ui::key(&window, Key::Backspace);
    h.draw();
    assert_eq!(view.get_filter(), "");
    assert_eq!(view.get_selected_id(), selected);
}

#[test]
fn typing_shortcut_search_survives_scrolled_selection_and_empty_results() {
    let mut h = Harness::new(&[]);
    h.open_keyboard();
    let window = h.ui.window.clone_strong();
    for query in [
        "viewer",
        "copy",
        "zzz no command",
        "",
        "rename",
        "žluťoučký",
        "files",
    ] {
        window
            .global::<KeyboardEditorView>()
            .invoke_move_selection(1000000);
        h.draw();
        ui::click_popup(&window, "Search commands", AccessibleRole::TextInput);
        ui::chord(&window, &[Key::Control], "a");
        ui::key(&window, Key::Backspace);
        h.draw();
        for character in query.chars() {
            ui::key(&window, character.to_string());
            h.draw();
        }
        assert_eq!(window.global::<KeyboardEditorView>().get_filter(), query);
        assert!(ui::has_popup(&window));
    }
}

#[test]
fn preview_options_persist_choices_and_clear_cache_without_closing_settings() {
    let mut h = Harness::new(&[]);
    let clears = Rc::new(std::cell::Cell::new(0));
    let observed = clears.clone();
    h.ui.window
        .on_thumbnail_clear_cache(move || observed.set(observed.get() + 1));
    h.ui.window.invoke_show_options();
    h.draw();
    ui::click_popup(&h.ui.window, "Previews", AccessibleRole::Button);
    h.draw();
    assert!(h.ui.window.get_thumbnails_enabled());
    assert!(!h.ui.window.get_thumbnails_network());
    ui::click_popup(
        &h.ui.window,
        "Allow previews on network locations",
        AccessibleRole::Checkbox,
    );
    h.draw();
    assert!(h.ui.window.get_thumbnails_network());
    ui::click_popup(
        &h.ui.window,
        "Show image and video previews",
        AccessibleRole::Checkbox,
    );
    h.draw();
    assert!(!h.ui.window.get_thumbnails_enabled());
    assert!(
        h.ui.window.get_thumbnails_network(),
        "disabling previews retains the separate network choice"
    );
    ui::click_popup(
        &h.ui.window,
        "Clear thumbnail cache",
        AccessibleRole::Button,
    );
    h.draw();
    assert_eq!(clears.get(), 1);
    assert!(ui::has_popup(&h.ui.window));
    assert!(
        h.commands
            .borrow()
            .iter()
            .all(|command| !matches!(command, Command::SavePreferences { .. }))
    );
    ui::click_popup(&h.ui.window, "OK", AccessibleRole::Button);
    assert!(h.commands.borrow().iter().any(|command| matches!(command,
        Command::SavePreferences { preferences, .. }
            if !preferences.thumbnails_enabled && preferences.thumbnails_network
    )));
}

#[test]
fn shortcut_editor_filters_commands_and_captures_without_dispatching_actions() {
    let mut h = Harness::new(&[]);
    h.open_keyboard();
    ui::click_popup(&h.ui.window, "Search commands", AccessibleRole::TextInput);
    ui::key(&h.ui.window, "files.copy");
    h.draw();
    ui::click_popup(
        &h.ui.window,
        "Copy files to clipboard",
        AccessibleRole::ListItem,
    );
    h.draw();
    // Screen readers hear the chosen command as the list's selected item, not a check box.
    let row = ui::popup_item(
        &h.ui.window,
        "Copy files to clipboard",
        AccessibleRole::ListItem,
    );
    assert_eq!(
        row.accessible_string_property(AccessibleStringProperty::ItemSelected)
            .as_deref(),
        Some("true")
    );
    assert_ne!(
        row.accessible_string_property(AccessibleStringProperty::Checkable)
            .as_deref(),
        Some("true")
    );
    ui::click_popup(
        &h.ui.window,
        "Press shortcut keys",
        AccessibleRole::TextInput,
    );
    h.commands.borrow_mut().clear();
    ui::key(&h.ui.window, Key::F8);
    assert!(
        h.commands.borrow().is_empty(),
        "capture must not delete or save"
    );
    for key in [Key::F4, Key::Return, Key::F1] {
        ui::key(&h.ui.window, key);
        assert!(h.commands.borrow().is_empty());
        ui::popup_item(
            &h.ui.window,
            "Press shortcut keys",
            AccessibleRole::TextInput,
        );
    }
    ui::chord(&h.ui.window, &[Key::Control, Key::Alt], "y");
    assert!(h.commands.borrow().is_empty());
    ui::click_popup(&h.ui.window, "Assign", AccessibleRole::Button);
    h.draw();
    assert!(
        h.commands
            .borrow()
            .iter()
            .all(|command| !matches!(command, Command::SavePreferences { .. }))
    );
    ui::click_popup(&h.ui.window, "OK", AccessibleRole::Button);
    let commands = h.commands.borrow();
    let saved = commands
        .iter()
        .rev()
        .find_map(|command| match command {
            Command::SavePreferences { preferences, .. } => Some(preferences),
            _ => None,
        })
        .expect("OK saves the validated map asynchronously");
    let map = ShortcutMap::new(&saved.shortcuts).unwrap();
    assert_eq!(
        map.bindings("files.copy")
            .unwrap()
            .iter()
            .map(ShortcutChord::display)
            .collect::<Vec<_>>(),
        ["Ctrl+C", "Ctrl+Insert", "Ctrl+Alt+Y"]
    );
}

#[test]
fn occupied_shortcut_assign_opens_replace_cancel_dialog_without_mutating_bindings() {
    let mut h = Harness::new(&[]);
    h.open_keyboard();
    h.select_action("files.copy");
    h.edit("Ctrl+V");
    h.commands.borrow_mut().clear();
    assert!(
        h.ui.window.global::<KeyboardEditorView>().get_can_assign(),
        "a replaceable occupied shortcut must offer Assign"
    );
    for dismiss in ["Cancel", "Escape", "Enter"] {
        ui::click_popup(&h.ui.window, "Assign", AccessibleRole::Button);
        h.draw();
        if dismiss == "Cancel" {
            modeless::bitmap::snapshot(
                &h.ui.pixels,
                h.ui.width,
                h.ui.height,
                "keyboard-shortcut-replacement",
            );
        }
        let inner = WindowInner::from_pub(h.ui.window.window());
        let text = {
            let popups = inner.active_popups();
            let dialogs = popups
                .iter()
                .filter(|popup| !matches!(popup.window_kind, WindowKind::ToolTip))
                .collect::<Vec<_>>();
            assert_eq!(
                dialogs.len(),
                2,
                "replacement must be a separate modal above Options"
            );
            ui::visible_text_values(ItemRc::new_root(dialogs[1].component.clone()))
                .iter()
                .map(|text| text.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };
        for expected in ["Ctrl+V", "Copy files to clipboard", "Paste files"] {
            assert!(
                text.contains(expected),
                "replacement dialog must identify {expected}: {text}"
            );
        }
        ui::popup_item(&h.ui.window, "Replace", AccessibleRole::Button);
        ui::popup_item(&h.ui.window, "Cancel", AccessibleRole::Button);
        assert_eq!(
            h.ui.window
                .global::<KeyboardEditorView>()
                .get_aliases()
                .iter()
                .collect::<Vec<_>>(),
            ["Ctrl+C", "Ctrl+Insert"],
            "opening confirmation must leave the effective map untouched"
        );
        match dismiss {
            "Escape" => ui::key(&h.ui.window, Key::Escape),
            "Enter" => ui::key(&h.ui.window, Key::Return),
            _ => ui::click_popup(&h.ui.window, "Cancel", AccessibleRole::Button),
        }
        h.draw();
        assert!(
            h.ui.window.get_options_open(),
            "only replacement confirmation closes"
        );
        assert!(ui::try_popup_item(&h.ui.window, "Replace", AccessibleRole::Button).is_none());
        assert_eq!(
            h.ui.window
                .global::<KeyboardEditorView>()
                .get_aliases()
                .iter()
                .collect::<Vec<_>>(),
            ["Ctrl+C", "Ctrl+Insert"],
            "Cancel, Escape and the default Enter action must preserve aliases"
        );
    }
    assert!(
        !h.commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::SavePreferences { .. })),
        "confirmation and cancellation must not save preferences"
    );
}

#[test]
fn replacing_occupied_shortcut_preserves_aliases_and_nonoverlapping_contexts_until_ok() {
    let mut h = Harness::new(&[
        ("files.rename", &[]),
        ("files.copy", &["Ctrl+C", "F2"]),
        ("command.history-older", &["Alt+Up", "F2"]),
        ("panel.as-other", &["Period", "F2"]),
        ("viewer.wrap", &["Ctrl+W", "F2"]),
    ]);
    h.open_keyboard();
    h.select_action("app.help");
    ui::click_popup(
        &h.ui.window,
        "Press shortcut keys",
        AccessibleRole::TextInput,
    );
    ui::key(&h.ui.window, Key::F2);
    h.draw();
    h.commands.borrow_mut().clear();
    let view = h.ui.window.global::<KeyboardEditorView>();
    assert_eq!(
        view.get_candidate(),
        "F2",
        "capture requires the actual function-key event"
    );
    assert!(
        view.get_can_assign(),
        "candidate={} selected={} issue={} used_by={}",
        view.get_candidate(),
        view.get_selected_id(),
        view.get_issue(),
        view.get_used_by()
    );
    ui::click_popup(&h.ui.window, "Assign", AccessibleRole::Button);
    h.draw();
    ui::click_popup(&h.ui.window, "Replace", AccessibleRole::Button);
    h.draw();
    assert!(ui::try_popup_item(&h.ui.window, "Replace", AccessibleRole::Button).is_none());
    for (action, expected) in [
        ("app.help", vec!["F1", "F2"]),
        ("files.copy", vec!["Ctrl+C"]),
        ("command.history-older", vec!["Alt+Up"]),
        ("panel.as-other", vec!["Period"]),
        ("viewer.wrap", vec!["Ctrl+W", "F2"]),
    ] {
        h.select_action(action);
        assert_eq!(
            h.ui.window
                .global::<KeyboardEditorView>()
                .get_aliases()
                .iter()
                .map(|key| key.to_string())
                .collect::<Vec<_>>(),
            expected,
            "replacement must preserve every other alias and unrelated context: {action}"
        );
    }
    assert!(
        !h.commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::SavePreferences { .. }))
    );
    h.commit();
    let commands = h.commands.borrow();
    let saves = commands
        .iter()
        .filter_map(|command| match command {
            Command::SavePreferences { preferences, .. } => Some(preferences),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(saves.len(), 1, "Options OK persists the replacement once");
    let map = ShortcutMap::new(&saves[0].shortcuts).unwrap();
    let chord = ShortcutChord::parse("F2").unwrap();
    for context in [
        ShortcutContext::Files,
        ShortcutContext::Search,
        ShortcutContext::Command,
        ShortcutContext::Volume,
    ] {
        assert_eq!(map.resolve(&chord, context).unwrap().id, "app.help");
    }
    assert_eq!(
        map.resolve(&chord, ShortcutContext::Viewer).unwrap().id,
        "viewer.wrap"
    );
}

fn assert_stale_shortcut_replacement(invalidation: &str) {
    let mut h = Harness::new(&[]);
    h.open_keyboard();
    h.select_action("files.copy");
    h.edit("Ctrl+V");
    ui::click_popup(&h.ui.window, "Assign", AccessibleRole::Button);
    h.draw();
    let window = h.ui.window.clone_strong();
    let view = window.global::<KeyboardEditorView>();
    let token = view.get_replacement_token();
    assert!(!token.is_empty());
    h.commands.borrow_mut().clear();
    match invalidation {
        "candidate" => view.invoke_capture_chord("Ctrl+Alt+Y".into()),
        "selection" => view.invoke_select("files.paste".into()),
        "map" => view.invoke_remove("files.copy".into(), "Ctrl+C".into()),
        _ => h.ui.window.invoke_cancel_options(),
    }
    h.draw();
    assert!(view.get_replacement_token().is_empty());
    view.invoke_decide_replacement(token, true);
    h.draw();
    let aliases = view
        .get_aliases()
        .iter()
        .map(|key| key.to_string())
        .collect::<Vec<_>>();
    let expected = match invalidation {
        "selection" => vec!["Ctrl+V", "Shift+Insert"],
        "map" => vec!["Ctrl+Insert"],
        _ => vec!["Ctrl+C", "Ctrl+Insert"],
    };
    assert_eq!(aliases, expected, "stale confirmation after {invalidation}");
    assert!(
        !h.commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::SavePreferences { .. }))
    );
}

#[test]
fn stale_shortcut_replacement_after_candidate_change_is_rejected() {
    assert_stale_shortcut_replacement("candidate");
}

#[test]
fn stale_shortcut_replacement_after_selection_change_is_rejected() {
    assert_stale_shortcut_replacement("selection");
}

#[test]
fn stale_shortcut_replacement_after_map_change_is_rejected() {
    assert_stale_shortcut_replacement("map");
}

#[test]
fn stale_shortcut_replacement_after_options_close_is_rejected() {
    assert_stale_shortcut_replacement("closed");
}

#[test]
fn old_shortcut_confirmation_token_cannot_confirm_or_close_a_new_prompt() {
    let mut h = Harness::new(&[]);
    h.open_keyboard();
    h.select_action("files.copy");
    h.edit("Ctrl+V");
    ui::click_popup(&h.ui.window, "Assign", AccessibleRole::Button);
    h.draw();
    let window = h.ui.window.clone_strong();
    let view = window.global::<KeyboardEditorView>();
    let previous = view.get_replacement_token();
    ui::click_popup(&h.ui.window, "Cancel", AccessibleRole::Button);
    h.draw();
    ui::click_popup(&h.ui.window, "Assign", AccessibleRole::Button);
    h.draw();
    let current = view.get_replacement_token();
    assert!(!current.is_empty());
    assert_ne!(current, previous);
    view.invoke_decide_replacement(previous, true);
    h.draw();
    assert_eq!(view.get_replacement_token(), current);
    assert_eq!(
        view.get_aliases().iter().collect::<Vec<_>>(),
        ["Ctrl+C", "Ctrl+Insert"]
    );
    ui::popup_item(&h.ui.window, "Replace", AccessibleRole::Button);
    ui::click_popup(&h.ui.window, "Cancel", AccessibleRole::Button);
}

#[test]
fn retired_shortcut_replace_widget_cannot_confirm_a_new_prompt() {
    let mut h = Harness::new(&[]);
    h.open_keyboard();
    h.select_action("files.copy");
    h.edit("Ctrl+V");
    ui::click_popup(&h.ui.window, "Assign", AccessibleRole::Button);
    h.draw();
    let retired = ui::popup_item(&h.ui.window, "Replace", AccessibleRole::Button);
    let window = h.ui.window.clone_strong();
    let view = window.global::<KeyboardEditorView>();
    let previous = view.get_replacement_token();
    ui::click_popup(&window, "Cancel", AccessibleRole::Button);
    h.draw();

    h.edit("Ctrl+X");
    ui::click_popup(&window, "Assign", AccessibleRole::Button);
    // Keep the retired delegate alive while the current popup's bindings settle.
    for _ in 0..3 {
        h.draw();
    }
    let current = view.get_replacement_token();
    assert!(!current.is_empty());
    assert_ne!(current, previous);
    assert_eq!(
        view.get_aliases().iter().collect::<Vec<_>>(),
        ["Ctrl+C", "Ctrl+Insert"]
    );
    h.commands.borrow_mut().clear();

    retired.accessible_action(&i_slint_core::accessibility::AccessibilityAction::Default);
    h.draw();

    assert_eq!(
        view.get_replacement_token(),
        current,
        "a queued action from a retired widget must not accept or close the current prompt"
    );
    assert_eq!(
        view.get_aliases().iter().collect::<Vec<_>>(),
        ["Ctrl+C", "Ctrl+Insert"],
        "a retired widget must not mutate current assignments"
    );
    assert!(
        !h.commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::SavePreferences { .. }))
    );
    ui::popup_item(&window, "Replace", AccessibleRole::Button);
    ui::click_popup(&window, "Cancel", AccessibleRole::Button);
}

#[test]
fn occupied_shortcut_replacement_cannot_bypass_the_alias_limit() {
    let mut h = Harness::new(&[(
        "files.copy",
        &["Ctrl+C", "Ctrl+Alt+Y", "Ctrl+Alt+Z", "Ctrl+Alt+J"],
    )]);
    h.open_keyboard();
    h.select_action("files.copy");
    h.edit("Ctrl+V");
    let window = h.ui.window.clone_strong();
    let view = window.global::<KeyboardEditorView>();
    assert!(!view.get_can_assign());
    assert!(view.get_issue().contains("four"));
    ui::click_popup(&h.ui.window, "Assign", AccessibleRole::Button);
    h.draw();
    assert!(view.get_replacement_token().is_empty());
    assert!(ui::try_popup_item(&h.ui.window, "Replace", AccessibleRole::Button).is_none());
    assert_eq!(view.get_aliases().row_count(), 4);
    assert!(
        !h.commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::SavePreferences { .. }))
    );
}

#[test]
fn options_cancel_rolls_back_an_accepted_shortcut_replacement_without_saving() {
    let mut h = Harness::new(&[]);
    h.open_keyboard();
    h.select_action("files.copy");
    h.edit("Ctrl+V");
    h.commands.borrow_mut().clear();
    ui::click_popup(&h.ui.window, "Assign", AccessibleRole::Button);
    h.draw();
    ui::click_popup(&h.ui.window, "Replace", AccessibleRole::Button);
    h.draw();
    assert_eq!(
        h.ui.window
            .global::<KeyboardEditorView>()
            .get_aliases()
            .iter()
            .collect::<Vec<_>>(),
        ["Ctrl+C", "Ctrl+Insert", "Ctrl+V"]
    );
    ui::click_popup(&h.ui.window, "Cancel", AccessibleRole::Button);
    h.draw();
    assert!(!h.ui.window.get_options_open());
    h.open_keyboard();
    for (action, expected) in [
        ("files.copy", ["Ctrl+C", "Ctrl+Insert"]),
        ("files.paste", ["Ctrl+V", "Shift+Insert"]),
    ] {
        h.select_action(action);
        assert_eq!(
            h.ui.window
                .global::<KeyboardEditorView>()
                .get_aliases()
                .iter()
                .collect::<Vec<_>>(),
            expected
        );
    }
    assert!(
        !h.commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::SavePreferences { .. }))
    );
}

#[test]
fn shortcut_capture_keeps_physical_digits_and_tab_escape_exit_without_dispatch() {
    let mut h = Harness::new(&[]);
    h.open_keyboard();
    h.select_action("files.copy");
    ui::click_popup(
        &h.ui.window,
        "Press shortcut keys",
        AccessibleRole::TextInput,
    );
    h.commands.borrow_mut().clear();
    assert!(
        h.ui.window
            .invoke_physical_shortcut("Digit7".into(), true, true, false, false)
    );
    assert_eq!(
        h.ui.window.global::<KeyboardEditorView>().get_candidate(),
        "Ctrl+Alt+Digit7"
    );
    h.ui.window.set_native_digit_event(true);
    ui::key(&h.ui.window, "/");
    h.ui.window.set_native_digit_event(false);
    assert_eq!(
        h.ui.window.global::<KeyboardEditorView>().get_candidate(),
        "Ctrl+Alt+Digit7"
    );
    h.ui.window.set_native_alt_gr(true);
    ui::key(&h.ui.window, "@");
    h.ui.window.set_native_alt_gr(false);
    assert_eq!(
        h.ui.window.global::<KeyboardEditorView>().get_candidate(),
        "Ctrl+Alt+Digit7"
    );
    for (key, expected) in [(Key::Tab, "Tab"), (Key::Escape, "Escape")] {
        ui::click_popup(
            &h.ui.window,
            "Press shortcut keys",
            AccessibleRole::TextInput,
        );
        ui::key(&h.ui.window, key);
        h.draw();
        assert_eq!(
            h.ui.window.global::<KeyboardEditorView>().get_candidate(),
            expected
        );
        assert!(!h.ui.window.global::<KeyboardEditorView>().get_capturing());
        assert!(ui::has_popup(&h.ui.window));
        assert!(h.commands.borrow().is_empty());
    }
}

#[test]
fn settings_navigation_and_footer_fit_both_densities_and_large_fonts() {
    let (test, clock) = ui::TestUi::with_virtual_clock();
    let mut h = Harness::with_ui(&[], Vec::new(), test);
    h.open_keyboard();
    h.ui.resize(1040, 720);
    for (theme, density, font) in [(1, 0, 12), (2, 0, 12), (1, 1, 14), (2, 1, 32)] {
        h.ui.window.invoke_apply_preferences(theme, density);
        h.ui.window.invoke_apply_fonts("".into(), font, font);
        // Let Fluent's 150-200 ms colour animations settle (and keep the topic
        // clicks below single clicks).
        ui::advance(&clock, std::time::Duration::from_millis(600));
        for _ in 0..2 {
            slint::platform::update_timers_and_animations();
            h.ui.draw();
        }
        for topic in ["Appearance", "Keyboard"] {
            h.ui.options_topic(if topic == "Appearance" { 1 } else { 3 });
            for _ in 0..2 {
                slint::platform::update_timers_and_animations();
                h.ui.draw();
            }
            let done = ui::popup_item(&h.ui.window, "Cancel", AccessibleRole::Button);
            let rect = done.geometry();
            let position = done.map_to_native_window(rect.origin);
            assert!(position.x >= 0.0 && position.y >= 0.0);
            assert!(position.x + rect.size.width <= h.ui.width as f32);
            assert!(position.y + rect.size.height <= h.ui.height as f32);
            modeless::bitmap::snapshot(
                &h.ui.pixels,
                h.ui.width,
                h.ui.height,
                &format!("settings-{topic}-{theme}-{density}-{font}"),
            );
        }
    }
}

#[test]
fn topic_arrow_navigation_moves_focus_with_selection() {
    let mut h = Harness::new(&[]);
    h.open_keyboard();
    ui::click_popup(&h.ui.window, "General", AccessibleRole::Button);
    ui::key(&h.ui.window, Key::DownArrow);
    h.draw();
    assert_eq!(h.ui.window.get_options_topic_index(), 1);
    ui::key(&h.ui.window, Key::Return);
    h.draw();
    assert_eq!(h.ui.window.get_options_topic_index(), 1);
}

impl Harness {
    fn commit(&mut self) {
        ui::click_popup(&self.ui.window, "OK", AccessibleRole::Button);
        let revision = self
            .commands
            .borrow()
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::SavePreferences { revision, .. } => Some(*revision),
                _ => None,
            })
            .unwrap();
        self.presenter.borrow_mut().apply(Event::PreferencesSaved {
            revision,
            result: Ok(midnight_core::FileComparatorSnapshot::default()),
        });
        refresh(&self.ui.window, &self.presenter.borrow());
        self.draw();
    }
    fn new(bindings: &[(&str, &[&str])]) -> Self {
        Self::with_bookmarks(bindings, Vec::new())
    }

    fn with_bookmarks(bindings: &[(&str, &[&str])], bookmarks: Vec<Bookmark>) -> Self {
        let ui = ui::TestUi::new();
        Self::with_ui(bindings, bookmarks, ui)
    }

    fn with_ui(bindings: &[(&str, &[&str])], bookmarks: Vec<Bookmark>, ui: ui::TestUi) -> Self {
        let base = std::env::temp_dir().join("shortcut UI 文档");
        let presenter = Rc::new(RefCell::new(Presenter::new(
            base.clone(),
            base.join("other"),
        )));
        let commands = Rc::new(RefCell::new(Vec::new()));
        let sent = commands.clone();
        let begin = owned_commands::install(
            &ui.window,
            presenter.clone(),
            Rc::new(move |command| {
                sent.borrow_mut().push(command);
                true
            }),
        );
        let navigation = commands
            .borrow()
            .iter()
            .find_map(|command| match command {
                Command::Navigate {
                    pane: PaneId::Left,
                    navigation,
                    ..
                } => Some(*navigation),
                _ => None,
            })
            .unwrap();
        let entries: Arc<[Entry]> = vec![Entry::new(
            EntryId(1),
            base.join("file.txt"),
            EntryKind::File,
        )]
        .into();
        presenter.borrow_mut().apply(Event::ListingFinished {
            pane: PaneId::Left,
            navigation,
            index: Arc::new(DirectoryIndex::from_entries(&entries)),
            entries,
        });
        let values = UserPreferences {
            bookmarks,
            shortcuts: bindings
                .iter()
                .map(|(action, keys)| ShortcutBinding {
                    action: (*action).into(),
                    keys: keys.iter().map(|key| (*key).into()).collect(),
                })
                .collect(),
            ..Default::default()
        };
        values.validate().unwrap();
        owned_commands::run(&presenter, &begin, |p, send| {
            p.apply_with_sender(
                Event::PreferencesLoaded(Ok(Box::new(midnight_core::AcceptedPreferences {
                    preferences: values,
                    comparators: midnight_core::FileComparatorSnapshot::default(),
                }))),
                send,
            );
        });
        let mut h = Self {
            ui,
            presenter,
            commands,
        };
        h.draw();
        ui::click(
            &h.ui.window,
            h.ui.window.get_left_list_left() + 100.0,
            h.ui.window.get_left_list_top() + 1.5 * h.ui.window.get_left_view_row_height(),
        );
        h.commands.borrow_mut().clear();
        h
    }

    fn draw(&mut self) {
        refresh(&self.ui.window, &self.presenter.borrow());
        slint::platform::update_timers_and_animations();
        self.ui.draw();
    }

    fn open_keyboard(&mut self) {
        self.ui.window.invoke_show_options();
        self.draw();
        ui::click_popup(&self.ui.window, "Keyboard", AccessibleRole::Button);
        self.draw();
    }

    fn select_action(&mut self, id: &str) {
        let action = shortcut_catalog()
            .iter()
            .find(|action| action.id == id)
            .unwrap();
        ui::click_popup(
            &self.ui.window,
            "Search commands",
            AccessibleRole::TextInput,
        );
        ui::chord(&self.ui.window, &[Key::Control], "a");
        ui::key(&self.ui.window, id);
        self.draw();
        ui::click_popup(&self.ui.window, &action.label, AccessibleRole::ListItem);
        self.draw();
    }

    fn edit(&mut self, value: &str) {
        ui::click_popup(
            &self.ui.window,
            "Press shortcut keys",
            AccessibleRole::TextInput,
        );
        let chord = ShortcutChord::parse(value).unwrap();
        let modifiers = [
            (chord.control, Key::Control),
            (chord.alt, Key::Alt),
            (chord.shift, Key::Shift),
            (chord.meta, Key::Meta),
        ]
        .into_iter()
        .filter_map(|(pressed, key)| pressed.then_some(key))
        .collect::<Vec<_>>();
        ui::chord(&self.ui.window, &modifiers, chord.key.as_str());
        self.draw();
    }
}

#[test]
fn bare_hot_path_digits_open_only_from_the_drives_dropdown() {
    let destination = std::env::temp_dir().join("numbered saved path 文档");
    // A path's number is its place: the tenth path is number 0.
    let saved = |id: u64, path: std::path::PathBuf| Bookmark {
        network: None,
        archive: None,
        id: BookmarkId(id),
        name: format!("Saved {id}"),
        path,
        slot: u8::try_from(id).ok(),
    };
    let mut paths: Vec<_> = (1..=9)
        .map(|id| saved(id, std::env::temp_dir().join(format!("earlier {id}"))))
        .collect();
    paths.push(saved(10, destination.clone()));
    let mut h = Harness::with_bookmarks(&[], paths);
    h.ui.window.invoke_open_volume_menu(1);
    h.draw();
    assert_eq!(h.ui.window.get_volume_popup_pane(), 1);
    ui::chord(&h.ui.window, &[Key::Control], "0");
    assert!(ui::has_popup(&h.ui.window));
    assert!(h.commands.borrow().is_empty());
    assert!(
        h.ui.window
            .invoke_physical_shortcut("Digit0".into(), false, false, false, false,)
    );
    assert!(!ui::has_popup(&h.ui.window));
    assert!(h.commands.borrow().iter().any(|command| matches!(command,
        Command::Navigate { pane: PaneId::Right, path, .. } if path == &destination)));
    h.commands.borrow_mut().clear();
    // Hot Paths is shared and follows the active panel. Select its intended
    // owner explicitly after the right panel's volume popup activated that pane.
    h.ui.window.invoke_activate(0);
    h.draw();
    ui::click_root(&h.ui.window, "Hot Paths", AccessibleRole::Combobox);
    h.draw();
    assert_eq!(h.ui.window.get_hot_path_popup_pane(), 0);
    ui::key(&h.ui.window, "0");
    assert!(ui::has_popup(&h.ui.window));
    assert!(h.commands.borrow().is_empty());
    ui::key(&h.ui.window, Key::Escape);
    h.ui.window.invoke_open_volume_menu(0);
    h.draw();
    ui::key(&h.ui.window, "0");
    assert!(!ui::has_popup(&h.ui.window));
    assert!(h.commands.borrow().iter().any(|command| matches!(command,
        Command::Navigate { pane: PaneId::Left, path, .. } if path == &destination)));
}

#[test]
fn panel_hot_path_remap_does_not_apply_to_the_drives_dropdown() {
    let destination = std::env::temp_dir().join("mapped saved path");
    let mut h = Harness::with_bookmarks(
        &[("bookmark.open.1", &["Ctrl+Alt+Y"])],
        vec![Bookmark {
            network: None,
            archive: None,
            id: BookmarkId(1),
            name: "Saved".into(),
            path: destination.clone(),
            slot: Some(1),
        }],
    );
    h.ui.window.invoke_open_volume_menu(0);
    h.draw();
    for digit in ["1", "2"] {
        ui::key(&h.ui.window, digit);
        assert!(h.commands.borrow().is_empty());
        assert!(ui::has_popup(&h.ui.window));
    }
    h.ui.window.set_native_alt_gr(true);
    assert!(
        !h.ui
            .window
            .invoke_physical_shortcut("Digit1".into(), true, true, false, false)
    );
    h.ui.window.set_native_alt_gr(false);
    ui::chord(&h.ui.window, &[Key::Control, Key::Alt], "y");
    assert!(ui::has_popup(&h.ui.window));
    assert!(h.commands.borrow().is_empty());
    ui::key(&h.ui.window, Key::Escape);
    h.ui.window.invoke_focus_files();
    ui::chord(&h.ui.window, &[Key::Control, Key::Alt], "y");
    assert!(!ui::has_popup(&h.ui.window));
    assert!(h.commands.borrow().iter().any(|command| matches!(command,
        Command::Navigate { pane: PaneId::Left, path, .. } if path == &destination)));
}

#[test]
fn popup_hot_paths_reject_replaced_choices_and_preserve_volume_binding_priority() {
    let destination = std::env::temp_dir().join("captured saved path");
    let mut h = Harness::with_bookmarks(
        &[("panel.as-other", &["Digit1"])],
        (1..=2)
            .map(|slot| Bookmark {
                network: None,
                archive: None,
                id: BookmarkId(u64::from(slot)),
                name: format!("Saved {slot}"),
                path: destination.join(slot.to_string()),
                slot: Some(slot),
            })
            .collect(),
    );
    h.ui.window.invoke_open_volume_menu(0);
    h.draw();
    assert!(
        h.ui.window
            .invoke_physical_shortcut("Digit1".into(), false, false, false, false)
    );
    assert!(!ui::has_popup(&h.ui.window));
    assert!(h.commands.borrow().iter().any(|command| matches!(command,
        Command::Navigate { pane: PaneId::Left, path, .. } if !path.starts_with(&destination))));
    h.commands.borrow_mut().clear();
    h.ui.window.invoke_open_volume_menu(0);
    h.draw();
    // A settings update can replace identities while the popup stays open.
    h.presenter
        .borrow_mut()
        .rename_bookmark(BookmarkId(2), "Changed".into(), &|_| true);
    h.draw();
    ui::key(&h.ui.window, "2");
    assert!(
        h.commands.borrow().is_empty(),
        "old menu cannot target the replacement row"
    );
}

#[test]
fn persisted_file_shortcut_replaces_old_alias_and_leaves_editor_clipboard_chords_to_the_editor() {
    let h = Harness::new(&[("files.copy", &["Ctrl+Alt+Y"])]);
    ui::chord(&h.ui.window, &[Key::Control], "c");
    assert!(
        h.commands
            .borrow()
            .iter()
            .all(|command| !matches!(command, Command::CopyFiles { .. })),
        "old Ctrl+C must be removed when Copy is reassigned"
    );
    h.commands.borrow_mut().clear();
    ui::chord(&h.ui.window, &[Key::Control, Key::Alt], "y");
    assert!(matches!(
        h.commands.borrow().last(),
        Some(Command::CopyFiles { .. })
    ));
    h.commands.borrow_mut().clear();
    h.ui.window.invoke_set_command("native text".into(), 11);
    ui::chord(&h.ui.window, &[Key::Control], "a");
    ui::chord(&h.ui.window, &[Key::Control], "c");
    ui::chord(&h.ui.window, &[Key::Control], "v");
    assert!(h.commands.borrow().is_empty());
}

#[test]
fn remapped_command_execute_removes_the_native_enter_acceptance_path() {
    let h = Harness::new(&[("command.execute", &["Ctrl+Alt+Enter"])]);
    let submitted = Rc::new(RefCell::new(Vec::new()));
    let observed = submitted.clone();
    h.ui.window.on_submit_command(move |text| {
        observed.borrow_mut().push(text);
        true
    });
    h.ui.window.invoke_set_command("echo literal".into(), 12);
    assert!(h.ui.window.get_command_focused());
    ui::key(&h.ui.window, Key::Return);
    assert!(
        submitted.borrow().is_empty(),
        "unbound Enter must not execute via accepted()"
    );
    assert_eq!(h.ui.window.get_command_text(), "echo literal");
    ui::chord(&h.ui.window, &[Key::Control, Key::Alt], Key::Return);
    assert_eq!(
        submitted.borrow().as_slice(),
        &[slint::SharedString::from("echo literal")]
    );
    assert!(h.ui.window.get_command_text().is_empty());
}

#[test]
fn disabled_open_and_command_execute_have_no_default_key_bypass() {
    let h = Harness::new(&[("panel.open", &[]), ("command.execute", &[])]);
    ui::key(&h.ui.window, Key::Return);
    assert!(h.commands.borrow().is_empty());
    let submitted = Rc::new(RefCell::new(Vec::new()));
    let observed = submitted.clone();
    h.ui.window.on_submit_command(move |text| {
        observed.borrow_mut().push(text);
        true
    });
    h.ui.window.invoke_set_command("retained draft".into(), 14);
    ui::key(&h.ui.window, Key::Return);
    assert!(submitted.borrow().is_empty());
    assert_eq!(h.ui.window.get_command_text(), "retained draft");
}

#[test]
fn volume_popup_uses_configured_mnemonic_and_keeps_widget_escape() {
    let mut h = Harness::new(&[("panel.as-other", &["Ctrl+Alt+O"])]);
    let destination = std::env::temp_dir().join("shortcut UI 文档").join("other");
    ui::chord(&h.ui.window, &[Key::Alt], Key::F1);
    h.draw();
    assert_eq!(h.ui.window.get_volume_popup_pane(), 0);
    ui::key(&h.ui.window, ".");
    assert!(ui::has_popup(&h.ui.window), "the old mnemonic is disabled");
    assert!(h.commands.borrow().is_empty());
    ui::chord(&h.ui.window, &[Key::Control, Key::Alt], "o");
    assert!(h.commands.borrow().iter().any(|command| matches!(command,
        Command::Navigate { pane: PaneId::Left, path, .. } if path == &destination)));
    assert!(!ui::has_popup(&h.ui.window));
    h.commands.borrow_mut().clear();
    ui::chord(&h.ui.window, &[Key::Alt], Key::F1);
    ui::key(&h.ui.window, Key::Escape);
    assert!(!ui::has_popup(&h.ui.window));
    assert!(h.commands.borrow().is_empty());
}

#[test]
fn global_help_binding_changes_without_stealing_editor_keys() {
    let (mut h, windows) = native_help_harness(&[("app.help", &["Ctrl+Alt+H"])]);
    h.ui.window.invoke_set_command("editable".into(), 8);
    ui::key(&h.ui.window, Key::F1);
    assert!(
        !ui::has_popup(&h.ui.window),
        "old global key must be disabled"
    );
    assert_eq!(
        windows.borrow().len(),
        1,
        "old global key must not create Help"
    );
    ui::chord(&h.ui.window, &[Key::Control, Key::Alt], "h");
    h.draw();
    native_help(&windows, &h.ui.window, "keyboard-help-remapped-global");
    assert_eq!(h.ui.window.get_command_text(), "editable");
}

#[test]
fn reassigned_clipboard_chords_remain_native_while_searching_filenames() {
    let mut h = Harness::new(&[
        ("files.copy", &[]),
        ("files.paste", &[]),
        ("files.rename", &["Ctrl+C"]),
        ("files.delete", &["Ctrl+V"]),
    ]);
    h.open_keyboard();
    h.select_action("files.rename");
    // A captured Ctrl+C shows that Rename receives it only outside filename search.
    let window = h.ui.window.clone_strong();
    let view = window.global::<KeyboardEditorView>();
    view.invoke_capture_chord("Ctrl+C".into());
    h.draw();
    assert_eq!(view.get_candidate(), "Ctrl+C");
    assert_eq!(view.get_scope(), "File list outside filename search");
    ui::click_popup(&h.ui.window, "Cancel", AccessibleRole::Button);
    h.ui.window.invoke_focus_files();
    let mutations = Rc::new(RefCell::new(Vec::new()));
    let observed = mutations.clone();
    h.ui.window.on_mutation(move |pane, action| {
        observed.borrow_mut().push((pane, action));
    });
    ui::key(&h.ui.window, "file");
    h.draw();
    assert!(h.ui.window.get_left_search_active());
    ui::chord(&h.ui.window, &[Key::Control], "c");
    ui::chord(&h.ui.window, &[Key::Control], "v");
    assert!(
        mutations.borrow().is_empty(),
        "search keeps native copy/paste"
    );
    assert_eq!(h.ui.window.get_left_search_query(), "file");
    ui::key(&h.ui.window, Key::Escape);
    assert!(!h.ui.window.get_left_search_active());
    ui::chord(&h.ui.window, &[Key::Control], "c");
    ui::chord(&h.ui.window, &[Key::Control], "v");
    assert_eq!(mutations.borrow().as_slice(), &[(0, 0), (0, 2)]);
}

#[test]
fn unbound_physical_digits_cannot_fall_back_to_configured_logical_punctuation() {
    let (mut h, windows) =
        native_help_harness(&[("bookmark.open.1", &[]), ("app.help", &["Ctrl+Plus"])]);
    h.ui.window.set_native_digit_event(true);
    ui::chord(&h.ui.window, &[Key::Control], "+");
    h.draw();
    assert!(
        !ui::has_popup(&h.ui.window),
        "unbound physical Digit1 cannot invoke logical Ctrl+Plus"
    );
    assert_eq!(windows.borrow().len(), 1);
    h.ui.window.set_native_digit_event(false);
    h.ui.window.set_native_alt_gr(true);
    ui::chord(&h.ui.window, &[Key::Control], "+");
    assert!(
        !ui::has_popup(&h.ui.window),
        "AltGr cannot invoke a configured application key"
    );
    assert_eq!(windows.borrow().len(), 1);
    h.ui.window.set_native_alt_gr(false);
    ui::chord(&h.ui.window, &[Key::Control], "+");
    h.draw();
    native_help(&windows, &h.ui.window, "keyboard-help-physical-digit");
}

#[test]
fn keyboard_options_validate_apply_disable_and_restore_effective_bindings() {
    let mut h = Harness::new(&[]);
    h.open_keyboard();
    h.select_action("files.copy");
    let window = h.ui.window.clone_strong();
    let view = window.global::<KeyboardEditorView>();
    let aliases = || view.get_aliases().iter().collect::<Vec<_>>();
    let defaults = aliases();
    assert!(!defaults.is_empty(), "the command has default shortcuts");
    h.commands.borrow_mut().clear();
    h.edit("Ctrl+V");
    assert!(h.ui.window.global::<KeyboardEditorView>().get_can_assign());
    assert!(
        h.ui.window
            .global::<KeyboardEditorView>()
            .get_used_by()
            .contains("Paste")
    );
    assert!(
        h.commands
            .borrow()
            .iter()
            .all(|command| !matches!(command, Command::SavePreferences { .. })),
        "a conflicting shortcut must not partly save"
    );
    h.edit("Ctrl+Alt+Y");
    ui::click_popup(&h.ui.window, "Assign", AccessibleRole::Button);
    h.draw();
    assert!(
        h.ui.window
            .global::<KeyboardEditorView>()
            .get_aliases()
            .iter()
            .any(|key| key == "Ctrl+Alt+Y")
    );
    assert!(
        h.commands
            .borrow()
            .iter()
            .all(|command| !matches!(command, Command::SavePreferences { .. }))
    );
    let can_assign = || view.get_can_assign();
    assert!(!can_assign(), "assigning consumes the captured shortcut");
    let assigned = aliases().len();
    assert_eq!(assigned, defaults.len() + 1);
    let click = |h: &mut Harness, label: &str| {
        ui::click_popup(&h.ui.window, label, AccessibleRole::Button);
        h.draw();
    };
    let confirmation =
        || ui::try_popup_item(&window, "Reset all shortcuts", AccessibleRole::Button);
    click(&mut h, "Remove");
    assert_eq!(aliases().len(), assigned - 1, "Remove drops one alias");
    assert!(!can_assign(), "Remove leaves nothing to assign");
    click(&mut h, "Remove");
    assert_eq!(aliases().len(), assigned - 2, "Remove drops one alias");
    assert!(!can_assign(), "Remove leaves nothing to assign");
    click(&mut h, "Restore command");
    assert_eq!(
        aliases(),
        defaults,
        "Restore command brings back its defaults"
    );
    assert!(!can_assign(), "Restore command leaves nothing to assign");
    // Customize two commands again, so that only a reset of every command can
    // bring back both default maps.
    click(&mut h, "Remove");
    assert_eq!(
        aliases(),
        defaults[1..].to_vec(),
        "Remove drops the selected (first) alias"
    );
    h.select_action("files.rename");
    let rename_defaults = aliases();
    assert!(!rename_defaults.is_empty(), "Rename has a default shortcut");
    click(&mut h, "Remove");
    let rename_custom = aliases();
    assert_eq!(rename_custom.len(), rename_defaults.len() - 1);
    click(&mut h, "Restore all defaults");
    assert!(
        confirmation().is_some(),
        "restoring every default asks for confirmation first"
    );
    assert_eq!(
        aliases(),
        rename_custom,
        "nothing changes before confirming"
    );
    assert!(
        !can_assign(),
        "asking for confirmation leaves nothing to assign"
    );
    click(&mut h, "Reset all shortcuts");
    assert!(
        confirmation().is_none(),
        "the confirmation closes after the reset"
    );
    assert_eq!(aliases(), rename_defaults, "the reset restores Rename");
    assert!(!can_assign(), "the reset leaves nothing to assign");
    h.select_action("files.copy");
    assert_eq!(aliases(), defaults, "the reset restores Copy as well");
    // The editor accepts a new capture after the reset, and the custom chord is
    // free again.
    h.edit("Ctrl+Alt+Y");
    assert!(
        can_assign(),
        "Ctrl+Alt+Y is unassigned again after the reset"
    );
    assert!(
        h.commands
            .borrow()
            .iter()
            .all(|command| !matches!(command, Command::SavePreferences { .. })),
        "editing stays a draft until Options OK"
    );
    ui::click_popup(&h.ui.window, "Cancel", AccessibleRole::Button);
    h.ui.window.invoke_focus_files();
    h.commands.borrow_mut().clear();
    ui::chord(&h.ui.window, &[Key::Control], "c");
    assert!(matches!(
        h.commands.borrow().last(),
        Some(Command::CopyFiles { .. })
    ));
}

#[test]
fn in_session_reassignment_updates_the_bottom_caption_and_rendered_help() {
    let (mut h, windows) = native_help_harness(&[]);
    h.open_keyboard();
    h.select_action("files.rename");
    ui::click_popup(&h.ui.window, "Remove", AccessibleRole::Button);
    h.draw();
    h.edit("Ctrl+Alt+R");
    ui::click_popup(&h.ui.window, "Assign", AccessibleRole::Button);
    h.draw();
    h.commit();
    h.draw();
    ui::root_item(&h.ui.window, "F2 — unavailable", AccessibleRole::Button);
    let root_text = ui::text_values(ItemRc::new_root(
        WindowInner::from_pub(h.ui.window.window()).component(),
    ));
    assert!(!root_text.iter().any(|text| text == "F2 Rename"));
    assert!(!ui::has_popup(&h.ui.window), "OK closed Options");
    assert_eq!(
        h.ui.window.get_focused_pane(),
        0,
        "OK returns focus to the active panel"
    );
    ui::key(&h.ui.window, Key::F1);
    h.draw();
    let child = native_help(&windows, &h.ui.window, "keyboard-help-reassigned-rename");
    let inner = WindowInner::from_pub(child.window());
    let text = ui::text_values(ItemRc::new_root(inner.component()))
        .iter()
        .map(|text| text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("Rename focused item — Ctrl+Alt+R"));
    assert!(!text.contains("Rename focused item — F2"));
}

#[test]
fn clear_and_restore_command_are_enabled_only_when_they_change_something() {
    // Copy's saved shortcut is its default one; Rename's is not.
    let mut h = Harness::new(&[
        ("files.copy", &["Ctrl+C", "Ctrl+Insert"]),
        ("files.rename", &["Ctrl+Alt+R"]),
    ]);
    h.open_keyboard();
    let window = h.ui.window.clone_strong();
    let view = window.global::<KeyboardEditorView>();
    let aliases = || {
        view.get_aliases()
            .iter()
            .map(|key| key.to_string())
            .collect::<Vec<_>>()
    };
    let enabled = |label: &str| {
        ui::popup_item(&window, label, AccessibleRole::Button)
            .accessible_string_property(AccessibleStringProperty::Enabled)
            .is_some_and(|value| value == "true")
    };
    h.select_action("files.copy");
    assert_eq!(aliases(), ["Ctrl+C", "Ctrl+Insert"]);
    assert!(!enabled("Clear"), "nothing is captured");
    assert!(
        !enabled("Restore command"),
        "Copy already has its default shortcut"
    );
    h.edit("Ctrl+Alt+Y");
    assert!(enabled("Clear"), "a captured shortcut can be cleared");
    assert!(
        enabled("Restore command"),
        "Restore command discards a captured shortcut too"
    );
    ui::click_popup(&window, "Clear", AccessibleRole::Button);
    h.draw();
    assert!(view.get_candidate().is_empty());
    assert!(!enabled("Clear"));
    assert!(!enabled("Restore command"));
    // A changed command can be restored once.
    h.select_action("files.rename");
    assert_eq!(aliases(), ["Ctrl+Alt+R"]);
    assert!(enabled("Restore command"));
    ui::click_popup(&window, "Restore command", AccessibleRole::Button);
    h.draw();
    assert_eq!(aliases(), ["F2"], "Restore command brings back F2");
    assert!(
        !enabled("Restore command"),
        "Rename has its default shortcut again"
    );
    // Removing a default shortcut changes the command as well.
    ui::click_popup(&window, "Remove", AccessibleRole::Button);
    h.draw();
    assert!(aliases().is_empty());
    assert!(enabled("Restore command"));
}

#[test]
fn restoring_unchanged_defaults_also_discards_the_unsaved_editor_draft() {
    let mut h = Harness::new(&[]);
    h.open_keyboard();
    h.select_action("files.copy");
    h.edit("Ctrl+Alt+Y");
    ui::click_popup(&h.ui.window, "Restore command", AccessibleRole::Button);
    h.draw();
    assert!(
        h.ui.window
            .global::<KeyboardEditorView>()
            .get_candidate()
            .is_empty()
    );
    assert!(!h.ui.window.global::<KeyboardEditorView>().get_can_assign());
    ui::click_popup(&h.ui.window, "OK", AccessibleRole::Button);
    let sent = h.commands.borrow();
    let saved = sent
        .iter()
        .rev()
        .find_map(|command| match command {
            Command::SavePreferences { preferences, .. } => Some(preferences),
            _ => None,
        })
        .expect("OK saves the restored default binding");
    assert_eq!(
        ShortcutMap::new(&saved.shortcuts)
            .unwrap()
            .bindings("files.copy")
            .unwrap()[0]
            .display(),
        "Ctrl+C"
    );
}

#[test]
fn remapped_clear_files_uses_effective_binding_and_preserves_editor_focus() {
    let h = Harness::new(&[("selection.clear-files", &["Ctrl+Alt+Y"])]);
    ui::chord(&h.ui.window, &[Key::Control], "d");
    assert!(
        matches!(h.commands.borrow().last(), Some(Command::Selection(request))
        if matches!(request.action, SelectionAction::Bulk(SelectionOperation::Clear)))
    );
    h.commands.borrow_mut().clear();
    ui::chord(&h.ui.window, &[Key::Control, Key::Alt], "y");
    assert!(
        matches!(h.commands.borrow().last(), Some(Command::Selection(request))
        if matches!(request.action, SelectionAction::Bulk(SelectionOperation::ClearFilesOnly)))
    );
    h.commands.borrow_mut().clear();
    h.ui.window.invoke_set_command("editable text".into(), 13);
    ui::chord(&h.ui.window, &[Key::Control], "d");
    ui::chord(&h.ui.window, &[Key::Control, Key::Shift], "d");
    ui::chord(&h.ui.window, &[Key::Control, Key::Alt], "y");
    assert!(
        h.commands.borrow().is_empty(),
        "text focus cannot clear panel marks"
    );
}

/// The selection operations the keys dispatch, in order.
fn bulk_operations(h: &Harness, keys: &[(bool, &str)]) -> Vec<Option<SelectionOperation>> {
    keys.iter()
        .map(|&(shift, key)| {
            h.commands.borrow_mut().clear();
            let modifiers: &[Key] = if shift {
                &[Key::Control, Key::Shift]
            } else {
                &[Key::Control]
            };
            ui::chord(&h.ui.window, modifiers, key);
            let sent = h.commands.borrow();
            let selections = sent
                .iter()
                .filter_map(|command| match command {
                    Command::Selection(request) => match request.action {
                        SelectionAction::Bulk(operation) => Some(operation),
                        _ => None,
                    },
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert!(
                selections.len() <= 1,
                "a chord dispatches at most one action: {selections:?}"
            );
            selections.first().copied()
        })
        .collect()
}

const SELECTION_KEYS: [(bool, &str); 6] = [
    (false, "a"),
    (true, "a"),
    (false, "d"),
    (true, "d"),
    (false, "i"),
    (true, "i"),
];

#[test]
fn default_selection_keys_include_folders_and_shift_keeps_them() {
    use SelectionOperation::{All, Clear, ClearFilesOnly, FilesOnly, Invert, InvertAll};
    let h = Harness::new(&[]);
    assert_eq!(
        bulk_operations(&h, &SELECTION_KEYS),
        [
            Some(All),
            Some(FilesOnly),
            Some(Clear),
            Some(ClearFilesOnly),
            Some(InvertAll),
            Some(Invert)
        ]
    );
}

#[test]
fn saved_legacy_select_and_clear_bindings_keep_their_original_operations() {
    use SelectionOperation::{All, Clear, ClearFilesOnly, FilesOnly, Invert};
    // The old defaults written out explicitly keep their actions; the Shift keys of
    // actions nobody changed take their new defaults.
    let h = Harness::new(&[
        ("selection.all", &["Ctrl+Shift+A"]),
        ("selection.files", &["Ctrl+A"]),
        ("selection.clear", &["Ctrl+D"]),
        ("selection.invert", &["Ctrl+I"]),
    ]);
    assert_eq!(
        bulk_operations(&h, &SELECTION_KEYS),
        [
            Some(FilesOnly),
            Some(All),
            Some(Clear),
            Some(ClearFilesOnly),
            Some(Invert),
            None
        ],
        "Ctrl+Shift+I: Invert files only keeps only its saved Ctrl+I, and Invert \
         top-level files and folders yields that key"
    );
}

#[test]
fn saved_plain_select_and_clear_bindings_leave_the_new_shift_defaults_in_place() {
    use SelectionOperation::{All, Clear, ClearFilesOnly, FilesOnly, Invert, InvertAll};
    let h = Harness::new(&[
        ("selection.all", &["Ctrl+A"]),
        ("selection.clear", &["Ctrl+D"]),
    ]);
    assert_eq!(
        bulk_operations(&h, &SELECTION_KEYS),
        [
            Some(All),
            Some(FilesOnly),
            Some(Clear),
            Some(ClearFilesOnly),
            Some(InvertAll),
            Some(Invert)
        ]
    );
}

/// The listed commands: label, shortcuts and whether each is the selected one.
fn listed_commands(view: &KeyboardEditorView) -> Vec<(String, String, bool)> {
    view.get_commands()
        .iter()
        .map(|row| (row.label.to_string(), row.aliases.to_string(), row.selected))
        .collect()
}

fn heading_state(window: &midnight_ui::MainWindow, title: &str) -> String {
    ui::popup_item(window, &format!("Sort by {title}"), AccessibleRole::Button)
        .accessible_string_property(AccessibleStringProperty::Value)
        .unwrap_or_default()
        .to_string()
}

#[test]
fn command_headings_sort_the_listed_commands_and_keep_the_selected_one() {
    let mut h = Harness::new(&[]);
    h.open_keyboard();
    let window = h.ui.window.clone_strong();
    let view = window.global::<KeyboardEditorView>();
    // In catalog order, nothing sorted.
    let catalog = listed_commands(&view);
    assert_eq!(heading_state(&window, "Command"), "Not sorted");
    h.select_action("files.copy");
    let selected = view.get_selected_id();
    let filtered = listed_commands(&view);
    ui::click_popup(&window, "Search commands", AccessibleRole::TextInput);
    ui::chord(&window, &[Key::Control], "a");
    ui::key(&window, Key::Backspace);
    h.draw();
    assert_eq!(listed_commands(&view).len(), catalog.len());
    ui::click_popup(&window, "Sort by Command", AccessibleRole::Button);
    h.draw();
    assert_eq!(heading_state(&window, "Command"), "Ascending");
    assert_eq!(heading_state(&window, "Shortcuts"), "Not sorted");
    assert!(ui::try_popup_item(&window, "Command ↑", AccessibleRole::Text).is_some());
    let ascending = listed_commands(&view);
    assert_ne!(ascending, catalog);
    let mut same: Vec<_> = ascending.iter().map(|row| row.0.clone()).collect();
    same.sort();
    let mut expected: Vec<_> = catalog.iter().map(|row| row.0.clone()).collect();
    expected.sort();
    assert_eq!(same, expected, "the same commands, in another order");
    let at = |rows: &[(String, String, bool)]| rows.iter().position(|row| row.2).unwrap();
    assert_eq!(
        view.get_selected_id(),
        selected,
        "the command stays selected"
    );
    assert_eq!(view.get_selected_row() as usize, at(&ascending));
    // A second click turns the direction.
    ui::click_popup(&window, "Sort by Command", AccessibleRole::Button);
    h.draw();
    assert_eq!(heading_state(&window, "Command"), "Descending");
    let mut descending = listed_commands(&view);
    descending.reverse();
    assert_eq!(descending, ascending);
    assert_eq!(view.get_selected_id(), selected);
    // The arrows move through the commands as they are shown.
    let shown = listed_commands(&view);
    let row = view.get_selected_row() as usize;
    view.invoke_move_selection(1);
    h.draw();
    assert_eq!(view.get_selected_row() as usize, row + 1);
    assert_eq!(view.get_selected_label().as_str(), shown[row + 1].0);
    // By shortcuts: commands without one come last in either direction; the filter keeps
    // the sort.
    for (state, clicks) in [("Ascending", 1), ("Descending", 1)] {
        for _ in 0..clicks {
            ui::click_popup(&window, "Sort by Shortcuts", AccessibleRole::Button);
            h.draw();
        }
        assert_eq!(heading_state(&window, "Shortcuts"), state);
        let rows = listed_commands(&view);
        let first_empty = rows.iter().position(|row| row.1.is_empty()).unwrap();
        assert!(first_empty > 0, "{state}");
        assert!(
            rows[first_empty..].iter().all(|row| row.1.is_empty()),
            "{state}"
        );
    }
    h.select_action("files.copy");
    assert_eq!(heading_state(&window, "Shortcuts"), "Descending");
    let mut rows = listed_commands(&view);
    rows.sort();
    let mut expected = filtered.clone();
    expected.sort();
    assert_eq!(rows, expected, "the filter's commands");
}

#[test]
fn the_shortcuts_column_resizes_at_its_grip_and_rows_follow() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let mut h = Harness::new(&[]);
    h.open_keyboard();
    h.select_action("files.copy");
    let window = h.ui.window.clone_strong();
    let view = window.global::<KeyboardEditorView>();
    let aliases = view
        .get_commands()
        .iter()
        .find(|row| row.selected)
        .unwrap()
        .aliases;
    let bounds = |label: &str, role| {
        let item = ui::popup_item(&window, label, role);
        let rect = item.geometry();
        (item.map_to_native_window(rect.origin), rect.size)
    };
    let heading = || bounds("Sort by Shortcuts", AccessibleRole::Button);
    let (origin, before) = heading();
    // The shortcuts end where their heading ends and take no more of the column than
    // they need.
    let (cell, size) = bounds(&aliases, AccessibleRole::Text);
    assert!(
        size.width <= before.width + 0.5
            && (cell.x + size.width - origin.x - before.width).abs() < 0.5,
        "{cell:?} {size:?} under {origin:?} {before:?}"
    );
    let from = slint::LogicalPosition::new(origin.x - 4.0, origin.y + before.height / 2.0);
    let to = slint::LogicalPosition::new(from.x - 40.0, from.y);
    ui::pointer_button(&window, from, PointerEventButton::Left, true);
    for step in 1..=4 {
        let position = slint::LogicalPosition::new(from.x - 10.0 * step as f32, from.y);
        window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
    }
    ui::pointer_button(&window, to, PointerEventButton::Left, false);
    h.draw();
    let (moved, after) = heading();
    assert!(
        (after.width - before.width - 40.0).abs() <= 1.0,
        "{before:?} -> {after:?}"
    );
    let (cell, size) = bounds(&aliases, AccessibleRole::Text);
    assert!(
        size.width <= after.width + 0.5
            && (cell.x + size.width - moved.x - after.width).abs() < 0.5,
        "the rows follow the heading"
    );
    // A double click on the grip gives the column its own width again.
    let grip = slint::LogicalPosition::new(moved.x - 4.0, from.y);
    for _ in 0..2 {
        ui::pointer_button(&window, grip, PointerEventButton::Left, true);
        ui::pointer_button(&window, grip, PointerEventButton::Left, false);
    }
    h.draw();
    assert!((heading().1.width - before.width).abs() < 0.5);
    assert_eq!(view.get_shortcuts_width(), 0.0);
}

/// A command's name is not shortened while its row has room for it: its shortcuts end at
/// the row's end and take only the width they need, so a short shortcut (".") leaves the
/// rest of its column to the name, in the smallest window too.
#[test]
fn a_command_with_a_short_shortcut_shows_its_whole_name_in_a_narrow_window() {
    use i_slint_core::{
        items::{ComplexText, Item},
        layout::Orientation,
    };
    let mut h = Harness::new(&[]);
    h.open_keyboard();
    // A font a little larger than the default: the name needs more than three fifths of
    // the row, which the Shortcuts column left it.
    h.ui.window.invoke_apply_fonts("".into(), 16, 16);
    for (width, height) in [(320, 200), (480, 360)] {
        // Drawn without a refresh, which would apply the preferences' font again.
        h.ui.resize(width, height);
        let name = ui::popup_item(
            &h.ui.window,
            "Open other panel's folder",
            AccessibleRole::Text,
        );
        let adapter = name.window_adapter().unwrap();
        let needed = name
            .downcast::<ComplexText>()
            .unwrap()
            .as_pin_ref()
            .layout_info(Orientation::Horizontal, -1.0, &adapter, &name)
            .preferred;
        let shown = name.geometry().width();
        assert!(
            needed <= shown + 1.0,
            "{width}x{height}: the name needs {needed}px and has {shown}px"
        );
        let period = ui::popup_item(&h.ui.window, ".", AccessibleRole::Text);
        let heading = ui::popup_item(&h.ui.window, "Sort by Shortcuts", AccessibleRole::Button);
        let end = |item: &ItemRc| {
            item.map_to_native_window(item.geometry().origin).x + item.geometry().width()
        };
        assert!(
            (end(&period) - end(&heading)).abs() < 0.5,
            "{width}x{height}: the shortcut ends where its heading ends"
        );
    }
}
