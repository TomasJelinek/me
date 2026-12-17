use super::*;

#[path = "nested_archives.rs"]
mod nested_archives;

#[path = "archive_passwords.rs"]
mod archive_passwords;

#[derive(Debug)]
struct FixtureMount;
impl ArchiveMount for FixtureMount {
    fn id(&self) -> u64 {
        42
    }
    fn list(&self, _: u64, _: &Cancellation) -> Result<Vec<ArchiveNode>, FsError> {
        panic!("UI performed listing")
    }
    fn read(&self, _: u64, _: u64, _: u32, _: &Cancellation) -> Result<Vec<u8>, FsError> {
        panic!("UI performed reading")
    }
    fn validate(&self) -> Result<(), FsError> {
        panic!("UI performed validation")
    }
}
pub(super) fn node(id: u64, name: &str, kind: EntryKind) -> Entry {
    Entry::from_archive(ArchiveNode {
        modified: None,
        id: VirtualEntryId {
            mount: 42,
            entry: id,
        },
        parent: 1,
        raw_name: name.as_bytes().into(),
        display_name: name.into(),
        kind,
        size: Some(5),
        readable: kind == EntryKind::File,
        unix_mode: None,
        windows_attributes: None,
        access: Default::default(),
    })
}
pub(super) fn archive_pane() -> Presenter {
    archive_pane_of(vec![
        node(2, "folder", EntryKind::Directory),
        node(3, "same.txt", EntryKind::File),
        node(4, "same.txt", EntryKind::File),
    ])
}

/// The left pane showing an archive folder of `entries`.
pub(super) fn archive_pane_of(entries: Vec<Entry>) -> Presenter {
    let mut p = Presenter::new(test_root(), test_root());
    let path = p.panes[0].path.to_string_lossy().into_owned();
    let nav = begin(&mut p, PaneId::Left, &path);
    finish(&mut p, PaneId::Left, nav, vec![]);
    let location = ArchiveLocation {
        mount: Some(Arc::new(FixtureMount)),
        address: ArchiveAddress {
            nested: Vec::new(),
            format: None,
            provider: "midnight.archive".into(),
            container: test_root().join("sample.zip"),
            source_version: vec![1, 2, 3],
            components: vec![],
        },
        directory: 1,
        trail: vec![(1, "sample.zip".into())],
    };
    let entries: Arc<[Entry]> = entries.into();
    p.panes[0].folder_column_samples.observe(u64::MAX);
    p.apply(Event::ArchiveListed {
        pane: PaneId::Left,
        navigation: nav,
        result: Ok(ArchiveListing {
            location,
            index: Arc::new(DirectoryIndex::from_entries(&entries)),
            entries,
        }),
    });
    p
}

#[test]
fn archive_listing_clears_native_folder_column_samples() {
    let p = archive_pane();
    assert_eq!(p.panes[0].folder_column_samples.values().max(), None);
}

#[test]
fn archive_bulk_selection_previews_and_acknowledges_opaque_file_and_folder_ids() {
    let mut p = archive_pane();
    for (operation, expected) in [
        (SelectionOperation::All, [true, true, true]),
        (SelectionOperation::FilesOnly, [false, true, true]),
        (SelectionOperation::Clear, [false, false, false]),
    ] {
        let command = RefCell::new(None);
        assert!(p.bulk_selection(PaneId::Left, operation, &|value| {
            *command.borrow_mut() = Some(value);
            true
        }));
        let Command::ArchiveSelect {
            navigation,
            revision,
            view,
            action: ArchiveSelectionAction::Bulk(sent),
            ..
        } = command.into_inner().unwrap()
        else {
            panic!("archive bulk selection command")
        };
        assert_eq!(sent, operation);
        let mut selected = HashSet::new();
        let mut totals = ArchiveSelectionTotals::default();
        for (entry, expected) in p.panes[0].entries.iter().zip(expected) {
            assert_eq!(p.panes[0].selection_visible(entry), expected);
            if expected {
                selected.insert(entry.id);
                totals.change(entry.kind, entry.metadata.size, true);
            }
        }
        p.apply(Event::ArchiveSelection {
            pane: PaneId::Left,
            navigation,
            revision,
            view,
            result: Ok(ArchiveSelectionResult {
                selected: Arc::new(selected),
                totals,
            }),
        });
        assert!(!p.panes[0].archive.as_ref().unwrap().selection_pending);
        assert!(p.panes[0].selection_preview.is_empty());
        for (entry, expected) in p.panes[0].entries.iter().zip(expected) {
            assert_eq!(p.panes[0].selection_visible(entry), expected);
        }
    }
}

#[test]
fn archive_selection_rejects_obsolete_view_and_independent_revision() {
    let mut p = archive_pane();
    let commands = RefCell::new(Vec::new());
    assert!(
        p.bulk_selection(PaneId::Left, SelectionOperation::All, &|command| {
            commands.borrow_mut().push(command);
            true
        })
    );
    let Command::ArchiveSelect {
        navigation,
        revision,
        view,
        ..
    } = commands.borrow_mut().pop().unwrap()
    else {
        panic!()
    };
    let result = ArchiveSelectionResult {
        selected: Arc::new(HashSet::from([EntryId(3)])),
        totals: ArchiveSelectionTotals::default(),
    };
    p.apply(Event::ArchiveSelection {
        pane: PaneId::Left,
        navigation,
        revision: SelectionRevision(0),
        view: view.clone(),
        result: Ok(result.clone()),
    });
    assert!(p.panes[0].archive.as_ref().unwrap().selection_pending);
    p.panes[0].index = Arc::new(DirectoryIndex::from_entries(&p.panes[0].entries));
    p.apply(Event::ArchiveSelection {
        pane: PaneId::Left,
        navigation,
        revision,
        view,
        result: Ok(result),
    });
    let archive = p.panes[0].archive.as_ref().unwrap();
    assert!(archive.selected.is_empty());
    assert!(!archive.selection_pending);
    assert!(p.panes[0].error.contains("view changed"));
}

#[test]
fn refused_archive_selection_retains_original_revision_and_marks() {
    let mut p = archive_pane();
    assert!(!p.bulk_selection(PaneId::Left, SelectionOperation::All, &|_| false));
    let archive = p.panes[0].archive.as_ref().unwrap();
    assert!(archive.selected.is_empty());
    assert!(!archive.selection_pending);
    assert_eq!(archive.selection_revision, SelectionRevision(0));
    assert!(p.panes[0].error.contains("queue is busy"));
}

