//! Presentation of verified transfers and versioned conflict/error decisions.
use super::*;

fn refresh_draft(window: &MainWindow, presenter: &Presenter) {
    let Some(draft) = presenter
        .copies
        .draft
        .as_ref()
        .filter(|draft| !draft.retire_requested)
    else {
        if !window.get_copy_draft_token().is_empty() {
            // The native host restores its captured invoking item on explicit
            // close. Background retirement must not change owner focus.
            window.set_copy_draft_token("".into());
        }
        return;
    };
    window.set_copy_draft_error(draft.error.as_str().into());
    window.set_copy_draft_error_links(presenter.copy_draft_error_about_links());
    if window.get_copy_draft_token() == draft.token {
        return;
    }
    // The other panel's folder with the mask that keeps every name, as Salamander proposes.
    let destination = crate::presenter::proposed_destination_text(&draft.destination);
    let moving = draft.intent == TransferIntent::Move;
    window.set_copy_draft_move(moving);
    window.set_copy_draft_metadata_enabled(draft.metadata_available());
    // The dialog's first line names what is copied and ends where the destination field
    // takes over; where the items come from is its tooltip.
    window.set_copy_draft_body(
        draft
            .items
            .summary(draft.intent, &presenter.number_locale)
            .into(),
    );
    window.set_copy_draft_source(shown_text(&draft.source));
    // The destination field edits the raw path that the dialog confirms.
    window.set_copy_draft_destination(destination.as_str().into());
    window.set_copy_draft_selection_end(destination.len().min(i32::MAX as usize) as i32);
    window.set_copy_draft_token(draft.token.as_str().into());
}

pub(super) fn refresh(window: &MainWindow, presenter: &Presenter) {
    refresh_draft(window, presenter);
    if let Some((id, version)) = presenter.active_rename_decision() {
        if presenter.operations.preview.is_none()
            && presenter
                .copies
                .draft
                .as_ref()
                .is_none_or(|draft| draft.retire_requested)
            && let Some(conflict) = presenter
                .operations
                .rename_conflicts
                .iter()
                .find(|c| c.id == id && c.version == version)
        {
            refresh_conflict(window, presenter, conflict, "rename");
        }
        return;
    }
    if let Some(failure) = presenter.active_delete_failure() {
        if presenter.operations.preview.is_none()
            && presenter
                .copies
                .draft
                .as_ref()
                .is_none_or(|draft| draft.retire_requested)
        {
            refresh_delete_failure(window, failure);
        }
        return;
    }
    let Some((id, version)) = presenter.active_copy_decision() else {
        if !window.get_copy_token().is_empty() {
            window.set_copy_token("".into());
            window.invoke_close_copy_conflict();
        }
        return;
    };
    if presenter.operations.preview.is_some()
        || presenter
            .copies
            .draft
            .as_ref()
            .is_some_and(|draft| !draft.retire_requested)
    {
        return;
    }
    if let Some(failure) = presenter
        .copies
        .failures
        .iter()
        .find(|failure| failure.id == id && failure.version == version)
    {
        // The job's own word for what it does to the item: copied or moved.
        let intent = presenter
            .copies
            .progress
            .iter()
            .find(|progress| progress.id == failure.id)
            .map(|progress| progress.intent);
        refresh_failure(window, failure, intent);
        return;
    }
    let Some(conflict) = presenter
        .copies
        .conflicts
        .iter()
        .find(|conflict| conflict.id == id && conflict.version == version)
    else {
        return;
    };
    refresh_conflict(window, presenter, conflict, "copy");
}

