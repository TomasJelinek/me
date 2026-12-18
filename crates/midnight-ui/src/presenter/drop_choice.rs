//! Between release and confirmation, keep the exact row identity for a right
//! drag, then the backend's reserved token for a Copy/Move dialog.
use super::*;
use copy_dialog::{CopyDraft, CopyDraftInput, DraftItems};

impl Presenter {
    pub(super) fn show_drop_dialog(&self, origin: Option<&DragOrigin>, confirm_move: bool) -> bool {
        origin.is_some_and(|origin| origin.options)
            || match self.drop_confirmation() {
                DropConfirmation::Never => false,
                DropConfirmation::WhenAdvisable => confirm_move,
                DropConfirmation::Always => true,
            }
    }

    pub(crate) fn hold_drop_menu(
        &mut self,
        target: InternalDropDestination,
        intent: InternalDropIntent,
    ) -> i32 {
        let suggested = match self.drag_preview_status() {
            preview::Status::Allowed(TransferIntent::Move) => InternalDropIntent::Move,
            preview::Status::Pending if intent == InternalDropIntent::Move => {
                InternalDropIntent::Move
            }
            _ => InternalDropIntent::Copy,
        };
        let Some(origin) = self
            .drag_drop
            .lifecycle
            .active()
            .filter(|g| g.phase == Phase::Ready && self.drag_drop.pointer_down)
            .and_then(|g| self.drag_drop.origins.get_mut(&DragId(g.id)))
        else {
            self.retired.push(Box::new(target));
            return 0;
        };
        let archive = origin.archive.is_some();
        origin.menu = Some((target, suggested));
        self.drag_drop.pointer_down = false;
        self.drag_drop.hover = None;
        self.cancel_drag_preview();
        if archive {
            3
        } else if suggested == InternalDropIntent::Move {
            2
        } else {
            1
        }
    }

    pub(crate) fn choose_drop(&mut self, choice: i32, send: &dyn Fn(Command) -> bool) {
        let Some(origin) = self
            .drag_drop
            .lifecycle
            .active()
            .and_then(|g| self.drag_drop.origins.get_mut(&DragId(g.id)))
        else {
            return;
        };
        let Some((target, suggested)) = origin.menu.take() else {
            return;
        };
        let intent = match choice {
            0 => InternalDropIntent::Copy,
            1 if origin.archive.is_none() => InternalDropIntent::Move,
            2 => {
                origin.options = true;
                suggested
            }
            _ => {
                self.retired.push(Box::new(target));
                self.cancel_file_drag(send);
                return;
            }
        };
        // Same stamp, destination and worker checks as on a primary-button release.
        self.release_file_drag(Some(target), intent, send);
    }

    pub(super) fn open_drop_draft(
        &mut self,
        token: DropToken,
        origin: Option<DragOrigin>,
        count: usize,
        destination: PathBuf,
        intent: TransferIntent,
        send: &dyn Fn(Command) -> bool,
    ) {
        if self.copies.draft.is_some() || self.copies.tree_pending.is_some() {
            self.drag_drop.rejected.push_back(token);
            self.retired.push(Box::new(origin));
            self.desktop
                .confirm("Finish the open Copy or Move dialog, then drop again.".into());
            return;
        }
        let internal = origin.is_some();
        let (capture, source_folder, item) = match origin {
            Some(origin) => (origin.capture, origin.folder, origin.item),
            None => (self.capture_copy_origins(), None, None),
        };
        self.drag_drop.draft_origins = Some((token, capture));
        let request = self.desktop.request();
        let source = match &source_folder {
            Some(folder) => folder.to_string_lossy().into_owned(),
            None if internal => "Dragged items".into(),
            None => "Items from another application".into(),
        };
        self.copies.draft = Some(CopyDraft {
            token: format!("copy-draft:{}", request.0),
            input: CopyDraftInput::Drop {
                token,
                count,
                internal,
            },
            source,
            destination,
            items: item
                .filter(|_| count == 1)
                .unwrap_or(DraftItems::Dropped(count as u64)),
            error: String::new(),
            intent,
            retire_requested: false,
            source_folder: source_folder.clone(),
        });
        self.inspect_copy_draft_links(source_folder, send);
    }

    // A successful submission consumes the token. All other ways out of
    // the dialog release its reservation, including deferred cancellation.
    pub(in crate::presenter) fn finish_drop_draft(&mut self, job: Option<OperationId>) {
        let Some((token, origins)) = self.drag_drop.draft_origins.take() else {
            return;
        };
        if let Some(id) = job {
            self.track_captured_copy_selection(id, origins);
            self.copies.drop_jobs.insert(id);
        } else {
            self.drag_drop.rejected.push_back(token);
            self.retired.push(Box::new(origins));
        }
    }
}
