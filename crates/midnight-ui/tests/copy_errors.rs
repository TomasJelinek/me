//! Real callbacks exercise error decisions and automatic/manual Jobs ownership.
#[path = "support/job_windows.rs"]
mod ui;

use crate::support::{clipboard_copy, owned_commands};
use i_slint_core::items::AccessibleRole;
use midnight_core::*;
use midnight_ui::{BeginOwned, Presenter, refresh};
use slint::{Model, platform::Key};
use std::{
    cell::{Cell, RefCell},
    io,
    path::Path,
    rc::Rc,
    sync::Arc,
};

struct Harness {
    ui: ui::TestUi,
    presenter: Rc<RefCell<Presenter>>,
    commands: Rc<RefCell<Vec<Command>>>,
    refuse_decision: Rc<Cell<bool>>,
    begin: BeginOwned,
}

impl Harness {
    fn new() -> Self {
        let ui = ui::TestUi::new();
        let path = std::env::temp_dir().join("copy errors 資料");
        let presenter = Rc::new(RefCell::new(Presenter::new(path.clone(), path)));
        let commands = Rc::new(RefCell::new(Vec::new()));
        let refuse_decision = Rc::new(Cell::new(false));
        let refused = refuse_decision.clone();
        let captured = commands.clone();
        let send: Rc<dyn Fn(Command) -> bool> = Rc::new(move |command| {
            if refused.get() && matches!(command, Command::DecideCopy(_)) {
                return false;
            }
            captured.borrow_mut().push(command);
            true
        });
        let begin = owned_commands::install(&ui.window, presenter.clone(), send);
        Self {
            ui,
            presenter,
            commands,
            refuse_decision,
            begin,
        }
    }

    fn apply(&mut self, event: Event) {
        owned_commands::run(&self.presenter, &self.begin, |presenter, send| {
            presenter.apply_with_sender(event, send);
        });
        refresh(&self.ui.window, &self.presenter.borrow());
        self.ui.draw();
    }

    fn start(&mut self, id: u64) {
        self.apply(clipboard_copy::read_event(
            &self.ui.window,
            &self.commands,
            std::env::temp_dir().join(format!("copy errors source {id}")),
        ));
    }

    fn progress(&mut self, id: u64, intent: TransferIntent, state: CopyOperationState) {
        let mut progress = CopyProgress::queued(OperationId(id), "destination".into(), 1, intent);
        progress.state = state;
        if state == CopyOperationState::Completed {
            progress.message = "Saved and verified".into();
        }
        self.apply(Event::Copy(CopyEvent::Progress(Arc::new(progress))));
    }

    fn failure(&mut self, id: u64, version: u64, retry: bool, skip: bool) {
        self.apply(Event::Copy(CopyEvent::Failure(Arc::new(CopyFailure {
            id: OperationId(id),
            version,
            error: FsError::from_io(
                "write copy",
                Path::new("destination/資料.txt"),
                io::Error::from(io::ErrorKind::PermissionDenied),
            ),
            source: Some("source/資料.txt".into()),
            destination: "destination/資料.txt".into(),
            stage: CopyErrorStage::Writing,
            can_retry: retry,
            can_skip: skip,
        }))));
    }
}

