//! Atomic publication of two immutable, revision-checked selection snapshots, the
//! running comparison's progress (in the Compare directories dialog) and its result
//! (a line below the panel that was active, and per-row marks).
use super::*;

/// A re-read listing's rows, as two shared entry lists.
type ListingRows<'a> = (&'a Arc<[Entry]>, &'a Arc<[Entry]>);

#[cfg(test)]
#[path = "comparison_badge_tests.rs"]
mod badge_tests;
mod describe;
#[cfg(test)]
#[path = "comparison_tests.rs"]
mod tests;
mod tree;

/// The last result as the panels show it: a line below each panel, with what the
/// comparison found there, and what Select differences selects in each.
pub(crate) struct Reported {
    lines: [String; 2],
    pub(crate) details: String,
    /// Each panel's listing as the marks track it: a silent re-read that changes
    /// nothing the comparison compared keeps it.
    listings: [u64; 2],
    /// Whether subfolders were compared: then a folder's own metadata counts too.
    recursive: bool,
    /// The rows of each panel that differ, as Open Salamander selects them: of a
    /// pair, the larger or newer file, or both; entries on one side only.
    differences: [Arc<SelectionSnapshot>; 2],
    /// An inline tree's rows as compared, and the selection of its differences.
    trees: [Option<(Arc<TreeProjection>, Arc<TreeSelectionReplacement>)>; 2],
}

impl Reported {
    /// How many rows of `pane` Select differences selects.
    pub(crate) fn differences(&self, pane: PaneId) -> usize {
        self.differences[pane.index()].len()
    }
}

/// Whether the rows `after` of a silent re-read still show what a comparison found in
/// `before`: the same names and kinds, and for every file it compared the same
/// metadata. `compared` is the panel's view as compared (every row when unknown): a
/// row its filter hid was not compared, so its metadata may change; its kind may not,
/// as a mask filter shows every folder, and a row added or removed may be one the view
/// shows. Linear in the listing, and only needed for a re-read that changed the snapshot.
fn rows_still_compared(
    before: &[Entry],
    after: &[Entry],
    compared: Option<&DirectoryIndex>,
    recursive: bool,
) -> bool {
    if before.len() != after.len()
        || before
            .iter()
            .chain(after)
            .any(|entry| entry.virtual_node.is_some() || entry.network_node.is_some())
    {
        return false;
    }
    let shown: HashMap<&Path, &Entry> = before
        .iter()
        .map(|entry| (entry.path.as_path(), entry))
        .collect();
    let covered =
        |entry: &Entry| compared.is_none_or(|view| view.by_path.contains_key(&entry.path));
    shown.len() == before.len()
        && after.iter().all(|entry| {
            shown.get(entry.path.as_path()).is_some_and(|old| {
                old.kind == entry.kind
                    && (row_metadata_still_compared(old, entry, recursive) || !covered(entry))
            })
        })
}

fn row_metadata_still_compared(before: &Entry, after: &Entry, recursive: bool) -> bool {
    let old = &before.metadata;
    let new = &after.metadata;
    if matches!(after.kind, EntryKind::Directory | EntryKind::DirectoryLink) {
        // A folder's size is a calculated total. Its own metadata only matters to
        // recursive comparisons, where a new modification time may signal a change inside.
        !recursive
            || (old.modified == new.modified
                && old.localized_modified == new.localized_modified
                && old.compression == new.compression
                && old.native_attributes == new.native_attributes
                && old.unix_mode == new.unix_mode)
    } else {
        old == new
    }
}

/// Per-row outcomes of the last comparison, while both panels still
/// show the listings it compared (`generation` of each), with the options that
/// tell what "matches" meant and the panel whose line describes them.
pub(crate) struct ShownMarks {
    marks: Arc<CompareMarks>,
    generations: [u64; 2],
    options: CompareOptions,
}

#[derive(Default)]
pub(crate) struct ComparisonState {
    pub(crate) open: bool,
    pub(crate) busy: bool,
    pub(crate) error: String,
    pub(crate) summary: String,
    /// The options of the last comparison started.
    pub(crate) options: CompareOptions,
    pub(super) seeds: [Option<Arc<AuthoritativeSelection>>; 2],
    next: u64,
    waiting: bool,
    pending: Option<Arc<CompareRequest>>,
    cancellation: Option<CompareId>,
    /// The last authoritative selection Select differences made: the selection
    /// workers adopt each once, so every one needs a new, larger number.
    seed_serial: u64,
    pub(crate) reported: Option<Reported>,
    pub(crate) marks: Option<ShownMarks>,
    /// The running comparison's latest progress sample.
    pub(crate) progress: Option<CompareProgress>,
    /// Per panel, Select differences asked for while the panel re-read its folder in
    /// the background or settled its selection: it selects once the panel is ready
    /// (`run_waiting_selections`), as Ctrl+F2 waits for a re-read, unless a newer
    /// selection request came meanwhile.
    select_waiting: [bool; 2],
}

