//! What a typed Copy/Move destination means, as Salamander's `SalSplitGeneralPath`
//! decides it. The dialog proposes the other panel's folder with the mask that keeps
//! every name (`D:\target\*.*`). An existing folder takes the items. A path that is not
//! an existing folder names the copy: its folder takes one file or folder under the
//! path's last part (`D:\out\report-2.txt`, `D:\out\new-name` for a folder), and several
//! items are asked about first, since every one would take that same name. A path that
//! ends with a separator is a folder. A folder that does not exist is created once the
//! user agreed: the dialog asks, and OK on the same destination answers yes, as it
//! answers yes to the question about several items. The backend answers each step
//! (`Command::CheckTransferDestination`); the dialog stays open until the transfer
//! starts.
//!
//! A name typed alone (`report-old.txt`) is resolved against the folder of a panel's
//! items, and a last part with `*` or `?` is a name mask that names every item
//! (`midnight_core::resolve_typed_destination`).
use super::*;
use std::ffi::OsString;

/// The name the one file's copy takes in its folder, or with `mask` the name mask every
/// item's copy takes its name through (`TransferAsRequest`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NewName {
    pub(super) name: OsString,
    pub(super) mask: bool,
}

impl NewName {
    pub(super) fn plain(name: OsString) -> Self {
        Self { name, mask: false }
    }
}

/// What the dialog says when a new name is the item itself.
pub(crate) const SAME_ITEM: &str =
    "That is the item itself, in its own folder. Enter another name, or another folder.";

pub(super) const SAME_FOLDER: &str =
    "The destination is the source folder. Choose a different folder.";

/// What one destination check reads, or creates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CheckStep {
    /// Whether the typed destination is a folder. `named`: it may instead name the
    /// draft's items (no separator or mask at the end).
    Typed { named: bool },
    /// Whether the typed path's folder exists, to take the file as `name` (or, with a
    /// mask, every item through it).
    Parent { name: NewName },
    /// Create the folder the user agreed to; the items then take `name`, if any.
    Create { name: Option<NewName> },
}

/// The choices of the OK that a check resumes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CopyDialogChoices {
    pub(crate) metadata: TransferMetadataPolicy,
    /// An explicit selection in the dialog is remembered when the job is admitted.
    pub(crate) verification: Option<TransferVerification>,
    pub(crate) start_policy: TransferStartPolicy,
    pub(crate) links: Option<CopyLinkPolicy>,
    /// Ignore alternate data streams; copy extended attributes and permissions. Not
    /// remembered: each dialog starts with both off.
    pub(crate) extras: midnight_core::TransferExtras,
}

/// The dialog asked whether to create `folder`, or with `same_name` whether several
/// items should all take `name` in `folder`; OK on `typed` again answers yes while the
/// dialog still shows `note`, the question.
pub(crate) struct CreateQuestion {
    token: String,
    typed: PathBuf,
    folder: PathBuf,
    name: Option<NewName>,
    note: String,
    same_name: bool,
}

/// The question the dialog asks before several items all take `name`, as Salamander asks
/// whether such an operation is meant.
pub(crate) fn same_name_question_text(name: &std::ffi::OsStr, intent: TransferIntent) -> String {
    let verb = match intent {
        TransferIntent::Copy => "Copy",
        TransferIntent::Move => "Move",
    };
    format!(
        "Every selected item would take the name {}, one replacing another; this probably \
         makes no sense. To put them in a new folder of that name, end it with {}. Choose \
         {verb} again to go on, or change the destination.",
        quoted(Path::new(name)),
        std::path::MAIN_SEPARATOR
    )
}

/// The question the dialog asks before creating `folder`.
pub(crate) fn create_question_text(folder: &Path, intent: TransferIntent) -> String {
    let verb = match intent {
        TransferIntent::Copy => "Copy",
        TransferIntent::Move => "Move",
    };
    format!(
        "The folder {} does not exist. Choose {verb} again to create it, or change the \
         destination.",
        quoted(folder)
    )
}