fn refresh_conflict(
    window: &MainWindow,
    presenter: &Presenter,
    conflict: &CopyConflict,
    prefix: &str,
) {
    let token: SharedString = format!("{prefix}:{}:{}", conflict.id.0, conflict.version).into();
    let policy = if conflict.can_replace {
        if presenter.keep_replaced_files() {
            "Replace saves the existing destination file in a private recovery folder. Copy its location from Recent Jobs before closing the app."
        } else {
            "Replace overwrites the existing destination file without keeping a recovery copy."
        }
    } else if conflict.can_merge {
        "Merge keeps the items already in the destination folder. You’ll be asked about any file conflicts."
    } else {
        "Replacement and merging are unavailable for these items. Choose another name or skip."
    };
    if window.get_copy_token() == token {
        if window.get_copy_body() != policy {
            window.set_copy_body(policy.into());
        }
        return;
    }
    window.set_copy_is_failure(false);
    window.set_copy_can_replace(conflict.can_replace);
    window.set_copy_can_merge(conflict.can_merge);
    window.set_copy_conflict_move(
        prefix == "copy"
            && presenter.copies.progress.iter().any(|progress| {
                progress.id == conflict.id && progress.intent == TransferIntent::Move
            }),
    );
    // The decision window chooses the icon once its own display scale is known.
    let details =
        |item: &MutationItem, other: &MutationItem| describe(item, other, &presenter.number_locale);
    window.set_copy_source_details(details(&conflict.source, &conflict.target));
    window.set_copy_target_details(details(&conflict.target, &conflict.source));
    window.set_copy_body(policy.into());
    // The alternate name field edits a raw name.
    window.set_copy_name(
        conflict
            .destination
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .as_ref()
            .into(),
    );
    window.set_copy_token(token);
    window.invoke_show_copy_conflict();
}

fn refresh_failure(window: &MainWindow, failure: &CopyFailure, intent: Option<TransferIntent>) {
    let token: SharedString = format!("copy-error:{}:{}", failure.id.0, failure.version).into();
    if window.get_copy_token() == token {
        return;
    }
    window.set_copy_is_failure(true);
    window.set_copy_can_retry(failure.can_retry);
    window.set_copy_can_skip(failure.can_skip);
    window.set_copy_can_replace(false);
    window.set_copy_can_merge(false);
    window.set_copy_failure_title(failure_stage(failure.stage, intent).into());
    window.set_copy_source_details(failure_path(failure.source.as_deref()));
    window.set_copy_target_details(failure_path(Some(&failure.destination)));
    window.set_copy_body(shown_text(&failure_message(failure)));
    window.set_copy_name("".into());
    window.set_copy_token(token);
    window.invoke_show_copy_conflict();
}

/// A Delete failure in the shared failure prompt (`delete-error:{job}:{version}`), a
/// Trash refusal among them: the item is kept, and Retry, Skip or Cancel decide.
fn refresh_delete_failure(window: &MainWindow, failure: &DeleteFailure) {
    let token: SharedString = format!("delete-error:{}:{}", failure.id.0, failure.version).into();
    if window.get_copy_token() == token {
        return;
    }
    window.set_copy_is_failure(true);
    window.set_copy_can_retry(failure.can_retry);
    window.set_copy_can_skip(failure.can_skip);
    window.set_copy_can_replace(false);
    window.set_copy_can_merge(false);
    window.set_copy_source_details(ConflictDetails::default());
    window.set_copy_target_details(ConflictDetails::default());
    window.set_copy_body(shown_text(&delete_failure_details(failure)));
    window.set_copy_name("".into());
    window.set_copy_token(token);
    window.invoke_show_copy_conflict();
}

/// What the Delete was doing, why it stopped and which item it could not delete.
pub(crate) fn delete_failure_details(failure: &DeleteFailure) -> String {
    let action = match failure.mode {
        DeleteMode::Trash => "Moving to Trash",
        DeleteMode::Permanent => "Deleting permanently",
    };
    let mut detail = format!("{action}\n\n{}", failure.error.message);
    // A refusal by the Trash after the Delete started (its setting changed since F8, or
    // the item is too large for it): the item stays, as for any other failure.
    if failure.error.is_trash_unavailable() {
        detail.push_str(
            "\n\nThe Trash did not take this item, and it was kept. Retry once the Trash \
             takes it, Skip to keep it, or use Shift+Delete to delete it permanently.",
        );
    }
    // A permanent Delete asks for root permission when it is denied (Linux); moving to the
    // Trash never does, since root would delete the item instead.
    if cfg!(target_os = "linux")
        && failure.mode == DeleteMode::Trash
        && failure.error.kind == std::io::ErrorKind::PermissionDenied
        && !failure.error.is_trash_unavailable()
    {
        detail.push_str(
            "\n\nShift+Delete deletes it permanently instead, and asks for root permission \
             when it is needed.",
        );
    }
    append_path(&mut detail, "Item", &failure.error.path);
    detail
}

