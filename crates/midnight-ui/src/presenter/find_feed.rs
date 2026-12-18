//! A temporary search-results filesystem in the normal file panel. Rows retain
//! native paths. The tab keeps its real location and history for Back and saving.
use super::*;
#[path = "find_feed_mutations.rs"]
mod mutations;
#[path = "find_feed_sizes.rs"]
pub(crate) mod sizes;

#[cfg(test)]
#[path = "find_feed_tests.rs"]
mod tests;

/// The title of an action a list of search results refuses.
pub(crate) const REFUSED: &str = "Not available in search results";

/// Why `action` is refused while its panel shows search results.
pub(crate) fn refusal(action: &str) -> String {
    format!(
        "{action} is not available in a list of search results. Leave the list with Backspace to use it in the folder."
    )
}

/// The results one panel shows instead of its folder.
pub(crate) struct FeedPane {
    pub(crate) entries: Arc<[Entry]>,
    pub(crate) index: Arc<DirectoryIndex>,
    pub(crate) projection: crate::presenter::find_feed_projection::FeedProjectionState,
    pub(crate) sizes: sizes::FeedSizeState,
    pub(crate) selected: Arc<Vec<bool>>,
    pub(crate) selected_count: usize,
    pub(crate) selected_bytes: u64,
    pub(crate) cursor: usize,
    pub(in crate::presenter) range_anchor: Option<EntryId>,
    /// Rows a page key moves; the list reports what it shows.
    pub(crate) page: usize,
    /// What the Find searched for, shown as the list's location.
    roots: String,
    /// Results that cannot be shown here: archive members.
    pub(crate) omitted: usize,
    /// The panel's location when it was fed; showing another location leaves the list.
    pub(in crate::presenter) location: PathBuf,
    pub(crate) session_id: u64,
    pub(crate) view_mode: PanelViewMode,
    pub(crate) rectangle: Option<(SelectionRanges, SelectionMode)>,
    /// Changes whenever rows, marks or folder sizes change (a cursor move alone does not:
    /// the cursor reaches the list through `FeedView::cursor`).
    pub(crate) revision: u64,
    pub(crate) selection_revision: u64,
    /// Unique to these rows: a new feed or rows a delete removed get a new value.
    pub(crate) rows_serial: u64,
    /// A delete started from the list: its operation and targets.
    deleting: Option<(OperationId, Vec<PathBuf>)>,
    mutation: Option<mutations::PendingMutation>,
}

/// A new value for `FeedPane::rows_serial`, never reused within the process.
pub(in crate::presenter) fn next_rows_serial() -> u64 {
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl std::fmt::Debug for FeedPane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FeedPane")
            .field("session", &self.session_id)
            .field("rows", &self.entries.len())
            .finish_non_exhaustive()
    }
}

impl FeedPane {
    pub(in crate::presenter) fn history_label(&self) -> String {
        format!("Search results · {}", self.roots)
    }

    pub(crate) fn title(&self, presenter: &Presenter) -> String {
        format!(
            "Search results ({}) · {}",
            presenter
                .number_locale
                .format_u64(self.projection.total() as u64),
            self.roots
        )
    }

    pub(in crate::presenter) fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// Even a Clear that leaves the bits unchanged supersedes a pending mask.
    /// A pending sort or filter is rebased on the new marks.
    pub(in crate::presenter) fn selection_changed(&mut self) {
        self.projection.supersede_mask();
        self.rebase_selection();
    }

    pub(in crate::presenter) fn rebase_selection(&mut self) {
        self.selection_revision = self.selection_revision.wrapping_add(1);
    }

    pub(crate) fn focus_matches_search(&self) -> bool {
        self.projection.desired.query.is_empty()
            || (!self.projection.search_pending()
                && self
                    .projection
                    .matches
                    .binary_search_by_key(&self.cursor, |m| m.0)
                    .is_ok())
    }

    pub(crate) fn focused(&self) -> Option<&Entry> {
        self.entries.get(self.cursor)
    }

