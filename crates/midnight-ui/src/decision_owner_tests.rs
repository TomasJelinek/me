//! A job's question is a dialog of the job's progress window and takes the keyboard
//! while the application has it; answering it gives the keyboard back to that window.
//! The software windows here have no platform: the tests read what the application
//! asks of one (which window owns a dialog, which window it asks to activate) and play
//! the window manager's part by moving the active state as a platform would.
use crate::{
    dialog_host::{activation_requested, shown_over},
    test_harness::Harness,
};
use i_slint_core::window::WindowInner;
use midnight_core::{
    CopyErrorStage, CopyEvent, CopyFailure, Event, FileClipboard, FileClipboardIntent, FsError,
    OperationId, UserPreferences,
};
use slint::{
    ComponentHandle, Model,
    platform::{Key, WindowAdapter, WindowEvent, software_renderer::MinimalSoftwareWindow},
};
use std::{io, path::Path, rc::Rc, sync::Arc};

const QUESTION: &str = "Operation error";

fn start_copy(h: &Harness) {
    let path = std::env::temp_dir().join("question owner fixture");
    h.presenter.borrow_mut().start_copy(
        FileClipboard {
            paths: vec![path.join("source.txt")],
            intent: FileClipboardIntent::Copy,
        },
        path.join("destination"),
        &|_| true,
    );
}

fn failure(id: OperationId, version: u64) -> Event {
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
}

fn title(window: &MinimalSoftwareWindow) -> String {
    WindowInner::from_pub(window.window())
        .window_item()
        .map(|item| item.as_pin_ref().title().to_string())
        .unwrap_or_default()
}

/// The visible child windows titled `wanted`.
fn shown(h: &Harness, wanted: &str) -> Vec<Rc<MinimalSoftwareWindow>> {
    h.children
        .borrow()
        .iter()
        .filter(|window| window.window().is_visible() && title(window) == wanted)
        .cloned()
        .collect()
}

fn only(h: &Harness, wanted: &str) -> Rc<MinimalSoftwareWindow> {
    let windows = shown(h, wanted);
    assert_eq!(windows.len(), 1, "one {wanted:?} window");
    windows[0].clone()
}

/// The progress window of the only copy job.
fn progress(h: &Harness) -> Rc<MinimalSoftwareWindow> {
    let job = h
        .window
        .get_operations()
        .iter()
        .find(|row| row.identity.starts_with("copy-job:"))
        .expect("a copy job");
    only(h, job.title.as_str())
}

fn copy_id(h: &Harness) -> OperationId {
    h.presenter
        .borrow()
        .copies
        .progress
        .last()
        .expect("an accepted copy")
        .id
}

/// The platform activates `window` and deactivates `previous`, as Windows or a window
/// manager does when the application's request is granted.
fn activate(window: &slint::Window, previous: &slint::Window) {
    previous.dispatch_event(WindowEvent::WindowActiveChanged(false));
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
}

#[test]
fn a_question_opens_over_its_jobs_progress_window_and_takes_the_keyboard_from_it() {
    let mut h = Harness::new(UserPreferences::default());
    start_copy(&h);
    h.refresh();
    let progress = progress(&h);
    // The user works in the progress window: the main window has no keyboard.
    activate(progress.window(), h.window.window());
    let id = copy_id(&h);
    h.presenter
        .borrow_mut()
        .apply_with_sender(failure(id, 1), &|_| true);
    h.refresh();
    let question = only(&h, QUESTION);
    assert!(
        shown_over(question.window(), progress.window()),
        "the question is a dialog of its job's progress window, so it stays in front of it"
    );
    assert!(
        !shown_over(question.window(), h.window.window()),
        "the question is not a dialog of the main window"
    );
    assert!(
        activation_requested(question.window()),
        "the question is shown active while the application has the keyboard"
    );

    // Escape defers it; the keyboard goes back to the progress window.
    activate(question.window(), progress.window());
    question.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    question.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Escape.into(),
    });
    h.settle();
    assert!(
        shown(&h, QUESTION).is_empty(),
        "Escape answered the question"
    );
    assert!(
        activation_requested(progress.window()),
        "the progress window gets the keyboard back"
    );
}

#[test]
fn a_question_asked_before_its_progress_window_opens_moves_onto_it() {
    let mut h = Harness::new(UserPreferences::default());
    // One refresh shows both: the question is asked before the job's window opens.
    start_copy(&h);
    let id = copy_id(&h);
    h.presenter
        .borrow_mut()
        .apply_with_sender(failure(id, 1), &|_| true);
    h.refresh();
    let progress = progress(&h);
    let question = only(&h, QUESTION);
    assert!(
        shown_over(question.window(), progress.window()),
        "the question moved onto the progress window that opened after it"
    );
    assert!(
        activation_requested(question.window()),
        "the progress window opened after the question does not keep the keyboard"
    );
}

#[test]
fn a_question_takes_the_keyboard_from_the_main_window_over_the_progress_window() {
    let mut h = Harness::new(UserPreferences::default());
    start_copy(&h);
    h.refresh();
    let progress = progress(&h);
    // The user went back to the main window while the copy runs.
    let id = copy_id(&h);
    h.presenter
        .borrow_mut()
        .apply_with_sender(failure(id, 1), &|_| true);
    h.refresh();
    let question = only(&h, QUESTION);
    assert!(shown_over(question.window(), progress.window()));
    assert!(
        activation_requested(question.window()),
        "the question takes the keyboard wherever the user works in the application"
    );
}

#[test]
fn a_question_leaves_another_applications_keyboard_alone() {
    let mut h = Harness::new(UserPreferences::default());
    start_copy(&h);
    h.refresh();
    let progress = progress(&h);
    // Another application has the keyboard.
    h.window
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(false));
    let id = copy_id(&h);
    h.presenter
        .borrow_mut()
        .apply_with_sender(failure(id, 1), &|_| true);
    h.refresh();
    let question = only(&h, QUESTION);
    assert!(
        shown_over(question.window(), progress.window()),
        "still in front of its progress window"
    );
    assert!(
        !activation_requested(question.window()),
        "a question never takes another application's keyboard"
    );
}

#[test]
fn a_question_of_a_minimized_progress_window_opens_over_the_main_window() {
    let mut h = Harness::new(UserPreferences::default());
    start_copy(&h);
    h.refresh();
    let progress = progress(&h);
    progress.window().set_minimized(true);
    if !progress.window().is_minimized() {
        // This software window does not keep a minimized state; nothing to check.
        return;
    }
    let id = copy_id(&h);
    h.presenter
        .borrow_mut()
        .apply_with_sender(failure(id, 1), &|_| true);
    h.refresh();
    let question = only(&h, QUESTION);
    assert!(
        shown_over(question.window(), h.window.window()),
        "a dialog of a minimized window would be hidden with it"
    );
}
