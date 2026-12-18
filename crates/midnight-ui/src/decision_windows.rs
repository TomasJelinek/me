//! Exact-token modeless prompts. Escape and X defer like Decide later; only Cancel job cancels.
use crate::tool_window_failure::Failures;
use crate::{
    DecisionWindow, MainWindow, Presenter,
    dialog_host::{CloseDisposition, DialogHost, DialogOwner, DialogSession, DialogSessions},
    dialog_presentation::{self, DialogThemeTarget},
    job_row_cache,
    jobs_windows::{JobWindows, ThemeRevision, theme},
};
use midnight_core::{Command, OperationId};
use slint::{ComponentHandle, PlatformError, SharedString};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Clone, PartialEq, Eq)]
struct Key {
    metadata: bool,
    token: String,
}
impl Key {
    fn index(&self) -> usize {
        usize::from(self.metadata)
    }
    /// The job that asks this question, from its token (`copy:`, `copy-error:`,
    /// `rename:`, `delete-error:` or `metadata:`, then the job number).
    fn job(&self) -> Option<job_row_cache::Key> {
        let (kind, rest) = self.token.split_once(':')?;
        let id = OperationId(rest.split(':').next()?.parse().ok()?);
        match kind {
            "copy" | "copy-error" => Some(job_row_cache::Key::Copy(id)),
            "rename" | "delete-error" | "metadata" => Some(job_row_cache::Key::Mutation(id)),
            _ => None,
        }
    }
    fn current(&self, p: &Presenter) -> bool {
        if p.operations.closing {
            return false;
        }
        if self.metadata {
            p.operations
                .metadata_conflicts
                .iter()
                .any(|c| self.token == format!("metadata:{}:{}", c.id.0, c.token))
        } else {
            if let Some((id, version)) = p.active_rename_decision() {
                return self.token == format!("rename:{}:{}", id.0, version);
            }
            if let Some((id, version)) = p.active_delete_decision() {
                return self.token == format!("delete-error:{}:{}", id.0, version);
            }
            if self.token.starts_with("copy:") {
                return p.current_file_conflict(&self.token).is_some();
            }
            let active = p.active_copy_decision();
            p.copies.failures.iter().any(|c| {
                active == Some((c.id, c.version))
                    && self.token == format!("copy-error:{}:{}", c.id.0, c.version)
            })
        }
    }
}
struct Record {
    key: Key,
    /// The window this question is a dialog of (see [`owner_for`]).
    owner: DialogOwner,
    session: DialogSession,
    window: DecisionWindow,
    host: DialogHost,
    theme: RefCell<ThemeRevision>,
}
impl Record {
    fn refresh_previews(&self, presenter: &Presenter) {
        let Some(conflict) = presenter.overwrite_conflict(&self.key.token) else {
            return;
        };
        let edge = self.window.get_picture_edge();
        let source_icon = presenter.conflict_icon(&conflict.source, edge);
        let target_icon = presenter.conflict_icon(&conflict.target, edge);
        let source = presenter.conflict_preview(&self.key.token, true);
        let target = presenter.conflict_preview(&self.key.token, false);
        let mut details = self.window.get_source_details();
        if details.preview != source || details.icon != source_icon {
            details.icon = source_icon;
            details.preview = source;
            self.window.set_source_details(details);
        }
        let mut details = self.window.get_target_details();
        if details.preview != target || details.icon != target_icon {
            details.icon = target_icon;
            details.preview = target;
            self.window.set_target_details(details);
        }
    }
}
#[derive(Default)]
struct Windows {
    sessions: DialogSessions,
    records: [Option<Rc<Record>>; 2],
    wanted: [Option<Key>; 2],
    failed: [Option<Key>; 2],
    closing: bool,
}
struct Context {
    main: slint::Weak<MainWindow>,
    state: std::rc::Weak<RefCell<Presenter>>,
    send: Rc<dyn Fn(Command) -> bool>,
    owner: DialogOwner,
    jobs: JobWindows,
    windows: RefCell<Windows>,
    closing: Rc<Cell<bool>>,
    failures: Failures<u8>,
}
impl DialogThemeTarget for DecisionWindow {
    fn apply_theme(
        &self,
        scheme: i32,
        density: i32,
        family: SharedString,
        desktop: i32,
        touch: i32,
    ) {
        self.invoke_apply_preferences(scheme, density, family, desktop, touch);
    }
}
fn context(
    main: &MainWindow,
    state: &Rc<RefCell<Presenter>>,
    send: Rc<dyn Fn(Command) -> bool>,
    jobs: JobWindows,
) -> Rc<Context> {
    let closing = Rc::new(Cell::new(false));
    // This reporter only shows a bounded owned notice. Job/decision authority
    // remains pending; reporting must not submit a cancellation or retry.
    let failures = Failures::new(
        main,
        state,
        &send,
        &closing,
        "Operation decision",
        |_, _: u8, _| true,
    );
    Rc::new(Context {
        main: main.as_weak(),
        state: Rc::downgrade(state),
        closing,
        failures,
        send,
        owner: DialogOwner::new(main),
        jobs,
        windows: RefCell::new(Windows::default()),
    })
}
/// The window a question is a dialog of, which keeps it in front of that window: the
/// progress window of the job that asks it, so it never opens behind that window, or
/// the main window while the job has none (or it is minimized, which would hide the
/// question with it).
fn owner_for(ctx: &Context, key: &Key) -> DialogOwner {
    key.job()
        .and_then(|job| ctx.jobs.owner(job))
        .filter(|owner| !owner.is_minimized())
        .unwrap_or_else(|| ctx.owner.clone())
}
/// Whether an open question is still a dialog of the right window. One over the main
/// window moves onto a progress window that opened for its job; one over a progress
/// window moves off it before it closes. Minimizing a progress window takes its
/// question along, as with any owned window, and moves nothing.
fn placed(ctx: &Context, record: &Record) -> bool {
    match record.key.job().and_then(|job| ctx.jobs.owner(job)) {
        Some(progress) => {
            record.owner.same(&progress)
                || (record.owner.same(&ctx.owner) && progress.is_minimized())
        }
        None => record.owner.same(&ctx.owner),
    }
}
pub(crate) fn install(
    main: &MainWindow,
    state: Rc<RefCell<Presenter>>,
    send: Rc<dyn Fn(Command) -> bool>,
    jobs: JobWindows,
) {
    let ctx = context(main, &state, send, jobs);
    let context = ctx.clone();
    main.on_visible_conflict_edge(move || {
        context.windows.borrow().records[0]
            .as_ref()
            .filter(|record| {
                !record.window.get_failure_mode() && record.window.window().is_visible()
            })
            .map_or(0, |record| record.window.get_picture_edge())
    });
    let context = ctx.clone();
    main.on_visible_copy_conflict(move || {
        context.windows.borrow().records[0]
            .as_ref()
            .filter(|record| {
                record.key.token.starts_with("copy:") && record.window.window().is_visible()
            })
            .map(|record| record.key.token.as_str().into())
            .unwrap_or_default()
    });
    let context = ctx.clone();
    main.on_open_decision_window(move |metadata, explicit| {
        let (Some(main), Some(state)) = (context.main.upgrade(), context.state.upgrade()) else {
            return;
        };
        let key = Key {
            metadata,
            token: if metadata {
                main.get_metadata_conflict_token()
            } else {
                main.get_copy_token()
            }
            .to_string(),
        };
        if key.token.is_empty() {
            return;
        }
        let index = key.index();
        {
            let mut windows = context.windows.borrow_mut();
            if windows.closing {
                return;
            }
            if explicit {
                windows.failed[index] = None;
            }
            windows.wanted[index] = Some(key);
        }
        // A request may be projected while its caller still mutates Presenter.
        // Keep it pending until the existing end-of-refresh hook can realize it.
        let Ok(p) = state.try_borrow() else {
            return;
        };
        synchronize(&context, &main, &p);
        if explicit && let Some(record) = context.windows.borrow().records[index].as_ref() {
            record.host.activate(record.window.window());
        }
    });
    let context = ctx.clone();
    main.on_refresh_decision_windows(move || {
        let (Some(main), Some(state)) = (context.main.upgrade(), context.state.upgrade()) else {
            return;
        };
        // A progress window can ask while an event is applied; the refresh after it
        // realizes the questions then.
        let Ok(p) = state.try_borrow() else {
            return;
        };
        synchronize(&context, &main, &p);
    });
    let context = ctx.clone();
    main.on_close_decision_window(move |metadata| {
        let index = usize::from(metadata);
        let record = {
            let mut windows = context.windows.borrow_mut();
            windows.wanted[index] = None;
            windows.records[index].take()
        };
        close(record, false);
    });
    main.on_close_decision_windows(move || {
        ctx.closing.set(true);
        let records = {
            let mut windows = ctx.windows.borrow_mut();
            windows.closing = true;
            windows.wanted = Default::default();
            std::mem::take(&mut windows.records)
        };
        for record in records {
            close(record, false);
        }
    });
}
fn synchronize(ctx: &Rc<Context>, main: &MainWindow, p: &Presenter) {
    for index in 0..2 {
        let stale = {
            let mut windows = ctx.windows.borrow_mut();
            if windows.closing
                || windows.records[index].as_ref().is_some_and(|record| {
                    !record.key.current(p)
                        || !placed(ctx, record)
                        || windows.wanted[index]
                            .as_ref()
                            .is_some_and(|wanted| wanted != &record.key && wanted.current(p))
                })
            {
                windows.records[index].take()
            } else {
                None
            }
        };
        close(stale, false);
        if let Some(record) = ctx.windows.borrow().records[index].clone() {
            record.refresh_previews(p);
            // A modeless conflict can stay open while Options changes the recovery choice.
            if !record.key.metadata
                && main.get_copy_can_replace()
                && record.key.token == main.get_copy_token().as_str()
            {
                record.window.set_body(main.get_copy_body());
            }
            let revision = theme(p);
            if *record.theme.borrow() != revision {
                dialog_presentation::apply(&record.window, p);
                *record.theme.borrow_mut() = revision;
            }
            continue;
        }
        let key = {
            let windows = ctx.windows.borrow();
            if windows.closing {
                continue;
            }
            windows.wanted[index]
                .clone()
                .filter(|key| key.current(p) && windows.failed[index].as_ref() != Some(key))
        };
        let Some(key) = key else {
            continue;
        };
        // A progress window that is not realized yet calls back once it is.
        let owner = owner_for(ctx, &key);
        if !owner.is_ready() {
            continue;
        }
        match open(ctx, main, p, key.clone(), owner) {
            Ok(record) => {
                record.refresh_previews(p);
                ctx.windows.borrow_mut().records[index] = Some(Rc::new(record));
            }
            Err(error) => {
                ctx.windows.borrow_mut().failed[index] = Some(key);
                // Keep the backend prompt pending; Jobs Resolve is an explicit safe retry.
                ctx.failures.record(
                    index as u8,
                    format!(
                        "Unable to open decision: {error}. Open Jobs and choose Resolve to retry."
                    ),
                );
            }
        }
    }
}
fn open(
    ctx: &Rc<Context>,
    main: &MainWindow,
    p: &Presenter,
    key: Key,
    owner: DialogOwner,
) -> Result<Record, PlatformError> {
    let session = ctx.windows.borrow_mut().sessions.allocate()?;
    let (window, host) = DialogHost::create_question(session, owner.clone(), DecisionWindow::new)?;
    crate::tooltip::install_decision(&window)?;
    // The alternate name stays raw in the editor. Its tooltip is display text.
    window.on_shown_name(|name| crate::shown_text(&name));
    crate::preview_fit::install_icons(&window);
    let weak = main.as_weak();
    window.on_picture_scale_changed(move || {
        if let Some(main) = weak.upgrade() {
            main.invoke_presentation_changed();
        }
    });
    dialog_presentation::apply(&window, p);
    window.set_token(key.token.as_str().into());
    if key.metadata {
        window.set_title_text("Name conflict".into());
        window.set_body(main.get_metadata_conflict_body());
        window.set_native_icon(main.get_action_icons().properties);
    } else {
        window.set_title_text(
            if main.get_copy_is_failure() {
                "Operation error"
            } else {
                "Name conflict"
            }
            .into(),
        );
        window.set_body(main.get_copy_body());
        window.set_initial_name(main.get_copy_name());
        let moving = !main.get_copy_is_failure() && main.get_copy_conflict_move();
        window.set_moving(moving);
        let icons = main.get_action_icons();
        window.set_native_icon(if moving { icons.move_item } else { icons.copy });
        window.set_allow_alternate_name(
            !main.get_copy_is_failure() && !key.token.starts_with("rename:"),
        );
        window.set_can_replace(main.get_copy_can_replace());
        window.set_can_merge(main.get_copy_can_merge());
        window.set_can_compare(p.comparable_conflict(&key.token).is_some());
        window.set_failure_mode(main.get_copy_is_failure());
        window.set_can_retry(main.get_copy_can_retry());
        window.set_can_skip(main.get_copy_can_skip());
        window.set_source_details(main.get_copy_source_details());
        window.set_target_details(main.get_copy_target_details());
        if key.token.starts_with("copy-error:") {
            window.set_failure_title(main.get_copy_failure_title());
        }
        // A Copy/Move warning: the item was copied; Continue keeps it as it is.
        if p.copy_failure_is_warning(&key.token) {
            window.set_failure_title("Item copied with a warning".into());
            window.set_skip_text("Continue".into());
            window.set_skip_hint(
                "Keep the copy without these times or attributes and continue this job.".into(),
            );
            window.set_skip_all_text("Skip all warnings of this kind".into());
            window.set_skip_all_hint(
                "Continue without asking when later items' times or attributes cannot be \
                 preserved in this job. The job details still name each one."
                    .into(),
            );
        }
        // A question about data the copy would leave behind: continue without it.
        if let Some(intent) = p.copy_failure_loses_data(&key.token) {
            let verb = match intent {
                Some(midnight_core::TransferIntent::Move) => "Move",
                _ => "Copy",
            };
            window.set_failure_title(format!("{verb} would lose data").into());
            window.set_can_accept(true);
            window.set_accept_text(format!("{verb} without them").into());
            window.set_accept_all_text("All without them".into());
            window.set_skip_hint(
                "Leave this file where it is, uncopied, and continue this job.".into(),
            );
            window.set_skip_all_text("Skip all such files".into());
            window.set_skip_all_hint(
                "Leave this and every later file with such data uncopied in this job, without asking."
                    .into(),
            );
        }
        // A Delete failure: its own heading, and Skip all covers every later failure.
        if key.token.starts_with("delete-error:") {
            window.set_native_icon(main.get_action_icons().delete);
            window.set_failure_title("Delete needs attention".into());
            window.set_skip_all_text("Skip all errors".into());
            window.set_skip_all_hint(
                "Skip this and every later failure of this Delete without asking. Folders that \
                 keep skipped items are not deleted."
                    .into(),
            );
        }
    }
    let weak = Rc::downgrade(ctx);
    window.on_compare(move || {
        let Some(ctx) = weak.upgrade() else { return };
        let (Some(record), Some(main)) = (current_record(&ctx, session), ctx.main.upgrade()) else {
            return;
        };
        if record.window.get_can_compare() {
            // Opening a comparator neither answers nor defers the job.
            let error = main.invoke_compare_conflict(record.key.token.as_str().into());
            record.window.set_warning(crate::shown_text(&error));
        }
    });
    let weak = Rc::downgrade(ctx);
    window.on_decide(move |choice, name| {
        if let Some(ctx) = weak.upgrade() {
            respond(&ctx, session, Some((choice, name)));
        }
    });
    let weak = Rc::downgrade(ctx);
    window.on_later(move || {
        if let Some(ctx) = weak.upgrade() {
            respond(&ctx, session, None);
        }
    });
    let weak = Rc::downgrade(ctx);
    window.on_request_dismiss(move || {
        // Escape and the window's X close only this prompt, like Decide later.
        if let Some(ctx) = weak.upgrade() {
            respond(&ctx, session, None);
        }
    });
    let weak = window.as_weak();
    window.window().on_close_requested(move || {
        if let Some(window) = weak.upgrade() {
            window.invoke_request_dismiss();
        }
        slint::CloseRequestResponse::KeepWindowShown
    });
    host.show(window.window())?;
    Ok(Record {
        key,
        owner,
        session,
        window,
        host,
        theme: RefCell::new(theme(p)),
    })
}
fn current_record(ctx: &Context, session: DialogSession) -> Option<Rc<Record>> {
    let windows = ctx.windows.borrow();
    if windows.closing {
        return None;
    }
    windows
        .records
        .iter()
        .flatten()
        .find(|record| record.session == session && record.host.is_current(session))
        .cloned()
}

