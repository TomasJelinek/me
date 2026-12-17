//! Convert keyboard navigation into backend viewport movements.
use super::{OpenWindow, image_motion, raster_motion, raster_presentation};
use midnight_core::ViewerInput;
use slint::ComponentHandle as _;

/// A scroll key's distance (`midnight_ui_input::key_scroll`, which the file comparison
/// shares), in physical pixels.
pub(super) fn keyboard(action: &str, content_height: f32, scale: f32) -> Option<ViewerInput> {
    let (x, y) = midnight_ui_input::key_scroll(action, content_height)?;
    Some(ViewerInput::Scroll {
        x: x * scale,
        y: y * scale,
    })
}

/// Move the view by a scroll key's distance (`keyboard`, physical pixels) where the
/// window moves it itself: Some(handled), or None to send it to the worker as input.
/// A key glides over a tiled image, and a page key through the page in text, source,
/// Markdown and hex views as a wheel notch does, unless the system asks for less
/// motion; the arrow keys step text directly.
pub(super) fn route_key(open: &OpenWindow, action: &str, x: f32, y: f32) -> Option<bool> {
    let scale = open.window.window().scale_factor();
    let (x_logical, y_logical) = (x / scale, y / scale);
    let direct = image_motion::reduce_motion(open);
    if open.window.get_tiled() {
        return Some(image_motion::push(open, x_logical, y_logical, direct));
    }
    let text = !open.window.get_image_mode() && !open.window.get_web_mode();
    if text
        && matches!(action, "viewer.page-up" | "viewer.page-down")
        && raster_motion::push(open, x_logical, y_logical, direct)
    {
        return Some(true);
    }
    if !raster_motion::owns_raw(open)
        && open.window.get_retained_raster()
        && raster_presentation::push(open, x_logical, y_logical, true)
    {
        return Some(true);
    }
    text.then(|| raster_motion::admit_raw(open, x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_keys_move_one_physical_viewport_at_fractional_and_double_scale() {
        for (scale, expected) in [(0.5, 300.0), (1.0, 600.0), (1.25, 750.0), (2.0, 1200.0)] {
            for (action, direction) in [("viewer.page-down", 1.0), ("viewer.page-up", -1.0)] {
                let Some(ViewerInput::Scroll { x, y }) = keyboard(action, 600.0, scale) else {
                    panic!("page keys must scroll the viewport");
                };
                assert_eq!((x, y), (0.0, expected * direction), "{action} at {scale}");
            }
        }
    }

    #[test]
    fn arrow_keys_keep_their_logical_distance_on_scaled_displays() {
        for (action, expected) in [
            ("viewer.up", (0.0, -56.0)),
            ("viewer.down", (0.0, 56.0)),
            ("viewer.left", (-80.0, 0.0)),
            ("viewer.right", (80.0, 0.0)),
        ] {
            let Some(ViewerInput::Scroll { x, y }) = keyboard(action, 600.0, 2.0) else {
                panic!("arrow keys must scroll the viewport");
            };
            assert_eq!((x, y), expected);
        }
        assert!(keyboard("viewer.copy", 600.0, 2.0).is_none());
    }
}
