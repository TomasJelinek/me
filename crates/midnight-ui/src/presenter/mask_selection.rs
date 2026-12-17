//! Select and deselect by pattern (keypad + and −) and the keypad's invert (*).
//! A worker validates the submitted pattern before it is applied and remembered.
//! Selection workers match only the rows the panel shows.
use super::*;

#[cfg(test)]
#[path = "mask_selection_tests.rs"]
mod tests;

#[derive(Default)]
pub(crate) struct MaskDialogState {
    pub(crate) open: bool,
    /// Each opening has a new identity; stale dialog callbacks are ignored.
    pub(crate) generation: u64,
    pane: Option<PaneId>,
    pub(crate) select: bool,
    pub(crate) mode: FilterMode,
    pub(crate) case_sensitive: bool,
    pub(crate) pattern: String,
    pub(crate) folders: bool,
    pub(crate) error: String,
    /// The identity of the last backend check; it only grows, across openings too.
    checks: u64,
    /// The check of the mask that OK submitted, until its answer.
    pending: Option<u64>,
    /// A mask the backend accepted, applied once a sender is at hand.
    accepted: Option<MaskValidationRequest>,
    feed: Option<(u64, u64)>,
}

impl Presenter {
    /// Ctrl+= or keypad + (`select`), Ctrl+− or keypad − opens the dialog for `pane`
    /// with the last choices.
    pub(crate) fn open_mask_selection(&mut self, pane: PaneId, select: bool) {
        let feed = self
            .feed(pane)
            .map(|feed| (feed.rows_serial, feed.projection.view_revision));
        let p = &mut self.panes[pane.index()];
        if feed.is_none() && (p.network.is_some() || p.network_request) {
            p.set_error(
                "Network locations cannot be selected by mask.",
                &mut self.retired,
            );
            return;
        }
        let Some(generation) = self.mask_dialog.generation.checked_add(1) else {
            return;
        };
        let saved = &self.preferences.values.mask_selection;
        let pattern = saved.pattern.clone();
        let folders = saved.folders;
        let checks = self.mask_dialog.checks;
        self.retired.push(Box::new(mem::replace(
            &mut self.mask_dialog,
            MaskDialogState {
                open: true,
                generation,
                pane: Some(pane),
                select,
                mode: saved.mode,
                case_sensitive: saved.case_sensitive,
                pattern,
                folders,
                error: String::new(),
                checks,
                pending: None,
                accepted: None,
                feed,
            },
        )));
    }

    pub(crate) fn cancel_mask_selection(&mut self) {
        self.mask_dialog.open = false;
        self.mask_dialog.error.clear();
        self.mask_dialog.pending = None;
        self.mask_dialog.accepted = None;
    }

    /// Check input bounds and mask grammar, then ask the backend to compile the
    /// pattern. The dialog stays open until the answer (`apply_mask_event`).
    pub(crate) fn submit_mask_selection(
        &mut self,
        mode: FilterMode,
        pattern: &str,
        case_sensitive: bool,
        folders: bool,
        send: &dyn Fn(Command) -> bool,
    ) {
        let Some(pane) = self.mask_dialog.pane.filter(|_| self.mask_dialog.open) else {
            return;
        };
        if self.mask_feed_refuses(pane) {
            return;
        }
        self.mask_dialog.mode = mode;
        self.mask_dialog.case_sensitive = case_sensitive;
        pattern.clone_into(&mut self.mask_dialog.pattern);
        self.mask_dialog.folders = folders;
        self.mask_dialog.error.clear();
        // A new OK replaces a check that is still under way.
        self.mask_dialog.pending = None;
        self.mask_dialog.accepted = None;
        if pattern.trim().is_empty() {
            self.mask_dialog.error = match mode {
                FilterMode::Masks => "Enter a mask, for example *.txt or *.jpg;*.png.",
                FilterMode::Regex => "Enter a regular expression.",
                FilterMode::Expression => "Enter a metadata expression.",
            }
            .into();
            return;
        }
        let choices = MaskSelectionPreferences {
            mode,
            case_sensitive,
            pattern: pattern.to_owned(),
            folders,
        };
        if let Err(error) = choices.validate_pattern() {
            self.mask_dialog.error = error.into();
            return;
        }
        let Some(id) = self.mask_dialog.checks.checked_add(1) else {
            self.mask_dialog.error = "Mask check identities are exhausted.".into();
            return;
        };
        if send(Command::ValidateSelectionMask(MaskValidationRequest {
            id,
            choices,
        })) {
            self.mask_dialog.checks = id;
            self.mask_dialog.pending = Some(id);
        } else {
            self.mask_dialog.error = "The command queue is busy. Try OK again.".into();
        }
    }

