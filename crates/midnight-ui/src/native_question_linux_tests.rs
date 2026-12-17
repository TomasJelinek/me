//! Opt-in native qualification of job questions on Linux, X11 or Wayland (whichever
//! Winit picks; unset `WAYLAND_DISPLAY` for X11): a copy's progress window has the
//! keyboard when its job asks; the question must be a dialog of that window (on X11 its
//! `WM_TRANSIENT_FOR`) and get the keyboard (Winit's focus, on X11 also
//! `_NET_ACTIVE_WINDOW`), also when the job asks before Winit realized its window;
//! Escape gives the keyboard back to the progress window. On Wayland public Winit has
//! neither a parent nor activation: the compositor decides, so there it only reports.
//! No backend or file mutation. Run alone with `--ignored --test-threads=1`.
#![allow(unsafe_code)]
use crate::dialog_host::{for_each_window, shown_over};
use i_slint_core::window::WindowInner;
use midnight_core::*;
use slint::{
    ComponentHandle,
    platform::{Key, WindowAdapter, WindowEvent},
    winit_030::{
        WinitWindowAccessor,
        winit::raw_window_handle::{
            HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
        },
    },
};
use std::{cell::RefCell, ffi::c_ulong, io, rc::Rc, sync::Arc, time::Duration};
use x11_dl::xlib;

const QUESTION: &str = "Operation error";

/// A live window of the application titled `title`, other than `except`, that Winit has
/// realized, by its adapter (which keeps the window alive).
fn window_titled(title: &str, except: Option<&slint::Window>) -> Option<Rc<dyn WindowAdapter>> {
    let mut found = None;
    for_each_window(|window| {
        let named = WindowInner::from_pub(window)
            .window_item()
            .is_some_and(|item| item.as_pin_ref().title() == title);
        if found.is_none()
            && named
            && window.is_visible()
            && window.has_winit_window()
            && except.is_none_or(|except| !std::ptr::eq(except, window))
        {
            found = Some(WindowInner::from_pub(window).window_adapter());
        }
    });
    found
}

fn focused(window: &slint::Window) -> bool {
    window
        .with_winit_window(|native| native.has_focus())
        .unwrap_or(false)
}

/// The X11 display and window of `window`, when Winit uses X11.
fn x11(window: &slint::Window) -> Option<(*mut xlib::Display, c_ulong)> {
    window
        .with_winit_window(|native| {
            match (
                native.display_handle().ok()?.as_raw(),
                native.window_handle().ok()?.as_raw(),
            ) {
                (RawDisplayHandle::Xlib(display), RawWindowHandle::Xlib(handle)) => {
                    Some((display.display?.as_ptr().cast(), handle.window))
                }
                _ => None,
            }
        })
        .flatten()
}

/// `WM_TRANSIENT_FOR` of `window` and the root's `_NET_ACTIVE_WINDOW` (X11 only).
fn x11_facts(xlib: &xlib::Xlib, window: &slint::Window) -> Option<(c_ulong, c_ulong)> {
    let (display, id) = x11(window)?;
    let mut parent = 0;
    let mut actual_type = 0;
    let mut format = 0;
    let mut count = 0;
    let mut remaining = 0;
    let mut bytes = std::ptr::null_mut();
    // SAFETY: Winit's live display and window on this UI thread; output pointers are
    // initialized locals; Xlib's property allocation is copied and freed here.
    unsafe {
        (xlib.XGetTransientForHint)(display, id, &mut parent);
        let atom = (xlib.XInternAtom)(display, c"_NET_ACTIVE_WINDOW".as_ptr(), xlib::True);
        let mut active = 0;
        if atom != 0
            && (xlib.XGetWindowProperty)(
                display,
                (xlib.XDefaultRootWindow)(display),
                atom,
                0,
                1,
                xlib::False,
                xlib::XA_WINDOW,
                &mut actual_type,
                &mut format,
                &mut count,
                &mut remaining,
                &mut bytes,
            ) == xlib::Success as i32
            && count == 1
            && !bytes.is_null()
        {
            active = *bytes.cast::<c_ulong>();
        }
        if !bytes.is_null() {
            (xlib.XFree)(bytes.cast());
        }
        Some((parent, active))
    }
}

fn failure(id: OperationId) -> Event {
    Event::Copy(CopyEvent::Failure(Arc::new(CopyFailure {
        id,
        version: 1,
        error: FsError::from_io(
            "write",
            std::path::Path::new("target.txt"),
            io::Error::from(io::ErrorKind::PermissionDenied),
        ),
        source: Some("source.txt".into()),
        destination: "target.txt".into(),
        stage: CopyErrorStage::Writing,
        can_retry: true,
        can_skip: true,
    })))
}

/// The question's facts, printed; on X11 the owner and the keyboard are required.
fn check(
    xlib: Option<&xlib::Xlib>,
    question: &slint::Window,
    progress: &slint::Window,
    what: &str,
) -> Result<bool, String> {
    let owned = shown_over(question, progress);
    let has_keyboard = focused(question);
    let facts = xlib.and_then(|xlib| {
        Some((
            x11_facts(xlib, question)?,
            x11(question)?.1,
            x11(progress)?.1,
        ))
    });
    println!(
        "{what}: dialog of its job's window {owned}; question has the keyboard {has_keyboard}; \
         progress has it {}; X11 (transient-for, active, question, progress) {facts:?}",
        focused(progress)
    );
    if !owned {
        return Err(format!(
            "{what}: the question is not a dialog of its job's window"
        ));
    }
    let Some(((parent, active), question_id, progress_id)) = facts else {
        return Ok(true); // Wayland: the compositor decides; reported above.
    };
    if parent != progress_id {
        return Err(format!(
            "{what}: WM_TRANSIENT_FOR is {parent:#x}, not the job's window {progress_id:#x}"
        ));
    }
    // The window manager grants the focus asynchronously; wait for it.
    Ok(has_keyboard && (active == 0 || active == question_id))
}

