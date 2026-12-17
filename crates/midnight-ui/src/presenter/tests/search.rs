use super::*;

pub(super) fn snapshot(p: &mut Presenter, names: &[&str]) -> Arc<[Entry]> {
    let path = test_root();
    let navigation = begin(p, PaneId::Left, path.to_str().unwrap());
    let source: Arc<[Entry]> = names
        .iter()
        .enumerate()
        .map(|(row, name)| Entry::new(EntryId(row as u64 + 1), path.join(name), EntryKind::File))
        .collect::<Vec<_>>()
        .into();
    p.apply(Event::ListingFinished {
        pane: PaneId::Left,
        navigation,
        entries: source.clone(),
        index: Arc::new(DirectoryIndex::from_entries(&source)),
    });
    source
}

pub(super) fn query(p: &mut Presenter, text: &str) -> SearchRequest {
    let sent = RefCell::new(Vec::new());
    p.change_search_query(PaneId::Left, text, &|command| {
        sent.borrow_mut().push(command);
        true
    });
    sent.into_inner()
        .into_iter()
        .find_map(|command| match command {
            Command::Search(request) => Some(request),
            _ => None,
        })
        .expect("a committed source must be searched on the backend")
}

pub(super) fn result(request: &SearchRequest, rows: &[usize], end: usize) -> Arc<SearchResult> {
    let entries: Vec<_> = rows
        .iter()
        .map(|row| request.source[*row].clone())
        .collect();
    Arc::new(SearchResult {
        source: request.source.clone(),
        filtered: request
            .source
            .iter()
            .enumerate()
            .map(|(source_row, _)| SearchMatch {
                source_row,
                display_prefix_end: 0,
            })
            .collect::<Vec<_>>()
            .into(),
        filtered_index: Arc::new(DirectoryIndex::from_entries(&request.source)),
        matches: rows
            .iter()
            .map(|row| SearchMatch {
                source_row: *row,
                display_prefix_end: end,
            })
            .collect::<Vec<_>>()
            .into(),
        index: Arc::new(DirectoryIndex::from_entries(&entries)),
    })
}

pub(super) fn accept(p: &mut Presenter, request: &SearchRequest, result: Arc<SearchResult>) {
    p.apply(Event::SearchReady {
        pane: request.pane,
        navigation: request.navigation,
        revision: request.revision,
        result,
    });
}

#[test]
fn filter_projects_display_and_selection_without_replacing_native_snapshot_or_scan_scope() {
    let mut p = Presenter::new(test_root(), test_root());
    let source = snapshot(&mut p, &["alpha", "beta", "alpine", "gamma"]);
    let request = query(&mut p, "al");
    let found = result(&request, &[0, 2], 2);
    accept(&mut p, &request, found.clone());
    assert_eq!(p.panes[0].display_len(), 4);
    assert_eq!(p.panes[0].search_prefix_end(0), 2);
    assert_eq!(p.panes[0].search_prefix_end(1), 0);
    set_selected(&mut p, PaneId::Left, &[EntryId(1), EntryId(2)]);
    p.preferences.values.quick_search_filter = true;
    p.search_filter_changed();
    assert_eq!(p.panes[0].display_len(), 2);
    assert_eq!(p.panes[0].display_entry(1).unwrap().id, EntryId(3));
    assert!(Arc::ptr_eq(&p.panes[0].entries, &source));
    assert!(Arc::ptr_eq(
        &p.visible_directory(PaneId::Left).unwrap().entries,
        &source
    ));
    let sent = RefCell::new(Vec::new());
    p.flush_selection(&|command| {
        sent.borrow_mut().push(command);
        true
    });
    let commands = sent.borrow();
    let Command::Selection(rebase) = commands.last().unwrap() else {
        panic!()
    };
    assert!(matches!(rebase.action, SelectionAction::Rebase));
    assert!(Arc::ptr_eq(rebase.view.as_ref().unwrap(), &found.index));
    assert!(rebase.seed.contains_path(&source[1].path));
    drop(commands);
    p.bulk_selection(PaneId::Left, SelectionOperation::All, &|command| {
        let Command::Selection(request) = command else {
            panic!()
        };
        assert!(Arc::ptr_eq(request.view.as_ref().unwrap(), &found.index));
        true
    });
    p.apply(Event::SelectionChanged {
        pane: PaneId::Left,
        navigation: NavigationId(p.panes[0].generation),
        revision: p.panes[0].selection_revision,
        selection: Arc::new(SelectionSnapshot::from_bits(found.index.clone(), vec![3]).unwrap()),
        deferred: Default::default(),
    });
    assert!(!p.panes[0].selected.contains_path(&source[1].path));
    p.change_search_query(PaneId::Left, "", &|_| true);
    assert_eq!(p.panes[0].display_len(), 4);
    assert!(!p.panes[0].selected.contains_path(&source[1].path));
}

