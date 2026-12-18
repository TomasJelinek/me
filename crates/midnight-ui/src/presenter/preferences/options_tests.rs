use super::*;
use std::{cell::RefCell, io};

fn loaded() -> Presenter {
    let mut p = Presenter::new("left".into(), "right".into());
    p.preferences_loaded(Ok(UserPreferences::default()));
    p
}

#[test]
fn striped_rows_preview_cancel_restores_and_ok_saves() {
    let mut p = loaded();
    assert!(p.preferences.values.striped_rows);
    p.begin_options();
    p.change_striped_rows(false, &|_| panic!("preview cannot save"));
    assert!(
        !p.preferences.values.striped_rows,
        "the panels preview plain rows"
    );
    assert!(p.preferences.persistable_values().striped_rows);
    p.cancel_options(&|_| panic!("Cancel cannot save"));
    assert!(p.preferences.values.striped_rows);

    p.begin_options();
    p.change_striped_rows(false, &|_| panic!("preview cannot save"));
    let commands = RefCell::new(Vec::new());
    p.accept_options(&|command| {
        commands.borrow_mut().push(command);
        true
    });
    let writes = saved(&commands.borrow());
    assert_eq!(writes.len(), 1);
    assert!(!writes[0].1.striped_rows);
    p.preferences_saved(writes[0].0, Ok(()));
    assert!(!p.preferences.persistable_values().striped_rows);
}

#[test]
fn drop_confirmation_uses_the_committed_policy_until_options_save_succeeds() {
    let mut p = loaded();
    p.begin_options();
    p.change_drop_confirmation(0, &|_| panic!("preview cannot save"));
    assert_eq!(
        p.preferences.values.drop_confirmation,
        DropConfirmation::Never
    );
    assert_eq!(
        p.preferences.persistable_values().drop_confirmation,
        DropConfirmation::WhenAdvisable
    );
    assert_eq!(p.drop_confirmation(), DropConfirmation::WhenAdvisable);
    let commands = RefCell::new(Vec::new());
    p.accept_options(&|command| {
        commands.borrow_mut().push(command);
        true
    });
    let writes = saved(&commands.borrow());
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].1.drop_confirmation, DropConfirmation::Never);
    assert_eq!(p.drop_confirmation(), DropConfirmation::WhenAdvisable);
    p.preferences_saved(writes[0].0, Ok(()));
    assert_eq!(p.drop_confirmation(), DropConfirmation::Never);

    p.begin_options();
    p.reset_options(&|_| panic!("reset preview cannot save"));
    assert_eq!(
        p.preferences.values.drop_confirmation,
        DropConfirmation::WhenAdvisable
    );
    p.cancel_options(&|_| panic!("Cancel cannot save"));
    assert_eq!(p.drop_confirmation(), DropConfirmation::Never);
}

#[test]
fn keep_replaced_files_takes_effect_only_after_options_save() {
    let mut p = loaded();
    assert!(!p.keep_replaced_files());
    for enabled in [true, false] {
        p.begin_options();
        p.change_keep_replaced_files(enabled, &|_| panic!("preview cannot save"));
        assert_eq!(p.preferences.values.keep_replaced_files, enabled);
        assert_ne!(
            p.preferences.persistable_values().keep_replaced_files,
            enabled
        );
        assert_ne!(p.keep_replaced_files(), enabled);
        p.cancel_options(&|_| panic!("Cancel cannot save"));
        assert_ne!(p.preferences.values.keep_replaced_files, enabled);

        p.begin_options();
        p.change_keep_replaced_files(enabled, &|_| panic!("preview cannot save"));
        let commands = RefCell::new(Vec::new());
        p.accept_options(&|command| {
            commands.borrow_mut().push(command);
            true
        });
        let writes = saved(&commands.borrow());
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].1.keep_replaced_files, enabled);
        assert_ne!(p.keep_replaced_files(), enabled);
        p.preferences_saved(writes[0].0, Ok(()));
        assert_eq!(p.keep_replaced_files(), enabled);
    }
}

#[test]
fn system_folder_choice_saves_on_ok() {
    let mut p = loaded();
    p.begin_options();
    p.preview_show_system_folders(false, &|_| panic!("preview cannot save"));
    assert!(p.preferences.persistable_values().show_system_folders);
    let commands = RefCell::new(Vec::new());
    p.accept_options(&|command| {
        commands.borrow_mut().push(command);
        true
    });
    let writes = saved(&commands.borrow());
    assert_eq!(writes.len(), 1);
    assert!(!writes[0].1.show_system_folders);
    p.preferences_saved(writes[0].0, Ok(()));
    assert!(!p.preferences.options.open);
    assert!(!p.preferences.persistable_values().show_system_folders);
}

