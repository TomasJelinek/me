//! The question a Copy or Move asks is a dialog of the job's progress window, so it
//! opens in front of that window, and it is shown active, so it takes the keyboard;
//! Escape defers the question and Enter takes the focused Replace. The keyboard goes back
//! to the progress window. Resolve in the progress window asks again the same way.
//!
//! The harness's software windows have no platform that stacks or activates them. The
//! scenario reads what the application asks of the platform (which window a dialog
//! belongs to, which window it asks to activate:
//! `midnight_ui::acceptance_seams::{shown_over, activation_requested}`) and plays the
//! platform's part by moving the active state as a granted request does. That the
//! platforms keep an owned (Windows) or transient (X11) window in front and give it the
//! keyboard is checked on the desktop by `midnight-ui`'s native test
//! `native_question_comes_to_the_front_of_its_progress_window` (docs/developer/
//! dialog-ergonomics.md, "Job questions").
use crate::{
    Context,
    app::{self, App, Config},
    files_support::{self as support, Choice, TransferSpec, io_error},
    input, panel,
    tools_support::{self as tools, Tool},
};
use midnight_core::{CopyOperationState, FileCompareSource, PaneId};
use midnight_ui::acceptance_seams::{self as seams, activation_requested, shown_over};
use slint::platform::{Key, WindowAdapter, WindowEvent};
use std::{cell::RefCell, fs, path::Path, rc::Rc};

const SIZE: (u32, u32) = (760, 560);

fn write(path: &Path, text: &str) -> Result<(), String> {
    fs::write(path, text).map_err(|error| io_error(path, error))
}

/// The platform grants an activation: `window` becomes the active window, the others
/// stop being active.
fn activate(app: &mut App, window: &slint::Window, others: &[&Tool]) {
    seams::focus(&app.window, false);
    for other in others {
        if !std::ptr::eq(other.window(), window) {
            other
                .window()
                .dispatch_event(WindowEvent::WindowActiveChanged(false));
        }
    }
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    app.settle();
}

/// The question in front of the progress window with the keyboard: a dialog of the
/// progress window (not of the main window), shown active, with a focused control.
fn check_question(
    failures: &mut Vec<String>,
    app: &App,
    question: &Tool,
    progress: &Tool,
    what: &str,
) {
    if !shown_over(question.window(), progress.window()) {
        failures.push(format!(
            "{what}: the question is not a dialog of the job's progress window, so that \
             window can cover it (over the main window: {})",
            shown_over(question.window(), app.slint())
        ));
    }
    if !activation_requested(question.window()) {
        failures.push(format!(
            "{what}: the question is not shown active, so it does not take the keyboard"
        ));
    }
    if tools::focused_rect(question.window()).is_none() {
        failures.push(format!("{what}: no control of the question has the focus"));
    }
}

/// Answer the open question with `key` and wait until it closes; the keyboard must go
/// back to the progress window.
fn answer_by_key(
    failures: &mut Vec<String>,
    app: &mut App,
    question: &Tool,
    progress: &Tool,
    key: Key,
    what: &str,
) {
    activate(app, question.window(), &[progress]);
    input::key(question.window(), key);
    // Closing the question requests activation synchronously. The next settle
    // can finish the transfer and retire its progress window and activation record.
    if !activation_requested(progress.window()) {
        failures.push(format!(
            "{what}: after {key:?} the keyboard does not go back to the progress window"
        ));
    }
    let answered = question.clone();
    app.until(
        &format!("{what}: {key:?} to answer the question"),
        move |_| !answered.window().is_visible(),
    );
}

/// Resolve in the progress window (where the user now works) brings the question back.
fn resolve(app: &mut App, progress: &Tool, question: &Tool, what: &str) -> Result<Tool, String> {
    activate(app, progress.window(), &[question]);
    tools::click_last(progress.window(), "Resolve")
        .map_err(|error| format!("{what}: the waiting job offers no Resolve: {error}"))?;
    Ok(support::wait_decision(
        app,
        &format!("{what}: Resolve to bring the question back"),
    ))
}

