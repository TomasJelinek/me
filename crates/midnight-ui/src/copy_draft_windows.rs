//! Copy/Move adapter: backend captures stay in Presenter, edits stay in the form.
use crate::{
    MainWindow, OperationPresentation, Presenter,
    presenter::{CopyDialogChoices, LinkChoiceView},
    transfer_link_option,
};
use midnight_core::{Command, TransferMetadataPolicy, TransferStartPolicy, TransferVerification};
use slint::{ModelRc, SharedString, VecModel};
use std::rc::Rc;

/// `links` is the draft's link choice, None when it has none (archive members);
/// `extras` whether it offers the stream and extended metadata options;
/// `preserve` and `verification` are the choices from the last admitted dialog.
pub(super) fn initialize(
    window: &OperationPresentation<'_>,
    main: &MainWindow,
    links: Option<LinkChoiceView>,
    extras: bool,
    preserve: bool,
    verification: TransferVerification,
) {
    let title = if main.get_copy_draft_move() {
        "Move"
    } else {
        "Copy"
    };
    window.set_title_text(title.into());
    window.set_confirm_text(title.into());
    // The first line ("Copy “report.pdf” (1.2 MiB) to:"), with where the items come from
    // as its tooltip; what the job verifies is the primary action's tooltip.
    window.set_body(main.get_copy_draft_body());
    window.set_body_hint(format!("From: {}", main.get_copy_draft_source()).into());
    window.set_full_verification(verification == TransferVerification::FullSha256);
    window.set_wait_visible(true);
    window.set_wait_checked(false);
    window.set_links_visible(links.is_some());
    window.set_link_choices(ModelRc::from(Rc::new(VecModel::from(vec![
        SharedString::from(transfer_link_option::COPY_FILES),
        SharedString::from(transfer_link_option::KEEP_LINKS),
    ]))));
    window.set_link_hint(transfer_link_option::hint("").into());
    window.set_link_reason("".into());
    window.set_link_warning("".into());
    refresh_links(window, links.as_ref());
    window.set_has_name(true);
    window.set_initial_name(main.get_copy_draft_destination());
    window.set_selection_end(main.get_copy_draft_selection_end());
    // The field's accessible name; the first line, which ends with "to:", labels it.
    window.set_input_label("Destination folder".into());
    window.set_native_icon(main.get_action_icons().copy);
    // Every Copy and Move can preserve times and attributes, of any number of items;
    // archive members keep the metadata available from their archive.
    window.set_option_visible(true);
    window.set_option_enabled(true);
    window.set_option_checked(preserve);
    window.set_option_label("Preserve times and attributes".into());
    // Neither is remembered: each dialog starts with both off. Alternate data streams
    // are NTFS's; archive members carry neither.
    window.set_extended_visible(extras);
    window.set_extended_checked(false);
    window.set_streams_visible(extras && cfg!(windows));
    window.set_streams_ignored(false);
    window.set_option_hint("Give each copied file and folder its source's created, modified and accessed times and its attributes (Windows: Read-only, Hidden, System, Archive, Not content indexed; Linux: permissions without set-ID bits; archive members: recorded times and attributes, when available). The content is verified as always. What the destination cannot store is a warning of the job, not an error.".into());
}

/// Shows the presenter's link choice, why the default was chosen (at the start of the
/// choice's tooltip) and what keeping links does where it cannot work (the note under the
/// choice). Unchanged values are not set again.
pub(super) fn refresh_links(window: &OperationPresentation<'_>, links: Option<&LinkChoiceView>) {
    let Some(links) = links else {
        return;
    };
    let index = if links.copy_files { 0 } else { 1 };
    if window.get_link_choice() != index {
        window.set_link_choice(index);
    }
    if window.get_link_reason().as_str() != links.reason {
        window.set_link_reason(links.reason.as_str().into());
        window.set_link_hint(transfer_link_option::hint(&links.reason).into());
    }
    if window.get_link_warning().as_str() != links.warning {
        window.set_link_warning(links.warning.as_str().into());
    }
}

/// Capture the controls still set in this dialog when the user confirms.
pub(super) fn confirm(
    p: &mut Presenter,
    token: &str,
    destination: &str,
    window: &OperationPresentation<'_>,
    send: &dyn Fn(Command) -> bool,
) -> String {
    let generation = p.desktop.notice_generation;
    let copy_files = window
        .get_links_visible()
        .then(|| window.get_link_choice() == 0);
    p.confirm_copy_dialog_with_choices(
        token,
        destination,
        CopyDialogChoices {
            metadata: if window.get_option_checked() {
                TransferMetadataPolicy::PreserveTimesAndAttributes
            } else {
                TransferMetadataPolicy::ContentOnly
            },
            verification: Some(TransferVerification::from_checksum_enabled(
                window.get_full_verification(),
            )),
            start_policy: if window.get_wait_checked() {
                TransferStartPolicy::WaitForEarlier
            } else {
                TransferStartPolicy::Immediate
            },
            links: transfer_link_option::policy(copy_files),
            extras: midnight_core::TransferExtras {
                ignore_named_streams: window.get_streams_visible() && window.get_streams_ignored(),
                extended_metadata: window.get_extended_visible() && window.get_extended_checked(),
            },
        },
        send,
    );
    // This synchronous call is the only writer under the Presenter borrow.
    // Route only its newly generated admission notice to the still-open child;
    // an unrelated earlier notice is not consumed or assigned a new identity.
    let notice = if p.desktop.notice_generation != generation
        && p.copies
            .draft
            .as_ref()
            .is_some_and(|draft| !draft.retire_requested)
    {
        p.desktop.notice.take().map(|(_, message)| message)
    } else {
        None
    };
    let checking = p
        .copies
        .destination_check
        .as_ref()
        .is_some_and(|check| check.token == token);
    if let Some(draft) = p
        .copies
        .draft
        .as_mut()
        .filter(|draft| draft.token == token && !draft.retire_requested)
    {
        if let Some(message) = notice {
            draft.error = message;
        }
        // The backend is checking the typed folder: its answer admits the transfer
        // or shows the dialog's refusal.
        if draft.error.is_empty() && checking {
            String::new()
        } else if draft.error.is_empty() {
            "The transfer was not admitted. Try again.".into()
        } else {
            draft.error.clone()
        }
    } else {
        String::new()
    }
}
