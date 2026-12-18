//! Feed to panel and Go to file of archive members, without a window.
use super::*;
use crate::presenter::find::FindForm;
use std::cell::RefCell;

fn entry(path: PathBuf, kind: EntryKind, size: Option<u64>) -> FindEntry {
    FindEntry {
        path,
        kind,
        metadata: EntryMetadata {
            size,
            ..EntryMetadata::default()
        },
        identity: TransferIdentity {
            device: 1,
            object: [3; 16],
        },
        revision: FindRevision([0; 6]),
    }
}

fn result(id: u64, entry: FindEntry, archive: Option<Arc<FindArchiveMember>>) -> Arc<FindResult> {
    Arc::new(FindResult {
        id: FindResultId(id),
        entry,
        duplicate_group: None,
        duplicate_group_size: 0,
        archive,
    })
}

/// A finished Find of the left panel with two files, a folder and an archive member.
fn searched() -> (Presenter, FindSessionId, PathBuf) {
    let root = std::env::temp_dir().join("feed-root");
    let mut p = Presenter::new(root.clone(), std::env::temp_dir().join("feed-target"));
    let id = p.create_find(PaneId::Left).unwrap();
    assert!(p.start_find(id, FindForm::default(), &|_| true));
    let member = Arc::new(FindArchiveMember {
        folder: ArchiveAddress {
            nested: Vec::new(),
            provider: "zip".into(),
            format: Some(ArchiveFormat::Zip),
            container: root.join("bundle.zip"),
            source_version: vec![1],
            components: vec![b"docs".to_vec()],
        },
        name: b"notes.md".to_vec(),
        container: entry(root.join("bundle.zip"), EntryKind::File, Some(9)),
    });
    let batch: Arc<[Arc<FindResult>]> = vec![
        result(
            1,
            entry(root.join("a").join("one.txt"), EntryKind::File, Some(10)),
            None,
        ),
        result(2, entry(root.join("b"), EntryKind::Directory, None), None),
        result(
            3,
            entry(root.join("b").join("two.log"), EntryKind::File, Some(20)),
            None,
        ),
        result(
            4,
            entry(
                root.join("bundle.zip").join("docs").join("notes.md"),
                EntryKind::File,
                Some(5),
            ),
            Some(member),
        ),
    ]
    .into();
    finish(&mut p, id, batch);
    (p, id, root)
}

#[test]
fn find_delete_refuses_mixed_archive_selection_and_handles_folders_and_cancellation() {
    let (mut p, id, root) = searched();
    let action = p
        .find_action_key(&ShortcutChord::parse("Delete").unwrap())
        .unwrap();
    p.find_select(id, FindSelect::All);
    assert!(p.finds.sessions[&id].selection_has_archive);
    assert!(!p.find_file_action(id, "1:1", action, &|_| panic!("mixed archive selection")));
    assert!(p.finds.sessions[&id].error.contains("Archive"));
    p.find_select(id, FindSelect::Clear);
    assert!(!p.finds.sessions[&id].selection_has_archive);
    assert!(!p.find_file_action(id, "2:2", action, &|_| panic!("stale generation")));
    assert!(!p.find_file_action(id, "1:2", action, &|_| false));
    for state in [OperationState::Cancelled, OperationState::Completed] {
        assert!(p.find_file_action(id, "1:2", action, &|command| {
            assert!(matches!(command, Command::PrepareCapturedDelete(_)));
            true
        }));
        let (job, paths) = p.finds.sessions[&id].deleting.as_ref().unwrap();
        assert_eq!(paths, &[root.join("b")]);
        let mut progress = p
            .operations
            .progress
            .iter()
            .find(|p| p.id == *job)
            .unwrap()
            .clone();
        Arc::make_mut(&mut progress).state = state;
        p.apply_with_sender(
            Event::Operation(OperationEvent::Progress(progress)),
            &|_| true,
        );
        if state == OperationState::Cancelled {
            assert_eq!(p.finds.sessions[&id].visible_count(), 4);
        }
    }
    assert_eq!(
        p.finds.sessions[&id].visible_ids().collect::<Vec<_>>(),
        [FindResultId(1), FindResultId(4)]
    );
}

/// The Find `id` reports `results` and completes.
fn finish(p: &mut Presenter, id: FindSessionId, results: Arc<[Arc<FindResult>]>) {
    for update in [
        FindUpdate::Batch(results),
        FindUpdate::Finished(FindSummary {
            completion: FindCompletion::Completed,
            progress: FindProgress::default(),
            reached_budgets: vec![],
            diagnostics: vec![],
        }),
    ] {
        p.apply(Event::Find(Box::new(FindEvent {
            session: id,
            generation: FindGeneration(1),
            update,
        })));
    }
}

/// The rows of `fed_with_folders`, in their order, with the files' sizes.
const ROWS: [(&str, Option<u64>); 5] = [
    ("sub", None),
    ("a.txt", Some(1)),
    ("other", None),
    ("b.txt", Some(2)),
    ("c.txt", Some(4)),
];

/// The left panel shows two folders and three files (`ROWS`), `marks` marked.
fn fed_with_folders(marks: &[&str]) -> Presenter {
    let root = std::env::temp_dir().join("feed-bulk");
    let mut p = Presenter::new(root.clone(), std::env::temp_dir().join("feed-target"));
    let id = p.create_find(PaneId::Left).unwrap();
    assert!(p.start_find(id, FindForm::default(), &|_| true));
    let results = ROWS
        .iter()
        .zip(1..)
        .map(|((name, size), number)| {
            let kind = if size.is_some() {
                EntryKind::File
            } else {
                EntryKind::Directory
            };
            result(number, entry(root.join(name), kind, *size), None)
        })
        .collect();
    finish(&mut p, id, results);
    p.feed_find_results(id).unwrap();
    for name in marks {
        let row = ROWS.iter().position(|(row, _)| row == name).unwrap();
        p.feed_click(PaneId::Left, row, true, false);
    }
    p
}

/// The names the list marks, in row order.
fn marked(p: &Presenter) -> Vec<&'static str> {
    let feed = p.feed(PaneId::Left).unwrap();
    ROWS.iter()
        .zip(feed.selected.iter())
        .filter_map(|((name, _), selected)| selected.then_some(*name))
        .collect()
}

#[test]
fn toolbar_availability_uses_the_feed_when_the_hidden_folder_has_no_target() {
    let mut p = fed_with_folders(&[]);
    p.panes[0].entries = Arc::from([]);
    p.panes[0].cursor = None;
    p.panes[0].parent_cursor = true;
    p.panes[0].selection_pending_bulk = true;
    assert!(p.can_target_cursor(PaneId::Left));
    assert!(p.can_target_selection(PaneId::Left));
    p.feed_close(PaneId::Left);
    assert!(!p.can_target_cursor(PaneId::Left));
    assert!(!p.can_target_selection(PaneId::Left));
}

/// A sender that keeps every command.
fn record(commands: &RefCell<Vec<Command>>, command: Command) -> bool {
    commands.borrow_mut().push(command);
    true
}

/// `searched()` with the left panel's own folder listed, the cursor on one of
/// its rows, and an enabled custom command: without a list of results over
/// that folder, each folder action has something to act on.
fn listed() -> (Presenter, FindSessionId, PathBuf) {
    let (mut p, id, root) = searched();
    let sent = RefCell::new(Vec::new());
    assert!(p.navigate(PaneId::Left, root.clone(), None, &|command| {
        record(&sent, command)
    }));
    let navigation = sent
        .into_inner()
        .into_iter()
        .find_map(|command| match command {
            Command::Navigate { navigation, .. } | Command::Refresh { navigation, .. } => {
                Some(navigation)
            }
            _ => None,
        })
        .expect("the folder is read");
    let entries: Arc<[Entry]> = [
        Entry::new(EntryId(1), root.join("hidden.txt"), EntryKind::File),
        Entry::new(EntryId(2), root.join("hidden"), EntryKind::Directory),
    ]
    .into();
    p.apply(Event::ListingFinished {
        pane: PaneId::Left,
        navigation,
        index: Arc::new(DirectoryIndex::from_entries(&entries)),
        entries,
    });
    let first = p.panes[0].parent_offset();
    p.focus_display_row(PaneId::Left, first);
    p.preferences.loaded = true;
    p.preferences.values.user_commands = Arc::new(vec![UserCommand {
        output: Default::default(),
        id: UserCommandId::new("test-command").unwrap(),
        name: "Test command".into(),
        enabled: true,
        toolbar_label: None,
        icon: None,
        working_directory: "${active.path}".into(),
        launch: UserCommandLaunch::Single,
        invocation: UserCommandInvocation::Program {
            executable: root.join("fixture-tool"),
            arguments: vec![],
        },
    }]);
    (p, id, root)
}

