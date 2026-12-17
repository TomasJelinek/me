use super::*;

fn loaded() -> Presenter {
    let mut presenter = Presenter::new("left".into(), "right".into());
    presenter.viewer_plugins.startup_disabled = Some(Arc::from([]));
    presenter.comparators.accepted = Some(FileComparatorSnapshot::default());
    for pane in &mut presenter.panes {
        pane.entries = vec![
            Entry::new(EntryId(0), pane.path.join("one"), EntryKind::File),
            Entry::new(EntryId(1), pane.path.join("two"), EntryKind::File),
            Entry::new(EntryId(2), pane.path.join("three"), EntryKind::File),
        ]
        .into();
        pane.index = Arc::new(DirectoryIndex::from_entries(&pane.entries));
        pane.cursor = Some(EntryId(0));
    }
    presenter
}

#[test]
fn conflict_comparison_uses_the_pending_pair_and_rejects_stale_or_virtual_inputs() {
    let mut p = loaded();
    let source = std::env::temp_dir().join("source").join("文档\u{202e}.txt");
    let target = std::env::temp_dir().join("target").join("report.txt");
    let file = |path: &Path| MutationItem {
        path: path.to_owned(),
        kind: EntryKind::File,
        metadata: EntryMetadata::default(),
    };
    p.copies.conflicts.push(Arc::new(CopyConflict {
        id: OperationId(42),
        version: 3,
        source: file(&source),
        target: file(&target),
        destination: target.clone(),
        can_replace: false,
        can_merge: false,
    }));
    let token = "copy:42:3";
    let launch = p.conflict_compare_launch(token).unwrap();
    assert!(matches!(&launch.sources[..],
        [FileCompareSource::Focused(a), FileCompareSource::Focused(b)]
        if a == &source && b == &target));
    assert_eq!(p.active_copy_decision(), Some((OperationId(42), 3)));
    assert!(p.conflict_compare_launch("copy:42:2").is_err());
    Arc::make_mut(&mut p.copies.conflicts[0]).source.path = "archive-member.txt".into();
    assert!(p.conflict_compare_launch(token).is_err());
    Arc::make_mut(&mut p.copies.conflicts[0]).source = file(&source);
    p.defer_copy_decision(token);
    assert!(p.conflict_compare_launch(token).is_err());
}

#[derive(Debug)]
struct CompareArchive;

impl ArchiveMount for CompareArchive {
    fn id(&self) -> u64 {
        42
    }

    fn list(&self, _: u64, _: &Cancellation) -> Result<Vec<ArchiveNode>, FsError> {
        panic!("presentation must not list the archive")
    }

    fn read(&self, _: u64, _: u64, _: u32, _: &Cancellation) -> Result<Vec<u8>, FsError> {
        panic!("presentation must not read the archive")
    }

    fn validate(&self) -> Result<(), FsError> {
        panic!("presentation must not validate the archive")
    }
}

fn open_archive(presenter: &mut Presenter, id: PaneId) {
    let pane = &mut presenter.panes[id.index()];
    let address = ArchiveAddress {
        provider: "midnight.archive".into(),
        format: None,
        container: std::env::temp_dir().join(&pane.path).join("example.zip"),
        source_version: vec![1],
        components: Vec::new(),
        nested: Vec::new(),
    };
    let mut archive = archives::ArchivePane::unavailable(address, pane.path.clone());
    archive.location.mount = Some(Arc::new(CompareArchive));
    archive.location.directory = 1;
    pane.archive = Some(archive);
    pane.entries = [("one", 2), ("two", 3)]
        .into_iter()
        .map(|(name, entry)| {
            Entry::from_archive(ArchiveNode {
                modified: None,
                id: VirtualEntryId { mount: 42, entry },
                parent: 1,
                raw_name: name.as_bytes().into(),
                display_name: name.into(),
                kind: EntryKind::File,
                size: Some(5),
                readable: true,
                unix_mode: None,
                windows_attributes: None,
                access: Default::default(),
            })
        })
        .collect::<Vec<_>>()
        .into();
    pane.index = Arc::new(DirectoryIndex::from_entries(&pane.entries));
    pane.cursor = Some(EntryId(2));
    pane.parent_cursor = false;
}