fn failure_path(path: Option<&std::path::Path>) -> ConflictDetails {
    ConflictDetails {
        full_path: path
            .map(|path| shown_text(&crate::error_presentation::path_text(path)))
            .unwrap_or_default(),
        ..Default::default()
    }
}

fn reported_path(failure: &CopyFailure) -> Option<&std::path::Path> {
    let path = &failure.error.path;
    (!path.as_os_str().is_empty()
        && *path != failure.destination
        && failure.source.as_ref() != Some(path))
    .then_some(path.as_path())
}

/// The prompt has its own heading and path rows. Keep lower-level operation
/// names in Jobs details, unless the provider supplied no other explanation.
fn failure_message(failure: &CopyFailure) -> String {
    let mut message = failure.error.message.trim().to_owned();
    if message.is_empty() {
        message.push_str(failure.error.operation);
    }
    if let Some(path) = reported_path(failure) {
        append_path(&mut message, "Reported path", path);
    }
    message
}

/// `intent` names what the job does to the item. Jobs details use neutral wording.
fn failure_stage(stage: CopyErrorStage, intent: Option<TransferIntent>) -> &'static str {
    match stage {
        CopyErrorStage::Preparing => "Preparing the transfer",
        CopyErrorStage::Reading => "Reading the source",
        CopyErrorStage::Writing => "Writing the destination",
        CopyErrorStage::Syncing => "Saving the destination",
        CopyErrorStage::Verifying => "Verifying the destination",
        CopyErrorStage::Publishing => match intent {
            Some(TransferIntent::Copy) => "Putting the copied item in place",
            Some(TransferIntent::Move) => "Putting the moved item in place",
            None => "Putting the verified item in place",
        },
        CopyErrorStage::Enumerating => "Reading folder contents",
        CopyErrorStage::CreatingDirectory => "Creating a destination folder",
        CopyErrorStage::MovingSource => "Moving the source",
        CopyErrorStage::RemovingSource => "Removing the verified source",
        CopyErrorStage::Cleanup => "Cleaning up temporary files",
        CopyErrorStage::PreservingMetadata => {
            "Preserving times and attributes (the item itself was copied)"
        }
        // The window's title ("Move would lose data") is this question's heading; its
        // message says what would be lost.
        CopyErrorStage::LosingData => "",
    }
}

pub(crate) fn failure_details(failure: &CopyFailure) -> String {
    let stage = failure_stage(failure.stage, None);
    let mut detail = if stage.is_empty() {
        failure.error.message.clone()
    } else {
        format!("{stage}\n\n{}", failure.error.message)
    };
    if let Some(source) = &failure.source {
        append_path(&mut detail, "Source", source);
    }
    append_path(&mut detail, "Destination", &failure.destination);
    if let Some(path) = reported_path(failure) {
        append_path(&mut detail, "Reported path", path);
    }
    detail.push_str(&format!("\n\nOperation: {}", failure.error.operation));
    detail
}

pub(super) fn path_parts(path: &std::path::Path) -> (SharedString, SharedString) {
    let Some(name) = path.file_name() else {
        return (
            path.to_string_lossy().as_ref().into(),
            SharedString::default(),
        );
    };
    let directory = path
        .parent()
        .unwrap_or_else(|| std::path::Path::new(""))
        .to_string_lossy();
    (
        directory.as_ref().into(),
        name.to_string_lossy().as_ref().into(),
    )
}