/// Runs `act` and checks it sent nothing and explained that `action` is not
/// available in search results.
fn refused(
    p: &mut Presenter,
    action: &str,
    act: impl FnOnce(&mut Presenter, &dyn Fn(Command) -> bool),
) {
    p.desktop.notice = None;
    let commands = RefCell::new(Vec::new());
    act(p, &|command| record(&commands, command));
    assert!(
        commands.borrow().is_empty(),
        "{action} sent commands for the folder under the list"
    );
    let (title, body) = p
        .desktop
        .notice
        .clone()
        .unwrap_or_else(|| panic!("{action} says why it is not available"));
    assert_eq!(title, REFUSED);
    assert_eq!(body, refusal(action));
}

#[test]
fn folder_actions_never_reach_the_folder_under_the_results() {
    // Without the list, the toolbar's New file and a custom command act on the folder.
    let (mut p, _, _) = listed();
    let commands = RefCell::new(Vec::new());
    let send = |command| record(&commands, command);
    p.start_operation(PaneId::Left, MutationKind::CreateFile, &send);
    p.request_user_command(PaneId::Left, "test-command", false, &send);
    assert!(
        commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::PrepareOperation(_)))
    );
    assert!(
        commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::ExecuteUserCommand(_)))
    );
    assert!(p.focused_name(PaneId::Left).is_some());

    // Location-only actions remain unavailable: the virtual list has no
    // destination folder, and must not fall through to the folder behind it.
    let (mut p, id, root) = listed();
    p.feed_find_results(id).unwrap();
    let left = PaneId::Left;
    refused(&mut p, "New file", |p, send| {
        p.start_operation(left, MutationKind::CreateFile, send);
    });
    refused(&mut p, "Create folder", |p, send| {
        p.start_operation(left, MutationKind::CreateDirectory, send);
    });
    refused(&mut p, "Compare directories", |p, _| p.open_comparison());
    assert!(!p.comparison.open);
    refused(&mut p, "Paste", |p, send| p.paste_files(left, send));
    assert_eq!(
        p.focused_name(left),
        None,
        "the generic folder-name accessor never falls through to the hidden folder"
    );

    // Rename is now supported, but prepares exactly the focused fed file.
    let commands = RefCell::new(Vec::new());
    p.start_operation(left, MutationKind::Rename, &|command| {
        record(&commands, command)
    });
    let commands = commands.into_inner();
    assert!(
        !commands
            .iter()
            .any(|command| matches!(command, Command::PrepareOperation(_))),
        "Rename must not use ordinary hidden-folder preparation"
    );
    let request = commands
        .into_iter()
        .find_map(|command| match command {
            Command::PrepareCapturedRename(request) => Some(request),
            _ => None,
        })
        .expect("Rename captures the fed focus");
    assert_eq!(request.source_directory, root.join("a"));
    struct Probe(std::sync::Mutex<Vec<PathBuf>>);
    impl MutationService for Probe {
        fn prepare(
            &self,
            path: &std::path::Path,
            _: &Cancellation,
        ) -> Result<Arc<dyn PreparedMutation>, FsError> {
            self.0.lock().unwrap().push(path.to_owned());
            Err(FsError::from_io(
                "probe captured target",
                path,
                std::io::ErrorKind::Unsupported.into(),
            ))
        }
    }
    let probe = Probe(std::sync::Mutex::new(Vec::new()));
    assert!(
        request
            .source
            .prepare(&probe, &Cancellation::default())
            .is_err()
    );
    assert_eq!(*probe.0.lock().unwrap(), [root.join("a").join("one.txt")]);
    assert_eq!(
        p.panes[0].entries[0].path,
        root.join("hidden.txt"),
        "the hidden folder's listing stays unchanged"
    );
}

fn mask_target_changed_notice(p: &Presenter) {
    let (title, body) = p
        .desktop
        .notice
        .as_ref()
        .expect("stale mask explains its captured target changed");
    assert_eq!(title, "Select by mask");
    assert!(
        body.contains("changed") && body.contains("current rows"),
        "{body}"
    );
}

#[test]
fn a_mask_dialog_opened_before_the_results_were_fed_leaves_the_folder_alone() {
    let (mut p, id, _) = listed();
    p.open_mask_selection(PaneId::Left, true);
    // The Find window is a window of its own: it can feed the panel meanwhile.
    p.feed_find_results(id).unwrap();
    let commands = RefCell::new(Vec::new());
    p.submit_mask_selection(FilterMode::Masks, "*.txt", false, false, &|command| {
        record(&commands, command)
    });
    assert!(
        commands.borrow().is_empty(),
        "a stale dialog targets neither the hidden folder nor the new feed"
    );
    mask_target_changed_notice(&p);
    assert_eq!(p.panes[0].selected_count(), 0);
    assert_eq!(p.feed(PaneId::Left).unwrap().selected_count, 0);
    assert!(!p.mask_dialog.open, "the dialog closes");
    assert_eq!(
        p.preferences.values.mask_selection,
        MaskSelectionPreferences::default(),
        "and remembers nothing"
    );
}

#[test]
fn results_fed_while_the_mask_is_checked_leave_the_folder_alone() {
    let (mut p, id, _) = listed();
    p.open_mask_selection(PaneId::Left, true);
    let commands = RefCell::new(Vec::new());
    p.submit_mask_selection(FilterMode::Masks, "*.txt", false, false, &|command| {
        record(&commands, command)
    });
    let request = commands
        .into_inner()
        .into_iter()
        .find_map(|command| match command {
            Command::ValidateSelectionMask(request) => Some(request),
            _ => None,
        })
        .expect("OK has the backend check the mask");
    assert!(p.mask_dialog.open, "the dialog waits for the check");
    // The Find window feeds the panel before the backend answers.
    p.feed_find_results(id).unwrap();
    p.desktop.notice = None;
    let commands = RefCell::new(Vec::new());
    p.apply_with_sender(
        Event::SelectionMaskValidated {
            request,
            result: Ok(()),
        },
        &|command| record(&commands, command),
    );
    let commands = commands.into_inner();
    assert!(
        !commands.iter().any(|command| matches!(
            command,
            Command::Selection(SelectionRequest {
                action: SelectionAction::Mask(..),
                ..
            }) | Command::SavePreferences { .. }
                | Command::ProjectFindFeed(_)
        )),
        "the folder under the list is not selected: {commands:?}"
    );
    mask_target_changed_notice(&p);
    assert_eq!(p.panes[0].selected_count(), 0);
    assert_eq!(p.feed(PaneId::Left).unwrap().selected_count, 0);
    assert!(!p.mask_dialog.open, "the dialog closes");
    assert_eq!(
        p.preferences.values.mask_selection,
        MaskSelectionPreferences::default(),
        "and remembers nothing"
    );
}

#[test]
fn properties_delete_and_the_full_path_under_the_results_use_the_results() {
    let (mut p, id, root) = listed();
    p.feed_find_results(id).unwrap();
    let result = root.join("a").join("one.txt");
    assert_eq!(p.focused_full_path(PaneId::Left), Some(result.clone()));
    // The toolbar's and F9 menu's Properties: the focused result.
    let commands = RefCell::new(Vec::new());
    p.properties(PaneId::Left, &|command| record(&commands, command));
    let Some(Command::ShowSelectionProperties {
        selection,
        fallback,
        ..
    }) = commands.borrow_mut().pop()
    else {
        panic!("Properties of the focused result");
    };
    assert!(selection.is_empty());
    assert_eq!(fallback, Some(result.clone()));
    // The shared clipboard and Copy/Move entry points take the result too.
    p.copy_files(PaneId::Left, &|command| record(&commands, command));
    let Some(Command::CopyFiles { files, .. }) = commands.borrow_mut().pop() else {
        panic!("the focused result is copied");
    };
    assert_eq!(files.fallback, Some(result.clone()));
    p.request_move_dialog(PaneId::Left, &|command| record(&commands, command));
    let draft = p.copies.draft.take().expect("the Copy/Move dialog opens");
    assert_eq!(draft.source, "Search results");
    assert_eq!(draft.intent, TransferIntent::Move);
    // A delete through the shared entry point deletes the result, as F8 does.
    p.start_operation(
        PaneId::Left,
        MutationKind::Delete(DeleteMode::Trash),
        &|command| record(&commands, command),
    );
    let prepared = commands
        .into_inner()
        .into_iter()
        .find_map(|command| match command {
            Command::PrepareCapturedDelete(request) => Some(request),
            _ => None,
        })
        .expect("the results' captured delete");
    assert_eq!(prepared.sources.root_count(), 1);
    let feed = p.feed(PaneId::Left).unwrap();
    assert_eq!(
        feed.deleting,
        Some((prepared.id, vec![result])),
        "the focused result, not the folder's focused row"
    );
}

