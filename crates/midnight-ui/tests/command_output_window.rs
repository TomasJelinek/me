//! The output window of a Run directly command: opened by its session, its lines as they
//! arrive (standard error marked), Stop, Copy all, Clear, Find, Close (stopping a program
//! that still runs), "Close when finished successfully", and its layout at 8, 12 and
//! 32 px fonts in both densities, a light and a dark theme.
#[path = "support/window_polish.rs"]
mod polish;
use crate::support::modeless;
use i_slint_core::{accessibility::AccessibleStringProperty, items::AccessibleRole};
use midnight_core::*;
use midnight_ui::{CommandOutputRow, CommandOutputWindow, MainWindow, Presenter};
use modeless::{Windows, accessible_item, click, draw};
use slint::{
    ComponentHandle, ModelRc, VecModel,
    platform::{Key, WindowAdapter, WindowEvent, software_renderer::MinimalSoftwareWindow},
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::Arc,
    time::{Duration, SystemTime},
};

type Natives = Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>;

struct App {
    natives: Natives,
    /// The requests whose windows opened, in the order of `natives` after the main one.
    opened: RefCell<Vec<u64>>,
    main: MainWindow,
    state: Rc<RefCell<Presenter>>,
    commands: Rc<RefCell<Vec<Command>>>,
}

fn command(close_on_success: bool) -> UserCommand {
    UserCommand {
        id: UserCommandId::new("git-clean").unwrap(),
        name: "git clean".into(),
        enabled: true,
        toolbar_label: None,
        icon: None,
        working_directory: "${active.path}".into(),
        launch: UserCommandLaunch::Single,
        invocation: UserCommandInvocation::Program {
            executable: std::env::current_exe().unwrap(),
            arguments: vec!["clean".into(), "-fxd".into()],
        },
        output: UserCommandOutput {
            mode: UserCommandOutputMode::Window,
            close_on_success,
        },
    }
}

fn app(close_on_success: bool) -> App {
    let natives = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(Windows(natives.clone()))).unwrap();
    let main = MainWindow::new().unwrap();
    let root = std::env::temp_dir();
    let state = Rc::new(RefCell::new(Presenter::new(root.clone(), root)));
    state
        .borrow_mut()
        .apply(Event::PreferencesLoaded(Ok(Box::new(
            AcceptedPreferences {
                preferences: UserPreferences {
                    user_commands: Arc::new(vec![command(close_on_success)]),
                    ..Default::default()
                },
                comparators: FileComparatorSnapshot::default(),
            },
        ))));
    let commands = Rc::new(RefCell::new(Vec::new()));
    midnight_ui::install(
        &main,
        state.clone(),
        Rc::new({
            let commands = commands.clone();
            move |command| {
                commands.borrow_mut().push(command);
                true
            }
        }),
    );
    main.show().unwrap();
    midnight_ui::refresh(&main, &state.borrow());
    App {
        natives,
        opened: RefCell::default(),
        main,
        state,
        commands,
    }
}

impl App {
    fn notify(&self, session: &Arc<UserCommandOutputSession>, opened: bool) {
        let before = self.natives.borrow().len();
        self.state
            .borrow_mut()
            .apply(Event::UserCommandOutput(Box::new(UserCommandOutputEvent {
                session: session.clone(),
                opened,
            })));
        midnight_ui::refresh(&self.main, &self.state.borrow());
        slint::platform::update_timers_and_animations();
        if self.natives.borrow().len() > before {
            self.opened.borrow_mut().push(session.request.0);
        }
    }
    fn output(&self) -> Rc<MinimalSoftwareWindow> {
        self.natives.borrow().last().unwrap().clone()
    }
    /// Whether the output window of request `id` is shown: the presenter keeps its
    /// session exactly while it is.
    fn is_open(&self, id: u64) -> bool {
        let opened = self.opened.borrow();
        let Some(index) = opened.iter().position(|request| *request == id) else {
            return false;
        };
        self.natives.borrow()[index + 1].window().is_visible()
    }
}

fn session(request: u64) -> Arc<UserCommandOutputSession> {
    let session = UserCommandOutputSession::new(
        UserCommandRequestId(request),
        UserCommandId::new("git-clean").unwrap(),
        "git clean".into(),
        1,
    );
    session.begin_run(OutputRun {
        index: 0,
        command_line: r#""C:\Program Files\Git\bin\git.exe" clean -fxd"#.into(),
        directory: r"C:\work\文档".into(),
        started: SystemTime::now(),
        process_id: 42,
        exit: None,
        duration: None,
        stopped: false,
    });
    session
}

