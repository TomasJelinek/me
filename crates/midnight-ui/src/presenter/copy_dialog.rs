//! A copy draft retains shared identities; only backend admission expands selected paths.
use super::*;
use midnight_core::{CopyLinkPolicy, CopyOptionsInput, CopyOptionsRequest};
#[path = "copy_dialog_destination.rs"]
mod destination;
#[path = "copy_dialog_items.rs"]
mod items;
#[path = "copy_dialog_links.rs"]
mod links;
#[path = "copy_dialog_picker.rs"]
mod picker;
use destination::CheckStep;
pub(crate) use destination::CopyDialogChoices;
pub(crate) use destination::CreateQuestion;
pub(crate) use items::DraftItems;
pub(crate) use links::{DraftLinks, LinkChoiceView};

#[derive(Clone)]
pub(super) struct CopyContext {
    pub(super) source: PathBuf,
    pub(super) destination: PathBuf,
    pub(super) intent: TransferIntent,
}

#[cfg(test)]
mod owned_draft_tests {
    use super::*;
    use std::{
        cell::Cell,
        sync::atomic::{AtomicUsize, Ordering},
    };

    #[derive(Debug)]
    struct Sources(Arc<AtomicUsize>);
    impl Drop for Sources {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    impl CapturedTransferSources for Sources {
        fn intent(&self) -> TransferIntent {
            TransferIntent::Copy
        }
        fn root_count(&self) -> usize {
            1
        }
        fn metadata_available(&self) -> bool {
            false
        }
        fn prepare(
            &self,
            _: &dyn TransferService,
            _: &Cancellation,
        ) -> Result<PreparedCapturedTransfer, FsError> {
            panic!("UI must not prepare captured sources")
        }
    }
    fn draft() -> (Presenter, Arc<AtomicUsize>) {
        let path = std::env::temp_dir().join("owned-copy-draft");
        let mut p = Presenter::new(path.clone(), path.clone());
        let drops = Arc::new(AtomicUsize::new(0));
        p.copies.draft = Some(CopyDraft {
            token: "copy-draft:1".into(),
            input: CopyDraftInput::Tree {
                capture: TreeTransferCapture {
                    intent: TransferIntent::Copy,
                    root_count: 1,
                    metadata_available: false,
                    sources: Arc::new(Sources(drops.clone())),
                },
                directory_links_available: true,
            },
            source: "source".into(),
            destination: path,
            items: DraftItems::One {
                name: "one item".into(),
                bytes: None,
            },
            error: String::new(),
            intent: TransferIntent::Copy,
            retire_requested: false,
            source_folder: None,
        });
        (p, drops)
    }