impl ComparisonState {
    /// Follow an automatic re-read, cached resort, or failure of either. A cached
    /// resort only reorders rows and updates calculated folder totals. A successful
    /// re-read must still describe the compared rows.
    pub(super) fn follow_listing(
        &mut self,
        pane: PaneId,
        request: &Request,
        rows: Option<ListingRows<'_>>,
    ) {
        let slot = pane.index();
        let Some(previous) = request.comparison_listing else {
            return;
        };
        let marks = self
            .marks
            .as_ref()
            .filter(|shown| shown.generations[slot] == previous);
        let reported = self
            .reported
            .as_ref()
            .filter(|reported| reported.listings[slot] == previous);
        let Some(recursive) = reported
            .map(|reported| reported.recursive)
            .or_else(|| marks.map(|shown| shown.options.recursive))
        else {
            return;
        };
        // The panel's view as compared: Select differences selects in it.
        let compared = reported.map(|reported| reported.differences[slot].basis().as_ref());
        if request.background
            && let Some((before, after)) = rows
            && !Arc::ptr_eq(before, after)
            && !rows_still_compared(before, after, compared, recursive)
        {
            return;
        }
        let (marks, reported) = (marks.is_some(), reported.is_some());
        if let Some(shown) = self.marks.as_mut().filter(|_| marks) {
            shown.generations[slot] = request.navigation.0;
        }
        if let Some(found) = self.reported.as_mut().filter(|_| reported) {
            found.listings[slot] = request.navigation.0;
        }
    }

    /// A comparison waits for, or runs against, the exact displayed rows of both
    /// panes. Automatic re-reads wait for it instead of cancelling it.
    pub(crate) fn in_progress(&self) -> bool {
        self.waiting || self.pending.is_some()
    }

    /// One that reads contents or walks subfolders, which can take minutes: the
    /// dialog stays open with its progress and Cancel.
    pub(crate) fn running(&self) -> bool {
        self.in_progress() && (self.options.by_content || self.options.recursive)
    }

    /// Shutdown hands captured listings and selections to reclamation.
    pub(super) fn retire_captures(&mut self, retired: &mut Vec<DeferredDrop>) {
        retired.push(Box::new(self.pending.take()));
        retired.push(Box::new(mem::take(&mut self.seeds)));
        retired.push(Box::new(self.marks.take()));
    }
}

impl Pane {
    /// Whether this panel may still show a comparison of `listing`: it shows that
    /// listing or navigates from it (`comparison_listing_generation` is one of the
    /// two). Both identities only grow, so once neither is `listing`, it never shows
    /// that comparison again.
    fn may_show_comparison_of(&self, listing: u64) -> bool {
        self.comparison_listing_generation() == listing
            || self.successful_generation == Some(NavigationId(listing))
    }

    /// Whether the panel takes a new selection now: no load, search or selection
    /// change of its own is under way.
    fn takes_comparison_selection(&self) -> bool {
        !self.loading
            && !self.search.pending
            && !self.search_view_waiting()
            && tree::selection_ready(self)
    }

    /// A re-read or cached resort can keep displaying the comparison of the
    /// committed rows while a new navigation is pending.
    fn comparison_listing_generation(&self) -> u64 {
        self.pending
            .as_ref()
            .filter(|request| request.navigation.0 == self.generation)
            .and_then(|request| request.comparison_listing)
            .unwrap_or(self.generation)
    }

    pub(super) fn comparison_before_reload(
        &self,
        same_native_view: bool,
        mode: Reload,
    ) -> Option<u64> {
        (same_native_view && mode != Reload::Navigate).then(|| self.comparison_listing_generation())
    }
}

