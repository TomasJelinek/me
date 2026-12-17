//! Duplicate on the selected Custom Command row, through its accessible button.
use super::*;
use i_slint_core::{
    accessibility::AccessibleStringProperty,
    item_tree::ItemRc,
    items::{ClippedImage, ImageItem},
    window::{WindowInner, WindowKind},
};
use slint::platform::WindowEvent;
use std::ops::ControlFlow;

impl Harness {
    fn check_action_tooltip(&mut self, label: &str, expected: &str) {
        let item = ui::popup_item(&self.ui.window, label, AccessibleRole::Button);
        let area = item.geometry();
        let at = item.map_to_native_window(area.origin);
        let window = self.ui.window.clone_strong();
        window.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(
                at.x + area.width() / 2.0,
                at.y + area.height() / 2.0,
            ),
        });
        self.ui.draw();
        self.advance(650);
        let inner = WindowInner::from_pub(window.window());
        let tip = inner
            .active_popups()
            .iter()
            .find(|popup| matches!(popup.window_kind, WindowKind::ToolTip))
            .map(|popup| popup.component.clone())
            .unwrap_or_else(|| panic!("hovering {label} opened no tooltip"));
        let texts = ui::visible_text_values(ItemRc::new_root(tip));
        let title = texts
            .iter()
            .find(|text| !text.trim().is_empty())
            .and_then(|text| text.lines().next())
            .unwrap_or_default();
        assert!(
            title == expected
                || title
                    .strip_prefix(expected)
                    .is_some_and(|rest| rest.starts_with(" (")),
            "{label} tooltip should name {expected:?}; shown {texts:?}"
        );
        window.window().dispatch_event(WindowEvent::PointerExited);
        self.ui.draw();
    }

    fn button_enabled(&self, label: &str) -> bool {
        ui::popup_item(&self.ui.window, label, AccessibleRole::Button)
            .accessible_string_property(AccessibleStringProperty::Enabled)
            .is_some_and(|value| value == "true")
    }
}