    #[test]
    fn deferred_cancel_keeps_exact_draft_until_an_owned_flush() {
        let (mut p, drops) = draft();
        p.require_owned_command_scope();
        p.defer_cancel_copy_dialog("stale-token");
        assert!(!p.copies.draft.as_ref().unwrap().retire_requested);
        for _ in 0..64 {
            p.defer_cancel_copy_dialog("copy-draft:1");
        }
        assert!(p.copies.draft.as_ref().unwrap().retire_requested);
        assert!(p.retired.is_empty());
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        p.flush_deferred_copy_draft();
        assert!(p.copies.draft.is_some());
        assert!(p.retired.is_empty());
        p.set_owned_command_scope_active(true);
        p.flush_deferred_copy_draft();
        assert!(p.copies.draft.is_none());
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        let retired = p.take_retired();
        assert_eq!(retired.len(), 1);
        drop(retired);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn installed_presenter_rejects_repeated_unguarded_submit_before_cloning() {
        let (mut p, drops) = draft();
        p.require_owned_command_scope();
        let next_id = p.operations.next_id;
        let destination = std::env::temp_dir().join("destination");
        for _ in 0..64 {
            p.confirm_copy_dialog("copy-draft:1", &destination.to_string_lossy(), &|_| {
                panic!("an installed presenter requires the caller's owned scope")
            });
        }
        assert_eq!(p.operations.next_id, next_id);
        assert!(p.copies.progress.is_empty());
        assert!(p.retired.is_empty());
        assert!(!p.copies.draft.as_ref().unwrap().error.is_empty());
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        p.cancel_copy_dialog("copy-draft:1");
        assert!(p.copies.draft.as_ref().unwrap().retire_requested);
        assert!(p.retired.is_empty());
        p.force_retire_copy_draft();
        drop(p.take_retired());
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn busy_shutdown_hides_draft_in_place_and_keeps_cancel_controls_responsive() {
        let (mut p, drops) = draft();
        p.require_owned_command_scope();
        p.copies.progress.push(Arc::new(CopyProgress::queued(
            OperationId(9),
            std::env::temp_dir(),
            1,
            TransferIntent::Copy,
        )));
        let cancels = Cell::new(0);
        let send = |command| {
            assert!(matches!(command, Command::CancelCopy(OperationId(9))));
            cancels.set(cancels.get() + 1);
            true
        };
        p.request_operation_shutdown(&send);
        assert!(!p.continue_operation_shutdown(&send));
        assert_eq!(cancels.get(), 2);
        assert!(p.operations.closing);
        assert!(p.copies.draft.as_ref().unwrap().retire_requested);
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        p.flush_deferred_copy_draft();
        assert!(p.copies.draft.is_some());
        p.set_owned_command_scope_active(true);
        p.flush_deferred_copy_draft();
        assert!(p.copies.draft.is_none());
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        drop(p.take_retired());
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn successful_send_retires_original_draft_after_a_fast_backend_releases_its_clone() {
        let (mut p, drops) = draft();
        // The proposed destination: a typed other folder would be checked first.
        let destination = std::env::temp_dir().join("owned-copy-draft");
        p.confirm_copy_dialog("copy-draft:1", &destination.to_string_lossy(), &|command| {
            drop(command);
            true
        });
        assert!(p.copies.draft.is_none());
        assert_eq!(p.copies.progress.len(), 1);
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        drop(p.take_retired());
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn exhausted_operation_id_retires_unused_builder_without_replacing_draft() {
        let (mut p, drops) = draft();
        p.operations.next_id = u64::MAX;
        // The proposed destination: a typed other folder would be checked first.
        let destination = std::env::temp_dir().join("owned-copy-draft");
        p.confirm_copy_dialog("copy-draft:1", &destination.to_string_lossy(), &|_| {
            panic!("exhausted ids must not send")
        });
        assert_eq!(p.operations.next_id, u64::MAX);
        assert!(p.copies.progress.is_empty());
        assert!(p.copies.draft.is_some());
        let retired = p.take_retired();
        assert_eq!(retired.len(), 1);
        drop(retired);
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        p.retire_copy_draft();
        drop(p.take_retired());
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn hidden_draft_cannot_submit_or_consume_an_operation_id() {
        let (mut p, drops) = draft();
        p.defer_cancel_copy_dialog("copy-draft:1");
        let next_id = p.operations.next_id;
        let destination = std::env::temp_dir().join("destination");
        for _ in 0..64 {
            p.confirm_copy_dialog("copy-draft:1", &destination.to_string_lossy(), &|_| {
                panic!("a hidden draft must not build or send a request")
            });
        }
        assert_eq!(p.operations.next_id, next_id);
        assert!(p.copies.progress.is_empty());
        assert!(p.retired.is_empty());
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        p.retire_copy_draft();
        drop(p.take_retired());
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn deferred_cancel_prevents_replacing_the_draft_owner() {
        let (mut p, drops) = draft();
        p.defer_cancel_copy_dialog("copy-draft:1");
        let destination = std::env::temp_dir().join("replacement");
        p.open_clipboard_move(
            FileClipboard {
                paths: vec![destination.join("source.txt")],
                intent: FileClipboardIntent::Move,
            },
            destination,
        );
        assert_eq!(p.copies.draft.as_ref().unwrap().token, "copy-draft:1");
        assert!(p.copies.draft.as_ref().unwrap().retire_requested);
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        p.retire_copy_draft();
        drop(p.take_retired());
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
}

pub(crate) struct CopyDraft {
    pub(crate) token: String,
    pub(super) input: CopyDraftInput,
    /// Where the items come from, as the dialog's first line names it in its tooltip.
    pub(crate) source: String,
    pub(crate) destination: PathBuf,
    /// What the draft holds, as the dialog's first line names it.
    pub(crate) items: DraftItems,
    pub(crate) error: String,
    pub(crate) intent: TransferIntent,
    /// Hidden in place until an owned callback can detach the captured sources.
    pub(crate) retire_requested: bool,
    /// The folder of a flat panel's captured items, used for a name typed alone and
    /// for checking whether the destination is their own folder.
    pub(crate) source_folder: Option<PathBuf>,
}

/// The text the Copy/Move dialog proposes for the folder `folder`: the folder with the
/// mask that keeps every name (`D:\target\*.*`), as Salamander proposes the other panel's
/// path.
pub(crate) fn proposed_destination_text(folder: &Path) -> String {
    folder
        .join(midnight_core::KEEP_NAMES_MASK)
        .to_string_lossy()
        .into_owned()
}

/// What the dialog says when its destination is not an existing folder.
pub(crate) const DESTINATION_FOLDER_REQUIRED: &str =
    "Enter the full path of an existing destination folder.";

/// Cancel and forget a pending destination check unless it is for the typed `keep`.
fn supersede_destination_check(check: &mut Option<DestinationCheck>, keep: Option<&Path>) {
    if check
        .as_ref()
        .is_some_and(|pending| keep != Some(pending.typed.as_path()))
        && let Some(pending) = check.take()
    {
        pending.cancel.cancel();
    }
}

/// A typed destination that no panel shows, while the backend checks it (or its folder,
/// or creates the folder: `step`). Its answer resumes the confirmation with `choices`.
pub(crate) struct DestinationCheck {
    pub(crate) token: String,
    request: DesktopRequestId,
    /// The destination as typed, which an OK again compares.
    typed: PathBuf,
    /// What the backend reads or creates.
    path: PathBuf,
    step: CheckStep,
    cancel: Cancellation,
    choices: CopyDialogChoices,
}

impl CopyDraft {
    pub(crate) fn directory_link_options_available(&self) -> bool {
        match &self.input {
            CopyDraftInput::Archive(_) => false,
            CopyDraftInput::Tree {
                directory_links_available,
                ..
            } => *directory_links_available,
            CopyDraftInput::Native(_) | CopyDraftInput::Clipboard(_) => true,
            CopyDraftInput::Drop { internal, .. } => *internal,
        }
    }

    /// Whether the draft offers Ignore alternate data streams and Copy extended attributes
    /// and permissions: every draft but archive members, which carry neither.
    pub(crate) fn extras_available(&self) -> bool {
        !matches!(self.input, CopyDraftInput::Archive(_))
    }

    /// Cached facts only; unknown native kinds still require backend preflight.
    pub(crate) fn metadata_available(&self) -> bool {
        if !(1..=64).contains(&self.input.roots()) {
            return false;
        }
        match &self.input {
            CopyDraftInput::Native(files) => {
                files.selection.folder_count() == 0
                    && !(files.selection.is_empty()
                        && files.fallback.as_ref().is_some_and(|path| {
                            files
                                .view
                                .by_path
                                .get(path)
                                .is_some_and(|id| files.view.is_directory(*id))
                        }))
            }
            CopyDraftInput::Clipboard(_) | CopyDraftInput::Drop { .. } => true,
            CopyDraftInput::Archive(_) => false,
            CopyDraftInput::Tree { capture, .. } => capture.metadata_available,
        }
    }
}

#[derive(Clone)]
pub(super) enum CopyDraftInput {
    Native(SelectedFiles),
    Archive(Box<ArchiveCopyRequest>),
    Clipboard(Arc<FileClipboard>),
    // The engine keeps the exact paths, intent and reservation behind this token.
    Drop {
        token: DropToken,
        count: usize,
        internal: bool,
    },
    Tree {
        capture: TreeTransferCapture,
        directory_links_available: bool,
    },
}

struct DraftTransferOptions {
    metadata: TransferMetadataPolicy,
    verification: TransferVerification,
    start_policy: TransferStartPolicy,
    links: Option<CopyLinkPolicy>,
    extras: midnight_core::TransferExtras,
}

fn native_options(request: MetadataTransferRequest, links: Option<CopyLinkPolicy>) -> Command {
    match links {
        Some(links) => Command::EnqueueCopyWithOptions(Box::new(CopyOptionsRequest {
            input: CopyOptionsInput::Native(request),
            links,
        })),
        None => Command::EnqueueTransferWithMetadata(Box::new(request)),
    }
}

impl CopyDraftInput {
    pub(super) fn roots(&self) -> usize {
        match self {
            Self::Native(files) => files
                .selection
                .len()
                .max(usize::from(files.fallback.is_some())),
            Self::Archive(files) => files
                .selected
                .len()
                .max(usize::from(files.fallback.is_some())),
            Self::Clipboard(files) => files.paths.len(),
            Self::Drop { count, .. } => *count,
            Self::Tree { capture, .. } => capture.root_count,
        }
    }

    fn command(
        self,
        id: OperationId,
        destination: PathBuf,
        intent: TransferIntent,
        options: DraftTransferOptions,
        name: Option<destination::NewName>,
    ) -> Command {
        let DraftTransferOptions {
            metadata,
            verification,
            start_policy,
            links,
            extras,
        } = options;
        // Plain requests carry the default options; anything else needs the request
        // that carries them.
        let plain = links.is_none()
            && metadata == TransferMetadataPolicy::ContentOnly
            && extras == midnight_core::TransferExtras::default();
        let transfer = match self {
            Self::Drop { token, .. } => {
                return Command::AcceptDropWithOptions(Box::new(DropTransferOptions {
                    token,
                    id,
                    destination,
                    verification,
                    start_policy,
                    metadata,
                    links,
                    extras,
                    name: name.map(|n| (n.name, n.mask)),
                }));
            }
            Self::Tree { capture, .. } => {
                let request = CapturedTransferRequest {
                    start_policy,
                    verification,
                    id,
                    sources: capture.sources,
                    destination,
                    metadata,
                    extras,
                };
                match links {
                    Some(links) => Command::EnqueueCopyWithOptions(Box::new(CopyOptionsRequest {
                        input: CopyOptionsInput::Captured(request),
                        links,
                    })),
                    None => Command::EnqueueCapturedTransfer(request),
                }
            }
            Self::Native(files) => {
                let request = SelectedCopyRequest {
                    start_policy,
                    verification,
                    id,
                    files,
                    destination,
                };
                if !plain {
                    native_options(
                        MetadataTransferRequest {
                            input: MetadataTransferInput::Selected(request),
                            intent,
                            metadata,
                            extras,
                        },
                        links,
                    )
                } else if intent == TransferIntent::Move {
                    Command::EnqueueSelectedMove(request)
                } else {
                    Command::EnqueueSelectedCopy(request)
                }
            }
            Self::Archive(mut request) => {
                request.start_policy = start_policy;
                request.verification = verification;
                request.id = id;
                request.destination = destination;
                request.metadata = metadata;
                Command::EnqueueArchiveCopy(*request)
            }
            Self::Clipboard(clipboard) => {
                let request = ClipboardMoveRequest {
                    start_policy,
                    verification,
                    id,
                    clipboard,
                    destination,
                };
                if !plain {
                    native_options(
                        MetadataTransferRequest {
                            input: MetadataTransferInput::Clipboard(request),
                            intent,
                            metadata,
                            extras,
                        },
                        links,
                    )
                } else {
                    Command::EnqueueClipboardMove(request)
                }
            }
        };
        match name {
            Some(destination::NewName { name, mask }) => {
                Command::EnqueueTransferAs(Box::new(TransferAsRequest {
                    name,
                    mask,
                    transfer,
                }))
            }
            None => transfer,
        }
    }
}

impl Presenter {
    pub(crate) fn request_copy_dialog(&mut self, pane: PaneId, send: &dyn Fn(Command) -> bool) {
        self.request_transfer_dialog(pane, TransferIntent::Copy, send);
    }
    pub(crate) fn request_move_dialog(&mut self, pane: PaneId, send: &dyn Fn(Command) -> bool) {
        self.request_transfer_dialog(pane, TransferIntent::Move, send);
    }
    fn request_transfer_dialog(
        &mut self,
        pane: PaneId,
        intent: TransferIntent,
        send: &dyn Fn(Command) -> bool,
    ) {
        // Search results fed to the panel copy or move their marked results.
        if self.feed(pane).is_some() {
            self.feed_action(pane, find::feed::FeedAction::Transfer(intent), send);
            return;
        }
        if self.comparison_refuses(if intent == TransferIntent::Move {
            "Move"
        } else {
            "Copy"
        }) {
            return;
        }
        if self.operations.closing
            || self.copies.draft.is_some()
            || self.copies.tree_pending.is_some()
            || !self.native_action_allowed(pane.other())
        {
            return;
        }
        if !self.owned_command_scope_available() {
            self.desktop.report(
                "Copy/Move queue busy",
                "Wait for the previous transfer request to finish. Try again.".into(),
            );
            return;
        }
        if intent == TransferIntent::Move && self.panes[pane.index()].archive.is_some() {
            self.desktop.report(
                "Move unavailable",
                "Archive members cannot be moved. Use Copy to extract them.".into(),
            );
            return;
        }
        if self.panes[pane.index()].tree_view().is_some() {
            self.request_tree_transfer(pane, intent, send);
            return;
        }
        if self.panes[pane.index()].archive.is_some() {
            self.request_archive_copy_dialog(pane);
            return;
        }
        let context = CopyContext {
            source: self.panes[pane.index()].display_path().to_owned(),
            destination: self.panes[pane.other().index()].display_path().to_owned(),
            intent,
        };
        self.request_selection_action(
            pane,
            selection_actions::SelectionIntent::CopyDialog(context),
            send,
        );
    }

    pub(super) fn open_captured_copy(
        &mut self,
        request: DesktopRequestId,
        context: CopyContext,
        files: SelectedFiles,
    ) {
        if self.operations.closing || self.copies.draft.is_some() {
            self.retired.push(Box::new(files));
            return;
        }
        let items = DraftItems::selected(&files);
        self.copies.draft = Some(CopyDraft {
            token: format!("copy-draft:{}", request.0),
            input: CopyDraftInput::Native(files),
            source: context.source.to_string_lossy().into_owned(),
            destination: context.destination,
            items,
            error: String::new(),
            intent: context.intent,
            retire_requested: false,
            source_folder: Some(context.source),
        });
    }

    /// Test shorthand: confirm content only, starting at once.
    #[cfg(test)]
    pub(crate) fn confirm_copy_dialog(
        &mut self,
        token: &str,
        destination: &str,
        send: &dyn Fn(Command) -> bool,
    ) {
        self.confirm_copy_dialog_metadata(
            token,
            destination,
            TransferMetadataPolicy::ContentOnly,
            send,
        );
    }

    /// Test shorthand: confirm with `metadata`, starting at once. The Copy/Move form
    /// confirms through [`Self::confirm_copy_dialog_with_choices`].
    #[cfg(test)]
    pub(crate) fn confirm_copy_dialog_metadata(
        &mut self,
        token: &str,
        destination: &str,
        metadata: TransferMetadataPolicy,
        send: &dyn Fn(Command) -> bool,
    ) {
        self.confirm_copy_dialog_options(
            token,
            destination,
            metadata,
            TransferStartPolicy::Immediate,
            send,
        );
    }

    #[cfg(test)]
    pub(crate) fn confirm_copy_dialog_options(
        &mut self,
        token: &str,
        destination: &str,
        metadata: TransferMetadataPolicy,
        start_policy: TransferStartPolicy,
        send: &dyn Fn(Command) -> bool,
    ) {
        self.confirm_copy_dialog_with_directory_links(
            token,
            destination,
            metadata,
            start_policy,
            None,
            send,
        );
    }

    #[cfg(test)]
    pub(crate) fn confirm_copy_dialog_with_directory_links(
        &mut self,
        token: &str,
        destination: &str,
        metadata: TransferMetadataPolicy,
        start_policy: TransferStartPolicy,
        links: Option<CopyLinkPolicy>,
        send: &dyn Fn(Command) -> bool,
    ) {
        self.confirm_copy_dialog_with_choices(
            token,
            destination,
            CopyDialogChoices {
                metadata,
                start_policy,
                links,
                verification: None,
                extras: midnight_core::TransferExtras::default(),
            },
            send,
        );
    }

    pub(crate) fn confirm_copy_dialog_with_choices(
        &mut self,
        token: &str,
        destination: &str,
        choices: CopyDialogChoices,
        send: &dyn Fn(Command) -> bool,
    ) {
        if self.copies.destination_picker.is_some() {
            return;
        }
        if !self.owned_command_scope_available() {
            self.copy_dialog_reclaim_busy(token);
            return;
        }
        let Some(draft) = self
            .copies
            .draft
            .as_mut()
            .filter(|draft| draft.token == token && !draft.retire_requested)
        else {
            return;
        };
        if choices.metadata == TransferMetadataPolicy::RequireModifiedTime
            && !draft.metadata_available()
        {
            draft.error = "Exact modified time requires at most 64 native regular files. Folders, links and archive members are unsupported.".into();
            supersede_destination_check(&mut self.copies.destination_check, None);
            return;
        }
        let edited = destination;
        let resolved = picker::resolve_destination(
            &draft.destination,
            self.copies.picked_destination.as_ref(),
            edited,
            draft.source_folder.as_deref(),
        )
        .and_then(|resolved| match resolved {
            TypedDestination::Path(path) if draft.is_source_folder(&path) => {
                Err(destination::SAME_FOLDER.into())
            }
            TypedDestination::Path(path) => Ok((path, None, false)),
            // `D:\target\*.*`: the folder, every item keeping its name.
            TypedDestination::Mask { folder, mask } if mask == midnight_core::KEEP_NAMES_MASK => {
                if draft.is_source_folder(&folder) {
                    Err(destination::SAME_FOLDER.into())
                } else {
                    Ok((folder, None, true))
                }
            }
            // A mask names every item; its folder is the destination.
            TypedDestination::Mask { folder, mask } => {
                let name = destination::NewName {
                    name: mask.into(),
                    mask: true,
                };
                match draft.new_name_refusal(&folder, &name) {
                    Some(message) => Err(message),
                    None => Ok((folder, Some(name), false)),
                }
            }
        });
        let (destination, mask, folder_only) = match resolved {
            Ok(resolved) => resolved,
            Err(message) => {
                draft.error = message;
                supersede_destination_check(&mut self.copies.destination_check, None);
                self.copies.create_question = None;
                return;
            }
        };
        // What an OK again compares: the folder, or with a mask the folder and the mask.
        let typed = match &mask {
            Some(mask) => destination.join(&mask.name),
            None => destination.clone(),
        };
        // A path that is not an existing folder names the item's copy (Salamander's
        // `SalSplitGeneralPath`): one file or folder takes that name, and several items are
        // asked about first.
        let named =
            !folder_only && mask.is_none() && destination::may_name_a_file(edited, &destination);
        // The one item's own name in its own folder: nothing to copy or move. On Windows a
        // Move may change only its case; the typed folder is then the item itself.
        let mut case_rename = None;
        if named && let (Some(parent), Some(name)) = (destination.parent(), destination.file_name())
        {
            let name = destination::NewName::plain(name.to_owned());
            if let Some(message) = draft.new_name_refusal(parent, &name) {
                draft.error = message;
                supersede_destination_check(&mut self.copies.destination_check, None);
                self.copies.create_question = None;
                return;
            }
            if draft.renames_itself(&destination) {
                case_rename = Some((parent.to_owned(), name));
            }
        }
        // OK again on the destination the dialog asked about creating: yes, create it.
        if self.answer_create_question(token, &typed, choices, send) {
            return;
        }
        // This OK replaces an earlier one still checking another typed folder: that
        // check's answer must not start a transfer the user no longer confirms.
        supersede_destination_check(&mut self.copies.destination_check, Some(&typed));
        let Some(draft) = self.copies.draft.as_mut() else {
            return;
        };
        let intent = draft.intent;
        if let CopyDraftInput::Tree { capture, .. } = &draft.input
            && (capture.intent != intent || capture.sources.intent() != intent)
        {
            draft.error = "The operation cannot change after its sources are captured.".into();
            return;
        }
        if intent == TransferIntent::Move && matches!(draft.input, CopyDraftInput::Archive(_)) {
            draft.error = "These captured items support Copy only.".into();
            return;
        }
        // The folder the dialog proposed (the other panel's) and a panel's folder now
        // exist. A typed folder is checked first, so that a missing one is refused
        // here instead of starting a job that cannot run.
        let known = case_rename.is_none()
            && (destination == draft.destination
                || self.panes.iter().any(|pane| pane.path == destination));
        if known {
            // A Move from another drive to a destination that refuses one does not start.
            if let Some(message) = self.copy_move_refusal(&destination, None) {
                if let Some(draft) = self.copies.draft.as_mut() {
                    draft.error = message;
                }
                return;
            }
            // Keeping links where none can be stored is explained once before starting.
            if let Some(message) = self.copy_links_hold(&destination, choices.links, None) {
                if let Some(draft) = self.copies.draft.as_mut() {
                    draft.error = message;
                }
                return;
            }
            self.submit_copy_draft(destination, mask, choices, send);
        } else if let Some(mask) = mask {
            // The mask's folder must exist, or be created once the user agrees.
            self.check_copy_destination(
                token,
                typed,
                destination,
                CheckStep::Parent { name: mask },
                choices,
                send,
            );
        } else if let Some((parent, name)) = case_rename {
            self.check_copy_destination(
                token,
                typed,
                parent,
                CheckStep::Parent { name },
                choices,
                send,
            );
        } else {
            self.check_copy_destination(
                token,
                destination.clone(),
                destination,
                CheckStep::Typed { named },
                choices,
                send,
            );
        }
    }

    /// Start the draft's transfer into the folder `destination`; with `name`, its one
    /// item's copy takes that name there.
    fn submit_copy_draft(
        &mut self,
        destination: PathBuf,
        name: Option<destination::NewName>,
        choices: CopyDialogChoices,
        send: &dyn Fn(Command) -> bool,
    ) {
        let Some(draft) = self.copies.draft.as_ref() else {
            return;
        };
        let intent = draft.intent;
        let links = choices
            .links
            .filter(|_| draft.directory_link_options_available());
        let input = draft.input.clone();
        let roots = input.roots() as u64;
        let target = destination.clone();
        let options = DraftTransferOptions {
            metadata: choices.metadata,
            verification: choices
                .verification
                .unwrap_or_else(|| self.transfer_verification()),
            start_policy: choices.start_policy,
            links,
            extras: choices.extras,
        };
        if self.submit_transfer(
            destination,
            roots,
            intent,
            options.verification,
            move |id| input.command(id, target, intent, options, name),
            send,
        ) {
            self.finish_drop_draft(Some(OperationId(self.operations.next_id)));
            self.retire_copy_draft();
            if let Some(verification) = choices.verification {
                self.remember_copy_dialog_choices(choices.metadata, verification, send);
            }
        }
    }

    /// Ask the backend about `path` for the typed destination `typed` (`step`: whether
    /// it is a folder, or create it); its answer resumes the confirmation
    /// (`transfer_destination_checked`). The dialog stays as it is.
    fn check_copy_destination(
        &mut self,
        token: &str,
        typed: PathBuf,
        path: PathBuf,
        step: CheckStep,
        choices: CopyDialogChoices,
        send: &dyn Fn(Command) -> bool,
    ) {
        if let Some(check) = self
            .copies
            .destination_check
            .as_mut()
            .filter(|check| check.token == token && check.typed == typed)
        {
            // OK again while the same destination is checked: one answer, the latest
            // choices.
            check.choices = choices;
            return;
        }
        if let Some(previous) = self.copies.destination_check.take() {
            previous.cancel.cancel();
        }
        let request = self.desktop.request();
        let cancel = Cancellation::default();
        let create = matches!(step, CheckStep::Create { .. });
        let sent = send(Command::CheckTransferDestination(DestinationCheckRequest {
            request,
            path: path.clone(),
            // A link choice needs the folder's own link facts for its default and warning.
            links: choices.links.is_some(),
            source: self.copy_draft_links_source(),
            create,
            cancel: cancel.clone(),
        }));
        if !sent {
            if let Some(draft) = self.copies.draft.as_mut() {
                draft.error = "The Copy/Move queue is busy. Try again.".into();
            }
            return;
        }
        if let Some(draft) = self.copies.draft.as_mut() {
            // Creating waits until no transfer or file operation runs.
            draft.error = if create {
                destination::creating_text(&path)
            } else {
                String::new()
            };
        }
        self.copies.destination_check = Some(DestinationCheck {
            token: token.to_owned(),
            request,
            typed,
            path,
            step,
            cancel,
            choices,
        });
    }

    fn request_archive_copy_dialog(&mut self, pane: PaneId) {
        let Some(draft) = self.archive_copy_draft(pane, None) else {
            return;
        };
        // Encrypted members of a locked archive: its password is asked for once first,
        // and the dialog then shows this draft, whatever the panel shows by then.
        if let Some(draft) = self.copy_needs_archive_password(pane, draft) {
            self.open_archive_copy_draft(draft);
        }
    }

    /// Show `draft`, the Copy dialog of an archive selection, unless another transfer
    /// dialog took its place meanwhile.
    pub(super) fn open_archive_copy_draft(&mut self, draft: CopyDraft) {
        if self.operations.closing
            || self.copies.draft.is_some()
            || self.copies.tree_pending.is_some()
        {
            self.retired.push(Box::new(draft));
            return;
        }
        self.copies.draft = Some(draft);
    }

    /// Capture the archive selection for F5 or the dragged row. Without the
    /// password the copy skips the protected members with that
    /// reason. `None` when there is nothing to copy; a notice then says why.
    pub(super) fn archive_copy_draft(
        &mut self,
        pane: PaneId,
        dragged: Option<EntryId>,
    ) -> Option<CopyDraft> {
        let p = &self.panes[pane.index()];
        let archive = p.archive.as_ref()?;
        if p.loading || archive.selection_unsettled() || !p.rows_settled() {
            self.desktop.report(
                "Selection still loading",
                "Wait for the archive listing and selection to finish before copying.".into(),
            );
            return None;
        }
        // Without its session there is nothing to copy from.
        archive.location.mount.as_ref()?;
        // The focused row only while the panel shows it (a filter may hide it).
        let focused = dragged
            .or_else(|| {
                (!p.parent_cursor && p.focus_actionable())
                    .then_some(p.cursor)
                    .flatten()
            })
            .and_then(|id| p.entry_by_id(id));
        let selected = if dragged.is_some_and(|id| !archive.selected.contains(&id)) {
            Arc::default()
        } else {
            archive.selected.clone()
        };
        if selected.is_empty() && focused.is_none() {
            self.note_filter_hides_focus(pane);
            return None;
        }
        // The panel's own counts of the marked members (settled: the selection is not
        // pending here).
        let items = match focused {
            Some(entry) if selected.is_empty() => DraftItems::entry(entry),
            _ => {
                let (files, folders, bytes, _) =
                    p.archive_selection_summary().unwrap_or((0, 0, None, false));
                DraftItems::counted(files, folders, bytes)
            }
        };
        let destination = self.panes[pane.other().index()].display_path().to_owned();
        let source = archive.location.display_text();
        let input = CopyDraftInput::Archive(Box::new(ArchiveCopyRequest {
            start_policy: TransferStartPolicy::Immediate,
            verification: midnight_core::TransferVerification::default(),
            id: OperationId(0), // Assigned only after the user submits the captured draft.
            location: archive.location.clone(),
            entries: p.entries.clone(),
            view: p.display_index().clone(),
            selected,
            fallback: focused.map(|entry| entry.id),
            destination: destination.clone(),
            metadata: midnight_core::TransferMetadataPolicy::ContentOnly,
        }));
        let request = self.desktop.request();
        Some(CopyDraft {
            token: format!("copy-draft:{}", request.0),
            input,
            source,
            destination,
            items,
            error: String::new(),
            intent: TransferIntent::Copy,
            retire_requested: false,
            source_folder: None,
        })
    }

    pub(crate) fn cancel_copy_dialog(&mut self, token: &str) {
        if !self.owned_command_scope_available() {
            self.defer_cancel_copy_dialog(token);
            return;
        }
        if self
            .copies
            .draft
            .as_ref()
            .is_some_and(|draft| draft.token == token)
        {
            self.retire_copy_draft();
        }
    }

    pub(crate) fn copy_dialog_reclaim_busy(&mut self, token: &str) -> String {
        let message = "Wait for the previous transfer request to finish. Try again.";
        if let Some(draft) = self
            .copies
            .draft
            .as_mut()
            .filter(|draft| draft.token == token && !draft.retire_requested)
        {
            draft.error = message.into();
        }
        message.into()
    }

    /// Cancellation stays responsive without taking the provider-bearing owner.
    pub(crate) fn defer_cancel_copy_dialog(&mut self, token: &str) {
        if let Some(draft) = self
            .copies
            .draft
            .as_mut()
            .filter(|draft| draft.token == token)
        {
            draft.retire_requested = true;
        }
    }

    /// Called only while the current callback owns the existing reclaim batch.
    pub(crate) fn flush_deferred_copy_draft(&mut self) {
        if !self.owned_command_scope_available() {
            return;
        }
        if self
            .copies
            .draft
            .as_ref()
            .is_some_and(|draft| draft.retire_requested)
        {
            self.retire_copy_draft();
        } else if self
            .copies
            .tree_pending
            .as_ref()
            .is_some_and(|pending| pending.is_cancelled())
        {
            self.cancel_tree_transfer(None);
        }
    }

    pub(super) fn open_clipboard_move(&mut self, clipboard: FileClipboard, destination: PathBuf) {
        if self.operations.closing || self.copies.draft.is_some() {
            self.retired.push(Box::new(clipboard));
            return;
        }
        let request = self.desktop.request();
        let items = DraftItems::clipboard(&clipboard.paths);
        self.copies.draft = Some(CopyDraft {
            token: format!("copy-draft:{}", request.0),
            input: CopyDraftInput::Clipboard(Arc::new(clipboard)),
            source: "Files on clipboard".into(),
            destination,
            items,
            error: String::new(),
            intent: TransferIntent::Move,
            retire_requested: false,
            source_folder: None,
        });
    }

    pub(super) fn retire_copy_draft(&mut self) {
        if !self.owned_command_scope_available() {
            if let Some(draft) = &mut self.copies.draft {
                draft.retire_requested = true;
            }
            self.cancel_tree_transfer(None);
            return;
        }
        self.force_retire_copy_draft();
    }

    /// Only the post-window drain may bypass the live callback's ownership claim.
    pub(super) fn force_retire_copy_draft(&mut self) {
        self.finish_drop_draft(None);
        self.copies.destination_picker = None;
        self.copies.picked_destination = None;
        self.retire_tree_transfer(None);
        if let Some(check) = self.copies.destination_check.take() {
            check.cancel.cancel();
        }
        self.copies.create_question = None;
        self.retire_copy_draft_links();
        if let Some(draft) = self.copies.draft.take() {
            self.retired.push(Box::new(draft));
        }
    }
}
