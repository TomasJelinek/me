use super::*;

#[test]
fn archive_hot_path_add_uses_the_typed_member_location() {
    let root = test_root();
    let mut presenter = Presenter::new(root.clone(), root.clone());
    presenter.panes[0].archive = Some(crate::presenter::archives::ArchivePane::unavailable(
        ArchiveAddress {
            nested: Vec::new(),
            format: None,
            provider: "midnight.fs.archive".into(),
            container: root.join("資料@source.zip"),
            source_version: vec![1, 2, 3],
            components: vec!["日本語".as_bytes().to_vec(), b"src".to_vec()],
        },
        root,
    ));
    assert!(presenter.add_bookmark(PaneId::Left, "src".into(), None, &|_| true));
    assert!(presenter.is_saved_hot_path(PaneId::Left));
    assert!(
        !presenter.is_saved_hot_path(PaneId::Right),
        "native archive parent"
    );
    assert_eq!(presenter.bookmarks().len(), 1);
    assert_eq!(presenter.bookmarks()[0].slot, Some(1));
    let saved = presenter.bookmarks()[0].clone();
    let address = saved.archive.as_ref().unwrap();
    assert_eq!(
        address.components,
        ["日本語".as_bytes().to_vec(), b"src".to_vec()]
    );
    assert_eq!(saved.path, test_root());
    // Shown as the path bar shows it; a literal `@` in a native name stays a name.
    let separator = std::path::MAIN_SEPARATOR;
    assert!(
        saved
            .display_text()
            .ends_with(&format!("資料@source.zip{separator}日本語{separator}src"))
    );

    // A changed archive revision updates the same saved location and shortcut.
    presenter.panes[0]
        .archive
        .as_mut()
        .unwrap()
        .location
        .address
        .source_version = vec![9];
    assert!(
        presenter.is_saved_hot_path(PaneId::Left),
        "same archive folder in a new revision"
    );
    assert!(presenter.add_bookmark(
        PaneId::Left,
        "ignored duplicate label".into(),
        None,
        &|_| true
    ));
    assert_eq!(presenter.bookmarks().len(), 1);
    assert_eq!(presenter.bookmarks()[0].id, saved.id);
    assert_eq!(
        presenter.bookmarks()[0]
            .archive
            .as_ref()
            .unwrap()
            .source_version,
        [9]
    );

    let old = presenter.panes[1].generation;
    assert!(!presenter.open_bookmark(PaneId::Right, saved.id, &|_| false));
    assert!(presenter.panes[1].archive.is_none());
    assert_eq!(presenter.panes[1].generation, old);

    let commands = RefCell::new(Vec::new());
    assert!(
        presenter.open_bookmark(PaneId::Right, saved.id, &|command| {
            commands.borrow_mut().push(command);
            true
        })
    );
    assert!(commands.borrow().iter().any(|command| matches!(command,
        Command::ArchiveNavigate { pane: PaneId::Right, action: ArchiveAction::List(location), .. }
            if location.address == *presenter.bookmarks()[0].archive.as_ref().unwrap()
                && location.mount.is_none())));
    assert!(presenter.panes[1].archive_request);
    assert!(!presenter.panes[1].native_capabilities());
    assert!(presenter.panes[1].entries.is_empty());
    assert_eq!(
        presenter.panes[0].generation, 0,
        "opening the other pane preserves this pane"
    );
}

#[test]
fn hot_path_menu_labels_include_slots_one_through_zero_and_actual_keys() {
    let mut p = ready(test_root(), test_root().join("Archive"));
    for index in 1..=10 {
        p.panes[0].path = test_root().join(format!("Projects 文档 {index}"));
        assert!(p.add_bookmark(PaneId::Left, format!("P{index}"), None, &|_| true));
    }
    let rows = crate::panel_models::bookmark_choices(&p);
    assert!(rows[0].label.starts_with("1  ") && rows[0].label.contains("Projects 文档 1"));
    assert!(rows[9].label.starts_with("0  ") && rows[9].label.contains("Projects 文档 10"));
    assert!(rows.iter().all(|row| row.tooltip.contains("Hot Path")));
    assert!(rows[0].tooltip.contains("Ctrl+1\n1 in the drives dropdown"));
}