#[test]
fn two_archive_marks_supply_both_comparison_inputs() {
    let mut presenter = loaded();
    open_archive(&mut presenter, PaneId::Left);
    presenter.panes[0].archive.as_mut().unwrap().selected =
        Arc::new(HashSet::from([EntryId(2), EntryId(3)]));
    let launch = presenter.file_compare_launch(PaneId::Left).unwrap();
    let pane = &presenter.panes[0];
    let archive = pane.archive.as_ref().unwrap();
    assert!(matches!(
        &launch.sources[..],
        [FileCompareSource::ArchiveSelected { folder, selection, entries, .. }]
        if Arc::ptr_eq(&folder.mount, archive.location.mount.as_ref().unwrap())
            && Arc::ptr_eq(selection, &archive.selected)
            && Arc::ptr_eq(entries, &pane.entries)
    ));
}

#[test]
fn captures_focused_archive_member_and_visible_same_name_counterpart() {
    let mut presenter = loaded();
    open_archive(&mut presenter, PaneId::Left);
    open_archive(&mut presenter, PaneId::Right);
    presenter.panes[1].cursor = Some(EntryId(3));
    let launch = presenter.file_compare_launch(PaneId::Left).unwrap();
    assert!(matches!(
        &launch.sources[..],
        [FileCompareSource::ArchiveMember(member), FileCompareSource::ArchiveSameName { entries, view, visible: None, .. }]
        if member.node.id.entry == 2 && member.folder.source_version == [1]
            && Arc::ptr_eq(entries, &presenter.panes[1].entries)
            && Arc::ptr_eq(view, presenter.panes[1].display_index())
    ));

    presenter.panes[1].archive.as_mut().unwrap().selected = Arc::new(HashSet::from([EntryId(3)]));
    assert!(matches!(
        presenter.file_compare_launch(PaneId::Left).unwrap().sources[1],
        FileCompareSource::ArchiveSelected { .. }
    ));
    presenter.panes[1]
        .archive
        .as_mut()
        .unwrap()
        .selection_pending = true;
    assert!(matches!(
        presenter.file_compare_launch(PaneId::Left).unwrap().sources[1],
        FileCompareSource::Unspecified
    ));
}

#[test]
fn captures_right_active_same_name_or_two_active_selections_without_expanding_them() {
    let mut presenter = loaded();
    let launch = presenter.file_compare_launch(PaneId::Right).unwrap();
    assert!(
        matches!(&launch.sources[..], [FileCompareSource::SameName { directory, .. }, FileCompareSource::Listed { path: right, entries, view }] if directory == Path::new("left") && right == Path::new("right/one") && Arc::ptr_eq(entries, &presenter.panes[1].entries) && Arc::ptr_eq(view, presenter.panes[1].display_index()))
    );
    let pane = &mut presenter.panes[1];
    pane.selected = Arc::new(SelectionSnapshot::from_bits(pane.index.clone(), vec![3]).unwrap());
    let launch = presenter.file_compare_launch(PaneId::Right).unwrap();
    assert!(
        matches!(&launch.sources[..], [FileCompareSource::Selected { selection, .. }] if Arc::ptr_eq(selection, &presenter.panes[1].selected))
    );
    assert!(matches!(
        presenter.file_compare_launch(PaneId::Left).unwrap().sources[1],
        FileCompareSource::Unspecified
    ));
}

#[test]
fn pending_and_ambiguous_selection_offer_manual_choice_without_guessing() {
    let mut presenter = loaded();
    presenter.panes[0].selection_revision = SelectionRevision(1);
    assert!(matches!(
        presenter.file_compare_launch(PaneId::Left).unwrap().sources[0],
        FileCompareSource::Unspecified
    ));
    presenter.panes[0].selection_applied = SelectionRevision(1);
    let pane = &mut presenter.panes[0];
    pane.selected = Arc::new(SelectionSnapshot::from_bits(pane.index.clone(), vec![7]).unwrap());
    assert!(matches!(
        presenter.file_compare_launch(PaneId::Left).unwrap().sources[0],
        FileCompareSource::Unspecified
    ));
}