#[test]
fn copy_error_retry_preserves_refused_token_and_jobs_resolve_restores_deferred_error() {
    let mut h = Harness::new();
    h.start(1);
    h.failure(1, 7, true, true);
    h.ui.resize(700, 200);
    h.ui.snapshot("copy-error-normal");
    let mut previous: Option<(f32, f32)> = None;
    for label in [
        "Retry",
        "Skip",
        "Skip all errors of this kind",
        "Cancel job",
        "Decide later",
    ] {
        let button = h.ui.item(label, AccessibleRole::Button);
        let rect = button.geometry();
        let origin = button.map_to_native_window(rect.origin);
        let right = origin.x + rect.size.width;
        assert!(origin.x >= 0.0 && right <= 701.0, "{label} fits the footer");
        if let Some((end, top)) = previous {
            assert!(
                origin.x >= end && (origin.y - top).abs() <= 1.0,
                "{label} shares the row"
            );
        }
        previous = Some((right, origin.y));
    }
    h.ui.resize(320, 200);
    h.ui.snapshot("copy-error-compact");
    h.ui.resize(1340, 820);
    assert!(h.ui.window.get_copy_is_failure());
    assert!(!h.ui.window.get_copy_body().contains("Operation:"));
    h.ui.item("Writing the destination", AccessibleRole::Text);
    h.ui.item("source/資料.txt", AccessibleRole::Text);
    h.ui.item("destination/資料.txt", AccessibleRole::Text);
    h.ui.item("Error", AccessibleRole::Text);
    // The job's progress window stays visible beside its error decision.
    assert_eq!(h.ui.visible_count(), 2);
    h.ui.click_owner(5.0, 5.0);
    assert_eq!(
        h.ui.visible_count(),
        2,
        "outside click cannot hide an error"
    );
    h.ui.item("Error", AccessibleRole::Text);
    h.refuse_decision.set(true);
    h.ui.click("Retry");
    assert_eq!(h.ui.window.get_copy_token(), "copy-error:1:7");
    assert_eq!(
        h.ui.visible_count(),
        2,
        "a refused decision keeps the error open"
    );
    h.ui.item("Error", AccessibleRole::Text);
    h.ui.click("Decide later");
    assert_eq!(
        h.ui.visible_count(),
        1,
        "Jobs remains behind a deferred decision"
    );
    assert!(h.ui.window.get_operations().row_data(0).unwrap().attention);
    refresh(&h.ui.window, &h.presenter.borrow());
    assert!(
        h.ui.visible_count() == 1,
        "a refresh cannot reopen a deferred error"
    );
    h.ui.window.invoke_show_operations();
    h.ui.draw();
    h.ui.click("Resolve");
    assert_eq!(h.ui.window.get_copy_token(), "copy-error:1:7");
    h.refuse_decision.set(false);
    h.ui.click("Retry");
    assert!(h.commands.borrow().iter().any(|command| matches!(
        command,
        Command::DecideCopy(CopyDecision {
            id: OperationId(1),
            version: 7,
            choice: CopyChoice::Retry
        })
    )));
    h.progress(1, TransferIntent::Copy, CopyOperationState::Completed);
    assert!(
        h.ui.window.get_operations_visible(),
        "manually reopened Jobs stays open"
    );
}

#[test]
fn compact_error_keeps_retry_visible_and_clickable_below_scrolling_diagnostics() {
    let mut h = Harness::new();
    h.start(1);
    h.failure(1, 7, true, true);
    h.ui.resize(320, 200);
    let retry = h.ui.item("Retry", AccessibleRole::Button);
    let rect = retry.geometry();
    let origin = retry.map_to_native_window(rect.origin);
    assert!(origin.y >= 0.0 && origin.y + rect.size.height <= 200.0);
    assert!(origin.x >= 0.0 && origin.x + rect.size.width <= 320.0);
    h.ui.click("Retry");
    assert!(h.commands.borrow().iter().any(|command| matches!(
        command,
        Command::DecideCopy(CopyDecision {
            id: OperationId(1),
            version: 7,
            choice: CopyChoice::Retry
        })
    )));
}

#[test]
fn automatic_copy_and_move_jobs_close_after_success_and_keep_history() {
    let mut h = Harness::new();
    for (id, intent) in [(1, TransferIntent::Copy), (2, TransferIntent::Move)] {
        h.start(id);
        assert_eq!(h.ui.visible_count(), 1);
        assert!(!h.ui.window.get_operations_visible());
        h.progress(id, intent, CopyOperationState::Completed);
        assert!(h.ui.visible_count() == 0);
        assert!(!h.ui.window.get_operations_visible());
        assert_eq!(h.ui.window.get_operations().row_count(), id as usize);
        assert_eq!(
            h.ui.window.get_operations().row_data(0).unwrap().state,
            "Completed"
        );
    }
    h.ui.window.invoke_show_operations();
    h.ui.draw();
    assert!(h.ui.visible_count() > 0);
    assert_eq!(h.ui.window.get_operations().row_count(), 2);
}

