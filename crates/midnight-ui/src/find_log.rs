//! The Find Log: the messages of one Find window's search (what failed and where, the
//! limits it reached) in a window of its own, updated while the search runs. Closing it
//! leaves the search and the Find window as they are.
use super::{budget, counts};
use crate::column_sort::{self, ColumnSort};
use crate::dialog_host::{DialogHost, DialogOwner, DialogSessions};
use crate::{FindLogRow, FindLogWindow, FindWindow, MainWindow, Presenter, Theme, shown_text};
use midnight_core::*;
use slint::{ComponentHandle, SharedString, VecModel};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

/// One message as the log shows it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Message {
    /// 0: an error, 1: a limit the search reached.
    kind: i32,
    text: String,
    /// The file or folder the message is about; empty for none.
    path: PathBuf,
    /// Everything known: the full system message, the path and the operation.
    details: String,
}

/// An open Find Log window.
pub(super) struct LogRecord {
    window: FindLogWindow,
    host: Rc<DialogHost>,
    rows: Rc<VecModel<FindLogRow>>,
    listed: Rc<RefCell<Listed>>,
    theme: Option<(i32, i32, SharedString, i32, i32)>,
}

/// What an open log lists: the messages in the order they arose, the order its rows show
/// them in, and the sort by a heading that made that order (none: as they arose).
#[derive(Default)]
struct Listed {
    messages: Vec<Message>,
    /// The message each row shows.
    order: Vec<usize>,
    sort: Option<ColumnSort>,
}

impl Listed {
    /// The messages in the order of the sort: by Type (0), Text (1) or File or Directory
    /// (2), each then by the others and by when it arose.
    fn sorted(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.messages.len()).collect();
        let Some(sort) = self.sort else {
            return order;
        };
        let paths: Vec<_> = self
            .messages
            .iter()
            .map(|message| message.path.to_string_lossy())
            .collect();
        order.sort_by(|&a, &b| {
            let (x, y) = (&self.messages[a], &self.messages[b]);
            let by_text = || column_sort::text(&x.text, &y.text);
            let by_path = || column_sort::text(&paths[a], &paths[b]);
            let order = match sort.column {
                0 => x.kind.cmp(&y.kind).then_with(by_text).then_with(by_path),
                1 => by_text().then_with(by_path),
                _ => by_path().then_with(by_text),
            };
            sort.direct(order.then(a.cmp(&b)))
        });
        order
    }

    /// Show the messages in the order of the sort, keeping `chosen` (a message) chosen.
    fn show(&mut self, window: &FindLogWindow, rows: &VecModel<FindLogRow>, chosen: Option<usize>) {
        self.order = self.sorted();
        rows.set_vec(
            self.order
                .iter()
                .map(|&index| row(&self.messages[index]))
                .collect::<Vec<_>>(),
        );
        let current =
            chosen.and_then(|chosen| self.order.iter().position(|&index| index == chosen));
        window.set_current(current.map_or(-1, |row| row as i32));
    }

    /// The message shown in `row` of the window.
    fn chosen(&self, row: i32) -> Option<usize> {
        usize::try_from(row)
            .ok()
            .and_then(|row| self.order.get(row).copied())
    }
}

impl Drop for LogRecord {
    /// A dropped log (its Find window closed, or the log closed) leaves no window behind.
    fn drop(&mut self) {
        self.host.close(self.window.window());
    }
}

/// The session's messages in the order they arose: the failures, the errors counted
/// beyond those kept, the limits reached, then the window's own error.
pub(super) fn messages(s: &crate::presenter::find::FindSession) -> Vec<Message> {
    let failures = s.failures();
    let mut messages: Vec<Message> = failures.iter().map(failure).collect();
    let unlisted = s.progress.errors.saturating_sub(failures.len() as u64);
    if unlisted > 0 && !failures.is_empty() {
        messages.push(Message {
            kind: 1,
            text: format!(
                "{unlisted} more {} not listed",
                if unlisted == 1 { "error" } else { "errors" }
            ),
            path: PathBuf::new(),
            details: format!(
                "The search counted {} errors and keeps the first {} of them here.",
                s.progress.errors,
                failures.len()
            ),
        });
    }
    if let Some(summary) = &s.summary {
        for &reached in &summary.reached_budgets {
            let limit = budget(reached);
            messages.push(Message {
                kind: 1,
                text: format!("Limit reached: {limit}"),
                path: PathBuf::new(),
                details: format!(
                    "The search reached its limit on {limit}, so it is incomplete: some files \
                     or folders were not searched. The results found are listed."
                ),
            });
        }
    }
    if !s.error.is_empty() {
        messages.push(Message {
            kind: 0,
            text: s.error.lines().next().unwrap_or_default().trim().to_owned(),
            path: PathBuf::new(),
            details: s.error.clone(),
        });
    }
    messages
}

