//! A chosen folder updates the current draft's field. Confirmation still checks its destination.
use super::*;

/// What the destination field `edited` names: the proposed or chosen folder as it is, an
/// absolute path, or a name typed alone or a mask, resolved against `source_folder`, the
/// folder of the items (`midnight_core::resolve_typed_destination`).
pub(super) fn resolve_destination(
    proposed: &Path,
    picked: Option<&(DesktopRequestId, PathBuf)>,
    edited: &str,
    source_folder: Option<&Path>,
) -> Result<TypedDestination, String> {
    // The latest native selection wins even when distinct native names display identically.
    let displayed = picked.map_or(proposed, |(_, path)| path.as_path());
    for original in [displayed, proposed] {
        // The folder as shown, or as proposed with the mask that keeps every name.
        let kept = if original.to_string_lossy() == edited {
            None
        } else if proposed_destination_text(original) == edited {
            Some(midnight_core::KEEP_NAMES_MASK.to_owned())
        } else {
            continue;
        };
        validate_picked_path(original).map_err(|_| DESTINATION_FOLDER_REQUIRED.to_owned())?;
        return Ok(match kept {
            None => TypedDestination::Path(original.to_owned()),
            Some(mask) => TypedDestination::Mask {
                folder: original.to_owned(),
                mask,
            },
        });
    }
    if crate::native_path_edit::ambiguous_edit(displayed, edited)
        || crate::native_path_edit::ambiguous_edit(proposed, edited)
    {
        return Err(concat!(
            "The displayed destination folder contains characters this editor cannot represent. ",
            "Enter another complete path without replacement characters."
        )
        .into());
    }
    midnight_core::resolve_typed_destination(edited, source_folder)
        .map_err(|error| destination::typed_destination_text(edited, error))
}

impl Presenter {
    /// Reuse confirmation's native path resolution, including a losslessly picked path.
    pub(crate) fn copy_destination_warning(&self, edited: &str) -> &'static str {
        let Some(draft) = self
            .copies
            .draft
            .as_ref()
            .filter(|draft| !draft.retire_requested)
        else {
            return "";
        };
        let Some(source) = draft.source_folder.as_deref() else {
            return "";
        };
        match resolve_destination(
            &draft.destination,
            self.copies.picked_destination.as_ref(),
            edited,
            Some(source),
        ) {
            Ok(TypedDestination::Path(path)) if draft.is_source_folder(&path) => {
                destination::SAME_FOLDER
            }
            Ok(TypedDestination::Mask { folder, mask })
                if mask == midnight_core::KEEP_NAMES_MASK && draft.is_source_folder(&folder) =>
            {
                destination::SAME_FOLDER
            }
            _ => "",
        }
    }

    pub(crate) fn browse_copy_destination(
        &mut self,
        token: &str,
        edited: &str,
        owner: PathPickerOwner,
        send: &dyn Fn(Command) -> bool,
    ) {
        let Some(draft) = self.copies.draft.as_mut().filter(|draft| {
            draft.token == token && !draft.retire_requested && !self.operations.closing
        }) else {
            return;
        };
        if self.copies.destination_picker.is_some() {
            return;
        }
        let picked = self.copies.picked_destination.as_ref();
        // A mask opens at its folder.
        let directory = match resolve_destination(
            &draft.destination,
            picked,
            edited,
            draft.source_folder.as_deref(),
        ) {
            Ok(TypedDestination::Path(path)) => path,
            Ok(TypedDestination::Mask { folder, .. }) => folder,
            Err(_) => picked.map_or_else(|| draft.destination.clone(), |(_, p)| p.clone()),
        };
        let request = self.desktop.request();
        if send(Command::PickPath {
            request,
            input: PathPickerRequest {
                kind: PathPickerKind::Directory,
                title: "Choose destination folder".into(),
                initial_directory: Some(directory),
                initial_name: None,
                owner,
            },
        }) {
            // An earlier OK may still be checking a different typed path. Its reply
            // must never start a transfer after the user has reopened the destination.
            if let Some(check) = self.copies.destination_check.take() {
                check.cancel.cancel();
            }
            // Choosing a folder answers no to creating the typed one.
            if self.copies.create_question.take().is_some() {
                draft.error.clear();
            }
            self.copies.destination_picker = Some(request);
        } else {
            draft.error = "The folder chooser is busy. Try Browse again.".into();
        }
    }

    pub(crate) fn copy_destination_picked(
        &mut self,
        request: DesktopRequestId,
        result: Result<Option<PathBuf>, FsError>,
    ) {
        if self.copies.destination_picker != Some(request) {
            return;
        }
        self.copies.destination_picker = None;
        let Some(draft) = self.copies.draft.as_mut().filter(|d| !d.retire_requested) else {
            return;
        };
        if self.operations.closing {
            return;
        }
        match result {
            Ok(Some(path)) => match validate_picked_path(&path) {
                Ok(()) => {
                    self.copies.picked_destination = Some((request, path));
                    draft.error.clear();
                }
                Err(error) => draft.error = crate::error_presentation::describe(&error),
            },
            Ok(None) => {}
            Err(error) => draft.error = crate::error_presentation::describe(&error),
        }
    }

    pub(crate) fn cancel_copy_destination_picker(
        &mut self,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        if let Some(request) = self.copies.destination_picker {
            if !send(Command::CancelPathPicker { request }) {
                return false;
            }
            self.copies.destination_picker = None;
        }
        true
    }
}