fn ready(left: PathBuf, right: PathBuf) -> Presenter {
    let mut p = Presenter::new(left, right);
    p.apply(Event::PreferencesLoaded(Ok(Box::default())));
    p
}

#[test]
fn hot_paths_use_the_origin_pane_and_latest_options_save_keeps_bookmarks() {
    let left = test_root().join("文档 e\u{301} 🧪");
    let right = test_root().join("right");
    let mut p = ready(left.clone(), right.clone());
    let saved = RefCell::new(Vec::new());
    let send = |command| {
        saved.borrow_mut().push(command);
        true
    };
    // Ctrl+Shift+0 with one path saves it at the end (number 1); Ctrl+Shift+1 puts the
    // other folder first, so the first one moves down to number 2.
    assert!(p.assign_bookmark_slot(PaneId::Left, 10, &send));
    assert!(p.assign_bookmark_slot(PaneId::Right, 1, &send));
    p.change_preferences(2, 1, -1, &send);
    let sent = saved.borrow();
    let Command::SavePreferences {
        preferences,
        revision,
    } = sent.last().unwrap()
    else {
        panic!("expected settings save")
    };
    assert_eq!(*revision, PreferencesRevision(3));
    assert_eq!(preferences.light_theme, PreferenceTheme::Light);
    assert_eq!(preferences.bookmarks.len(), 2);
    assert_eq!(preferences.bookmarks[0].path, right);
    assert_eq!(preferences.bookmarks[1].path, left);
    drop(sent);
    assert!(p.jump_bookmark(PaneId::Right, 2, &|command| {
        match command {
            Command::Navigate { pane, path, .. } => {
                assert_eq!(pane, PaneId::Right);
                assert_eq!(path, left);
            }
            Command::SavePreferences { preferences, .. } => {
                assert_eq!(
                    preferences.tabs[1].paths.as_slice(),
                    std::slice::from_ref(&left)
                );
                assert_eq!(preferences.bookmarks.len(), 2);
            }
            _ => panic!("expected navigation or its persisted tab location"),
        }
        true
    }));
    assert_eq!(p.panes[0].display_path(), left);
    assert_eq!(p.panes[1].display_path(), left);
}

#[test]
fn reassignment_preserves_both_paths_and_removal_never_reuses_callback_id() {
    let base = test_root();
    let mut p = ready(base.clone(), base.join("other"));
    assert!(p.assign_bookmark_slot(PaneId::Left, 1, &|_| true));
    let id = p.bookmarks()[0].id;
    // The other folder takes place 1; the first moves down to number 2.
    assert!(p.assign_bookmark_slot(PaneId::Right, 1, &|_| true));
    assert_eq!(p.bookmarks().len(), 2);
    assert_eq!(p.bookmarks()[0].path, base.join("other"));
    assert_eq!(p.bookmarks()[0].slot, Some(1));
    assert_eq!(p.bookmarks()[1].id, id);
    assert_eq!(p.bookmarks()[1].path, base);
    assert_eq!(p.bookmarks()[1].slot, Some(2));
    assert!(p.remove_bookmark(id, &|_| true));
    assert!(p.add_bookmark(PaneId::Left, "new".into(), None, &|_| true));
    assert_ne!(p.bookmarks()[0].id, id);
    assert!(!p.open_bookmark(PaneId::Left, id, &|_| panic!("stale identity")));
}

#[test]
fn adding_the_same_path_twice_keeps_identity_name_and_first_free_slot() {
    let mut p = ready(test_root(), test_root().join("other"));
    assert!(p.add_bookmark(PaneId::Left, "Original".into(), None, &|_| true));
    let first = p.bookmarks()[0].clone();
    assert!(
        p.add_bookmark(PaneId::Left, "Duplicate".into(), None, &|_| panic!(
            "no redundant save"
        ))
    );
    assert_eq!(p.bookmarks(), [first]);
    assert_eq!(p.bookmarks()[0].slot, Some(1));
    assert!(p.add_bookmark(PaneId::Right, "Other".into(), None, &|_| true));
    assert_eq!(p.bookmarks()[1].slot, Some(2));
}