/// Answer the archive selection request `command` with `selected`.
fn answer_archive_selection(p: &mut Presenter, command: Command, selected: &[EntryId]) {
    let Command::ArchiveSelect {
        pane,
        navigation,
        revision,
        view,
        ..
    } = command
    else {
        panic!("an archive selection request")
    };
    p.apply(Event::ArchiveSelection {
        pane,
        navigation,
        revision,
        view,
        result: Ok(ArchiveSelectionResult {
            selected: Arc::new(selected.iter().copied().collect()),
            totals: ArchiveSelectionTotals::default(),
        }),
    });
}

#[test]
fn archive_toggles_made_while_a_selection_is_answered_wait_for_it() {
    // Ctrl+D (Deselect all) waits for its worker; Insert on two members meanwhile.
    // Neither toggle is lost: each goes once the request before it is answered.
    let mut p = archive_pane();
    let commands = RefCell::new(Vec::new());
    // Selection requests only: a settled selection also asks for its sizes.
    let send = |command| {
        if matches!(command, Command::ArchiveSelect { .. }) {
            commands.borrow_mut().push(command);
        }
        true
    };
    p.focus_display_row(PaneId::Left, 1);
    let first = p.panes[0].display_entry(0).unwrap().id;
    let second = p.panes[0].display_entry(1).unwrap().id;
    assert!(p.bulk_selection(PaneId::Left, SelectionOperation::Clear, &send));
    p.move_cursor(PaneId::Left, 9, &send);
    p.move_cursor(PaneId::Left, 9, &send);
    assert_eq!(
        commands.borrow().len(),
        1,
        "the toggles wait for the answer"
    );
    let archive = p.panes[0].archive.as_ref().unwrap();
    assert!(archive.selection_unsettled());
    assert!(archive.selected.is_empty());

    let clear = commands.borrow_mut().remove(0);
    answer_archive_selection(&mut p, clear, &[]);
    p.flush_selection(&send);
    let toggle = commands.borrow_mut().remove(0);
    assert!(
        matches!(&toggle, Command::ArchiveSelect { action: ArchiveSelectionAction::Toggle(id), .. } if *id == first)
    );
    assert!(
        commands.borrow().is_empty(),
        "one request in flight at a time"
    );
    answer_archive_selection(&mut p, toggle, &[first]);
    p.flush_selection(&send);
    let toggle = commands.borrow_mut().remove(0);
    assert!(
        matches!(&toggle, Command::ArchiveSelect { action: ArchiveSelectionAction::Toggle(id), .. } if *id == second)
    );
    answer_archive_selection(&mut p, toggle, &[first, second]);
    p.flush_selection(&send);
    assert!(commands.borrow().is_empty());
    let archive = p.panes[0].archive.as_ref().unwrap();
    assert!(!archive.selection_unsettled());
    assert_eq!(*archive.selected, HashSet::from([first, second]));
}

#[test]
fn archive_selection_waiting_for_another_view_is_dropped_with_a_notice() {
    let mut p = archive_pane();
    let commands = RefCell::new(Vec::new());
    // Selection requests only: a settled selection also asks for its sizes.
    let send = |command| {
        if matches!(command, Command::ArchiveSelect { .. }) {
            commands.borrow_mut().push(command);
        }
        true
    };
    p.focus_display_row(PaneId::Left, 1);
    assert!(p.bulk_selection(PaneId::Left, SelectionOperation::All, &send));
    p.move_cursor(PaneId::Left, 9, &send);
    // The shown rows change (a sort, a filter) before the request is answered.
    p.panes[0].index = Arc::new(DirectoryIndex::from_entries(&p.panes[0].entries));
    let all = commands.borrow_mut().remove(0);
    answer_archive_selection(&mut p, all, &[]);
    p.flush_selection(&send);
    assert!(
        commands.borrow().is_empty(),
        "a toggle of another view is not sent"
    );
    assert!(!p.panes[0].archive.as_ref().unwrap().selection_unsettled());
    assert!(p.panes[0].error.contains("view changed"));
}

#[test]
fn f5_captures_archive_identity_and_native_destination_without_io() {
    let mut p = archive_pane();
    p.panes[0].parent_cursor = false;
    p.panes[0].cursor = Some(EntryId(4));
    let original = p.panes[0].entries.clone();
    p.request_copy_dialog(PaneId::Left, &|_| {
        panic!("opening draft is presentation only")
    });
    let draft = p.copies.draft.as_ref().unwrap();
    let token = draft.token.clone();
    let destination = draft.destination.clone();
    p.panes[0].cursor = Some(EntryId(3));
    p.panes[1].path = test_root().join("changed");
    let queued = RefCell::new(Vec::new());
    p.confirm_copy_dialog(&token, &destination.to_string_lossy(), &|command| {
        queued.borrow_mut().push(command);
        true
    });
    let queued = queued.borrow();
    let [Command::EnqueueArchiveCopy(request)] = queued.as_slice() else {
        panic!("one archive copy")
    };
    assert_eq!(request.fallback, Some(EntryId(4)));
    assert_eq!(request.location.mount_id(), Some(42));
    assert_eq!(request.destination, destination);
    assert!(Arc::ptr_eq(&request.entries, &original));
    assert!(request.id.0 > 0);
}

#[test]
fn f6_and_cut_reject_archive_members_without_native_admission() {
    let mut p = archive_pane();
    p.request_move_dialog(PaneId::Left, &|_| {
        panic!("Archive Move cannot enter native admission")
    });
    assert!(p.copies.draft.is_none());
    p.cut_files(PaneId::Left, &|_| {
        panic!("Archive Cut cannot publish native paths")
    });
    assert!(!p.has_live_operations());
    assert!(p.desktop.notice.is_some());
}