/// What the dialog says while the backend creates `folder`, which waits until no
/// transfer or file operation runs.
pub(super) fn creating_text(folder: &Path) -> String {
    format!(
        "Creating the folder {}\u{2026} It is made once no other transfer or file \
         operation runs.",
        quoted(folder)
    )
}

/// Why the destination `typed`, a name alone or a mask, cannot be used.
pub(super) fn typed_destination_text(typed: &str, error: TypedDestinationError) -> String {
    match error {
        TypedDestinationError::NotAPath => DESTINATION_FOLDER_REQUIRED.into(),
        TypedDestinationError::NoSourceFolder => concat!(
            "A name alone is resolved in the items' own folder, and these items do not ",
            "come from one. Enter the full path of the destination."
        )
        .into(),
        TypedDestinationError::InvalidName if midnight_core::is_name_mask(typed) => format!(
            "{} cannot be a name mask. Windows refuses the characters < > : \" | in a name.",
            quoted(Path::new(typed))
        ),
        TypedDestinationError::InvalidName => invalid_name_text(std::ffi::OsStr::new(typed)),
    }
}

/// Why Windows cannot take `name` as the copy's new name.
fn invalid_name_text(name: &std::ffi::OsStr) -> String {
    format!(
        "{} cannot be a file name. Windows refuses the characters < > : \" / \\ | ? *, a \
         period or space at the end, and device names such as CON or NUL.",
        quoted(Path::new(name))
    )
}

/// A path in a sentence, as the dialog quotes names.
fn quoted(path: &Path) -> String {
    format!(
        "\u{201c}{}\u{201d}",
        crate::isolated_name(&crate::shown_text(&path.to_string_lossy()))
    )
}

/// Whether `typed` may name the draft's items instead of a folder: it has a folder and a
/// last part that is a name (not `..`), and the user did not end it with a separator.
pub(super) fn may_name_a_file(edited: &str, typed: &Path) -> bool {
    !edited.ends_with(std::path::is_separator)
        && typed.file_name().is_some()
        && typed
            .parent()
            .is_some_and(|parent| !parent.as_os_str().is_empty())
}

impl CopyDraft {
    pub(super) fn is_source_folder(&self, path: &Path) -> bool {
        self.source_folder.as_deref() == Some(path)
    }

    /// Whether `typed` is the draft's one native item under its name in another case, in
    /// its own folder, on Windows: a Move then changes the case of its name, as
    /// Salamander renames a folder to the same name in another case.
    pub(super) fn renames_itself(&self, typed: &Path) -> bool {
        let Some(item) = self.single_native_item() else {
            return false;
        };
        cfg!(windows)
            && self.intent == TransferIntent::Move
            && item.parent() == typed.parent()
            && item.file_name() != typed.file_name()
            && item.to_string_lossy().to_lowercase() == typed.to_string_lossy().to_lowercase()
    }

    /// The path of the one native item the draft holds, file or folder.
    pub(crate) fn single_native_item(&self) -> Option<&Path> {
        let CopyDraftInput::Native(files) = &self.input else {
            return None;
        };
        match files.selection.len() {
            0 => files.fallback.as_deref(),
            1 => files
                .view
                .by_path
                .keys()
                .find(|path| files.selection.contains_path(path))
                .map(PathBuf::as_path),
            _ => None,
        }
    }