impl Presenter {
    /// While a long comparison runs, both panels keep the rows it compares and
    /// re-read their folders only once it ends (`background_refresh_blocked`),
    /// so a change made in them now would show minutes late. `action`, a change
    /// of a panel's folder the user expects to see at once, is refused with that
    /// explanation instead. Returns whether it was refused.
    pub(crate) fn comparison_refuses(&mut self, action: &str) -> bool {
        if !self.comparison.running() {
            return false;
        }
        self.desktop.report(
            "Directory comparison running",
            format!(
                "{action} is not available while the directory comparison reads both panels' folders: they show changes only once it ends. Wait for it to finish, or press Cancel (Escape) in the Compare directories dialog."
            ),
        );
        true
    }

    /// An outcome the dialog cannot show once it closed is reported as a notice;
    /// an open dialog shows it in its own error line.
    fn report_comparison(&mut self, title: &str, message: String) {
        if self.comparison.open {
            self.comparison.error = message;
        } else {
            self.desktop.report(title, message);
        }
    }

    /// The last comparison's line below `pane`, with its details, while both panes
    /// still show the listings it compared.
    pub(crate) fn comparison_note(&self, pane: PaneId) -> Option<(&str, &str)> {
        self.shown_comparison().map(|reported| {
            (
                reported.lines[pane.index()].as_str(),
                reported.details.as_str(),
            )
        })
    }

    /// The last result, while both panes still show the listings it compared.
    pub(crate) fn shown_comparison(&self) -> Option<&Reported> {
        self.comparison.reported.as_ref().filter(|reported| {
            self.panes
                .iter()
                .zip(reported.listings)
                .all(|(pane, listing)| pane.comparison_listing_generation() == listing)
        })
    }

    /// What decides whether the result line shows, for the acceptance harness's
    /// failure messages.
    #[cfg(feature = "acceptance-seams")]
    pub fn comparison_line_state(&self) -> String {
        let mut text = format!(
            "active {:?}, open {}, busy {}, in progress {}, marks {:?}",
            self.active,
            self.comparison.open,
            self.comparison.busy,
            self.comparison.in_progress(),
            self.comparison
                .marks
                .as_ref()
                .map(|shown| shown.generations),
        );
        for (slot, pane) in self.panes.iter().enumerate() {
            text.push_str(&format!(
                "\n  pane {slot}: generation {}, listing {}, successful {:?}, pending {:?}, \
                 loading {}, tree {}, selection revision {:?} applied {:?} resolved {:?}, \
                 previews {}, selected {}, search note {:?}",
                pane.generation,
                pane.comparison_listing_generation(),
                pane.successful_generation,
                pane.pending
                    .as_ref()
                    .map(|request| (request.navigation, request.background)),
                pane.loading,
                pane.tree_view().is_some(),
                pane.selection_revision,
                pane.selection_applied,
                pane.selection_resolved,
                pane.selection_preview.len(),
                pane.selected.len(),
                self.search_note([PaneId::Left, PaneId::Right][slot]),
            ));
        }
        match &self.comparison.reported {
            None => text.push_str("\n  reported: none"),
            Some(reported) => {
                for (slot, pane) in self.panes.iter().enumerate() {
                    text.push_str(&format!(
                        "\n  reported side {slot}: {:?}, listing {} (shown {}), differences {}",
                        reported.lines[slot],
                        reported.listings[slot],
                        pane.comparison_listing_generation() == reported.listings[slot],
                        reported.differences[slot].len(),
                    ));
                }
            }
        }
        text
    }