#[test]
fn nothing_is_dropped_into_the_folder_under_the_results() {
    let rect = DropRect {
        x: 0,
        y: 0,
        width: 100,
        height: 100,
    };
    let published = |p: &Presenter| -> Vec<PaneId> {
        let snapshot = p.drag_drop.targets.lock().unwrap();
        snapshot.targets.iter().map(|target| target.pane).collect()
    };
    let (mut p, id, _) = listed();
    p.attach_drag_host(NativeDragWindow::Windows { hwnd: 1 }, &|_| true);
    p.publish_drag_targets([Some(rect), None]);
    assert_eq!(
        published(&p),
        [PaneId::Left],
        "the listed folder takes drops"
    );
    assert!(p.preview_internal_drag_target(PaneId::Left, None).is_some());

    p.feed_find_results(id).unwrap();
    p.publish_drag_targets([Some(rect), None]);
    assert!(published(&p).is_empty(), "no target under the results");
    assert!(p.preview_internal_drag_target(PaneId::Left, None).is_none());
    // A drop admitted against a target published before the list opened.
    let commands = RefCell::new(Vec::new());
    p.apply_with_sender(
        Event::DragDrop(DragDropEvent::DropAccepted {
            confirm_move: false,
            drag: None,
            intent: TransferIntent::Copy,
            verification: None,
            token: DropToken(3),
            pane: PaneId::Left,
            item_count: 1,
            destination: Arc::new(p.panes[0].path.clone()),
        }),
        &|command| record(&commands, command),
    );
    assert!(p.copies.progress.is_empty(), "nothing is copied there");
    assert!(
        commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::RejectDrop(DropToken(3))))
    );
}

#[test]
fn feeding_shows_native_results_in_the_find_panel_and_leaving_restores_the_folder() {
    let (mut p, id, root) = searched();
    p.active = PaneId::Right;
    assert_eq!(p.feed_find_results(id), Some(PaneId::Left));
    assert_eq!(p.active, PaneId::Left, "the fed panel becomes active");
    let feed = p.feed(PaneId::Left).expect("the results are shown");
    let paths: Vec<_> = feed
        .entries
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    assert_eq!(
        paths,
        [
            root.join("a").join("one.txt"),
            root.join("b"),
            root.join("b").join("two.log")
        ]
    );
    assert_eq!(feed.omitted, 1, "the archive member is not a native target");
    assert!(feed.title(&p).starts_with("Search results (3)"));
    assert!(p.feed(PaneId::Right).is_none());
    p.feed_action(PaneId::Left, FeedAction::Leave, &|_| true);
    assert!(p.feed(PaneId::Left).is_none());
    assert_eq!(
        p.panes[0].path, root,
        "the folder under the list is unchanged"
    );
}

#[test]
fn a_running_search_is_not_fed_and_navigating_the_panel_leaves_the_list() {
    let (mut p, id, _) = searched();
    p.start_find(id, FindForm::default(), &|_| true);
    assert_eq!(p.feed_find_results(id), None);
    assert!(p.finds.sessions[&id].error.contains("Wait for the search"));
    let (mut p, id, _) = searched();
    p.feed_find_results(id).unwrap();
    p.panes[0].path = std::env::temp_dir().join("elsewhere");
    assert!(
        p.feed(PaneId::Left).is_none(),
        "another location hides the list"
    );
    p.flush_feeds();
    assert!(p.finds.feeds[0].is_none(), "and forgets it");
}

#[test]
fn marks_cursor_and_totals_follow_keys_and_clicks() {
    let (mut p, id, _) = searched();
    p.feed_find_results(id).unwrap();
    let left = PaneId::Left;
    let act = |p: &mut Presenter, action| p.feed_action(left, action, &|_| true);
    act(&mut p, FeedAction::Toggle { advance: true });
    let feed = p.feed(left).unwrap();
    assert_eq!(
        (feed.cursor, feed.selected_count, feed.selected_bytes),
        (1, 1, 10)
    );
    act(&mut p, FeedAction::Move(FeedMove::Last));
    act(&mut p, FeedAction::Toggle { advance: false });
    let feed = p.feed(left).unwrap();
    assert_eq!(
        (feed.cursor, feed.selected_count, feed.selected_bytes),
        (2, 2, 30)
    );
    act(&mut p, FeedAction::Move(FeedMove::PreviousSelected));
    assert_eq!(p.feed(left).unwrap().cursor, 0);
    // The rows are a file, a folder and a file.
    act(&mut p, FeedAction::Bulk(SelectionOperation::InvertAll));
    let feed = p.feed(left).unwrap();
    assert_eq!(
        **feed.selected,
        [false, true, false],
        "invert files and folders"
    );
    assert_eq!((feed.selected_count, feed.selected_bytes), (1, 0));
    act(&mut p, FeedAction::Bulk(SelectionOperation::FilesOnly));
    let feed = p.feed(left).unwrap();
    assert_eq!(**feed.selected, [true, false, true], "the files only");
    assert_eq!((feed.selected_count, feed.selected_bytes), (2, 30));
    act(&mut p, FeedAction::Bulk(SelectionOperation::Clear));
    p.feed_click(left, 0, false, false);
    p.feed_click(left, 2, false, true);
    let feed = p.feed(left).unwrap();
    assert_eq!(
        (feed.selected_count, feed.cursor),
        (3, 2),
        "Shift+click marks the range"
    );
    p.feed_click(left, 1, true, false);
    assert_eq!(
        **p.feed(left).unwrap().selected,
        [true, false, true],
        "Ctrl+click toggles"
    );
}

#[test]
fn bulk_keys_mark_folders_and_files_of_the_results_as_in_a_panel() {
    // Each key from a marked folder and a marked file: (key, marks after it,
    // their count and file bytes). Rows: sub/, a.txt 1 B, other/, b.txt 2 B, c.txt 4 B.
    let cases: [(SelectionOperation, &[&str], usize, u64); 6] = [
        // Ctrl+A: every row.
        (
            SelectionOperation::All,
            &["sub", "a.txt", "other", "b.txt", "c.txt"],
            5,
            7,
        ),
        // Ctrl+Shift+A: the files replace the marks; the marked folder is unmarked.
        (
            SelectionOperation::FilesOnly,
            &["a.txt", "b.txt", "c.txt"],
            3,
            7,
        ),
        // Ctrl+D: nothing.
        (SelectionOperation::Clear, &[], 0, 0),
        // Ctrl+Shift+D: the files only; the folder marks stay.
        (SelectionOperation::ClearFilesOnly, &["sub"], 1, 0),
        // Ctrl+Shift+I and keypad *: the files invert; folder marks stay as they are.
        (SelectionOperation::Invert, &["sub", "b.txt", "c.txt"], 3, 6),
        // Ctrl+I: files and folders invert.
        (
            SelectionOperation::InvertAll,
            &["other", "b.txt", "c.txt"],
            3,
            6,
        ),
    ];
    for (operation, expected, count, bytes) in cases {
        let mut p = fed_with_folders(&["sub", "a.txt"]);
        let commands = RefCell::new(Vec::new());
        p.feed_action(PaneId::Left, FeedAction::Bulk(operation), &|command| {
            record(&commands, command)
        });
        assert_eq!(marked(&p), expected, "{operation:?}");
        let feed = p.feed(PaneId::Left).unwrap();
        assert_eq!(
            (feed.selected_count, feed.selected_bytes),
            (count, bytes),
            "{operation:?} totals"
        );
        assert!(
            commands.borrow().is_empty(),
            "{operation:?} reached the folder under the list"
        );
        assert_eq!(p.panes[0].selected_count(), 0, "{operation:?}");
    }
    // A second Ctrl+Shift+I restores the files' marks; folder marks never changed.
    let mut p = fed_with_folders(&["sub", "a.txt"]);
    for _ in 0..2 {
        p.feed_action(
            PaneId::Left,
            FeedAction::Bulk(SelectionOperation::Invert),
            &|_| true,
        );
    }
    assert_eq!(marked(&p), ["sub", "a.txt"]);
}