fn respond(ctx: &Rc<Context>, session: DialogSession, action: Option<(i32, SharedString)>) {
    let record = current_record(ctx, session);
    let (Some(record), Some(main), Some(state)) = (record, ctx.main.upgrade(), ctx.state.upgrade())
    else {
        return;
    };
    let Ok(mut p) = state.try_borrow_mut() else {
        record
            .window
            .set_warning("The view is updating. Try again.".into());
        return;
    };
    if !record.key.current(&p) {
        return;
    }
    let generation = p.desktop.notice_generation;
    if let Some((choice, name)) = &action {
        if record.key.metadata {
            p.decide_metadata_conflict(&record.key.token, *choice, ctx.send.as_ref());
        } else {
            p.decide_copy(
                &record.key.token,
                *choice,
                name.to_string(),
                ctx.send.as_ref(),
            );
        }
    } else if !record.key.metadata {
        p.defer_copy_decision(&record.key.token);
    }
    let completed = action.is_none() || !record.key.current(&p);
    if completed {
        let mut windows = ctx.windows.borrow_mut();
        windows.wanted[record.key.index()] = None;
        windows.records[record.key.index()] = None;
    } else {
        let warning = if p.desktop.notice_generation != generation {
            p.desktop.notice.take().map(|(_, body)| body)
        } else {
            None
        }
        .unwrap_or_else(|| {
            "Request queue is busy. The decision is still waiting; try again.".into()
        });
        record.window.set_warning(warning.into());
    }
    drop(p);
    if completed {
        close(Some(record), true);
    }
    crate::refresh(&main, &state.borrow());
}
fn close(record: Option<Rc<Record>>, explicit: bool) {
    if let Some(record) = record {
        if explicit {
            record
                .host
                .request_close(record.window.window(), || CloseDisposition::Hide);
        } else {
            record.host.close(record.window.window());
        }
    }
}