    /// Select differences below `pane`: its selection becomes the rows the last
    /// comparison found different there. The rows are the ones compared, carried by
    /// path to a resort, a silent re-read or an inline tree expanded since. A panel
    /// that updates its listing or settles its selection takes them once it is done
    /// (`run_waiting_selections`). False when there is nothing to select, or they
    /// cannot be selected (it says why).
    pub(crate) fn select_comparison_differences(
        &mut self,
        pane: PaneId,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let slot = pane.index();
        let Some(reported) = self.shown_comparison() else {
            return false;
        };
        let differences = reported.differences[slot].clone();
        let compared_tree = reported.trees[slot].clone();
        if differences.is_empty() {
            return false;
        }
        let p = &self.panes[slot];
        if !p.takes_comparison_selection() {
            // A re-read or resort can keep the result visible while it loads.
            self.comparison.select_waiting[slot] = true;
            return true;
        }
        self.comparison.select_waiting[slot] = false;
        if let Some(view) = p.tree_view().cloned() {
            let replacement = match compared_tree {
                Some((compared, replacement)) if Arc::ptr_eq(&compared, &view) => Ok(replacement),
                _ => tree::differences(&view, &differences),
            };
            let replacement = match replacement {
                Ok(replacement) => replacement,
                Err(error) => {
                    self.desktop.report("Select differences", error.into());
                    return false;
                }
            };
            // The tree's own selection request: shown at once, acknowledged by its
            // worker, which refuses it for a tree whose rows changed meanwhile.
            return self.send_tree_selection(pane, TreeSelectionAction::Replace(replacement), send);
        }
        let selected = if Arc::ptr_eq(differences.basis(), p.display_index()) {
            differences
        } else {
            match differences.carried_to(p.display_index().clone()) {
                Ok(carried) => Arc::new(carried),
                Err(error) => {
                    self.desktop.report("Select differences", error.into());
                    return false;
                }
            }
        };
        let Some(serial) = self.comparison.seed_serial.checked_add(1) else {
            return false;
        };
        self.comparison.seed_serial = serial;
        let pane = &mut self.panes[slot];
        let seed = Arc::new(AuthoritativeSelection {
            id: serial,
            origin: SelectionOrigin {
                navigation: pane.selection_context,
                location: pane.path.clone(),
            },
            snapshot: selected.clone(),
        });
        self.retired
            .push(Box::new(self.comparison.seeds[slot].replace(seed)));
        pane.selection_revision.0 += 1;
        pane.selection_applied = pane.selection_revision;
        pane.selection_resolved = pane.selection_revision;
        pane.selection_dirty = true;
        pane.selection_preview.clear();
        self.retired
            .push(Box::new(mem::replace(&mut pane.selected, selected)));
        true
    }

    /// Whether Clear comparison has something to clear: a result line or marks.
    pub(crate) fn comparison_shown(&self) -> bool {
        self.comparison.marks.is_some()
            || [PaneId::Left, PaneId::Right]
                .into_iter()
                .any(|pane| self.comparison_note(pane).is_some())
    }

    /// Clear comparison: the marks leave both panels and the result line its panel.
    /// The selection the comparison made stays, as in Salamander. False when there
    /// was nothing to clear.
    pub(crate) fn clear_comparison(&mut self) -> bool {
        let shown = self.comparison_shown();
        self.retired.push(Box::new(self.comparison.reported.take()));
        self.retired.push(Box::new(self.comparison.marks.take()));
        self.comparison.select_waiting = [false; 2];
        shown
    }

    /// How to clear the comparison, for the result line's details.
    fn clear_hint(&self) -> String {
        let keys = self.shortcut_hint("panel.compare-clear");
        let keys = if keys.is_empty() {
            String::new()
        } else {
            format!(", {keys}")
        };
        format!(
            "The × at the right end of this line{keys} closes it in both panels and clears the marks. The selection stays. A changed listing, manual reload or new comparison also clears the marks."
        )
    }

    /// How the last comparison found `entry` in `pane`: 1 matches,
    /// 2 differs, 3 exists in this panel only, 4 not verified; 0 when there is
    /// nothing to show (another listing, or not compared).
    #[cfg(test)]
    pub(crate) fn comparison_mark(&self, pane: PaneId, entry: &Entry) -> i32 {
        self.comparison_badge(pane, entry, &entry.metadata).0
    }

    /// Marks that no longer describe both panels' listings are dropped, and so is a
    /// result that a panel can never show again: it holds the compared rows'
    /// selections.
    fn observe_comparison_marks(&mut self) {
        if self.comparison.marks.as_ref().is_some_and(|shown| {
            self.panes
                .iter()
                .zip(shown.generations)
                .any(|(pane, generation)| pane.comparison_listing_generation() != generation)
        }) {
            self.retired.push(Box::new(self.comparison.marks.take()));
        }
        if self.comparison.reported.as_ref().is_some_and(|reported| {
            self.panes
                .iter()
                .zip(reported.listings)
                .any(|(pane, listing)| !pane.may_show_comparison_of(listing))
        }) {
            self.retired.push(Box::new(self.comparison.reported.take()));
        }
    }

    /// A newer selection request in `pane` (the user's, or a copy's deselection; not a
    /// rebase) replaces a Select differences that waits for the panel: run later, it
    /// would overwrite that newer selection.
    pub(super) fn drop_waiting_comparison_selection(&mut self, pane: PaneId) {
        self.comparison.select_waiting[pane.index()] = false;
    }

