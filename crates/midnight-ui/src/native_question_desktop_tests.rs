//! Opt-in native qualification of job questions on Windows: a question is owned by its
//! job's progress window, comes to the front of it as the foreground window with the
//! keyboard, also when it is asked before Winit realized that window, and Escape or
//! its × give the keyboard back to the progress window. No backend or file mutation.
use super::*;
use midnight_core::*;
use std::{io, sync::Arc};

#[link(name = "user32")]
unsafe extern "system" {
    fn GetForegroundWindow() -> isize;
    fn SetForegroundWindow(window: isize) -> i32;
    fn GetFocus() -> isize;
    fn PostMessageW(window: isize, message: u32, wparam: usize, lparam: isize) -> i32;
    fn EnumThreadWindows(
        thread: u32,
        callback: Option<unsafe extern "system" fn(isize, isize) -> i32>,
        data: isize,
    ) -> i32;
    fn GetWindowTextW(window: isize, text: *mut u16, capacity: i32) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}

const QUESTION: &str = "Operation error";

/// The visible windows of this UI thread that `owner` owns, with their titles.
fn owned_windows(owner: isize) -> Vec<(isize, String)> {
    unsafe extern "system" fn collect(window: isize, data: isize) -> i32 {
        // SAFETY: EnumThreadWindows calls back synchronously on this thread; data is
        // the exclusively borrowed Vec below for the whole enumeration.
        unsafe { &mut *(data as *mut Vec<isize>) }.push(window);
        1
    }
    let mut windows: Vec<isize> = Vec::new();
    // SAFETY: same-thread enumeration; neither the callback nor the Vec is retained.
    unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(collect),
            &mut windows as *mut Vec<isize> as isize,
        );
    }
    windows
        .into_iter()
        // SAFETY: live same-thread HWNDs from the enumeration; scalar queries only.
        .filter(|&window| unsafe { GetWindow(window, 4) == owner && IsWindowVisible(window) != 0 })
        .map(|window| {
            let mut text = [0u16; 256];
            // SAFETY: a writable stack buffer of exactly the passed capacity.
            let count = unsafe { GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32) };
            (
                window,
                String::from_utf16_lossy(&text[..usize::try_from(count).unwrap_or(0)]),
            )
        })
        .collect()
}

fn owned_titled(owner: isize, title: &str, except: &[isize]) -> Option<isize> {
    owned_windows(owner)
        .into_iter()
        .find(|(window, text)| text.contains(title) && !except.contains(window))
        .map(|(window, _)| window)
}

/// Whether `upper` is in front of `lower`: `lower` follows it in the Z order.
fn in_front(upper: isize, lower: isize) -> bool {
    let mut window = upper;
    loop {
        // SAFETY: scalar Z-order walk (GW_HWNDNEXT) over live top-level windows.
        window = unsafe { GetWindow(window, 2) };
        if window == 0 {
            return false;
        }
        if window == lower {
            return true;
        }
    }
}

/// Post a key press and release to `window` as the keyboard sends them (WM_KEYDOWN,
/// WM_KEYUP with the key's scan code).
fn post_key(window: isize, virtual_key: usize, scan: isize) -> Result<(), String> {
    let down = 1 | (scan << 16);
    let up = down | (1 << 30) | (1 << 31);
    // SAFETY: posted scalar keyboard messages to this test's own live HWND.
    if unsafe { PostMessageW(window, 0x0100, virtual_key, down) } == 0
        || unsafe { PostMessageW(window, 0x0101, virtual_key, up) } == 0
    {
        return Err("Unable to post a key to the question".into());
    }
    Ok(())
}

/// The window's ×, as the title bar sends it (WM_CLOSE).
fn post_close(window: isize) -> Result<(), String> {
    // SAFETY: a posted WM_CLOSE with scalar parameters to this test's own live HWND.
    if unsafe { PostMessageW(window, 0x0010, 0, 0) } == 0 {
        return Err("Unable to post WM_CLOSE".into());
    }
    Ok(())
}