    pub(crate) fn row_identity(&self, entry: &Entry) -> String {
        format!(
            "results:{}:{}:{}",
            self.rows_serial, self.projection.view_revision, entry.id.0
        )
    }

    pub(crate) fn marked(&self, row: usize) -> bool {
        let selected = self.selected[row];
        self.rectangle.as_ref().map_or(selected, |(ranges, mode)| {
            mode.selected(ranges.contains(row), selected)
        })
    }

    pub(in crate::presenter) fn set_mark(&mut self, row: usize, mark: bool) {
        let Some(old) = self.selected.get(row) else {
            return;
        };
        if *old == mark {
            return;
        }
        Arc::make_mut(&mut self.selected)[row] = mark;
        let size = self.entries[row]
            .metadata
            .size
            .filter(|_| self.entries[row].kind == EntryKind::File)
            .unwrap_or(0);
        if mark {
            self.selected_count += 1;
            self.selected_bytes = self.selected_bytes.saturating_add(size);
        } else {
            self.selected_count -= 1;
            self.selected_bytes = self.selected_bytes.saturating_sub(size);
        }
        self.changed();
    }

    /// The selected rows, or the focused one when nothing is selected.
    fn targets(&self) -> Vec<&Entry> {
        if self.selected_count > 0 {
            self.entries
                .iter()
                .zip(self.selected.iter())
                .filter_map(|(entry, selected)| selected.then_some(entry))
                .collect()
        } else {
            self.focused().into_iter().collect()
        }
    }

    /// The list as a captured selection for the backend's path-based flows.
    pub(crate) fn files(&self) -> Option<SelectedFiles> {
        if self.projection.selection_pending() {
            return None;
        }
        let mut bits = vec![0u64; self.entries.len().div_ceil(64)];
        for (entry, selected) in self.entries.iter().zip(self.selected.iter()) {
            if *selected {
                let row = *self.index.by_id.get(&entry.id)?;
                bits[row / 64] |= 1 << (row % 64);
            }
        }
        let selection = SelectionSnapshot::from_bits(self.index.clone(), bits).ok()?;
        let fallback = selection
            .is_empty()
            .then(|| self.focused().map(|entry| entry.path.clone()))
            .flatten();
        if selection.is_empty() && fallback.is_none() {
            return None;
        }
        Some(SelectedFiles {
            selection: Arc::new(selection),
            view: self.index.clone(),
            fallback,
        })
    }
}

/// Cursor keys inside the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FeedMove {
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
    PreviousSelected,
    NextSelected,
}

/// What a key or the function bar asks of a panel that shows search results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FeedAction {
    Leave,
    GoTo,
    Move(FeedMove),
    /// Both toggle and advance: true is Insert; false is Space, which also
    /// measures the focused folder before advancing.
    Toggle {
        advance: bool,
    },
    /// A bulk selection key, with the panels' row policy (`SelectionOperation::selects`):
    /// Ctrl+Shift+A marks the files only and Ctrl+Shift+I inverts the files, both
    /// leaving folders as a panel does.
    Bulk(SelectionOperation),
    /// Keypad *: inverts as in a panel (`Presenter::mask_invert_operation`), the
    /// folders too when Select by mask includes them.
    MaskInvert,
    View(bool),
    Edit,
    Transfer(TransferIntent),
    Delete(DeleteMode),
    Clipboard {
        cut: bool,
    },
    Properties,
    MakeFileList,
}