    /// Select differences that waited for its panel (`select_waiting`) selects once
    /// the panel is ready, and is dropped when the result line went or a newer
    /// selection request came (`drop_waiting_comparison_selection`).
    fn run_waiting_selections(&mut self, send: &dyn Fn(Command) -> bool) {
        for pane in [PaneId::Left, PaneId::Right] {
            let slot = pane.index();
            if !self.comparison.select_waiting[slot] {
                continue;
            }
            if self.shown_comparison().is_none() {
                self.comparison.select_waiting[slot] = false;
            } else if self.panes[slot].takes_comparison_selection() {
                self.select_comparison_differences(pane, send);
            }
        }
    }

    pub(crate) fn open_comparison(&mut self) {
        // A new comparison would select differences in a folder hidden under
        // search results; a running one can still be reopened and cancelled.
        if !self.comparison.in_progress()
            && [PaneId::Left, PaneId::Right]
                .into_iter()
                .any(|pane| self.feed(pane).is_some())
        {
            self.feed_refuse("Compare directories");
            return;
        }
        if self.panes.iter().any(|p| !p.native_capabilities()) {
            self.desktop.report(
                "Compare directories unavailable",
                "Both panels must show ordinary folders, not an archive or a network location."
                    .into(),
            );
            return;
        }
        self.comparison.open = true;
        self.comparison.error.clear();
        if !self.comparison.running() {
            self.comparison.summary.clear();
        }
    }

    pub(crate) fn submit_comparison(
        &mut self,
        choices: CompareDirectoriesPreferences,
        send: &dyn Fn(Command) -> bool,
    ) {
        if self.comparison.busy || self.panes.iter().any(|pane| !pane.native_capabilities()) {
            return;
        }
        let options = choices.options();
        if let Err(error) = choices.validate().and_then(|()| options.validate()) {
            self.comparison.error = error.into();
            return;
        }
        // Valid choices are kept for the next comparison and the next session, also
        // when the panels cannot be compared yet.
        self.remember_comparison_choices(choices, send);
        if [PaneId::Left, PaneId::Right]
            .iter()
            .any(|pane| self.visible_directory(*pane).is_none())
        {
            self.comparison.error =
                "Wait until both panels have finished loading their folders.".into();
            return;
        }
        if self.panes[0].path == self.panes[1].path {
            self.comparison.error =
                "Both panels show the same folder. Open another folder in one of them.".into();
            return;
        }
        self.comparison.options = options;
        self.comparison.progress = None;
        self.comparison.error.clear();
        self.comparison.summary.clear();
        self.retired.push(Box::new(self.comparison.reported.take()));
        self.retired.push(Box::new(self.comparison.marks.take()));
        self.comparison.select_waiting = [false; 2];
        for pane in [PaneId::Left, PaneId::Right] {
            self.change_search_query(pane, "", send);
        }
        self.comparison.busy = true;
        self.comparison.waiting = true;
        self.flush_comparison(send);
        // A quick comparison's result is the panels' selection: the dialog gets out of
        // the way at once. A long one keeps the dialog open with its progress and
        // Cancel until it ends.
        if !self.comparison.running() {
            self.comparison.open = false;
        }
    }

    /// Saves the dialog's choices in the settings when they changed.
    fn remember_comparison_choices(
        &mut self,
        choices: CompareDirectoriesPreferences,
        send: &dyn Fn(Command) -> bool,
    ) {
        if self.preferences.values.compare_directories == choices {
            return;
        }
        self.preferences.edited.compare_directories = true;
        let preferences = UserPreferences {
            compare_directories: choices,
            ..self.preferences.values.clone()
        };
        self.update_preferences(preferences, send);
    }

    /// Cancel (the button, Escape) or Close: a running comparison stops and changes
    /// nothing; the dialog closes.
    pub(crate) fn cancel_comparison(&mut self, send: &dyn Fn(Command) -> bool) {
        if let Some(request) = self.comparison.pending.take() {
            self.comparison.cancellation = Some(request.id);
            self.retired.push(Box::new(request));
        }
        self.comparison.waiting = false;
        self.comparison.busy = false;
        self.comparison.progress = None;
        self.comparison.open = false;
        self.flush_comparison(send);
    }

