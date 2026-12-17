//! Pressing a video control must not move the video, and the media bar is one row: in a
//! the footer's row, after the file buttons and the status, at every width (narrower
//! windows show glyphs and shrink the timeline). The status shown while a command is in flight, and errors,
//! take the front of the viewer's status line instead of a row of their own.
use crate::{ViewerWindow, media_controls::MediaControls};
use i_slint_core::{
    accessibility::AccessibleStringProperty, item_tree::ItemRc, window::WindowInner,
};
use midnight_core::{MediaControl, MediaControlId, MediaPhase, MediaSessionId, MediaSnapshot};
use slint::{
    ComponentHandle,
    platform::{
        Key, Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    },
};
use std::{cell::RefCell, rc::Rc, time::Duration};

const WIDTH: u32 = 900;
const HEIGHT: u32 = 600;

struct TestPlatform(Rc<MinimalSoftwareWindow>);

impl Platform for TestPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

fn find(item: ItemRc, label: &str) -> Option<ItemRc> {
    if item
        .accessible_string_property(AccessibleStringProperty::Label)
        .is_some_and(|value| value == label)
    {
        return Some(item);
    }
    let mut child = item.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        if let Some(found) = find(item, label) {
            return Some(found);
        }
    }
    None
}

/// Whether some text on the window reads exactly `text` (a Text's label is its text).
fn shows(item: ItemRc, text: &str) -> bool {
    if item
        .accessible_string_property(AccessibleStringProperty::Label)
        .is_some_and(|value| value == text)
    {
        return true;
    }
    let mut child = item.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        if shows(item, text) {
            return true;
        }
    }
    false
}

fn shows_status(window: &ViewerWindow, text: &str) -> bool {
    shows(
        ItemRc::new_root(WindowInner::from_pub(window.window()).component()),
        text,
    )
}

fn middle(bounds: [f32; 4]) -> f32 {
    bounds[1] + bounds[3] / 2.0
}

fn resize(native: &MinimalSoftwareWindow, window: &ViewerWindow, width: u32) {
    native.set_size(slint::PhysicalSize::new(width, HEIGHT));
    window.window().dispatch_event(WindowEvent::Resized {
        size: slint::LogicalSize::new(width as f32, HEIGHT as f32),
    });
    // The host passes the window's logical width, as `lib.rs` does on a resize.
    window.set_available_width(width as f32);
    window.window().request_redraw();
    draw(native);
}

fn control(window: &ViewerWindow, label: &str) -> ItemRc {
    find(
        ItemRc::new_root(WindowInner::from_pub(window.window()).component()),
        label,
    )
    .unwrap_or_else(|| panic!("Missing {label}"))
}

/// Window-space rectangle of a labelled widget.
fn bounds(window: &ViewerWindow, label: &str) -> [f32; 4] {
    let item = control(window, label);
    let rect = item.geometry();
    let origin = item.map_to_native_window(rect.origin);
    [origin.x, origin.y, rect.size.width, rect.size.height]
}

fn draw(native: &MinimalSoftwareWindow) {
    let size = native.size();
    let mut pixels = vec![slint::Rgb8Pixel::default(); (size.width * size.height) as usize];
    slint::platform::update_timers_and_animations();
    native.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, size.width as usize);
    });
}

/// The video area and every row of the controls, as laid out and drawn now.
#[derive(Debug, PartialEq)]
struct Layout {
    video: [f32; 4],
    content: [f32; 4],
    button: [f32; 4],
    timeline: [f32; 4],
    row: [f32; 4],
}

fn layout(native: &MinimalSoftwareWindow, window: &ViewerWindow) -> Layout {
    window.window().request_redraw();
    draw(native);
    let playing = window.get_media_controls().playing;
    Layout {
        video: bounds(window, "File content"),
        content: [
            window.get_content_left(),
            window.get_content_top(),
            window.get_content_width(),
            window.get_content_height(),
        ],
        button: bounds(window, if playing { "Pause" } else { "Play" }),
        timeline: bounds(window, "Playback position"),
        row: bounds(window, "Previous file"),
    }
}

fn snapshot(control: u64, revision: u64, seconds: u64, phase: MediaPhase) -> MediaSnapshot {
    MediaSnapshot {
        session: MediaSessionId(7),
        control: MediaControlId(control),
        revision,
        position: Duration::from_secs(seconds),
        duration: Some(Duration::from_secs(120)),
        seekable: true,
        playing: phase == MediaPhase::Playing,
        audio: false,
        phase,
    }
}

fn pointer(window: &ViewerWindow, position: slint::LogicalPosition, down: Option<bool>) {
    let button = PointerEventButton::Left;
    window.window().dispatch_event(match down {
        Some(true) => WindowEvent::PointerPressed { position, button },
        Some(false) => WindowEvent::PointerReleased { position, button },
        None => WindowEvent::PointerMoved { position },
    });
}

