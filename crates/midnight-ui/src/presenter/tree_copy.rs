//! F5/F6 retain exact occurrences and intent while the backend captures provider ownership.
use super::*;

pub(super) struct Pending {
    intent: TransferIntent,
    capture: tree_capture::Capture,
    source: String,
    destination: PathBuf,
    /// What the dialog's first line names: the marked rows, or the one row F5 named.
    items: copy_dialog::DraftItems,
    directory_links_available: bool,
    retry: Option<Retry>,
}

/// The backend refused the capture with a retryable answer: its command queue was
/// full, or a newer publication of the tree replaced the captured view in flight.
/// The capture is sent again, moved to that publication once it is shown.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Retry {
    /// Refused just now: the next flush only waits, so a publication still in
    /// flight can arrive before the same view is sent again.
    Deferred,
    Due,
}

impl Pending {
    pub(super) fn is_cancelled(&self) -> bool {
        self.capture.cancel.is_cancelled()
    }
}

impl Presenter {
    pub(super) fn request_tree_transfer(
        &mut self,
        pane: PaneId,
        intent: TransferIntent,
        send: &dyn Fn(Command) -> bool,
    ) {
        if !self.owned_command_scope_available() || self.copies.tree_pending.is_some() {
            return;
        }
        let p = &self.panes[pane.index()];
        let Some(capture) = tree_capture::Capture::new(p) else {
            return;
        };
        self.copies.tree_pending = Some(Pending {
            intent,
            capture,
            source: p.archive.as_ref().map_or_else(
                || p.display_path().to_string_lossy().into_owned(),
                |archive| archive.location.display_text(),
            ),
            destination: self.panes[pane.other().index()].display_path().to_owned(),
            items: copy_dialog::DraftItems::counted(0, 0, None),
            directory_links_available: p.native_capabilities(),
            retry: None,
        });
        self.flush_tree_transfer(send);
    }

    pub(super) fn cancel_tree_transfer(&mut self, pane: Option<PaneId>) {
        if !self.owned_command_scope_available() {
            if let Some(pending) =
                self.copies.tree_pending.as_ref().filter(|pending| {
                    pane.is_none_or(|pane| pending.capture.view.stamp.pane == pane)
                })
            {
                pending.capture.cancel.cancel();
            }
            return;
        }
        self.retire_tree_transfer(pane);
    }

    pub(super) fn retire_tree_transfer(&mut self, pane: Option<PaneId>) {
        if self
            .copies
            .tree_pending
            .as_ref()
            .is_some_and(|pending| pane.is_none_or(|pane| pending.capture.view.stamp.pane == pane))
        {
            let pending = self
                .copies
                .tree_pending
                .take()
                .expect("matched pending copy");
            pending.capture.cancel.cancel();
            self.retired.push(Box::new(pending));
        }
    }

