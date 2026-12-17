use super::*;

fn saved_tabs(paths: &[&str], active: usize) -> PaneTabPreferences {
    PaneTabPreferences {
        networks: Default::default(),
        archives: Default::default(),
        paths: paths.iter().map(|path| test_root().join(path)).collect(),
        active,
    }
}

#[test]
fn saved_tabs_restore_order_active_positions_and_requery_only_active_locations() {
    let mut p = Presenter::new(
        test_root().join("initial-left"),
        test_root().join("initial-right"),
    );
    let old_ids = [p.tabs(PaneId::Left)[0].id, p.tabs(PaneId::Right)[0].id];
    let saved = [
        saved_tabs(&["first", "文档 e\u{301} 🧪", "third"], 1),
        saved_tabs(&["right-a", "right-b"], 0),
    ];
    let sent = RefCell::new(Vec::new());
    p.apply_with_sender(
        Event::PreferencesLoaded(Ok(Box::new(midnight_core::AcceptedPreferences {
            preferences: UserPreferences {
                tabs: saved.clone(),
                ..Default::default()
            },
            comparators: midnight_core::FileComparatorSnapshot::default(),
        }))),
        &|command| {
            sent.borrow_mut().push(command);
            true
        },
    );
    for pane in [PaneId::Left, PaneId::Right] {
        let tabs = p.tabs(pane);
        let expected = &saved[pane.index()];
        assert_eq!(
            tabs.iter().map(|tab| tab.path.clone()).collect::<Vec<_>>(),
            expected.paths
        );
        assert_eq!(
            tabs.iter().position(|tab| tab.active),
            Some(expected.active)
        );
        assert!(tabs.iter().all(|tab| !old_ids.contains(&tab.id)));
        assert!(p.panes[pane.index()].entries.is_empty());
        assert!(p.panes[pane.index()].selected.is_empty());
        assert!(p.panes[pane.index()].history.is_empty());
    }
    assert_eq!(
        sent.borrow()
            .iter()
            .filter(|command| matches!(command, Command::Navigate { .. }))
            .count(),
        2
    );
}

#[test]
fn local_tab_edits_win_over_late_load_while_untouched_panel_restores() {
    let mut p = Presenter::new(test_root().join("local"), test_root());
    assert!(p.new_tab(PaneId::Left, &|_| true));
    let local = p.tabs(PaneId::Left);
    p.apply_with_sender(
        Event::PreferencesLoaded(Ok(Box::new(midnight_core::AcceptedPreferences {
            preferences: UserPreferences {
                tabs: [
                    saved_tabs(&["saved-left"], 0),
                    saved_tabs(&["right-a", "right-b"], 1),
                ],
                dark_theme: PreferenceTheme::Dark,
                ..Default::default()
            },
            comparators: midnight_core::FileComparatorSnapshot::default(),
        }))),
        &|_| true,
    );
    assert_eq!(p.tabs(PaneId::Left), local);
    assert_eq!(p.tabs(PaneId::Right).len(), 2);
    assert!(p.tabs(PaneId::Right)[1].active);
    assert_eq!(p.preferences.values.tabs[0].paths.len(), 2);
    assert_eq!(p.preferences.values.dark_theme, PreferenceTheme::Dark);
}

#[test]
fn startup_path_override_affects_only_its_panel_and_early_navigation_wins() {
    let mut p = Presenter::new(test_root().join("explicit"), test_root());
    p.set_tab_restore_overrides([true, false]);
    p.apply_with_sender(
        Event::PreferencesLoaded(Ok(Box::new(midnight_core::AcceptedPreferences {
            preferences: UserPreferences {
                tabs: [
                    saved_tabs(&["saved-left"], 0),
                    saved_tabs(&["saved-right"], 0),
                ],
                ..Default::default()
            },
            comparators: midnight_core::FileComparatorSnapshot::default(),
        }))),
        &|_| true,
    );
    assert_eq!(p.tabs(PaneId::Left)[0].path, test_root().join("explicit"));
    assert_eq!(
        p.tabs(PaneId::Right)[0].path,
        test_root().join("saved-right")
    );
    let mut p = Presenter::new(test_root(), test_root());
    assert!(p.navigate(
        PaneId::Left,
        test_root().join("early-user-path"),
        None,
        &|_| true
    ));
    p.apply_with_sender(
        Event::PreferencesLoaded(Ok(Box::new(midnight_core::AcceptedPreferences {
            preferences: UserPreferences {
                tabs: [
                    saved_tabs(&["saved-left"], 0),
                    saved_tabs(&["saved-right"], 0),
                ],
                ..Default::default()
            },
            comparators: midnight_core::FileComparatorSnapshot::default(),
        }))),
        &|_| true,
    );
    assert_eq!(
        p.tabs(PaneId::Left)[0].path,
        test_root().join("early-user-path")
    );
}