#[cfg(test)]
#[path = "decision_owner_tests.rs"]
mod owner_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use midnight_core::{
        CopyChoice, CopyErrorStage, CopyEvent, CopyFailure, DragDropEvent, DropToken, Event,
        FsError, PaneId, TransferIntent, UserPreferences,
    };
    use std::{io, path::Path, sync::Arc};

    /// Escape and X no longer cancel, so a superseded window's Cancel job is the
    /// action whose authority must be refused.
    #[test]
    fn a_superseded_decision_window_session_cannot_cancel_the_newer_revision() {
        let harness = crate::test_harness::Harness::new(UserPreferences::default());
        let state = harness.presenter.clone();
        let sent = Rc::new(RefCell::new(Vec::new()));
        let captured = sent.clone();
        let send: Rc<dyn Fn(Command) -> bool> = Rc::new(move |command| {
            captured.borrow_mut().push(command);
            true
        });
        let apply = |event| state.borrow_mut().apply_with_sender(event, send.as_ref());
        apply(Event::DragDrop(DragDropEvent::DropAccepted {
            confirm_move: false,
            drag: None,
            token: DropToken(1),
            pane: PaneId::Right,
            item_count: 1,
            intent: TransferIntent::Copy,
            verification: None,
            destination: Arc::new(std::env::temp_dir().join("decision destination 文档")),
        }));
        let id = state
            .borrow()
            .copies
            .progress
            .last()
            .expect("accepted job")
            .id;
        let failure = |version| {
            Event::Copy(CopyEvent::Failure(Arc::new(CopyFailure {
                id,
                version,
                error: FsError::from_io(
                    "write",
                    Path::new("destination/file.txt"),
                    io::Error::from(io::ErrorKind::PermissionDenied),
                ),
                source: Some("source/file.txt".into()),
                destination: "destination/file.txt".into(),
                stage: CopyErrorStage::Writing,
                can_retry: true,
                can_skip: true,
            })))
        };
        let ctx = context(&harness.window, &state, send.clone(), JobWindows::none());
        let open = |version: u64| {
            ctx.windows.borrow_mut().wanted[0] = Some(Key {
                metadata: false,
                token: format!("copy-error:{}:{version}", id.0),
            });
            synchronize(&ctx, &harness.window, &state.borrow());
            ctx.windows.borrow().records[0]
                .as_ref()
                .expect("an open decision window")
                .session
        };
        apply(failure(4));
        let retired = open(4);
        apply(failure(5));
        let current = open(5);
        assert_ne!(retired, current, "a new revision owns a new window");
        sent.borrow_mut().clear();
        respond(&ctx, retired, Some((3, SharedString::default())));
        assert!(
            sent.borrow().is_empty(),
            "the retired window's Cancel job has no authority"
        );
        assert!(ctx.windows.borrow().records[0].is_some());
        respond(&ctx, current, Some((0, SharedString::default())));
        assert!(matches!(
            sent.borrow().as_slice(),
            [Command::DecideCopy(decision)]
                if decision.id == id && decision.version == 5
                    && matches!(decision.choice, CopyChoice::Skip)
        ));
    }
}