#[test]
fn duplicate_button_copies_the_selection_below_it_selects_the_copy_and_stays_in_options() {
    let mut h = Harness::new();
    h.open();
    assert!(h.button_enabled("Duplicate Custom Command"));
    for width in [1340, 320] {
        h.ui.resize(width, 820);
        let row = ui::popup_item(
            &h.ui.window,
            "First command · Program · program.exe · Single",
            AccessibleRole::ListItem,
        );
        let row_box = row.geometry();
        let row_at = row.map_to_native_window(row_box.origin);
        let mut previous_right = row_at.x.max(0.0);
        let right = (row_at.x + row_box.width()).min(width as f32);
        for label in [
            "Move Custom Command up",
            "Move Custom Command down",
            "Duplicate Custom Command",
            "Delete Custom Command",
        ] {
            let item = ui::popup_item(&h.ui.window, label, AccessibleRole::Button);
            let area = item.geometry();
            let at = item.map_to_native_window(area.origin);
            assert!(area.width() > 0.0 && area.height() > 0.0);
            assert!(
                at.y >= row_at.y - 1.0 && at.y + area.height() <= row_at.y + row_box.height() + 1.0,
                "{label} belongs inside the selected command row at {width} px"
            );
            assert!(
                at.x >= previous_right - 1.0 && at.x + area.width() <= right + 1.0,
                "{label} must follow the previous control and fit the row at {width} px"
            );
            previous_right = at.x + area.width();
        }
        let duplicate = ui::popup_item(
            &h.ui.window,
            "Duplicate Custom Command",
            AccessibleRole::Button,
        );
        assert_eq!(
            duplicate
                .accessible_string_property(AccessibleStringProperty::Description)
                .as_deref(),
            Some("Insert a copy of the selected item below it")
        );
        let area = duplicate.geometry();
        assert!(
            (area.width() - row_box.height()).abs() <= 1.0
                && (area.height() - row_box.height()).abs() <= 1.0,
            "Duplicate has a square row-height target at {width} px"
        );
        assert!(
            ui::visible_text_values(duplicate.clone())
                .iter()
                .all(|text| text.trim().is_empty()),
            "Duplicate has no visible text at {width} px"
        );
        let glyph = duplicate.visit_descendants(|item| {
            if item.is_visible()
                && item.geometry().width() > 1.0
                && (item.downcast::<ImageItem>().is_some()
                    || item.downcast::<ClippedImage>().is_some())
            {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        assert!(glyph.is_some(), "Duplicate shows its icon at {width} px");
    }

    h.action("Duplicate Custom Command");
    h.ui.draw();
    let rows = h.rows();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].id, "one");
    assert_eq!(rows[1].name, "First command (copy)");
    assert!(rows[1].selected && !rows[0].selected);
    assert_eq!(rows[2].id, "two");
    let view = h.ui.window.global::<UserCommandSettingsView>();
    assert_eq!(view.get_selected_index(), 1);
    assert_eq!(view.get_draft().name, "First command (copy)");
    assert_eq!(view.get_draft().id, rows[1].id);
    assert_eq!(
        h.save_count(),
        0,
        "Duplicate stages the copy inside Options"
    );

    h.action("OK");
    let saved = h.latest().user_commands;
    assert_eq!(saved.len(), 3);
    let original = &saved[0];
    assert_eq!(original.id.as_str(), "one");
    assert_eq!(original.name, "First command", "the original is unchanged");
    assert_eq!(
        saved[1],
        UserCommand {
            id: saved[1].id.clone(),
            name: "First command (copy)".into(),
            ..original.clone()
        },
        "every other setting is copied"
    );
    assert!(
        h.commands
            .borrow()
            .iter()
            .all(|command| !matches!(command, Command::ExecuteUserCommand(_)))
    );
}

#[test]
fn removing_a_retained_command_frees_a_slot_in_the_open_options_session() {
    let preferences = UserPreferences {
        foreign_settings: vec![ForeignSetting {
            kind: ForeignSettingKind::UserCommand {
                position: MAX_USER_COMMANDS - 1,
                id: UserCommandId::new("other-platform").unwrap(),
                name: "Other tool".into(),
            },
            system: PathSystem::CURRENT.other(),
            location: "Other tool".into(),
            stored: "{}".into(),
        }]
        .into(),
        ..UserPreferences::default()
    };
    let mut h = Harness::with_count_and_preferences(MAX_USER_COMMANDS - 1, preferences);
    h.open();
    assert!(!h.button_enabled("Add command"));
    assert!(!h.button_enabled("Duplicate Custom Command"));

    h.ui.window.set_options_topic_index(0);
    h.ui.draw();
    h.action("Remove Custom command “Other tool”");
    h.ui.window.set_options_topic_index(9);
    h.ui.draw();
    assert!(h.button_enabled("Add command"));
    assert!(h.button_enabled("Duplicate Custom Command"));
    h.action("Duplicate Custom Command");
    h.ui.draw();
    assert_eq!(h.rows().len(), MAX_USER_COMMANDS);
    assert!(!h.button_enabled("Add command"));
    assert!(!h.button_enabled("Duplicate Custom Command"));
    assert_eq!(h.save_count(), 0);
}

#[test]
fn duplicate_is_disabled_on_dirty_drafts_and_absent_when_the_list_is_empty() {
    let mut h = Harness::new();
    h.open();
    h.text("Command name", "Unsaved change to the original");
    h.settle();
    assert!(!h.button_enabled("Duplicate Custom Command"));
    h.action("Cancel Custom Command draft");
    h.ui.draw();
    assert!(h.button_enabled("Duplicate Custom Command"));
    h.action("Add command");
    h.ui.draw();
    assert!(
        !h.button_enabled("Duplicate Custom Command"),
        "an unsaved draft has nothing to copy"
    );
    h.action("Cancel Custom Command draft");
    h.ui.draw();
    h.action("Delete Custom Command");
    h.ui.draw();
    h.action("Delete Custom Command");
    h.ui.draw();
    assert!(h.rows().is_empty());
    assert!(
        ui::try_popup_item(
            &h.ui.window,
            "Duplicate Custom Command",
            AccessibleRole::Button
        )
        .is_none()
    );
}

#[test]
fn command_and_argument_row_actions_name_their_effect_on_hover() {
    let mut h = Harness::new();
    h.open();
    assert!(!h.button_enabled("Move Custom Command up"));
    for width in [320, 1340] {
        h.ui.resize(width, 820);
        for (label, expected) in [
            (
                "Reorder First command",
                "Drag to reorder this command, or use Alt+Up or Alt+Down in the list.",
            ),
            ("Move Custom Command up", "Move command up"),
            ("Move Custom Command down", "Move command down"),
            ("Duplicate Custom Command", "Duplicate"),
            ("Delete Custom Command", "Remove command (Delete)"),
        ] {
            h.check_action_tooltip(label, expected);
        }
    }
    for value in ["status", "--short"] {
        popup_scroll::click(&mut h.ui, "Add argument", AccessibleRole::Button);
        ui::key(&h.ui.window, value);
        h.settle();
    }
    // The inline argument buttons sit beside the field in the wide form.
    popup_scroll::click(&mut h.ui, "Command argument 2", AccessibleRole::TextInput);
    assert!(!h.button_enabled("Move argument 2 down"));
    for label in [
        "Move argument 2 up",
        "Move argument 2 down",
        "Remove argument 2",
    ] {
        h.check_action_tooltip(label, label);
    }
}
