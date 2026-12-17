//! Insert in a viewer: the viewed file's mark in the panel or Find window the viewer was
//! opened from, as Salamander's image viewer marks "the opened file in panel or Find".
//!
//! A panel source is the pane and the location it showed: a folder (flat or as an inline
//! tree's top level) or search results fed to it. Once the pane shows another location
//! the viewer has no source any more, as Salamander's source changes with the panel's
//! path. An archive's members, like Salamander's, have none: only disk panels and Find.
//! The mark changes through the panel's own selection requests, so its immediate
//! feedback and the backend's result are those of Insert in the panel; the cursor stays.
use super::*;

/// Where a viewer was opened from, captured when it opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewerSource(Source);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    Panel {
        pane: PaneId,
        location: String,
    },
    Find {
        session: FindSessionId,
        generation: FindGeneration,
        result: FindResultId,
    },
}

impl ViewerSource {
    /// Where the mark is, for the viewer's tip.
    pub fn label(&self) -> &'static str {
        match &self.0 {
            Source::Panel {
                pane: PaneId::Left, ..
            } => "left panel",
            Source::Panel { .. } => "right panel",
            Source::Find { .. } => "Find window",
        }
    }
}

impl Presenter {
    /// F3 in `pane`: the panel the viewer marks its file in. None for an archive's or
    /// Network Neighborhood's rows.
    pub fn viewer_source(&self, pane: PaneId) -> Option<ViewerSource> {
        let p = &self.panes[pane.index()];
        p.native_capabilities().then(|| {
            ViewerSource(Source::Panel {
                pane,
                location: p.display_location_text(),
            })
        })
    }

    /// The source of the viewer `take_find_viewer` handed out last, once.
    pub fn take_viewer_source(&mut self) -> Option<ViewerSource> {
        self.finds.taken_viewer_source.take()
    }

    /// The containing text of the search whose result `take_find_viewer` handed out
    /// last, once: the viewer's Find bar starts with it, and F3 searches for it.
    pub fn take_viewer_query(&mut self) -> Option<ViewerQuery> {
        self.finds.taken_viewer_query.take()
    }

    /// A Find window's result, or search results fed to a panel.
    pub(super) fn find_viewer_source(&self, launch: &ViewerLaunch) -> Option<ViewerSource> {
        if let Some(found) = &launch.find {
            let request = found.request();
            return Some(ViewerSource(Source::Find {
                session: request.session,
                generation: request.generation,
                result: request.result,
            }));
        }
        let pane = [PaneId::Left, PaneId::Right].into_iter().find(|pane| {
            self.feed(*pane)
                .is_some_and(|feed| Arc::ptr_eq(&feed.entries, &launch.entries))
        })?;
        self.viewer_source(pane)
    }

    /// Whether the viewed file at `path` is selected in `source`, after toggling its
    /// mark first when `toggle` is set. None when the source no longer shows it.
    pub fn viewer_source_mark(
        &mut self,
        source: &ViewerSource,
        path: &Path,
        toggle: bool,
        send: &dyn Fn(Command) -> bool,
    ) -> Option<bool> {
        match &source.0 {
            Source::Panel { pane, location } => {
                self.panel_mark(*pane, location, path, toggle, send)
            }
            Source::Find {
                session,
                generation,
                result,
            } => {
                let s = self
                    .finds
                    .sessions
                    .get_mut(session)
                    .filter(|s| s.generation == *generation)?;
                s.viewer_mark(*result, path, toggle)
            }
        }
    }

    /// Ctrl+Space and Ctrl+Backspace in a viewer: the paths of the files selected in
    /// `source` now, as shown (a pending toggle included). None once it shows another
    /// location. One pass over the shown rows, on the key only.
    pub fn viewer_source_selection(&self, source: &ViewerSource) -> Option<HashSet<PathBuf>> {
        match &source.0 {
            Source::Panel { pane, location } => {
                let p = &self.panes[pane.index()];
                if !p.native_capabilities() || p.display_location_text() != *location {
                    return None;
                }
                Some(
                    (0..p.display_len())
                        .filter_map(|row| p.display_entry(row))
                        .filter(|entry| entry.kind == EntryKind::File && p.selection_visible(entry))
                        .map(|entry| entry.path.clone())
                        .collect(),
                )
            }
            Source::Find {
                session,
                generation,
                ..
            } => self
                .finds
                .sessions
                .get(session)
                .filter(|s| s.generation == *generation)
                .map(|s| s.selected_paths()),
        }
    }

    fn panel_mark(
        &mut self,
        pane: PaneId,
        location: &str,
        path: &Path,
        toggle: bool,
        send: &dyn Fn(Command) -> bool,
    ) -> Option<bool> {
        let p = &self.panes[pane.index()];
        if !p.native_capabilities() || p.display_location_text() != location {
            return None;
        }
        if let Some(view) = p.tree_view() {
            // The viewer walks the tree's top-level files only (`TreeViewer`).
            let entry = view.root_actions.index.by_path.get(path)?;
            let row = *view.index.root_rows.get(entry)?;
            let row = &view.rows[*view.index.row_positions.get(&row)?];
            if !row.selectable || row.context_only || row.entry.kind != EntryKind::File {
                return None;
            }
            let selected = p.selection_visible(&row.entry);
            let action = TreeSelectionAction::Toggle(row.id);
            return Some(selected ^ (toggle && self.send_tree_selection(pane, action, send)));
        }
        let entry = p
            .display_index()
            .by_path
            .get(path)
            .and_then(|id| p.entry_by_id(*id))
            .filter(|entry| entry.kind == EntryKind::File)?;
        let selected = p.selection_visible(entry);
        let action = SelectionAction::Toggle(path.to_path_buf());
        Some(selected ^ (toggle && self.send_selection(pane, action, send)))
    }
}