    fn comparison_current(&self, request: &CompareRequest) -> bool {
        request.sides.iter().enumerate().all(|(slot, side)| {
            let pane = &self.panes[slot];
            !pane.loading
                && !pane.search.pending
                && !pane.search_view_waiting()
                && match (&side.tree, pane.tree_view()) {
                    (Some(captured), Some(current)) => Arc::ptr_eq(captured, current),
                    (None, None) => true,
                    _ => false,
                }
                && pane.search.view_revision == side.view_revision
                && pane.successful_generation == Some(side.source.navigation)
                && pane.path == side.source.path
                && Arc::ptr_eq(&pane.entries, &side.source.entries)
                && Arc::ptr_eq(pane.display_index(), &side.view)
        })
    }

    /// The comparison stopped without a result: the dialog says why when it is open.
    fn comparison_stopped(&mut self, title: &str, message: &str) {
        self.comparison.busy = false;
        self.comparison.progress = None;
        self.report_comparison(title, message.into());
    }

    pub fn flush_comparison(&mut self, send: &dyn Fn(Command) -> bool) {
        self.observe_comparison_marks();
        self.run_waiting_selections(send);
        if self
            .comparison
            .pending
            .as_ref()
            .is_some_and(|request| !self.comparison_current(request))
        {
            let request = self.comparison.pending.take().unwrap();
            self.comparison.cancellation = Some(request.id);
            self.retired.push(Box::new(request));
            self.comparison_stopped(
                "Directory comparison cancelled",
                "Comparison cancelled because a panel or selection changed.",
            );
        }
        if let Some(id) = self.comparison.cancellation
            && send(Command::CancelComparison(id))
        {
            self.comparison.cancellation = None;
        }
        if !self.comparison.waiting {
            return;
        }
        let mut sides = Vec::with_capacity(2);
        for pane in [PaneId::Left, PaneId::Right] {
            let Some(source) = self.visible_directory(pane) else {
                self.comparison.waiting = false;
                self.comparison_stopped(
                    "Directory comparison cancelled",
                    "Comparison cancelled because a panel's folder changed.",
                );
                return;
            };
            let p = &self.panes[pane.index()];
            if p.tree.unavailable {
                // A dropped tree session never becomes ready; the panel is listed
                // again instead, and that re-read must not wait for this request.
                self.comparison.waiting = false;
                self.comparison_stopped(
                    "Directory comparison cancelled",
                    "Comparison cancelled because a panel or selection changed.",
                );
                return;
            }
            if p.search.pending || p.search_view_waiting() || !tree::selection_ready(p) {
                return;
            }
            sides.push(CompareSide {
                source,
                tree: p.tree_view().cloned(),
                view: p.display_index().clone(),
                view_revision: p.search.view_revision,
            });
        }
        let Some(next) = self.comparison.next.checked_add(1) else {
            self.comparison.waiting = false;
            self.comparison_stopped(
                "Directory comparison failed",
                "Comparison identities are exhausted.",
            );
            return;
        };
        let request = CompareRequest {
            id: CompareId(next),
            sides: sides.try_into().unwrap(),
            options: self.comparison.options.clone(),
        };
        if send(Command::CompareDirectories(request.clone())) {
            self.comparison.next = next;
            self.comparison.pending = Some(Arc::new(request));
            self.comparison.waiting = false;
        }
    }