#[test]
fn delayed_queries_and_equal_but_unrelated_sources_cannot_retarget_search() {
    let mut p = Presenter::new(test_root(), test_root());
    snapshot(&mut p, &["alpha", "beta", "alpine"]);
    let old = query(&mut p, "al");
    let latest = query(&mut p, "b");
    accept(&mut p, &old, result(&old, &[0, 2], 2));
    assert!(p.panes[0].search.pending);
    let mut wrong_source = (*result(&latest, &[1], 1)).clone();
    wrong_source.source = latest.source.to_vec().into();
    accept(&mut p, &latest, Arc::new(wrong_source));
    assert!(p.panes[0].search.pending);
    accept(&mut p, &latest, result(&latest, &[1], 1));
    assert_eq!(p.panes[0].cursor, Some(EntryId(2)));
    accept(&mut p, &latest, result(&latest, &[0], 1));
    assert_eq!(
        p.panes[0].cursor,
        Some(EntryId(2)),
        "duplicate completed results cannot replace an accepted view"
    );
    let context = p.panes[0].search.input_context;
    let previous_revision = latest.revision;
    assert!(p.navigate(PaneId::Left, test_root(), None, &|_| true));
    let navigation = NavigationId(p.panes[0].generation);
    assert_eq!(p.panes[0].search.query, "b");
    assert_eq!(p.panes[0].search.input_context, context);
    let source: Arc<[Entry]> = vec![Entry::new(
        EntryId(50),
        test_root().join("beta"),
        EntryKind::File,
    )]
    .into();
    let sent = RefCell::new(Vec::new());
    p.apply_with_sender(
        Event::ListingFinished {
            pane: PaneId::Left,
            navigation,
            entries: source.clone(),
            index: Arc::new(DirectoryIndex::from_entries(&source)),
        },
        &|command| {
            sent.borrow_mut().push(command);
            true
        },
    );
    let next = sent
        .into_inner()
        .into_iter()
        .find_map(|command| match command {
            Command::Search(request) => Some(request),
            _ => None,
        })
        .unwrap();
    assert!(next.revision > previous_revision);
    assert!(Arc::ptr_eq(&next.source, &source));
    accept(&mut p, &latest, result(&latest, &[1], 1));
    assert!(p.panes[0].search.pending);
    accept(&mut p, &next, result(&next, &[0], 1));
    assert_eq!(p.panes[0].cursor, Some(EntryId(50)));
    assert!(p.new_tab(PaneId::Left, &|_| true));
    assert!(p.panes[0].search.query.is_empty());
    assert!(p.panes[0].search.input_context > context);
    assert!(p.search_revisions[0] > next.revision);
}

#[test]
fn streaming_and_queue_pressure_wait_for_immutable_source_and_retry_without_losing_query() {
    let mut p = Presenter::new(test_root(), test_root());
    p.preferences.values.quick_search_filter = true;
    let navigation = begin(&mut p, PaneId::Left, test_root().to_str().unwrap());
    let commands = RefCell::new(Vec::new());
    p.change_search_query(PaneId::Left, "al", &|command| {
        assert!(!matches!(command, Command::Search(_)));
        commands.borrow_mut().push(command);
        true
    });
    assert!(p.panes[0].search.pending);
    assert_eq!(p.panes[0].display_len(), 0);
    let source: Arc<[Entry]> = vec![entry(1, "alpha"), entry(2, "beta")].into();
    p.apply_with_sender(
        Event::ListingFinished {
            pane: PaneId::Left,
            navigation,
            entries: source.clone(),
            index: Arc::new(DirectoryIndex::from_entries(&source)),
        },
        &|_| false,
    );
    assert!(p.panes[0].search.pending);
    assert!(!p.bulk_selection(PaneId::Left, SelectionOperation::All, &|_| panic!()));
    let delivered = RefCell::new(None);
    p.flush_search(&|command| {
        *delivered.borrow_mut() = Some(command);
        true
    });
    let Some(Command::Search(request)) = delivered.into_inner() else {
        panic!()
    };
    assert!(Arc::ptr_eq(&request.source, &source));
    assert_eq!(request.query, "al");
    p.change_search_query(PaneId::Left, "", &|_| true);
    accept(&mut p, &request, result(&request, &[0], 2));
    assert_eq!(p.panes[0].display_len(), 2);
    assert!(!p.panes[0].search.pending);
    assert_eq!(p.panes[0].search_prefix_end(0), 0);
}

