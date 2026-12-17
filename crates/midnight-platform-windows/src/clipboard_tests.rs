//! The real Windows session: event-driven waits, its waker and clipboard ownership.
use super::*;
use crate::file_clipboard::Files;
use midnight_core::FileClipboardIntent;
use std::time::Instant;
use windows_sys::Win32::{
    Foundation::HWND,
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::{
        PM_NOREMOVE, PostThreadMessageW, SendNotifyMessageW, WM_APP, WM_DESTROYCLIPBOARD,
    },
};

/// Elapses only when the event that should end a wait does not.
const FAILURE_WAIT: Duration = Duration::from_secs(30);

/// Whether a wait or loop that began at `started` ended promptly: well within
/// `FAILURE_WAIT`, because a Win32 wait can end up to a timer tick before its timeout and a
/// wait that ran into it must still fail.
fn prompt(started: Instant) -> bool {
    started.elapsed() < FAILURE_WAIT / 2
}

fn session() -> Session {
    Session {
        text: arboard::Clipboard::new().unwrap(),
        files: None,
        wake: Wake::new().unwrap(),
    }
}

/// Whether the calling thread's message queue is empty; creates the queue if needed.
fn queue_is_empty() -> bool {
    let mut message = MSG::default();
    // SAFETY: PM_NOREMOVE only inspects (and on first use creates) this thread's queue.
    unsafe { PeekMessageW(&mut message, ptr::null_mut(), 0, 0, PM_NOREMOVE) == 0 }
}

#[test]
fn waker_ends_the_next_or_current_wait_and_outlives_its_session() {
    let mut session = session();
    let waker = session
        .waker()
        .expect("Windows sessions are woken through an event");
    // A wake made before the wait starts stays signaled until the wait consumes it.
    waker();
    let started = Instant::now();
    session.wait_pending(FAILURE_WAIT).unwrap();
    assert!(prompt(started), "an earlier wake must end the next wait");
    // A wake from another thread ends the wait in progress, or the next one if it wins.
    let remote = waker.clone();
    let other = std::thread::spawn(move || remote());
    let started = Instant::now();
    session.wait_pending(FAILURE_WAIT).unwrap();
    assert!(
        prompt(started),
        "a wake from another thread must end the wait"
    );
    other.join().unwrap();
    drop(session);
    // Every waker keeps the event open: a call after the session closed is harmless.
    waker();
}

#[test]
fn queued_owner_thread_messages_end_a_wait_and_are_drained() {
    let mut session = session();
    assert!(queue_is_empty());
    // SAFETY: GetCurrentThreadId has no preconditions.
    let owner = unsafe { GetCurrentThreadId() };
    // SAFETY: posts a payload-free application message to a thread that has a queue.
    let poster =
        std::thread::spawn(move || unsafe { PostThreadMessageW(owner, WM_APP, 0, 0) } != 0);
    let started = Instant::now();
    session.wait_pending(FAILURE_WAIT).unwrap();
    assert!(prompt(started), "a queued message must end the wait");
    assert!(poster.join().unwrap(), "PostThreadMessageW failed");
    // Dispatched, not left queued to end every later MWMO_INPUTAVAILABLE wait at once.
    assert!(queue_is_empty());
}

#[test]
fn messages_seen_but_left_queued_still_end_a_wait() {
    let mut session = session();
    assert!(queue_is_empty());
    // SAFETY: GetCurrentThreadId has no preconditions.
    let owner = unsafe { GetCurrentThreadId() };
    // SAFETY: posts a payload-free application message to the calling thread, whose message
    // queue `queue_is_empty` created.
    let posted = unsafe { PostThreadMessageW(owner, WM_APP, 0, 0) } != 0;
    assert!(posted, "PostThreadMessageW failed");
    // A peek that leaves the message queued makes it old input, as a capped dispatch or
    // another peek of the owner thread can. Only MWMO_INPUTAVAILABLE ends a wait for old
    // input; without it, the wait would sleep until its timeout with a message queued.
    assert!(!queue_is_empty(), "the posted message stays queued");
    let started = Instant::now();
    session.wait_pending(FAILURE_WAIT).unwrap();
    assert!(
        prompt(started),
        "queued input that was already seen must end the wait"
    );
    assert!(
        queue_is_empty(),
        "the wait dispatches the message it returned for"
    );
}

