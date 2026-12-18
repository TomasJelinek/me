//! On-demand native metadata for the visible rows of the current Detailed panel.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Scope {
    navigation: NavigationId,
    tree: Option<TreeViewStamp>,
    creation_time: bool,
    link_target: bool,
}

struct Pending {
    request: DesktopRequestId,
    entries: Vec<EntryId>,
}

#[derive(Default)]
pub(super) struct State {
    scope: Option<Scope>,
    pending: Option<Pending>,
    values: HashMap<EntryId, DetailedColumnMetadata>,
}

impl Presenter {
    fn detailed_columns_scope(&self, pane: PaneId) -> Option<Scope> {
        let panel = &self.panes[pane.index()];
        let values = &self.preferences.values;
        if self.feed(pane).is_some()
            || self.operations.closing
            || !(values.show_creation_time_column || values.show_link_target_column)
            || values.panel_view_modes[pane.index()] != PanelViewMode::Detailed
            || panel.loading
            || !panel.native_capabilities()
        {
            return None;
        }
        let navigation = panel
            .successful_generation
            .filter(|navigation| navigation.0 == panel.generation)?;
        Some(Scope {
            navigation,
            tree: panel.tree_view().map(|view| view.stamp),
            creation_time: values.show_creation_time_column,
            link_target: values.show_link_target_column,
        })
    }

    pub(super) fn flush_detailed_columns(&mut self, send: &dyn Fn(Command) -> bool) {
        for pane in [PaneId::Left, PaneId::Right] {
            let scope = self.detailed_columns_scope(pane);
            let columns = &mut self.detailed_columns[pane.index()];
            if columns.scope != scope {
                if let Some(previous) = columns.scope.filter(|_| scope.is_none())
                    && let Some(pending) = &columns.pending
                {
                    send(Command::ReadDetailedColumnMetadata {
                        request: pending.request,
                        pane,
                        navigation: previous.navigation,
                        creation_time: false,
                        targets: Vec::new(),
                    });
                }
                self.retired.push(Box::new(std::mem::take(columns)));
                columns.scope = scope;
            }
            let Some(scope) = scope.filter(|_| columns.pending.is_none()) else {
                continue;
            };
            let panel = &self.panes[pane.index()];
            if !panel.rows_settled() {
                continue;
            }
            let (first, end) = panel.tree.viewport;
            let offset = panel.parent_offset();
            let rows =
                first.saturating_sub(offset)..end.saturating_sub(offset).min(panel.display_len());
            let (entries, targets): (Vec<_>, Vec<_>) = rows
                .filter_map(|row| {
                    let entry = panel.display_entry(row)?;
                    let path = entry.native_path()?;
                    let link_target = scope.link_target
                        && matches!(entry.kind, EntryKind::DirectoryLink | EntryKind::Symlink);
                    if columns.values.contains_key(&entry.id)
                        || !path.starts_with(&panel.path)
                        || path == panel.path.as_path()
                        || !(scope.creation_time || link_target)
                    {
                        return None;
                    }
                    Some((
                        entry.id,
                        DetailedColumnTarget {
                            path: path.to_owned(),
                            link_target,
                        },
                    ))
                })
                .take(MAX_DETAILED_COLUMN_TARGETS)
                .unzip();
            if entries.is_empty() {
                continue;
            }
            let request = self.desktop.request();
            if send(Command::ReadDetailedColumnMetadata {
                request,
                pane,
                navigation: scope.navigation,
                creation_time: scope.creation_time,
                targets,
            }) {
                columns.pending = Some(Pending { request, entries });
            }
        }
    }

    pub(super) fn apply_detailed_columns(
        &mut self,
        request: DesktopRequestId,
        pane: PaneId,
        navigation: NavigationId,
        values: Vec<DetailedColumnMetadata>,
    ) {
        let scope = self.detailed_columns_scope(pane);
        let columns = &mut self.detailed_columns[pane.index()];
        let pending = match columns.pending.take() {
            Some(pending) if pending.request == request => pending,
            pending => {
                columns.pending = pending;
                self.retired.push(Box::new(values));
                return;
            }
        };
        if scope != columns.scope
            || scope.is_none_or(|scope| navigation != scope.navigation)
            || pending.entries.len() != values.len()
        {
            self.retired.push(Box::new(values));
            return;
        }
        let panel = &self.panes[pane.index()];
        let (first, end) = panel.tree.viewport;
        let visible_rows = end.saturating_sub(first).min(panel.display_len());
        // Retain enough results to finish filling even a viewport that spans
        // several requests. Scrolling can leave a bounded surplus in the cache.
        let capacity = visible_rows.max(MAX_DETAILED_COLUMN_TARGETS * 2);
        if columns.values.len() + values.len() > capacity {
            self.retired
                .push(Box::new(std::mem::take(&mut columns.values)));
        }
        columns
            .values
            .extend(pending.entries.into_iter().zip(values));
    }