#[test]
fn thumbnailer_associations_publish_only_after_an_accepted_options_save() {
    let root = std::env::temp_dir().join("thumbnailer-options-bookmark");
    let mut p = Presenter::new(root.clone(), root.clone());
    p.preferences_loaded(Ok(UserPreferences::default()));
    let defaults = vec!["png".to_owned()];
    p.thumbnailer_plugins_listed(Ok(vec![ThumbnailerPluginInfo {
        id: "image.worker".into(),
        name: "Image worker".into(),
        version: "1".into(),
        extensions: defaults.clone(),
        video: false,
        location: root.join("worker"),
        status: String::new(),
    }]));
    p.begin_options();
    p.edit_thumbnailer_extensions("");
    assert!(p.stage_thumbnailer_extension_draft());
    assert_eq!(p.thumbnailer_extension_text(), "");

    let commands = RefCell::new(Vec::new());
    assert!(
        p.add_bookmark(PaneId::Left, "During Options".into(), Some(1), &|command| {
            commands.borrow_mut().push(command);
            true
        })
    );
    let writes = saved(&commands.borrow());
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].1.bookmarks[0].name, "During Options");
    assert_eq!(
        writes[0]
            .1
            .thumbnailer_associations
            .effective_extensions("image.worker", &defaults),
        defaults.as_slice(),
    );

    p.cancel_options(&|_| true);
    assert_eq!(p.thumbnailer_extension_text(), "png");
    assert!(!p.thumbnailer_extension_overridden());
    p.preferences_saved(writes[0].0, Ok(()));

    commands.borrow_mut().clear();
    p.begin_options();
    p.edit_thumbnailer_extensions("");
    p.accept_options(&|command| {
        commands.borrow_mut().push(command);
        true
    });
    let writes = saved(&commands.borrow());
    assert_eq!(writes.len(), 1);
    assert!(
        writes[0]
            .1
            .thumbnailer_associations
            .effective_extensions("image.worker", &defaults)
            .is_empty()
    );
    assert_eq!(
        p.accepted_thumbnailer_associations()
            .unwrap()
            .effective_extensions("image.worker", &defaults),
        defaults.as_slice(),
    );

    p.preferences_saved(writes[0].0, Ok(()));
    assert!(
        p.accepted_thumbnailer_associations()
            .unwrap()
            .effective_extensions("image.worker", &defaults)
            .is_empty()
    );
}

#[test]
fn disk_io_automatic_and_manual_boundaries_are_staged_until_ok() {
    for (automatic, maximum, expected) in [
        (true, 0, DiskIoConcurrency::Automatic),
        (false, 1, DiskIoConcurrency::Manual(1)),
        (false, 32, DiskIoConcurrency::Manual(32)),
    ] {
        let mut p = loaded();
        p.preferences.values.disk_io_concurrency = DiskIoConcurrency::Manual(7);
        p.begin_options();
        p.change_disk_io_concurrency(automatic, maximum, &|_| panic!("preview cannot save"));
        assert_eq!(p.preferences.values.disk_io_concurrency, expected);
        assert!(p.pending_preferences_save().is_none());
        let commands = RefCell::new(Vec::new());
        p.accept_options(&|command| {
            commands.borrow_mut().push(command);
            true
        });
        let writes = saved(&commands.borrow());
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].1.disk_io_concurrency, expected);
        p.preferences_saved(writes[0].0, Ok(()));
        assert!(!p.preferences.options.open);
    }
}

#[test]
fn disk_io_invalid_manual_callbacks_leave_the_accepted_preference_untouched() {
    let mut p = loaded();
    p.preferences.values.disk_io_concurrency = DiskIoConcurrency::Manual(7);
    for maximum in [0, 33, -1, 256] {
        p.change_disk_io_concurrency(false, maximum, &|_| panic!("invalid input cannot save"));
        assert_eq!(
            p.preferences.values.disk_io_concurrency,
            DiskIoConcurrency::Manual(7)
        );
        assert!(!p.preferences.edited.disk_io_concurrency);
        assert!(!p.preferences.unsaved);
        assert!(p.pending_preferences_save().is_none());
    }
}

#[test]
fn disk_io_preview_cancel_and_reset_do_not_leak_into_hot_path_or_shutdown_saves() {
    let root = std::env::temp_dir().join("disk-options-hot-path");
    let mut p = Presenter::new(root.clone(), root);
    p.preferences_loaded(Ok(UserPreferences::default()));
    p.preferences.values.disk_io_concurrency = DiskIoConcurrency::Manual(8);
    p.begin_options();
    p.change_disk_io_concurrency(false, 32, &|_| panic!("preview cannot save"));
    let commands = RefCell::new(Vec::new());
    assert!(
        p.add_bookmark(PaneId::Left, "During Options".into(), Some(1), &|command| {
            commands.borrow_mut().push(command);
            true
        })
    );
    let writes = saved(&commands.borrow());
    assert_eq!(writes.len(), 1);
    assert_eq!(
        writes[0].1.disk_io_concurrency,
        DiskIoConcurrency::Manual(8)
    );
    assert_eq!(writes[0].1.bookmarks[0].name, "During Options");
    let Command::SavePreferences { preferences, .. } = p.pending_preferences_save().unwrap() else {
        panic!("the unrelated admitted write remains pending")
    };
    assert_eq!(
        preferences.disk_io_concurrency,
        DiskIoConcurrency::Manual(8)
    );
    p.preferences_saved(writes[0].0, Ok(()));
    p.cancel_options(&|_| panic!("cancel cannot save"));
    assert_eq!(
        p.preferences.values.disk_io_concurrency,
        DiskIoConcurrency::Manual(8)
    );
    assert_eq!(p.bookmarks()[0].name, "During Options");
    p.begin_options();
    p.reset_options(&|_| panic!("reset is only preview"));
    assert_eq!(
        p.preferences.values.disk_io_concurrency,
        DiskIoConcurrency::Automatic
    );
    p.cancel_options(&|_| panic!("cancel cannot save"));
    assert_eq!(
        p.preferences.values.disk_io_concurrency,
        DiskIoConcurrency::Manual(8)
    );
    p.begin_options();
    p.reset_options(&|_| panic!("reset is only preview"));
    p.accept_options(&|command| {
        commands.borrow_mut().push(command);
        true
    });
    let writes = saved(&commands.borrow());
    assert_eq!(writes.len(), 2);
    assert_eq!(
        writes[1].1.disk_io_concurrency,
        DiskIoConcurrency::Automatic
    );
}

