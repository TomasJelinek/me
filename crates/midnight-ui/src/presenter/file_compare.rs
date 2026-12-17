//! Capture immutable UI identities; selection enumeration and file access run in the comparator.
use super::*;

#[cfg(test)]
#[path = "file_compare_tests.rs"]
mod tests;

impl Presenter {
    // Archive transfers expose only a presentation basename. Never resolve it
    // against the process directory or reconstruct a path from displayed text.
    pub(crate) fn comparable_conflict(&self, token: &str) -> Option<&CopyConflict> {
        self.current_file_conflict(token).filter(|c| {
            [&c.source, &c.target]
                .iter()
                .all(|item| item.kind == EntryKind::File && item.path.is_absolute())
        })
    }

    /// Compare the pending job's raw files, independent of both panels and the edit field.
    pub fn conflict_compare_launch(&self, token: &str) -> Result<FileCompareLaunch, String> {
        let conflict = self
            .comparable_conflict(token)
            .ok_or("This file conflict is no longer available.")?;
        self.compare_sources(vec![
            FileCompareSource::Focused(conflict.source.path.clone()),
            FileCompareSource::Focused(conflict.target.path.clone()),
        ])
    }

    pub fn file_compare_launch(&self, active: PaneId) -> Result<FileCompareLaunch, String> {
        let selected_count = |id: PaneId| {
            self.feed(id).map_or_else(
                || compare_selection_len(&self.panes[id.index()]),
                |feed| feed.selected_count,
            )
        };
        let panes: &[PaneId] = if selected_count(active) == 2 {
            std::slice::from_ref(&active)
        } else {
            &[PaneId::Left, PaneId::Right]
        };
        let mut sources = Vec::with_capacity(panes.len());
        for id in panes {
            if let Some(feed) = self.feed(*id) {
                let source = if panes.len() == 2 && feed.selected_count > 1 {
                    FileCompareSource::Unspecified
                } else if let Some(files) = feed.files() {
                    if !files.selection.is_empty() {
                        FileCompareSource::Selected {
                            entries: feed.entries.clone(),
                            view: files.view,
                            selection: files.selection,
                        }
                    } else {
                        feed.focused()
                            .filter(|entry| entry.kind == EntryKind::File)
                            .and_then(|entry| entry.native_path())
                            .map_or(FileCompareSource::Unspecified, |path| {
                                FileCompareSource::Focused(path.to_owned())
                            })
                    }
                } else {
                    FileCompareSource::Unspecified
                };
                sources.push(source);
                continue;
            }
            let pane = &self.panes[id.index()];
            let counterpart = panes.len() == 2 && *id != active && selected_count(*id) == 0;
            if pane.tree_view().is_some() {
                sources.extend(tree_sources(pane, counterpart, panes.len() == 2));
                continue;
            }
            if let Some(archive) = &pane.archive {
                sources.push(archive_source(pane, archive, counterpart, panes.len() == 2));
                continue;
            }
            // The quick search never matters; the focused row must be shown, unless
            // the pane is only the same-name counterpart.
            if !pane.native_capabilities()
                || pane.loading
                || pane.search_view_waiting()
                || (pane.selected.is_empty() && !counterpart && !pane.focus_actionable())
                || pane.selection_rebase_pending
                || pane.selection_applied != pane.selection_revision
                || pane.selection_deferred.any()
                || (panes.len() == 2 && pane.selected.len() > 1)
            {
                sources.push(FileCompareSource::Unspecified);
                continue;
            }
            if !pane.selected.is_empty() {
                sources.push(FileCompareSource::Selected {
                    entries: pane.entries.clone(),
                    view: pane.display_index().clone(),
                    selection: pane.selected.clone(),
                });
            } else if counterpart {
                sources.push(FileCompareSource::SameName {
                    directory: pane.path.clone(),
                    entries: pane.entries.clone(),
                    view: pane.display_index().clone(),
                });
            } else {
                let entry = pane
                    .cursor
                    .filter(|_| !pane.parent_cursor)
                    .and_then(|id| pane.entry_by_id(id))
                    .filter(|entry| entry.kind == EntryKind::File && entry.native_path().is_some());
                // The listing goes along: the comparator steps through its files.
                sources.push(entry.map_or(FileCompareSource::Unspecified, |entry| {
                    FileCompareSource::Listed {
                        path: entry.path.clone(),
                        entries: pane.entries.clone(),
                        view: pane.display_index().clone(),
                    }
                }));
            }
        }
        self.compare_sources(sources)
    }

    fn compare_sources(
        &self,
        sources: Vec<FileCompareSource>,
    ) -> Result<FileCompareLaunch, String> {
        let disabled_plugins = self
            .viewer_plugins
            .startup_disabled
            .clone()
            .ok_or(self.viewer_plugins.policy_unavailable())?;
        let comparators = self
            .comparators
            .accepted
            .as_ref()
            .ok_or(if self.preferences.loaded {
                "Comparator settings are unavailable."
            } else {
                "Comparator settings are still loading."
            })?;
        Ok(FileCompareLaunch {
            sources,
            disabled_plugins,
            comparators: comparators.preferences.clone(),
            comparator_policy: comparators.id,
        })
    }
}