#[test]
fn archive_paths_and_breadcrumbs_use_native_separators_without_added_spaces() {
    let mut p = archive_pane();
    let expected_root = test_root().join("sample.zip");
    assert_eq!(
        p.panes[0].display_location_text(),
        expected_root.to_string_lossy()
    );
    let archive = p.panes[0].archive.as_mut().unwrap();
    archive.origin = test_root().join("different return folder");
    archive.location.trail.push((2, "inside 文档".into()));
    archive.location.trail.push((3, "deeper".into()));
    archive.location.address.components = vec![b"inside".to_vec(), b"deeper".to_vec()];
    archive.location.directory = 3;
    let expected = expected_root.join("inside 文档").join("deeper");
    assert_eq!(
        p.panes[0].display_location_text(),
        expected.to_string_lossy()
    );
    let parts = p.path_parts(PaneId::Left);
    assert_eq!(
        parts
            .iter()
            .map(|part| part.label.as_str())
            .collect::<String>(),
        expected.to_string_lossy()
    );
    assert_eq!(parts.last().unwrap().prefix, expected.to_string_lossy());
    // The archive's own part lists its root.
    let first = parts
        .iter()
        .find(|part| part.keep_whole)
        .unwrap()
        .identity
        .clone();
    let command = RefCell::new(None);
    assert!(p.navigate_path_part(PaneId::Left, &first, &|value| {
        *command.borrow_mut() = Some(value);
        true
    }));
    assert!(matches!(&*command.borrow(), Some(Command::ArchiveNavigate {
        action: ArchiveAction::List(location), ..
    }) if location.directory == 1 && location.address.components.is_empty()));
}

/// `sample.zip/folder`, with the archive in `data/archives` below the test root.
fn archive_in_native_folders() -> (Presenter, PathBuf) {
    let mut p = archive_pane();
    let folder = test_root().join("data").join("archives");
    let archive = p.panes[0].archive.as_mut().unwrap();
    archive.location.address.container = folder.join("sample.zip");
    archive.location.trail.push((2, "folder".into()));
    archive.location.address.components = vec![b"folder".to_vec()];
    archive.location.directory = 2;
    (p, folder)
}

#[test]
fn archive_breadcrumbs_show_the_folders_that_hold_the_archive_and_its_name_alone() {
    let (p, folder) = archive_in_native_folders();
    let parts = p.path_parts(PaneId::Left);
    let separator = std::path::MAIN_SEPARATOR;
    let labels: Vec<&str> = parts.iter().map(|part| part.label.as_str()).collect();
    assert_eq!(labels.concat(), p.panes[0].display_location_text());
    assert_eq!(
        labels[labels.len() - 4..],
        [
            "data".to_owned(),
            format!("{separator}archives"),
            format!("{separator}sample.zip"),
            format!("{separator}folder"),
        ]
    );
    assert_eq!(parts[parts.len() - 3].prefix, folder.to_string_lossy());
    // Only the archive's name is kept whole when the path shortens.
    let kept: Vec<&str> = parts
        .iter()
        .filter(|part| part.keep_whole)
        .map(|part| part.label.as_str())
        .collect();
    assert_eq!(kept, [format!("{separator}sample.zip")]);
}