impl Presenter {
    /// Headless fixtures use the same worker conversion; production callbacks
    /// must call `request_feed_find_results` instead.
    #[cfg(test)]
    pub(crate) fn feed_find_results(&mut self, id: FindSessionId) -> Option<PaneId> {
        let session = self.finds.sessions.get(&id)?;
        if session.running {
            if let Some(session) = self.finds.session_mut(&id) {
                session.error="Wait for the search to finish, or stop it, before feeding its results to a panel.".into();
            }
            return None;
        }
        let pane = session.origin;
        let request = FindFeedBuildRequest {
            id: 1,
            pane,
            session: id,
            generation: session.generation,
            results: session.results.clone().into(),
            order: session.order.clone(),
            selection_bits: session.selection.bits_snapshot(),
            explicit_marks: session.selection_is_explicit(),
            cursor: session
                .selection
                .cursor()
                .map(|slot| FindResultId(slot as u64 + 1)),
            cancel: Cancellation::default(),
        };
        let sort = session.sort;
        let roots = session
            .roots
            .iter()
            .filter(|root| root.searched)
            .map(|root| root.path.to_string_lossy())
            .collect::<Vec<_>>()
            .join("; ");
        let built = match request.prepare() {
            Ok(built) => built,
            Err(error) => {
                if let Some(session) = self.finds.session_mut(&id) {
                    session.error = error.message;
                }
                return None;
            }
        };
        self.install_built_feed(pane, built, roots, sort);
        Some(pane)
    }

    pub(in crate::presenter) fn install_built_feed(
        &mut self,
        pane: PaneId,
        built: FindFeedBuilt,
        roots: String,
        sort: FindSortSpec,
    ) {
        let projection = crate::presenter::find_feed_projection::FeedProjectionState::new(
            built.entries.clone(),
            sort,
        );
        self.panes[pane.index()].forget_results(&mut self.retired);
        let session_id = next_rows_serial();
        let feed = FeedPane {
            entries: built.entries,
            index: built.index,
            projection,
            sizes: Default::default(),
            selected: built.selected,
            selected_count: built.selected_count,
            selected_bytes: built.selected_bytes,
            cursor: built.cursor,
            range_anchor: None,
            page: match self.finds.feed_pages[pane.index()] {
                0 => 20,
                rows => rows,
            },
            roots,
            omitted: built.omitted,
            location: self.panes[pane.index()].display_path().to_owned(),
            session_id,
            view_mode: self.preferences.values.panel_view_modes[pane.index()],
            rectangle: None,
            revision: 0,
            selection_revision: 0,
            rows_serial: session_id,
            deleting: None,
            mutation: None,
        };
        if let Some(previous) = &mut self.finds.feeds[pane.index()] {
            previous.projection.cancel();
            previous.sizes.cancel();
        }
        self.retired
            .push(Box::new(self.finds.feeds[pane.index()].replace(feed)));
        self.active = pane;
    }

    pub(crate) fn panel_view_mode(&self, pane: PaneId) -> PanelViewMode {
        self.feed(pane).map_or(
            self.preferences.values.panel_view_modes[pane.index()],
            |feed| feed.view_mode,
        )
    }

    /// The results the panel shows, while it still shows the location it was fed in.
    pub(crate) fn feed(&self, pane: PaneId) -> Option<&FeedPane> {
        self.finds.feeds[pane.index()]
            .as_ref()
            .filter(|feed| feed.location == self.panes[pane.index()].display_path())
    }

    pub(in crate::presenter) fn feed_mut(&mut self, pane: PaneId) -> Option<&mut FeedPane> {
        let location = self.panes[pane.index()].display_path();
        self.finds.feeds[pane.index()]
            .as_mut()
            .filter(|feed| feed.location == location)
    }

    /// Leave the list: the panel shows its folder again.
    pub(crate) fn feed_close(&mut self, pane: PaneId) {
        self.cancel_feed_build_for_pane(pane, None);
        if let Some(feed) = &mut self.finds.feeds[pane.index()] {
            feed.projection.cancel();
            feed.sizes.cancel();
        }
        self.retired
            .push(Box::new(self.finds.feeds[pane.index()].take()));
    }

    /// The list reports how many rows it shows, for the page keys.
    pub(crate) fn feed_page_rows(&mut self, pane: PaneId, rows: usize) {
        let rows = rows.max(1);
        self.finds.feed_pages[pane.index()] = rows;
        if let Some(feed) = self.feed_mut(pane) {
            feed.page = rows;
        }
    }