#[test]
fn closed_tabs_and_the_active_index_are_saved_and_survive_restart() {
    let mut p = Presenter::new(test_root().join("one"), test_root());
    p.apply_with_sender(Event::PreferencesLoaded(Ok(Box::default())), &|_| true);
    let saved = RefCell::new(None);
    let send = |command| {
        if let Command::SavePreferences { preferences, .. } = command {
            *saved.borrow_mut() = Some(preferences);
        }
        true
    };
    assert!(p.new_tab(PaneId::Left, &send));
    assert!(p.navigate(PaneId::Left, test_root().join("two"), None, &send));
    assert!(p.new_tab(PaneId::Left, &send));
    assert!(p.navigate(PaneId::Left, test_root().join("three"), None, &send));
    let tabs = p.tabs(PaneId::Left);
    assert!(p.select_tab(PaneId::Left, tabs[0].id, &send));
    assert!(p.close_tab(PaneId::Left, tabs[1].id, &send));
    let preferences = saved
        .into_inner()
        .expect("tab changes must enqueue a preference save");
    assert_eq!(preferences.tabs[0], saved_tabs(&["one", "three"], 0));
    let mut restarted = Presenter::new(test_root(), test_root());
    restarted.apply_with_sender(
        Event::PreferencesLoaded(Ok(Box::new(midnight_core::AcceptedPreferences {
            preferences: *preferences,
            comparators: midnight_core::FileComparatorSnapshot::default(),
        }))),
        &|_| true,
    );
    let tabs = restarted.tabs(PaneId::Left);
    assert_eq!(
        tabs.iter().map(|tab| tab.path.clone()).collect::<Vec<_>>(),
        saved_tabs(&["one", "three"], 0).paths
    );
    assert!(tabs[0].active);
}

#[test]
fn rejected_restore_retries_without_discarding_saved_tabs_or_current_view() {
    let mut p = Presenter::new(test_root().join("initial"), test_root());
    let original = p.tabs(PaneId::Left);
    p.apply_with_sender(
        Event::PreferencesLoaded(Ok(Box::new(midnight_core::AcceptedPreferences {
            preferences: UserPreferences {
                tabs: [saved_tabs(&["restored"], 0), PaneTabPreferences::default()],
                ..Default::default()
            },
            comparators: midnight_core::FileComparatorSnapshot::default(),
        }))),
        &|_| false,
    );
    assert_eq!(p.tabs(PaneId::Left), original);
    assert!(p.navigate(PaneId::Left, test_root().join("initial"), None, &|_| true));
    p.flush_loaded_preferences(&|_| true);
    assert_eq!(p.tabs(PaneId::Left)[0].path, test_root().join("restored"));
}