#[test]
fn a_native_breadcrumb_leaves_the_archive_with_the_cursor_on_the_way_back() {
    for (label, cursor) in [("archives", "sample.zip"), ("data", "archives")] {
        let (mut p, folder) = archive_in_native_folders();
        let parts = p.path_parts(PaneId::Left);
        let part = parts
            .iter()
            .find(|part| part.label.trim_start_matches(std::path::is_separator) == label)
            .unwrap();
        let target = PathBuf::from(&part.prefix);
        let sent = RefCell::new(Vec::new());
        assert!(
            p.navigate_path_part(PaneId::Left, &part.identity, &|command| {
                sent.borrow_mut().push(command);
                true
            })
        );
        let navigation = sent
            .borrow()
            .iter()
            .find_map(|command| match command {
                Command::Navigate {
                    navigation, path, ..
                } if *path == target => Some(*navigation),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label}: no native navigation"));
        let child = target.join(cursor);
        assert!(folder.join("sample.zip").starts_with(&child));
        finish(
            &mut p,
            PaneId::Left,
            navigation,
            vec![
                Entry::new(EntryId(7), target.join("before"), EntryKind::Directory),
                Entry::new(EntryId(8), child, EntryKind::File),
            ],
        );
        assert!(p.panes[0].archive.is_none(), "{label}: the archive is left");
        assert_eq!(p.panes[0].cursor, Some(EntryId(8)), "{label}");
        assert_eq!(p.panes[0].display_path(), target);
    }
}

#[test]
fn archive_selection_and_viewer_use_opaque_identity_for_duplicate_names() {
    let mut p = archive_pane();
    assert!(p.panes[0].index.by_path.is_empty());
    assert!(p.visible_directory(PaneId::Left).is_none());
    p.select_row(PaneId::Left, 2, true, &|_| {
        panic!("single toggle must remain cached")
    });
    p.select_row(PaneId::Left, 3, true, &|_| {
        panic!("single toggle must remain cached")
    });
    assert_eq!(p.panes[0].selected_count(), 2);
    assert_eq!(
        p.panes[0].archive_selection_summary(),
        Some((2, 0, Some(10), false))
    );
    assert!(p.panes[0].selection_visible(&p.panes[0].entries[1]));
    assert!(p.panes[0].selection_visible(&p.panes[0].entries[2]));
    p.viewer_plugins.startup_disabled = Some(Arc::from([]));
    let launch = p.viewer_launch(PaneId::Left, false).unwrap();
    assert_eq!(
        launch.archive.unwrap().focused,
        VirtualEntryId {
            mount: 42,
            entry: 4
        }
    );
    assert!(launch.focused.as_os_str().is_empty());
}

#[test]
fn readonly_archives_never_enqueue_native_operations_or_external_launch() {
    let mut p = archive_pane();
    let send = |command| panic!("archive routed a native command: {command:?}");
    p.select_row(PaneId::Left, 2, false, &send);
    p.start_operation(PaneId::Left, MutationKind::CreateDirectory, &send);
    p.start_operation(PaneId::Left, MutationKind::Rename, &send);
    p.start_operation(PaneId::Left, MutationKind::Delete(DeleteMode::Trash), &send);
    p.start_operation(
        PaneId::Left,
        MutationKind::Delete(DeleteMode::Permanent),
        &send,
    );
    p.start_operation(PaneId::Left, MutationKind::CreateFile, &send);
    p.start_operation(PaneId::Left, MutationKind::EditMetadata, &send);
    p.paste_files(PaneId::Left, &send);
    p.copy_files(PaneId::Left, &send);
    p.edit_file(PaneId::Left, &send);
    assert!(!p.open(PaneId::Left, 2, &send));
}

#[test]
fn directory_activation_parent_and_refresh_keep_the_provider_identity() {
    let mut p = archive_pane();
    let command = RefCell::new(None);
    assert!(p.open(PaneId::Left, 1, &|c| {
        *command.borrow_mut() = Some(c);
        true
    }));
    let Command::ArchiveNavigate {
        action: ArchiveAction::List(location),
        navigation,
        ..
    } = command.borrow_mut().take().unwrap()
    else {
        panic!("expected virtual directory navigation");
    };
    assert_eq!(location.mount_id(), Some(42));
    assert_eq!(location.directory, 2);
    p.apply(Event::ArchiveListed {
        pane: PaneId::Left,
        navigation,
        result: Ok(ArchiveListing {
            location,
            entries: Arc::from([]),
            index: Arc::default(),
        }),
    });
    assert!(p.up(PaneId::Left, &|c| {
        *command.borrow_mut() = Some(c);
        true
    }));
    let Command::ArchiveNavigate {
        action: ArchiveAction::List(location),
        navigation,
        ..
    } = command.borrow_mut().take().unwrap()
    else {
        panic!("expected archive parent");
    };
    assert_eq!(location.directory, 1);
    let entries: Arc<[Entry]> = vec![
        node(7, "folder", EntryKind::Directory),
        node(2, "folder", EntryKind::Directory),
    ]
    .into();
    p.apply(Event::ArchiveListed {
        pane: PaneId::Left,
        navigation,
        result: Ok(ArchiveListing {
            location,
            index: Arc::new(DirectoryIndex::from_entries(&entries)),
            entries,
        }),
    });
    assert_eq!(p.panes[0].cursor, Some(EntryId(2)));
    assert_eq!(p.panes[0].cursor_index(), Some(2));
    assert!(p.panes[0].archive.as_ref().unwrap().selected.is_empty());
    assert!(p.refresh_location(PaneId::Left, &|c| matches!(
        c,
        Command::ArchiveNavigate { .. }
    )));
}

#[test]
fn native_navigation_failure_keeps_archive_readonly() {
    let mut p = archive_pane();
    let target = test_root().join("missing");
    let command = RefCell::new(None);
    assert!(p.navigate(PaneId::Left, target.clone(), None, &|c| {
        *command.borrow_mut() = Some(c);
        true
    }));
    let navigation = NavigationId(p.panes[0].generation);
    p.apply(Event::ListingFailed {
        pane: PaneId::Left,
        navigation,
        error: FsError::from_io("list", &target, io::ErrorKind::NotFound.into()),
    });
    assert!(p.panes[0].archive.is_some());
    assert!(!p.panes[0].native_capabilities());
    p.start_operation(PaneId::Left, MutationKind::CreateDirectory, &|_| {
        panic!("native mutation after failed exit")
    });
}

fn native_archive_fixture(name: &str, kind: EntryKind) -> (Presenter, PathBuf) {
    let mut p = Presenter::new(test_root(), test_root());
    let directory = p.panes[0].path.to_string_lossy().into_owned();
    let navigation = begin(&mut p, PaneId::Left, &directory);
    let source = test_root().join(name);
    finish(
        &mut p,
        PaneId::Left,
        navigation,
        vec![Entry::new(EntryId(7), source.clone(), kind)],
    );
    (p, source)
}

#[test]
fn configured_archive_activation_never_falls_back_to_desktop_before_or_after_discovery() {
    for discovered in [false, true] {
        for (name, expected) in [
            ("sample.zip", ArchiveFormat::Zip),
            ("sample.7z", ArchiveFormat::SevenZip),
            ("toolkit-0.2.2-linux-x86_64.tar.gz", ArchiveFormat::TarGzip),
        ] {
            let (mut p, source) = native_archive_fixture(name, EntryKind::File);
            if discovered {
                p.apply(Event::ArchiveAvailability(Vec::new()));
            }
            let entries = p.panes[0].entries.clone();
            let directory = p.panes[0].path.clone();
            assert!(
                !p.can_browse_archive(&entries[0]),
                "missing provider has no badge"
            );
            let commands = RefCell::new(Vec::new());
            let send = |command| {
                commands.borrow_mut().push(command);
                true
            };
            assert!(p.open(PaneId::Left, p.panes[0].parent_offset(), &send));
            let navigation = commands
                .borrow()
                .iter()
                .find_map(|command| match command {
                    Command::ArchiveNavigate {
                        pane: PaneId::Left,
                        navigation,
                        action: ArchiveAction::Open { path, format },
                        ..
                    } if path == &source && *format == expected => Some(*navigation),
                    _ => None,
                })
                .expect("an enabled association must ask the internal archive service");
            assert!(
                !commands
                    .borrow()
                    .iter()
                    .any(|command| matches!(command, Command::OpenEntry { .. }))
            );
            p.apply_with_sender(
                Event::ArchiveListed {
                    pane: PaneId::Left,
                    navigation,
                    result: Err(FsError::from_io(
                        "open archive",
                        &source,
                        io::Error::new(
                            io::ErrorKind::Unsupported,
                            "Compatible archive filesystem plugin is unavailable",
                        ),
                    )),
                },
                &send,
            );
            assert!(!p.panes[0].loading);
            assert!(p.panes[0].archive.is_none());
            assert!(p.panes[0].native_capabilities());
            assert_eq!(p.panes[0].path, directory);
            assert!(Arc::ptr_eq(&p.panes[0].entries, &entries));
            assert!(p.panes[0].error.contains("plugin is unavailable"));
            assert!(
                !commands
                    .borrow()
                    .iter()
                    .any(|command| matches!(command, Command::OpenEntry { .. })),
                "provider failure cannot launch the desktop archive application"
            );
        }
    }
}

#[test]
fn disabled_unknown_and_symlink_associations_preserve_native_activation() {
    for (name, kind, disabled) in [
        ("disabled.zip", EntryKind::File, true),
        ("unknown.bin", EntryKind::File, false),
        ("link.zip", EntryKind::Symlink, false),
    ] {
        let (mut p, source) = native_archive_fixture(name, kind);
        p.apply(Event::ArchiveAvailability(Vec::new()));
        if disabled {
            p.preferences
                .values
                .archive_association_overrides
                .insert("zip".into(), false);
        }
        let commands = RefCell::new(Vec::new());
        assert!(
            p.open(PaneId::Left, p.panes[0].parent_offset(), &|command| {
                commands.borrow_mut().push(command);
                true
            })
        );
        assert!(
            commands.borrow().iter().any(
                |command| matches!(command, Command::OpenEntry { path, .. } if path == &source)
            )
        );
        assert!(
            !commands
                .borrow()
                .iter()
                .any(|command| matches!(command, Command::ArchiveNavigate { .. }))
        );
    }
}

#[test]
fn archive_badges_and_activation_honor_format_availability_and_user_associations() {
    use slint::Model;
    use std::rc::Rc;

    let mut p = Presenter::new(test_root(), test_root());
    let directory = p.panes[0].path.to_string_lossy().into_owned();
    let navigation = begin(&mut p, PaneId::Left, &directory);
    finish(
        &mut p,
        PaneId::Left,
        navigation,
        vec![
            Entry::new(EntryId(1), test_root().join("package.whl"), EntryKind::File),
            Entry::new(EntryId(2), test_root().join("report.docx"), EntryKind::File),
            Entry::new(
                EntryId(3),
                test_root().join("folder.zip"),
                EntryKind::Directory,
            ),
            Entry::new(EntryId(4), test_root().join("archive.7z"), EntryKind::File),
            node(5, "nested.zip", EntryKind::File),
        ],
    );
    let p = Rc::new(RefCell::new(p));
    let rows = crate::Rows::new(p.clone(), PaneId::Left);
    let badge = |name: &str| {
        (0..rows.row_count())
            .filter_map(|row| rows.row_data(row))
            .find(|row| row.name == name)
            .unwrap()
            .browsable_archive
    };
    assert!(!badge("package.whl"), "missing provider");
    p.borrow_mut()
        .apply(Event::ArchiveAvailability(vec![ArchiveFormat::Zip]));
    assert!(
        badge("package.whl"),
        "late discovery updates existing entries"
    );
    for name in ["report.docx", "folder.zip", "archive.7z", "nested.zip"] {
        assert!(!badge(name), "{name}");
    }
    let doc_row = {
        let p = p.borrow();
        (0..p.panes[0].display_len())
            .find(|row| {
                p.panes[0]
                    .display_entry(*row)
                    .is_some_and(|entry| entry.id == EntryId(2))
            })
            .unwrap()
            + p.panes[0].parent_offset()
    };
    assert!(p.borrow_mut().open(PaneId::Left, doc_row, &|command| {
        matches!(command, Command::OpenEntry { .. })
    }));
    p.borrow_mut()
        .preferences
        .values
        .archive_association_overrides
        .insert("docx".into(), true);
    assert!(badge("report.docx"));
    p.borrow_mut()
        .preferences
        .values
        .archive_association_overrides
        .insert("whl".into(), false);
    assert!(!badge("package.whl"));
    p.borrow_mut().apply(Event::ArchiveAvailability(vec![]));
    assert!(
        !badge("report.docx"),
        "enabling a checkbox cannot install a provider"
    );
}

#[test]
fn installed_provider_claims_native_archive_activation_and_disables_mutations_while_opening() {
    for name in [
        "sample.zip",
        "sample.7z",
        "sample.gz",
        "sample.tar",
        "sample.tar.gz",
        "sample.whl",
        "sample.NUPKG",
    ] {
        let mut p = Presenter::new(test_root(), test_root());
        let directory = p.panes[0].path.to_string_lossy().into_owned();
        let nav = begin(&mut p, PaneId::Left, &directory);
        let source = test_root().join(name);
        finish(
            &mut p,
            PaneId::Left,
            nav,
            vec![Entry::new(EntryId(7), source.clone(), EntryKind::File)],
        );
        p.apply(Event::ArchiveAvailability(vec![
            ArchiveFormat::Zip,
            ArchiveFormat::Tar,
            ArchiveFormat::Gzip,
            ArchiveFormat::TarGzip,
            ArchiveFormat::SevenZip,
        ]));
        assert!(
            p.open(PaneId::Left, p.panes[0].parent_offset(), &|command| {
                matches!(command, Command::ArchiveNavigate {
                action: ArchiveAction::Open { path, .. }, ..
            } if path == source)
            })
        );
        assert!(!p.panes[0].native_capabilities());
        p.start_operation(PaneId::Left, MutationKind::CreateDirectory, &|_| {
            panic!("Archive activation must disable native mutation while the mount opens")
        });
    }
}

#[test]
fn saved_archive_tabs_restore_lazily_and_keep_addresses_when_provider_is_missing() {
    let original = archive_pane();
    let address = original.panes[0]
        .archive
        .as_ref()
        .unwrap()
        .location
        .address
        .clone();
    let saved = PaneTabPreferences {
        paths: vec![test_root(), test_root()],
        active: 1,
        archives: [(1, address.clone())].into(),
        networks: Default::default(),
    };
    let mut p = Presenter::new(test_root(), test_root());
    let sent = RefCell::new(Vec::new());
    p.apply_with_sender(
        Event::PreferencesLoaded(Ok(Box::new(midnight_core::AcceptedPreferences {
            preferences: UserPreferences {
                tabs: [saved.clone(), PaneTabPreferences::default()],
                ..Default::default()
            },
            comparators: midnight_core::FileComparatorSnapshot::default(),
        }))),
        &|command| {
            sent.borrow_mut().push(command);
            true
        },
    );
    assert!(sent.borrow().iter().any(|command| matches!(command,
        Command::ArchiveNavigate { action: ArchiveAction::List(location), .. }
        if location.mount.is_none() && location.address == address)));
    assert!(!p.panes[0].native_capabilities());
    let navigation = NavigationId(p.panes[0].generation);
    p.apply_with_sender(
        Event::ArchiveListed {
            pane: PaneId::Left,
            navigation,
            result: Err(FsError::from_io(
                "restore archive",
                &address.container,
                io::Error::new(io::ErrorKind::NotFound, "provider missing"),
            )),
        },
        &|_| true,
    );
    p.flush_tab_sessions(&|_| true);
    assert_eq!(p.preferences.values.tabs[0], saved);
    assert!(p.panes[0].error.contains("provider missing"));
    assert!(p.visible_directory(PaneId::Left).is_none());
    p.paste_files(PaneId::Left, &|_| {
        panic!("unavailable provider cannot paste natively")
    });
}

#[test]
fn archive_tabs_and_history_keep_provider_addresses_and_filters() {
    let mut p = archive_pane();
    let address = p.panes[0]
        .archive
        .as_ref()
        .unwrap()
        .location
        .address
        .clone();
    p.preferences.values.panel_filters[0].enabled = true;
    p.preferences.values.panel_filters[0].expression = "*.txt".into();
    let sent = RefCell::new(Vec::new());
    assert!(p.new_tab(PaneId::Left, &|c| {
        sent.borrow_mut().push(c);
        true
    }));
    assert_eq!(p.preferences.values.tabs[0].archives.len(), 2);
    assert!(
        p.preferences.values.tabs[0]
            .archives
            .values()
            .all(|a| a == &address)
    );
    assert!(
        sent.borrow()
            .iter()
            .any(|c| matches!(c, Command::ArchiveNavigate { .. }))
    );
    assert!(p.panes[0].search.panel_filter.enabled);
    assert_eq!(p.panes[0].search.panel_filter.expression, "*.txt");
}

#[test]
fn rejected_or_failed_archive_sort_keeps_the_committed_order_indicator() {
    let mut p = archive_pane();
    let before = p.panes[0].sort;
    assert!(!p.sort(PaneId::Left, SortColumn::Size, &|_| false));
    assert_eq!(p.panes[0].sort, before);
    assert!(p.sort(PaneId::Left, SortColumn::Size, &|_| true));
    p.apply(Event::ArchiveListed {
        pane: PaneId::Left,
        navigation: NavigationId(p.panes[0].generation),
        result: Err(FsError::from_io(
            "archive sort",
            Path::new(""),
            io::Error::other("source changed"),
        )),
    });
    assert_eq!(p.panes[0].sort, before);
}

#[test]
fn insert_and_space_wait_for_a_filtered_archive_view_that_a_re_sort_recomputes() {
    for key in [8, 9] {
        let mut p = archive_pane_of(vec![
            node(2, "a.txt", EntryKind::File),
            node(3, "b.txt", EntryKind::File),
            node(4, "c.txt", EntryKind::File),
        ]);
        p.preferences.values.panel_filters[0] = PanelFilter {
            enabled: true,
            expression: "*".into(),
            ..Default::default()
        };
        p.search_filter_changed();
        let sent = RefCell::new(Vec::new());
        p.flush_search(&|command| {
            sent.borrow_mut().push(command);
            true
        });
        let request = sent
            .into_inner()
            .into_iter()
            .find_map(|command| match command {
                Command::Search(request) => Some(request),
                _ => None,
            })
            .expect("the archive's filtered view is computed on the backend");
        super::search::accept(&mut p, &request, super::search::result(&request, &[], 0));
        // `..` is row 0 of an archive folder.
        p.focus_display_row(PaneId::Left, 3);
        let focused = p.panes[0].cursor;
        assert_eq!(focused.map(|id| id.0), Some(p.panes[0].entries[2].id.0));
        assert!(p.sort(PaneId::Left, SortColumn::Size, &|_| true));
        assert!(p.panes[0].search_view_waiting());
        let sent = RefCell::new(Vec::new());
        p.move_cursor(PaneId::Left, key, &|command| {
            sent.borrow_mut().push(command);
            true
        });
        assert_eq!(
            p.panes[0].cursor, focused,
            "key {key} must neither move the cursor to the first row nor toggle it"
        );
        assert!(!p.panes[0].parent_cursor);
        assert!(sent.borrow().is_empty(), "nothing is selected or measured");
    }
}

#[test]
fn unavailable_nested_archive_can_navigate_out_without_restoring_the_provider() {
    let mut p = archive_pane();
    let a = p.panes[0].archive.as_mut().unwrap();
    let mut address = a.location.address.clone();
    address.components.push(b"folder".to_vec());
    let container = address.container.clone();
    a.location = ArchiveLocation::unavailable(address);
    assert!(p.up(PaneId::Left, &|c| matches!(
        c,
        Command::ArchiveNavigate { .. }
    )));
    assert!(
        p.panes[0]
            .archive
            .as_ref()
            .unwrap()
            .location
            .address
            .components
            .is_empty()
    );
    p.apply(Event::ArchiveListed {
        pane: PaneId::Left,
        navigation: NavigationId(p.panes[0].generation),
        result: Err(FsError::from_io(
            "restore",
            &container,
            io::Error::other("missing plugin"),
        )),
    });
    assert!(p.up(PaneId::Left, &|c| matches!(c, Command::Navigate { .. })));
    assert_eq!(
        p.panes[0].pending.as_ref().unwrap().wanted_cursor.as_ref(),
        Some(&container)
    );
}

#[test]
fn custom_compound_suffix_dispatches_the_chosen_decoder_with_the_original_native_path() {
    let mut presenter = Presenter::new(test_root(), test_root());
    let mut preferences = UserPreferences::default();
    preferences
        .archive_custom_extensions
        .insert("backup.gz".into(), ArchiveFormat::SevenZip);
    presenter.apply(Event::PreferencesLoaded(Ok(Box::new(
        midnight_core::AcceptedPreferences {
            preferences,
            comparators: midnight_core::FileComparatorSnapshot::default(),
        },
    ))));
    let directory = presenter.panes[0].path.to_string_lossy().into_owned();
    let navigation = begin(&mut presenter, PaneId::Left, &directory);
    let source = test_root().join("文档.BACKUP.GZ");
    finish(
        &mut presenter,
        PaneId::Left,
        navigation,
        vec![Entry::new(EntryId(7), source.clone(), EntryKind::File)],
    );
    presenter.apply(Event::ArchiveAvailability(vec![
        ArchiveFormat::Gzip,
        ArchiveFormat::SevenZip,
    ]));
    assert!(presenter.open(
        PaneId::Left,
        presenter.panes[0].parent_offset(),
        &|command| {
            matches!(command, Command::ArchiveNavigate {
            action: ArchiveAction::Open { path, format: ArchiveFormat::SevenZip }, ..
        } if path == source)
        }
    ));
}

#[test]
fn retained_tree_root_archive_activation_uses_original_authority_without_provider_fallback() {
    let directory = test_root().join("archive tree activation");
    let mut p = Presenter::new(directory.clone(), directory.clone());
    let navigation = begin(&mut p, PaneId::Left, directory.to_str().unwrap());
    let source = directory.join("toolkit-0.2.2-linux-x86_64.tar.gz");
    finish(
        &mut p,
        PaneId::Left,
        navigation,
        vec![
            Entry::new(EntryId(42), directory.join("folder"), EntryKind::Directory),
            Entry::new(EntryId(11), source.clone(), EntryKind::File),
        ],
    );
    let root = TreeRootSnapshot {
        pane: PaneId::Left,
        navigation,
        entries: p.panes[0].entries.clone(),
        index: p.panes[0].index.clone(),
    };
    let identity = p.panes[0].row_identity(&root.entries[0]);
    p.disclose_tree(PaneId::Left, &identity, &|_| true);
    let publication = super::tree::publication(root.clone(), 1, true, false);
    let mut rows = publication.view.rows.to_vec();
    rows[1].entry = Entry::new(
        EntryId(11),
        directory.join("folder/nested.tar.gz"),
        EntryKind::File,
    );
    rows[1].disclosure = TreeDisclosure::None;
    rows[1].navigable = false;
    let mut file = root.entries[1].clone();
    file.id = EntryId(77);
    rows.push(TreeDisplayRow {
        id: TreeRowId(77),
        entry: file,
        parent: None,
        depth: 0,
        disclosure: TreeDisclosure::None,
        expanded: false,
        selectable: true,
        navigable: false,
        context_only: false,
        error: None,
        error_details: None,
        original_root_entry: Some(EntryId(11)),
        prefix_end: 0,
        search_match: false,
    });
    let view = Arc::new(
        TreeProjection::new(
            root,
            publication.view.stamp,
            publication.view.layout_revision,
            rows,
        )
        .unwrap(),
    );
    let selection = Arc::new(TreeSelectionSnapshot::from_bits(view.clone(), vec![0]).unwrap());
    let publication = TreePublication::new(view, SelectionRevision(0), selection).unwrap();
    p.apply_with_sender(
        Event::Tree(Box::new(TreeEvent::Published(publication))),
        &|_| true,
    );
    p.apply(Event::ArchiveAvailability(Vec::new()));
    assert!(!p.open(PaneId::Left, 2, &|_| panic!(
        "a descendant path cannot substitute for retained root authority"
    )));
    let commands = RefCell::new(Vec::new());
    assert!(p.open(PaneId::Left, 3, &|command| {
        commands.borrow_mut().push(command);
        true
    }));
    assert!(commands.borrow().iter().any(|command| matches!(command,
        Command::ArchiveNavigate { action: ArchiveAction::Open { path, format: ArchiveFormat::TarGzip }, .. }
            if path == &source
    )));
    assert!(
        !commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::OpenEntry { .. }))
    );
}