#[test]
fn moving_an_existing_hot_path_to_an_occupied_slot_keeps_both_paths() {
    let mut p = ready(test_root(), test_root().join("other"));
    assert!(p.assign_bookmark_slot(PaneId::Left, 1, &|_| true));
    assert!(p.assign_bookmark_slot(PaneId::Right, 2, &|_| true));
    let first = p.bookmarks()[0].clone();
    let second = p.bookmarks()[1].clone();
    // Ctrl+Shift+2 on a saved path moves it to place 2; the other moves up to 1.
    assert!(p.assign_bookmark_slot(PaneId::Left, 2, &|_| true));
    assert_eq!(p.bookmarks().len(), 2);
    assert_eq!(p.bookmarks()[0].id, second.id);
    assert_eq!(p.bookmarks()[0].path, second.path);
    assert_eq!(p.bookmarks()[0].slot, Some(1));
    assert_eq!(p.bookmarks()[1].id, first.id);
    assert_eq!(p.bookmarks()[1].path, first.path);
    assert_eq!(p.bookmarks()[1].slot, Some(2));
    // The message says where the path went, not that it was saved already.
    let label = first.display_text();
    assert_eq!(p.desktop.toast, format!("Moved to Hot Path 2: {label}"));
    assert!(p.assign_bookmark_slot(PaneId::Left, 2, &|_| true));
    assert_eq!(p.desktop.toast, format!("Already in Hot Paths: {label}"));
}

#[test]
fn new_hot_paths_go_last_and_numbers_close_up_after_a_removal() {
    let mut p = ready(test_root(), test_root());
    for index in 1..=11 {
        p.panes[0].path = test_root().join(format!("folder-{index}"));
        assert!(p.add_bookmark(PaneId::Left, format!("Folder {index}"), None, &|_| true));
    }
    assert_eq!(p.bookmarks().len(), 11);
    assert_eq!(p.bookmarks()[9].slot, Some(10));
    assert_eq!(p.bookmarks()[10].slot, None);
    // Removing number 4 moves the paths below it up a number: the eleventh is now 0.
    assert!(p.remove_bookmark(p.bookmarks()[3].id, &|_| true));
    assert_eq!(p.bookmarks()[9].name, "Folder 11");
    assert_eq!(p.bookmarks()[9].slot, Some(10));
    p.panes[0].path = test_root().join("replacement");
    assert!(p.add_bookmark(PaneId::Left, "Replacement".into(), None, &|_| true));
    assert_eq!(p.bookmarks().last().unwrap().name, "Replacement");
    assert_eq!(p.bookmarks().last().unwrap().slot, None);
}

#[test]
fn hot_path_identity_does_not_fold_case_or_unicode() {
    let first = test_root().join("Folder e\u{301}");
    for second in [
        test_root().join("folder e\u{301}"),
        test_root().join("Folder é"),
    ] {
        let mut p = ready(first.clone(), second.clone());
        assert!(p.add_bookmark(PaneId::Left, "First".into(), None, &|_| true));
        assert!(p.add_bookmark(PaneId::Right, "Second".into(), None, &|_| true));
        assert_eq!(p.bookmarks()[0].path, first);
        assert_eq!(p.bookmarks()[1].path, second);
    }
}

#[test]
fn component_equivalent_hot_paths_keep_the_first_raw_spelling() {
    let original = test_root().join("folder");
    let equivalent = original.join(".").join("");
    let mut p = ready(original.clone(), equivalent);
    assert!(p.add_bookmark(PaneId::Left, "Original".into(), None, &|_| true));
    assert!(
        p.add_bookmark(PaneId::Right, "Again".into(), None, &|_| panic!(
            "same path"
        ))
    );
    assert_eq!(p.bookmarks().len(), 1);
    assert_eq!(p.bookmarks()[0].path.as_os_str(), original.as_os_str());
}

