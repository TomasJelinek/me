//! Finger motion over a Fluent scrollbar: the observer notifies the scrolled list of
//! each report (Fluent's own wheel handler omits it), and only while the pointer is on
//! the bar, although it looks the bar up once per pointer position.
use midnight_ui_input::{NativeScroll, WheelSource};
use slint::{
    ComponentHandle,
    platform::{
        Platform, PlatformError, WindowAdapter,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    },
    winit_030::winit::{
        dpi::PhysicalPosition,
        event::{DeviceId, MouseScrollDelta, TouchPhase, WindowEvent},
    },
};
use std::rc::Rc;

slint::slint! {
    import { ScrollView } from "std-widgets.slint";
    export component TouchpadWindow inherits Window {
        width: 300px; height: 200px;
        in-out property <int> scrolls;
        out property <length> offset: view.content-y;
        view := ScrollView {
            x: 0; y: 0; width: 200px; height: 200px;
            content-height: 1000px;
            scrolled => { root.scrolls += 1; }
        }
    }
}

struct TestPlatform;

impl Platform for TestPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
    }
}

fn pointer(x: f64) -> WindowEvent {
    WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(x, 100.0),
    }
}

fn finger(phase: TouchPhase) -> WindowEvent {
    WindowEvent::MouseWheel {
        device_id: DeviceId::dummy(),
        delta: MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -10.0)),
        phase,
    }
}

#[test]
fn finger_motion_notifies_the_list_under_a_scrollbar_only_while_on_the_bar() {
    slint::platform::set_platform(Box::new(TestPlatform)).unwrap();
    let window = TouchpadWindow::new().unwrap();
    window.show().unwrap();
    // The Linux policy, so that the observer delivers finger motion on every OS.
    let mut scroll = NativeScroll::new(&window).synthesize_momentum(true);
    let mut send = |event: WindowEvent| {
        let consumed = scroll.observe(window.window(), &event, None);
        (consumed, scroll.source())
    };
    // On the vertical bar, the right 14 px of the view.
    send(pointer(193.0));
    for phase in [TouchPhase::Started, TouchPhase::Moved, TouchPhase::Moved] {
        assert_eq!(send(finger(phase)), (true, WheelSource::Touchpad));
    }
    assert_eq!(window.get_scrolls(), 3, "one notification per report");
    let offset = window.get_offset();
    assert!(offset < 0.0, "the bar scrolled the view: {offset}");
    // Beside the view, the same gesture notifies no list.
    send(pointer(250.0));
    for _ in 0..2 {
        assert_eq!(
            send(finger(TouchPhase::Moved)),
            (true, WheelSource::Touchpad)
        );
    }
    assert_eq!(window.get_scrolls(), 3);
    assert_eq!(window.get_offset(), offset);
    // Back on the bar, it does again.
    send(pointer(193.0));
    send(finger(TouchPhase::Moved));
    assert_eq!(window.get_scrolls(), 4);
    send(finger(TouchPhase::Ended));
    window.hide().unwrap();
}