fn at(bounds: [f32; 4], fraction: f32) -> slint::LogicalPosition {
    slint::LogicalPosition::new(
        bounds[0] + bounds[2] * fraction,
        bounds[1] + bounds[3] / 2.0,
    )
}

#[test]
fn wide_video_footer_shares_space_between_metadata_and_the_timeline() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(TestPlatform(native.clone()))).unwrap();
    let window = ViewerWindow::new().unwrap();
    let status = "3840 × 2160 pixels · 59.94 fps · 28.5 Mbit/s";
    window.set_status(status.into());
    window.set_other_files(true);
    window.set_source_mark(1);
    window.set_ui_font_size(14.0);
    window.set_media_controls(crate::MediaControlsState {
        session: "7".into(),
        time: "0:02 / 0:10".into(),
        can_play_pause: true,
        can_seek: true,
        audio: true,
        ..Default::default()
    });
    window.show().unwrap();

    let width = 1540;
    resize(&native, &window, width);

    let details = bounds(&window, status);
    let timeline = bounds(&window, "Playback position");
    assert!(details[2] >= 320.0, "wide metadata {details:?}");
    assert!(
        (275.0..500.0).contains(&timeline[2]),
        "wide timeline {timeline:?}"
    );
    assert!(details[0] + details[2] <= timeline[0], "{details:?}");
    assert!((middle(timeline) - middle(details)).abs() < 1.0);

    let fullscreen = bounds(&window, "Full screen");
    assert!(fullscreen[0] + fullscreen[2] <= width as f32);
    window.hide().unwrap();
}