#[test]
fn disk_io_failed_ok_retains_the_draft_for_explicit_retry() {
    let mut p = loaded();
    p.begin_options();
    p.change_disk_io_concurrency(false, 32, &|_| panic!("preview cannot save"));
    let commands = RefCell::new(Vec::new());
    let send = |command| {
        commands.borrow_mut().push(command);
        true
    };
    p.accept_options(&send);
    let first = saved(&commands.borrow())[0].0;
    p.preferences_saved(first, Err(save_failure()));
    assert!(p.preferences.options.open);
    assert!(!p.preferences.options.saving);
    assert_eq!(
        p.preferences.values.disk_io_concurrency,
        DiskIoConcurrency::Manual(32)
    );
    let Command::SavePreferences { preferences, .. } = p.pending_preferences_save().unwrap() else {
        panic!("an unrelated save must still exclude the failed Options draft")
    };
    assert_eq!(
        preferences.disk_io_concurrency,
        DiskIoConcurrency::Automatic
    );
    p.accept_options(&send);
    let writes = saved(&commands.borrow());
    assert!(writes[1].0 > first);
    assert_eq!(
        writes[1].1.disk_io_concurrency,
        DiskIoConcurrency::Manual(32)
    );
    p.preferences_saved(writes[1].0, Ok(()));
    assert!(!p.preferences.options.open);
}

#[test]
fn disk_io_explicit_early_choice_survives_late_load_without_replacing_other_fields() {
    for (automatic, maximum, expected) in [
        (true, 0, DiskIoConcurrency::Automatic),
        (false, 1, DiskIoConcurrency::Manual(1)),
        (false, 32, DiskIoConcurrency::Manual(32)),
    ] {
        let mut p = Presenter::new("left".into(), "right".into());
        p.change_disk_io_concurrency(automatic, maximum, &|_| {
            panic!("initial load precedes save")
        });
        p.preferences_loaded(Ok(UserPreferences {
            disk_io_concurrency: DiskIoConcurrency::Manual(7),
            light_theme: PreferenceTheme::Light,
            desktop_font_size: 21,
            ..Default::default()
        }));
        assert_eq!(p.preferences.values.disk_io_concurrency, expected);
        assert_eq!(p.preferences.values.light_theme, PreferenceTheme::Light);
        assert_eq!(p.preferences.values.desktop_font_size, 21);
    }
}

#[test]
fn reset_and_cancel_options_keep_remembered_transfer_choices() {
    let mut p = loaded();
    p.preferences.values.copy_checksum_verification = false;
    p.preferences.values.copy_preserve_metadata = false;
    p.begin_options();
    p.reset_options(&|_| panic!("reset is only preview"));
    assert_eq!(
        p.transfer_verification(),
        TransferVerification::SizeAndSamples
    );
    assert!(!p.copy_preserve_metadata());
    p.cancel_options(&|_| panic!("cancel cannot save"));
    assert_eq!(
        p.transfer_verification(),
        TransferVerification::SizeAndSamples
    );
    assert!(!p.copy_preserve_metadata());
}