#[test]
fn a_start_without_changes_saves_nothing_and_the_next_save_keeps_its_panels() {
    let saved = [
        saved_tabs(&["saved-left-1", "saved-left-2"], 1),
        saved_tabs(&["saved-right"], 0),
    ];
    let given = [
        saved_tabs(&["given-left"], 0),
        saved_tabs(&["given-right"], 0),
    ];
    // Both, one or no panels given on the command line; a first start, with no saved
    // tabs, and a later one.
    for explicit in [[true, true], [true, false], [false, true], [false, false]] {
        for stored in [
            [PaneTabPreferences::default(), PaneTabPreferences::default()],
            saved.clone(),
        ] {
            let case = format!(
                "explicit {explicit:?}, saved tabs {}",
                stored[0].paths.len()
            );
            let mut p = Presenter::new(
                test_root().join("given-left"),
                test_root().join("given-right"),
            );
            p.set_tab_restore_overrides(explicit);
            assert!(
                !p.needs_initial_preferences(),
                "{case}: closing early has nothing to save"
            );
            let sent = RefCell::new(Vec::new());
            let send = |command: Command| {
                if let Command::SavePreferences { preferences, .. } = command {
                    sent.borrow_mut().push(preferences);
                }
                true
            };
            p.apply_with_sender(
                Event::PreferencesLoaded(Ok(Box::new(midnight_core::AcceptedPreferences {
                    preferences: UserPreferences {
                        tabs: stored.clone(),
                        ..Default::default()
                    },
                    comparators: midnight_core::FileComparatorSnapshot::default(),
                }))),
                &send,
            );
            assert!(
                sent.borrow().is_empty(),
                "{case}: the start saved its preferences"
            );
            assert_eq!(p.desktop.status, "", "{case}");
            assert!(
                p.pending_preferences_save().is_none(),
                "{case}: an exit would save"
            );
            // The given panels keep their paths; the others restore their saved tabs.
            let expected = [0, 1].map(|slot| {
                if explicit[slot] || stored[slot].paths.is_empty() {
                    given[slot].clone()
                } else {
                    stored[slot].clone()
                }
            });
            for pane in [PaneId::Left, PaneId::Right] {
                let tabs = p.tabs(pane);
                assert_eq!(
                    tabs.iter().map(|tab| tab.path.clone()).collect::<Vec<_>>(),
                    expected[pane.index()].paths,
                    "{case}: {pane:?}"
                );
                assert_eq!(
                    tabs.iter().position(|tab| tab.active),
                    Some(expected[pane.index()].active),
                    "{case}: {pane:?}"
                );
            }
            // The first change the user makes saves the panels as they are shown.
            p.change_preferences(PreferenceTheme::Iris.index(), 0, 0, &send);
            let saves = sent.into_inner();
            let [save] = saves.as_slice() else {
                panic!("{case}: a changed theme saves once, not {}", saves.len());
            };
            assert_eq!(save.light_theme, PreferenceTheme::Iris, "{case}");
            assert_eq!(save.tabs, expected, "{case}");
        }
    }
}

#[test]
fn new_tab_duplicates_raw_location_and_rejected_switch_preserves_current_view() {
    let base = test_root().join("文档 e\u{301} 🧪");
    let mut p = Presenter::new(base.clone(), test_root());
    let first = begin(&mut p, PaneId::Left, base.to_str().unwrap());
    finish(&mut p, PaneId::Left, first, vec![entry(1, "retained")]);
    let original = p.tabs(PaneId::Left)[0].id;
    assert!(!p.new_tab(PaneId::Left, &|_| false));
    assert_eq!(p.tabs(PaneId::Left).len(), 1);
    assert_eq!(p.panes[0].entries.len(), 1);
    assert!(p.new_tab(PaneId::Left, &|command| {
        assert!(matches!(command, Command::Navigate { ref path, .. } if path == &base));
        true
    }));
    let tabs = p.tabs(PaneId::Left);
    assert_eq!(tabs.len(), 2);
    assert_ne!(tabs[1].id, original);
    assert_eq!(tabs[1].path, base);
    assert!(tabs[1].active);
    assert_eq!(p.tabs(PaneId::Right).len(), 1);
    assert!(!p.select_tab(PaneId::Left, original, &|_| false));
    assert!(p.tabs(PaneId::Left)[1].active);
}