#[derive(Debug)]
struct ReopenedMount;
impl ArchiveMount for ReopenedMount {
    fn id(&self) -> u64 {
        43
    }
    fn list(&self, _: u64, _: &Cancellation) -> Result<Vec<ArchiveNode>, FsError> {
        panic!("UI performed listing")
    }
    fn read(&self, _: u64, _: u64, _: u32, _: &Cancellation) -> Result<Vec<u8>, FsError> {
        panic!("UI performed reading")
    }
    fn validate(&self) -> Result<(), FsError> {
        panic!("UI performed validation")
    }
}

/// `sample.zip/folder`, listed through the fixture's session (mount 42).
fn nested_archive_pane() -> Presenter {
    let mut p = archive_pane();
    let command = RefCell::new(None);
    assert!(p.open(PaneId::Left, 1, &|c| {
        *command.borrow_mut() = Some(c);
        true
    }));
    let Some(Command::ArchiveNavigate {
        action: ArchiveAction::List(location),
        navigation,
        ..
    }) = command.into_inner()
    else {
        panic!("folder listing");
    };
    let entries: Arc<[Entry]> = vec![node(5, "readme.txt", EntryKind::File)].into();
    p.apply(Event::ArchiveListed {
        pane: PaneId::Left,
        navigation,
        result: Ok(ArchiveListing {
            location,
            index: Arc::new(DirectoryIndex::from_entries(&entries)),
            entries,
        }),
    });
    assert_eq!(p.panes[0].archive.as_ref().unwrap().location.trail.len(), 2);
    p
}