fn saved(commands: &[Command]) -> Vec<(PreferencesRevision, UserPreferences)> {
    commands
        .iter()
        .filter_map(|command| match command {
            Command::SavePreferences {
                revision,
                preferences,
            } => Some((*revision, *preferences.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn cancelling_restores_all_options_and_runtime_shortcuts_without_saving() {
    let mut p = loaded();
    let baseline = p.preferences.values.clone();
    p.begin_options();
    let mut draft = baseline.clone();
    draft.dark_theme = PreferenceTheme::from_index(1).unwrap();
    draft.density = UiDensity::Touch;
    draft.font_family = "Consolas".into();
    draft.desktop_font_size = 19;
    draft.touch_font_size = 23;
    draft.quick_search_filter = true;
    draft.size_display = SizeDisplay::Bytes;
    draft.remember_command_history = false;
    draft.disk_io_concurrency = DiskIoConcurrency::Manual(31);
    draft.thumbnails_enabled = false;
    draft.thumbnails_network = true;
    draft.thumbnails_archives = false;
    draft.thumbnail_size = 192;
    draft.disabled_viewer_plugins = vec!["midnight-viewer-source".into()];
    draft
        .archive_association_overrides
        .insert("zip".into(), false);
    draft
        .archive_custom_extensions
        .insert("bundle".into(), ArchiveFormat::Zip);
    draft.filename_colors = Arc::new(Vec::new());
    draft.shortcuts = vec![ShortcutBinding {
        action: "files.rename".into(),
        keys: vec!["Ctrl+Alt+R".into()],
    }];
    p.update_preferences(draft, &|_| panic!("preview must not persist"));
    assert_eq!(p.shortcut_key("files.rename"), "Ctrl+Alt+R");
    assert!(!p.preferences.unsaved);
    assert!(p.pending_preferences_save().is_none());
    p.cancel_options(&|_| panic!("cancel must not persist"));
    assert_eq!(p.preferences.values, baseline);
    assert_eq!(p.shortcut_key("files.rename"), "F2");
    assert!(!p.preferences.options.open);
}

#[test]
fn automatic_session_saves_and_shutdown_never_include_preview_options() {
    let mut p = loaded();
    let commands = RefCell::new(Vec::new());
    let send = |command| {
        commands.borrow_mut().push(command);
        true
    };
    p.begin_options();
    p.change_preferences(1, 1, 0, &send);
    p.change_panel_view_mode(PaneId::Left, 1, &send);
    let writes = saved(&commands.borrow());
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].1.dark_theme, PreferenceTheme::DEFAULT_DARK);
    assert_eq!(writes[0].1.density, UiDensity::Desktop);
    assert_eq!(writes[0].1.panel_view_modes[0], PanelViewMode::Brief);
    let Command::SavePreferences { preferences, .. } = p.pending_preferences_save().unwrap() else {
        panic!()
    };
    assert_eq!(preferences.dark_theme, PreferenceTheme::DEFAULT_DARK);
    p.preferences_saved(writes[0].0, Ok(()));
    p.cancel_options(&send);
    assert_eq!(
        p.preferences.values.panel_view_modes[0],
        PanelViewMode::Brief
    );
    assert_eq!(saved(&commands.borrow()).len(), 1);
}

#[test]
fn cancelled_history_clear_preserves_commands_completed_during_options() {
    let mut p = loaded();
    let old = CommandHistoryEntry {
        command: "old".into(),
        shell: ShellFlavor::PowerShell,
    };
    let new = CommandHistoryEntry {
        command: "new".into(),
        shell: ShellFlavor::PowerShell,
    };
    p.preferences.values.command_history = vec![old.clone()];
    p.begin_options();
    p.clear_command_history(&|_| panic!("clear is staged"));
    p.record_command_history(new.clone());
    assert_eq!(p.preferences.values.command_history, vec![new.clone()]);
    let Command::SavePreferences { preferences, .. } = p.pending_preferences_save().unwrap() else {
        panic!()
    };
    assert_eq!(preferences.command_history, vec![new.clone(), old.clone()]);
    p.cancel_options(&|_| panic!("cancel doesn't save"));
    assert_eq!(p.preferences.values.command_history, vec![new, old]);
}

#[test]
fn failed_ok_keeps_transaction_open_retry_is_new_and_only_success_closes() {
    let mut p = loaded();
    let commands = RefCell::new(Vec::new());
    let send = |command| {
        commands.borrow_mut().push(command);
        true
    };
    p.begin_options();
    p.change_preferences(1, 0, 0, &send);
    p.accept_options(&send);
    let first = saved(&commands.borrow())[0].0;
    p.cancel_options(&send);
    assert!(
        p.preferences.options.open,
        "can't undo a write already accepted by OK"
    );
    p.preferences_saved(
        first,
        Err(FsError::from_io(
            "save",
            Path::new("preferences"),
            io::Error::from(io::ErrorKind::PermissionDenied),
        )),
    );
    assert!(p.preferences.options.open);
    assert!(!p.preferences.options.saving);
    p.accept_options(&send);
    let second = saved(&commands.borrow())[1].0;
    assert!(second > first);
    p.preferences_saved(first, Ok(()));
    assert!(
        p.preferences.options.open,
        "old acknowledgement cannot close retry"
    );
    p.preferences_saved(second, Ok(()));
    assert!(!p.preferences.options.open);
    assert_eq!(p.preferences.values.dark_theme.index(), 1);
}

#[test]
fn ok_acknowledgement_closes_even_when_a_newer_session_save_is_pending() {
    let mut p = loaded();
    let commands = RefCell::new(Vec::new());
    let send = |command| {
        commands.borrow_mut().push(command);
        true
    };
    p.begin_options();
    p.change_preferences(1, 0, 0, &send);
    p.accept_options(&send);
    let commit = saved(&commands.borrow())[0].0;
    p.change_panel_view_mode(PaneId::Left, 1, &send);
    assert!(p.preferences.revision > commit);
    p.preferences_saved(commit, Ok(()));
    assert!(!p.preferences.options.open);
    assert!(
        p.preferences.saving,
        "the later session write is still pending"
    );
    assert_eq!(p.preferences.values.dark_theme.index(), 1);
}

#[test]
fn failed_admission_can_be_cancelled_and_initial_load_becomes_the_baseline() {
    let mut p = Presenter::new("left".into(), "right".into());
    p.begin_options();
    p.accept_options(&|_| panic!("must wait for initial load"));
    let saved_theme = PreferenceTheme::from_index(2).unwrap();
    p.preferences_loaded(Ok(UserPreferences {
        light_theme: saved_theme,
        ..Default::default()
    }));
    p.change_preferences(1, 0, 0, &|_| panic!("preview"));
    p.accept_options(&|_| false);
    assert!(p.preferences.options.open);
    assert!(!p.preferences.options.saving);
    p.cancel_options(&|_| panic!("cancel"));
    assert_eq!(p.preferences.values.light_theme, saved_theme);
}

#[test]
fn failed_ok_unlocks_when_a_newer_session_save_was_not_admitted() {
    let mut p = loaded();
    p.begin_options();
    p.change_preferences(1, 0, 0, &|_| true);
    p.accept_options(&|_| true);
    let commit = p.preferences.revision;
    p.change_panel_view_mode(PaneId::Left, 1, &|_| false);
    assert!(p.preferences.revision > commit);
    p.preferences_saved(commit, Err(save_failure()));
    assert!(p.preferences.options.open);
    assert!(!p.preferences.options.saving);
    assert!(!p.preferences.saving);
    assert!(!p.preferences.save_error.is_empty());
    p.cancel_options(&|_| panic!("cancel must not save"));
    assert!(!p.preferences.options.open);
    assert_eq!(
        p.preferences.values.dark_theme,
        PreferenceTheme::DEFAULT_DARK
    );
    assert_eq!(
        p.preferences.values.panel_view_modes[0],
        PanelViewMode::Brief
    );
    let Command::SavePreferences { preferences, .. } = p.pending_preferences_save().unwrap() else {
        panic!()
    };
    assert_eq!(preferences.dark_theme, PreferenceTheme::DEFAULT_DARK);
}

#[test]
fn failed_ok_waits_only_for_admitted_successors_then_allows_retry() {
    let mut p = loaded();
    p.begin_options();
    p.change_preferences(1, 0, 0, &|_| true);
    p.accept_options(&|_| true);
    let commit = p.preferences.revision;
    p.change_panel_view_mode(PaneId::Left, 1, &|_| true);
    let admitted = p.preferences.revision;
    p.change_panel_view_mode(PaneId::Right, 1, &|_| false);
    p.preferences_saved(commit, Err(save_failure()));
    assert!(p.preferences.options.saving);
    p.cancel_options(&|_| panic!("a write containing Options is still pending"));
    assert!(p.preferences.options.open);
    p.preferences_saved(admitted, Err(save_failure()));
    assert!(!p.preferences.options.saving);
    p.accept_options(&|_| true);
    let retry = p.preferences.revision;
    assert!(retry > admitted);
    p.preferences_saved(admitted, Ok(()));
    assert!(
        p.preferences.options.open,
        "stale result cannot complete retry"
    );
    p.preferences_saved(retry, Ok(()));
    assert!(!p.preferences.options.open);
}

#[test]
fn rejected_ok_is_not_kept_locked_by_an_older_session_save() {
    let mut p = loaded();
    p.begin_options();
    p.change_panel_view_mode(PaneId::Left, 1, &|_| true);
    let older = p.preferences.revision;
    p.change_preferences(1, 0, 0, &|_| true);
    p.accept_options(&|_| false);
    assert!(!p.preferences.options.saving);
    p.cancel_options(&|_| panic!("cancel must not save"));
    p.preferences_saved(older, Ok(()));
    assert!(!p.preferences.options.open);
    assert_eq!(
        p.preferences.values.dark_theme,
        PreferenceTheme::DEFAULT_DARK
    );
}

fn save_failure() -> FsError {
    FsError::from_io(
        "save",
        Path::new("preferences"),
        io::Error::from(io::ErrorKind::PermissionDenied),
    )
}

#[test]
fn cancelling_discards_forms_and_late_color_validation() {
    let mut p = loaded();
    let commands = RefCell::new(Vec::new());
    let send = |command| {
        commands.borrow_mut().push(command);
        true
    };
    p.begin_options();
    p.edit_editor_draft("unfinished".into(), false);
    p.new_user_command_setting();
    p.validate_colors(Vec::new(), &send);
    let request = commands
        .borrow()
        .iter()
        .find_map(|c| match c {
            Command::ValidateFilenameColors(request) => Some(request.clone()),
            _ => None,
        })
        .unwrap();
    p.cancel_options(&send);
    p.apply(Event::FilenameColorsValidated {
        request,
        result: Ok(()),
    });
    p.flush_filename_colors(&send);
    assert!(!p.editor.dirty);
    assert!(!p.user_command_settings.dirty);
    assert!(!p.colors.editor.dirty);
    assert!(saved(&commands.borrow()).is_empty());
    assert_eq!(
        p.preferences.values.filename_colors,
        UserPreferences::default().filename_colors
    );
}

#[test]
fn reset_preserves_user_content_and_commits_defaults_only_after_ok() {
    let mut p = loaded();
    p.preferences.values.tabs[0].paths = vec![std::env::temp_dir().join("saved tab 文档")];
    p.preferences.values.command_history = vec![CommandHistoryEntry {
        command: "echo preserved 文档".into(),
        shell: ShellFlavor::PowerShell,
    }];
    p.preferences.values.bookmarks = vec![Bookmark {
        network: None,
        id: BookmarkId(1),
        name: "Saved".into(),
        path: std::env::temp_dir().join("saved hot path"),
        archive: None,
        slot: Some(3),
    }];
    p.preferences.values.user_commands = Arc::new(vec![UserCommand {
        output: Default::default(),
        id: UserCommandId::new("preserved").unwrap(),
        name: "Preserved command".into(),
        enabled: true,
        toolbar_label: Some("Run".into()),
        icon: None,
        working_directory: "${active.path}".into(),
        launch: UserCommandLaunch::Single,
        invocation: UserCommandInvocation::Program {
            executable: std::env::temp_dir().join("fixture-tool"),
            arguments: vec!["${file.name}".into()],
        },
    }]);
    p.preferences.values.validate().unwrap();
    let preserved = p.preferences.values.clone();
    let mut custom = preserved.clone();
    custom.dark_theme = PreferenceTheme::from_index(1).unwrap();
    custom.font_family = "Consolas".into();
    custom.thumbnails_enabled = false;
    custom.thumbnails_archives = false;
    custom.disk_io_concurrency = DiskIoConcurrency::Manual(31);
    custom.thumbnail_size = 256;
    custom.remember_command_history = false;
    custom.filename_colors = Arc::new(Vec::new());
    custom.disabled_viewer_plugins = vec!["midnight-viewer-source".into()];
    custom
        .archive_custom_extensions
        .insert("bundle".into(), ArchiveFormat::Zip);
    custom.shortcuts = vec![ShortcutBinding {
        action: "files.rename".into(),
        keys: vec!["Ctrl+Alt+R".into()],
    }];
    p.preferences.values = custom.clone();
    p.preferences.values.validate().unwrap();
    p.begin_options();
    let commands = RefCell::new(Vec::new());
    let send = |command| {
        commands.borrow_mut().push(command);
        true
    };
    p.reset_options(&send);
    assert_eq!(p.preferences.values, preserved);
    assert_eq!(p.shortcut_key("files.rename"), "F2");
    assert!(saved(&commands.borrow()).is_empty());
    p.cancel_options(&send);
    assert_eq!(p.preferences.values, custom);
    assert_eq!(p.shortcut_key("files.rename"), "Ctrl+Alt+R");
    p.begin_options();
    p.reset_options(&send);
    p.accept_options(&send);
    let writes = saved(&commands.borrow());
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].1, preserved);
    p.preferences_saved(writes[0].0, Ok(()));
    assert!(!p.preferences.options.open);
}

#[test]
fn reset_discards_editor_and_late_color_validation_but_keeps_command_draft() {
    let mut p = loaded();
    let commands = RefCell::new(Vec::new());
    let send = |command| {
        commands.borrow_mut().push(command);
        true
    };
    p.begin_options();
    p.edit_editor_draft("unfinished".into(), false);
    p.new_user_command_setting();
    let token = p.user_command_settings.token();
    p.validate_colors(Vec::new(), &send);
    let request = commands
        .borrow()
        .iter()
        .find_map(|command| match command {
            Command::ValidateFilenameColors(request) => Some(request.clone()),
            _ => None,
        })
        .unwrap();
    let editor_revision = p.editor.revision;
    let values = p.preferences.values.clone();
    p.reset_options(&send);
    assert_eq!(p.preferences.values, values, "the defaults were in effect");
    assert_ne!(
        p.editor.revision, editor_revision,
        "Reset refreshes the Editors view although the saved editor is unchanged"
    );
    p.apply(Event::FilenameColorsValidated {
        request,
        result: Ok(()),
    });
    p.flush_filename_colors(&send);
    assert!(!p.editor.dirty);
    assert!(!p.colors.editor.dirty);
    assert!(p.user_command_settings.dirty);
    assert_eq!(p.user_command_settings.token(), token);
    assert_eq!(p.preferences.values, UserPreferences::default());
    assert!(saved(&commands.borrow()).is_empty());
}

#[test]
fn reset_cannot_race_loading_or_an_accepted_settings_write() {
    let mut p = Presenter::new("left".into(), "right".into());
    p.begin_options();
    p.reset_options(&|_| panic!("reset before loading must do nothing"));
    p.preferences_loaded(Ok(UserPreferences {
        dark_theme: PreferenceTheme::from_index(1).unwrap(),
        ..Default::default()
    }));
    p.accept_options(&|_| true);
    let accepted = p.preferences.values.clone();
    p.reset_options(&|_| panic!("reset during save must do nothing"));
    assert_eq!(p.preferences.values, accepted);
    assert!(p.preferences.options.saving);
}

#[test]
fn reset_waits_for_an_open_native_picker_without_discarding_its_result() {
    let mut p = loaded();
    p.preferences.values.dark_theme = PreferenceTheme::from_index(1).unwrap();
    p.begin_options();
    let request = RefCell::new(None);
    p.request_settings_picker(
        settings_picker::Target::Editor,
        PathPickerOwner::None,
        &|command| {
            if let Command::PickPath { request: id, .. } = command {
                *request.borrow_mut() = Some(id);
            }
            true
        },
    );
    assert!(p.settings_picker.busy());
    p.reset_options(&|_| panic!("reset cannot interfere with an open picker"));
    assert_eq!(p.preferences.values.dark_theme.index(), 1);
    let selected = std::env::temp_dir().join("editor fixture");
    p.settings_path_picked(request.borrow().unwrap(), Ok(Some(selected.clone())));
    assert_eq!(p.editor_draft().native, Some(selected));
    p.reset_options(&|_| panic!("reset only stages defaults"));
    assert!(!p.editor.dirty);
    assert_eq!(
        p.preferences.values.dark_theme,
        PreferenceTheme::DEFAULT_DARK
    );
}

#[test]
fn archive_and_disk_previews_share_rollback_without_leaking_into_session_saves() {
    let mut p = loaded();
    p.preferences.values.disk_io_concurrency = DiskIoConcurrency::Manual(7);
    p.preferences.values.thumbnails_archives = false;
    p.begin_options();
    p.change_disk_io_concurrency(false, 32, &|_| panic!("Options preview cannot save"));
    p.change_thumbnail_options(true, false, true, 2, &|_| {
        panic!("Options preview cannot save")
    });
    assert_eq!(
        p.preferences.values.disk_io_concurrency,
        DiskIoConcurrency::Manual(32)
    );
    assert!(p.preferences.values.thumbnails_archives);
    let commands = RefCell::new(Vec::new());
    let send = |command| {
        commands.borrow_mut().push(command);
        true
    };
    p.change_panel_view_mode(PaneId::Left, 1, &send);
    let writes = saved(&commands.borrow());
    assert_eq!(writes.len(), 1);
    assert_eq!(
        writes[0].1.disk_io_concurrency,
        DiskIoConcurrency::Manual(7)
    );
    assert!(!writes[0].1.thumbnails_archives);
    p.preferences_saved(writes[0].0, Ok(()));
    p.cancel_options(&send);
    assert_eq!(saved(&commands.borrow()).len(), 1, "Cancel must not save");
    assert_eq!(
        p.preferences.values.disk_io_concurrency,
        DiskIoConcurrency::Manual(7)
    );
    assert!(!p.preferences.values.thumbnails_archives);
    assert_eq!(
        p.preferences.values.panel_view_modes[0],
        PanelViewMode::Brief
    );
    p.begin_options();
    p.reset_options(&send);
    assert_eq!(
        p.preferences.values.disk_io_concurrency,
        DiskIoConcurrency::Automatic
    );
    assert!(p.preferences.values.thumbnails_archives);
    p.cancel_options(&send);
    assert_eq!(
        p.preferences.values.disk_io_concurrency,
        DiskIoConcurrency::Manual(7)
    );
    assert!(!p.preferences.values.thumbnails_archives);
    p.begin_options();
    p.reset_options(&send);
    p.accept_options(&send);
    let writes = saved(&commands.borrow());
    assert_eq!(writes.len(), 2);
    assert_eq!(
        writes[1].1.disk_io_concurrency,
        DiskIoConcurrency::Automatic
    );
    assert!(writes[1].1.thumbnails_archives);
    p.preferences_saved(writes[1].0, Ok(()));
    assert!(!p.preferences.options.open);
}

#[test]
fn archive_and_disk_early_callbacks_merge_independently_with_late_preferences() {
    for (edit_disk, edit_archives) in [(true, false), (false, true), (true, true)] {
        let mut p = Presenter::new("left".into(), "right".into());
        if edit_disk {
            p.change_disk_io_concurrency(false, 32, &|_| panic!("initial load precedes save"));
        }
        if edit_archives {
            // An explicit selection of the default still takes precedence over saved opt-out.
            p.change_thumbnail_options(true, false, true, 2, &|_| {
                panic!("initial load precedes save")
            });
        }
        p.preferences_loaded(Ok(UserPreferences {
            disk_io_concurrency: DiskIoConcurrency::Manual(7),
            thumbnails_archives: false,
            thumbnails_enabled: false,
            thumbnails_network: true,
            desktop_font_size: 21,
            ..Default::default()
        }));
        let expected_disk = if edit_disk {
            DiskIoConcurrency::Manual(32)
        } else {
            DiskIoConcurrency::Manual(7)
        };
        assert_eq!(p.preferences.values.disk_io_concurrency, expected_disk);
        assert_eq!(p.preferences.values.thumbnails_archives, edit_archives);
        assert!(!p.preferences.values.thumbnails_enabled);
        assert!(p.preferences.values.thumbnails_network);
        assert_eq!(p.preferences.values.desktop_font_size, 21);
        let commands = RefCell::new(Vec::new());
        p.flush_loaded_preferences(&|command| {
            commands.borrow_mut().push(command);
            true
        });
        let writes = saved(&commands.borrow());
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].1.disk_io_concurrency, expected_disk);
        assert_eq!(writes[0].1.thumbnails_archives, edit_archives);
        assert!(!writes[0].1.thumbnails_enabled);
        assert!(writes[0].1.thumbnails_network);
    }
}