#[test]
fn parked_tab_results_never_replace_same_path_tab_and_generations_never_rewind() {
    let base = test_root();
    let mut p = Presenter::new(base.clone(), base.clone());
    let first = begin(&mut p, PaneId::Left, base.to_str().unwrap());
    let original = p.tabs(PaneId::Left)[0].id;
    assert!(p.new_tab(PaneId::Left, &|_| true));
    let second = NavigationId(p.panes[0].generation);
    assert!(second.0 > first.0);
    finish(&mut p, PaneId::Left, first, vec![entry(1, "old tab")]);
    assert!(p.panes[0].entries.is_empty());
    finish(&mut p, PaneId::Left, second, vec![entry(2, "new tab")]);
    assert_eq!(p.panes[0].entries[0].id, EntryId(2));
    assert!(p.select_tab(PaneId::Left, original, &|_| true));
    let third = NavigationId(p.panes[0].generation);
    assert!(third.0 > second.0);
    p.apply(Event::MetadataBatch {
        pane: PaneId::Left,
        navigation: second,
        entries: vec![(EntryId(2), EntryMetadata::default())],
    });
    finish(&mut p, PaneId::Left, second, vec![entry(2, "late new tab")]);
    assert!(p.panes[0].entries.is_empty());
    assert!(p.panes[0].metadata.is_empty());
    finish(&mut p, PaneId::Left, third, vec![entry(3, "restored tab")]);
    assert_eq!(p.panes[0].entries[0].id, EntryId(3));
}

#[test]
fn tab_histories_and_sort_are_independent_and_last_tab_close_is_noop() {
    let base = test_root();
    let mut p = Presenter::new(base.clone(), base.clone());
    let original = p.tabs(PaneId::Left)[0].id;
    assert!(!p.close_active_tab(PaneId::Left, &|_| panic!("last tab must remain")));
    for path in [base.clone(), base.join("a")] {
        let id = begin(&mut p, PaneId::Left, path.to_str().unwrap());
        finish(&mut p, PaneId::Left, id, vec![]);
    }
    p.panes[0].sort = SortSpec {
        column: SortColumn::Size,
        descending: true,
    };
    assert!(p.new_tab(PaneId::Left, &|_| true));
    let new = p.tabs(PaneId::Left)[1].id;
    let generation = NavigationId(p.panes[0].generation);
    finish(&mut p, PaneId::Left, generation, vec![]);
    let next = begin(&mut p, PaneId::Left, base.join("b").to_str().unwrap());
    finish(&mut p, PaneId::Left, next, vec![]);
    p.panes[0].sort = SortSpec::default();
    assert!(p.select_tab(PaneId::Left, original, &|_| true));
    assert_eq!(p.panes[0].history, [base.clone(), base.join("a")]);
    assert_eq!(p.panes[0].sort.column, SortColumn::Size);
    assert!(!p.close_tab(PaneId::Left, original, &|_| false));
    assert_eq!(p.tabs(PaneId::Left).len(), 2);
    assert!(p.close_tab(PaneId::Left, original, &|_| true));
    assert_eq!(p.tabs(PaneId::Left)[0].id, new);
    assert_eq!(p.panes[0].display_path(), base.join("b"));
    assert!(!p.close_tab(PaneId::Left, new, &|_| panic!("keep last tab")));
}

#[test]
fn closing_a_tab_cannot_revive_a_delayed_directory_open_from_the_same_path() {
    let base = test_root().join("base");
    let link = base.join("link");
    let mut p = Presenter::new(base.clone(), test_root());
    let first = begin(&mut p, PaneId::Left, base.to_str().unwrap());
    finish(
        &mut p,
        PaneId::Left,
        first,
        vec![Entry::new(EntryId(7), link.clone(), EntryKind::Symlink)],
    );
    let opened = RefCell::new(None);
    assert!(p.open(PaneId::Left, 1, &|command| {
        *opened.borrow_mut() = Some(command);
        true
    }));
    let Command::OpenEntry {
        request,
        navigation,
        ..
    } = opened.into_inner().unwrap()
    else {
        panic!("expected native link classification")
    };
    assert!(p.new_tab(PaneId::Left, &|_| true));
    let second = NavigationId(p.panes[0].generation);
    assert!(p.close_active_tab(PaneId::Left, &|_| true));
    assert!(p.panes[0].generation > second.0);
    p.apply_with_sender(
        Event::DesktopActionFinished {
            request,
            result: Ok(DesktopActionResult::OpenDirectory {
                pane: PaneId::Left,
                navigation,
                path: link,
            }),
        },
        &|_| panic!("closed generation must not navigate any tab"),
    );
    assert_eq!(p.panes[0].display_path(), base);
}

