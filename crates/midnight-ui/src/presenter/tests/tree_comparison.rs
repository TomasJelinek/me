use super::*;

#[test]
fn directory_comparison_remains_available_after_inline_tree_adoption() {
    let (mut p, root) = super::tree::fixture();
    let publication = super::tree::publication(root, 1, true, false);
    p.apply_with_sender(
        Event::Tree(Box::new(TreeEvent::Published(publication))),
        &|_| true,
    );
    p.open_comparison();
    assert!(
        p.comparison.open,
        "expanding a native branch must not disable directory comparison"
    );
}

fn loaded_comparison() -> Presenter {
    let (mut p, root) = super::tree::fixture();
    let publication = super::tree::publication(root, 1, true, false);
    p.apply_with_sender(
        Event::Tree(Box::new(TreeEvent::Published(publication))),
        &|_| true,
    );
    let right = test_root().join("comparison-right");
    let navigation = begin(&mut p, PaneId::Right, right.to_str().unwrap());
    finish(
        &mut p,
        PaneId::Right,
        navigation,
        vec![Entry::new(
            EntryId(2),
            right.join("only-right.txt"),
            EntryKind::File,
        )],
    );
    p
}

fn start_tree_comparison() -> (Presenter, Arc<CompareRequest>) {
    let mut p = loaded_comparison();
    let commands = RefCell::new(Vec::new());
    p.open_comparison();
    p.submit_comparison(CompareDirectoriesPreferences::default(), &|command| {
        commands.borrow_mut().push(command);
        true
    });
    let request = commands
        .into_inner()
        .into_iter()
        .find_map(|command| {
            if let Command::CompareDirectories(request) = command {
                Some(Arc::new(request))
            } else {
                None
            }
        })
        .expect("comparison worker request");
    assert!(request.sides[0].tree.is_some());
    assert!(request.sides[1].tree.is_none());
    (p, request)
}

fn compared(request: Arc<CompareRequest>) -> Event {
    let left =
        Arc::new(SelectionSnapshot::from_bits(request.sides[0].view.clone(), vec![1]).unwrap());
    let right =
        Arc::new(SelectionSnapshot::from_bits(request.sides[1].view.clone(), vec![1]).unwrap());
    let tree = Arc::new(
        TreeSelectionSnapshot::from_bits(request.sides[0].tree.clone().unwrap(), vec![1]).unwrap(),
    );
    Event::DirectoriesCompared {
        id: request.id,
        result: Ok(Arc::new(CompareResult {
            request,
            selections: [left, right],
            tree_replacements: [
                Some(Arc::new(
                    TreeSelectionReplacement::from_snapshot(&tree).unwrap(),
                )),
                None,
            ],
            marks: None,
            unknown: 0,
            ambiguous: 0,
            differing_folders: 0,
            compared_folders: 0,
            content_differences: 0,
            content_files: 0,
            content_bytes: 0,
            walked_folders: 0,
            walked_files: 0,
            dst_shifts: 0,
            skipped: 0,
            errors: 0,
            limited: false,
            diagnostics: Vec::new(),
        })),
    }
}

/// The tree's selection request that `send` received.
fn tree_selection(commands: Vec<Command>) -> TreeSelectionRequest {
    commands
        .into_iter()
        .find_map(|command| match command {
            Command::Tree(command) => match *command {
                TreeCommand::Select(request) => Some(request),
                _ => None,
            },
            _ => None,
        })
        .expect("typed tree selection request")
}