#[test]
fn match_navigation_is_bounded_and_a_missing_name_keeps_the_shown_cursor() {
    let mut p = Presenter::new(test_root(), test_root());
    snapshot(&mut p, &["alpha", "beta", "alpine", "gamma", "al"]);
    let request = query(&mut p, "al");
    accept(&mut p, &request, result(&request, &[0, 2, 4], 2));
    for (key, id) in [
        (2, 1),
        (3, 3),
        (3, 5),
        (3, 5),
        (6, 1),
        (5, 5),
        (4, 1),
        (7, 5),
    ] {
        p.move_search_cursor(PaneId::Left, key);
        assert_eq!(p.panes[0].cursor, Some(EntryId(id)));
    }
    let request = query(&mut p, "missing");
    assert!(
        !p.panes[0].focus_matches_search(),
        "a pending query has no match"
    );
    accept(&mut p, &request, result(&request, &[], 0));
    assert_eq!(p.panes[0].cursor, Some(EntryId(5)));
    assert_eq!(p.panes[0].search.query, "missing");
    assert!(!p.panes[0].focus_matches_search());
    // Commands act on the shown cursor row (`search_commands`); only Enter asks for a match.
    assert!(p.panes[0].focus_actionable());
    p.preferences.values.quick_search_filter = true;
    p.search_filter_changed();
    assert_eq!(
        p.focused_name(PaneId::Left),
        None,
        "a row the quick filter hides cannot enter a command"
    );
    p.change_search_query(PaneId::Left, "", &|_| true);
    assert_eq!(p.focused_name(PaneId::Left), Some(PathBuf::from("al")));
}

#[test]
fn checkbox_and_late_saved_filter_apply_to_already_matched_queries() {
    for load_saved in [false, true] {
        let mut p = Presenter::new(test_root(), test_root());
        snapshot(&mut p, &["alpha", "beta", "alpine"]);
        let request = query(&mut p, "al");
        accept(&mut p, &request, result(&request, &[0, 2], 2));
        if load_saved {
            p.apply(Event::PreferencesLoaded(Ok(Box::new(
                midnight_core::AcceptedPreferences {
                    preferences: UserPreferences {
                        quick_search_filter: true,
                        ..Default::default()
                    },
                    comparators: midnight_core::FileComparatorSnapshot::default(),
                },
            ))));
        } else {
            p.change_search_filter(true, &|_| true);
        }
        assert_eq!(p.panes[0].display_len(), 2);
        assert_eq!(p.panes[0].search.query, "al");
        assert_eq!(p.panes[0].search_prefix_end(1), 2);
        assert!(p.panes[0].selection_rebase_pending);
        p.change_search_filter(false, &|_| true);
        assert_eq!(p.panes[0].display_len(), 3);
        assert_eq!(p.panes[0].search.query, "al");
    }
}

