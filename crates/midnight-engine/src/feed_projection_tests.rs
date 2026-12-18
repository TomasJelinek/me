use super::*;
use crate::task_lifetime::TaskLifetime;
use midnight_platform::LocalFileSystem;
use std::{fs, io};

fn entry(id: u64, name: &str, kind: EntryKind, size: u64) -> Entry {
    let mut entry = Entry::new(
        EntryId(id),
        std::env::temp_dir().join("feed-projection").join(name),
        kind,
    );
    entry.metadata.size = Some(size);
    entry
}

fn request() -> FindFeedProjectionRequest {
    let entries: Arc<[Entry]> = vec![
        entry(8, "b.log", EntryKind::File, 20),
        entry(3, "folder", EntryKind::Directory, 0),
        entry(21, "a.txt", EntryKind::File, 10),
    ]
    .into();
    FindFeedProjectionRequest {
        id: 1,
        pane: PaneId::Left,
        rows_serial: 10,
        selection_revision: 2,
        entries: entries.clone(),
        visible: entries,
        selected: Arc::new(vec![true, false, false]),
        cursor: Some(EntryId(8)),
        options: FindFeedOptions {
            show_hidden: true,
            ..Default::default()
        },
        mask: None,
        refresh: false,
        renamed: None,
        removed: Arc::from([]),
        folder_sizes: Default::default(),
        cancel: Cancellation::default(),
    }
}

/// A Size sort orders a folder row by its calculated total among the other rows;
/// without one, the folder follows every row with a size, in either direction.
#[test]
fn size_sort_orders_folders_by_their_calculated_totals() {
    let mut request = request();
    request.options.sort = FindSortSpec {
        column: FindSortColumn::Size,
        descending: false,
    };
    let ids = |request: &FindFeedProjectionRequest| {
        project(request, None, None)
            .unwrap()
            .entries
            .iter()
            .map(|entry| entry.id.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&request), [21, 8, 3]);
    request.folder_sizes = Arc::new(std::collections::HashMap::from([(EntryId(3), 15)]));
    assert_eq!(ids(&request), [21, 3, 8]);
    request.options.sort.descending = true;
    assert_eq!(ids(&request), [8, 3, 21]);
    request.folder_sizes = Default::default();
    assert_eq!(ids(&request), [8, 21, 3]);
}

#[test]
fn sorted_rows_keep_raw_ids_marks_cursor_and_real_index_paths() {
    let request = request();
    let view = project(&request, None, None).unwrap();
    assert_eq!(
        view.entries.iter().map(|e| e.id.0).collect::<Vec<_>>(),
        [21, 8, 3]
    );
    assert_eq!(*view.selected, [false, true, false]);
    assert_eq!(
        (view.selected_count, view.selected_bytes, view.cursor),
        (1, 20, 1)
    );
    assert_eq!(view.index.by_path[&request.entries[0].path], EntryId(8));
}

#[test]
fn filter_restore_retains_originals_and_masks_only_current_visible_rows() {
    let mut request = request();
    request.options.filter = PanelFilter {
        enabled: true,
        mode: FilterMode::Expression,
        expression: "kind = file and size >= 15".into(),
        case_sensitive: false,
    };
    let first = project(&request, None, None).unwrap();
    assert_eq!(first.entries.len(), 1);
    assert_eq!(first.entries[0].id, EntryId(8));
    request.entries = first.all_entries;
    request.visible = first.entries;
    request.selected = Arc::new(vec![false]);
    request.options.filter.enabled = false;
    request.mask = Some(Arc::new(MaskSelection {
        mode: Default::default(),
        case_sensitive: false,
        pattern: "*.*".into(),
        select: true,
        folders: true,
    }));
    let restored = project(&request, None, None).unwrap();
    assert_eq!(restored.entries.len(), 3);
    let marked: Vec<_> = restored
        .entries
        .iter()
        .zip(restored.selected.iter())
        .filter_map(|(e, m)| m.then_some(e.id))
        .collect();
    assert_eq!(
        marked,
        [EntryId(8)],
        "mask cannot reach previously hidden rows"
    );
}