/// What every request through a session gets after its watchdog stopped it.
fn stopped_session() -> FsError {
    FsError::from_io(
        "archive navigation",
        Path::new(""),
        io::Error::new(
            io::ErrorKind::TimedOut,
            "Archive worker made no progress for 20 seconds and was stopped; open the archive again",
        ),
    )
}

/// The current archive listing's result, applied as the application does.
fn listed(
    p: &mut Presenter,
    result: Result<ArchiveListing, FsError>,
    sent: &RefCell<Vec<Command>>,
) {
    let navigation = NavigationId(p.panes[0].generation);
    p.apply_with_sender(
        Event::ArchiveListed {
            pane: PaneId::Left,
            navigation,
            result,
        },
        &|command| {
            sent.borrow_mut().push(command);
            true
        },
    );
}

fn last_listing(sent: &RefCell<Vec<Command>>) -> ArchiveLocation {
    sent.borrow()
        .iter()
        .rev()
        .find_map(|command| match command {
            Command::ArchiveNavigate {
                action: ArchiveAction::List(location),
                ..
            } => Some(location.clone()),
            _ => None,
        })
        .expect("an archive listing")
}

#[test]
fn a_stopped_archive_session_is_reopened_and_backspace_still_leaves_the_archive() {
    let mut p = nested_archive_pane();
    let sent = RefCell::new(Vec::new());
    let send = |command| {
        sent.borrow_mut().push(command);
        true
    };
    // Backspace lists the parent through the session, which has been stopped.
    assert!(p.up(PaneId::Left, &send));
    assert_eq!(last_listing(&sent).mount_id(), Some(42));
    listed(&mut p, Err(stopped_session()), &sent);
    let archive = p.panes[0].archive.as_ref().unwrap();
    assert!(
        std::iter::once(&archive.location)
            .chain(history::archives(&p.panes[0].history))
            .all(|location| location.mount.is_none()),
        "the stopped session is never used again"
    );
    // The parent is listed again through a fresh session.
    let reopened = last_listing(&sent);
    assert!(reopened.mount.is_none());
    assert!(reopened.address.components.is_empty(), "the archive root");
    assert!(p.panes[0].loading);
    let entries: Arc<[Entry]> = vec![node(2, "folder", EntryKind::Directory)].into();
    listed(
        &mut p,
        Ok(ArchiveListing {
            location: ArchiveLocation {
                mount: Some(Arc::new(ReopenedMount)),
                directory: 1,
                trail: vec![(1, "sample.zip".into())],
                address: reopened.address,
            },
            index: Arc::new(DirectoryIndex::from_entries(&entries)),
            entries,
        }),
        &sent,
    );
    assert_eq!(
        p.panes[0].archive.as_ref().unwrap().location.mount_id(),
        Some(43)
    );
    assert!(p.panes[0].error.is_empty() && p.desktop.notice.is_none());
    // From the root, Backspace returns to the native folder, archive under the cursor.
    assert!(p.up(PaneId::Left, &send));
    assert!(
        sent.borrow()
            .iter()
            .any(|command| matches!(command, Command::Navigate { .. }))
    );
    assert_eq!(
        p.panes[0].pending.as_ref().unwrap().wanted_cursor.as_ref(),
        Some(&test_root().join("sample.zip"))
    );
}