#[test]
fn keypad_star_inverts_the_results_with_the_folder_choice_of_select_by_mask() {
    // From a marked folder and a marked file, as in a panel: without Include folders
    // keypad * inverts the files only, like Ctrl+Shift+I.
    let mut p = fed_with_folders(&["sub", "a.txt"]);
    assert!(!p.preferences.values.mask_selection.folders);
    p.feed_action(PaneId::Left, FeedAction::MaskInvert, &|_| {
        panic!("keypad * reached the folder under the list")
    });
    assert_eq!(marked(&p), ["sub", "b.txt", "c.txt"]);
    // With Include folders remembered by Select by mask, the folders invert too.
    let mut p = fed_with_folders(&["sub", "a.txt"]);
    p.preferences.values.mask_selection.folders = true;
    p.feed_action(PaneId::Left, FeedAction::MaskInvert, &|_| {
        panic!("keypad * reached the folder under the list")
    });
    assert_eq!(marked(&p), ["other", "b.txt", "c.txt"]);
    let feed = p.feed(PaneId::Left).unwrap();
    assert_eq!((feed.selected_count, feed.selected_bytes), (3, 6));
    assert_eq!(p.panes[0].selected_count(), 0);
}

#[test]
fn the_status_line_counts_one_archive_member_in_the_singular() {
    // Two files, a folder and one archive member, which the list cannot show.
    let (mut p, id, _) = searched();
    p.feed_find_results(id).unwrap();
    let status = crate::find_windows::feed::status(p.feed(PaneId::Left).unwrap(), &p);
    assert!(
        status.contains(" · 1 archive member not shown · "),
        "{status}"
    );
    // More than one keep the plural.
    if let Some(feed) = &mut p.finds.feeds[0] {
        feed.omitted = 2;
    }
    let status = crate::find_windows::feed::status(p.feed(PaneId::Left).unwrap(), &p);
    assert!(
        status.contains(" · 2 archive members not shown · "),
        "{status}"
    );
}

#[test]
fn copy_and_move_open_the_ordinary_dialog_with_the_marked_real_paths() {
    let (mut p, id, root) = searched();
    p.feed_find_results(id).unwrap();
    p.feed_click(PaneId::Left, 0, true, false);
    p.feed_click(PaneId::Left, 2, true, false);
    p.feed_action(
        PaneId::Left,
        FeedAction::Transfer(TransferIntent::Move),
        &|_| true,
    );
    let draft = p.copies.draft.as_ref().expect("the Copy/Move dialog opens");
    assert_eq!(draft.intent, TransferIntent::Move);
    assert_eq!(draft.destination, p.panes[1].path);
    let crate::presenter::copy_dialog::CopyDraftInput::Native(files) = &draft.input else {
        panic!("path-based native input");
    };
    assert_eq!(files.selection.len(), 2);
    assert!(
        files
            .selection
            .contains_path(&root.join("a").join("one.txt"))
    );
    assert!(
        files
            .selection
            .contains_path(&root.join("b").join("two.log"))
    );
    assert!(!files.selection.contains_path(&root.join("b")));
}

#[test]
fn a_feed_pages_by_the_rows_its_hidden_list_reported() {
    let (mut p, id, _) = searched();
    // The list exists while hidden: it reports its page before anything is fed.
    p.feed_page_rows(PaneId::Left, 7);
    p.feed_find_results(id).unwrap();
    assert_eq!(p.feed(PaneId::Left).unwrap().page, 7);
    p.feed_page_rows(PaneId::Left, 0);
    assert_eq!(p.feed(PaneId::Left).unwrap().page, 1, "at least one row");
}

#[test]
fn properties_of_marked_results_stop_their_folder_count_when_replaced() {
    let (mut p, id, root) = searched();
    p.feed_find_results(id).unwrap();
    p.feed_click(PaneId::Left, 1, true, false);
    let commands = RefCell::new(Vec::new());
    let mut cancels = Vec::new();
    for _ in 0..2 {
        p.feed_action(PaneId::Left, FeedAction::Properties, &|command| {
            record(&commands, command)
        });
        let Some(Command::ShowSelectionProperties {
            selection, cancel, ..
        }) = commands.borrow_mut().pop()
        else {
            panic!("Properties of the marked folder");
        };
        assert!(selection.contains_path(&root.join("b")));
        cancels.push(cancel);
    }
    // The summary is tracked like one for panel rows: a newer one stops the
    // earlier folder count, and its own count keeps running.
    assert!(cancels[0].is_cancelled());
    assert!(!cancels[1].is_cancelled());
}

#[test]
fn delete_enters_the_captured_delete_flow_and_a_completed_delete_drops_its_rows() {
    let (mut p, id, root) = searched();
    p.feed_find_results(id).unwrap();
    // The folder and a file inside it: deleting the folder covers the file.
    p.feed_click(PaneId::Left, 1, true, false);
    p.feed_click(PaneId::Left, 2, true, false);
    let commands = RefCell::new(Vec::new());
    p.feed_action(
        PaneId::Left,
        FeedAction::Delete(DeleteMode::Trash),
        &|command| record(&commands, command),
    );
    let prepared = commands
        .into_inner()
        .into_iter()
        .find_map(|command| match command {
            Command::PrepareCapturedDelete(request) => Some(request),
            _ => None,
        })
        .expect("the ordinary captured delete");
    assert_eq!(prepared.sources.root_count(), 1);
    assert_eq!(prepared.sources.mode(), DeleteMode::Trash);
    let id = prepared.id;
    assert!(
        p.operations.unconfirmed.contains(&id),
        "it waits for confirmation"
    );
    let progress = p
        .operations
        .progress
        .iter_mut()
        .find(|progress| progress.id == id)
        .unwrap();
    Arc::make_mut(progress).state = OperationState::Completed;
    p.flush_feeds();
    let projection = RefCell::new(None);
    p.flush_feed_projections(&|command| {
        if let Command::ProjectFindFeed(request) = command {
            *projection.borrow_mut() = Some(request);
        }
        true
    });
    let request = projection
        .into_inner()
        .expect("completed paths are pruned on a worker");
    assert!(
        request
            .removed
            .iter()
            .flat_map(|batch| batch.iter())
            .any(|path| path == &root.join("b"))
    );
    let retained: Arc<[Entry]> = vec![request.entries[0].clone()].into();
    p.apply(Event::FindFeedProjected(Box::new(
        FindFeedProjectionResult {
            request: FindFeedProjectionStamp {
                id: request.id,
                pane: request.pane,
                rows_serial: request.rows_serial,
                selection_revision: request.selection_revision,
            },
            result: Ok(FindFeedProjection {
                matches: Arc::default(),
                all_entries: retained.clone(),
                index: Arc::new(DirectoryIndex::from_entries(&retained)),
                entries: retained,
                selected: Arc::new(vec![false]),
                selected_count: 0,
                selected_bytes: 0,
                cursor: 0,
            }),
        },
    )));
    let feed = p.feed(PaneId::Left).unwrap();
    let paths: Vec<_> = feed
        .entries
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    assert_eq!(paths, [root.join("a").join("one.txt")]);
    assert_eq!(feed.selected_count, 0);
}