pub fn question_focus(context: &mut Context) -> Result<(), String> {
    let source = support::scratch(context, "source")?;
    let target = support::scratch(context, "target")?;
    for name in ["copied.txt", "moved.txt"] {
        write(&source.join(name), "new")?;
        write(&target.join(name), "old")?;
    }
    let mut app = App::start(Config::new(&source, &target));
    // This transfer fixture has no viewer plugins. Capture what the file
    // comparator would open while the real transfer is waiting.
    let comparison = Rc::new(RefCell::new(None));
    let captured = comparison.clone();
    let presenter = app.presenter.clone();
    app.window.on_compare_conflict(move |token| {
        captured.replace(Some(presenter.borrow().conflict_compare_launch(&token)));
        Default::default()
    });
    let mut failures = Vec::new();
    for (name, spec, title) in [
        ("copied.txt", TransferSpec::copy(), "Copy"),
        ("moved.txt", TransferSpec::moving(), "Move"),
    ] {
        panel::select_row(&mut app, PaneId::Left, name)?;
        let start = support::start_transfer(&mut app, context, spec)?;
        let question = support::wait_decision(&mut app, &format!("{title}: the name conflict"));
        let progress = tools::tool_titled(&app, title)
            .ok_or_else(|| format!("{title}: no progress window shows the job"))?;
        app::layout_tool(&progress, SIZE.0, SIZE.1);
        app.settle();
        check_question(&mut failures, &app, &question, &progress, title);
        if failures.is_empty() {
            app.screenshot_window(
                context,
                &question,
                &format!("{}-question", title.to_lowercase()),
                "The question in front of its progress window",
            );
        }

        tools::click_last(question.window(), "Compare files")?;
        app.settle();
        let launch = comparison.take().ok_or("Compare files did not launch")??;
        if !matches!(&launch.sources[..],
            [FileCompareSource::Focused(a), FileCompareSource::Focused(b)]
                if *a == source.join(name) && *b == target.join(name))
            || !question.window().is_visible()
        {
            return Err(format!(
                "{title}: comparing should leave both files pending: {:?}",
                launch.sources
            ));
        }

        // Escape defers the question without answering it.
        let what = format!("{title}, Escape");
        answer_by_key(
            &mut failures,
            &mut app,
            &question,
            &progress,
            Key::Escape,
            &what,
        );
        app.until(&format!("{what}: the job to wait"), move |app| {
            support::job(app, start).is_some_and(|job| {
                job.state == CopyOperationState::WaitingForDecision || job.state.is_terminal()
            })
        });
        let state = support::job(&app, start).map(|job| job.state);
        if state != Some(CopyOperationState::WaitingForDecision) {
            failures.push(format!(
                "{what}: the job is {state:?}, not waiting for a decision"
            ));
        }

        // Resolve asks again, in front with the keyboard.
        let what = format!("{title}, Decide later");
        let again = resolve(&mut app, &progress, &question, &what)?;
        check_question(&mut failures, &app, &again, &progress, &what);
        activate(&mut app, again.window(), &[&progress]);
        support::answer(&mut app, &again, &Choice::DecideLater)?;

        // Enter replaces this file. By default neither Copy nor Move keeps a recovery copy.
        let what = format!("{title}, Enter");
        let last = resolve(&mut app, &progress, &again, &what)?;
        check_question(&mut failures, &app, &last, &progress, &what);
        answer_by_key(
            &mut failures,
            &mut app,
            &last,
            &progress,
            Key::Return,
            &what,
        );
        let done = support::wait_job(&mut app, start);
        let source_names = support::names_on_disk(&source);
        let target_names = support::names_on_disk(&target);
        let expected_source = if name == "copied.txt" {
            &["copied.txt", "moved.txt"][..]
        } else {
            &["copied.txt"][..]
        };
        if done.state != CopyOperationState::Completed
            || done.recovery_count != 0
            || !done.recovery_paths.is_empty()
            || source_names != expected_source
            || target_names != ["copied.txt", "moved.txt"]
            || fs::read_to_string(target.join(name)).ok().as_deref() != Some("new")
        {
            failures.push(format!(
                "{what} ended {:?} with {} recovery entries {:?}, source {source_names:?}, destination {target_names:?}, replacement {:?}",
                done.state,
                done.recovery_count,
                done.recovery_paths,
                fs::read_to_string(target.join(name)).ok()
            ));
        }
        // A finished job's window closes with its Close button.
        if progress.window().is_visible() {
            tools::click_last(progress.window(), "Close")
                .map_err(|error| format!("{title}: the job's window: {error}"))?;
            app.settle();
        }
        seams::focus(&app.window, true);
        support::dismiss_all(&mut app);
    }
    context.note(format!(
        "questions checked: Copy and Move name conflicts, each asked three times (first, \
         after Escape and after Decide later) with the progress window open; {} finding(s)",
        failures.len()
    ));
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}