    /// Navigate only matching rows, even with unmatched names still displayed.
    pub(crate) fn move_feed_match(&mut self, pane: PaneId, key: i32, page: usize) {
        let Some(feed) = self.feed_mut(pane) else {
            return;
        };
        let matches = &feed.projection.matches;
        if matches.is_empty() || feed.projection.search_pending() {
            return;
        }
        let at = matches.partition_point(|m| m.0 < feed.cursor);
        let last = matches.len() - 1;
        let next = match key {
            2 => at.saturating_sub(1),
            3 => (at + usize::from(matches.get(at).is_some_and(|m| m.0 == feed.cursor))).min(last),
            4 => at.saturating_sub(page),
            5 => (at + page).min(last),
            6 => 0,
            7 => last,
            _ => return,
        };
        feed.range_anchor = None;
        feed.cursor = matches[next].0;
    }

    /// A plain click moves the cursor, Ctrl toggles and Shift marks a range.
    pub(crate) fn feed_click(&mut self, pane: PaneId, row: usize, control: bool, shift: bool) {
        self.active = pane;
        let Some(feed) = self.feed_mut(pane) else {
            return;
        };
        if row >= feed.entries.len() {
            return;
        }
        if shift {
            let anchor = feed
                .range_anchor
                .and_then(|id| feed.index.by_id.get(&id).copied())
                .unwrap_or(feed.cursor);
            feed.range_anchor = Some(feed.entries[anchor].id);
            let range = anchor.min(row)..=anchor.max(row);
            for index in 0..feed.entries.len() {
                feed.set_mark(
                    index,
                    range.contains(&index) || (control && feed.selected[index]),
                );
            }
        } else {
            feed.range_anchor = Some(feed.entries[row].id);
            if control {
                feed.set_mark(row, !feed.selected[row]);
            }
        }
        feed.cursor = row;
        if shift || control {
            feed.selection_changed();
        }
    }

    pub(in crate::presenter) fn feed_selection_waiting(&mut self, pane: PaneId) -> bool {
        if self
            .feed(pane)
            .is_some_and(|feed| feed.projection.selection_pending())
        {
            self.desktop.report(
                "Selection pending",
                "Wait for the results selection to update and try again.".into(),
            );
            return true;
        }
        false
    }

    pub(crate) fn feed_action(
        &mut self,
        pane: PaneId,
        action: FeedAction,
        send: &dyn Fn(Command) -> bool,
    ) {
        use self::{FeedAction as A, FeedMove as M};
        if self.feed(pane).is_none() {
            return;
        }
        self.active = pane;
        if matches!(
            action,
            A::Transfer(_) | A::Delete(_) | A::Clipboard { .. } | A::Properties | A::MakeFileList
        ) && self.feed_selection_waiting(pane)
        {
            return;
        }
        match action {
            A::Leave => self.feed_close(pane),
            A::GoTo => {
                if self.feed(pane).is_some_and(FeedPane::focus_matches_search) {
                    self.show_feed_location(pane, pane, send);
                }
            }
            A::Move(step) => {
                let feed = self.feed_mut(pane).expect("shown feed");
                let last = feed.entries.len().saturating_sub(1);
                let page = feed.page.max(1);
                feed.range_anchor = None;
                feed.cursor = match step {
                    M::Up => feed.cursor.saturating_sub(1),
                    M::Down => (feed.cursor + 1).min(last),
                    M::PageUp => feed.cursor.saturating_sub(page),
                    M::PageDown => (feed.cursor + page).min(last),
                    M::First => 0,
                    M::Last => last,
                    M::PreviousSelected => (0..feed.cursor)
                        .rev()
                        .find(|row| feed.selected[*row])
                        .unwrap_or(feed.cursor),
                    M::NextSelected => (feed.cursor + 1..feed.entries.len())
                        .find(|row| feed.selected[*row])
                        .unwrap_or(feed.cursor),
                };
            }
            A::Toggle { advance } => {
                let feed = self.feed_mut(pane).expect("shown feed");
                if feed.entries.is_empty() {
                    return;
                }
                let row = feed.cursor;
                let measured = (!advance).then(|| feed.entries[row].clone());
                let mark = !feed.selected[row];
                feed.set_mark(row, mark);
                feed.range_anchor = None;
                feed.cursor = (row + 1).min(feed.entries.len().saturating_sub(1));
                feed.selection_changed();
                if let Some(entry) = measured {
                    self.measure_find_feed_entry(pane, entry, send);
                }
            }
            A::Bulk(operation) => self.feed_bulk(pane, operation),
            A::MaskInvert => self.feed_bulk(pane, self.mask_invert_operation()),
            A::View(basic) => self.feed_view(pane, basic),
            A::Edit => self.feed_edit(pane, send),
            A::Transfer(intent) => self.feed_transfer(pane, intent),
            A::Delete(mode) => self.feed_delete(pane, mode, false, send),
            A::Clipboard { cut } => self.feed_clipboard(pane, cut, send),
            A::Properties => self.feed_properties(pane, send),
            A::MakeFileList => self.open_feed_file_list(pane, send),
        }
        if !matches!(action, A::Leave | A::Move(_) | A::GoTo) && self.feed(pane).is_some() {
            self.request_quick_search_close(pane, send);
        }
    }