#[test]
fn escape_cancel_retries_after_queue_pressure_and_never_cancels_a_newer_query() {
    let mut p = Presenter::new(test_root(), test_root());
    snapshot(&mut p, &["alpha", "beta"]);
    let first = query(&mut p, "al");
    p.change_search_query(PaneId::Left, "", &|_| false);
    let cancelled = p.search_revisions[0];
    let retry = RefCell::new(Vec::new());
    p.flush_search(&|command| {
        retry.borrow_mut().push(command);
        true
    });
    assert!(
        retry.borrow().iter().any(|command| matches!(command,
        Command::CancelSearch { pane: PaneId::Left, revision } if *revision == cancelled)),
        "Escape cancellation must be retried even though the query is now empty"
    );
    assert!(cancelled > first.revision);
    query(&mut p, "b");
    p.change_search_query(PaneId::Left, "", &|_| false);
    p.change_search_query(PaneId::Left, "a", &|_| false);
    let delivered = RefCell::new(Vec::new());
    p.flush_search(&|command| {
        delivered.borrow_mut().push(command);
        true
    });
    let delivered = delivered.into_inner();
    let latest = delivered
        .iter()
        .find_map(|command| match command {
            Command::Search(request) => Some(request.revision),
            _ => None,
        })
        .unwrap();
    assert!(delivered.iter().all(|command| !matches!(command,
        Command::CancelSearch { revision, .. } if *revision >= latest)));
    p.flush_search(&|_| panic!("a successful newer search supersedes every stale cancellation"));
    p.change_search_query(PaneId::Left, "", &|_| false);
    assert!(p.new_tab(PaneId::Left, &|command| !matches!(
        command,
        Command::CancelSearch { .. }
    )));
    let latest_context = p.search_revisions[0];
    let retry = RefCell::new(Vec::new());
    p.flush_search(&|command| {
        retry.borrow_mut().push(command);
        true
    });
    assert!(
        retry.borrow().iter().any(|command| matches!(command,
        Command::CancelSearch { revision, .. } if *revision == latest_context)),
        "a tab replacement must not discard a pending physical-pane cancellation"
    );
}

#[test]
fn failed_refresh_searches_the_restored_canonical_generation_and_keeps_its_error() {
    let mut p = Presenter::new(test_root(), test_root());
    let source = snapshot(&mut p, &["alpha", "beta"]);
    let request = query(&mut p, "al");
    p.apply(Event::SearchFailed {
        pane: PaneId::Left,
        navigation: request.navigation,
        revision: request.revision,
        error: FsError::from_io(
            "search",
            &test_root(),
            io::Error::other("search unavailable"),
        ),
    });
    assert!(p.navigate(PaneId::Left, test_root(), None, &|_| true));
    let failed = NavigationId(p.panes[0].generation);
    let sent = RefCell::new(Vec::new());
    p.apply_with_sender(
        Event::ListingFailed {
            pane: PaneId::Left,
            navigation: failed,
            error: FsError::from_io(
                "refresh",
                &test_root(),
                io::Error::new(io::ErrorKind::PermissionDenied, "refresh denied"),
            ),
        },
        &|command| {
            sent.borrow_mut().push(command);
            true
        },
    );
    let retry = sent
        .into_inner()
        .into_iter()
        .find_map(|command| match command {
            Command::Search(request) => Some(request),
            _ => None,
        })
        .unwrap();
    assert_eq!(retry.navigation, request.navigation);
    assert_ne!(retry.navigation, failed);
    assert!(Arc::ptr_eq(&retry.source, &source));
    accept(&mut p, &retry, result(&retry, &[0], 2));
    assert!(p.panes[0].focus_actionable());
    assert!(p.panes[0].error.contains("refresh denied"));
}

#[test]
fn unchanged_query_refresh_and_sort_keep_a_still_matching_raw_cursor() {
    for resort in [false, true] {
        let mut p = Presenter::new(test_root(), test_root());
        let source = snapshot(&mut p, &["al-a", "al-b", "al-c"]);
        let request = query(&mut p, "al");
        accept(&mut p, &request, result(&request, &[0, 1, 2], 2));
        p.move_search_cursor(PaneId::Left, 3);
        assert_eq!(p.panes[0].cursor, Some(EntryId(2)));
        if resort {
            assert!(p.sort(PaneId::Left, SortColumn::Name, &|_| true));
        } else {
            assert!(p.refresh_if_changed(PaneId::Left, request.navigation, &|_| true));
        }
        let refreshed: Arc<[Entry]> =
            vec![source[2].clone(), source[0].clone(), source[1].clone()].into();
        let sent = RefCell::new(Vec::new());
        p.apply_with_sender(
            Event::ListingFinished {
                pane: PaneId::Left,
                navigation: NavigationId(p.panes[0].generation),
                index: Arc::new(DirectoryIndex::from_entries(&refreshed)),
                entries: refreshed,
            },
            &|command| {
                sent.borrow_mut().push(command);
                true
            },
        );
        let refreshed = sent
            .into_inner()
            .into_iter()
            .find_map(|command| match command {
                Command::Search(request) => Some(request),
                _ => None,
            })
            .unwrap();
        accept(&mut p, &refreshed, result(&refreshed, &[0, 1, 2], 2));
        assert_eq!(
            p.panes[0].cursor,
            Some(EntryId(2)),
            "an unchanged query must preserve the raw focused match after refresh/sort"
        );
        if !resort {
            assert!(
                p.panes[0].preserve_viewport,
                "a watch refresh must preserve its scroll intent"
            );
        }
        let changed = query(&mut p, "al-");
        accept(&mut p, &changed, result(&changed, &[0, 1, 2], 3));
        assert_eq!(
            p.panes[0].cursor,
            Some(EntryId(3)),
            "a changed query still starts at its first match"
        );
    }
}