#[test]
fn wm_destroyclipboard_ends_the_wait_and_the_ownership() {
    let mut session = session();
    assert!(!session.owns_clipboard(), "no file window, no ownership");
    let files = Files::new().unwrap();
    assert!(!files.owns_clipboard(), "a new window owns nothing");
    // What a successful EmptyClipboard in `Files::copy` records, without the system clipboard.
    files.mark_owner();
    let window = files.window() as isize;
    session.files = Some(files);
    assert!(session.owns_clipboard());
    // Another owner emptying the clipboard makes Windows send WM_DESTROYCLIPBOARD.
    let sender = std::thread::spawn(move || {
        // SAFETY: queues a payload-free message for a live window of the waiting thread.
        unsafe { SendNotifyMessageW(window as HWND, WM_DESTROYCLIPBOARD, 0, 0) != 0 }
    });
    let started = Instant::now();
    while session.owns_clipboard() {
        assert!(prompt(started), "WM_DESTROYCLIPBOARD must end the wait");
        session.wait_pending(FAILURE_WAIT).unwrap();
    }
    assert!(sender.join().unwrap(), "SendNotifyMessageW failed");
    assert!(prompt(started), "WM_DESTROYCLIPBOARD must end the wait");
}

#[test]
#[ignore = "manual: publishes a file name on the real clipboard, then lets another owner replace it"]
fn ownership_follows_the_real_clipboard_owner() {
    let mut session = session();
    let previous = session.read_text().ok();
    assert!(!session.owns_clipboard(), "reading takes no ownership");
    let files = FileClipboard {
        paths: vec![std::env::temp_dir().join("midnight ownership 文档.txt")],
        intent: FileClipboardIntent::Copy,
    };
    session.copy_files(&files).unwrap();
    assert!(session.owns_clipboard(), "publishing files takes ownership");
    assert_eq!(session.read_files().unwrap().paths, files.paths);
    // Another owner (arboard text on another thread) empties the clipboard; Windows sends
    // WM_DESTROYCLIPBOARD to our window, which ends the wait without the waker.
    let other = std::thread::spawn(|| {
        NativeClipboard
            .open()
            .and_then(|mut other| other.copy_text("another clipboard owner"))
            .is_ok()
    });
    let started = Instant::now();
    while session.owns_clipboard() {
        assert!(prompt(started), "losing ownership must end the wait");
        session.wait_pending(FAILURE_WAIT).unwrap();
    }
    assert!(other.join().unwrap(), "the other owner could not publish");
    if let Some(text) = previous {
        session.copy_text(&text).unwrap();
    }
}

#[test]
#[ignore = "manual: publishes a bitmap on the real clipboard, then restores its text"]
fn a_published_bitmap_is_read_as_an_image() {
    use windows_sys::Win32::System::{
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
        Ole::CF_DIB,
    };
    let mut session = session();
    let previous = session.read_text().ok();
    // A 2 × 1 bottom-up 24-bit DIB: blue, then red, padded to a four-byte row.
    let mut dib = vec![0u8; 40];
    dib[0] = 40;
    dib[4] = 2;
    dib[8] = 1;
    dib[12] = 1;
    dib[14] = 24;
    dib.extend_from_slice(&[0xff, 0, 0, 0, 0, 0xff, 0, 0]);
    // SAFETY: the clipboard opened here is closed below; SetClipboardData takes the
    // movable allocation once it succeeds.
    unsafe {
        assert_ne!(OpenClipboard(ptr::null_mut()), 0);
        assert_ne!(EmptyClipboard(), 0);
        let memory = GlobalAlloc(GMEM_MOVEABLE, dib.len());
        let pointer = GlobalLock(memory);
        ptr::copy_nonoverlapping(dib.as_ptr(), pointer.cast(), dib.len());
        GlobalUnlock(memory);
        assert!(!SetClipboardData(u32::from(CF_DIB), memory).is_null());
        CloseClipboard();
    }
    let image = session.read_image();
    if let Some(text) = previous {
        session.copy_text(&text).unwrap();
    }
    // Windows offers the bitmap as a synthesized CF_DIBV5 too, which is read first.
    let midnight_core::ClipboardImage::Dib(read) = image.unwrap() else {
        panic!("a bitmap is read as a DIB");
    };
    let header = u32::from_le_bytes(read[..4].try_into().unwrap()) as usize;
    assert!(header == 40 || header == 124, "header of {header} bytes");
    assert_eq!(&read[4..12], &dib[4..12], "the width and height are kept");
}