/// The question owned by `progress`, once shown: the foreground window, this thread's
/// keyboard focus, and in front of `progress` and of the main window.
fn question_in_front(owner: isize, progress: isize, what: &str) -> Result<Option<isize>, String> {
    let Some(question) = owned_titled(progress, QUESTION, &[]) else {
        if let Some(stray) = owned_titled(owner, QUESTION, &[]) {
            return Err(format!(
                "{what}: the question {stray:#x} is owned by the main window, not the job's"
            ));
        }
        return Ok(None);
    };
    // SAFETY: scalar queries of the foreground and this thread's focus HWND.
    let (foreground, focus) = unsafe { (GetForegroundWindow(), GetFocus()) };
    if foreground != question {
        return Err(format!(
            "{what}: the foreground is {foreground:#x}, not the question {question:#x}"
        ));
    }
    if focus != question {
        return Err(format!(
            "{what}: the keyboard focus is {focus:#x}, not the question {question:#x}"
        ));
    }
    if !in_front(question, progress) || !in_front(question, owner) {
        return Err(format!(
            "{what}: the question is behind its job's window or the main window"
        ));
    }
    println!(
        "{what}: question {question:#x} owned by the job's window {progress:#x}; foreground, focus, in front"
    );
    Ok(Some(question))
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

#[test]
#[ignore = "requires an interactive Windows desktop; run alone with --ignored --test-threads=1"]
fn native_question_comes_to_the_front_of_its_progress_window() {
    let mut builder: slint::winit_030::EventLoopBuilder =
        slint::winit_030::winit::event_loop::EventLoop::with_user_event();
    builder.with_any_thread(true);
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_event_loop_builder(builder)
        .with_winit_window_attributes_hook(crate::configure_dialog_window_attributes)
        .select()
        .unwrap();
    let main = crate::MainWindow::new().unwrap();
    main.window()
        .set_size(slint::LogicalSize::new(640.0, 480.0));
    let path = std::env::temp_dir().join("native-question-probe-no-io");
    let state = Rc::new(RefCell::new(crate::Presenter::new(
        path.clone(),
        path.clone(),
    )));
    let sent = Rc::new(RefCell::new(Vec::new()));
    let observed = sent.clone();
    let send: Rc<dyn Fn(Command) -> bool> = Rc::new(move |command| {
        observed.borrow_mut().push(command);
        true
    });
    crate::install(&main, state.clone(), send.clone());
    main.set_preferences_ready(true);
    let result = Rc::new(RefCell::new(Err(
        "Native question probe timed out".to_owned()
    )));
    let outcome = result.clone();
    let weak = main.as_weak();
    let mut phase = 0;
    let mut ticks = 0;
    let mut progress = [0isize; 2];
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(100), move || {
        ticks += 1;
        let step = (|| -> Result<bool, String> {
            if ticks > 100 {
                return Err(format!("Native question probe timed out at phase {phase}"));
            }
            let main = weak.upgrade().ok_or("Main adapter was lost")?;
            let Some(owner) = main.window().with_winit_window(hwnd).transpose()? else {
                return Ok(false);
            };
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
                // The job's window opens; the user works in it.
                0 => {
                    start_copy();
                    crate::refresh(&main, &state.borrow());
                    phase = 1;
                }
                1 => {
                    let Some(window) = owned_titled(owner, "Copy", &[]) else {
                        return Ok(false);
                    };
                    progress[0] = window;
                    // SAFETY: activates this test's own live HWND, by the foreground rules.
                    unsafe { SetForegroundWindow(window) };
                    phase = 2;
                }
                // The job asks while its window has the keyboard.
                2 => {
                    // SAFETY: scalar query of the foreground HWND.
                    if unsafe { GetForegroundWindow() } != progress[0] {
                        return Ok(false);
                    }
                    apply(failure(last_copy().ok_or("No accepted copy")?));
                    crate::refresh(&main, &state.borrow());
                    phase = 3;
                }
                3 => {
                    if question_in_front(owner, progress[0], "asked over its window")?.is_none() {
                        return Ok(false);
                    }
                    // The user clicks the job's window: its question stays in front of it.
                    // SAFETY: activates this test's own live HWND, by the foreground rules.
                    unsafe { SetForegroundWindow(progress[0]) };
                    phase = 30;
                }
                30 => {
                    let Some(question) = owned_titled(progress[0], QUESTION, &[]) else {
                        return Err("the question closed when its job's window was clicked".into());
                    };
                    if !in_front(question, progress[0]) {
                        return Err("the job's window, activated, covers its question".into());
                    }
                    println!("the job's window, activated, stays behind its question");
                    post_key(question, 0x1B, 0x01)?; // Escape: Decide later
                    phase = 4;
                }
                // Escape answered it; the keyboard is back in the job's window.
                4 => {
                    if owned_titled(progress[0], QUESTION, &[]).is_some() {
                        return Ok(false);
                    }
                    if sent
                        .borrow()
                        .iter()
                        .any(|command| matches!(command, Command::CancelCopy(_)))
                    {
                        return Err("Escape on the question cancelled the job".into());
                    }
                    // SAFETY: scalar query of the foreground HWND.
                    let foreground = unsafe { GetForegroundWindow() };
                    if foreground != progress[0] {
                        return Err(format!(
                            "after Escape the foreground is {foreground:#x}, not the job's window {:#x}",
                            progress[0]
                        ));
                    }
                    println!("Escape answered the question; the keyboard went back to the job's window");
                    // A second job asks at once, while the main window has the keyboard: in
                    // the refresh after the one that showed its window, before Winit realized
                    // that window (Slint realizes the windows shown in one turn last first).
                    // SAFETY: activates this test's own live main HWND.
                    unsafe { SetForegroundWindow(owner) };
                    start_copy();
                    crate::refresh(&main, &state.borrow());
                    apply(failure(last_copy().ok_or("No second copy")?));
                    crate::refresh(&main, &state.borrow());
                    phase = 5;
                }
                5 => {
                    let Some(window) = owned_titled(owner, "Copy", &progress[..1]) else {
                        return Ok(false);
                    };
                    progress[1] = window;
                    let Some(question) =
                        question_in_front(owner, window, "asked before its window was realized")?
                    else {
                        return Ok(false);
                    };
                    if !in_front(question, progress[0]) {
                        return Err("the second question is behind the first job's window".into());
                    }
                    post_close(question)?; // the window's ×: Decide later
                    phase = 6;
                }
                6 => {
                    if owned_titled(progress[1], QUESTION, &[]).is_some() {
                        return Ok(false);
                    }
                    // SAFETY: scalar query of the foreground HWND.
                    let foreground = unsafe { GetForegroundWindow() };
                    if foreground != progress[1] {
                        return Err(format!(
                            "after × the foreground is {foreground:#x}, not the job's window {:#x}",
                            progress[1]
                        ));
                    }
                    println!(
                        "native questions: owned by their job's window, the foreground with the \
                         keyboard and in front, also when asked before that window was realized; \
                         Escape and × give the keyboard back to the job's window"
                    );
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