#[test]
fn a_tree_comparison_selects_nothing_until_select_differences() {
    let (mut p, request) = start_tree_comparison();
    p.apply(compared(request));
    let view = p.panes[0].tree_view().cloned().unwrap();
    assert!(p.panes[0].tree.preview.is_empty(), "nothing is selected");
    assert!(p.panes[1].selected.is_empty());
    assert!(!p.comparison.busy, "the comparison is over");
    assert!(p.comparison_note(PaneId::Left).is_some());
    assert!(p.comparison_note(PaneId::Right).is_some());
    let commands = RefCell::new(Vec::new());
    assert!(p.select_comparison_differences(PaneId::Left, &|command| {
        commands.borrow_mut().push(command);
        true
    }));
    // Shown at once, acknowledged by the tree's worker.
    assert_eq!(
        p.panes[0].tree_selection_visible(&view.rows[0].entry),
        Some(true)
    );
    assert_eq!(
        p.panes[0].tree_selection_visible(&view.rows[1].entry),
        Some(false)
    );
    assert!(p.panes[1].selected.is_empty(), "only below the left panel");
    let selection = tree_selection(commands.into_inner());
    let TreeSelectionAction::Replace(replacement) = &selection.action else {
        panic!("a replacement");
    };
    assert!(
        replacement.matches_origin(&view),
        "the compared rows as they are"
    );
    p.apply_with_sender(
        Event::Tree(Box::new(TreeEvent::SelectionChanged {
            view: view.clone(),
            revision: selection.revision,
            selection: Arc::new(TreeSelectionSnapshot::from_bits(view, vec![1]).unwrap()),
        })),
        &|_| true,
    );
    assert!(p.comparison.error.is_empty());
    assert!(p.comparison_note(PaneId::Left).is_some(), "the line stays");
}

#[test]
fn select_differences_follows_a_tree_expanded_since_the_comparison() {
    let (mut p, request) = start_tree_comparison();
    let compared_view = request.sides[0].tree.clone().unwrap();
    p.apply(compared(request));
    // The tree publishes anew (a folder expanded): the same rows, another projection.
    p.apply_with_sender(
        Event::Tree(Box::new(TreeEvent::Published(super::tree::publication(
            compared_view.root.clone(),
            compared_view.stamp.revision.0 + 1,
            true,
            false,
        )))),
        &|_| true,
    );
    let view = p.panes[0].tree_view().cloned().unwrap();
    assert!(!Arc::ptr_eq(&view, &compared_view));
    assert!(p.comparison_note(PaneId::Left).is_some());
    let commands = RefCell::new(Vec::new());
    assert!(p.select_comparison_differences(PaneId::Left, &|command| {
        commands.borrow_mut().push(command);
        true
    }));
    let selection = tree_selection(commands.into_inner());
    let TreeSelectionAction::Replace(replacement) = &selection.action else {
        panic!("a replacement");
    };
    assert!(
        replacement.matches_origin(&view),
        "built on the rows shown now"
    );
    assert_eq!(
        p.panes[0].tree_selection_visible(&view.rows[0].entry),
        Some(true)
    );
}

#[test]
fn changed_tree_discards_the_comparison_and_selects_nothing() {
    for change in 0..2 {
        let (mut p, request) = start_tree_comparison();
        if change == 0 {
            p.panes[0].tree.publication = None;
        } else {
            p.panes[1].generation += 1;
            p.panes[1].successful_generation = None;
        }
        p.apply(compared(request));
        assert!(p.panes[0].tree.preview.is_empty());
        assert!(p.panes[1].selected.is_empty());
        // The dialog closed on Compare, so the discarded result is a notice.
        assert!(
            p.desktop
                .notice
                .as_ref()
                .is_some_and(|(title, _)| title == "Directory comparison cancelled")
        );
    }
}

#[test]
fn a_tree_selection_edit_during_the_comparison_keeps_its_result() {
    let (mut p, request) = start_tree_comparison();
    // The comparison never selects, so the user's selection may change meanwhile.
    p.panes[0].tree.revision.0 += 1;
    p.apply(compared(request));
    assert!(p.comparison.error.is_empty() && p.desktop.notice.is_none());
    assert!(p.comparison_note(PaneId::Left).is_some());
    assert!(!p.comparison.busy, "the comparison is over");
}

#[test]
fn deselect_all_clears_marked_root_and_nested_folders_immediately() {
    let (mut p, root) = super::tree::fixture();
    let mut publication = super::tree::publication(root, 1, true, true);
    publication.selection =
        Arc::new(TreeSelectionSnapshot::from_bits(publication.view.clone(), vec![3]).unwrap());
    p.apply_with_sender(
        Event::Tree(Box::new(TreeEvent::Published(publication))),
        &|_| true,
    );
    let view = p.panes[0].tree_view().cloned().unwrap();
    assert!(
        p.bulk_selection(PaneId::Left, SelectionOperation::Clear, &|command| {
            let Command::Tree(command) = command else {
                panic!("expected a typed tree command");
            };
            assert!(matches!(
                *command,
                TreeCommand::Select(TreeSelectionRequest {
                    action: TreeSelectionAction::Bulk(SelectionOperation::Clear),
                    ..
                })
            ));
            true
        })
    );
    for row in view.rows.iter() {
        assert_eq!(p.panes[0].tree_selection_visible(&row.entry), Some(false));
    }
}

