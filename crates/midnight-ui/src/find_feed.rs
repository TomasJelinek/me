//! Search results fed to a panel: the list's models, its callbacks and the routing
//! of panel actions (keys and the function bar) to the results. No filesystem
//! access or ordering work happens here.
use crate::{
    FeedPresentation, FeedView, MainWindow, Presenter,
    file_keys::FileKey,
    presenter::find::feed::{FeedAction, FeedMove},
    shown_text,
};
use midnight_core::*;
use slint::ComponentHandle;
use std::{cell::RefCell, rc::Rc};

// Codes of `FeedPresentation.action`, sent by `dispatch`.
const LEAVE: i32 = 0;
const GO_TO: i32 = 1;
const PREVIOUS_SELECTED: i32 = 8;
const NEXT_SELECTED: i32 = 9;
const TOGGLE: i32 = 10;
const TOGGLE_ADVANCE: i32 = 11;
const MASK_INVERT: i32 = 12;
const BULK: i32 = 20;
const VIEW: i32 = 30;
const VIEW_BASIC: i32 = 31;
const EDIT: i32 = 32;
const COPY_TO: i32 = 33;
const MOVE_TO: i32 = 34;
const TRASH: i32 = 35;
const DELETE: i32 = 36;
const CLIPBOARD_COPY: i32 = 37;
const CLIPBOARD_CUT: i32 = 38;
const PROPERTIES: i32 = 39;
const MAKE_FILE_LIST: i32 = 40;

fn action(code: i32) -> Option<FeedAction> {
    Some(match code {
        LEAVE => FeedAction::Leave,
        GO_TO => FeedAction::GoTo,
        PREVIOUS_SELECTED => FeedAction::Move(FeedMove::PreviousSelected),
        NEXT_SELECTED => FeedAction::Move(FeedMove::NextSelected),
        TOGGLE => FeedAction::Toggle { advance: false },
        TOGGLE_ADVANCE => FeedAction::Toggle { advance: true },
        MASK_INVERT => FeedAction::MaskInvert,
        code if (BULK..BULK + 6).contains(&code) => FeedAction::Bulk(bulk_operation(code - BULK)?),
        VIEW => FeedAction::View(false),
        VIEW_BASIC => FeedAction::View(true),
        EDIT => FeedAction::Edit,
        COPY_TO => FeedAction::Transfer(TransferIntent::Copy),
        MOVE_TO => FeedAction::Transfer(TransferIntent::Move),
        TRASH => FeedAction::Delete(DeleteMode::Trash),
        DELETE => FeedAction::Delete(DeleteMode::Permanent),
        CLIPBOARD_COPY => FeedAction::Clipboard { cut: false },
        CLIPBOARD_CUT => FeedAction::Clipboard { cut: true },
        PROPERTIES => FeedAction::Properties,
        MAKE_FILE_LIST => FeedAction::MakeFileList,
        _ => return None,
    })
}

/// A bulk selection code (`FileKey::Bulk` 0–5) as the operation a panel applies for
/// it (`MainWindow.bulk-selection`), so that the list marks rows as a panel does.
fn bulk_operation(code: i32) -> Option<SelectionOperation> {
    Some(match code {
        0 => SelectionOperation::All,
        1 => SelectionOperation::Clear,
        2 => SelectionOperation::Invert,
        3 => SelectionOperation::FilesOnly,
        4 => SelectionOperation::InvertAll,
        5 => SelectionOperation::ClearFilesOnly,
        _ => return None,
    })
}