#[test]
fn ambiguous_active_selection_preserves_explicit_opposite_file() {
    for active in [PaneId::Left, PaneId::Right] {
        let mut presenter = loaded();
        for (index, pane) in presenter.panes.iter_mut().enumerate() {
            pane.selected = Arc::new(
                SelectionSnapshot::from_bits(
                    pane.index.clone(),
                    vec![if index == active.index() { 7 } else { 1 }],
                )
                .unwrap(),
            );
        }
        let launch = presenter.file_compare_launch(active).unwrap();
        assert!(matches!(
            launch.sources[active.index()],
            FileCompareSource::Unspecified
        ));
        assert!(
            matches!(&launch.sources[1-active.index()], FileCompareSource::Selected { selection, .. } if selection.len() == 1)
        );
    }
}

#[test]
fn same_name_capture_ignores_opposite_cursor_and_keeps_the_active_source() {
    let mut presenter = loaded();
    presenter.panes[1].cursor = Some(EntryId(2));
    let launch = presenter.file_compare_launch(PaneId::Left).unwrap();
    assert!(
        matches!(&launch.sources[0], FileCompareSource::Listed { path, .. } if path == Path::new("left/one"))
    );
    assert!(
        matches!(&launch.sources[1], FileCompareSource::SameName { directory, entries, view } if directory == Path::new("right") && Arc::ptr_eq(entries, &presenter.panes[1].entries) && Arc::ptr_eq(view, presenter.panes[1].display_index()))
    );
}

#[test]
fn same_name_capture_preserves_one_active_selection_and_explicit_opposite_selection() {
    let mut presenter = loaded();
    let active = &mut presenter.panes[0];
    active.selected =
        Arc::new(SelectionSnapshot::from_bits(active.index.clone(), vec![2]).unwrap());
    let launch = presenter.file_compare_launch(PaneId::Left).unwrap();
    assert!(
        matches!(&launch.sources[0], FileCompareSource::Selected { selection, .. } if Arc::ptr_eq(selection, &presenter.panes[0].selected))
    );
    assert!(matches!(
        &launch.sources[1],
        FileCompareSource::SameName { .. }
    ));
    let opposite = &mut presenter.panes[1];
    opposite.selected =
        Arc::new(SelectionSnapshot::from_bits(opposite.index.clone(), vec![4]).unwrap());
    let launch = presenter.file_compare_launch(PaneId::Left).unwrap();
    assert!(
        matches!(&launch.sources[1], FileCompareSource::Selected { selection, .. } if Arc::ptr_eq(selection, &presenter.panes[1].selected))
    );
}

#[test]
fn same_name_capture_does_not_require_an_opposite_cursor_but_requires_a_ready_view() {
    let mut presenter = loaded();
    presenter.panes[1].cursor = None;
    presenter.panes[1].parent_cursor = true;
    assert!(matches!(
        presenter.file_compare_launch(PaneId::Left).unwrap().sources[1],
        FileCompareSource::SameName { .. }
    ));
    presenter.panes[1].loading = true;
    assert!(matches!(
        presenter.file_compare_launch(PaneId::Left).unwrap().sources[1],
        FileCompareSource::Unspecified
    ));
    presenter.panes[1].loading = false;
    presenter.panes[1].search.panel_filter.enabled = true;
    assert!(matches!(
        presenter.file_compare_launch(PaneId::Left).unwrap().sources[1],
        FileCompareSource::Unspecified
    ));
    presenter.panes[1].search.panel_filter.enabled = false;
    presenter.panes[1].selection_rebase_pending = true;
    assert!(matches!(
        presenter.file_compare_launch(PaneId::Left).unwrap().sources[1],
        FileCompareSource::Unspecified
    ));
}