#[test]
fn an_archive_that_cannot_be_reopened_returns_to_its_native_folder() {
    let mut p = nested_archive_pane();
    let sent = RefCell::new(Vec::new());
    assert!(p.up(PaneId::Left, &|command| {
        sent.borrow_mut().push(command);
        true
    }));
    listed(&mut p, Err(stopped_session()), &sent);
    assert!(last_listing(&sent).mount.is_none(), "re-opened once");
    listed(&mut p, Err(stopped_session()), &sent);
    // The panel leaves the archive with its file under the cursor and says why.
    let native = sent
        .borrow()
        .iter()
        .rev()
        .find_map(|command| match command {
            Command::Navigate { path, .. } => Some(path.clone()),
            _ => None,
        });
    assert_eq!(
        native,
        Some(test_root()),
        "the folder that contains the archive"
    );
    assert_eq!(
        p.panes[0].pending.as_ref().unwrap().wanted_cursor.as_ref(),
        Some(&test_root().join("sample.zip"))
    );
    let (title, body) = p.desktop.notice.clone().expect("a notice");
    assert_eq!(title, "Archive unavailable");
    assert!(body.contains("made no progress for 20 seconds"), "{body}");
    let archive = Entry::new(EntryId(9), test_root().join("sample.zip"), EntryKind::File);
    let navigation = NavigationId(p.panes[0].generation);
    finish(&mut p, PaneId::Left, navigation, vec![archive]);
    assert!(p.panes[0].archive.is_none() && !p.panes[0].loading);
    assert_eq!(p.panes[0].cursor, Some(EntryId(9)));
}