#[test]
fn reset_always_reports_what_it_did_until_the_next_edit_or_session() {
    let unchanged = "Reset to defaults changed nothing: every page already showed its defaults.";
    let applied = "Reset to defaults: every page now shows its defaults. OK saves them; \
                   Cancel keeps your settings.";
    let mut p = loaded();
    let send = |_| true;
    p.begin_options();
    assert_eq!(p.preferences.options.reset_status, "");
    // Every page shows its defaults: the click still says what it did.
    p.reset_options(&send);
    assert_eq!(p.preferences.options.reset_status, unchanged);
    p.reset_options(&send);
    assert_eq!(
        p.preferences.options.reset_status, unchanged,
        "again, the same"
    );
    // A previewed setting: the next edit retires the report, Reset applies.
    // Blue (index 0): any dark palette other than the default Dark.
    p.change_preferences(0, 0, 0, &send);
    assert_eq!(p.preferences.values.dark_theme.index(), 0);
    assert_eq!(p.preferences.options.reset_status, "", "an edit retires it");
    p.reset_options(&send);
    assert_eq!(
        p.preferences.values.dark_theme,
        PreferenceTheme::DEFAULT_DARK
    );
    assert_eq!(p.preferences.options.reset_status, applied);
    // Only an unfinished page edit differs: Reset discards it and says so.
    p.capture_editor_shortcut(ShortcutChord::parse("ctrl+alt+y").unwrap());
    p.reset_options(&send);
    assert!(p.keyboard.editor.candidate.is_none());
    assert_eq!(p.preferences.options.reset_status, applied);
    // Cancel ends the session and its report; the next session starts without one.
    p.cancel_options(&send);
    assert_eq!(p.preferences.options.reset_status, "");
    p.begin_options();
    assert_eq!(p.preferences.options.reset_status, "");
}