#[test]
fn view_uses_the_results_as_the_viewer_listing_and_go_to_file_leaves_the_list() {
    let (mut p, id, root) = searched();
    p.viewer_plugins.startup_disabled = Some(Arc::from([]));
    p.feed_find_results(id).unwrap();
    p.feed_action(PaneId::Left, FeedAction::Move(FeedMove::Last), &|_| true);
    p.feed_action(PaneId::Left, FeedAction::View(false), &|_| true);
    let launch = p.take_find_viewer().expect("a viewer opens");
    assert_eq!(launch.focused, root.join("b").join("two.log"));
    assert_eq!(
        launch.entries.len(),
        3,
        "Space and Backspace walk the results"
    );
    let commands = RefCell::new(Vec::new());
    p.feed_action(PaneId::Left, FeedAction::GoTo, &|command| {
        record(&commands, command)
    });
    assert!(p.feed(PaneId::Left).is_none(), "Go to file leaves the list");
    assert!(commands.borrow().iter().any(|command| matches!(
        command,
        Command::Navigate { pane: PaneId::Left, path, .. } if *path == root.join("b")
    )));
    assert_eq!(
        p.panes[0]
            .pending
            .as_ref()
            .and_then(|pending| pending.wanted_cursor.clone()),
        Some(root.join("b").join("two.log"))
    );
}

#[test]
fn refused_go_to_file_keeps_results_marks_and_cursor_for_retry() {
    let (mut p, id, root) = searched();
    p.feed_find_results(id).unwrap();
    p.feed_click(PaneId::Left, 2, true, false);
    p.feed_action(PaneId::Left, FeedAction::GoTo, &|_| false);
    let feed = p
        .feed(PaneId::Left)
        .expect("busy navigation retains the results");
    assert_eq!(feed.cursor, 2);
    assert_eq!(feed.selected_count, 1);
    assert_eq!(feed.focused().unwrap().path, root.join("b/two.log"));
    assert!(p.panes[0].pending.is_none());
    let commands = RefCell::new(Vec::new());
    p.feed_action(PaneId::Left, FeedAction::GoTo, &|command| {
        record(&commands, command)
    });
    assert!(p.feed(PaneId::Left).is_none());
    assert_eq!(
        p.panes[0].pending.as_ref().unwrap().wanted_cursor,
        Some(root.join("b/two.log"))
    );
}

#[test]
fn feed_status_shows_focused_metadata_alongside_selection_counts() {
    let (mut p, id, _) = searched();
    p.feed_find_results(id).unwrap();
    p.feed_click(PaneId::Left, 2, true, false);
    let status = crate::find_windows::feed::status(p.feed(PaneId::Left).unwrap(), &p);
    assert!(status.contains("two.log"), "{status}");
    assert!(status.contains("20 bytes"), "{status}");
    assert!(status.contains("1 of 3 selected"), "{status}");
    p.feed_click(PaneId::Left, 0, false, false);
    let status = crate::find_windows::feed::status(p.feed(PaneId::Left).unwrap(), &p);
    assert!(status.contains("one.txt"), "{status}");
    assert!(status.contains("10 bytes"), "{status}");
    assert!(status.contains("1 of 3 selected"), "{status}");
    p.feed_click(PaneId::Left, 1, false, false);
    let status = crate::find_windows::feed::status(p.feed(PaneId::Left).unwrap(), &p);
    assert!(status.contains("<DIR>"), "{status}");
    assert!(!status.contains("0 bytes"), "{status}");
}

#[test]
fn feed_status_uses_localized_times_and_native_attributes_without_metadata_io() {
    let (mut p, id, _) = searched();
    p.feed_find_results(id).unwrap();
    let feed = p.finds.feeds[0].as_mut().unwrap();
    let entries = Arc::make_mut(&mut feed.entries);
    entries[0].metadata.localized_modified = Some(LocalizedDateTime {
        date: "24.11.2026".into(),
        time: "21:08:07".into(),
    });
    entries[0].metadata.unix_mode = Some(0o100640);
    entries[0].metadata.native_attributes = Some(0x20);
    let status = crate::find_windows::feed::status(p.feed(PaneId::Left).unwrap(), &p);
    assert!(status.contains("24.11.2026 21:08:07"), "{status}");
    #[cfg(target_os = "linux")]
    assert!(status.contains("-rw-r----- (0640)"), "{status}");
    #[cfg(windows)]
    assert!(status.contains("Attributes"), "{status}");
}

#[test]
fn go_to_file_of_an_archive_member_opens_its_archive_folder() {
    let (mut p, id, root) = searched();
    let commands = RefCell::new(Vec::new());
    assert!(p.reveal_find(id, "1:4", &|command| record(&commands, command)));
    let Some(Command::ValidateFindResult(request)) = commands.borrow_mut().pop() else {
        panic!("validation first");
    };
    let member = p.finds.sessions[&id].results[3].entry.clone();
    p.apply_with_sender(
        Event::FindResultValidated(Box::new(FindValidationResult {
            request,
            result: Ok(Box::new(member)),
        })),
        &|command| record(&commands, command),
    );
    let navigated = commands.borrow().iter().find_map(|command| match command {
        Command::ArchiveNavigate {
            pane: PaneId::Left,
            action: ArchiveAction::List(location),
            ..
        } => Some(location.address.clone()),
        _ => None,
    });
    let address = navigated.expect("the archive folder is listed");
    assert_eq!(address.container, root.join("bundle.zip"));
    assert_eq!(address.components, vec![b"docs".to_vec()]);
    assert!(
        !commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::Navigate { .. })),
        "a member is never a native path"
    );
    assert!(
        p.finds.archive_cursor.is_some(),
        "the cursor waits for the listing"
    );
}

#[test]
fn a_file_the_path_bar_names_leaves_the_results_for_its_folder() {
    let (mut p, id, root) = listed();
    p.feed_find_results(id).unwrap();
    assert!(p.feed(PaneId::Left).is_some());
    let file = root.join("hidden.txt");
    let commands = RefCell::new(Vec::new());
    assert!(
        p.navigate_text(PaneId::Left, file.to_str().unwrap(), &|command| {
            record(&commands, command)
        })
    );
    let navigation = |commands: &RefCell<Vec<Command>>, path: &Path| {
        commands.borrow().iter().find_map(|command| match command {
            Command::Navigate {
                navigation,
                path: requested,
                ..
            }
            | Command::Refresh {
                navigation,
                path: requested,
                ..
            } if requested == path => Some(*navigation),
            _ => None,
        })
    };
    let typed = navigation(&commands, &file).expect("the path is opened");
    let commands = RefCell::new(Vec::new());
    p.apply_with_sender(
        Event::ListingNotAFolder {
            pane: PaneId::Left,
            navigation: typed,
            parent: root.clone(),
            entry: file.clone(),
            hidden: false,
        },
        &|command| record(&commands, command),
    );
    // The folder under the list is listed again, and the list is left.
    let folder = navigation(&commands, &root).expect("the file's folder is listed");
    assert!(
        p.feed(PaneId::Left).is_none(),
        "the path bar leaves the list"
    );
    let entries: Arc<[Entry]> = [
        Entry::new(EntryId(11), root.join("hidden"), EntryKind::Directory),
        Entry::new(EntryId(12), file.clone(), EntryKind::File),
    ]
    .into();
    p.apply(Event::ListingFinished {
        pane: PaneId::Left,
        navigation: folder,
        index: Arc::new(DirectoryIndex::from_entries(&entries)),
        entries,
    });
    assert_eq!(p.panes[0].cursor, Some(EntryId(12)));
    assert!(p.feed(PaneId::Left).is_none());
}

#[test]
fn results_open_the_original_and_never_enter_session_history_or_bookmarks() {
    let (mut p, id, root) = listed();
    let side = PaneId::Left;
    let original = p.panel_view_mode(side);
    let history = p.history_model_state(side);
    p.feed_find_results(id).unwrap();
    p.change_panel_view_mode(side, 2, &|_| panic!("temporary view saved"));
    assert_eq!(p.panel_view_mode(side), PanelViewMode::Thumbnails);
    assert_eq!(p.preferences.values.panel_view_modes[0], original);
    assert!(
        p.capture_bookmark_location(side, "Results".into())
            .is_none()
    );
    p.tab_session_changed(side, &|_| true);
    assert_eq!(p.tabs(side)[0].title, "Search results");
    assert_eq!(
        p.preferences.values.tabs[0].paths.as_slice(),
        std::slice::from_ref(&root)
    );
    let sent = RefCell::new(Vec::new());
    p.open_feed_row(side, 2, &|cmd| record(&sent, cmd));
    assert!(matches!(sent.borrow().as_slice(),
        [Command::OpenEntry {path, ..}] if path == &root.join("b").join("two.log")));
    assert!(p.feed(side).is_some());
    p.feed_close(side);
    assert_eq!(p.history_model_state(side), history);
    assert_eq!(p.panel_view_mode(side), original);
    assert_eq!(p.panes[0].path, root);
}