#[test]
fn explicit_opposite_selection_and_active_selection_do_not_require_cursors() {
    let mut presenter = loaded();
    for (index, pane) in presenter.panes.iter_mut().enumerate() {
        pane.cursor = None;
        pane.parent_cursor = true;
        pane.selected =
            Arc::new(SelectionSnapshot::from_bits(pane.index.clone(), vec![1 << index]).unwrap());
    }
    let launch = presenter.file_compare_launch(PaneId::Right).unwrap();
    assert!(
        matches!(&launch.sources[..], [FileCompareSource::Selected { selection: left, .. }, FileCompareSource::Selected { selection: right, .. }] if Arc::ptr_eq(left, &presenter.panes[0].selected) && Arc::ptr_eq(right, &presenter.panes[1].selected))
    );
}

#[test]
fn parent_directory_and_missing_cursor_offer_manual_file_choice() {
    let mut presenter = loaded();
    for state in 0..3 {
        presenter.panes[0].parent_cursor = state == 0;
        presenter.panes[0].cursor = (state != 1).then_some(EntryId(0));
        if state == 2 {
            Arc::make_mut(&mut presenter.panes[0].entries)[0].kind = EntryKind::Directory;
        }
        assert!(matches!(
            presenter.file_compare_launch(PaneId::Left).unwrap().sources[0],
            FileCompareSource::Unspecified
        ));
    }
}

#[test]
fn file_choice_waits_for_disabled_plugin_preferences() {
    let mut presenter = loaded();
    presenter.viewer_plugins.startup_disabled = None;
    assert!(presenter.file_compare_launch(PaneId::Left).is_err());
}

#[test]
fn network_discovery_never_supplies_native_counterpart_directory_or_old_selection() {
    let mut presenter = loaded();
    let pane = &mut presenter.panes[1];
    pane.network = Some(network_neighborhood::NetworkPane::restored(
        NetworkAddress {
            provider: "network.test".into(),
            opaque: Arc::from([1]),
            display: "Server".into(),
        },
        pane.path.clone(),
    ));
    for selected in [false, true] {
        if selected {
            let pane = &mut presenter.panes[1];
            pane.selected =
                Arc::new(SelectionSnapshot::from_bits(pane.index.clone(), vec![1]).unwrap());
        }
        let launch = presenter.file_compare_launch(PaneId::Left).unwrap();
        assert!(matches!(launch.sources[1], FileCompareSource::Unspecified));
    }
}

fn tree_files(presenter: &mut Presenter, id: PaneId, bits: u64) -> Arc<TreeProjection> {
    let pane = &mut presenter.panes[id.index()];
    pane.path = std::env::temp_dir().join(if id == PaneId::Left { "left" } else { "right" });
    let entries: Arc<[Entry]> = if pane.archive.is_some() {
        pane.entries.clone()
    } else {
        ["one", "two", "three", "folder"]
            .iter()
            .enumerate()
            .map(|(index, name)| {
                Entry::new(
                    EntryId(index as u64),
                    pane.path.join(name),
                    if index == 3 {
                        EntryKind::Directory
                    } else {
                        EntryKind::File
                    },
                )
            })
            .collect::<Vec<_>>()
            .into()
    };
    let root = TreeRootSnapshot {
        pane: id,
        navigation: NavigationId(pane.generation),
        index: Arc::new(DirectoryIndex::from_entries(&entries)),
        entries,
    };
    let mut rows: Vec<_> = root
        .entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let mut displayed = entry.clone();
            displayed.id = EntryId(index as u64 + 100);
            TreeDisplayRow {
                id: TreeRowId(index as u64 + 10),
                entry: displayed,
                parent: None,
                depth: 0,
                disclosure: if index == 3 {
                    TreeDisclosure::Expanded
                } else {
                    TreeDisclosure::None
                },
                expanded: index == 3,
                selectable: true,
                navigable: index == 3,
                context_only: false,
                error: None,
                error_details: None,
                original_root_entry: Some(entry.id),
                prefix_end: 0,
                search_match: false,
            }
        })
        .collect();
    if pane.archive.is_none() {
        rows.push(TreeDisplayRow {
            id: TreeRowId(14),
            entry: Entry::new(
                EntryId(104),
                pane.path.join("folder/child"),
                EntryKind::Directory,
            ),
            parent: Some(TreeRowId(13)),
            depth: 1,
            disclosure: TreeDisclosure::Collapsed,
            expanded: false,
            selectable: true,
            navigable: true,
            context_only: false,
            error: None,
            error_details: None,
            original_root_entry: None,
            prefix_end: 0,
            search_match: false,
        });
    }
    let view = Arc::new(
        TreeProjection::new(
            root,
            TreeViewStamp {
                pane: id,
                navigation: NavigationId(pane.generation),
                session: TreeSessionId(1),
                revision: TreeRevision(1),
            },
            TreeLayoutRevision(1),
            rows,
        )
        .unwrap(),
    );
    pane.tree.publication = Some(
        TreePublication::new(
            view.clone(),
            SelectionRevision(0),
            Arc::new(TreeSelectionSnapshot::from_bits(view.clone(), vec![bits]).unwrap()),
        )
        .unwrap(),
    );
    pane.cursor = Some(EntryId(100));
    pane.parent_cursor = false;
    view
}