    pub(crate) fn detailed_column_metadata(
        &self,
        pane: PaneId,
        entry: EntryId,
    ) -> Option<&DetailedColumnMetadata> {
        let columns = &self.detailed_columns[pane.index()];
        let scope = self.detailed_columns_scope(pane)?;
        if columns.scope != Some(scope) {
            return None;
        }
        columns.values.get(&entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, time::UNIX_EPOCH};

    #[test]
    fn fills_a_viewport_larger_than_two_metadata_batches() {
        let root = std::env::current_dir().unwrap();
        let mut presenter = Presenter::new(root.clone(), root.clone());
        let pane = PaneId::Left;
        let navigation = NavigationId(1);
        let count = 2 * MAX_DETAILED_COLUMN_TARGETS + 1;
        let panel = &mut presenter.panes[pane.index()];
        panel.generation = navigation.0;
        panel.successful_generation = Some(navigation);
        panel.entries = (0..count)
            .map(|row| {
                Entry::new(
                    EntryId(row as u64),
                    root.join(row.to_string()),
                    EntryKind::File,
                )
            })
            .collect();
        let offset = panel.parent_offset();
        panel.set_tree_viewport((offset, offset + count));
        presenter.preferences.values.show_creation_time_column = true;

        for size in [MAX_DETAILED_COLUMN_TARGETS, MAX_DETAILED_COLUMN_TARGETS, 1] {
            let command = RefCell::new(None);
            presenter.flush_detailed_columns(&|request| {
                command.replace(Some(request));
                true
            });
            let Some(Command::ReadDetailedColumnMetadata {
                request, targets, ..
            }) = command.into_inner()
            else {
                panic!("displayed rows still need metadata");
            };
            assert_eq!(targets.len(), size);
            presenter.apply_detailed_columns(
                request,
                pane,
                navigation,
                vec![DetailedColumnMetadata::default(); size],
            );
        }
        presenter.flush_detailed_columns(&|_| panic!("all visible rows already have results"));
        assert!(
            presenter
                .detailed_column_metadata(pane, EntryId(0))
                .is_some()
        );
        assert!(
            presenter
                .detailed_column_metadata(pane, EntryId(count as u64 - 1))
                .is_some()
        );
    }

    #[test]
    fn only_current_visible_entries_request_and_keep_optional_metadata() {
        let root = std::env::current_dir().unwrap();
        let mut presenter = Presenter::new(root.clone(), root.clone());
        let pane = PaneId::Left;
        let navigation = NavigationId(1);
        let panel = &mut presenter.panes[pane.index()];
        panel.generation = navigation.0;
        panel.successful_generation = Some(navigation);
        panel.entries = Arc::from([
            Entry::new(EntryId(1), root.join("hidden.txt"), EntryKind::File),
            Entry::new(EntryId(2), root.join("visible.lnk"), EntryKind::Symlink),
        ]);
        let offset = panel.parent_offset();
        panel.set_tree_viewport((offset + 1, offset + 2));

        presenter.flush_detailed_columns(&|_| panic!("columns default to hidden"));
        presenter.preferences.values.show_creation_time_column = true;
        presenter.preferences.values.show_link_target_column = true;
        let command = RefCell::new(None);
        presenter.flush_detailed_columns(&|request| {
            command.replace(Some(request));
            true
        });
        let Some(Command::ReadDetailedColumnMetadata {
            request,
            pane: requested_pane,
            navigation: requested_navigation,
            creation_time,
            targets,
        }) = command.into_inner()
        else {
            panic!("visible metadata request expected");
        };
        assert_eq!((requested_pane, requested_navigation), (pane, navigation));
        assert!(creation_time);
        assert_eq!(
            targets,
            [DetailedColumnTarget {
                path: root.join("visible.lnk"),
                link_target: true
            }]
        );
        presenter.flush_detailed_columns(&|_| panic!("the request is still pending"));

        let metadata = DetailedColumnMetadata {
            created: Some(UNIX_EPOCH),
            link_target: Some("hidden.txt".into()),
            ..Default::default()
        };
        presenter.apply_detailed_columns(request, pane, navigation, vec![metadata.clone()]);
        assert_eq!(
            presenter.detailed_column_metadata(pane, EntryId(2)),
            Some(&metadata)
        );
        assert!(
            presenter
                .detailed_column_metadata(pane, EntryId(1))
                .is_none()
        );
        presenter.flush_detailed_columns(&|_| panic!("reused the visible result"));

        presenter.panes[pane.index()].generation = 2;
        assert!(
            presenter
                .detailed_column_metadata(pane, EntryId(2))
                .is_none()
        );
        presenter.flush_detailed_columns(&|_| panic!("wait for the new listing"));
        presenter.apply_detailed_columns(request, pane, navigation, vec![metadata]);
        assert!(
            presenter
                .detailed_column_metadata(pane, EntryId(2))
                .is_none()
        );
    }
}