fn item_exists(native: &MinimalSoftwareWindow, role: AccessibleRole, label: &str) -> bool {
    accessible_item(native, role, label).is_some()
}

#[test]
fn an_output_window_shows_the_lines_as_they_arrive_and_stop_ends_the_run() {
    let app = app(false);
    let running = session(5);
    app.notify(&running, true);
    assert_eq!(app.natives.borrow().len(), 2, "the output window opened");
    let native = app.output();
    running.append(
        OutputStream::Stdout,
        vec!["Removing build/".into(), "Removing target/".into()],
        Some("Counting objects:  50%".into()),
    );
    running.append(
        OutputStream::Stderr,
        vec!["warning: could not remove locked".into()],
        None,
    );
    app.notify(&running, false);
    draw(&native, 900, 600, "output-running");
    for label in [
        "Removing build/",
        "Removing target/",
        "Counting objects:  50%",
        "Error: warning: could not remove locked",
    ] {
        assert!(
            item_exists(&native, AccessibleRole::ListItem, label),
            "{label}"
        );
    }
    assert!(item_exists(
        &native,
        AccessibleRole::Text,
        "Status: Running…"
    ));
    // Escape never stops a running program.
    native.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    native.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Escape.into(),
    });
    assert!(!running.stop_requested());
    assert!(app.is_open(5));
    click(&native, "Stop");
    assert!(running.stop_requested());
    assert!(
        app.commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::CancelUserCommand(UserCommandRequestId(5))))
    );
    running.end_run(0, Some(ProgramExit::Code(1)), Duration::from_millis(2500));
    running.finish(true, None);
    app.notify(&running, false);
    draw(&native, 900, 600, "output-stopped");
    assert!(item_exists(
        &native,
        AccessibleRole::Text,
        "Status: Stopped · Exit code 1 · 2.5 s"
    ));
    // Copy all goes to the clipboard worker; Clear empties the list.
    let before = app.commands.borrow().len();
    click(&native, "Copy all");
    assert!(
        app.commands.borrow().len() > before,
        "the text went to the clipboard"
    );
    click(&native, "Clear");
    draw(&native, 900, 600, "output-cleared");
    assert!(!item_exists(
        &native,
        AccessibleRole::ListItem,
        "Removing build/"
    ));
    // A finished window closes with Escape.
    native.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    assert!(!app.is_open(5));
}

#[test]
fn closing_a_running_window_stops_its_program() {
    let app = app(false);
    let running = session(7);
    app.notify(&running, true);
    let native = app.output();
    draw(&native, 900, 600, "output-before-close");
    click(&native, "Close");
    assert!(running.stop_requested());
    assert!(!app.is_open(7));
    // Its late news opens nothing.
    running.finish(true, None);
    let count = app.natives.borrow().len();
    app.notify(&running, false);
    assert_eq!(app.natives.borrow().len(), count);
}