#[test]
#[ignore = "requires a Linux desktop (X11 or Wayland); run alone with --ignored --test-threads=1"]
fn native_question_takes_the_keyboard_over_its_progress_window_linux() {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(crate::configure_dialog_window_attributes)
        .select()
        .unwrap();
    let xlib_library = xlib::Xlib::open().ok();
    let main = crate::MainWindow::new().unwrap();
    main.window()
        .set_size(slint::LogicalSize::new(640.0, 480.0));
    let path = std::env::temp_dir().join("native-question-probe-no-io");
    let state = Rc::new(RefCell::new(crate::Presenter::new(
        path.clone(),
        path.clone(),
    )));
    let send: Rc<dyn Fn(Command) -> bool> = Rc::new(|_| true);
    crate::install(&main, state.clone(), send.clone());
    main.set_preferences_ready(true);
    let result = Rc::new(RefCell::new(Err(
        "Linux question probe timed out".to_owned()
    )));
    let outcome = result.clone();
    let weak = main.as_weak();
    let mut phase = 0;
    let mut ticks = 0;
    let mut waited = 0;
    let mut progress: Vec<Rc<dyn WindowAdapter>> = Vec::new();
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(100), move || {
        ticks += 1;
        let step = (|| -> Result<bool, String> {
            if ticks > 150 {
                return Err(format!("Linux question probe timed out at phase {phase}"));
            }
            let main = weak.upgrade().ok_or("Main adapter was lost")?;
            if !main.window().has_winit_window() {
                return Ok(false);
            }
            let xlib = xlib_library
                .as_ref()
                .filter(|_| x11(main.window()).is_some());
            let apply = |event| state.borrow_mut().apply_with_sender(event, send.as_ref());
            let start_copy = || {
                state.borrow_mut().start_copy(
                    FileClipboard {
                        paths: vec![path.join("source.txt")],
                        intent: FileClipboardIntent::Copy,
                    },
                    path.join("destination"),
                    send.as_ref(),
                );
            };
            let last_copy = || state.borrow().copies.progress.last().map(|job| job.id);
            match phase {
                0 => {
                    if !focused(main.window()) {
                        main.window().with_winit_window(|native| native.focus_window());
                        return Ok(false);
                    }
                    start_copy();
                    crate::refresh(&main, &state.borrow());
                    phase = 1;
                }
                // The job's window opens and gets the keyboard.
                1 => {
                    let Some(window) = window_titled("Copy", None) else {
                        return Ok(false);
                    };
                    if !focused(window.window()) {
                        window.window().with_winit_window(|native| native.focus_window());
                        waited += 1;
                        if waited < 20 {
                            return Ok(false);
                        }
                        println!("the window manager did not give the job's window the keyboard");
                    }
                    progress.push(window);
                    apply(failure(last_copy().ok_or("No accepted copy")?));
                    crate::refresh(&main, &state.borrow());
                    waited = 0;
                    phase = 2;
                }
                2 => {
                    let Some(question) = window_titled(QUESTION, None) else {
                        return Ok(false);
                    };
                    let question = question.window();
                    if !check(xlib, question, progress[0].window(), "asked over its window")? {
                        waited += 1;
                        if waited < 20 {
                            return Ok(false);
                        }
                        if xlib.is_some() {
                            return Err("asked over its window: the question did not get the keyboard".into());
                        }
                    }
                    question.dispatch_event(WindowEvent::KeyPressed { text: Key::Escape.into() });
                    question.dispatch_event(WindowEvent::KeyReleased { text: Key::Escape.into() });
                    waited = 0;
                    phase = 3;
                }
                3 => {
                    if window_titled(QUESTION, None).is_some() {
                        return Ok(false);
                    }
                    if !focused(progress[0].window()) {
                        waited += 1;
                        if waited < 20 {
                            return Ok(false);
                        }
                        if xlib.is_some() {
                            return Err("after Escape the job's window did not get the keyboard back".into());
                        }
                    }
                    println!("after Escape the job's window has the keyboard {}", focused(progress[0].window()));
                    // A second job asks at once, before Winit realized its window.
                    main.window().with_winit_window(|native| native.focus_window());
                    start_copy();
                    crate::refresh(&main, &state.borrow());
                    apply(failure(last_copy().ok_or("No second copy")?));
                    crate::refresh(&main, &state.borrow());
                    waited = 0;
                    phase = 4;
                }
                4 => {
                    let Some(window) = window_titled("Copy", Some(progress[0].window())) else {
                        return Ok(false);
                    };
                    let Some(question) = window_titled(QUESTION, None) else {
                        return Ok(false);
                    };
                    if !check(
                        xlib,
                        question.window(),
                        window.window(),
                        "asked before its window was realized",
                    )? {
                        waited += 1;
                        if waited < 20 {
                            return Ok(false);
                        }
                        if xlib.is_some() {
                            return Err("asked before its window was realized: the question did not get the keyboard".into());
                        }
                    }
                    return Ok(true);
                }
                _ => unreachable!(),
            }
            Ok(false)
        })();
        match step {
            Ok(false) => {}
            Ok(true) => {
                *outcome.borrow_mut() = Ok(());
                let _ = slint::quit_event_loop();
            }
            Err(error) => {
                *outcome.borrow_mut() = Err(error);
                let _ = slint::quit_event_loop();
            }
        }
    });
    let event_loop_result = main.run();
    drop(timer);
    crate::close_tool_windows(&main);
    main.hide().unwrap();
    event_loop_result.unwrap();
    assert!(result.borrow().is_ok(), "{:?}", result.borrow());
}