    /// Search results fed to `pane` since the dialog opened hide its folder: say so
    /// and close the dialog.
    fn mask_feed_refuses(&mut self, pane: PaneId) -> bool {
        if self
            .feed(pane)
            .map(|feed| (feed.rows_serial, feed.projection.view_revision))
            == self.mask_dialog.feed
        {
            return false;
        }
        self.desktop.report("Select by mask", "The panel's result list changed. Reopen Select or Deselect by mask for its current rows.".into());
        self.cancel_mask_selection();
        true
    }

    /// The backend's answer to the dialog's last check. A refused mask keeps the
    /// dialog open with the reason; an accepted one waits for `flush_mask_selection`.
    /// Answers to an earlier OK or a closed dialog are dropped.
    pub(super) fn apply_mask_event(&mut self, event: Event) -> Option<Event> {
        let Event::SelectionMaskValidated { request, result } = event else {
            return Some(event);
        };
        if self.mask_dialog.open && self.mask_dialog.pending == Some(request.id) {
            self.mask_dialog.pending = None;
            match result {
                Ok(()) => self.mask_dialog.accepted = Some(request),
                Err(reason) => self.mask_dialog.error = reason,
            }
        }
        None
    }

    /// Mark or unmark the rows that match an accepted mask, close the dialog and
    /// remember the mask and folder choice.
    pub(super) fn flush_mask_selection(&mut self, send: &dyn Fn(Command) -> bool) {
        let Some(request) = self.mask_dialog.accepted.take() else {
            return;
        };
        let Some(pane) = self.mask_dialog.pane.filter(|_| self.mask_dialog.open) else {
            return;
        };
        // Search results fed to the panel during the check hide its folder.
        if self.mask_feed_refuses(pane) {
            return;
        }
        let choices = request.choices;
        let mask = Arc::new(MaskSelection {
            mode: choices.mode,
            case_sensitive: choices.case_sensitive,
            pattern: choices.pattern.clone(),
            select: self.mask_dialog.select,
            folders: choices.folders,
        });
        if !self.send_mask_selection(pane, mask, send) {
            self.mask_dialog.error =
                "The panel is still loading or busy. Try OK again in a moment.".into();
            return;
        }
        self.mask_dialog.open = false;
        if self.preferences.values.mask_selection != choices {
            self.preferences.edited.mask_selection = true;
            let preferences = UserPreferences {
                mask_selection: choices,
                ..self.preferences.values.clone()
            };
            self.update_preferences(preferences, send);
        }
    }

    /// Flat native folders, archives and inline trees each resolve the mask on
    /// their own selection worker against the rows they currently show.
    fn send_mask_selection(
        &mut self,
        pane: PaneId,
        mask: Arc<MaskSelection>,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        if self.feed(pane).is_some() {
            return self.request_feed_mask(pane, mask, send);
        }
        let p = &self.panes[pane.index()];
        if p.tree_view().is_some() {
            return self.send_tree_selection(pane, TreeSelectionAction::Mask(mask), send);
        }
        if p.network.is_some() || p.network_request {
            return false;
        }
        if p.archive.is_some() {
            return self.archive_bulk_selection(pane, ArchiveSelectionAction::Mask(mask), send);
        }
        // Names come from a complete view; a streaming listing has none yet.
        if p.showing_stream() || p.search_view_waiting() {
            return false;
        }
        let entries = (mask.mode == FilterMode::Expression).then(|| p.entries.clone());
        self.send_selection(pane, SelectionAction::Mask(mask, entries), send)
    }

    /// Keypad *: invert files, and folders too when Select by mask includes them.
    pub(crate) fn mask_invert_operation(&self) -> SelectionOperation {
        if self.preferences.values.mask_selection.folders {
            SelectionOperation::InvertAll
        } else {
            SelectionOperation::Invert
        }
    }
}