#[test]
fn waiting_comparison_dispatches_on_the_last_tree_selection_receipt() {
    let mut p = loaded_comparison();
    assert!(p.bulk_selection(PaneId::Left, SelectionOperation::All, &|_| true));
    let view = p.panes[0].tree_view().cloned().unwrap();
    let revision = p.panes[0].tree.revision;
    p.submit_comparison(CompareDirectoriesPreferences::default(), &|command| {
        assert!(!matches!(command, Command::CompareDirectories(_)));
        true
    });
    assert!(p.comparison.busy);
    let sent = RefCell::new(Vec::new());
    p.apply_with_sender(
        Event::Tree(Box::new(TreeEvent::SelectionChanged {
            selection: Arc::new(TreeSelectionSnapshot::from_bits(view.clone(), vec![1]).unwrap()),
            view: view.clone(),
            revision,
        })),
        &|command| {
            sent.borrow_mut().push(command);
            true
        },
    );
    let commands = sent.borrow();
    let comparisons = commands
        .iter()
        .filter_map(|command| match command {
            Command::CompareDirectories(request) => Some(request),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        comparisons.len(),
        1,
        "the final tree receipt must unblock comparison"
    );
    // It compares the tree whose selection the receipt settled.
    assert!(
        comparisons[0].sides[0]
            .tree
            .as_ref()
            .is_some_and(|tree| Arc::ptr_eq(tree, &view))
    );
}

fn reprojected(request: TreeReprojectRequest) -> Event {
    Event::Tree(Box::new(TreeEvent::Reprojected {
        previous: request.view.stamp,
        request: request.request,
        options: request.options,
        publication: super::tree::publication(
            request.view.root.clone(),
            request.view.stamp.revision.0 + 1,
            true,
            false,
        ),
    }))
}

#[test]
fn waiting_comparison_dispatches_when_tree_search_clear_is_acknowledged() {
    let mut p = loaded_comparison();
    let sent = RefCell::new(Vec::new());
    let send = |command| {
        sent.borrow_mut().push(command);
        true
    };
    p.change_search_query(PaneId::Left, "folder", &send);
    let request = sent
        .borrow_mut()
        .drain(..)
        .find_map(|command| match command {
            Command::Tree(command) => match *command {
                TreeCommand::Reproject(request) => Some(request),
                _ => None,
            },
            _ => None,
        })
        .expect("tree search request");
    p.apply_with_sender(reprojected(request), &|_| true);
    p.submit_comparison(CompareDirectoriesPreferences::default(), &send);
    let commands = sent.replace(Vec::new());
    assert!(
        !commands
            .iter()
            .any(|command| matches!(command, Command::CompareDirectories(_)))
    );
    let clear = commands
        .into_iter()
        .find_map(|command| match command {
            Command::Tree(command) => match *command {
                TreeCommand::Reproject(request) => Some(request),
                _ => None,
            },
            _ => None,
        })
        .expect("comparison clears tree search first");
    assert!(clear.options.search.query.is_empty());
    p.apply_with_sender(reprojected(clear), &send);
    assert_eq!(
        sent.borrow()
            .iter()
            .filter(|command| matches!(command, Command::CompareDirectories(_)))
            .count(),
        1
    );
}

#[test]
fn new_tree_publication_cancels_an_inflight_comparison_without_unrelated_events() {
    let (mut p, request) = start_tree_comparison();
    let view = request.sides[0].tree.as_ref().unwrap();
    let sent = RefCell::new(Vec::new());
    p.apply_with_sender(
        Event::Tree(Box::new(TreeEvent::Published(super::tree::publication(
            view.root.clone(),
            view.stamp.revision.0 + 1,
            true,
            false,
        )))),
        &|command| {
            sent.borrow_mut().push(command);
            true
        },
    );
    assert!(!p.comparison.busy);
    assert!(
        p.desktop
            .notice
            .as_ref()
            .is_some_and(|(_, body)| body.contains("cancelled"))
    );
    assert!(
        sent.borrow()
            .iter()
            .any(|command| matches!(command, Command::CancelComparison(id) if *id == request.id))
    );
}