#[test]
fn removal_prunes_filtered_original_descendants_before_restore() {
    let mut request = request();
    let mut all = request.entries.to_vec();
    all.push(entry(31, "folder/hidden.txt", EntryKind::File, 8));
    request.entries = all.into();
    request.removed = vec![Arc::from(vec![request.entries[1].path.clone()])].into();
    let view = project(&request, None, None).unwrap();
    assert_eq!(view.all_entries.len(), 2);
    assert!(
        view.all_entries
            .iter()
            .all(|e| !e.path.starts_with(&request.entries[1].path))
    );
}

#[test]
fn invalid_filter_cancelled_request_and_mismatched_selection_fail_without_projection() {
    let mut request = request();
    request.options.filter = PanelFilter {
        enabled: true,
        mode: FilterMode::Regex,
        expression: "[".into(),
        case_sensitive: false,
    };
    assert!(project(&request, None, None).is_err());
    request.options.filter.enabled = false;
    request.cancel.cancel();
    assert_eq!(
        project(&request, None, None).unwrap_err().kind,
        io::ErrorKind::Interrupted
    );
    request.cancel = Cancellation::default();
    request.selected = Arc::new(vec![]);
    assert_eq!(
        project(&request, None, None).unwrap_err().kind,
        io::ErrorKind::InvalidInput
    );
}

#[tokio::test]
async fn coalesced_slots_publish_latest_and_do_not_pin_finished_feed_inputs() {
    let (sender, mut events) = tokio::sync::mpsc::channel(1);
    sender.send(Event::VolumesUpdated(vec![])).await.unwrap();
    let mut tasks = tokio::task::JoinSet::new();
    let controller = crate::filters::Controller::new(
        crate::Outbox {
            sender,
            wakeup: Arc::new(|| {}),
        },
        &mut tasks,
    );
    let first = request();
    let cancel = first.cancel.clone();
    let scope = TaskLifetime::testing(());
    controller.project_feed(Arc::new(first), None, None, scope.clone());
    tokio::task::yield_now().await;
    let mut second = request();
    second.id = 2;
    let retained = Arc::downgrade(&second.entries);
    controller.project_feed(Arc::new(second), None, None, scope);
    assert!(matches!(
        events.recv().await,
        Some(Event::VolumesUpdated(_))
    ));
    let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap();
    let Event::FindFeedProjected(receipt) = event else {
        panic!("latest feed projection");
    };
    assert_eq!(receipt.request.id, 2);
    assert!(receipt.result.is_ok());
    assert!(cancel.is_cancelled());
    drop(receipt);
    assert!(
        retained.upgrade().is_none(),
        "idle watch slots must not pin an old feed"
    );
    drop(controller);
    while let Some(result) = tasks.join_next().await {
        result.unwrap();
    }
}

#[test]
fn hidden_projection_can_restore_originals_and_enforces_existing_locale_key_budget() {
    let mut request = request();
    let mut entries = request.entries.to_vec();
    let mut hidden = entry(55, ".hidden.txt", EntryKind::File, 1);
    hidden.metadata.native_attributes = Some(0x2);
    entries.push(hidden);
    request.entries = entries.into();
    request.options.show_hidden = false;
    let visible = project(&request, None, None).unwrap();
    assert!(!visible.entries.iter().any(|e| e.id == EntryId(55)));
    request.entries = visible.all_entries;
    request.options.show_hidden = true;
    let restored = project(&request, None, None).unwrap();
    assert!(restored.entries.iter().any(|e| e.id == EntryId(55)));
    struct LargeKeys;
    impl LocaleService for LargeKeys {
        fn number_locale(&self) -> Result<NumberLocale, FsError> {
            Ok(NumberLocale::default())
        }
        fn collation_key(&self, _: &std::ffi::OsStr) -> Result<Option<Vec<u8>>, FsError> {
            Ok(Some(vec![0; MAX_COLLATION_KEY_BYTES + 1]))
        }
    }
    let error = project(&request, Some(&LargeKeys), None).unwrap_err();
    assert!(error.message.contains("bounded sort budget"), "{error}");
}

fn captured(entries: Vec<Entry>) -> FindFeedProjectionRequest {
    let mut request = request();
    request.selected = Arc::new(vec![false; entries.len()]);
    request.entries = entries.into();
    request.visible = request.entries.clone();
    request
}