    pub(super) fn apply_comparison_event(&mut self, event: Event) -> Option<Event> {
        let (id, result) = match event {
            Event::DirectoriesCompared { id, result } => (id, result),
            Event::ComparisonProgress { id, progress } => {
                if self
                    .comparison
                    .pending
                    .as_ref()
                    .is_some_and(|request| request.id == id)
                {
                    self.retired
                        .push(Box::new(self.comparison.progress.replace(progress)));
                } else {
                    self.retired.push(Box::new(progress));
                }
                return None;
            }
            event => return Some(event),
        };
        let Some(request) = self
            .comparison
            .pending
            .as_ref()
            .filter(|request| request.id == id)
        else {
            self.retired.push(Box::new(result));
            return None;
        };
        let valid = self.comparison_current(request);
        let long = self.comparison.running();
        self.retired.push(Box::new(self.comparison.pending.take()));
        self.retired.push(Box::new(self.comparison.progress.take()));
        self.comparison.busy = false;
        if !valid {
            self.report_comparison(
                "Directory comparison cancelled",
                "Comparison discarded because a panel or selection changed.".into(),
            );
            self.retired.push(Box::new(result));
            return None;
        }
        match result {
            Err(error) => {
                let message = crate::error_presentation::describe(&error);
                self.report_comparison("Directory comparison failed", message);
            }
            Ok(result) => {
                if !self.comparison_current(&result.request) || !tree::result_matches(&result) {
                    self.report_comparison(
                        "Directory comparison cancelled",
                        "Comparison no longer matches the displayed panels.".into(),
                    );
                    self.retired.push(Box::new(result));
                    return None;
                }
                // Nothing is selected: the marks show the result, a line below each
                // panel says what differs there, and its Select differences selects it.
                let summary = summary(&result, &self.number_locale);
                let mut details = summary.clone();
                let clear = self.clear_hint();
                let mut lines = [PaneId::Left, PaneId::Right]
                    .map(|pane| status_line(&result, pane, &self.number_locale));
                if result.marks.is_some() {
                    // Marks stay until cleared: the line says how.
                    let key = self.shortcut_key("panel.compare-clear");
                    for line in &mut lines {
                        if key.is_empty() {
                            line.push_str(" · × clears the marks");
                        } else {
                            line.push_str(&format!(" · {key} or × clears the marks"));
                        }
                    }
                    details.push_str("\n\nPoint at a mark to see what differs. ");
                    details.push_str(&clear);
                }
                let trees = [0, 1].map(|slot| {
                    result.request.sides[slot]
                        .tree
                        .clone()
                        .zip(result.tree_replacements[slot].clone())
                });
                self.retired
                    .push(Box::new(self.comparison.reported.replace(Reported {
                        lines,
                        details,
                        listings: [0, 1].map(|slot| self.panes[slot].generation),
                        recursive: result.request.options.recursive,
                        differences: result.selections.clone(),
                        trees,
                    })));
                if let Some(marks) = &result.marks {
                    let generations = [0, 1].map(|slot| self.panes[slot].generation);
                    self.retired
                        .push(Box::new(self.comparison.marks.replace(ShownMarks {
                            marks: marks.clone(),
                            generations,
                            options: result.request.options.clone(),
                        })));
                }
                if long && (result.errors > 0 || result.limited) {
                    self.comparison.summary = summary;
                } else {
                    self.comparison.open = false;
                }
                self.retired.push(Box::new(result));
            }
        }
        None
    }
}

/// The result's details: the line's tooltip, and the dialog's summary when the
/// comparison could not compare everything.
fn summary(result: &CompareResult, locale: &NumberLocale) -> String {
    let options = &result.request.options;
    let count = |value: u64| locale.format_u64(value);
    let mut text = if result.identical() {
        identical_text(options).to_owned()
    } else {
        format!(
            "Differences: {} in the left panel, {} in the right panel. Select differences selects them in its panel: of a pair of files, the larger or newer one, or both when contents or attributes differ; entries in one panel only; with subfolders, a folder with differences inside in both panels.",
            count(result.selections[0].len() as u64),
            count(result.selections[1].len() as u64),
        )
    };
    if options.recursive {
        text.push_str(&format!(
            " Folders compared: {} ({} folder pairs and {} file pairs inside); with differences: {}.",
            count(result.compared_folders as u64),
            count(result.walked_folders),
            count(result.walked_files),
            count(result.differing_folders as u64),
        ));
    }
    if options.by_content {
        text.push_str(&format!(
            " Files read byte by byte: {} pairs ({}); different contents: {}.",
            count(result.content_files),
            crate::format_size(result.content_bytes, locale),
            count(result.content_differences as u64)
        ));
    }
    if result.dst_shifts > 0 {
        text.push_str(&format!(
            " {}",
            dst_text(result.dst_shifts, options.ignore_dst_shifts, locale)
        ));
    }
    if result.unknown > 0 || result.ambiguous > 0 {
        text.push_str(&format!(
            " Unknown metadata or not verified: {}. Names that differ only in case: {}.",
            count(result.unknown as u64),
            count(result.ambiguous as u64)
        ));
    }
    if result.skipped > 0 {
        text.push_str(&format!(
            " Links and special files matched by name only: {}.",
            count(result.skipped)
        ));
    }
    if result.limited {
        text.push_str(
            " A size limit ended part of the folder walk; the folders it did not finish count as differences.",
        );
    }
    if result.errors > 0 {
        text.push_str(&format!(
            " Not readable: {} (their folders or files count as differences).",
            count(result.errors)
        ));
        for error in &result.diagnostics {
            text.push_str("\n\n");
            text.push_str(&crate::error_presentation::describe(error));
        }
    }
    text
}

