//! In full-screen video the controls and the status line lie over the foot of the picture
//! and hide 2 s after the pointer last moved, but never while it is over them
//! (`viewer.slint`, `chrome-shown`). Outside full screen, and for every other view, they
//! always show. The picture keeps one size whether they show or not.
use super::click::tests::{click, middle_of, picture, plays, video, wait};
use crate::{OpenWindow, fullscreen::tests::is_full_screen};
use slint::{
    ComponentHandle, LogicalPosition,
    platform::{PointerEventButton, WindowEvent},
};
use std::time::Duration;

const HIDE_AFTER: Duration = Duration::from_secs(2);
const A_LITTLE: Duration = Duration::from_millis(100);

/// The controls show, and the mouse pointer with them.
fn shown(open: &OpenWindow) -> bool {
    let shown = open.window.get_chrome_shown();
    assert_eq!(
        open.media_controls.pointer_shown(),
        shown,
        "the pointer hides and shows with the controls"
    );
    shown
}

fn move_to(open: &OpenWindow, position: LogicalPosition) {
    open.window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    wait(Duration::ZERO);
}

fn enter_full_screen(open: &OpenWindow) {
    open.window.invoke_toggle_fullscreen();
    assert!(is_full_screen(open));
    wait(Duration::ZERO);
    // Draw once: the viewer lays the window out again for the full screen's size.
    crate::image_presentation_tests::bitmap();
}

#[test]
fn outside_full_screen_the_controls_always_show() {
    let (_runtime, _manager, open, _sent) = video();
    move_to(&open, picture(&open));
    wait(HIDE_AFTER * 5);
    assert!(shown(&open));
}

#[test]
fn in_full_screen_they_hide_two_seconds_after_the_last_move_and_a_move_shows_them() {
    let (_runtime, _manager, open, sent) = video();
    enter_full_screen(&open);
    let size = open.window.get_content_height();
    assert!(shown(&open), "shown as full screen begins");
    wait(HIDE_AFTER - A_LITTLE);
    assert!(shown(&open));
    wait(A_LITTLE);
    assert!(!shown(&open), "hidden 2 s later, without a move");
    assert_eq!(
        open.window.get_content_height(),
        size,
        "the picture keeps its size"
    );
    // A move shows them, and each move starts the 2 s again.
    move_to(&open, picture(&open));
    assert!(shown(&open));
    wait(HIDE_AFTER - A_LITTLE * 5);
    let rest = LogicalPosition::new(picture(&open).x + 20.0, picture(&open).y);
    move_to(&open, rest);
    wait(HIDE_AFTER - A_LITTLE);
    assert!(shown(&open));
    wait(A_LITTLE);
    assert!(!shown(&open));
    assert_eq!(open.window.get_content_height(), size);
    // A click where the pointer rests is no move: it pauses the video and leaves them
    // hidden (Slint repeats the position after the release).
    let window = open.window.window();
    let button = PointerEventButton::Left;
    window.dispatch_event(WindowEvent::PointerPressed {
        position: rest,
        button,
    });
    window.dispatch_event(WindowEvent::PointerReleased {
        position: rest,
        button,
    });
    wait(Duration::from_secs(1));
    assert_eq!(plays(&sent), [false]);
    assert!(!shown(&open));
}

#[test]
fn they_never_hide_while_the_pointer_is_over_them() {
    let (_runtime, _manager, open, sent) = video();
    enter_full_screen(&open);
    let bar = middle_of(&open, "Pause");
    move_to(&open, bar);
    wait(HIDE_AFTER * 5);
    assert!(shown(&open), "the pointer rests on the controls");
    // Leaving them starts the 2 s.
    move_to(&open, picture(&open));
    wait(HIDE_AFTER - A_LITTLE);
    assert!(shown(&open));
    wait(A_LITTLE);
    assert!(!shown(&open));
    // Shown again, the button still works, and lying over the picture does not let the
    // click through to it.
    move_to(&open, bar);
    click(&open, bar);
    wait(Duration::from_secs(1));
    assert_eq!(plays(&sent), [false], "one pause, from the button alone");
    assert!(shown(&open));
}

#[test]
fn leaving_full_screen_or_the_video_shows_them_for_good() {
    let (_runtime, _manager, open, _sent) = video();
    enter_full_screen(&open);
    wait(HIDE_AFTER);
    assert!(!shown(&open));
    open.window.invoke_toggle_fullscreen();
    wait(Duration::ZERO);
    assert!(shown(&open));
    wait(HIDE_AFTER * 2);
    assert!(shown(&open));
    // Text in full screen keeps its footer.
    enter_full_screen(&open);
    open.media_controls.retire_active();
    crate::apply_mode(&open, 1, false, false);
    wait(HIDE_AFTER * 2);
    assert!(shown(&open));
}
