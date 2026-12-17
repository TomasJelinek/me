//! Duplicate in the Custom Commands list: a full copy below the selection, selected.
use crate::presenter::Presenter;
use midnight_core::*;
use std::sync::Arc;

fn program(id: &str, name: &str) -> UserCommand {
    UserCommand {
        id: UserCommandId::new(id).unwrap(),
        name: name.into(),
        enabled: true,
        toolbar_label: None,
        icon: None,
        working_directory: "${active.path}".into(),
        launch: UserCommandLaunch::Single,
        invocation: UserCommandInvocation::Program {
            executable: std::env::temp_dir().join("fixture-tool.exe"),
            arguments: vec![],
        },
        output: Default::default(),
    }
}

/// Every setting differs from a new command's, so that a field left behind shows.
fn detailed() -> UserCommand {
    UserCommand {
        id: UserCommandId::new("detailed").unwrap(),
        name: "Build 文档".into(),
        enabled: false,
        toolbar_label: Some("Build label".into()),
        icon: Some(std::env::temp_dir().join("build icon 文档.ico")),
        working_directory: "${other.path}".into(),
        launch: UserCommandLaunch::PerItem,
        invocation: UserCommandInvocation::Program {
            executable: std::env::temp_dir().join("build tool 文档.exe"),
            arguments: vec!["--file".into(), "${file.path}".into(), String::new()],
        },
        output: UserCommandOutput {
            mode: UserCommandOutputMode::Window,
            close_on_success: true,
        },
    }
}

fn separator() -> UserCommand {
    UserCommand {
        id: UserCommandId::new("group").unwrap(),
        name: "Tools".into(),
        enabled: true,
        toolbar_label: None,
        icon: None,
        working_directory: String::new(),
        launch: UserCommandLaunch::Single,
        invocation: UserCommandInvocation::Separator,
        output: Default::default(),
    }
}

fn setup(commands: Vec<UserCommand>, selected: &str) -> Presenter {
    let root = std::env::temp_dir().join("duplicate commands 文档");
    let mut p = Presenter::new(root.clone(), root);
    p.preferences.loaded = true;
    p.preferences.values.user_commands = Arc::new(commands);
    p.sync_user_command_settings();
    p.select_user_command_setting(selected);
    p
}

fn ids(p: &Presenter) -> Vec<&str> {
    p.preferences
        .values
        .user_commands
        .iter()
        .map(|command| command.id.as_str())
        .collect()
}

#[test]
fn duplicate_inserts_a_full_copy_below_and_selects_it_leaving_the_original_unchanged() {
    let original = detailed();
    let mut p = setup(
        vec![
            program("first", "First"),
            original.clone(),
            program("last", "Last"),
        ],
        "detailed",
    );
    p.preferences.values.shortcuts = vec![ShortcutBinding {
        action: original.id.action(),
        keys: vec![],
    }];
    let token = p.user_command_settings.token();
    assert!(p.duplicate_user_command_setting(&token, &|_| true));

    let commands = p.preferences.values.user_commands.clone();
    assert_eq!(commands.len(), 4);
    assert_eq!(commands[0].id.as_str(), "first");
    assert_eq!(commands[1], original, "the original is unchanged");
    assert_eq!(commands[3].id.as_str(), "last");
    let copy = &commands[2];
    assert_ne!(copy.id, original.id);
    assert_eq!(copy.name, "Build 文档 (copy)");
    assert_eq!(
        *copy,
        UserCommand {
            id: copy.id.clone(),
            name: copy.name.clone(),
            ..original.clone()
        },
        "every other setting is copied"
    );
    let state = &p.user_command_settings;
    assert_eq!(state.selected.as_ref(), Some(&copy.id));
    assert!(!state.dirty && !state.new);
    assert!(state.error.is_empty(), "{}", state.error);
    assert_eq!(p.user_command_settings_form().unwrap().id, copy.id.as_str());
    // A key runs one command: the shortcut stays with the original only.
    assert_eq!(
        p.preferences.values.shortcuts,
        vec![ShortcutBinding {
            action: original.id.action(),
            keys: vec![],
        }]
    );

    // A second copy of the original, and a copy of the copy, are told apart.
    p.select_user_command_setting("detailed");
    let token = p.user_command_settings.token();
    assert!(p.duplicate_user_command_setting(&token, &|_| true));
    assert_eq!(
        p.preferences.values.user_commands[2].name,
        "Build 文档 (copy 2)"
    );
    let token = p.user_command_settings.token();
    assert!(p.duplicate_user_command_setting(&token, &|_| true));
    assert_eq!(
        p.preferences.values.user_commands[3].name,
        "Build 文档 (copy 3)"
    );
    let unique: std::collections::HashSet<_> = ids(&p).into_iter().collect();
    assert_eq!(unique.len(), 6);
}

