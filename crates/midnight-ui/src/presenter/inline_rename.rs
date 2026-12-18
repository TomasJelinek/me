//! The in-panel editor submits a name only for the native row it opened on.
use super::*;

impl Presenter {
    fn inline_rename_entry(&self, pane: PaneId, identity: &str) -> Option<(&Entry, usize)> {
        let panel = &self.panes[pane.index()];
        if self.operations.closing
            || self.operations.pending.is_some()
            || self.operations.tree_rename.is_some()
            || self.comparison.running()
            || !panel.native_capabilities()
        {
            return None;
        }
        if let Some(feed) = self.feed(pane) {
            let entry = feed.focused()?;
            return (!feed.projection.search_pending() && feed.row_identity(entry) == identity)
                .then_some((entry, feed.cursor));
        }
        if panel.parent_cursor
            || (panel.loading && !panel.keeps_rows_in_background())
            || panel.search_view_waiting()
        {
            return None;
        }
        let position = panel.cursor_index()?.checked_sub(panel.parent_offset())?;
        if panel.tree_view().is_some() {
            let row = panel.tree_row(position)?;
            if !panel.tree_input_ready() || !row.selectable || row.context_only {
                return None;
            }
        } else if panel.successful_generation.is_none() {
            return None;
        }
        let entry = panel.display_entry(position)?;
        (panel.row_identity(entry) == identity).then_some((entry, position))
    }

    pub(crate) fn inline_rename_name(
        &self,
        pane: PaneId,
        identity: &str,
    ) -> Option<(String, EntryKind)> {
        if self.active != pane || self.panes[pane.index()].keeps_rows_in_background() {
            return None;
        }
        let (entry, _) = self.inline_rename_entry(pane, identity)?;
        let name = entry.path.file_name()?.to_str()?;
        (!name.contains(['\r', '\n'])).then(|| (name.to_owned(), entry.kind))
    }

    /// The editor closes once preparation owns the command, or if its row has
    /// disappeared. Validation and a busy flat queue leave the draft editable.
    pub(crate) fn commit_inline_rename(
        &mut self,
        pane: PaneId,
        identity: &str,
        name: String,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let Some((entry, position)) = self.inline_rename_entry(pane, identity) else {
            return true;
        };
        if entry
            .path
            .file_name()
            .is_some_and(|old| old == name.as_str())
        {
            return true;
        }
        if name.contains('\0')
            || !Path::new(&name)
                .file_name()
                .is_some_and(|basename| basename == name.as_str())
        {
            self.desktop.status = "Enter a single file or folder name.".into();
            return false;
        }
        let panel = &self.panes[pane.index()];
        if panel.keeps_rows_in_background() {
            self.desktop.status =
                "Wait for the file list to finish updating, then try again.".into();
            return false;
        }
        if self.feed(pane).is_some() {
            return self.prepare_feed_rename(pane, Some(name), send);
        }
        if let Some(view) = panel.tree_view() {
            return self.prepare_tree_rename_target(
                pane,
                view.clone(),
                view.rows[position].id,
                Some(name),
                send,
            );
        }
        let files = SelectedFiles {
            view: panel.display_index().clone(),
            selection: panel.selected.clone(),
            fallback: Some(entry.path.clone()),
        };
        self.prepare_captured_operation(pane, MutationKind::Rename, &files, Some(name), send)
    }

    /// Confirm an inline rename once its matching preview is ready. A refused
    /// queue send leaves the confirmation pending for the application's retry pass.
    pub fn flush_inline_rename(&mut self, send: &dyn Fn(Command) -> bool) {
        let Some((id, name)) = self.operations.inline_rename.as_ref() else {
            return;
        };
        if self.operations.pending != Some(*id) {
            self.operations.inline_rename = None;
            return;
        }
        if self
            .operations
            .preview
            .as_ref()
            .is_some_and(|preview| preview.id == *id && preview.kind == MutationKind::Rename)
        {
            self.confirm_operation(&id.0.to_string(), name.clone(), send);
        }
    }
}