#[test]
fn refresh_reads_filtered_paths_keeps_duplicate_names_and_never_admits_new_matches() {
    let temporary = tempfile::tempdir().unwrap();
    let left = temporary.path().join("left");
    let right = temporary.path().join("right");
    fs::create_dir(&left).unwrap();
    fs::create_dir(&right).unwrap();
    let a = left.join("část.txt");
    let b = right.join("část.txt");
    fs::write(&a, b"one").unwrap();
    fs::write(&b, b"second").unwrap();
    fs::write(right.join("new.txt"), b"new").unwrap();
    let mut request = captured(vec![
        Entry::new(EntryId(1), a.clone(), EntryKind::File),
        Entry::new(EntryId(8), b.clone(), EntryKind::File),
        Entry::new(EntryId(9), left.join("gone.txt"), EntryKind::File),
        Entry::new(EntryId(10), right, EntryKind::File),
        Entry::new(EntryId(11), left, EntryKind::Directory),
    ]);
    request.visible = vec![request.entries[1].clone()].into();
    request.selected = Arc::new(vec![true]);
    request.refresh = true;
    request.options.filter = PanelFilter {
        enabled: true,
        mode: FilterMode::Expression,
        expression: "kind = file and size >= 3".into(),
        case_sensitive: false,
    };
    let view = project(&request, None, Some(&LocalFileSystem::new(None))).unwrap();
    assert_eq!(view.all_entries.len(), 3);
    assert_eq!(view.entries.len(), 2);
    assert_eq!(view.index.by_path[&a], EntryId(1));
    assert_eq!(view.index.by_path[&b], EntryId(8));
    assert_eq!(view.entries[view.cursor].path, b);
    assert!(view.selected[view.cursor]);
    assert_eq!((view.selected_count, view.selected_bytes), (1, 6));
    assert_eq!(
        view.entries[view.index.by_id[&EntryId(1)]].metadata.size,
        Some(3)
    );
}

#[test]
fn refresh_discards_a_directory_replaced_by_a_link_and_its_captured_descendants() {
    let temporary = tempfile::tempdir().unwrap();
    let other = temporary.path().join("other");
    let link = temporary.path().join("was-folder");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("child.txt"), b"unrelated").unwrap();
    crate::native_test_links::create(&link, &other);
    let mut request = captured(vec![
        Entry::new(EntryId(1), link.join("child.txt"), EntryKind::File),
        Entry::new(EntryId(2), link, EntryKind::Directory),
    ]);
    request.refresh = true;
    let view = project(&request, None, Some(&LocalFileSystem::new(None))).unwrap();
    assert!(view.entries.is_empty());
    assert!(view.all_entries.is_empty());
}

#[test]
fn completed_rename_rebases_descendants_without_refreshing_other_folders() {
    let temporary = tempfile::tempdir().unwrap();
    let old = temporary.path().join("original");
    let new = temporary.path().join("přejmenováno");
    fs::create_dir(&new).unwrap();
    fs::write(new.join("child.txt"), b"data").unwrap();
    let mut request = captured(vec![
        Entry::new(EntryId(8), old.join("child.txt"), EntryKind::File),
        Entry::new(EntryId(7), old.clone(), EntryKind::Directory),
        Entry::new(
            EntryId(9),
            temporary.path().join("original2"),
            EntryKind::File,
        ),
    ]);
    request.selected = Arc::new(vec![true, false, false]);
    request.renamed = Some((old.clone(), new.clone()));
    let view = project(&request, None, Some(&LocalFileSystem::new(None))).unwrap();
    assert_eq!(view.entries.len(), 3);
    assert_eq!(view.entries[view.cursor].path, new.join("child.txt"));
    assert_eq!(view.index.by_path[&new], EntryId(7));
    assert_eq!(view.index.by_path[&new.join("child.txt")], EntryId(8));
    assert_eq!(
        view.entries[view.index.by_id[&EntryId(7)]].name,
        "přejmenováno"
    );
    assert_eq!((view.selected_count, view.selected_bytes), (1, 4));
    assert!(!view.index.by_path.contains_key(&old));
}