    pub(super) fn flush_tree_transfer(&mut self, send: &dyn Fn(Command) -> bool) {
        if !self.owned_command_scope_available() {
            return;
        }
        let Some(mut pending) = self.copies.tree_pending.take() else {
            return;
        };
        let pane = pending.capture.view.stamp.pane;
        if let Some(retry) = pending.retry {
            let p = &self.panes[pane.index()];
            if !p
                .tree_view()
                .is_some_and(|view| Arc::ptr_eq(view, &pending.capture.view))
            {
                let Some(capture) = pending.capture.rebased(p) else {
                    let action = if pending.intent == TransferIntent::Move {
                        "Move"
                    } else {
                        "Copy"
                    };
                    self.report_tree_capture_lost(
                        &pending.capture.view,
                        &pending.capture.cancel,
                        action,
                    );
                    pending.capture.cancel.cancel();
                    self.retired.push(Box::new(pending));
                    return;
                };
                let refused = mem::replace(&mut pending.capture, capture);
                self.retired.push(Box::new(refused));
                pending.retry = Some(Retry::Due);
            } else if retry == Retry::Deferred {
                pending.retry = Some(Retry::Due);
                self.copies.tree_pending = Some(pending);
                return;
            }
        }
        let p = &mut self.panes[pane.index()];
        let (request, publication) = match pending.capture.status(p, self.operations.closing) {
            tree_capture::Status::Ready(request, publication) => (request, publication),
            tree_capture::Status::Waiting => {
                self.copies.tree_pending = Some(pending);
                return;
            }
            status => {
                if matches!(status, tree_capture::Status::SelectionChanged) {
                    p.set_error(
                        "Selection changed before the transfer could capture it. Try again.",
                        &mut self.retired,
                    );
                }
                pending.capture.cancel.cancel();
                self.retired.push(Box::new(pending));
                return;
            }
        };
        let count = publication.selection.len();
        let named_row = if count == 0 {
            pending.capture.fallback
        } else if count == 1 {
            publication
                .selection
                .bits()
                .iter()
                .enumerate()
                .find(|(_, word)| **word != 0)
                .and_then(|(word, bits)| {
                    pending
                        .capture
                        .view
                        .rows
                        .get(word * 64 + bits.trailing_zeros() as usize)
                })
                .map(|row| row.id)
        } else {
            None
        };
        pending.items = named_row
            .and_then(|id| pending.capture.view.index.row_positions.get(&id))
            .map_or_else(
                || {
                    copy_dialog::DraftItems::counted(
                        publication.selection.file_count(),
                        publication.selection.folder_count(),
                        publication.selection.file_bytes(),
                    )
                },
                |position| {
                    copy_dialog::DraftItems::entry(&pending.capture.view.rows[*position].entry)
                },
            );
        if send(Command::Tree(Box::new(TreeCommand::Transfer(
            TreeTransferRequest {
                intent: pending.intent,
                view: pending.capture.view.clone(),
                request,
                selection_revision: publication.selection_revision,
                selection: publication.selection.clone(),
                fallback: pending.capture.fallback,
                cancel: pending.capture.cancel.clone(),
            },
        )))) {
            p.tree.request = request;
            pending.capture.request = Some(request);
            pending.retry = None;
        }
        self.copies.tree_pending = Some(pending);
    }

    pub(super) fn tree_transfer_captured(
        &mut self,
        stamp: TreeViewStamp,
        request: TreeRequestId,
        retryable: bool,
        result: Result<TreeTransferCapture, TreeDiagnostic>,
    ) {
        if !self.copies.tree_pending.as_ref().is_some_and(|pending| {
            pending.capture.view.stamp == stamp && pending.capture.request == Some(request)
        }) {
            self.retired.push(Box::new(result));
            return;
        }
        let mut pending = self
            .copies
            .tree_pending
            .take()
            .expect("matched pending copy");
        if self.operations.closing
            || self.copies.draft.is_some()
            || pending.capture.cancel.is_cancelled()
        {
            self.retired.push(Box::new(result));
        } else {
            match result {
                Ok(capture)
                    if capture.intent != pending.intent
                        || capture.sources.intent() != pending.intent =>
                {
                    self.retired.push(Box::new(capture));
                    self.desktop.report(
                        "Transfer unavailable",
                        "The captured operation does not match the requested Copy or Move.".into(),
                    );
                }
                Ok(capture) => {
                    let token = format!("copy-draft:{}", self.desktop.request().0);
                    self.copies.draft = Some(copy_dialog::CopyDraft {
                        token,
                        input: copy_dialog::CopyDraftInput::Tree {
                            capture,
                            directory_links_available: pending.directory_links_available,
                        },
                        source: pending.source.clone(),
                        destination: pending.destination.clone(),
                        items: pending.items.clone(),
                        error: String::new(),
                        intent: pending.intent,
                        retire_requested: false,
                        source_folder: None,
                    });
                }
                Err(error) if retryable => {
                    // Nothing the user did: flush sends the same selection and
                    // target row again, on the newer publication once it is shown.
                    self.retired.push(Box::new(error));
                    pending.capture.request = None;
                    pending.retry = Some(Retry::Deferred);
                    self.copies.tree_pending = Some(pending);
                    return;
                }
                Err(error) => self.desktop.report(
                    if pending.intent == TransferIntent::Move {
                        "Move unavailable"
                    } else {
                        "Copy unavailable"
                    },
                    error.as_str().into(),
                ),
            }
        }
        self.retired.push(Box::new(pending));
    }
}