#[test]
fn find_moves_between_matching_lines() {
    let app = app(false);
    let shown = session(3);
    shown.append(
        OutputStream::Stdout,
        (0..40)
            .map(|index| {
                if index % 10 == 3 {
                    format!("Removing item {index}")
                } else {
                    format!("keeping item {index}")
                }
            })
            .collect(),
        None,
    );
    app.notify(&shown, true);
    let native = app.output();
    let window = native.window();
    draw(&native, 900, 600, "output-find");
    window.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    window.dispatch_event(WindowEvent::KeyPressed { text: "f".into() });
    window.dispatch_event(WindowEvent::KeyReleased { text: "f".into() });
    window.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    draw(&native, 900, 600, "output-find-open");
    for character in "removing".chars() {
        window.dispatch_event(WindowEvent::KeyPressed {
            text: character.to_string().into(),
        });
        window.dispatch_event(WindowEvent::KeyReleased {
            text: character.to_string().into(),
        });
    }
    window.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Return.into(),
    });
    window.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Return.into(),
    });
    draw(&native, 900, 600, "output-find-first");
    assert_eq!(find_result(&native), "Line 5 of 41");
    click(&native, "Next match");
    assert_eq!(find_result(&native), "Line 15 of 41");
    click(&native, "Previous match");
    click(&native, "Previous match");
    assert_eq!(
        find_result(&native),
        "Line 35 of 41",
        "Previous wraps around"
    );
    // The shared Find bar: one row from the field to its ×.
    let row: Vec<_> = [
        "Find in output",
        "Case sensitive",
        "Find whole words",
        "Previous match",
        "Next match",
        "Close Find",
    ]
    .into_iter()
    .map(|label| {
        let item = accessible_item(&native, AccessibleRole::Button, label)
            .or_else(|| accessible_item(&native, AccessibleRole::Checkbox, label))
            .or_else(|| accessible_item(&native, AccessibleRole::TextInput, label))
            .unwrap_or_else(|| panic!("{label}"));
        polish::bounds(&item)
    })
    .collect();
    for pair in row.windows(2) {
        assert!(
            (pair[0].1 + pair[0].3 / 2.0 - pair[1].1 - pair[1].3 / 2.0).abs() < 2.0
                && pair[1].0 >= pair[0].0 + pair[0].2 - 0.5,
            "the Find bar keeps one row: {row:?}"
        );
    }
    // Aa: "removing" is not "Removing". Off again, Find starts at the top; Whole words
    // keeps the line found.
    click_check(&native, "Case sensitive");
    assert_eq!(find_result(&native), "Not found");
    click_check(&native, "Case sensitive");
    assert_eq!(find_result(&native), "Line 5 of 41");
    click_check(&native, "Find whole words");
    assert_eq!(find_result(&native), "Line 5 of 41");
    draw(&native, 900, 600, "output-find-options");
    // Escape closes Find and forgets the line found; a running program keeps its window.
    window.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    window.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Escape.into(),
    });
    assert!(accessible_item(&native, AccessibleRole::Text, "Find result").is_none());
    assert!(app.is_open(3));
}

/// What the Find bar says about the line found.
fn find_result(native: &MinimalSoftwareWindow) -> String {
    accessible_item(native, AccessibleRole::Text, "Find result")
        .and_then(|item| item.accessible_string_property(AccessibleStringProperty::Value))
        .map(|value| value.to_string())
        .unwrap_or_default()
}

fn click_check(native: &MinimalSoftwareWindow, label: &str) {
    let check = accessible_item(native, AccessibleRole::Checkbox, label)
        .unwrap_or_else(|| panic!("{label}"));
    modeless::click_item(native, &check, label);
}

#[test]
fn close_when_finished_successfully_closes_after_a_zero_exit_only() {
    let app = app(true);
    let failing = session(1);
    app.notify(&failing, true);
    failing.end_run(0, Some(ProgramExit::Code(2)), Duration::from_millis(300));
    failing.finish(false, None);
    app.notify(&failing, false);
    assert!(app.is_open(1), "a failure stays open");
    let passing = session(2);
    app.notify(&passing, true);
    let native = app.output();
    draw(&native, 900, 600, "output-close-on-success");
    assert!(item_exists(
        &native,
        AccessibleRole::Checkbox,
        "Close when finished successfully"
    ));
    passing.end_run(0, Some(ProgramExit::Code(0)), Duration::from_millis(300));
    passing.finish(false, None);
    app.notify(&passing, false);
    slint::platform::update_timers_and_animations();
    assert!(!app.is_open(2), "closed by itself");
    // Unticking it in the window is remembered with the command.
    let window = app.natives.borrow()[1].clone();
    draw(&window, 900, 600, "output-close-on-success-failed");
    let check = accessible_item(
        &window,
        AccessibleRole::Checkbox,
        "Close when finished successfully",
    )
    .expect("the check box");
    modeless::click_item(&window, &check, "Close when finished successfully");
    assert!(app.commands.borrow().iter().any(|command| matches!(
        command,
        Command::SavePreferences { preferences, .. }
            if !preferences.user_commands[0].output.close_on_success
    )));
}

/// A successful exit cannot abandon a picker or cancel Copy all. Each answer
/// below arrives on the UI thread after the automatic close timer has run.
#[test]
fn automatic_close_waits_for_a_pending_copy_or_save() {
    let app = app(true);
    for (id, label) in [(1, "Copy all"), (2, "Save as…")] {
        let running = session(id);
        running.append(OutputStream::Stdout, vec!["result".into()], None);
        app.notify(&running, true);
        let native = app.output();
        modeless::layout(&native, 900, 600);
        click(&native, label);
        let command = app.commands.borrow_mut().pop().unwrap();
        running.end_run(0, Some(ProgramExit::Code(0)), Duration::from_millis(300));
        running.finish(false, None);
        app.notify(&running, false);
        assert!(app.is_open(id), "still waiting for {label}");
        let answer = match command {
            Command::CopyGeneratedText {
                request,
                content,
                cancel,
            } => {
                assert!(!cancel.is_cancelled());
                content.prepare(&cancel).unwrap();
                Event::DesktopActionFinished {
                    request,
                    result: Ok(DesktopActionResult::ClipboardCopied),
                }
            }
            Command::PickPath { request, .. } => Event::PathPicked {
                request,
                result: Ok(None),
            },
            other => panic!("unexpected {label} request {other:?}"),
        };
        app.state.borrow_mut().apply(answer);
        midnight_ui::refresh(&app.main, &app.state.borrow());
        slint::platform::update_timers_and_animations();
        assert!(!app.is_open(id), "{label} finished");
    }
}