    /// Mark or unmark every row as `operation` does in a panel.
    fn feed_bulk(&mut self, pane: PaneId, operation: SelectionOperation) {
        let Some(feed) = self.feed_mut(pane) else {
            return;
        };
        feed.range_anchor = None;
        for row in 0..feed.entries.len() {
            let directory = matches!(
                feed.entries[row].kind,
                EntryKind::Directory | EntryKind::DirectoryLink
            );
            let mark = operation.selects(directory, feed.selected[row]);
            feed.set_mark(row, mark);
        }
        feed.selection_changed();
    }

    /// An action the list cannot offer, explained instead of acting on the folder
    /// hidden under the list.
    pub(crate) fn feed_refuse(&mut self, action: &str) {
        self.desktop.report(REFUSED, refusal(action));
    }

    /// The guard of the paths that act on a panel's folder (toolbar, menus,
    /// command line, custom commands): while the panel shows search results,
    /// that folder is hidden under the list, so `action` is refused with the
    /// list's explanation. Returns whether it was refused.
    pub(crate) fn feed_refuses(&mut self, pane: PaneId, action: &str) -> bool {
        if self.feed(pane).is_none() {
            return false;
        }
        self.feed_refuse(action);
        true
    }

    /// A change of files asked of a panel that shows search results: Delete
    /// deletes the marked results, as F8 in the list does; the others would act
    /// on the folder under the list and are refused.
    pub(crate) fn feed_mutation(
        &mut self,
        pane: PaneId,
        kind: MutationKind,
        send: &dyn Fn(Command) -> bool,
    ) {
        if let MutationKind::Delete(mode) = kind {
            self.feed_action(pane, FeedAction::Delete(mode), send);
        } else if matches!(kind, MutationKind::Rename) {
            self.feed_rename(pane, send);
        } else {
            self.feed_refuse(operations::mutation_action(kind));
        }
    }

    /// Enter and double click open the result just like a native row.
    pub(crate) fn open_feed_row(
        &mut self,
        pane: PaneId,
        row: usize,
        send: &dyn Fn(Command) -> bool,
    ) {
        let Some(entry) = self
            .feed(pane)
            .and_then(|feed| feed.entries.get(row))
            .cloned()
        else {
            return;
        };
        self.feed_click(pane, row, false, false);
        if entry.kind == EntryKind::Directory {
            self.show_feed_location(pane, pane, send);
        } else {
            // Even an archive file goes through the desktop association here.
            // Only explicit location commands leave a file's results folder.
            self.open_native_entry(pane, entry.path, send);
            self.request_quick_search_close(pane, send);
        }
    }