#[test]
fn parked_tabs_release_snapshots_on_the_backend_and_restore_cursor_by_raw_path() {
    let base = test_root().join("base");
    let cursor_path = base.join("文档 e\u{301} 🧪");
    let mut p = Presenter::new(base.clone(), test_root());
    let original = p.tabs(PaneId::Left)[0].id;
    let first = begin(&mut p, PaneId::Left, base.to_str().unwrap());
    let entries: Arc<[Entry]> =
        vec![Entry::new(EntryId(7), cursor_path.clone(), EntryKind::File)].into();
    let index = Arc::new(DirectoryIndex::from_entries(&entries));
    let weak_entries = Arc::downgrade(&entries);
    let weak_index = Arc::downgrade(&index);
    p.apply(Event::ListingFinished {
        pane: PaneId::Left,
        navigation: first,
        entries,
        index,
    });
    select_row(&mut p, PaneId::Left, 1, true);
    assert!(p.new_tab(PaneId::Left, &|_| true));
    assert!(weak_entries.upgrade().is_some());
    let retired = p.take_retired();
    std::thread::spawn(move || drop(retired)).join().unwrap();
    assert!(weak_entries.upgrade().is_none());
    assert!(weak_index.upgrade().is_none());
    assert!(p.select_tab(PaneId::Left, original, &|_| true));
    let navigation = NavigationId(p.panes[0].generation);
    finish(
        &mut p,
        PaneId::Left,
        navigation,
        vec![Entry::new(EntryId(99), cursor_path, EntryKind::File)],
    );
    assert_eq!(p.panes[0].cursor, Some(EntryId(99)));
    assert!(
        p.panes[0].selected.is_empty(),
        "reactivation refresh resets selection"
    );
}

#[test]
fn tab_cycling_wraps_within_the_chosen_pane_and_inactive_close_never_navigates() {
    let mut p = Presenter::new(test_root(), test_root());
    let original = p.tabs(PaneId::Left)[0].id;
    assert!(p.new_tab(PaneId::Left, &|_| true));
    let second = p.tabs(PaneId::Left)[1].id;
    assert!(p.cycle_tab(PaneId::Left, 1, &|_| true));
    assert!(p.tabs(PaneId::Left)[0].active);
    assert!(p.cycle_tab(PaneId::Left, -1, &|_| true));
    assert!(p.tabs(PaneId::Left)[1].active);
    assert!(p.close_tab(PaneId::Left, original, &|_| panic!(
        "inactive close is local"
    )));
    assert_eq!(p.tabs(PaneId::Left)[0].id, second);
    assert_eq!(p.tabs(PaneId::Right).len(), 1);
    assert_eq!(p.panes[1].generation, 0);
}

#[test]
fn parking_a_provisional_location_keeps_its_committed_history_branch() {
    let base = test_root();
    let mut p = Presenter::new(base.clone(), base.clone());
    let original = p.tabs(PaneId::Left)[0].id;
    for path in [base.join("a"), base.join("b")] {
        let navigation = begin(&mut p, PaneId::Left, path.to_str().unwrap());
        finish(&mut p, PaneId::Left, navigation, vec![]);
    }
    let pending = base.join("c");
    begin(&mut p, PaneId::Left, pending.to_str().unwrap());
    assert!(p.new_tab(PaneId::Left, &|_| true));
    assert!(p.select_tab(PaneId::Left, original, &|_| true));
    let navigation = NavigationId(p.panes[0].generation);
    finish(&mut p, PaneId::Left, navigation, vec![]);
    assert_eq!(
        p.panes[0].history,
        [base.join("a"), base.join("b"), pending]
    );
}