#[test]
fn scroll_glide_previews_at_once_cancel_restores_ok_saves_and_reset_returns_the_default() {
    use midnight_core::ScrollGlide;
    let mut p = loaded();
    assert_eq!(p.preferences.values.scroll_glide, ScrollGlide::Default);
    p.begin_options();
    p.change_scroll_glide(0, &|_| panic!("preview cannot save"));
    // The presented value is the preview: panels and viewers glide by it at once.
    assert_eq!(p.preferences.values.scroll_glide, ScrollGlide::Off);
    p.cancel_options(&|_| panic!("cancel cannot save"));
    assert_eq!(p.preferences.values.scroll_glide, ScrollGlide::Default);

    p.begin_options();
    p.change_scroll_glide(5, &|_| panic!("preview cannot save"));
    let commands = RefCell::new(Vec::new());
    p.accept_options(&|command| {
        commands.borrow_mut().push(command);
        true
    });
    let writes = saved(&commands.borrow());
    assert_eq!(writes[0].1.scroll_glide, ScrollGlide::VeryLong);
    p.preferences_saved(writes[0].0, Ok(()));
    assert_eq!(p.preferences.values.scroll_glide, ScrollGlide::VeryLong);

    p.begin_options();
    p.reset_options(&|_| panic!("reset is only preview"));
    assert_eq!(p.preferences.values.scroll_glide, ScrollGlide::Default);
    p.cancel_options(&|_| panic!("cancel cannot save"));
    assert_eq!(p.preferences.values.scroll_glide, ScrollGlide::VeryLong);
}