fn compare_selection_len(pane: &Pane) -> usize {
    if let Some(publication) = &pane.tree.publication {
        publication.selection.len()
    } else if let Some(archive) = &pane.archive {
        archive.selected.len()
    } else {
        pane.selected.len()
    }
}

fn archive_folder(archive: &archives::ArchivePane) -> Option<ArchiveCompareFolder> {
    let location = &archive.location;
    Some(ArchiveCompareFolder {
        mount: location.mount.clone()?,
        directory: location.directory,
        source_version: location.address.source_version.clone(),
    })
}

fn archive_file(folder: &ArchiveCompareFolder, entry: &Entry) -> Option<FileCompareSource> {
    let node = entry.virtual_node.as_deref()?;
    (entry.kind == EntryKind::File
        && node.id.entry == entry.id.0
        && node.readable
        && node.parent == folder.directory)
        .then(|| {
            FileCompareSource::ArchiveMember(ArchiveCompareMember {
                folder: folder.clone(),
                node: node.clone(),
            })
        })
}

fn archive_source(
    pane: &Pane,
    archive: &archives::ArchivePane,
    counterpart: bool,
    across_panes: bool,
) -> FileCompareSource {
    let count = archive.selected.len();
    if pane.loading
        || pane.archive_request
        || pane.search_view_waiting()
        || archive.selection_unsettled()
        || count > 2
        || (across_panes && count > 1)
    {
        return FileCompareSource::Unspecified;
    }
    let Some(folder) = archive_folder(archive) else {
        return FileCompareSource::Unspecified;
    };
    let view = pane.display_index();
    if count != 0 {
        return FileCompareSource::ArchiveSelected {
            folder,
            entries: pane.entries.clone(),
            index: pane.index.clone(),
            view: view.clone(),
            selection: archive.selected.clone(),
        };
    }
    if counterpart {
        return FileCompareSource::ArchiveSameName {
            folder,
            entries: pane.entries.clone(),
            view: view.clone(),
            visible: None,
        };
    }
    pane.cursor
        .filter(|id| !pane.parent_cursor && view.by_id.contains_key(id))
        .and_then(|id| pane.entry_by_id(id))
        .and_then(|entry| archive_file(&folder, entry))
        .unwrap_or(FileCompareSource::Unspecified)
}

fn tree_sources(pane: &Pane, counterpart: bool, across_panes: bool) -> Vec<FileCompareSource> {
    let unspecified = || vec![FileCompareSource::Unspecified];
    let Some(publication) = &pane.tree.publication else {
        return unspecified();
    };
    let view = &publication.view;
    let count = publication.selection.len();
    let archive = pane.archive.as_ref().and_then(archive_folder);
    if (!pane.native_capabilities() && archive.is_none())
        || pane.loading
        || pane.archive_request
        || !pane.tree_input_ready()
        || !pane.tree.preview.is_empty()
        || pane.tree.revision != pane.tree.resolved
        || (count == 0 && !counterpart && !pane.focus_actionable())
        || count > 2
        || (across_panes && count > 1)
        || !Arc::ptr_eq(publication.selection.basis(), view)
    {
        return unspecified();
    }
    if count != 0 {
        let paths: Option<Vec<_>> = publication.selection.small_selection().and_then(|rows| {
            rows.iter()
                .map(|row| root_file(view, *row, archive.as_ref()))
                .collect()
        });
        return paths.unwrap_or_else(unspecified);
    }
    if counterpart {
        if let Some(folder) = archive {
            return vec![FileCompareSource::ArchiveSameName {
                folder,
                entries: view.root_actions.entries.clone(),
                view: view.root_actions.index.clone(),
                visible: Some(view.index.comparison_root_files.clone()),
            }];
        }
        return vec![FileCompareSource::RootSameName {
            directory: pane.path.clone(),
            entries: view.root_actions.entries.clone(),
            view: view.root_actions.index.clone(),
            visible: view.index.comparison_root_files.clone(),
        }];
    }
    pane.tree_cursor_row()
        .and_then(|row| root_file(view, row.id, archive.as_ref()))
        .map_or_else(unspecified, |source| vec![source])
}

fn root_file(
    view: &TreeProjection,
    row: TreeRowId,
    archive: Option<&ArchiveCompareFolder>,
) -> Option<FileCompareSource> {
    let row = view.rows.get(*view.index.row_positions.get(&row)?)?;
    if row.depth != 0
        || row.parent.is_some()
        || !row.selectable
        || row.context_only
        || row.error.is_some()
    {
        return None;
    }
    let alias = row.original_root_entry?;
    let entry = view
        .root_actions
        .entries
        .get(*view.root_actions.index.by_id.get(&alias)?)?;
    if let Some(folder) = archive {
        return archive_file(folder, entry);
    }
    (entry.kind == EntryKind::File)
        .then(|| entry.native_path().map(Path::to_owned))
        .flatten()
        .map(FileCompareSource::Focused)
}