#[test]
fn filter_checkbox_keeps_a_current_match_and_replaces_only_a_hidden_cursor() {
    let mut p = Presenter::new(test_root(), test_root());
    snapshot(&mut p, &["al-a", "al-b", "other"]);
    let request = query(&mut p, "al");
    accept(&mut p, &request, result(&request, &[0, 1], 2));
    p.move_search_cursor(PaneId::Left, 3);
    assert_eq!(p.panes[0].cursor, Some(EntryId(2)));
    p.change_search_filter(true, &|_| true);
    assert_eq!(
        p.panes[0].cursor,
        Some(EntryId(2)),
        "changing the display mode does not change a still-visible focused match"
    );
    p.change_search_filter(false, &|_| true);
    assert_eq!(p.panes[0].cursor, Some(EntryId(2)));
    p.select_row(PaneId::Left, p.panes[0].parent_offset() + 2, false, &|_| {
        true
    });
    assert_eq!(p.panes[0].cursor, Some(EntryId(3)));
    p.change_search_filter(true, &|_| true);
    assert_eq!(
        p.panes[0].cursor,
        Some(EntryId(1)),
        "a newly hidden cursor falls back to the first match"
    );
}

#[test]
fn rows_show_bidi_controls_as_escapes_and_keep_the_highlight_on_the_matched_prefix() {
    use slint::Model;
    let mut p = Presenter::new(test_root(), test_root());
    // Shown raw, the override control makes the name read "photoexe.jpg".
    let source = snapshot(&mut p, &["photo\u{202e}gpj.exe", "plain.txt"]);
    let request = query(&mut p, "photo\u{202e}g");
    accept(
        &mut p,
        &request,
        result(&request, &[0], "photo\u{202e}g".len()),
    );
    let offset = p.panes[0].parent_offset();
    let rows = crate::Rows::new(std::rc::Rc::new(RefCell::new(p)), PaneId::Left);
    let row = rows.row_data(offset).unwrap();
    assert_eq!(row.name, "photo\\u202Egpj.exe");
    assert_eq!(
        row.prefix_end as usize,
        "photo\\u202Eg".len(),
        "the highlight still ends after the matched g"
    );
    assert_eq!(rows.row_data(offset + 1).unwrap().name, "plain.txt");
    assert_eq!(
        source[0].name.as_os_str(),
        std::ffi::OsStr::new("photo\u{202e}gpj.exe"),
        "the listing keeps the raw name"
    );
}

fn grouped() -> NumberLocale {
    NumberLocale {
        group_separator: ",".into(),
        grouping: vec![3],
        repeat_last_group: true,
        ..NumberLocale::default()
    }
}

/// A listing whose entries the backend all left out as hidden.
fn only_hidden(p: &mut Presenter, hidden: usize) {
    let navigation = begin(p, PaneId::Left, test_root().to_str().unwrap());
    p.apply(Event::ListingFinished {
        pane: PaneId::Left,
        navigation,
        entries: Vec::new().into(),
        index: Arc::new(DirectoryIndex {
            hidden,
            ..DirectoryIndex::from_entries(&[])
        }),
    });
}