#[test]
fn failed_copy_all_keeps_the_output_open_until_a_successful_retry() {
    let app = app(true);
    let run = session(1);
    run.append(OutputStream::Stdout, vec!["result".into()], None);
    app.notify(&run, true);
    let native = app.output();
    modeless::layout(&native, 900, 600);
    for retry in [false, true] {
        click(&native, "Copy all");
        let Some(Command::CopyGeneratedText {
            request,
            content,
            cancel,
        }) = app.commands.borrow_mut().pop()
        else {
            panic!("Copy all must submit the output");
        };
        content.prepare(&cancel).unwrap();
        let result = if retry {
            Ok(DesktopActionResult::ClipboardCopied)
        } else {
            run.end_run(0, Some(ProgramExit::Code(0)), Duration::ZERO);
            run.finish(false, None);
            app.notify(&run, false);
            Err(FsError::from_io(
                "copy",
                std::path::Path::new(""),
                std::io::Error::other("clipboard busy"),
            ))
        };
        app.state
            .borrow_mut()
            .apply(Event::DesktopActionFinished { request, result });
        midnight_ui::refresh(&app.main, &app.state.borrow());
        slint::platform::update_timers_and_animations();
        assert_eq!(app.is_open(1), !retry);
    }
}

#[test]
fn the_save_question_fits_with_find_open_and_returns_the_keyboard_after_an_answer() {
    let natives = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(Windows(natives.clone()))).unwrap();
    let window = CommandOutputWindow::new().unwrap();
    window.invoke_apply_preferences(1, 1, "".into(), 32, 32);
    window.set_rows(sample_rows());
    window.set_saving(true);
    let answers = Rc::new(RefCell::new(Vec::new()));
    window.on_confirm_save({
        let weak = window.as_weak();
        let answers = answers.clone();
        move |replace| {
            answers.borrow_mut().push(replace);
            weak.unwrap().set_save_prompt("".into());
        }
    });
    let closed = Rc::new(std::cell::Cell::new(false));
    window.on_close_session({
        let closed = closed.clone();
        move || closed.set(true)
    });
    window.show().unwrap();
    window.invoke_begin();
    let native = natives.borrow()[0].clone();
    modeless::layout(&native, 900, 600);
    click(&native, "Find");
    let prompt = "output 文档.txt already exists. Replace it?";
    for label in ["Cancel", "Replace"] {
        window.set_save_prompt(prompt.into());
        draw(&native, 320, 200, "output-replace-question");
        let question = accessible_item(&native, AccessibleRole::Text, prompt).unwrap();
        let (left, top, right, bottom) = modeless::shown_edges(&native, &question);
        assert!(right - left >= 80.0 && bottom - top >= 32.0);
        for button in ["Replace", "Cancel", "Close", "Close Find"] {
            let item = accessible_item(&native, AccessibleRole::Button, button).unwrap();
            assert_eq!(
                modeless::shown_edges(&native, &item),
                modeless::edges(&item)
            );
        }
        click(&native, label);
        modeless::layout(&native, 320, 200);
    }
    assert_eq!(&*answers.borrow(), &[false, true]);
    for expected in [false, true] {
        native.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Escape.into(),
        });
        native.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Escape.into(),
        });
        assert_eq!(
            closed.get(),
            expected,
            "Escape closes Find, then the window"
        );
    }
    window.hide().unwrap();
}