fn append_path(detail: &mut String, heading: &str, path: &std::path::Path) {
    detail.push_str(&format!(
        "\n\n{heading}\n{}",
        crate::error_presentation::path_text(path)
    ));
}

fn describe(item: &MutationItem, other: &MutationItem, locale: &NumberLocale) -> ConflictDetails {
    let size = match (item.kind, item.metadata.size) {
        (EntryKind::File, Some(bytes)) => format!(
            "{} ({})",
            crate::job_presentation::counted(bytes, "byte", "bytes", locale),
            format_size(bytes, locale)
        )
        .into(),
        (EntryKind::File, None) => "Unknown size".into(),
        _ => SharedString::default(),
    };
    let (modified_date, modified_time) = time_presentation::modified_columns(&item.metadata);
    let kind = match item.kind {
        EntryKind::File => "File",
        EntryKind::Directory => "Folder",
        EntryKind::DirectoryLink | EntryKind::Symlink => "Link",
        EntryKind::Other => "Special file",
    };
    let (directory, name) = path_parts(&item.path);
    let name = shown_text(&name);
    let directory = shown_text(&directory);
    ConflictDetails {
        name_tail: crate::job_presentation::name_tail(&name),
        directory_tail: crate::path_tail(&directory),
        full_path: shown_text(&item.path.to_string_lossy()),
        name,
        directory,
        kind: kind.into(),
        size,
        modified_date,
        modified_time,
        newer: item.kind == EntryKind::File
            && other.kind == EntryKind::File
            && item
                .metadata
                .modified
                .zip(other.metadata.modified)
                .is_some_and(|(this, that)| this > that),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failure_details_keep_full_unicode_paths_separate_from_the_message() {
        let source = format!("資料/{}/source.txt", "long folder/".repeat(70));
        let destination = format!("target/{}/資料.txt", "long folder/".repeat(70));
        let failure = CopyFailure {
            id: OperationId(1),
            version: 7,
            error: FsError::from_io(
                "write",
                std::path::Path::new("private/staging"),
                std::io::Error::other("Access denied"),
            ),
            source: Some(source.clone().into()),
            destination: destination.clone().into(),
            stage: CopyErrorStage::Writing,
            can_retry: true,
            can_skip: true,
        };
        let detail = failure_details(&failure);
        assert!(detail.contains(&format!("\n\nSource\n{source}")));
        assert!(detail.contains(&format!("\n\nDestination\n{destination}")));
        assert!(detail.contains("\n\nReported path\nprivate/staging"));
        assert!(detail.contains("\n\nAccess denied\n\n"));
        assert_eq!(
            failure_message(&failure),
            "Access denied\n\nReported path\nprivate/staging"
        );
        assert_eq!(
            failure_path(failure.source.as_deref()).full_path.as_str(),
            source
        );
        assert_eq!(
            failure_path(Some(&failure.destination)).full_path.as_str(),
            destination
        );
    }
    #[test]
    fn a_refused_move_names_the_move_phase_and_operation() {
        let failure = CopyFailure {
            id: OperationId(1),
            version: 1,
            error: FsError::from_io(
                "move",
                std::path::Path::new("data/locked"),
                std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "Permission denied: the folder is read-only.",
                ),
            ),
            source: Some("data/locked".into()),
            destination: "target".into(),
            stage: CopyErrorStage::MovingSource,
            can_retry: true,
            can_skip: true,
        };
        assert_eq!(failure_message(&failure), failure.error.message);
        let display = failure_details(&failure);
        assert!(
            display.starts_with("Moving the source\n\nPermission denied: the folder is read-only."),
            "{display}"
        );
        assert!(display.ends_with("\n\nOperation: move"), "{display}");
    }
    #[test]
    fn a_failure_putting_the_item_in_place_says_copied_or_moved_never_published() {
        let failure = CopyFailure {
            id: OperationId(1),
            version: 1,
            error: FsError::from_io(
                "rename",
                std::path::Path::new("target/report.txt"),
                std::io::Error::other("The name exists."),
            ),
            source: Some("data/report.txt".into()),
            destination: "target/report.txt".into(),
            stage: CopyErrorStage::Publishing,
            can_retry: true,
            can_skip: true,
        };
        for (intent, stage) in [
            (
                Some(TransferIntent::Copy),
                "Putting the copied item in place",
            ),
            (
                Some(TransferIntent::Move),
                "Putting the moved item in place",
            ),
            // Jobs details, which do not pass the job's kind.
            (None, "Putting the verified item in place"),
        ] {
            let display = failure_stage(failure.stage, intent);
            assert_eq!(display, stage);
            assert!(!display.to_lowercase().contains("publish"), "{display}");
        }
        assert!(!failure_details(&failure).to_lowercase().contains("publish"));
    }
    #[test]
    fn conflict_tooltip_and_ellipsis_use_the_shown_path() {
        let item = MutationItem {
            path: "資料/Reports/February photo\u{202e}gpj.exe".into(),
            kind: EntryKind::File,
            metadata: EntryMetadata::default(),
        };
        let detail = describe(&item, &item, &NumberLocale::default());
        assert_eq!(detail.directory_tail, "/Reports");
        assert_eq!(detail.name, r"February photo\u202Egpj.exe");
        assert_eq!(
            detail.full_path,
            r"資料/Reports/February photo\u202Egpj.exe"
        );
        assert!(detail.name.ends_with(detail.name_tail.as_str()));
        assert!(detail.name_tail.ends_with(".exe"));
    }

    #[test]
    fn conflict_details_use_panel_dates_and_compare_full_timestamps() {
        for (kind, label) in [
            (EntryKind::File, "File"),
            (EntryKind::Directory, "Folder"),
            (EntryKind::Symlink, "Link"),
            (EntryKind::Other, "Special file"),
        ] {
            let mut item = MutationItem {
                path: "資料/source".into(),
                kind,
                metadata: EntryMetadata::default(),
            };
            let unknown = describe(&item, &item, &NumberLocale::default());
            assert_eq!(unknown.kind, label);
            assert_eq!(
                unknown.size,
                if kind == EntryKind::File {
                    "Unknown size"
                } else {
                    ""
                }
            );
            assert_eq!(unknown.modified_date, "—");
            assert_eq!(unknown.modified_time, "—");
            let mut other = item.clone();
            item.metadata.size = Some(123);
            item.metadata.modified =
                Some(std::time::UNIX_EPOCH + std::time::Duration::from_nanos(100));
            item.metadata.localized_modified = Some(LocalizedDateTime {
                date: "local date".into(),
                time: "1 PM".into(),
            });
            let locale = NumberLocale::default();
            let detail = describe(&item, &other, &locale);
            assert_eq!(detail.modified_date, "local date");
            assert_eq!(detail.modified_time, "1 PM");
            assert_eq!(detail.size.contains("123 bytes"), kind == EntryKind::File);
            assert_eq!(detail.directory, "資料");
            assert_eq!(detail.name, "source");
            assert_eq!(detail.full_path, "資料/source");
            assert!(!detail.newer, "the other time is unknown");
            assert!(!describe(&item, &item, &locale).newer, "equal times");
            other.metadata.modified = Some(std::time::UNIX_EPOCH);
            assert_eq!(
                describe(&item, &other, &locale).newer,
                kind == EntryKind::File
            );
            assert!(!describe(&other, &item, &locale).newer);
        }
    }
    #[test]
    fn a_one_byte_file_is_described_in_the_singular() {
        let item = MutationItem {
            path: "one.txt".into(),
            kind: EntryKind::File,
            metadata: EntryMetadata {
                size: Some(1),
                ..EntryMetadata::default()
            },
        };
        let detail = describe(&item, &item, &NumberLocale::default());
        assert_eq!(detail.size, "1 byte (1 B)");
    }
}