#[test]
fn a_separator_is_duplicated_as_a_separator_below_it() {
    let mut p = setup(vec![separator(), program("tool", "Tool")], "group");
    let token = p.user_command_settings.token();
    assert!(p.duplicate_user_command_setting(&token, &|_| true));
    let commands = &p.preferences.values.user_commands;
    assert_eq!(commands[0], separator());
    assert_eq!(commands[1].name, "Tools (copy)");
    assert!(matches!(
        commands[1].invocation,
        UserCommandInvocation::Separator
    ));
    assert_eq!(commands[2].id.as_str(), "tool");
    assert_eq!(
        p.user_command_settings.selected.as_ref(),
        Some(&commands[1].id)
    );
    assert!(!p.user_command_settings.can_preview);
}

#[test]
fn duplicate_does_nothing_without_a_saved_selection_or_with_a_draft_or_stale_token() {
    let mut p = setup(vec![program("first", "First")], "first");
    let saved = p.preferences.values.user_commands.clone();
    let refused = |_: Command| -> bool { panic!("a refused duplicate staged settings") };

    let stale = p.user_command_settings.token();
    p.select_user_command_setting("first");
    assert!(!p.duplicate_user_command_setting(&stale, &refused));

    p.user_command_settings.selected = None;
    let token = p.user_command_settings.token();
    assert!(!p.duplicate_user_command_setting(&token, &refused));

    p.select_user_command_setting("first");
    p.new_user_command_setting();
    let token = p.user_command_settings.token();
    assert!(!p.duplicate_user_command_setting(&token, &refused));
    assert!(p.user_command_settings.new, "the new draft stays");

    assert!(Arc::ptr_eq(&saved, &p.preferences.values.user_commands));
}

#[test]
fn duplicate_is_refused_with_a_message_at_128_commands() {
    let commands = (0..MAX_USER_COMMANDS)
        .map(|index| program(&format!("saved-{index}"), "Saved command"))
        .collect();
    let mut p = setup(commands, "saved-0");
    let saved = p.preferences.values.user_commands.clone();
    let token = p.user_command_settings.token();
    assert!(!p.duplicate_user_command_setting(&token, &|_| panic!("over the limit")));
    assert!(!p.user_command_settings.error.is_empty());
    assert_eq!(
        p.user_command_settings.selected.as_ref().unwrap().as_str(),
        "saved-0"
    );
    assert!(Arc::ptr_eq(&saved, &p.preferences.values.user_commands));
}

#[test]
fn a_command_kept_for_another_platform_also_fills_the_last_slot() {
    let commands = (0..MAX_USER_COMMANDS - 1)
        .map(|index| program(&format!("saved-{index}"), "Saved command"))
        .collect();
    let mut p = setup(commands, "saved-0");
    assert!(p.has_room_for_user_command());
    p.preferences.values.foreign_settings = vec![ForeignSetting {
        kind: ForeignSettingKind::UserCommand {
            position: MAX_USER_COMMANDS - 1,
            id: UserCommandId::new("other-platform").unwrap(),
            name: "Other tool".into(),
        },
        system: PathSystem::CURRENT.other(),
        location: "Other tool".into(),
        stored: "{}".into(),
    }]
    .into();
    assert!(!p.has_room_for_user_command());
    let token = p.user_command_settings.token();
    assert!(!p.duplicate_user_command_setting(&token, &|_| panic!("over the limit")));
    assert_eq!(
        p.preferences.values.user_commands.len(),
        MAX_USER_COMMANDS - 1
    );
}