#[test]
fn manager_moves_renumber_by_place_and_reject_stale_ids() {
    let left = test_root().join("left");
    let right = test_root().join("right");
    let mut p = ready(left.clone(), right.clone());
    assert!(p.add_bookmark(PaneId::Left, "Left".into(), None, &|_| true));
    assert!(p.add_bookmark(PaneId::Right, "Right".into(), None, &|_| true));
    let moved = p.bookmarks()[1].id;
    p.active = PaneId::Left;
    // Dropped on the first row, the path takes number 1 and the other moves down to 2.
    assert!(p.move_bookmark_to(moved, 0, &|command| {
        let Command::SavePreferences { preferences, .. } = command else {
            panic!("no navigation")
        };
        assert_eq!(preferences.bookmarks[0].path, right);
        assert_eq!(preferences.bookmarks[0].slot, Some(1));
        assert_eq!(preferences.bookmarks[1].path, left);
        assert_eq!(preferences.bookmarks[1].slot, Some(2));
        true
    }));
    assert!(!p.move_bookmark_to(moved, 0, &|_| panic!("already there")));
    // Removing it moves the other up to number 1.
    assert!(p.remove_bookmark(moved, &|_| true));
    assert_eq!(p.bookmarks()[0].slot, Some(1));
    assert!(!p.move_bookmark_to(moved, 1, &|_| panic!("stale identity")));
    assert!(!p.move_bookmark(moved, true, &|_| panic!("stale identity")));
}

#[test]
fn startup_duplicate_merge_preserves_local_callback_and_other_preferences() {
    let path = test_root().join("same");
    let mut p = Presenter::new(path.clone(), test_root());
    assert!(
        p.add_bookmark(PaneId::Left, "Local".into(), Some(2), &|_| panic!(
            "not loaded"
        ))
    );
    let local = p.bookmarks()[0].clone();
    p.apply_with_sender(
        Event::PreferencesLoaded(Ok(Box::new(midnight_core::AcceptedPreferences {
            preferences: UserPreferences {
                light_theme: PreferenceTheme::Light,
                bookmarks: vec![Bookmark {
                    network: None,
                    archive: None,
                    id: BookmarkId(40),
                    name: "Stored".into(),
                    path,
                    slot: Some(5),
                }],
                ..Default::default()
            },
            comparators: midnight_core::FileComparatorSnapshot::default(),
        }))),
        &|command| {
            if startup_metadata(&command) {
                return true;
            }
            let Command::SavePreferences { preferences, .. } = command else {
                panic!()
            };
            assert_eq!(preferences.light_theme, PreferenceTheme::Light);
            assert_eq!(preferences.bookmarks, std::slice::from_ref(&local));
            true
        },
    );
    assert_eq!(p.bookmarks(), [local]);
}

#[test]
fn rejected_save_keeps_bookmark_and_retry_preserves_latest_global_choices() {
    let mut p = ready(test_root(), test_root());
    assert!(p.add_bookmark(PaneId::Left, "字🧪".into(), Some(9), &|_| false));
    let bookmark = p.bookmarks()[0].clone();
    assert!(p.preferences.unsaved);
    p.change_preferences(1, 1, -1, &|command| {
        let Command::SavePreferences { preferences, .. } = command else {
            panic!()
        };
        assert_eq!(preferences.dark_theme, PreferenceTheme::Dark);
        assert_eq!(preferences.density, UiDensity::Touch);
        assert_eq!(
            preferences.bookmarks.as_slice(),
            std::slice::from_ref(&bookmark)
        );
        true
    });
    p.apply(Event::PreferencesLoaded(Ok(Box::default())));
    assert_eq!(p.bookmarks(), [bookmark]);
    assert_eq!(p.preferences.values.dark_theme, PreferenceTheme::Dark);
}

#[test]
fn invalid_bookmarks_and_unknown_slots_do_not_dispatch() {
    let mut p = ready(test_root(), test_root());
    for name in ["", " \t ", "bad\nname"] {
        assert!(!p.add_bookmark(PaneId::Left, name.into(), None, &|_| panic!()));
    }
    assert!(!p.add_bookmark(PaneId::Left, "valid".into(), Some(0), &|_| panic!()));
    assert!(!p.assign_bookmark_slot(PaneId::Left, 11, &|_| panic!()));
    assert!(!p.jump_bookmark(PaneId::Right, 1, &|_| panic!()));
    assert!(p.bookmarks().is_empty());
}