    /// Go to file enters a folder in place. Show in other panel always reveals
    /// the item in its parent, keeping the results and their marks in the source.
    pub(crate) fn show_feed_location(
        &mut self,
        source: PaneId,
        destination: PaneId,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let Some(entry) = self.feed(source).and_then(FeedPane::focused) else {
            return false;
        };
        let hidden = path_target::hidden_result(entry);
        let (target, wanted) = match entry.path.parent() {
            Some(parent) if source != destination || entry.kind != EntryKind::Directory => {
                (parent.to_owned(), Some(entry.path.clone()))
            }
            _ => (entry.path.clone(), None),
        };
        let opened = self.navigate_result_target(destination, target, None, send);
        if !opened {
            self.desktop.report(
                if source == destination {
                    "Go to file"
                } else {
                    "Show in other panel"
                },
                "Panel navigation queue is busy. Try again.".into(),
            );
            return false;
        }
        // Same-directory navigation normally preserves the quick search.
        // It could hide the very item we are trying to reveal.
        self.close_quick_search(destination, send);
        if let Some(path) = wanted {
            self.set_file_target(destination, path, hidden);
        }
        self.panes[destination.index()].reveal_cursor.set(true);
        true
    }

    fn feed_view(&mut self, pane: PaneId, basic: bool) {
        let Some(feed) = self.feed(pane) else {
            return;
        };
        if feed
            .focused()
            .is_none_or(|entry| entry.kind != EntryKind::File)
        {
            self.desktop.report(
                "View",
                "Focus a file in the search results to view it.".into(),
            );
            return;
        };
        let Some(launch) = self.viewer_launch(pane, basic) else {
            let reason = self.viewer_plugins.policy_unavailable().to_owned();
            self.desktop.report("Cannot open viewer", reason);
            return;
        };
        // The timer taking this launch can run after a new projection has
        // replaced the row array. Capture the session while it is still known.
        if let Some(source) = self.viewer_source(pane) {
            self.retired
                .push(Box::new(self.finds.feed_viewer.replace((launch, source))));
        }
    }

    fn feed_edit(&mut self, pane: PaneId, send: &dyn Fn(Command) -> bool) {
        let Some(path) = self
            .feed(pane)
            .and_then(|feed| feed.focused())
            .filter(|entry| entry.kind == EntryKind::File)
            .map(|entry| entry.path.clone())
        else {
            self.desktop.report(
                "Edit",
                "Focus a file in the search results to edit it.".into(),
            );
            return;
        };
        if !self.editor_preferences_ready() {
            self.desktop.report("Cannot open editor", "Saved editor settings are not available. Wait for settings to load, or resolve the settings error before editing.".into());
            return;
        }
        let request = self.desktop.request();
        if send(Command::EditFile {
            request,
            path,
            editor: self.preferences.values.editor.clone(),
        }) {
            self.desktop.requests.insert(request);
            self.desktop.status = "Opening external editor…".into();
        } else {
            self.desktop.report(
                "Editor queue busy",
                "Try F4 again when the backend is ready.".into(),
            );
        }
    }

    /// F5/F6: the ordinary Copy/Move dialog, to the other panel's folder.
    fn feed_transfer(&mut self, pane: PaneId, intent: TransferIntent) {
        if self.operations.closing || self.copies.draft.is_some() {
            return;
        }
        if !self.owned_command_scope_available() {
            self.desktop.report(
                "Copy/Move queue busy",
                "Wait for the previous transfer request to finish. Try again.".into(),
            );
            return;
        }
        if !self.native_action_allowed(pane.other()) {
            return;
        }
        let Some(feed) = self.feed(pane) else {
            return;
        };
        let Some(files) = feed.files() else {
            return;
        };
        let items = match feed.focused() {
            Some(entry) if files.selection.is_empty() => {
                crate::presenter::copy_dialog::DraftItems::entry(entry)
            }
            _ => crate::presenter::copy_dialog::DraftItems::selected(&files),
        };
        let destination = self.panes[pane.other().index()].display_path().to_owned();
        let request = self.desktop.request();
        self.copies.draft = Some(crate::presenter::copy_dialog::CopyDraft {
            token: format!("copy-draft:{}", request.0),
            input: crate::presenter::copy_dialog::CopyDraftInput::Native(files),
            source: "Search results".into(),
            destination,
            items,
            error: String::new(),
            intent,
            retire_requested: false,
            source_folder: None,
        });
    }