/// How many messages the log of this session shows, without formatting them.
pub(super) fn count(s: &crate::presenter::find::FindSession) -> usize {
    let failures = s.failures().len();
    let unlisted = usize::from(failures > 0 && s.progress.errors > failures as u64);
    failures
        + unlisted
        + s.summary
            .as_ref()
            .map_or(0, |summary| summary.reached_budgets.len())
        + usize::from(!s.error.is_empty())
}

fn failure(error: &FsError) -> Message {
    let reason = error.message.lines().next().unwrap_or_default().trim();
    Message {
        kind: 0,
        text: format!("{}: {reason}", operation_text(error.operation)),
        path: error.path.clone(),
        details: crate::error_presentation::describe(error),
    }
}

/// What the search was doing, in the user's words.
fn operation_text(operation: &str) -> String {
    match operation {
        "find directory" => "Error reading directory".into(),
        "find child" => "Error opening".into(),
        "find content" => "Error reading file contents".into(),
        "find metadata" | "find identity" | "find revision" => "Error reading properties".into(),
        "find source" => "Error opening search folder".into(),
        "find files" => "Search error".into(),
        other => format!("Error during {other}"),
    }
}

/// The messages as text, for the clipboard: each one's type and text, then its details.
pub(super) fn text(messages: &[Message]) -> String {
    messages
        .iter()
        .map(|message| {
            format!(
                "{}: {}\n{}",
                if message.kind == 0 { "Error" } else { "Limit" },
                message.text,
                message.details
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn row(message: &Message) -> FindLogRow {
    FindLogRow {
        kind: message.kind,
        text: shown_text(&message.text),
        path: if message.path.as_os_str().is_empty() {
            SharedString::default()
        } else {
            shown_text(&crate::error_presentation::path_text(&message.path))
        },
        details: shown_text(&message.details),
    }
}

/// Open, update or close the Find Log of session `id` as the presenter has it.
pub(super) fn sync(
    main: &MainWindow,
    find: &FindWindow,
    log: &mut Option<LogRecord>,
    id: FindSessionId,
    sessions: &RefCell<DialogSessions>,
    state: &Rc<RefCell<Presenter>>,
    send: &Rc<dyn Fn(Command) -> bool>,
) {
    let (open, raise) = {
        let p = state.borrow();
        p.finds
            .sessions
            .get(&id)
            .map_or((false, false), |s| (s.log_open, s.log_raise.take()))
    };
    if !open {
        if let Some(record) = log.take() {
            record.host.close(record.window.window());
        }
        return;
    }
    let created = log.is_none();
    if created {
        match create(main, find, id, sessions, state, send) {
            Ok(record) => *log = Some(record),
            Err(_) => {
                close_after_refresh(state, id);
                return;
            }
        }
    }
    let Some(record) = log.as_mut() else {
        return;
    };
    update(main, record, id, state);
    let window = record.window.window();
    if created {
        if record.host.show(window).is_err() {
            *log = None;
            close_after_refresh(state, id);
            return;
        }
        record.window.invoke_begin();
    } else if raise {
        record.host.activate(window);
    }
}

/// A log that could not open stays closed: the presenter learns it after this refresh,
/// so the next one does not try again.
fn close_after_refresh(state: &Rc<RefCell<Presenter>>, id: FindSessionId) {
    let state = state.clone();
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        if let Ok(mut p) = state.try_borrow_mut() {
            p.close_find_log(id);
        }
    });
}

/// Restyle the open log of a search that did not change since its last refresh: the
/// log lists the same messages, but follows the main window's theme, density and
/// fonts as its Find window does.
pub(super) fn restyle(main: &MainWindow, log: &mut Option<LogRecord>) {
    if let Some(record) = log {
        apply_theme(main, record);
    }
}

fn update(
    main: &MainWindow,
    record: &mut LogRecord,
    id: FindSessionId,
    state: &Rc<RefCell<Presenter>>,
) {
    apply_theme(main, record);
    let p = state.borrow();
    let Some(s) = p.finds.sessions.get(&id) else {
        return;
    };
    record.window.set_running(s.running);
    record
        .window
        .set_summary(shown_text(&counts(s, &p.number_locale)));
    let messages = messages(s);
    let mut listed = record.listed.borrow_mut();
    if messages == listed.messages {
        return;
    }
    let appended = messages.starts_with(&listed.messages);
    if appended && listed.sort.is_none() {
        let start = listed.messages.len();
        for message in &messages[start..] {
            record.rows.push(row(message));
        }
        listed.order.extend(start..messages.len());
        listed.messages = messages;
        return;
    }
    // The chosen message stays chosen: new messages arrive at their places in a sorted
    // log; messages that replaced the old ones keep an equal one chosen.
    let chosen = listed
        .chosen(record.window.get_current())
        .and_then(|chosen| {
            if appended {
                Some(chosen)
            } else {
                let message = &listed.messages[chosen];
                messages.iter().position(|shown| shown == message)
            }
        });
    listed.messages = messages;
    listed.show(&record.window, &record.rows, chosen);
}

/// Give the log the main window's theme, density and fonts when they changed.
fn apply_theme(main: &MainWindow, record: &mut LogRecord) {
    let theme = main.global::<Theme>();
    let current = (
        theme.get_scheme(),
        theme.get_density(),
        theme.get_font_family(),
        theme.get_desktop_font_size(),
        theme.get_touch_font_size(),
    );
    if record.theme.as_ref() != Some(&current) {
        record.window.invoke_apply_preferences(
            current.0,
            current.1,
            current.2.clone(),
            current.3,
            current.4,
        );
        record.theme = Some(current);
    }
}

fn create(
    main: &MainWindow,
    find: &FindWindow,
    id: FindSessionId,
    sessions: &RefCell<DialogSessions>,
    state: &Rc<RefCell<Presenter>>,
    send: &Rc<dyn Fn(Command) -> bool>,
) -> Result<LogRecord, slint::PlatformError> {
    let session = sessions
        .borrow_mut()
        .allocate()
        .map_err(slint::PlatformError::from)?;
    // Owned by the main window like its Find window, but opened from the Find window,
    // which has the keyboard then: the log takes it.
    let (window, host) = DialogHost::create_tool_from(
        session,
        DialogOwner::new(main),
        DialogOwner::new(find),
        FindLogWindow::new,
    )?;
    let host = Rc::new(host);
    crate::tooltip::install_find_log(&window)?;
    crate::preview_fit::install_icons(&window);
    let rows = Rc::new(VecModel::default());
    window.set_rows(rows.clone().into());
    let listed: Rc<RefCell<Listed>> = Rc::default();
    {
        let host = host.clone();
        let listed = listed.clone();
        let rows = rows.clone();
        let weak = window.as_weak();
        // A heading sorts by its column, a second click turns the direction.
        window.on_sort(move |column| {
            let (Some(window), Ok(column)) = (weak.upgrade(), usize::try_from(column)) else {
                return;
            };
            if !host.is_current(session) {
                return;
            }
            let mut listed = listed.borrow_mut();
            let chosen = listed.chosen(window.get_current());
            listed.sort = Some(ColumnSort::clicked(listed.sort, column.min(2)));
            let (column, descending) = ColumnSort::shown(listed.sort);
            window.set_sort_column(column);
            window.set_descending(descending);
            listed.show(&window, &rows, chosen);
        });
    }
    {
        let state = state.clone();
        let send = send.clone();
        let host = host.clone();
        let listed = listed.clone();
        let main = main.as_weak();
        window.on_focus_row(move |row| {
            if !host.is_current(session) {
                return;
            }
            let path = {
                let listed = listed.borrow();
                listed
                    .chosen(row)
                    .map(|index| listed.messages[index].path.clone())
            };
            let Some(path) = path.filter(|path| !path.as_os_str().is_empty()) else {
                return;
            };
            focus(&state, &send, &main, id, &path);
        });
    }
    {
        let state = state.clone();
        let send = send.clone();
        let host = host.clone();
        window.on_copy_all(move || {
            if !host.is_current(session) {
                return;
            }
            let mut p = state.borrow_mut();
            let Some(s) = p.finds.sessions.get(&id) else {
                return;
            };
            let text = format!(
                "Find Log\n{}\n\n{}",
                counts(s, &p.number_locale),
                text(&messages(s))
            );
            p.copy_viewer_text(text, send.as_ref());
        });
    }
    {
        let state = state.clone();
        let host = host.clone();
        let weak = window.as_weak();
        let find = find.as_weak();
        let main = main.as_weak();
        window.on_close_session(move || {
            let Some(window) = weak.upgrade() else { return };
            if !host.is_current(session) {
                return;
            }
            host.close(window.window());
            // Back to the Find window this log belongs to.
            if let Some(find) = find.upgrade() {
                crate::dialog_native::activate(find.window());
            }
            state.borrow_mut().close_find_log(id);
            if let Some(main) = main.upgrade() {
                crate::refresh(&main, &state.borrow());
            }
        });
    }
    let weak = window.as_weak();
    window.window().on_close_requested(move || {
        if let Some(window) = weak.upgrade() {
            window.invoke_close_session();
        }
        slint::CloseRequestResponse::KeepWindowShown
    });
    Ok(LogRecord {
        window,
        host,
        rows,
        listed,
        theme: None,
    })
}

fn focus(
    state: &Rc<RefCell<Presenter>>,
    send: &Rc<dyn Fn(Command) -> bool>,
    main: &slint::Weak<MainWindow>,
    id: FindSessionId,
    path: &Path,
) {
    state.borrow_mut().reveal_find_path(id, path, send.as_ref());
    // The refresh brings the main window forward (`reveal_focus`); the panel shows
    // the path once its folder is listed.
    if let Some(main) = main.upgrade() {
        crate::refresh(&main, &state.borrow());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    #[test]
    fn failures_read_as_what_failed_and_keep_their_full_details() {
        let error = FsError::from_io(
            "find directory",
            Path::new("C:\\Windows\\CSC"),
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Access is denied. (os error 5)",
            ),
        );
        let message = failure(&error);
        assert_eq!(message.kind, 0);
        assert_eq!(
            message.text,
            "Error reading directory: Access is denied. (os error 5)"
        );
        assert_eq!(message.path, Path::new("C:\\Windows\\CSC"));
        assert!(message.details.contains("Operation: find directory"));
        assert!(message.details.contains("C:\\Windows\\CSC"));
        assert_eq!(operation_text("archive list"), "Error during archive list");
        let copied = text(&[message]);
        assert!(copied.starts_with("Error: Error reading directory: Access is denied."));
        assert!(copied.contains("Operation: find directory"));
    }

    #[test]
    fn the_log_lists_failures_unlisted_errors_limits_and_the_window_error_and_counts_them() {
        let mut p = Presenter::new(std::env::temp_dir(), std::env::temp_dir());
        let id = p.create_find(PaneId::Left).unwrap();
        let s = p.finds.sessions.get_mut(&id).unwrap();
        assert!(messages(s).is_empty());
        assert_eq!(count(s), 0);
        let denied = |path: &str| {
            FsError::from_io(
                "find child",
                Path::new(path),
                io::Error::new(io::ErrorKind::PermissionDenied, "Access is denied."),
            )
        };
        // While the search runs: the failures reported so far.
        s.issues = vec![denied("C:\\a"), denied("C:\\b")];
        s.progress.errors = 2;
        assert_eq!(count(s), 2);
        assert_eq!(messages(s)[1].path, Path::new("C:\\b"));
        // Finished: its diagnostics, the errors beyond them, its limits and an error.
        s.summary = Some(FindSummary {
            completion: FindCompletion::Incomplete,
            progress: s.progress.clone(),
            reached_budgets: vec![FindBudget::Depth],
            diagnostics: vec![denied("C:\\a"), denied("C:\\b"), denied("C:\\c")],
        });
        s.progress.errors = 5;
        s.error = "Request queue is busy.".into();
        let shown = messages(s);
        assert_eq!(shown.len(), count(s));
        let texts: Vec<_> = shown.iter().map(|m| (m.kind, m.text.as_str())).collect();
        assert_eq!(
            texts,
            [
                (0, "Error opening: Access is denied."),
                (0, "Error opening: Access is denied."),
                (0, "Error opening: Access is denied."),
                (1, "2 more errors not listed"),
                (1, "Limit reached: folder depth"),
                (0, "Request queue is busy."),
            ]
        );
    }

    #[test]
    fn plain_masks_are_named_with_their_asterisks_and_others_add_no_note() {
        use crate::find_windows::plain_mask_note;
        assert_eq!(plain_mask_note("dist"), "Pattern: *dist*");
        assert_eq!(
            plain_mask_note("dist;*.rs;report|backup"),
            "Asterisks added: searches *dist*, *report*; excludes *backup*"
        );
        assert_eq!(plain_mask_note("|tmp"), "Asterisks added: excludes *tmp*");
        for unchanged in ["*.rs", "a?c", "notes.txt", "", "a|b|c"] {
            assert_eq!(plain_mask_note(unchanged), "", "{unchanged:?}");
        }
    }
}