#[test]
fn default_titles_follow_each_tabs_folder_while_callback_identities_remain_stable() {
    let base = test_root();
    let mut p = Presenter::new(base.join("Alpha"), base.clone());
    let original = p.tabs(PaneId::Left)[0].id;
    assert_eq!(p.tabs(PaneId::Left)[0].title, "Alpha");
    let first = begin(
        &mut p,
        PaneId::Left,
        base.join("文档 e\u{301} 🧪").to_str().unwrap(),
    );
    finish(&mut p, PaneId::Left, first, vec![]);
    assert_eq!(p.tabs(PaneId::Left)[0].title, "文档 e\u{301} 🧪");
    assert_eq!(p.tabs(PaneId::Left)[0].id, original);
    assert!(p.new_tab(PaneId::Left, &|_| true));
    let second = begin(&mut p, PaneId::Left, base.join("Charlie").to_str().unwrap());
    finish(&mut p, PaneId::Left, second, vec![]);
    let tabs = p.tabs(PaneId::Left);
    assert_eq!(tabs[0].title, "文档 e\u{301} 🧪");
    assert_eq!(tabs[1].title, "Charlie");
    assert!(p.select_tab(PaneId::Left, original, &|_| true));
    let tabs = p.tabs(PaneId::Left);
    assert_eq!(tabs[0].title, "文档 e\u{301} 🧪");
    assert!(tabs[0].active);
    assert_eq!(tabs[1].title, "Charlie");
}

#[test]
fn tooltip_paths_include_archive_members_in_active_and_parked_tabs() {
    let mut p = super::archives::archive_pane();
    let archive = p.panes[0].archive.as_mut().unwrap();
    archive.location.trail.push((8, "nested.7z".into()));
    archive.location.trail.push((9, "文档".into()));
    let expected = test_root()
        .join("sample.zip")
        .join("nested.7z")
        .join("文档");
    let original = p.tabs(PaneId::Left)[0].id;
    assert_eq!(
        p.tabs(PaneId::Left)[0].display_path,
        expected.to_string_lossy()
    );
    assert_eq!(p.tabs(PaneId::Left)[0].title, "文档");
    assert!(p.new_tab(PaneId::Left, &|_| true));
    let parked = p
        .tabs(PaneId::Left)
        .into_iter()
        .find(|tab| tab.id == original)
        .unwrap();
    assert!(!parked.active);
    assert_eq!(parked.display_path, expected.to_string_lossy());
    assert_eq!(
        parked.path,
        test_root(),
        "native navigation authority is unchanged"
    );
}

#[test]
fn reopen_closed_tab_brings_back_its_place_location_sort_and_cursor() {
    let base = test_root().join("base");
    let mut p = Presenter::new(base.clone(), test_root());
    assert!(
        !p.reopen_closed_tab(PaneId::Left, &|_| panic!("nothing was closed")),
        "nothing closed: nothing to reopen"
    );
    let first = begin(&mut p, PaneId::Left, base.to_str().unwrap());
    finish(&mut p, PaneId::Left, first, vec![]);
    assert!(p.new_tab(PaneId::Left, &|_| true));
    let closed_path = base.join("closed");
    let cursor_path = closed_path.join("文档 e\u{301} 🧪");
    let shown = begin(&mut p, PaneId::Left, closed_path.to_str().unwrap());
    finish(
        &mut p,
        PaneId::Left,
        shown,
        vec![Entry::new(EntryId(7), cursor_path.clone(), EntryKind::File)],
    );
    select_row(&mut p, PaneId::Left, 1, true);
    p.panes[0].sort = SortSpec {
        column: SortColumn::Size,
        descending: true,
    };
    assert!(p.new_tab(PaneId::Left, &|_| true));
    let closed = p.tabs(PaneId::Left)[1].id;
    assert!(p.close_tab(PaneId::Left, closed, &|_| true));
    assert_eq!(p.tabs(PaneId::Left).len(), 2);
    assert!(!p.reopen_closed_tab(PaneId::Left, &|_| false));
    assert_eq!(
        p.tabs(PaneId::Left).len(),
        2,
        "a refused reopen adds no tab"
    );
    assert!(
        !p.reopen_closed_tab(PaneId::Right, &|_| panic!("the other panel")),
        "each panel reopens only its own closed tabs"
    );
    assert!(p.reopen_closed_tab(PaneId::Left, &|command| {
        assert!(matches!(command, Command::Navigate { ref path, .. } if path == &closed_path));
        true
    }));
    let tabs = p.tabs(PaneId::Left);
    assert_eq!(tabs.len(), 3);
    assert_eq!(tabs[1].path, closed_path, "back at its former place");
    assert!(tabs[1].active);
    assert!(
        !tabs.iter().any(|tab| tab.id == closed),
        "a new tab identity"
    );
    assert_eq!(p.panes[0].sort.column, SortColumn::Size);
    let navigation = NavigationId(p.panes[0].generation);
    finish(
        &mut p,
        PaneId::Left,
        navigation,
        vec![Entry::new(EntryId(99), cursor_path, EntryKind::File)],
    );
    assert_eq!(p.panes[0].cursor, Some(EntryId(99)));
    assert!(
        !p.reopen_closed_tab(PaneId::Left, &|_| panic!("reopened once")),
        "each closed tab reopens once"
    );
}