/// A panel action for `pane`, taken before the folder under a shown result list
/// sees it. None lets the ordinary dispatch run (panel switch, path, windows).
pub(crate) fn dispatch(window: &MainWindow, pane: i32, key: &FileKey) -> Option<i32> {
    let feeds = window.global::<FeedPresentation>();
    let open = if pane == 0 {
        feeds.get_left().open
    } else {
        feeds.get_right().open
    };
    if !open {
        return None;
    }
    let refuse = |label: &str| {
        feeds.invoke_refuse(pane, label.into());
        Some(1)
    };
    let code = match key {
        FileKey::Panel(0) => return None,
        FileKey::Panel(10) => GO_TO,
        FileKey::Panel(1..=7 | 11 | 12) => return None,
        FileKey::Panel(8) => TOGGLE,
        FileKey::Panel(9) => TOGGLE_ADVANCE,
        FileKey::Panel(13) => PREVIOUS_SELECTED,
        FileKey::Panel(14) => NEXT_SELECTED,
        FileKey::Panel(_) => return Some(1),
        // Keypad + and −, Ctrl+= and Ctrl+−: masks select folder entries.
        FileKey::Bulk(6 | 7) => return None,
        // Keypad *: inverts the marks as in a panel, the folders' too when Select by
        // mask includes folders (`Presenter::mask_invert_operation`).
        FileKey::Bulk(8) => MASK_INVERT,
        FileKey::Bulk(operation) => BULK + operation,
        FileKey::Action(0 | 2 | 4) => LEAVE,
        FileKey::Action(1 | 3 | 5) => return None,
        FileKey::Action(_) => return Some(1),
        FileKey::View(basic) => {
            if *basic {
                VIEW_BASIC
            } else {
                VIEW
            }
        }
        FileKey::Edit => EDIT,
        FileKey::Mutation(1) => TRASH,
        FileKey::Mutation(2) => DELETE,
        FileKey::Mutation(0) => return None,
        FileKey::Mutation(3) => return refuse("Create folder"),
        FileKey::Mutation(_) => return refuse("New file"),
        FileKey::Clipboard(0) => CLIPBOARD_COPY,
        FileKey::Clipboard(2) => COPY_TO,
        FileKey::Clipboard(3) => MOVE_TO,
        FileKey::Clipboard(4) => CLIPBOARD_CUT,
        FileKey::Clipboard(_) => return refuse("Paste"),
        FileKey::Properties => PROPERTIES,
        FileKey::Sort(_) => return None,
        FileKey::FolderSizes => return None,
        FileKey::Metadata(_) => return None,
        FileKey::CompareFiles => return None,
        FileKey::Checksums => return None,
        FileKey::MakeFileList => MAKE_FILE_LIST,
        FileKey::UserCommand(_) => return None,
        FileKey::Compare => return refuse("Compare directories"),
        // Consumed as before when nothing is shown (Escape over the results).
        FileKey::ClearComparison => {
            window.global::<crate::CompareBadges>().invoke_clear();
            return Some(1);
        }
        FileKey::Filter => return None,
        FileKey::Native
        | FileKey::Consumed
        | FileKey::ClearSearch
        | FileKey::ErasePrevious
        | FileKey::ClearAndInsert => return None,
        FileKey::FocusPath
        | FileKey::Find
        | FileKey::DriveInfo
        | FileKey::Zoom
        | FileKey::TryDrive(_)
        | FileKey::Window(_) => return None,
    };
    feeds.invoke_action(pane, code);
    Some(1)
}

pub(crate) fn install(
    main: &MainWindow,
    state: &Rc<RefCell<Presenter>>,
    send: &Rc<dyn Fn(Command) -> bool>,
    begin_owned: &crate::BeginOwned,
) {
    let feeds = main.global::<FeedPresentation>();
    // Like the panel's own callbacks: a Copy/Move draft or a delete capture is built
    // inside the host's owned-command scope, so its owners reach reclamation.
    macro_rules! callback {
        ($name:ident, |$p:ident, $send:ident $(, $arg:ident)*| $body:block) => {{
            let state = state.clone();
            let sender = send.clone();
            let begin = begin_owned.clone();
            let weak = main.as_weak();
            feeds.$name(move |$($arg),*| {
                if crate::owned_commands::with_control_commands(
                    &state,
                    &begin,
                    sender.as_ref(),
                    |$p, $send| $body,
                )
                .is_none()
                {
                    return;
                }
                if let Some(main) = weak.upgrade() {
                    crate::refresh(&main, &state.borrow());
                }
            });
        }};
    }
    callback!(on_action, |p, send, pane, code| {
        if let Some(action) = action(code) {
            p.feed_action(crate::pane(pane), action, send);
        }
    });
    callback!(on_refuse, |p, _send, pane, label| {
        let _ = pane;
        p.feed_refuse(&label);
    });
}