#[test]
fn adopted_archive_tree_uses_virtual_root_aliases_for_comparison() {
    let mut presenter = loaded();
    open_archive(&mut presenter, PaneId::Left);
    let view = tree_files(&mut presenter, PaneId::Left, 3);
    assert_eq!(
        view.index.comparison_root_files.as_ref(),
        &[EntryId(2), EntryId(3)]
    );
    let launch = presenter.file_compare_launch(PaneId::Left).unwrap();
    assert!(matches!(
        &launch.sources[..],
        [FileCompareSource::ArchiveMember(first), FileCompareSource::ArchiveMember(second)]
        if first.node.id.entry == 2 && second.node.id.entry == 3
    ));

    let view = tree_files(&mut presenter, PaneId::Left, 0);
    let launch = presenter.file_compare_launch(PaneId::Right).unwrap();
    assert!(matches!(
        &launch.sources[0],
        FileCompareSource::ArchiveSameName { visible: Some(visible), .. }
        if Arc::ptr_eq(visible, &view.index.comparison_root_files)
    ));
}

#[test]
fn adopted_tree_file_comparison_uses_exact_root_aliases_and_two_selected_order() {
    let mut presenter = loaded();
    let view = tree_files(&mut presenter, PaneId::Left, 3);
    // The old flat identities deliberately differ from the current backend root actions.
    let launch = presenter.file_compare_launch(PaneId::Left).unwrap();
    assert!(
        matches!(&launch.sources[..], [FileCompareSource::Focused(a), FileCompareSource::Focused(b)]
        if a == &view.root_actions.entries[0].path && b == &view.root_actions.entries[1].path)
    );
    let view = tree_files(&mut presenter, PaneId::Left, 0);
    let other = tree_files(&mut presenter, PaneId::Right, 0);
    let launch = presenter.file_compare_launch(PaneId::Left).unwrap();
    assert!(
        matches!(&launch.sources[0], FileCompareSource::Focused(path) if path == &view.root_actions.entries[0].path)
    );
    assert!(
        matches!(&launch.sources[1], FileCompareSource::RootSameName { entries, visible, .. }
        if Arc::ptr_eq(entries, &other.root_actions.entries) && Arc::ptr_eq(visible, &other.index.comparison_root_files))
    );
}

#[test]
fn adopted_tree_comparison_refuses_marked_folders_ambiguous_or_unsettled_selection() {
    let mut presenter = loaded();
    for bits in [8, 16, 17, 7] {
        tree_files(&mut presenter, PaneId::Left, bits);
        assert!(matches!(
            presenter.file_compare_launch(PaneId::Left).unwrap().sources[0],
            FileCompareSource::Unspecified
        ));
    }
    tree_files(&mut presenter, PaneId::Left, 1);
    presenter.panes[0].tree.revision = SelectionRevision(1);
    assert!(matches!(
        presenter.file_compare_launch(PaneId::Left).unwrap().sources[0],
        FileCompareSource::Unspecified
    ));
    presenter.panes[0].tree.resolved = SelectionRevision(1);
    presenter.panes[0].tree.preview.push((
        SelectionRevision(1),
        TreeSelectionAction::Toggle(TreeRowId(10)),
    ));
    assert!(matches!(
        presenter.file_compare_launch(PaneId::Left).unwrap().sources[0],
        FileCompareSource::Unspecified
    ));
}

