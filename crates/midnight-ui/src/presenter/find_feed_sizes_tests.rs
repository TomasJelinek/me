use super::*;
use std::cell::RefCell;

fn fixture() -> (Presenter, Arc<FindFeedSizeRequest>) {
    let root = std::env::temp_dir();
    let mut presenter = Presenter::new(root.clone(), root.clone());
    presenter.preferences.values.size_display = SizeDisplay::Bytes;
    let id = presenter.create_find(PaneId::Left).unwrap();
    let session = presenter.finds.sessions.get_mut(&id).unwrap();
    session.results = [
        ("found/folder", EntryKind::Directory),
        ("elsewhere/file", EntryKind::File),
        ("another/folder", EntryKind::Directory),
    ]
    .into_iter()
    .enumerate()
    .map(|(row, (path, kind))| {
        Arc::new(FindResult {
            id: FindResultId(row as u64 + 1),
            entry: FindEntry {
                path: root.join(path),
                kind,
                metadata: EntryMetadata::default(),
                identity: TransferIdentity {
                    device: 1,
                    object: [row as u8; 16],
                },
                revision: FindRevision([0; 6]),
            },
            duplicate_group: None,
            duplicate_group_size: 0,
            archive: None,
        })
    })
    .collect();
    presenter.feed_find_results(id).unwrap();
    let request = RefCell::new(None);
    presenter.folder_sizes(PaneId::Left, &|command| {
        let Command::ComputeFindFeedSizes(input) = command else {
            panic!()
        };
        *request.borrow_mut() = Some(input);
        true
    });
    (presenter, request.into_inner().unwrap())
}

fn updated(request: &FindFeedSizeRequest, bytes: u64) -> FindFeedSizeEvent {
    FindFeedSizeEvent {
        pane: request.pane,
        id: request.id,
        rows_serial: request.rows_serial,
        update: FindFeedSizeUpdate::Updated {
            entry: EntryId(1),
            size: FolderSize {
                bytes,
                ..Default::default()
            },
        },
    }
}

#[test]
fn fed_folder_sizes_reject_foreign_tags_and_keep_partial_totals_after_completion() {
    let (mut p, request) = fixture();
    let mut stale = updated(&request, 999);
    stale.rows_serial += 1;
    p.apply_find_feed_size(stale);
    assert!(p.feed(PaneId::Left).unwrap().sizes.values.is_empty());
    let mut stale = updated(&request, 999);
    stale.id.0 += 1;
    p.apply_find_feed_size(stale);
    assert!(p.feed(PaneId::Left).unwrap().sizes.values.is_empty());
    p.apply_find_feed_size(updated(&request, 9));
    p.apply_find_feed_size(FindFeedSizeEvent {
        pane: request.pane,
        id: request.id,
        rows_serial: request.rows_serial,
        update: FindFeedSizeUpdate::Finished {
            cancelled: true,
            error: None,
        },
    });
    p.apply_find_feed_size(updated(&request, 999));
    let feed = p.feed(PaneId::Left).unwrap();
    assert_eq!(
        feed.sizes.folder_size_text(&feed.entries[0], &p).as_deref(),
        Some("≈ 9")
    );
    assert!(!feed.sizes.running());
}

#[test]
fn file_only_marks_are_frozen_without_falling_back_to_unmarked_or_hidden_folders() {
    let (mut p, _) = fixture();
    p.folder_sizes(PaneId::Left, &|_| panic!("cancel uses the captured token"));
    p.feed_click(PaneId::Left, 1, true, false);
    let captured = RefCell::new(None);
    p.folder_sizes(PaneId::Left, &|command| {
        let Command::ComputeFindFeedSizes(request) = command else {
            panic!()
        };
        *captured.borrow_mut() = Some(request);
        true
    });
    let request = captured.into_inner().unwrap();
    p.feed_click(PaneId::Left, 1, true, false);
    assert_eq!(&*request.selected, &[false, true, false]);
    assert!(request.roots().unwrap().is_empty());
    assert_eq!(
        request.entries[0].path,
        std::env::temp_dir().join("found/folder")
    );
}

#[test]
fn leaving_fed_results_cancels_their_owned_scan_before_retirement() {
    let (mut p, request) = fixture();
    assert!(!request.cancel.is_cancelled());
    p.feed_close(PaneId::Left);
    assert!(request.cancel.is_cancelled());
    p.apply_find_feed_size(updated(&request, 999));
    assert!(p.feed(PaneId::Left).is_none());
}

