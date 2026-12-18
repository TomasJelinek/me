//! Notify only visible rows whose retained thumbnail frame changed.
use crate::*;

/// Release mutable presenter borrows before calling: model listeners can read rows.
pub fn refresh_thumbnail_rows(window: &MainWindow, presenter: &Presenter, changed: &[String]) {
    if changed
        .iter()
        .any(|identity| identity.starts_with("conflict:"))
    {
        window.invoke_refresh_decision_windows();
    }
    if changed
        .iter()
        .any(|identity| identity.starts_with("command-icon:"))
    {
        user_command_presentation::refresh(window, presenter);
    }
    for (model, first, end) in [
        (
            window.get_left_rows(),
            window.get_left_visible_row_start(),
            window.get_left_visible_row_end(),
        ),
        (
            window.get_right_rows(),
            window.get_right_visible_row_start(),
            window.get_right_visible_row_end(),
        ),
    ] {
        if let Some(rows) = model.as_any().downcast_ref::<Rows>() {
            refresh_rows(
                rows,
                presenter,
                first.max(0) as usize,
                end.max(0) as usize,
                changed,
            );
        }
    }
}

fn refresh_rows(rows: &Rows, presenter: &Presenter, first: usize, end: usize, changed: &[String]) {
    let structure = rows.structure.get();
    if changed.is_empty() || structure != RowStructure::from_presenter(presenter, rows.pane) {
        return;
    }
    let source = presenter.preview_rows(rows.pane);
    let length = structure.length + structure.parent;
    for row in first.min(length)..end.min(length) {
        let Some(entry) = source.entry(row) else {
            continue;
        };
        let identity = source.key(rows.pane, entry);
        if changed.contains(&identity) {
            rows.notify.row_changed(row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use i_slint_core::model::{ModelChangeListener, ModelChangeListenerBox};
    use std::{pin::Pin, sync::Arc};

    #[derive(Default)]
    struct Changes {
        rows: RefCell<Vec<usize>>,
        resets: Cell<usize>,
    }
    impl ModelChangeListener for Changes {
        fn row_changed(self: Pin<&Self>, row: usize) {
            self.rows.borrow_mut().push(row);
        }
        fn row_added(self: Pin<&Self>, _: usize, _: usize) {
            panic!("thumbnail inserted rows");
        }
        fn row_removed(self: Pin<&Self>, _: usize, _: usize) {
            panic!("thumbnail removed rows");
        }
        fn reset(self: Pin<&Self>) {
            self.resets.set(self.resets.get() + 1);
        }
    }

    fn search_tiles() -> (Presenter, FindSessionId, std::path::PathBuf) {
        use crate::presenter::find::FindForm;
        let root = std::env::temp_dir().join("find-tiles");
        let mut p = Presenter::new(root.clone(), root.clone());
        p.preferences.values.panel_view_modes[0] = PanelViewMode::Detailed;
        p.preferences.values.thumbnails_network = false;
        p.panes[0].storage_kind = Some(StorageKind::LocalSsd);
        let id = p.create_find(PaneId::Left).unwrap();
        assert!(p.start_find(id, FindForm::default(), &|_| true));
        let results = [
            (root.join("a").join("雪.png"), EntryKind::File),
            (root.join("b"), EntryKind::Directory),
            (root.join("b").join("雪.png"), EntryKind::File),
        ]
        .into_iter()
        .zip(1..)
        .map(|((path, kind), number)| {
            Arc::new(FindResult {
                id: FindResultId(number),
                entry: FindEntry {
                    path,
                    kind,
                    metadata: EntryMetadata::default(),
                    identity: TransferIdentity {
                        device: 1,
                        object: [number as u8; 16],
                    },
                    revision: FindRevision([0; 6]),
                },
                duplicate_group: None,
                duplicate_group_size: 0,
                archive: None,
            })
        })
        .collect();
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
        assert_eq!(p.feed_find_results(id), Some(PaneId::Left));
        p.change_panel_view_mode(PaneId::Left, 2, &|_| true);
        (p, id, root)
    }

    #[test]
    fn result_tiles_follow_the_real_paths_visible_marks_and_network_policy() {
        let (mut p, id, root) = search_tiles();
        let side = PaneId::Left;
        assert_eq!(
            p.preferences.values.panel_view_modes[0],
            PanelViewMode::Detailed
        );
        p.feed_click(side, 0, true, false);
        let feed = p.feed(side).unwrap();
        let hover = feed.row_identity(&feed.entries[2]);
        let ranges = [(0, 3), (0, 0)];
        let tiles = p.thumbnail_targets(ranges, [&hover, ""]);
        assert_eq!(tiles.len(), 2);
        assert!(tiles[0].selected && !tiles[0].hovered);
        assert!(!tiles[1].selected && tiles[1].hovered);
        assert_ne!(tiles[0].identity, tiles[1].identity);
        for (tile, folder) in tiles.iter().zip(["a", "b"]) {
            assert_eq!(
                tile.content,
                ThumbnailContent::LocalOnly(root.join(folder).join("雪.png"))
            );
            assert!(
                !tile.confirmed_ssd,
                "a result cannot inherit the panel's disk"
            );
        }
        let visible = p.thumbnail_targets([(1, 3), (0, 0)], ["", ""]);
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].identity, tiles[1].identity);
        assert!(p.receive_thumbnail(&tiles[1].identity, 0, 2, 1, &[255; 8]));
        p.preferences.values.thumbnails_network = true;
        assert!(
            p.thumbnail_image(side, &p.feed(side).unwrap().entries[2])
                .is_none()
        );
        let allowed = p.thumbnail_targets(ranges, ["", ""]);
        assert_eq!(
            allowed[1].content,
            ThumbnailContent::Native(root.join("b").join("雪.png"))
        );
        assert!(!allowed[1].confirmed_ssd);
        assert!(!p.receive_thumbnail(&tiles[1].identity, 1, 2, 1, &[255; 8]));
        assert_eq!(p.feed_find_results(id), Some(side));
        p.change_panel_view_mode(side, 2, &|_| true);
        let replacement = p.thumbnail_targets(ranges, ["", ""]);
        assert_ne!(replacement[1].identity, allowed[1].identity);
        p.change_panel_view_mode(side, 1, &|_| true);
        assert!(p.thumbnail_targets(ranges, ["", ""]).is_empty());
    }

    #[test]
    fn result_frame_repaints_its_tile_without_a_parent_offset() {
        let (mut p, _, _) = search_tiles();
        let targets = p.thumbnail_targets([(0, 3), (0, 0)], ["", ""]);
        let presenter = Rc::new(RefCell::new(p));
        let rows = Rows::new(presenter.clone(), PaneId::Left);
        let changes = ModelChangeListenerBox::new(Changes::default());
        rows.model_tracker()
            .attach_peer(changes.as_ref().model_peer());
        assert_eq!(rows.row_count(), 3);
        assert!(
            presenter
                .borrow_mut()
                .receive_thumbnail(&targets[1].identity, 0, 2, 1, &[255; 8])
        );
        let changed = std::slice::from_ref(&targets[1].identity);
        refresh_rows(&rows, &presenter.borrow(), 0, 3, changed);
        assert_eq!(*changes.rows.borrow(), [2]);
        assert_eq!(rows.row_data(2).unwrap().icon.size().width, 2);
        presenter.borrow_mut().feed_close(PaneId::Left);
        refresh_rows(&rows, &presenter.borrow(), 0, 3, changed);
        assert_eq!(*changes.rows.borrow(), [2]);
        assert_eq!(changes.resets.get(), 0);
    }

    #[test]
    fn completed_frame_notifies_only_its_visible_row_and_stale_frame_notifies_nothing() {
        let root = std::env::current_dir().unwrap();
        let mut p = Presenter::new(root.clone(), root.clone());
        p.preferences.values.thumbnails_network = true;
        p.preferences.values.panel_view_modes = [PanelViewMode::Thumbnails; 2];
        let entries: Arc<[Entry]> = (0..4)
            .map(|i| Entry::new(EntryId(i), root.join(format!("{i}.png")), EntryKind::File))
            .collect();
        p.panes[0].index = Arc::new(DirectoryIndex::from_entries(&entries));
        p.panes[0].entries = entries;
        let offset = p.panes[0].parent_offset();
        let targets = p.thumbnail_targets([(offset, offset + 4), (0, 0)], ["", ""]);
        let presenter = Rc::new(RefCell::new(p));
        let rows = Rows::new(presenter.clone(), PaneId::Left);
        let changes = ModelChangeListenerBox::new(Changes::default());
        rows.model_tracker()
            .attach_peer(changes.as_ref().model_peer());

        assert!(
            presenter
                .borrow_mut()
                .receive_thumbnail(&targets[1].identity, 0, 2, 1, &[255; 8])
        );
        refresh_rows(
            &rows,
            &presenter.borrow(),
            0,
            offset + 4,
            std::slice::from_ref(&targets[1].identity),
        );
        assert_eq!(*changes.rows.borrow(), [offset + 1]);
        assert_eq!(changes.resets.get(), 0);
        assert_eq!(rows.row_data(offset + 1).unwrap().icon.size().width, 2);

        changes.rows.borrow_mut().clear();
        refresh_rows(&rows, &presenter.borrow(), 0, offset + 4, &[]);
        assert!(
            changes.rows.borrow().is_empty(),
            "viewport scheduling alone must not repaint rows"
        );
        refresh_rows(
            &rows,
            &presenter.borrow(),
            offset + 2,
            offset + 4,
            std::slice::from_ref(&targets[1].identity),
        );
        assert!(
            changes.rows.borrow().is_empty(),
            "offscreen image is retained without repainting another row"
        );
        presenter.borrow_mut().panes[0].generation += 1;
        refresh_rows(
            &rows,
            &presenter.borrow(),
            0,
            offset + 4,
            std::slice::from_ref(&targets[1].identity),
        );
        assert!(changes.rows.borrow().is_empty());
        assert_eq!(
            changes.resets.get(),
            0,
            "a thumbnail completion cannot reset listing identities"
        );
    }
}