    /// Why the new name `name` in `folder` cannot be taken by the draft's one item: it is
    /// the item itself, or the mask makes no name of it. None when it can, and for
    /// several items, whose copies the job checks one by one.
    pub(super) fn new_name_refusal(&self, folder: &Path, name: &NewName) -> Option<String> {
        let item = self.single_native_item()?;
        let own = item.file_name()?;
        let made = if name.mask {
            let Some(made) = midnight_core::masked_name(&name.name.to_string_lossy(), own) else {
                return Some(format!(
                    "The name mask {} makes no file name of {}.",
                    quoted(Path::new(&name.name)),
                    quoted(Path::new(own))
                ));
            };
            made
        } else {
            name.name.clone()
        };
        let moving = self.intent == TransferIntent::Move;
        midnight_core::is_the_source_itself(folder, &made, item, moving).then(|| SAME_ITEM.into())
    }
}

impl Presenter {
    /// OK on the destination the dialog asked about creating answers yes: the folder is
    /// created, then the transfer starts. True when it did. OK on another destination,
    /// or after another note replaced the question (a refusal, a busy folder chooser),
    /// withdraws it: a folder is made only while the dialog asks about it.
    pub(super) fn answer_create_question(
        &mut self,
        token: &str,
        typed: &Path,
        choices: CopyDialogChoices,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let Some(question) = self.copies.create_question.take() else {
            return false;
        };
        let asked = self
            .copies
            .draft
            .as_ref()
            .is_some_and(|draft| draft.error == question.note);
        if !asked || question.token != token || question.typed != typed {
            return false;
        }
        let step = match (question.same_name, question.name) {
            // Several items all take the name: its folder is checked next.
            (true, Some(name)) => CheckStep::Parent { name },
            (_, name) => CheckStep::Create { name },
        };
        self.check_copy_destination(token, question.typed, question.folder, step, choices, send);
        true
    }

    /// The backend's answer for the destination the dialog is checking. A folder lets
    /// the transfer start; for one file, a path that is not a folder names the file in
    /// its own folder; a missing folder is offered for creation; anything else keeps
    /// the dialog open with its own text. When the backend cannot tell (no permission to
    /// look, an unsupported provider), the transfer starts and reports what stops it.
    pub(crate) fn transfer_destination_checked(
        &mut self,
        checked: DestinationCheckResult,
        send: &dyn Fn(Command) -> bool,
    ) {
        let Some(check) = self
            .copies
            .destination_check
            .take_if(|check| check.request == checked.request && check.path == checked.path)
        else {
            return;
        };
        if !self
            .copies
            .draft
            .as_ref()
            .is_some_and(|draft| draft.token == check.token && !draft.retire_requested)
        {
            return;
        }
        let missing = |result: &Result<bool, FsError>| matches!(result, Err(error) if error.kind == std::io::ErrorKind::NotFound);
        let not_a_folder = |result: &Result<bool, FsError>| {
            matches!(result, Ok(false))
                || matches!(result, Err(error) if error.kind == std::io::ErrorKind::NotADirectory)
        };
        let DestinationCheck {
            token,
            typed,
            path,
            step,
            choices,
            ..
        } = check;
        match step {
            CheckStep::Typed { named }
                if named && (matches!(checked.result, Ok(false)) || missing(&checked.result)) =>
            {
                // The item under the typed name, in the typed path's folder; a file of
                // that name already there is the job's question to replace.
                let (Some(parent), Some(name)) = (typed.parent(), typed.file_name()) else {
                    return self.refuse_destination(DESTINATION_FOLDER_REQUIRED.into());
                };
                // Before its folder is checked or made: the transfer would refuse it after.
                if cfg!(windows) && !midnight_core::is_windows_file_name(&name.to_string_lossy()) {
                    return self.refuse_destination(invalid_name_text(name));
                }
                let several = self
                    .copies
                    .draft
                    .as_ref()
                    .is_some_and(|draft| draft.input.roots() != 1);
                if several {
                    // Every item would take the name (a mask without `*` or `?`): asked.
                    let name = NewName {
                        name: name.to_owned(),
                        mask: true,
                    };
                    return self.ask_same_name(token, typed.clone(), parent.to_owned(), name);
                }
                let (parent, name) = (parent.to_owned(), NewName::plain(name.to_owned()));
                // The file's own name in its own folder: nothing to copy or move.
                if let Some(message) = self
                    .copies
                    .draft
                    .as_ref()
                    .and_then(|draft| draft.new_name_refusal(&parent, &name))
                {
                    return self.refuse_destination(message);
                }
                self.check_copy_destination(
                    &token,
                    typed.clone(),
                    parent,
                    CheckStep::Parent { name },
                    choices,
                    send,
                );
            }
            CheckStep::Typed { .. } if missing(&checked.result) => {
                self.ask_to_create(token, typed, path, None);
            }
            CheckStep::Parent { name } if missing(&checked.result) => {
                self.ask_to_create(token, typed, path, Some(name));
            }
            CheckStep::Typed { .. } | CheckStep::Parent { .. } if not_a_folder(&checked.result) => {
                self.refuse_destination(DESTINATION_FOLDER_REQUIRED.into());
            }
            CheckStep::Create { .. } if checked.result.is_err() => {
                let reason = checked
                    .result
                    .as_ref()
                    .err()
                    .map(crate::error_presentation::describe)
                    .unwrap_or_default();
                self.refuse_destination(format!(
                    "The folder {} could not be created. {reason}",
                    quoted(&path)
                ));
            }
            CheckStep::Create { .. } if not_a_folder(&checked.result) => {
                self.refuse_destination(DESTINATION_FOLDER_REQUIRED.into());
            }
            step => {
                let name = match step {
                    CheckStep::Typed { .. } => None,
                    CheckStep::Parent { name } => Some(name),
                    CheckStep::Create { name } => name,
                };
                self.start_checked_transfer(&token, path, name, checked.links, choices, send);
            }
        }
    }