pub(crate) fn refresh(main: &MainWindow, presenter: &Presenter) {
    let feeds = main.global::<FeedPresentation>();
    for pane in [PaneId::Left, PaneId::Right] {
        let view = presenter.feed(pane).map_or_else(FeedView::default, |feed| {
            let sort = feed.projection.desired.sort;
            FeedView {
                open: true,
                title: shown_text(&feed.title(presenter)),
                status: shown_text(&status(feed, presenter)),
                cursor: if feed.entries.is_empty() {
                    -1
                } else {
                    feed.cursor as i32
                },
                sort_column: match sort.column {
                    FindSortColumn::Name => 0,
                    FindSortColumn::Size => 1,
                    FindSortColumn::Modified => 2,
                    FindSortColumn::Extension => 3,
                    FindSortColumn::Attributes => 4,
                    FindSortColumn::FileType => 6,
                    FindSortColumn::Path => 8,
                },
                descending: sort.descending,
                show_hidden: feed.projection.desired.show_hidden,
            }
        });
        if pane == PaneId::Left {
            feeds.set_left(view);
        } else {
            feeds.set_right(view);
        }
    }
}

/// Focused metadata, then marks, their size, omitted results and list keys.
pub(crate) fn status(
    feed: &crate::presenter::find::feed::FeedPane,
    presenter: &Presenter,
) -> String {
    let locale = &presenter.number_locale;
    let mut text = format!(
        "{} of {} selected",
        locale.format_u64(feed.selected_count as u64),
        locale.format_u64(feed.entries.len() as u64)
    );
    if feed.selected_bytes > 0 {
        text.push_str(&format!(
            " · {}",
            crate::size_presentation::file_size(
                feed.selected_bytes,
                presenter.preferences.values.size_display,
                locale
            )
        ));
    }
    if feed.omitted > 0 {
        text.push_str(&format!(
            " · {} {} not shown",
            locale.format_u64(feed.omitted as u64),
            if feed.omitted == 1 {
                "archive member"
            } else {
                "archive members"
            }
        ));
    }
    text.push_str(" · Enter: open · Backspace: back to folder");
    let Some(entry) = feed.focused() else {
        return text;
    };
    let mut details = vec![entry.display_name.clone()];
    details.push(if entry.kind == EntryKind::Directory {
        "<DIR>".into()
    } else {
        entry.metadata.size.map_or_else(
            || "Size unknown".into(),
            |bytes| format!("{} bytes", locale.format_u64(bytes)),
        )
    });
    if let Some(size) = feed.sizes.folder_size_text(entry, presenter) {
        details.push(format!("Size: {size}"));
    }
    if let Some(time) = crate::time_presentation::modified(&entry.metadata) {
        details.push(format!("{} {}", time.date, time.time));
    }
    details.extend(
        crate::detail_attributes::fields(&entry.metadata)
            .into_iter()
            .map(|(label, value)| format!("{label}: {value}")),
    );
    format!("{}\n{text}", details.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_bulk_selection_action_reaches_the_list_with_its_panel_meaning() {
        for (id, operation) in [
            ("selection.all", SelectionOperation::All),
            ("selection.files", SelectionOperation::FilesOnly),
            ("selection.clear", SelectionOperation::Clear),
            ("selection.clear-files", SelectionOperation::ClearFilesOnly),
            ("selection.invert", SelectionOperation::Invert),
            ("selection.invert-all", SelectionOperation::InvertAll),
        ] {
            let Some(FileKey::Bulk(code)) = crate::file_keys::semantic(id, false) else {
                panic!("{id} is a bulk selection key");
            };
            assert_eq!(
                action(BULK + code),
                Some(FeedAction::Bulk(operation)),
                "{id}"
            );
        }
    }

    #[test]
    fn keypad_star_reaches_the_list_as_the_panels_mask_invert() {
        assert_eq!(
            crate::file_keys::semantic("selection.mask-invert", false),
            Some(FileKey::Bulk(8))
        );
        // `dispatch` sends keypad * (`FileKey::Bulk(8)`) as MASK_INVERT, which the
        // presenter resolves with the folder choice of Select by mask.
        assert_eq!(action(MASK_INVERT), Some(FeedAction::MaskInvert));
    }
}