    /// F8/Shift+F8: the ordinary Delete confirmation and progress. Each target must
    /// still be the file or folder the search found.
    pub(in crate::presenter) fn feed_delete(
        &mut self,
        pane: PaneId,
        mode: DeleteMode,
        focus_only: bool,
        send: &dyn Fn(Command) -> bool,
    ) {
        if self.operations.closing {
            return;
        }
        let Some(feed) = self.feed(pane) else {
            return;
        };
        if feed.deleting.is_some() || feed.mutation.is_some() || feed.projection.paths_pending() {
            self.desktop.report(
                "Delete",
                "A file change from these search results is still running.".into(),
            );
            return;
        }
        let targets = if focus_only {
            feed.focused().into_iter().collect()
        } else {
            feed.targets()
        };
        let targets: Vec<CapturedPath> = targets
            .into_iter()
            .map(|entry| CapturedPath {
                path: entry.path.clone(),
                kind: entry.kind,
                size: entry.metadata.size,
            })
            .collect();
        match self.prepare_result_delete(pane, mode, targets, send) {
            Ok(pending) => {
                if let Some(feed) = self.feed_mut(pane) {
                    feed.deleting = Some(pending);
                }
            }
            Err(message) => self.desktop.report("Delete", message.into()),
        }
    }

    fn feed_clipboard(&mut self, pane: PaneId, cut: bool, send: &dyn Fn(Command) -> bool) {
        let Some(files) = self.feed(pane).and_then(FeedPane::files) else {
            return;
        };
        let request = self.desktop.request();
        let command = if cut {
            self.note_cut(request, &files);
            Command::CutFiles { request, files }
        } else {
            Command::CopyFiles { request, files }
        };
        if send(command) {
            self.desktop.requests.insert(request);
        } else {
            self.desktop
                .report("Clipboard queue busy", "Try the action again.".into());
        }
    }

    fn feed_properties(&mut self, pane: PaneId, send: &dyn Fn(Command) -> bool) {
        let Some(files) = self.feed(pane).and_then(FeedPane::files) else {
            return;
        };
        let request = self.desktop.request();
        // Stops the folder count the summary continues with, as for panel rows.
        let cancel = Cancellation::default();
        if send(Command::ShowSelectionProperties {
            request,
            selection: files.selection,
            view: files.view,
            fallback: files.fallback,
            cancel: cancel.clone(),
        }) {
            self.desktop.requests.insert(request);
            self.properties_requested(request, cancel);
        } else {
            self.desktop
                .report("Properties queue busy", "Try the action again.".into());
        }
    }

    /// After an event: forget lists whose panel moved on, and drop the rows a
    /// completed delete removed.
    pub(super) fn flush_feeds(&mut self) {
        for slot in 0..2 {
            let pane = if slot == 0 {
                PaneId::Left
            } else {
                PaneId::Right
            };
            self.finish_feed_mutation(pane);
            let location = self.panes[slot].display_path();
            if self.finds.feeds[slot]
                .as_ref()
                .is_some_and(|feed| feed.location != location)
            {
                self.feed_close(pane);
                continue;
            }
            let Some(feed) = &mut self.finds.feeds[slot] else {
                continue;
            };
            let Some((id, _)) = &feed.deleting else {
                continue;
            };
            let state = self
                .operations
                .progress
                .iter()
                .find(|progress| progress.id == *id)
                .map(|progress| (progress.state, progress.failed));
            match state {
                Some((state, _)) if !state.is_terminal() => {}
                Some((OperationState::Completed, 0)) => {
                    let (_, paths) = feed.deleting.take().expect("matched delete");
                    self.remove_feed_projection_paths(
                        if slot == 0 {
                            PaneId::Left
                        } else {
                            PaneId::Right
                        },
                        paths,
                    );
                }
                _ => {
                    // A partial delete can have removed some roots.
                    feed.deleting = None;
                    if state.is_some() {
                        self.refresh_feed(pane);
                    }
                }
            }
        }
    }
}