#[test]
fn results_menu_binds_the_clicked_path_and_rejects_a_stale_delete() {
    let (mut p, id, root) = listed();
    let side = PaneId::Left;
    p.feed_find_results(id).unwrap();
    p.feed_click(side, 0, true, false);
    let commands = RefCell::new(Vec::new());
    let send = |command| record(&commands, command);
    p.request_entry_menu(side, 2, Default::default(), &send);
    let token = p.file_menu_token();
    p.file_menu_action(&token, 1, &send);
    assert!(matches!(commands.borrow().as_slice(),
        [Command::CopyFiles { files, .. }] if files.selection.is_empty()
            && files.fallback == Some(root.join("b").join("two.log"))));
    commands.borrow_mut().clear();
    p.request_entry_menu(side, 0, Default::default(), &send);
    let token = p.file_menu_token();
    p.feed_click(side, 2, true, false);
    p.file_menu_action(&token, 4, &send);
    assert!(commands.borrow().is_empty());
    assert!(p.feed(side).unwrap().deleting.is_none());
}

#[test]
fn inline_rename_is_bound_to_the_original_result_row() {
    let (mut p, id, root) = listed();
    let side = PaneId::Left;
    p.feed_find_results(id).unwrap();
    p.feed_click(side, 2, false, false);
    let feed = p.feed(side).unwrap();
    let identity = feed.row_identity(feed.focused().unwrap());
    assert_eq!(p.inline_rename_name(side, &identity).unwrap().0, "two.log");
    let requests = RefCell::new(Vec::new());
    assert!(
        p.commit_inline_rename(side, &identity, "second.log".into(), &|cmd| record(
            &requests, cmd
        ))
    );
    assert!(requests.borrow().iter().any(|cmd| matches!(cmd,
        Command::PrepareCapturedRename(request) if request.source_directory == root.join("b"))));
    assert_eq!(p.operations.inline_rename.as_ref().unwrap().1, "second.log");
    p.feed_close(side);
    assert!(p.inline_rename_name(side, &identity).is_none());
}

#[test]
fn show_in_other_panel_reveals_files_and_folders_without_consuming_the_results() {
    let (mut p, id, root) = listed();
    let (source, destination) = (PaneId::Left, PaneId::Right);
    p.feed_find_results(id).unwrap();
    let session = p.feed(source).unwrap().session_id;
    p.feed_click(source, 0, true, false);
    assert!(!p.show_feed_location(source, destination, &|_| false));
    assert!(p.panes[1].pending.is_none());
    for (row, path) in [(2, root.join("b").join("two.log")), (1, root.join("b"))] {
        p.feed_click(source, row, false, false);
        let sent = RefCell::new(Vec::new());
        assert!(p.show_feed_location(source, destination, &|cmd| record(&sent, cmd)));
        assert!(sent.borrow().iter().any(|cmd| matches!(cmd,
            Command::Navigate {pane: PaneId::Right, path: folder, ..} if Some(folder.as_path()) == path.parent())));
        assert_eq!(
            p.panes[1].pending.as_ref().unwrap().wanted_cursor.as_ref(),
            Some(&path)
        );
        let feed = p.feed(source).unwrap();
        assert_eq!(feed.session_id, session);
        assert!(feed.selected[0]);
        assert_eq!(feed.cursor, row);
        assert_eq!(p.active, source);
    }
}

#[test]
fn results_viewer_toggles_the_result_and_expires_when_its_session_ends() {
    let (mut p, id, root) = listed();
    let side = PaneId::Left;
    let original = p.viewer_source(side).unwrap();
    p.feed_find_results(id).unwrap();
    let source = p.viewer_source(side).unwrap();
    let path = root.join("b").join("two.log");
    let mark = |p: &mut Presenter, source: &ViewerSource, path: &Path| {
        p.viewer_source_mark(source, path, true, &|_| panic!("sent to underlying panel"))
    };
    assert_eq!(mark(&mut p, &source, &path), Some(true));
    assert_eq!(
        p.viewer_source_selection(&source),
        Some(HashSet::from([path.clone()]))
    );
    assert_eq!(p.feed(side).unwrap().selected_bytes, 20);
    assert_eq!(p.feed(side).unwrap().cursor, 0);
    assert_eq!(mark(&mut p, &original, &root.join("hidden.txt")), None);
    p.feed_close(side);
    assert!(p.viewer_source_selection(&source).is_none());
    p.feed_find_results(id).unwrap();
    assert_eq!(mark(&mut p, &source, &path), None);
    assert_eq!(p.feed(side).unwrap().selected_count, 0);
}

#[test]
fn results_pending_mask_cannot_supply_stale_targets_or_override_clear() {
    let (mut p, id, _) = listed();
    let side = PaneId::Left;
    p.feed_find_results(id).unwrap();
    let commands = RefCell::new(Vec::new());
    let send = |cmd| record(&commands, cmd);
    p.request_feed_mask(
        side,
        Arc::new(MaskSelection {
            mode: Default::default(),
            pattern: "*".into(),
            case_sensitive: false,
            select: true,
            folders: false,
        }),
        &send,
    );
    assert!(!p.can_target_selection(side));
    p.feed_action(side, FeedAction::Delete(DeleteMode::Trash), &send);
    assert!(
        !commands
            .borrow()
            .iter()
            .any(|cmd| matches!(cmd, Command::PrepareCapturedDelete(_)))
    );
    p.feed_action(side, FeedAction::Bulk(SelectionOperation::Clear), &send);
    p.flush_feed_projections(&send);
    let commands = commands.borrow();
    assert!(
        matches!(commands.last(), Some(Command::ProjectFindFeed(request)) if request.mask.is_none())
    );
    assert!(p.can_target_selection(side));
}

#[test]
fn results_pending_quick_search_preserves_location_and_is_closed_by_file_commands() {
    let (mut p, id, _) = listed();
    let side = PaneId::Left;
    p.feed_find_results(id).unwrap();
    let sent = RefCell::new(Vec::new());
    let send = |cmd| record(&sent, cmd);
    p.change_search_query(side, "nothing", &send);
    p.feed_action(side, FeedAction::GoTo, &send);
    assert!(p.feed(side).is_some());
    p.feed_action(side, FeedAction::Clipboard { cut: false }, &send);
    assert!(p.feed(side).unwrap().projection.desired.query.is_empty());
    assert!(
        sent.borrow()
            .iter()
            .any(|cmd| matches!(cmd, Command::CopyFiles { .. }))
    );
}

#[test]
fn showing_a_missing_result_in_the_other_panel_explains_why_it_is_absent() {
    let (mut p, id, root) = listed();
    let side = PaneId::Right;
    p.feed_find_results(id).unwrap();
    assert!(p.show_feed_location(PaneId::Left, side, &|_| true));
    let navigation = p.panes[1].pending.as_ref().unwrap().navigation;
    let entries: Arc<[Entry]> = [Entry::new(
        EntryId(1),
        root.join("a").join("other.txt"),
        EntryKind::File,
    )]
    .into();
    p.apply(Event::ListingFinished {
        pane: side,
        navigation,
        index: Arc::new(DirectoryIndex::from_entries(&entries)),
        entries,
    });
    let note = p
        .file_target_note(side)
        .expect("do not silently point at a different file");
    assert!(note.value.contains("one.txt"));
}

#[test]
fn shift_click_replaces_and_shrinks_the_range_from_its_anchor() {
    let (mut p, id, _) = listed();
    let side = PaneId::Left;
    p.feed_find_results(id).unwrap();
    p.feed_click(side, 0, false, false);
    p.feed_click(side, 2, false, true);
    p.feed_click(side, 1, false, true);
    assert_eq!(**p.feed(side).unwrap().selected, [true, true, false]);
    p.feed_click(side, 2, true, false);
    p.feed_click(side, 1, true, true);
    assert_eq!(**p.feed(side).unwrap().selected, [true, true, true]);
}