#[test]
fn closed_tabs_reopen_newest_first_at_most_128_and_within_the_tab_limit() {
    let base = test_root();
    let folder = |index: usize| base.join(format!("{index}"));
    let mut p = Presenter::new(base.clone(), base.clone());
    for index in 0..132 {
        assert!(p.new_tab(PaneId::Left, &|_| true));
        let navigation = begin(&mut p, PaneId::Left, folder(index).to_str().unwrap());
        finish(&mut p, PaneId::Left, navigation, vec![]);
        assert!(p.close_active_tab(PaneId::Left, &|_| true));
    }
    assert_eq!(p.tabs(PaneId::Left).len(), 1);
    let kept: Vec<_> = (4..132).map(folder).collect();
    assert_eq!(
        p.closed_tabs(PaneId::Left),
        kept,
        "the newest 128 are kept, the oldest four let go"
    );
    assert!(p.closed_tabs(PaneId::Right).is_empty());
    for index in (121..132).rev() {
        assert!(p.reopen_closed_tab(PaneId::Left, &|_| true));
        assert_eq!(p.panes[0].display_path(), folder(index));
    }
    // Each was the second tab when it was closed, so each comes back there.
    let paths: Vec<_> = p
        .tabs(PaneId::Left)
        .into_iter()
        .map(|tab| tab.path)
        .collect();
    let expected: Vec<_> = std::iter::once(base.clone())
        .chain((121..132).map(folder))
        .collect();
    assert_eq!(paths, expected);
    assert_eq!(
        p.closed_tabs(PaneId::Left),
        (4..121).map(folder).collect::<Vec<_>>()
    );
    while p.tabs(PaneId::Left).len() < MAX_TABS_PER_PANE {
        assert!(p.new_tab(PaneId::Left, &|_| true));
    }
    assert!(!p.reopen_closed_tab(PaneId::Left, &|_| panic!("the panel is full")));
    assert_eq!(p.tabs(PaneId::Left).len(), MAX_TABS_PER_PANE);
    assert_eq!(
        p.closed_tabs(PaneId::Left).len(),
        117,
        "a full panel keeps them"
    );
    let last = p.tabs(PaneId::Left)[MAX_TABS_PER_PANE - 1].id;
    assert!(p.close_tab(PaneId::Left, last, &|_| true));
    assert!(
        p.reopen_closed_tab(PaneId::Left, &|_| true),
        "the newest closed tab"
    );
    assert_eq!(
        p.tabs(PaneId::Left)[MAX_TABS_PER_PANE - 1].id,
        p.active_tab(PaneId::Left)
    );
    assert!(!p.reopen_closed_tab(PaneId::Left, &|_| panic!("full again")));
}

#[test]
fn a_closed_archive_tab_reopens_its_archive_by_address() {
    let mut p = super::archives::archive_pane();
    let address = p.panes[0].archive.as_ref().unwrap().saved_address();
    assert!(p.new_tab(PaneId::Left, &|_| true));
    let archive_tab = p.tabs(PaneId::Left)[0].id;
    assert!(p.close_tab(PaneId::Left, archive_tab, &|_| true));
    assert!(p.reopen_closed_tab(PaneId::Left, &|command| {
        assert!(matches!(
            command,
            Command::ArchiveNavigate { action: ArchiveAction::List(ref location), replaces: None, .. }
                if location.address == address
        ));
        true
    }));
    let tabs = p.tabs(PaneId::Left);
    assert_eq!(tabs.len(), 2);
    assert!(tabs[0].active, "back at the first place");
    assert_eq!(
        p.panes[0].archive.as_ref().unwrap().saved_address(),
        address
    );
}
