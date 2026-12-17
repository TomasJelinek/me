//! A click on a video's picture (`media_click.rs`): it plays or pauses once no double
//! click can follow, a double click only switches full screen, drags, other buttons and
//! the click that activates the window do nothing, the controls' own clicks stay theirs,
//! and at the end a click plays the video again. Clicks reach the window as pointer
//! events, and the play state is read from what the window shows and what it sends.
use super::*;
use crate::{
    OpenWindow,
    fullscreen::tests::{find, image, is_full_screen, playing},
    image_presentation_tests::{TestRuntime, TestWindows, advance_time},
};
use i_slint_core::lengths::LogicalPoint;
use midnight_core::{
    MediaAction, MediaControlId, MediaPhase, MediaSessionId, MediaSnapshot, ViewerInput,
};
use slint::{
    LogicalPosition,
    platform::{PointerEventButton, WindowEvent},
};

pub(crate) type Sent = Rc<RefCell<Vec<ViewerInput>>>;

/// An opened viewer that plays video 1, its clock well past any earlier click.
pub(crate) fn video() -> (TestRuntime, TestWindows, Rc<OpenWindow>, Sent) {
    let (runtime, manager, open, sent) = image();
    crate::apply_mode(&open, crate::VIEWER_MODE_VIDEO, false, false);
    let session = MediaSessionId(1);
    assert!(open.media_controls.begin(session));
    assert!(open.media_controls.apply(playing(session)));
    wait(Duration::from_secs(1));
    (runtime, manager, open, sent)
}

/// Let `time` pass, firing the timers due in it.
pub(crate) fn wait(time: Duration) {
    advance_time(time);
    slint::platform::update_timers_and_animations();
}

/// The middle of the item with this accessible label, in window coordinates.
pub(crate) fn middle_of(open: &OpenWindow, label: &str) -> LogicalPosition {
    let item = find(open, label).unwrap_or_else(|| panic!("no {label}"));
    // `map_to_window` maps from the item's parent: the item's own place is added here.
    let geometry = item.geometry();
    let point = item.map_to_window(
        geometry.origin
            + LogicalPoint::new(geometry.width() / 2.0, geometry.height() / 2.0).to_vector(),
    );
    LogicalPosition::new(point.x, point.y)
}

/// The middle of the picture.
pub(crate) fn picture(open: &OpenWindow) -> LogicalPosition {
    middle_of(open, "File content")
}

fn offset(position: LogicalPosition, x: f32) -> LogicalPosition {
    LogicalPosition::new(position.x + x, position.y)
}

fn press(open: &OpenWindow, position: LogicalPosition, button: PointerEventButton) {
    let window = open.window.window();
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
}

fn release(open: &OpenWindow, position: LogicalPosition, button: PointerEventButton) {
    let window = open.window.window();
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
}

pub(crate) fn click(open: &OpenWindow, position: LogicalPosition) {
    press(open, position, PointerEventButton::Left);
    release(open, position, PointerEventButton::Left);
}

/// The play and pause requests the window has sent, in order.
pub(crate) fn plays(sent: &Sent) -> Vec<bool> {
    sent.borrow()
        .iter()
        .filter_map(|input| match input {
            ViewerInput::MediaControl(control) => match control.action {
                MediaAction::SetPlaying(playing) => Some(playing),
                MediaAction::Seek(_) => None,
            },
            _ => None,
        })
        .collect()
}

fn seeks(sent: &Sent) -> usize {
    sent.borrow()
        .iter()
        .filter(|input| {
            matches!(
                input,
                ViewerInput::MediaControl(control) if matches!(control.action, MediaAction::Seek(_))
            )
        })
        .count()
}

/// Video `session` as the worker reports it after control `control`.
fn reported(session: u64, control: u64, revision: u64, plays: bool) -> MediaSnapshot {
    let mut snapshot = playing(MediaSessionId(session));
    snapshot.control = MediaControlId(control);
    snapshot.revision = revision;
    snapshot.playing = plays;
    snapshot.phase = if plays {
        MediaPhase::Playing
    } else {
        MediaPhase::Paused
    };
    snapshot
}

#[test]
fn the_double_click_interval_is_slints() {
    struct SlintDefaults;
    impl slint::platform::Platform for SlintDefaults {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Err(slint::PlatformError::NoPlatform)
        }
    }
    use slint::platform::Platform;
    assert_eq!(CLICK_INTERVAL, SlintDefaults.click_interval());
}

#[test]
fn a_click_pauses_once_no_double_click_can_follow_and_the_next_plays_again() {
    let (_runtime, _manager, open, sent) = video();
    click(&open, picture(&open));
    wait(CLICK_INTERVAL - Duration::from_millis(100));
    assert_eq!(
        plays(&sent),
        [false; 0],
        "a second press could still make it a double click"
    );
    assert!(open.window.get_media_controls().playing);
    wait(Duration::from_millis(100));
    assert_eq!(plays(&sent), [false]);
    // The Play button and the status line follow at once, as after the button's click.
    let state = open.window.get_media_controls();
    assert!(!state.playing && state.status == "Pausing…");
    assert!(find(&open, "Play").is_some() && find(&open, "Pause").is_none());
    assert!(!is_full_screen(&open));
    assert!(open.media_controls.apply(reported(1, 1, 2, false)));
    wait(Duration::from_secs(1));
    click(&open, picture(&open));
    wait(CLICK_INTERVAL);
    assert_eq!(plays(&sent), [false, true]);
    assert!(open.window.get_media_controls().playing);
    // A press held for the whole interval acts at its release.
    assert!(open.media_controls.apply(reported(1, 2, 3, true)));
    wait(Duration::from_secs(1));
    press(&open, picture(&open), PointerEventButton::Left);
    wait(Duration::from_secs(1));
    assert_eq!(plays(&sent), [false, true]);
    release(&open, picture(&open), PointerEventButton::Left);
    assert_eq!(plays(&sent), [false, true, false]);
}