fn complete_folder(p: &mut Presenter, pane: PaneId) {
    let navigation = p.panes[pane.index()].pending.as_ref().unwrap().navigation;
    let entries: Arc<[Entry]> = Arc::default();
    p.apply(Event::ListingFinished {
        pane,
        navigation,
        index: Arc::new(DirectoryIndex::from_entries(&entries)),
        entries,
    });
}

#[test]
fn opened_folder_returns_to_the_same_virtual_folder_on_back_parent_or_history_choice() {
    for gesture in 0..4 {
        let (mut p, id, root) = listed();
        let side = PaneId::Left;
        p.feed_find_results(id).unwrap();
        p.feed_click(side, 2, true, false);
        p.change_panel_view_mode(side, 2, &|_| true);
        let session = p.feed(side).unwrap().session_id;
        p.open_feed_row(side, 1, &|_| true);
        assert!(p.feed(side).is_none());
        complete_folder(&mut p, side);
        assert_eq!(p.panes[0].display_path(), root.join("b"));
        let back = p.history_entries(side, false);
        assert!(
            back[0]
                .display
                .as_ref()
                .is_some_and(|s| s.starts_with("Search results"))
        );
        assert!(!p.history(side, -1, &|_| false), "queue refusal");
        assert!(p.feed(side).is_none());
        assert!(match gesture {
            0 => p.history(side, -1, &|_| true),
            1 => p.up(side, &|_| true),
            2 => p.open(side, 0, &|_| true), // The real folder's .. row.
            _ => p.choose_history_entry(side, false, &back[0].identity, &|_| true),
        });
        complete_folder(&mut p, side);
        let feed = p.feed(side).expect("return to virtual results");
        assert_eq!(feed.session_id, session);
        assert_eq!(feed.cursor, 1);
        assert!(feed.selected[2]);
        assert_eq!(p.panel_view_mode(side), PanelViewMode::Thumbnails);
        p.tab_session_changed(side, &|_| true);
        assert_eq!(
            p.preferences.values.tabs[0].paths.as_slice(),
            std::slice::from_ref(&root)
        );
        p.feed_close(side);
        assert_eq!(p.panes[0].display_path(), root);
    }
}

#[test]
fn opening_a_result_can_fail_or_be_cancelled_before_the_listing_finishes() {
    for cancel in [false, true] {
        let (mut p, id, root) = listed();
        let side = PaneId::Left;
        p.feed_find_results(id).unwrap();
        p.open_feed_row(side, 1, &|_| true);
        let navigation = p.panes[0].pending.as_ref().unwrap().navigation;
        if cancel {
            assert!(p.history(side, -1, &|_| true));
            complete_folder(&mut p, side);
        }
        p.apply(Event::ListingFailed {
            pane: side,
            navigation,
            error: FsError::from_io("list", &root.join("b"), std::io::ErrorKind::NotFound.into()),
        });
        assert_eq!(p.panes[0].history, [root]);
        assert_eq!(p.feed(side).unwrap().cursor, 1);
    }
}

#[test]
fn forward_and_back_through_a_result_keep_one_snapshot_and_the_deeper_history() {
    let (mut p, id, root) = listed();
    let side = PaneId::Left;
    p.feed_find_results(id).unwrap();
    p.open_feed_row(side, 1, &|_| true);
    complete_folder(&mut p, side);
    assert!(p.navigate(side, root.join("b/sub"), None, &|_| true));
    complete_folder(&mut p, side);
    for delta in [-1, -1, 1, 1] {
        assert!(p.history(side, delta, &|_| true));
        complete_folder(&mut p, side);
    }
    assert_eq!(p.panes[0].display_path(), root.join("b/sub"));
    assert_eq!(p.history_entries(side, false).len(), 3);
    assert!(p.history(side, -2, &|_| true));
    complete_folder(&mut p, side);
    assert_eq!(p.feed(side).unwrap().cursor, 1);
}

#[test]
fn a_provider_change_keeps_find_open_instead_of_installing_partial_results_controls() {
    let (mut p, id, _) = listed();
    p.panes[0].archive_request = true;
    assert!(!p.request_feed_find_results(id, &|_| panic!("wrong provider")));
    assert!(!p.finds.sessions[&id].feeding);
    assert!(p.finds.sessions[&id].error.contains("original panel"));
}

#[test]
fn deferred_viewer_keeps_the_results_session_across_an_intervening_projection() {
    let (mut p, id, _) = listed();
    let side = PaneId::Left;
    p.viewer_plugins.startup_disabled = Some(Arc::from([]));
    p.feed_find_results(id).unwrap();
    let source = p.viewer_source(side);
    p.feed_action(side, FeedAction::View(false), &|_| true);
    // F3 schedules the launch on a timer. Closing quick search can replace
    // the projection before the timer takes the launch.
    let feed = p.feed_mut(side).unwrap();
    feed.entries = feed.entries.to_vec().into();
    p.take_find_viewer().unwrap();
    assert_eq!(p.take_viewer_source(), source);
}

#[test]
fn missing_origin_does_not_destroy_the_results_on_back() {
    let (mut p, id, root) = listed();
    let side = PaneId::Left;
    p.feed_find_results(id).unwrap();
    let session = p.feed(side).unwrap().session_id;
    p.open_feed_row(side, 1, &|_| true);
    complete_folder(&mut p, side);
    assert!(p.history(side, -1, &|_| true));
    let navigation = p.panes[0].pending.as_ref().unwrap().navigation;
    p.apply(Event::ListingFailed {
        pane: side,
        navigation,
        error: FsError::from_io("list", &root, std::io::ErrorKind::NotFound.into()),
    });
    p.flush_feeds();
    assert_eq!(p.feed(side).unwrap().session_id, session);
    p.feed_close(side);
    let pane = &p.panes[0];
    assert_eq!(pane.history[pane.history_index.unwrap()], pane.path);
}

#[test]
fn shift_after_bulk_selection_anchors_at_the_current_row() {
    for operation in [
        SelectionOperation::Clear,
        SelectionOperation::All,
        SelectionOperation::InvertAll,
    ] {
        let (mut p, id, _) = listed();
        let side = PaneId::Left;
        p.feed_find_results(id).unwrap();
        p.feed_click(side, 0, false, false);
        p.feed_click(side, 2, false, true);
        p.feed_action(side, FeedAction::Bulk(operation), &|_| true);
        p.feed_click(side, 1, false, true);
        assert_eq!(**p.feed(side).unwrap().selected, [false, true, true]);
    }
}

#[test]
fn a_file_replaced_by_a_folder_cannot_send_the_panel_away_on_a_delayed_open() {
    for newer in [false, true] {
        for target in [false, true] {
            let (mut p, id, root) = listed();
            let pane = PaneId::Left;
            p.feed_find_results(id).unwrap();
            let commands = RefCell::new(Vec::new());
            p.open_feed_row(pane, 0, &|cmd| record(&commands, cmd));
            let Some(Command::OpenEntry {
                request,
                navigation,
                path,
                ..
            }) = commands.into_inner().pop()
            else {
                panic!("expected file activation")
            };
            if newer {
                p.feed_find_results(id).unwrap();
            }
            let session = p.feed(pane).unwrap().session_id;
            let result = if target {
                DesktopActionResult::OpenDirectoryTarget {
                    pane,
                    navigation,
                    path,
                    target: root.join("unexpected"),
                }
            } else {
                DesktopActionResult::OpenDirectory {
                    pane,
                    navigation,
                    path,
                }
            };
            let sent = RefCell::new(Vec::new());
            p.apply_with_sender(
                Event::DesktopActionFinished {
                    request,
                    result: Ok(result),
                },
                &|cmd| record(&sent, cmd),
            );
            assert_eq!(p.feed(pane).map(|feed| feed.session_id), Some(session));
            assert!(p.panes[0].pending.is_none());
            assert_eq!(
                sent.borrow()
                    .iter()
                    .any(|cmd| matches!(cmd,Command::ProjectFindFeed(r) if r.refresh)),
                !newer
            );
        }
    }
}

fn start_mask(p: &mut Presenter) {
    assert!(p.request_feed_mask(
        PaneId::Left,
        Arc::new(MaskSelection {
            mode: Default::default(),
            pattern: "*.log".into(),
            case_sensitive: false,
            select: true,
            folders: false,
        }),
        &|_| true
    ));
}