#[test]
fn a_panel_without_shown_entries_says_whether_it_is_empty_hidden_or_filtered() {
    let locale = grouped();
    let mut p = Presenter::new(test_root(), test_root());
    snapshot(&mut p, &[]);
    assert_eq!(p.panes[0].empty_message(&locale), "This folder is empty");
    snapshot(&mut p, &["alpha.txt"]);
    assert_eq!(p.panes[0].empty_message(&locale), "", "entries are shown");
    // Hidden entries are counted, and an empty folder is never claimed.
    only_hidden(&mut p, 1);
    assert_eq!(
        p.panes[0].empty_message(&locale),
        "The only item here is hidden"
    );
    only_hidden(&mut p, 1_250);
    assert_eq!(
        p.panes[0].empty_message(&locale),
        "All 1,250 items here are hidden"
    );
    // The panel filter leaving every listed entry out names the filter.
    let source = snapshot(&mut p, &["alpha.txt", "beta.txt", "gamma.txt"]);
    p.panes[0].search.panel_filter.enabled = true;
    p.panes[0].search.result = Some(Arc::new(SearchResult {
        source: source.clone(),
        filtered: Arc::from([]),
        filtered_index: Arc::new(DirectoryIndex::default()),
        matches: Arc::from([]),
        index: Arc::new(DirectoryIndex::default()),
    }));
    assert_eq!(p.panes[0].display_len(), 0);
    assert_eq!(
        p.panes[0].empty_message(&locale),
        "None of the 3 items here match the filter"
    );
    // While the filter's projection is pending, nothing is claimed yet.
    p.panes[0].search.pending = true;
    assert_eq!(p.panes[0].empty_message(&locale), "");
}

#[test]
fn a_quick_filter_without_matches_says_so_and_searching_until_it_knows() {
    let locale = grouped();
    let mut p = Presenter::new(test_root(), test_root());
    snapshot(&mut p, &["alpha.txt", "beta.txt"]);
    p.preferences.values.quick_search_filter = true;
    p.search_filter_changed();
    let request = query(&mut p, "zq");
    assert_eq!(p.panes[0].empty_message(&locale), "Searching…");
    accept(&mut p, &request, result(&request, &[], 0));
    assert_eq!(p.panes[0].display_len(), 0);
    assert_eq!(p.panes[0].empty_message(&locale), "No matching names");
    // Without the filter a search only moves the cursor: the entries stay shown.
    p.preferences.values.quick_search_filter = false;
    p.search_filter_changed();
    assert_eq!(p.panes[0].empty_message(&locale), "");
}

/// The request a flush sends for the pane's current query and panel filter.
fn flushed_search(p: &mut Presenter) -> SearchRequest {
    let sent = RefCell::new(Vec::new());
    p.flush_search(&|command| {
        sent.borrow_mut().push(command);
        true
    });
    sent.into_inner()
        .into_iter()
        .find_map(|command| match command {
            Command::Search(request) => Some(request),
            _ => None,
        })
        .expect("the filtered view is computed on the backend")
}

#[test]
fn cursor_keys_wait_for_a_filtered_view_that_a_re_read_recomputes() {
    let mut p = Presenter::new(test_root(), test_root());
    let source = snapshot(&mut p, &["a", "b", "c", "d", "e"]);
    p.preferences.values.panel_filters[0] = PanelFilter {
        enabled: true,
        expression: "*".into(),
        ..Default::default()
    };
    p.search_filter_changed();
    let request = flushed_search(&mut p);
    accept(&mut p, &request, result(&request, &[], 0));
    p.focus_display_row(PaneId::Left, 2);
    assert_eq!(p.panes[0].cursor, Some(source[2].id));
    // A watch hint re-reads the filtered folder; its filter is computed again after.
    assert!(p.refresh_if_changed(PaneId::Left, request.navigation, &|_| true));
    assert!(p.panes[0].search_view_waiting());
    for key in [3, 2, 4, 5] {
        move_cursor(&mut p, PaneId::Left, key);
        assert_eq!(
            p.panes[0].cursor,
            Some(source[2].id),
            "key {key} must not move the cursor from the first row while it is not shown"
        );
    }
    p.apply(Event::ListingFinished {
        pane: PaneId::Left,
        navigation: NavigationId(p.panes[0].generation),
        entries: source.clone(),
        index: Arc::new(DirectoryIndex::from_entries(&source)),
    });
    let refreshed = flushed_search(&mut p);
    accept(&mut p, &refreshed, result(&refreshed, &[], 0));
    move_cursor(&mut p, PaneId::Left, 3);
    assert_eq!(p.panes[0].cursor, Some(source[3].id));
}