#[test]
fn pressing_video_controls_keeps_the_video_area_and_controls_in_place() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(TestPlatform(native.clone()))).unwrap();
    let window = ViewerWindow::new().unwrap();
    let sent = Rc::new(RefCell::new(Vec::<MediaControl>::new()));
    let accepts = Rc::new(std::cell::Cell::new(true));
    let media = MediaControls::install(
        &window,
        Rc::new({
            let sent = sent.clone();
            let accepts = accepts.clone();
            move |control| {
                sent.borrow_mut().push(control);
                accepts.get()
            }
        }),
        Rc::new(|_, _| true),
    );
    let pixels = [17, 190, 90, 255].repeat(160 * 90);
    window.set_surface(slint::Image::from_rgba8_premultiplied(
        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&pixels, 160, 90),
    ));
    window.show().unwrap();
    native.set_size(slint::PhysicalSize::new(WIDTH, HEIGHT));
    window.window().dispatch_event(WindowEvent::Resized {
        size: slint::LogicalSize::new(WIDTH as f32, HEIGHT as f32),
    });
    window.set_available_width(WIDTH as f32);
    window
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));

    assert!(media.begin(MediaSessionId(7)));
    draw(&native);
    let opening = [
        bounds(&window, "File content"),
        [
            window.get_content_left(),
            window.get_content_top(),
            window.get_content_width(),
            window.get_content_height(),
        ],
    ];
    assert!(media.apply(snapshot(0, 1, 30, MediaPhase::Paused)));
    // The worker clears "Opening…" with the first frame.
    window.set_status("".into());
    let base = layout(&native, &window);
    assert!(base.video[3] > 0.0 && base.content[3] > 0.0, "{base:?}");
    // One row, shared with the footer: the controls sit on the file buttons' row, after
    // them and the status, and the timeline takes the room the others leave.
    assert!(
        (middle(base.button) - middle(base.row)).abs() < 1.0
            && (middle(base.timeline) - middle(base.row)).abs() < 1.0,
        "the controls are not on the footer's row: {base:?}"
    );
    assert!(
        base.button[0] >= base.row[0] + base.row[2] + 100.0,
        "the controls start before the file buttons and the status: {base:?}"
    );
    assert!(
        base.timeline[2] >= 100.0,
        "the timeline is {:.1} px wide",
        base.timeline[2]
    );

    let check = |step: &str| {
        let now = layout(&native, &window);
        assert_eq!(now, base, "video or controls moved: {step}");
    };

    // Play, then Pause: during the press, while the command is in flight, and
    // once the worker confirms it.
    let mut revision = 1;
    let mut control_id = 0;
    for (name, phase) in [("Play", MediaPhase::Playing), ("Pause", MediaPhase::Paused)] {
        let centre = at(bounds(&window, name), 0.5);
        pointer(&window, centre, None);
        pointer(&window, centre, Some(true));
        check(&format!("{name} pressed"));
        pointer(&window, centre, Some(false));
        control_id += 1;
        assert_eq!(sent.borrow().len(), control_id as usize, "{name} sent");
        assert_ne!(window.get_media_controls().status.as_str(), "");
        check(&format!("{name} in flight"));
        revision += 1;
        assert!(media.apply(snapshot(control_id, revision, 30, phase)));
        check(&format!("{name} confirmed"));
    }

    // Dragging the position bar: press, moves, release (Seeking…), confirmation.
    let timeline = bounds(&window, "Playback position");
    pointer(&window, at(timeline, 0.3), None);
    pointer(&window, at(timeline, 0.3), Some(true));
    check("position bar pressed");
    for fraction in [0.4, 0.55, 0.7] {
        pointer(&window, at(timeline, fraction), None);
        check(&format!("position bar dragged to {fraction}"));
    }
    pointer(&window, at(timeline, 0.7), Some(false));
    control_id += 1;
    assert_eq!(sent.borrow().len(), control_id as usize, "seek sent");
    assert_eq!(window.get_media_controls().status.as_str(), "Seeking…");
    assert!(
        shows_status(&window, "Seeking…"),
        "the status line shows the playback status, with no separator after it"
    );
    let notice = "This video’s audio codec is unavailable.";
    window.set_status(notice.into());
    assert!(
        shows_status(&window, &format!("Seeking… · {notice}")),
        "the status line leads with the playback status"
    );
    window.set_status("".into());
    check("seek in flight");
    revision += 1;
    assert!(media.apply(snapshot(control_id, revision, 84, MediaPhase::Paused)));
    check("seek confirmed");

    // Stepping with the keyboard on the focused position bar.
    for key in [Key::RightArrow, Key::LeftArrow, Key::End, Key::Home] {
        window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
        control_id += 1;
        assert_eq!(
            sent.borrow().len(),
            control_id as usize,
            "{key:?} seek sent"
        );
        check(&format!("{key:?} seek in flight"));
        revision += 1;
        assert!(media.apply(snapshot(control_id, revision, 30, MediaPhase::Paused)));
        check(&format!("{key:?} seek confirmed"));
    }

    // A refused command shows its error at the front of the status line.
    accepts.set(false);
    let centre = at(bounds(&window, "Play"), 0.5);
    pointer(&window, centre, Some(true));
    pointer(&window, centre, Some(false));
    assert_ne!(window.get_media_controls().error.as_str(), "");
    let error = window.get_media_controls().error.to_string();
    assert!(
        shows_status(&window, &error),
        "the status line shows the error"
    );
    check("refused command");
    accepts.set(true);
    revision += 1;
    assert!(media.apply(snapshot(control_id, revision, 120, MediaPhase::Ended)));
    assert_eq!(
        window.get_media_controls().status.as_str(),
        "Playback ended"
    );
    check("playback ended");
    assert_eq!(
        [base.video, base.content],
        opening,
        "Opening video… and a ready video differ"
    );

    // The worker reports a failed video as the media error and as the viewer's status.
    let failure = "ALSA could not recover playback underrun. Input/output error (os error 5)";
    revision += 1;
    let failed = MediaPhase::Failed(failure.into());
    assert!(media.apply(snapshot(control_id, revision, 120, failed)));
    window.set_status(failure.into());
    assert_eq!(window.get_media_controls().error.as_str(), failure);
    assert!(
        shows_status(&window, failure),
        "the status line shows the failure once"
    );
    // Narrower windows keep one row: −10 s, Play and +10 s show their glyphs, the time,
    // the volume and the status give way, and the timeline shrinks; every control stays
    // whole inside the window, after the file buttons.
    for width in [700, 500, 320] {
        resize(&native, &window, width);
        let row = bounds(&window, "Previous file");
        let mut previous = row[0] + row[2];
        for label in [
            "Back 10 seconds",
            "Play",
            "Forward 10 seconds",
            "Playback position",
            "Full screen",
        ] {
            let control = bounds(&window, label);
            assert!(
                (middle(control) - middle(row)).abs() < 1.0,
                "{label} is not on the footer's row at {width} px: {control:?}, {row:?}"
            );
            assert!(
                control[0] >= previous - 0.5 && control[0] + control[2] <= width as f32 + 0.5,
                "{label} overlaps or leaves the window at {width} px: {control:?} after {previous}"
            );
            previous = control[0] + control[2];
        }
        assert!(
            bounds(&window, "Playback position")[2] >= 44.0 - 0.5,
            "the timeline is too narrow at {width} px"
        );
        if width <= 500 {
            assert!(
                bounds(&window, "Play")[2] <= 40.0,
                "Play shows its glyph alone at {width} px"
            );
        }
    }
    resize(&native, &window, WIDTH);
    assert!(
        (middle(bounds(&window, "Play")) - middle(bounds(&window, "Previous file"))).abs() < 1.0,
        "widened again, the controls stay on the footer's row"
    );
    window.hide().unwrap();
}