#[test]
fn a_double_click_only_switches_full_screen() {
    let (_runtime, _manager, open, sent) = video();
    let at = picture(&open);
    click(&open, at);
    wait(Duration::from_millis(150));
    click(&open, offset(at, 3.0));
    assert!(is_full_screen(&open));
    wait(Duration::from_secs(1));
    // A slow second press, held past the interval: still one double click.
    let at = picture(&open);
    click(&open, at);
    wait(Duration::from_millis(300));
    press(&open, at, PointerEventButton::Left);
    wait(Duration::from_millis(600));
    release(&open, at, PointerEventButton::Left);
    assert!(!is_full_screen(&open));
    // The third press of a triple click is not a click of its own either.
    wait(Duration::from_secs(1));
    for _ in 0..3 {
        click(&open, at);
        wait(Duration::from_millis(100));
    }
    assert!(is_full_screen(&open));
    wait(Duration::from_secs(1));
    assert_eq!(plays(&sent), [false; 0], "the video never paused");
    assert!(open.window.get_media_controls().playing);
}

#[test]
fn drags_other_buttons_and_the_click_that_activates_the_window_neither_play_nor_pause() {
    let (_runtime, _manager, open, sent) = video();
    let at = picture(&open);
    press(&open, at, PointerEventButton::Left);
    release(&open, offset(at, DRAG_DISTANCE), PointerEventButton::Left);
    wait(Duration::from_secs(1));
    for button in [PointerEventButton::Right, PointerEventButton::Middle] {
        press(&open, at, button);
        release(&open, at, button);
        wait(Duration::from_secs(1));
    }
    // The window becomes active just before the press (Windows, X11)...
    open.media_controls.activation_changed(false);
    open.media_controls.activation_changed(true);
    click(&open, at);
    wait(Duration::from_secs(1));
    // ... or while the press is held (some Wayland compositors).
    open.media_controls.activation_changed(false);
    press(&open, at, PointerEventButton::Left);
    open.media_controls.activation_changed(true);
    release(&open, at, PointerEventButton::Left);
    wait(Duration::from_secs(1));
    assert_eq!(plays(&sent), [false; 0]);
    // A click soon after, and a hand's small slip, are clicks.
    open.media_controls.activation_changed(false);
    open.media_controls.activation_changed(true);
    wait(ACTIVATION_GRACE);
    press(&open, at, PointerEventButton::Left);
    release(
        &open,
        offset(at, DRAG_DISTANCE - 1.0),
        PointerEventButton::Left,
    );
    wait(CLICK_INTERVAL);
    assert_eq!(plays(&sent), [false]);
}

#[test]
fn the_play_button_and_the_timeline_keep_their_own_clicks() {
    let (_runtime, _manager, open, sent) = video();
    click(&open, middle_of(&open, "Pause"));
    assert_eq!(plays(&sent), [false], "the button acts at once");
    wait(Duration::from_secs(1));
    assert_eq!(plays(&sent), [false]);
    click(&open, middle_of(&open, "Playback position"));
    wait(Duration::from_secs(1));
    assert_eq!(plays(&sent), [false]);
    assert!(seeks(&sent) > 0, "the timeline seeks");
    assert!(!is_full_screen(&open));
}

#[test]
fn at_the_end_a_click_plays_again_and_while_opening_does_nothing() {
    let (_runtime, _manager, open, sent) = video();
    open.media_controls.retire_active();
    let session = MediaSessionId(2);
    assert!(open.media_controls.begin(session));
    click(&open, picture(&open));
    wait(Duration::from_secs(1));
    assert_eq!(
        plays(&sent),
        [false; 0],
        "nothing to play while the video opens"
    );
    let mut ended = reported(2, 0, 1, false);
    ended.phase = MediaPhase::Ended;
    ended.position = ended.duration.unwrap();
    assert!(open.media_controls.apply(ended));
    click(&open, picture(&open));
    wait(CLICK_INTERVAL);
    assert_eq!(plays(&sent), [true], "as Play does: from the start");
    assert!(open.window.get_media_controls().playing);
}

#[test]
fn a_waiting_click_belongs_to_its_video_and_a_click_elsewhere_is_one_of_its_own() {
    let (_runtime, _manager, open, sent) = video();
    let at = picture(&open);
    click(&open, at);
    open.media_controls.retire_active();
    assert!(open.media_controls.begin(MediaSessionId(2)));
    assert!(open.media_controls.apply(reported(2, 0, 1, true)));
    wait(Duration::from_secs(1));
    assert_eq!(plays(&sent), [false; 0], "the next video never sees it");
    // Two quick clicks far apart are two clicks: the first acts at the second press.
    click(&open, at);
    wait(Duration::from_millis(100));
    click(&open, offset(at, 40.0));
    assert_eq!(plays(&sent), [false]);
    wait(CLICK_INTERVAL);
    assert_eq!(plays(&sent), [false, true]);
    assert!(!is_full_screen(&open));
}