#[test]
fn adopted_tree_comparison_refuses_errored_root_file_and_parent_focus() {
    let mut presenter = loaded();
    let old = tree_files(&mut presenter, PaneId::Left, 0);
    presenter.panes[0].parent_cursor = true;
    assert!(matches!(
        presenter.file_compare_launch(PaneId::Left).unwrap().sources[0],
        FileCompareSource::Unspecified
    ));
    presenter.panes[0].parent_cursor = false;
    let mut rows = old.rows.to_vec();
    rows[0].error = Some("unavailable".into());
    let view = Arc::new(
        TreeProjection::new(old.root.clone(), old.stamp, old.layout_revision, rows).unwrap(),
    );
    presenter.panes[0].tree.publication = Some(
        TreePublication::new(
            view.clone(),
            SelectionRevision(0),
            Arc::new(TreeSelectionSnapshot::from_bits(view.clone(), vec![1]).unwrap()),
        )
        .unwrap(),
    );
    assert!(matches!(
        presenter.file_compare_launch(PaneId::Left).unwrap().sources[0],
        FileCompareSource::Unspecified
    ));
    assert!(!view.index.comparison_root_files.contains(&EntryId(0)));
}

fn feed_action_fixture(p: &mut Presenter, pane: PaneId, paths: &[PathBuf]) {
    let id = p.create_find(pane).unwrap();
    let session = p.finds.sessions.get_mut(&id).unwrap();
    session.results = paths
        .iter()
        .enumerate()
        .map(|(row, path)| {
            Arc::new(FindResult {
                id: FindResultId(row as u64 + 1),
                entry: FindEntry {
                    path: path.clone(),
                    kind: EntryKind::File,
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
    p.feed_find_results(id).unwrap();
}

#[test]
fn fed_compare_captures_two_marked_results_without_the_hidden_panel_selection() {
    let root = std::env::temp_dir();
    let paths = [root.join("found/a.txt"), root.join("elsewhere/b.txt")];
    let mut p = loaded();
    feed_action_fixture(&mut p, PaneId::Left, &paths);
    p.feed_click(PaneId::Left, 0, true, false);
    p.feed_click(PaneId::Left, 1, true, false);
    let launch = p
        .file_compare_launch(PaneId::Left)
        .expect("Compare marked results");
    let [
        FileCompareSource::Selected {
            entries, selection, ..
        },
    ] = launch.sources.as_slice()
    else {
        panic!()
    };
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>(),
        paths
    );
    assert_eq!(selection.len(), 2);
    assert!(selection.contains_path(&paths[0]));
    assert!(selection.contains_path(&paths[1]));
    p.feed_close(PaneId::Left);
    p.panes[0].entries = Arc::from([]);
    assert_eq!(entries[1].path, paths[1]);
}

#[test]
fn fed_compare_uses_one_result_per_feed_and_preserves_normal_same_name_counterparts() {
    let root = std::env::temp_dir();
    let left = root.join("found-left/文档.txt");
    let right = root.join("found-right/文档.txt");
    for other_is_feed in [false, true] {
        let mut p = loaded();
        feed_action_fixture(&mut p, PaneId::Left, std::slice::from_ref(&left));
        if other_is_feed {
            feed_action_fixture(&mut p, PaneId::Right, std::slice::from_ref(&right));
        }
        let launch = p
            .file_compare_launch(PaneId::Left)
            .expect("Compare results across panes");
        assert!(matches!(&launch.sources[0], FileCompareSource::Focused(path) if path == &left));
        if other_is_feed {
            assert!(
                matches!(&launch.sources[1], FileCompareSource::Focused(path) if path == &right)
            );
        } else {
            assert!(
                matches!(&launch.sources[1], FileCompareSource::SameName { directory, .. } if directory == Path::new("right"))
            );
        }
    }
}