#[test]
fn wheel_speed_previews_at_once_cancel_restores_ok_saves_and_reset_returns_medium() {
    use midnight_core::WheelSpeed;
    let mut p = loaded();
    assert_eq!(p.preferences.values.wheel_speed, WheelSpeed::Medium);
    p.begin_options();
    p.change_wheel_speed(0, &|_| panic!("preview cannot save"));
    // The presented value is the preview: panels and viewers scroll by it at once.
    assert_eq!(p.preferences.values.wheel_speed, WheelSpeed::VerySlow);
    p.cancel_options(&|_| panic!("cancel cannot save"));
    assert_eq!(p.preferences.values.wheel_speed, WheelSpeed::Medium);

    p.begin_options();
    p.change_wheel_speed(4, &|_| panic!("preview cannot save"));
    let commands = RefCell::new(Vec::new());
    p.accept_options(&|command| {
        commands.borrow_mut().push(command);
        true
    });
    let writes = saved(&commands.borrow());
    assert_eq!(writes[0].1.wheel_speed, WheelSpeed::VeryFast);
    p.preferences_saved(writes[0].0, Ok(()));
    assert_eq!(p.preferences.values.wheel_speed, WheelSpeed::VeryFast);

    p.begin_options();
    p.reset_options(&|_| panic!("reset is only preview"));
    assert_eq!(p.preferences.values.wheel_speed, WheelSpeed::Medium);
    p.cancel_options(&|_| panic!("cancel cannot save"));
    assert_eq!(p.preferences.values.wheel_speed, WheelSpeed::VeryFast);
}