/// Salamander's verdict when nothing differs.
fn identical_text(options: &CompareOptions) -> &'static str {
    if options.by_content {
        "The files in the two folders are identical."
    } else {
        "The files in the two folders appear to be identical."
    }
}

fn dst_text(shifts: u64, ignored: bool, locale: &NumberLocale) -> String {
    let pairs = if shifts == 1 { "pair" } else { "pairs" };
    if ignored {
        format!(
            "{} file {pairs} one or two hours apart (daylight saving) counted as equal.",
            locale.format_u64(shifts)
        )
    } else {
        format!(
            "{} file {pairs} differ by exactly one or two hours, probably daylight saving; Compare directories can ignore that.",
            locale.format_u64(shifts)
        )
    }
}

/// The running comparison's progress for the dialog: the percent done (when it can be
/// told) and the counts, the bytes read, and the fraction done (below zero when it cannot
/// be told).
pub(crate) fn progress_texts(
    progress: Option<&CompareProgress>,
    locale: &NumberLocale,
) -> (String, String, f32) {
    let Some(progress) = progress else {
        return ("Starting…".into(), String::new(), -1.0);
    };
    let count = |value: u64| locale.format_u64(value);
    let mut counts = progress
        .percent()
        .map(|percent| format!("{percent}% · "))
        .unwrap_or_default();
    counts.push_str(&if progress.top_total > 0 {
        format!(
            "Folder {} of {} · {} folders and {} files compared",
            count((progress.top_done + 1).min(progress.top_total)),
            count(progress.top_total),
            count(progress.folders),
            count(progress.files),
        )
    } else {
        "Comparing the displayed files".to_owned()
    });
    counts.push_str(&format!(
        " · {} {} found",
        count(progress.differences),
        if progress.differences == 1 {
            "difference"
        } else {
            "differences"
        }
    ));
    let detail = if progress.content_files_total > 0 {
        format!(
            "Contents: {} of {} file pairs read · {} of {}",
            count(progress.content_files),
            count(progress.content_files_total),
            crate::format_size(progress.content_bytes, locale),
            crate::format_size(progress.content_bytes_total, locale)
        )
    } else {
        String::new()
    };
    (counts, detail, progress.fraction().unwrap_or(-1.0))
}

/// "12 differences", "1 difference".
fn differences(count: usize, locale: &NumberLocale) -> String {
    format!(
        "{} {}",
        locale.format_u64(count as u64),
        if count == 1 {
            "difference"
        } else {
            "differences"
        }
    )
}

/// "Compared: …" below `pane`, with the differences Select differences selects in
/// each panel (this panel's first).
fn status_line(result: &CompareResult, pane: PaneId, locale: &NumberLocale) -> String {
    let options = &result.request.options;
    if result.identical() {
        let mut line = format!("Compared: {}", identical_text(options));
        if result.dst_shifts > 0 {
            line.push_str(&format!(
                " · {} one- or two-hour shifts ignored",
                locale.format_u64(result.dst_shifts)
            ));
        }
        return line;
    }
    let count = |value: usize| locale.format_u64(value as u64);
    let [left, right] = result
        .selections
        .each_ref()
        .map(|selection| selection.len());
    let (here, there, other) = match pane {
        PaneId::Left => (left, right, "right"),
        PaneId::Right => (right, left, "left"),
    };
    let mut line = format!(
        "Compared: {} here, {} in the {other} panel",
        differences(here, locale),
        count(there)
    );
    if options.recursive {
        line.push_str(&format!(
            " · {} of {} folders differ",
            count(result.differing_folders),
            count(result.compared_folders)
        ));
    }
    if result.content_differences > 0 {
        line.push_str(&format!(
            " · {} with different contents",
            count(result.content_differences)
        ));
    }
    if result.dst_shifts > 0 {
        line.push_str(&format!(
            " · {} one- or two-hour time {}",
            locale.format_u64(result.dst_shifts),
            if options.ignore_dst_shifts {
                "shifts ignored"
            } else {
                "differences (daylight saving?)"
            }
        ));
    }
    if result.unknown > 0 {
        line.push_str(&format!(" · {} not verified", count(result.unknown)));
    }
    if result.ambiguous > 0 {
        line.push_str(&format!(
            " · {} names differ only in case",
            count(result.ambiguous)
        ));
    }
    if result.errors > 0 {
        line.push_str(&format!(
            " · {} not readable",
            locale.format_u64(result.errors)
        ));
    }
    if result.limited {
        line.push_str(" · stopped at a size limit");
    }
    line
}