fn sample_rows() -> ModelRc<CommandOutputRow> {
    let mut rows = vec![CommandOutputRow {
        text: r#"▶ "C:\Program Files\Git\bin\git.exe" clean -fxd"#.into(),
        kind: 2,
        partial: false,
    }];
    for index in 0..30 {
        rows.push(CommandOutputRow {
            text: format!("Removing target/debug/build/文档-{index:02}/output").into(),
            kind: 0,
            partial: false,
        });
    }
    rows.push(CommandOutputRow {
        text: format!(
            "warning: {}",
            "a very long line that scrolls sideways ".repeat(6)
        )
        .into(),
        kind: 1,
        partial: false,
    });
    rows.push(CommandOutputRow {
        text: "Exit code 1 · 2.4 s".into(),
        kind: 2,
        partial: false,
    });
    ModelRc::new(VecModel::from(rows))
}

#[test]
fn the_output_window_fits_small_and_large_fonts_in_both_densities_and_themes() {
    let natives = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(Windows(natives.clone()))).unwrap();
    let window = CommandOutputWindow::new().unwrap();
    window.set_heading("git clean".into());
    if cfg!(windows) {
        window.set_mono_family("Consolas".into());
    }
    window.set_rows(sample_rows());
    // As the window counts them: the longest line in characters, CJK twice.
    window.set_columns(9 + 39 * 6);
    window.set_command_line(r#""C:\Program Files\Git\bin\git.exe" clean -fxd"#.into());
    window.set_directory(r"C:\work\文档".into());
    window.set_started("2026-11-23 15:04:05".into());
    window.set_status("Failed · Exit code 1 · 2.4 s".into());
    window.set_failed(true);
    window.set_close_on_success_available(true);
    window.set_note("Copied 33 lines.".into());
    window.show().unwrap();
    window.invoke_begin();
    let native = natives.borrow()[0].clone();
    let key = |text: slint::SharedString| {
        native
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        native
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    };
    // Light (2) and dark (1) themes; 8, 12 and 32 px; desktop (0) and touch (1).
    for (theme, density, font) in [(2, 0, 8), (2, 0, 12), (1, 1, 12), (1, 0, 32), (2, 1, 32)] {
        window.invoke_apply_preferences(theme, density, "".into(), font, font);
        for running in [false, true] {
            window.set_running(running);
            window.set_failed(!running);
            // The running window is drawn with its Find bar open (Ctrl+F), with a line found.
            if running {
                native.window().dispatch_event(WindowEvent::KeyPressed {
                    text: Key::Control.into(),
                });
                key("f".into());
                native.window().dispatch_event(WindowEvent::KeyReleased {
                    text: Key::Control.into(),
                });
                window.set_match_note("Line 12 of 33".into());
            }
            for (width, height) in [(320, 200), (760, 520), (1340, 820)] {
                let name = format!(
                    "output-t{theme}-d{density}-f{font}-{}",
                    if running { "running-find" } else { "failed" }
                );
                draw(&native, width, height, &name);
                let findings = polish::layout_findings(native.window());
                assert!(
                    findings.is_empty(),
                    "{name} at {width}x{height}: {findings:#?}"
                );
                // The actions, and the open Find bar, stay reachable at every size. With a
                // 32 px font in the smallest window, Previous and Next give the field their
                // room (Return, Shift+Return, F3 and Shift+F3 remain).
                let tight = font == 32 && width == 320;
                let steps = ["Previous match", "Next match"];
                if running {
                    for label in steps {
                        assert_eq!(
                            accessible_item(&native, AccessibleRole::Button, label).is_some(),
                            !tight,
                            "{label} in {name} at {width}x{height}"
                        );
                    }
                }
                let find_bar = [
                    "Find in output",
                    "Case sensitive",
                    "Find whole words",
                    "Close Find",
                ];
                let shown = ["Stop", "Copy all", "Clear", "Find", "Close"]
                    .iter()
                    .chain(if running { &find_bar[..] } else { &[] })
                    .chain(if running && !tight { &steps[..] } else { &[] });
                for &label in shown {
                    let button = accessible_item(&native, AccessibleRole::Button, label)
                        .or_else(|| accessible_item(&native, AccessibleRole::Checkbox, label))
                        .or_else(|| accessible_item(&native, AccessibleRole::TextInput, label))
                        .unwrap_or_else(|| panic!("{label} in {name}"));
                    let (x, y, w, h) = polish::bounds(&button);
                    assert!(
                        x >= 0.0
                            && y >= 0.0
                            && x + w <= width as f32 + 0.5
                            && y + h <= height as f32 + 0.5,
                        "{label} outside the {width}x{height} window in {name}: {:?}",
                        (x, y, w, h)
                    );
                }
            }
            if running {
                key(Key::Escape.into());
                window.set_match_note("".into());
            }
        }
    }
    window.hide().unwrap();
}

