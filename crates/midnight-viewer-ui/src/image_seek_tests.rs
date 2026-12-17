//! A scrollbar target in a tiled image that waits for its tiles is a requested position:
//! the thumb shows it and the window reports it pending ("Loading requested position…")
//! until the tiles arrive, as a text view does; dropping the target clears both.
use super::image_presentation_tests::{self, present as present_outputs};
use super::*;

/// The sequence of the last camera the window asked the backend to paint.
fn last_pan(inputs: &RefCell<Vec<ViewerInput>>) -> Option<(u64, [f64; 2])> {
    let pan = inputs.borrow().iter().rev().find_map(|input| match input {
        ViewerInput::Image {
            input: ViewerImageInput::PanTo {
                sequence, origin, ..
            },
            ..
        } => Some((*sequence, *origin)),
        _ => None,
    });
    inputs.borrow_mut().clear();
    pan
}

#[test]
fn a_thumb_waiting_for_its_tiles_is_pending_until_they_arrive_or_it_is_dropped() {
    let (_runtime, manager, open, service) = image_presentation_tests::open();
    open.timer.stop();
    let inputs = Rc::new(RefCell::new(Vec::new()));
    let capture = inputs.clone();
    *open.input.borrow_mut() = Rc::new(move |input| {
        capture.borrow_mut().push(input);
        true
    });
    // 4000 × 3000 at actual pixels in a 400 × 240 view at y 512: tiles around it only.
    assert!(open.window.get_tiled());
    let shown = open.window.get_displayed_position();
    assert!(!open.window.get_position_pending());

    // The thumb goes to 90 %, which no retained tile covers: the view stays.
    image_motion::seek(&open, 1, 0.9);
    assert!(open.image_camera.borrow().waiting());
    assert_eq!(open.window.get_position(), 0.9);
    assert_eq!(open.window.get_displayed_position(), shown);
    assert!(
        open.window.get_position_pending(),
        "the view does not show the thumb's position yet"
    );

    // Dropping the target (a zoom, a press on the content) returns the thumb to the view.
    image_motion::stop(&open, false);
    assert!(!open.image_camera.borrow().waiting());
    assert_eq!(open.window.get_position(), shown);
    assert!(!open.window.get_position_pending());

    // Asked again, the backend's tiles for the target end the wait.
    inputs.borrow_mut().clear();
    image_motion::seek(&open, 1, 0.9);
    assert!(open.window.get_position_pending());
    let (sequence, target) = last_pan(&inputs).expect("the target is asked for");
    assert_eq!(target[1], (3000.0 - 240.0) * 0.9);
    let mut answer = image_presentation_tests::frame();
    answer.revision = 2;
    let info = answer.image.as_mut().unwrap();
    info.origin = target;
    info.pan_sequence = sequence;
    present_outputs(
        &open,
        &service,
        &|_| {},
        vec![ViewerOutput::Frame(Box::new(answer))],
    );
    assert!(!open.image_camera.borrow().waiting());
    assert_eq!(open.window.get_position(), 0.9);
    assert_eq!(open.window.get_displayed_position(), 0.9);
    assert!(!open.window.get_position_pending());
    manager.close_all();
}