#[test]
fn rename_over_a_result_keeps_only_the_source_identity_and_recomputes_its_basename() {
    let temporary = tempfile::tempdir().unwrap();
    let old = temporary.path().join("before");
    let new = temporary.path().join("after.jpg");
    fs::write(&new, [1, 2, 3]).unwrap();
    let mut request = captured(vec![
        Entry::new(EntryId(5), new.clone(), EntryKind::File),
        Entry::new(EntryId(8), old.clone(), EntryKind::File),
    ]);
    request.selected = Arc::new(vec![false, true]);
    request.renamed = Some((old, new.clone()));
    let view = project(&request, None, Some(&LocalFileSystem::new(None))).unwrap();
    assert_eq!(view.all_entries.len(), 1);
    assert_eq!(view.entries[0].name, "after.jpg");
    assert_eq!(view.index.by_path[&new], EntryId(8));
    assert_eq!(view.selected_bytes, 3);
}

#[test]
fn an_unrelated_rename_target_fails_before_reading_any_metadata() {
    let mut request = request();
    let old = request.entries[0].path.clone();
    request.renamed = Some((old.clone(), old.with_file_name("other").join("new")));
    let error = project(&request, None, None).unwrap_err();
    assert_eq!(error.kind, io::ErrorKind::InvalidInput);
    assert!(error.message.contains("original folder"));
}

#[test]
fn refresh_propagates_access_errors_without_publishing_a_partial_directory() {
    struct Denied;
    impl FindService for Denied {
        fn open_find_source(
            &self,
            path: &std::path::Path,
            _: &Cancellation,
        ) -> Result<Box<dyn FindSource>, FsError> {
            Err(FsError::from_io(
                "inspect",
                path,
                io::ErrorKind::PermissionDenied.into(),
            ))
        }
    }
    let mut request = request();
    request.refresh = true;
    let error = project(&request, None, Some(&Denied)).unwrap_err();
    assert_eq!(error.kind, io::ErrorKind::PermissionDenied);
    assert_eq!(request.entries.len(), 3);
}

#[tokio::test]
async fn shutdown_cancels_pending_native_refresh_before_it_enters_the_disk_queue() {
    let (sender, mut events) = tokio::sync::mpsc::channel(1);
    let mut tasks = tokio::task::JoinSet::new();
    let controller = crate::filters::Controller::new(
        crate::Outbox {
            sender,
            wakeup: Arc::new(|| {}),
        },
        &mut tasks,
    );
    let mut request = request();
    request.refresh = true;
    let cancel = request.cancel.clone();
    controller.project_feed(
        Arc::new(request),
        None,
        Some(Arc::new(LocalFileSystem::new(None))),
        TaskLifetime::testing(()),
    );
    drop(controller);
    assert!(cancel.is_cancelled());
    while let Some(result) = tasks.join_next().await {
        result.unwrap();
    }
    assert!(events.recv().await.is_none(), "no receipt after shutdown");
}

#[test]
fn quick_search_highlights_a_displayed_result_and_can_filter_the_view() {
    let mut request = request();
    request.options.query = "B.".into();
    let shown = project(&request, None, None).unwrap();
    assert_eq!(shown.entries.len(), 3);
    assert_eq!(shown.matches.as_ref(), &[(shown.cursor, 2)]);
    request.options.filter_matches = true;
    let filtered = project(&request, None, None).unwrap();
    assert_eq!(filtered.entries.len(), 1);
    assert_eq!(filtered.entries[0].id, EntryId(8));
    assert_eq!(filtered.matches.as_ref(), &[(0, 2)]);
    assert_eq!(filtered.selected_count, 1);
    assert_eq!(filtered.all_entries.len(), 3);
}

#[test]
fn optional_result_headings_order_the_metadata_shown_in_the_panel() {
    let mut request = request();
    let entries = Arc::make_mut(&mut request.entries);
    entries[0].metadata.native_attributes = Some(2);
    entries[2].metadata.native_attributes = Some(1);
    request.visible = request.entries.clone();
    let mut order = |column, descending| {
        request.options.sort = FindSortSpec { column, descending };
        project(&request, None, None)
            .unwrap()
            .entries
            .iter()
            .map(|e| e.id.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(order(FindSortColumn::Attributes, false), [21, 8, 3]);
    assert_eq!(order(FindSortColumn::Attributes, true), [8, 21, 3]);
    assert_eq!(order(FindSortColumn::FileType, true), [21, 8, 3]);
}
