//! An archive gesture carries the same opaque selection as F5. It never gives
//! a native drag session a display name or the path of the archive itself.
use super::*;
use copy_dialog::{CopyDraft, CopyDraftInput};

impl Presenter {
    pub(super) fn archive_drag(&self, id: DragId) -> Option<&CopyDraft> {
        self.drag_drop.origins.get(&id)?.archive.as_deref()
    }

    pub(super) fn begin_archive_drag(&mut self, pane: PaneId, row: usize, identity: &str) -> bool {
        let p = &self.panes[pane.index()];
        let Some(entry) = row
            .checked_sub(p.parent_offset())
            .and_then(|row| p.display_entry(row))
        else {
            return false;
        };
        if entry.virtual_node.is_none() || p.row_identity(entry) != identity || p.archive_request {
            return false;
        }
        let Some(draft) = self.archive_copy_draft(pane, Some(entry.id)) else {
            return false;
        };
        let Some(id) = self.start_file_drag(pane, row) else {
            self.retired.push(Box::new(draft));
            return false;
        };
        self.drag_drop.item_count = draft.input.roots();
        self.drag_drop
            .origins
            .get_mut(&id)
            .expect("new gesture")
            .archive = Some(Box::new(draft));
        self.drag_drop.gesture_fallback = true;
        self.drag_drop.lifecycle.prepared(id.0)
    }

    /// Check the exact parent again at release. A virtual parent inside an
    /// archive (including an enclosing archive) cannot accept a write.
    pub(super) fn archive_drop_folder(
        &self,
        id: DragId,
        target: Option<&InternalDropDestination>,
        intent: InternalDropIntent,
    ) -> Option<&Path> {
        let InternalDropDestination::PanelParent { pane, navigation } = target? else {
            return None;
        };
        let p = &self.panes[pane.index()];
        if intent == InternalDropIntent::Move
            || self.operations.closing
            || self.drag_drop.closed
            || self.feed(*pane).is_some()
            || p.loading
            || !p.rows_settled()
            || p.successful_generation != Some(*navigation)
            || p.generation != navigation.0
        {
            return None;
        }
        let CopyDraftInput::Archive(source) = &self.archive_drag(id)?.input else {
            return None;
        };
        if let Some(archive) = &p.archive {
            let location = &archive.location;
            return (location.directory == 1
                && location.parent().is_none()
                && location.mount_id() == source.location.mount_id()
                && location.address.container.parent() == Some(archive.origin.as_path())
                && archive.origin.is_absolute())
            .then_some(archive.origin.as_path());
        }
        if p.native_capabilities() && p.native_parent_drop() {
            return p.path.parent().filter(|path| path.is_absolute());
        }
        None
    }

    pub(super) fn submit_archive_drop(
        &mut self,
        id: DragId,
        pane: PaneId,
        destination: PathBuf,
        send: &dyn Fn(Command) -> bool,
    ) {
        let show_dialog = self.show_drop_dialog(self.drag_drop.origins.get(&id), false);
        let mut draft = self
            .drag_drop
            .origins
            .get_mut(&id)
            .and_then(|origin| origin.archive.take())
            .expect("validated archive gesture");
        draft.destination = destination.clone();
        let Some(draft) = self.copy_needs_archive_password(pane, *draft) else {
            return;
        };
        if show_dialog {
            self.open_archive_copy_draft(draft);
            return;
        }
        let count = draft.input.roots() as u64;
        let CopyDraftInput::Archive(mut request) = draft.input else {
            unreachable!("archive gesture")
        };
        request.destination = destination.clone();
        request.verification = self.transfer_verification();
        if self.submit_copy(
            destination,
            count,
            move |id| {
                request.id = id;
                Command::EnqueueArchiveCopy(*request)
            },
            send,
        ) {
            self.copies
                .drop_jobs
                .insert(OperationId(self.operations.next_id));
            self.desktop
                .confirm("Copy queued. See Jobs for details.".into());
        }
    }
}