/// A re-open that the two-archive limit refuses is reported like any failed re-open: the
/// panel returns to the folder that contains the archive and offers nothing to close.
#[test]
fn a_reopen_refused_for_want_of_a_slot_is_reported_and_offers_nothing() {
    let mut p = nested_archive_pane();
    let sent = RefCell::new(Vec::new());
    assert!(p.up(PaneId::Left, &|command| {
        sent.borrow_mut().push(command);
        true
    }));
    listed(&mut p, Err(stopped_session()), &sent);
    let reopened = last_listing(&sent);
    assert!(reopened.mount.is_none(), "re-opened once");
    p.apply(Event::ArchiveSessionsFull {
        pane: PaneId::Left,
        navigation: NavigationId(p.panes[0].generation),
        sessions: ["sample.zip", "x.7z"]
            .into_iter()
            .zip([42, 77])
            .map(|(name, id)| ArchiveSession {
                id,
                container: test_root().join(name),
            })
            .collect(),
        retry: ArchiveAction::List(reopened),
    });
    let full = FsError::from_io(
        "open archive",
        &test_root().join("sample.zip"),
        io::Error::other("15 archives are already open; close one of them first"),
    );
    listed(&mut p, Err(full), &sent);
    let (title, body) = p.desktop.notice.clone().expect("a notice");
    assert_eq!(title, "Archive unavailable");
    assert!(body.contains("15 archives are already open"), "{body}");
    assert!(p.desktop.notice_choices.is_empty(), "nothing to choose");
    let native = sent
        .borrow()
        .iter()
        .rev()
        .find_map(|command| match command {
            Command::Navigate { path, .. } => Some(path.clone()),
            _ => None,
        });
    assert_eq!(native, Some(test_root()), "the panel leaves the archive");
}

#[test]
fn refresh_reopens_the_shown_folder_of_a_stopped_archive_session() {
    let mut p = nested_archive_pane();
    let sent = RefCell::new(Vec::new());
    assert!(p.refresh_location(PaneId::Left, &|command| {
        sent.borrow_mut().push(command);
        true
    }));
    assert_eq!(last_listing(&sent).mount_id(), Some(42));
    listed(&mut p, Err(stopped_session()), &sent);
    let reopened = last_listing(&sent);
    assert!(reopened.mount.is_none());
    assert_eq!(reopened.address.components, [b"folder".to_vec()]);
}

#[test]
fn a_cancelled_archive_listing_keeps_its_session() {
    let mut p = nested_archive_pane();
    assert!(p.up(PaneId::Left, &|_| true));
    let sent = RefCell::new(Vec::new());
    listed(
        &mut p,
        Err(FsError::from_io(
            "archive navigation",
            Path::new(""),
            io::ErrorKind::Interrupted.into(),
        )),
        &sent,
    );
    assert!(
        !sent
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::ArchiveNavigate { .. }))
    );
    assert_eq!(
        p.panes[0].archive.as_ref().unwrap().location.mount_id(),
        Some(42)
    );
}

#[test]
fn a_viewer_whose_archive_session_stopped_leaves_the_panel_usable() {
    let mut p = nested_archive_pane();
    p.viewer_plugins.startup_disabled = Some(Arc::from([]));
    p.panes[0].cursor = Some(p.panes[0].entries[0].id);
    p.panes[0].parent_cursor = false;
    let viewer = p.viewer_launch(PaneId::Left, false).unwrap();
    assert_eq!(viewer.archive.as_ref().unwrap().mount.id(), 42);
    // The viewer's read stalls, the watchdog stops the session and the viewer says so.
    p.report_viewer_error(stopped_session().to_string());
    let sent = RefCell::new(Vec::new());
    assert!(p.up(PaneId::Left, &|command| {
        sent.borrow_mut().push(command);
        true
    }));
    listed(&mut p, Err(stopped_session()), &sent);
    assert!(
        last_listing(&sent).mount.is_none(),
        "the panel opens a fresh session"
    );
    drop(viewer);
}

#[test]
fn a_refused_reopen_is_retried_and_its_cause_stays_visible() {
    let mut p = nested_archive_pane();
    assert!(p.up(PaneId::Left, &|_| true));
    let navigation = NavigationId(p.panes[0].generation);
    p.apply_with_sender(
        Event::ArchiveListed {
            pane: PaneId::Left,
            navigation,
            result: Err(stopped_session()),
        },
        &|_| false,
    );
    assert!(
        p.panes[0].error.contains("no progress"),
        "{}",
        p.panes[0].error
    );
    assert!(!p.panes[0].loading);
    let sent = RefCell::new(Vec::new());
    p.flush_selection(&|command| {
        sent.borrow_mut().push(command);
        true
    });
    assert!(last_listing(&sent).mount.is_none());
    assert!(p.panes[0].loading);
}
