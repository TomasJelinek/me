//! The Exif button and its tooltip, the panel and the image's tooltip (`photo_panel.rs`).
use super::image_presentation_tests::{self, present};
use super::*;
use midnight_core::{ViewerLinkRequest, ViewerPhotoDetails, ViewerPhotoField};
use slint::Model;

fn details(location: Option<[f64; 2]>) -> Arc<ViewerPhotoDetails> {
    Arc::new(ViewerPhotoDetails {
        fields: vec![
            ViewerPhotoField {
                label: "Camera".into(),
                value: "Example X100".into(),
            },
            ViewerPhotoField {
                label: "Taken".into(),
                value: "2024-05-17 09:05:03".into(),
            },
        ],
        summary: vec!["Taken 2024-05-17 09:05:03".into(), "Example X100".into()],
        captured: Some("2024-05-17 09:05:03".into()),
        location,
    })
}

fn frame(photo: Option<Arc<ViewerPhotoDetails>>, revision: u64) -> ViewerOutput {
    let mut frame = image_presentation_tests::frame();
    frame.revision = revision;
    if let Some(image) = &mut frame.image {
        image.photo = photo;
    }
    ViewerOutput::Frame(Box::new(frame))
}

fn rows(window: &ViewerWindow) -> Vec<(String, String)> {
    window
        .get_photo_fields()
        .iter()
        .map(|field| (field.label.to_string(), field.value.to_string()))
        .collect()
}

#[test]
fn the_tooltip_gives_the_size_and_when_the_photo_was_taken() {
    assert_eq!(tip(640, 480, None), "640 × 480 pixels");
    assert_eq!(
        tip(640, 480, Some(&details(None))),
        "640 × 480 pixels · Taken 2024-05-17 09:05:03"
    );
}

#[test]
fn the_panel_shows_the_frames_details_and_opens_the_map_through_the_link_listener() {
    let (_runtime, manager, open, service) = image_presentation_tests::open();
    let requests = Rc::new(RefCell::new(Vec::new()));
    let captured = requests.clone();
    manager.set_link_listener(Rc::new(move |request, reply| {
        if let ViewerLinkRequest::OpenExternal(url) = request {
            captured.borrow_mut().push(url.as_str().to_owned());
        }
        reply("Opened".into());
    }));
    let window = &open.window;
    present(&open, &service, &|_| {}, vec![frame(None, 1)]);
    assert!(window.get_photo_fields().row_count() == 0);
    assert_eq!(window.get_image_tip(), "4000 × 3000 pixels");
    assert_eq!(window.get_photo_tip(), "");

    let photo = details(Some([-33.856_784, 151.215_297]));
    present(
        &open,
        &service,
        &|_| {},
        vec![frame(Some(photo.clone()), 2)],
    );
    assert_eq!(
        rows(window),
        [
            ("Camera".into(), "Example X100".into()),
            ("Taken".into(), "2024-05-17 09:05:03".into()),
        ]
    );
    assert!(window.get_photo_located());
    // The Exif button's tooltip: the summary, one line each.
    assert_eq!(
        window.get_photo_tip(),
        "Taken 2024-05-17 09:05:03\nExample X100"
    );
    assert_eq!(
        window.get_image_tip(),
        "4000 × 3000 pixels · Taken 2024-05-17 09:05:03"
    );
    window.set_photo_open(true);
    window.invoke_open_photo_map();
    assert_eq!(
        *requests.borrow(),
        ["https://www.google.com/maps?q=-33.856784,151.215297"]
    );
    // Escape hides the panel first; the viewer stays open.
    let mut escape = i_slint_core::input::KeyEvent::default();
    escape.text = slint::platform::Key::Escape.into();
    window.invoke_input_key(escape, false);
    assert!(!window.get_photo_open() && !open.closed.get());
    assert!(!close(&open));

    // Another photo keeps the panel open; an image without details closes it.
    window.set_photo_open(true);
    present(
        &open,
        &service,
        &|_| {},
        vec![frame(Some(details(None)), 3)],
    );
    assert!(window.get_photo_open() && !window.get_photo_located());
    window.invoke_open_photo_map();
    assert_eq!(requests.borrow().len(), 1, "no place, no map");
    present(&open, &service, &|_| {}, vec![frame(None, 4)]);
    assert!(!window.get_photo_open());
    assert_eq!(window.get_photo_fields().row_count(), 0);
    assert_eq!(window.get_photo_tip(), "");
    super::close(&open);
}

/// On a native window the wheel reaches the image's motion first
/// (`image_motion::route`); over the open panel it is left to the panel's rows.
#[test]
fn a_wheel_over_the_open_panel_is_left_to_its_rows() {
    use slint::winit_030::winit::{
        dpi::PhysicalPosition,
        event::{DeviceId, MouseScrollDelta, TouchPhase, WindowEvent},
    };
    let (_runtime, _manager, open, service) = image_presentation_tests::open();
    present(&open, &service, &|_| {}, vec![frame(None, 1)]);
    present(
        &open,
        &service,
        &|_| {},
        vec![frame(Some(details(None)), 2)],
    );
    let window = &open.window;
    window.set_photo_open(true);
    // Drawing builds the panel, which reports its size.
    image_presentation_tests::bitmap();
    assert!(window.get_photo_panel_shown());
    let (width, height) = (
        window.get_photo_panel_width(),
        window.get_photo_panel_height(),
    );
    assert!(width > 0.0 && height > 0.0, "{width} × {height}");
    let scale = window.window().scale_factor();
    let wheel_at = |x: f32, y: f32| {
        image_motion::bookkeeping(
            &open,
            &WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: PhysicalPosition::new((x * scale).into(), (y * scale).into()),
            },
        );
        image_motion::route(
            &open,
            &WindowEvent::MouseWheel {
                device_id: DeviceId::dummy(),
                delta: MouseScrollDelta::LineDelta(0.0, -1.0),
                phase: TouchPhase::Moved,
            },
            false,
        )
    };
    let margin = window.get_photo_panel_margin();
    let right = window.get_content_left() + window.get_content_width() - margin;
    let top = window.get_content_top() + margin;
    assert!(!wheel_at(right - width / 2.0, top + height / 2.0));
    // Beside the panel the image takes it.
    assert!(wheel_at(
        window.get_content_left() + 4.0,
        window.get_content_top() + window.get_content_height() - 4.0,
    ));
}