#[test]
fn removed_loaded_identity_is_never_reused_by_a_later_bookmark() {
    let mut p = Presenter::new(test_root(), test_root());
    p.apply(Event::PreferencesLoaded(Ok(Box::new(
        midnight_core::AcceptedPreferences {
            preferences: UserPreferences {
                bookmarks: vec![Bookmark {
                    network: None,
                    archive: None,
                    id: BookmarkId(500),
                    name: "Loaded".into(),
                    path: test_root(),
                    slot: None,
                }],
                ..Default::default()
            },
            comparators: midnight_core::FileComparatorSnapshot::default(),
        },
    ))));
    assert!(p.remove_bookmark(BookmarkId(500), &|_| true));
    assert!(p.add_bookmark(PaneId::Left, "New".into(), None, &|_| true));
    assert_eq!(p.bookmarks()[0].id, BookmarkId(501));
}

#[test]
fn automatic_hot_path_label_never_caps_or_rewrites_the_operation_path() {
    let path = test_root().join("字".repeat(40_000));
    let mut p = ready(path.clone(), test_root());
    assert!(p.assign_bookmark_slot(PaneId::Left, 10, &|_| true));
    assert_eq!(p.bookmarks()[0].name, "Hot Path 0");
    assert_eq!(p.bookmarks()[0].path, path);
}

/// Ctrl+Shift+digit inside an archive names the Hot Path after the archive folder shown,
/// not after the native folder the archive was opened from.
#[test]
fn an_assigned_hot_path_inside_an_archive_is_named_after_the_archive_folder() {
    let root = test_root();
    let mut presenter = Presenter::new(root.join("unrelated"), root.clone());
    presenter.panes[0].archive = Some(crate::presenter::archives::ArchivePane::unavailable(
        ArchiveAddress {
            nested: Vec::new(),
            format: None,
            provider: "midnight.fs.archive".into(),
            container: root.join("source.zip"),
            source_version: vec![1],
            components: vec![b"docs".to_vec(), b"src".to_vec()],
        },
        root.join("unrelated"),
    ));
    assert!(presenter.assign_bookmark_slot(PaneId::Left, 3, &|_| true));
    assert_eq!(presenter.bookmarks()[0].name, "src");
    // The only path: it takes the first place, number 1.
    assert_eq!(presenter.bookmarks()[0].slot, Some(1));
}

/// Adding a Hot Path changes nothing visible, so a short message confirms it: the folder
/// that was added, or that it was already saved. Each confirmation has a new generation,
/// so the same message shows again; a refused add shows none.
#[test]
fn adding_a_hot_path_is_confirmed_by_a_short_message() {
    let root = test_root();
    let mut presenter = Presenter::new(root.clone(), root.clone());
    assert_eq!(
        presenter.desktop.toast_generation, 0,
        "nothing shown at start"
    );
    assert!(presenter.add_bookmark(PaneId::Left, "Projects".into(), None, &|_| true));
    let label = presenter.bookmarks()[0].display_text();
    assert_eq!(
        presenter.desktop.toast,
        format!("Added to Hot Paths: {label}")
    );
    let first = presenter.desktop.toast_generation;
    assert_ne!(first, 0);
    assert!(
        presenter.desktop.notice.is_none(),
        "no notice takes the keyboard"
    );

    assert!(presenter.add_bookmark(PaneId::Left, "Projects".into(), None, &|_| true));
    assert_eq!(presenter.bookmarks().len(), 1);
    assert_eq!(
        presenter.desktop.toast,
        format!("Already in Hot Paths: {label}")
    );
    let second = presenter.desktop.toast_generation;
    assert_ne!(second, first);
    assert!(presenter.add_bookmark(PaneId::Left, "Projects".into(), None, &|_| true));
    assert_ne!(
        presenter.desktop.toast_generation, second,
        "the same text shows again"
    );

    // A Network location that is still opening is refused with a notice, not confirmed.
    let shown = presenter.desktop.toast_generation;
    presenter.panes[1].network_request = true;
    assert!(!presenter.add_bookmark(PaneId::Right, "Projects".into(), None, &|_| true));
    assert_eq!(presenter.desktop.toast_generation, shown);
}