    /// The checked folder takes the transfer, unless the Move or link handling stops it
    /// there first.
    pub(super) fn start_checked_transfer(
        &mut self,
        token: &str,
        folder: PathBuf,
        name: Option<NewName>,
        facts: Option<TransferLinkFacts>,
        choices: CopyDialogChoices,
        send: &dyn Fn(Command) -> bool,
    ) {
        if !self.owned_command_scope_available() {
            self.copy_dialog_reclaim_busy(token);
        } else if let Some(message) = self.copy_move_refusal(&folder, facts.as_ref()) {
            self.refuse_destination(message);
        } else if let Some(message) = self.copy_links_hold(&folder, choices.links, facts) {
            // The typed folder's link handling is shown, or explained, before starting.
            self.refuse_destination(message);
        } else {
            self.submit_copy_draft(folder, name, choices, send);
        }
    }

    /// The dialog stays open and says `message`.
    pub(super) fn refuse_destination(&mut self, message: String) {
        if let Some(draft) = self.copies.draft.as_mut() {
            draft.error = message;
        }
    }

    /// Ask whether several items should all take `name` in `folder`; OK on the same
    /// destination answers yes.
    fn ask_same_name(&mut self, token: String, typed: PathBuf, folder: PathBuf, name: NewName) {
        let Some(draft) = self.copies.draft.as_mut() else {
            return;
        };
        let note = same_name_question_text(&name.name, draft.intent);
        draft.error.clone_from(&note);
        self.copies.create_question = Some(CreateQuestion {
            token,
            typed,
            folder,
            name: Some(name),
            note,
            same_name: true,
        });
    }

    /// Ask whether to create `folder`; OK on the same destination answers yes.
    fn ask_to_create(
        &mut self,
        token: String,
        typed: PathBuf,
        folder: PathBuf,
        name: Option<NewName>,
    ) {
        let Some(draft) = self.copies.draft.as_mut() else {
            return;
        };
        let note = create_question_text(&folder, draft.intent);
        draft.error.clone_from(&note);
        self.copies.create_question = Some(CreateQuestion {
            token,
            typed,
            folder,
            name,
            note,
            same_name: false,
        });
    }
}