/// Whether output line `text` is drawn whole in the list.
fn line_shown(native: &MinimalSoftwareWindow, text: &str) -> bool {
    accessible_item(native, AccessibleRole::ListItem, text).is_some_and(|item| {
        let (_, top, _, bottom) = modeless::shown_edges(native, &item);
        let (_, full_top, _, full_bottom) = modeless::edges(&item);
        bottom - top >= full_bottom - full_top - 0.5
    })
}

/// Whether output line `text` ends exactly at the list's bottom edge.
fn line_at_bottom(native: &MinimalSoftwareWindow, text: &str) -> bool {
    let list = accessible_item(native, AccessibleRole::List, "Output").unwrap();
    accessible_item(native, AccessibleRole::ListItem, text)
        .is_some_and(|item| (modeless::edges(&item).3 - modeless::edges(&list).3).abs() < 0.5)
}

fn lines(range: std::ops::Range<usize>) -> Vec<String> {
    range.map(|index| format!("line {index}")).collect()
}

#[test]
fn the_list_follows_new_lines_until_a_line_is_selected_or_it_is_scrolled_up() {
    let app = app(false);
    let shown = session(5);
    shown.append(OutputStream::Stdout, lines(0..200), None);
    app.notify(&shown, true);
    let native = app.output();
    let (width, height) = (950, 650);
    // Laid out, then the window's change handlers run, then drawn as they left it.
    let settle = |name: &str| {
        draw(&native, width, height, name);
        slint::platform::update_timers_and_animations();
        draw(&native, width, height, name);
    };
    let update = |range: std::ops::Range<usize>, name: &str| {
        shown.append(OutputStream::Stdout, lines(range), None);
        app.notify(&shown, false);
        settle(name);
    };
    settle("output-follow");
    assert!(line_shown(&native, "line 199"), "follows the newest line");
    assert!(
        line_at_bottom(&native, "line 199"),
        "line 199 ends at the list's edge"
    );
    assert!(!line_shown(&native, "line 0"));

    // A selected line holds the view where it is.
    let held = accessible_item(&native, AccessibleRole::ListItem, "line 190").unwrap();
    modeless::click_item(&native, &held, "line 190");
    update(200..260, "output-follow-selected");
    assert!(
        line_shown(&native, "line 190"),
        "the selected line stays in view"
    );
    assert!(!line_shown(&native, "line 259"));
    let held = accessible_item(&native, AccessibleRole::ListItem, "line 190").unwrap();
    assert_eq!(
        held.accessible_string_property(AccessibleStringProperty::ItemSelected)
            .as_deref(),
        Some("true"),
        "the clicked line is selected"
    );

    // End returns to the newest line and follows again.
    native.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::End.into(),
    });
    native.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::End.into(),
    });
    settle("output-follow-end-key");
    assert!(line_shown(&native, "line 259"), "End shows the newest line");
    update(260..280, "output-follow-end");
    assert!(line_shown(&native, "line 279"), "End follows again");
    assert!(
        line_at_bottom(&native, "line 279"),
        "line 279 ends at the list's edge"
    );

    // Scrolling up holds the view; scrolling back to the end follows again.
    let list = accessible_item(&native, AccessibleRole::List, "Output").unwrap();
    let (left, top, right, bottom) = modeless::edges(&list);
    let middle = slint::LogicalPosition::new((left + right) / 2.0, (top + bottom) / 2.0);
    let wheel = |delta_y: f32| {
        native
            .window()
            .dispatch_event(WindowEvent::PointerScrolled {
                position: middle,
                delta_x: 0.0,
                delta_y,
            });
    };
    wheel(400.0);
    update(280..300, "output-follow-scrolled-up");
    assert!(!line_shown(&native, "line 299"), "scrolled up: held");
    wheel(-100_000.0);
    update(300..320, "output-follow-scrolled-back");
    assert!(line_shown(&native, "line 319"), "back at the end: follows");
    assert!(
        line_at_bottom(&native, "line 319"),
        "line 319 ends at the list's edge"
    );

    // Clear while held: nothing is left to hold, so new lines are followed.
    wheel(400.0);
    click(&native, "Clear");
    app.notify(&shown, false);
    update(320..400, "output-follow-cleared");
    assert!(line_shown(&native, "line 399"), "after Clear: follows");
    assert!(
        line_at_bottom(&native, "line 399"),
        "line 399 ends at the list's edge"
    );
}