#[test]
fn copy_finishing_does_not_cancel_a_newer_selection_mask() {
    let (mut p, id, root) = listed();
    let side = PaneId::Left;
    p.feed_find_results(id).unwrap();
    p.feed_click(side, 0, true, false);
    p.feed_click(side, 1, false, false);
    let operation = OperationId(83);
    p.track_copy_selection(operation);
    start_mask(&mut p);
    p.complete_copy_selection(
        operation,
        vec![CompletedCopySource::Native(root.join("a/one.txt"))],
    );
    assert_eq!(p.feed(side).unwrap().selected_count, 0);
    assert!(!p.can_target_selection(side), "still waiting on *.log");
    let sent = RefCell::new(Vec::new());
    p.flush_feed_projections(&|cmd| record(&sent, cmd));
    assert!(matches!(sent.borrow().last(), Some(Command::ProjectFindFeed(r)) if r.mask.is_some()));
}

#[test]
fn folder_measurement_does_not_capture_marks_before_the_mask_is_ready() {
    let (mut p, id, _) = listed();
    p.feed_find_results(id).unwrap();
    start_mask(&mut p);
    let sent = RefCell::new(Vec::new());
    p.request_find_feed_sizes(PaneId::Left, &|cmd| record(&sent, cmd));
    assert!(
        !sent
            .borrow()
            .iter()
            .any(|cmd| matches!(cmd, Command::ComputeFindFeedSizes(_)))
    );
}

#[test]
fn show_in_other_panel_allows_back_to_a_different_results_list_there() {
    let (mut p, id, _) = listed();
    let (left, right) = (PaneId::Left, PaneId::Right);
    p.feed_find_results(id).unwrap();
    p.finds.sessions.get_mut(&id).unwrap().origin = right;
    assert!(p.navigate(right, p.panes[1].path.clone(), None, &|_| true));
    complete_folder(&mut p, right);
    p.feed_find_results(id).unwrap();
    p.feed_click(right, 2, true, false);
    let former = p.feed(right).unwrap().session_id;
    assert!(p.show_feed_location(left, right, &|_| true));
    complete_folder(&mut p, right);
    assert!(p.history(right, -1, &|_| true));
    complete_folder(&mut p, right);
    assert_eq!(p.feed(right).map(|f| f.session_id), Some(former));
    assert!(p.feed(right).unwrap().selected[2]);
    assert!(p.feed(left).is_some());
}

#[test]
fn a_new_feed_while_a_result_folder_is_loading_replaces_the_old_return_point() {
    let (mut p, id, root) = listed();
    let side = PaneId::Left;
    p.feed_find_results(id).unwrap();
    p.open_feed_row(side, 1, &|_| true);
    let navigation = p.panes[0].pending.as_ref().unwrap().navigation;
    p.feed_find_results(id).unwrap();
    let session = p.feed(side).unwrap().session_id;
    p.apply(Event::ListingFailed {
        pane: side,
        navigation,
        error: FsError::from_io("list", &root.join("b"), std::io::ErrorKind::NotFound.into()),
    });
    p.flush_feeds();
    assert_eq!(p.feed(side).map(|f| f.session_id), Some(session));
    p.feed_close(side);
    assert_eq!(p.panes[0].display_path(), root);
}

#[test]
fn backend_parent_recovery_cannot_take_over_a_results_visit_or_return() {
    for visit in ["open", "back", "cancel", "reveal"] {
        let (mut p, id, _) = listed();
        let side = PaneId::Left;
        p.feed_find_results(id).unwrap();
        let session = p.feed(side).unwrap().session_id;
        let pane = if visit == "reveal" {
            assert!(p.show_feed_location(side, PaneId::Right, &|_| true));
            PaneId::Right
        } else {
            p.open_feed_row(side, 1, &|_| true);
            if visit == "back" {
                complete_folder(&mut p, side);
            }
            if visit != "open" {
                assert!(p.history(side, -1, &|_| true));
            }
            side
        };
        let request = p.panes[pane.index()].pending.as_ref().unwrap();
        let event = Event::ListingFallback {
            pane,
            navigation: request.navigation,
            path: request.path.parent().unwrap().to_owned(),
            error: FsError::from_io("list", &request.path, std::io::ErrorKind::NotFound.into()),
        };
        p.apply_with_sender(event, &|_| true);
        assert!(
            p.panes[pane.index()].pending.is_none(),
            "unrelated parent requested for {visit}"
        );
        assert_eq!(p.feed(side).map(|f| f.session_id), Some(session), "{visit}");
    }
}

#[test]
fn refresh_that_loses_the_cursor_uses_its_neighbour_instead_of_the_first_row() {
    let (mut p, id, _) = listed();
    let side = PaneId::Left;
    p.feed_find_results(id).unwrap();
    p.feed_click(side, 2, false, false);
    p.refresh_feed(side);
    let commands = RefCell::new(Vec::new());
    p.flush_feed_projections(&|cmd| record(&commands, cmd));
    let Some(Command::ProjectFindFeed(request)) = commands.into_inner().pop() else {
        panic!("no refresh")
    };
    let entries: Arc<[Entry]> = request.visible[..2].to_vec().into();
    p.apply(Event::FindFeedProjected(Box::new(
        FindFeedProjectionResult {
            request: FindFeedProjectionStamp {
                id: request.id,
                pane: side,
                rows_serial: request.rows_serial,
                selection_revision: request.selection_revision,
            },
            result: Ok(FindFeedProjection {
                all_entries: entries.clone(),
                index: Arc::new(DirectoryIndex::from_entries(&entries)),
                entries,
                matches: Arc::default(),
                selected: Arc::new(vec![false; 2]),
                selected_count: 0,
                selected_bytes: 0,
                cursor: 0,
            }),
        },
    )));
    assert_eq!(p.feed(side).unwrap().cursor, 1);
}

#[test]
fn reveal_in_the_same_directory_clears_a_conflicting_quick_search_on_acceptance() {
    let (mut p, id, root) = listed();
    let (source, destination) = (PaneId::Left, PaneId::Right);
    assert!(p.navigate(destination, root.join("a"), None, &|_| true));
    complete_folder(&mut p, destination);
    p.change_search_query(destination, "unrelated", &|_| true);
    p.feed_find_results(id).unwrap();
    assert!(!p.show_feed_location(source, destination, &|_| false));
    assert_eq!(p.panes[1].search.query, "unrelated");
    assert!(p.show_feed_location(source, destination, &|_| true));
    assert!(p.panes[1].search.query.is_empty());
    let navigation = p.panes[1].pending.as_ref().unwrap().navigation;
    let entries: Arc<[Entry]> = [
        Entry::new(EntryId(1), root.join("a/unrelated.txt"), EntryKind::File),
        Entry::new(EntryId(2), root.join("a/one.txt"), EntryKind::File),
    ]
    .into();
    p.apply(Event::ListingFinished {
        pane: destination,
        navigation,
        index: Arc::new(DirectoryIndex::from_entries(&entries)),
        entries,
    });
    assert_eq!(p.panes[1].cursor, Some(EntryId(2)));
    assert!(p.feed(source).is_some());
}

#[test]
fn a_replaced_mark_cannot_move_the_new_occupant_before_rename_reconciliation() {
    let (mut p, id, root) = listed();
    let side = PaneId::Left;
    let replacement = root.join("a/two.log");
    p.finds.sessions.get_mut(&id).unwrap().results[2] = result(
        3,
        entry(replacement.clone(), EntryKind::File, Some(12)),
        None,
    );
    p.feed_find_results(id).unwrap();
    p.feed_click(side, 2, true, false);
    p.feed_click(side, 0, false, false);
    p.feed_rename(side, &|_| true);
    let progress = Arc::make_mut(p.operations.progress.last_mut().unwrap());
    progress.state = OperationState::Completed;
    progress.completed = 1;
    progress.renamed_to = Some(replacement);
    p.finish_feed_mutation(side);
    assert!(p.feed(side).unwrap().projection.renamed.is_some());
    p.feed_action(side, FeedAction::Transfer(TransferIntent::Move), &|_| true);
    assert!(p.copies.draft.is_none());
    assert!(!p.can_target_selection(side));
    assert!(p.feed(side).unwrap().files().is_none());
}
