//! The viewer's tick: the work that has no completion event of its own. It acknowledges
//! layout geometry and detects canvas or DPI changes, takes a prepared batch whose wake
//! was lost, retries a document layout or position request that a full input queue
//! refused, advances image motion and requests its tiles, and presents the late font
//! catalog. It runs every 16 ms only while some of that work is pending: an idle viewer
//! stops it, and window events, delivered output, sent input and canvas size changes
//! start it again (`wake`). Until prepared output has once woken the event loop, the
//! tick is the only way it reaches the window (a window without an event-loop proxy,
//! as in the acceptance harness), so it keeps running.
use super::*;

const PERIOD: Duration = Duration::from_millis(16);

pub(super) fn install(open: &Rc<OpenWindow>, service: Service, copy: Rc<dyn Fn(String)>) {
    let weak = Rc::downgrade(open);
    open.timer.start(TimerMode::Repeated, PERIOD, move || {
        let Some(open) = weak.upgrade() else {
            return;
        };
        if open.closed.get() {
            return;
        }
        if open.layout.borrow().pending_ack {
            pixel_delivery::trace_phase(&open, 7); // Geometry tick awaiting a layout.
        }
        preferences::present_font_catalog(&open);
        image_motion::refresh_scale(&open);
        pump_geometry(&open);
        present_output(&open, &service, copy.as_ref());
        flush_document_layout(&open);
        image_motion::fallback(&open);
        flush_position(&open);
        if !pending(&open) {
            open.timer.stop();
            open.tick_idle.set(true);
        }
    });
    let weak = Rc::downgrade(open);
    open.window.on_geometry_changed(move || {
        if let Some(open) = weak.upgrade() {
            wake(&open);
        }
    });
}

/// Start the tick again if it stopped for want of work. A tick that something else
/// stopped (closing the viewer, or a test that drives the work itself) stays stopped.
pub(super) fn wake(open: &OpenWindow) {
    if open.tick_idle.get() && !open.closed.get() {
        open.tick_idle.set(false);
        open.timer.restart();
    }
}

/// Whether the tick still has work after running once.
fn pending(open: &OpenWindow) -> bool {
    if open.closed.get() {
        return false;
    }
    let layout_pending = open.layout.borrow().pending_ack;
    let document_layout_pending = open
        .document_layout
        .borrow()
        .is_some_and(|intent| intent.submitted_frame != Some(open.frame.get()));
    let image_pending = open.window.get_tiled() && {
        let camera = open.image_camera.borrow();
        camera.active() || camera.request_due()
    };
    layout_pending
        || !open.font_catalog_ready.get()
        || geometry_changed(open)
        || open
            .preparation
            .borrow()
            .as_ref()
            .is_some_and(|preparation| preparation.pending() || !preparation.wakes())
        || document_layout_pending
        || image_pending
        || open.text_position.borrow().has_unsent()
}

/// The canvas or its scale differs from the geometry the worker last accepted, as
/// `pump_geometry` measures it: a refused resize waits for the next tick.
fn geometry_changed(open: &OpenWindow) -> bool {
    let window = &open.window;
    let scale = window.window().scale_factor();
    let key = (
        physical_extent(window.get_content_width(), scale),
        physical_extent(window.get_content_height(), scale),
        scale.to_bits(),
    );
    key != open.last_geometry.get()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_presentation_tests::{self, advance_time};

    /// Run the timers once a tick period has passed.
    fn elapse() {
        advance_time(PERIOD + Duration::from_millis(1));
        slint::platform::update_timers_and_animations();
    }

    #[test]
    fn the_tick_stops_when_idle_and_input_or_output_starts_it_again() {
        let (_runtime, _manager, open, _service) = image_presentation_tests::open();
        open.font_catalog_ready.set(true);
        // Until prepared output has once woken the event loop, the tick is how it
        // reaches the window: it keeps running.
        for _ in 0..8 {
            elapse();
        }
        assert!(
            open.timer.running(),
            "a window no wake has reached keeps its tick"
        );
        // An opened viewer whose geometry the worker accepted, and whose wakes reach
        // the event loop, has nothing to poll.
        open.preparation
            .borrow()
            .as_ref()
            .expect("the viewer prepares its output")
            .set_woken();
        for _ in 0..8 {
            elapse();
        }
        assert!(
            !open.timer.running() && open.tick_idle.get(),
            "an idle viewer stops its tick"
        );
        // A position request the queue refuses is retried by the tick.
        *open.input.borrow_mut() = Rc::new(|_| false);
        let generation = open.frame_generation.get();
        let mut position = open.text_position.borrow_mut();
        assert!(position.frame(generation, [0; 2], [0.0; 2]));
        assert!(position.request(false, 0.5).is_some());
        drop(position);
        flush_position(&open);
        assert!(open.timer.running(), "the refused input starts the tick");
        elapse();
        assert!(
            open.timer.running(),
            "the refused position keeps it running"
        );
        *open.input.borrow_mut() = Rc::new(|_| true);
        elapse();
        elapse();
        assert!(
            !open.timer.running(),
            "the sent position leaves it idle again"
        );
        open.window.invoke_deliver_output();
        assert!(open.timer.running(), "delivered output starts it");
        // Closing stops it for good.
        crate::close(&open);
        wake(&open);
        assert!(!open.timer.running());
    }
}