#[test]
fn space_measures_only_the_focused_folder_and_advances_while_insert_and_files_only_toggle() {
    use crate::presenter::find::feed::FeedAction;
    let (mut p, _) = fixture();
    p.folder_sizes(PaneId::Left, &|_| panic!("cancel is token-only"));
    p.feed_click(PaneId::Left, 2, true, false);
    p.feed_click(PaneId::Left, 0, false, false);
    let requests = RefCell::new(Vec::new());
    let send = |command| {
        let Command::MeasureFindFeedEntry(request) = command else {
            panic!("no hidden-folder action, and Space measures beside the full scan")
        };
        requests.borrow_mut().push(request);
        true
    };
    p.feed_action(PaneId::Left, FeedAction::Toggle { advance: false }, &send);
    assert_eq!(
        requests.borrow().len(),
        1,
        "Space calculates the focused folder"
    );
    let request = requests.borrow()[0].clone();
    let roots = request.roots().unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].path, std::env::temp_dir().join("found/folder"));
    let feed = p.feed(PaneId::Left).unwrap();
    assert_eq!(feed.cursor, 1);
    assert_eq!(&**feed.selected, &[true, false, true]);
    // The focused row is now a file: Space marks and advances without sizing.
    p.feed_action(PaneId::Left, FeedAction::Toggle { advance: false }, &send);
    assert_eq!(requests.borrow().len(), 1);
    assert_eq!(p.feed(PaneId::Left).unwrap().cursor, 2);
    // Insert on the other folder only changes its mark.
    p.feed_action(PaneId::Left, FeedAction::Toggle { advance: true }, &send);
    assert_eq!(requests.borrow().len(), 1);
    assert_eq!(
        &**p.feed(PaneId::Left).unwrap().selected,
        &[true, true, false]
    );
}

/// Space on one folder and then on another measures both: the second scan does not
/// cancel the first. A full scan of the marked folders and Space on an unmarked one run
/// side by side too, and the Calculate key then stops only the full scan.
#[test]
fn space_scans_and_the_full_scan_run_side_by_side() {
    use crate::presenter::find::feed::FeedAction;
    let (mut p, first_full) = fixture();
    // The fixture's full scan covers every folder: stop it first.
    p.folder_sizes(PaneId::Left, &|_| panic!("cancel is token-only"));
    assert!(first_full.cancel.is_cancelled());
    let requests = RefCell::new(Vec::new());
    // Each scan with whether it went to the engine as a Space measurement, which runs
    // beside the full scan there too (a second full scan request replaces the first).
    let send = |command| {
        let scan = match command {
            Command::MeasureFindFeedEntry(request) => (true, request),
            Command::ComputeFindFeedSizes(request) => (false, request),
            _ => panic!("only folder size scans"),
        };
        requests.borrow_mut().push(scan);
        true
    };
    // Space on the first folder, then on the third.
    p.feed_click(PaneId::Left, 0, false, false);
    p.feed_action(PaneId::Left, FeedAction::Toggle { advance: false }, &send);
    p.feed_click(PaneId::Left, 2, false, false);
    p.feed_action(PaneId::Left, FeedAction::Toggle { advance: false }, &send);
    let spaces = std::mem::take(&mut *requests.borrow_mut());
    assert_eq!(spaces.len(), 2, "each Space starts its own scan");
    assert!(
        spaces
            .iter()
            .all(|(space, request)| *space && !request.cancel.is_cancelled())
    );

    // A full scan of the marked first folder, then Space on the unmarked third one.
    let (mut p, first_full) = fixture();
    p.folder_sizes(PaneId::Left, &|_| panic!("cancel is token-only"));
    assert!(first_full.cancel.is_cancelled());
    p.feed_click(PaneId::Left, 0, true, false);
    p.folder_sizes(PaneId::Left, &send);
    let (space, marked) = requests.borrow_mut().pop().expect("the marked full scan");
    assert!(!space);
    assert!(p.feed(PaneId::Left).unwrap().sizes.running());
    p.feed_click(PaneId::Left, 2, false, false);
    p.feed_action(PaneId::Left, FeedAction::Toggle { advance: false }, &send);
    let (measured, space) = requests
        .borrow_mut()
        .pop()
        .expect("Space on the unmarked folder");
    assert!(measured);
    assert!(!marked.cancel.is_cancelled(), "Space keeps the full scan");
    // The Calculate key stops the full scan alone.
    p.folder_sizes(PaneId::Left, &|_| panic!("cancel is token-only"));
    assert!(marked.cancel.is_cancelled());
    assert!(!space.cancel.is_cancelled());
    assert!(!p.feed(PaneId::Left).unwrap().sizes.running());
}

#[test]
fn results_report_incomplete_size_and_explain_the_warning_on_the_correct_row() {
    let (mut p, request) = fixture();
    let mut event = updated(&request, 42);
    if let FindFeedSizeUpdate::Updated { size, .. } = &mut event.update {
        size.errors = 1;
    }
    p.apply_find_feed_size(event);
    let feed = p.feed(PaneId::Left).unwrap();
    let entry = &feed.entries[0];
    let (text, state, running, detail) = feed.sizes.presentation(entry, &p);
    assert_eq!((text.as_str(), state, running), ("≈ 42", 3, true));
    assert!(detail.contains("warning"));
    let identity = feed.row_identity(entry);
    p.inspect_panel_warning(PaneId::Left, &identity, false, &|_| false);
    assert!(
        p.desktop
            .notice
            .as_ref()
            .is_some_and(|(_, body)| body.contains("found"))
    );
}