#[test]
fn manual_jobs_and_non_successful_terminal_jobs_do_not_auto_close() {
    let mut h = Harness::new();
    h.ui.window.invoke_show_operations();
    h.start(1);
    h.progress(1, TransferIntent::Copy, CopyOperationState::Completed);
    assert!(h.ui.window.get_operations_visible());
    h.ui.key(Key::Escape);
    for (id, state) in [
        (2, CopyOperationState::Cancelled),
        (3, CopyOperationState::CompletedWithErrors),
        (4, CopyOperationState::Failed),
    ] {
        h.start(id);
        h.progress(id, TransferIntent::Copy, state);
        assert!(!h.ui.window.get_operations_visible());
        assert_eq!(h.ui.visible_count(), 1);
        h.ui.key(Key::Escape);
    }
}

#[test]
fn successful_auto_job_waits_for_other_active_jobs_and_does_not_hide_a_waiting_error() {
    let mut h = Harness::new();
    h.start(1);
    h.start(2);
    assert_eq!(h.ui.visible_count(), 2, "each automatic job has its window");
    // Job 2 waits for an error decision while job 1 is still running.
    h.failure(2, 1, false, false);
    h.ui.item("Cancel job", AccessibleRole::Button);
    let waiting = h.ui.visible_count();
    h.progress(1, TransferIntent::Copy, CopyOperationState::Completed);
    assert!(!h.ui.window.get_operations_visible());
    assert_eq!(
        h.ui.visible_count(),
        waiting - 1,
        "only the successful job's window closes"
    );
    h.ui.item("Cancel job", AccessibleRole::Button);
    // Invalid choices are refused by the presenter (copy_errors_tests); the
    // waiting decision dispatched nothing on its own.
    assert!(
        !h.commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::DecideCopy(_)))
    );
    h.progress(2, TransferIntent::Copy, CopyOperationState::Failed);
    assert!(!h.ui.window.get_operations_visible());
    assert_eq!(h.ui.visible_count(), 1);
}

#[test]
fn error_skip_all_dispatches_a_separate_policy_from_name_conflict_skip_all() {
    let mut h = Harness::new();
    h.start(1);
    for (version, label) in [
        (1, "Skip"),
        (2, "Skip all errors of this kind"),
        (3, "Cancel job"),
    ] {
        h.failure(1, version, false, true);
        h.ui.click(label);
        let commands = h.commands.borrow();
        let decision = commands
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::DecideCopy(decision) => Some(decision),
                _ => None,
            })
            .unwrap();
        assert_eq!(decision.version, version);
        assert_eq!(decision.id, OperationId(1));
        assert!(matches!(
            (&decision.choice, version),
            (CopyChoice::Skip, 1) | (CopyChoice::SkipAllErrors, 2) | (CopyChoice::Cancel, 3)
        ));
    }
}

#[test]
fn simultaneous_progress_windows_close_independently_and_keep_session_history() {
    let mut h = Harness::new();
    h.start(1);
    h.start(2);
    assert_eq!(h.ui.visible_count(), 2);
    assert!(
        !h.ui.window.get_operations_visible(),
        "progress is separate from Jobs"
    );
    h.progress(1, TransferIntent::Copy, CopyOperationState::Completed);
    assert_eq!(h.ui.visible_count(), 1, "only this job's progress closes");
    h.progress(2, TransferIntent::Copy, CopyOperationState::Completed);
    for id in 3..=24 {
        h.start(id);
        h.progress(id, TransferIntent::Copy, CopyOperationState::Completed);
    }
    assert_eq!(h.ui.visible_count(), 0);
    assert_eq!(h.ui.window.get_operations().row_count(), 24);
    assert!(
        h.ui.window
            .get_operations()
            .iter()
            .any(|row| row.identity == "copy-job:1")
    );
}
