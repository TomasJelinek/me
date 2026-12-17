//! Exercise the same pipes as the splash helper without needing a display.
use super::*;
use crate::startup_gate::Owner;

#[test]
fn splash_stays_visible_until_reveal_or_abort() {
    for reveal in [true, false] {
        let owner = Owner::new();
        let gate = owner.gate();
        let (mut from_parent, to_splash) = io::pipe().unwrap();
        let parent = std::thread::spawn(move || keep_visible(&gate, to_splash));
        let mut answer = [0];
        from_parent.read_exact(&mut answer).unwrap();
        assert_eq!(&answer, b"+");
        if reveal {
            owner.gate().reveal();
        }
        drop(owner);
        parent.join().unwrap().unwrap();
        assert_eq!(from_parent.read(&mut answer).unwrap(), 0);
    }
}

#[test]
fn helper_ready_after_reveal_gets_no_permission_to_show() {
    let owner = Owner::new();
    owner.gate().reveal();
    let mut response = Vec::new();
    keep_visible(&owner.gate(), &mut response).unwrap();
    assert!(response.is_empty());
}

#[test]
fn splash_stars_twinkle_and_stay_still_with_reduced_motion() {
    use slint::platform::{
        Platform, PlatformError, WindowAdapter,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    };
    use std::{cell::Cell, rc::Rc};

    struct TestDisplay(Rc<MinimalSoftwareWindow>, Rc<Cell<Duration>>);
    impl Platform for TestDisplay {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
            Ok(self.0.clone())
        }
        fn duration_since_start(&self) -> Duration {
            self.1.get()
        }
    }

    let native = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let clock = Rc::new(Cell::new(Duration::ZERO));
    slint::platform::set_platform(Box::new(TestDisplay(native.clone(), clock.clone()))).unwrap();
    let splash = StartupSplash::new().unwrap();
    splash.set_application_version(crate::application_version().into());
    native.set_size(slint::PhysicalSize::new(384, 144));
    splash.show().unwrap();
    let size = native.window().size();
    let render = |milliseconds| {
        clock.set(Duration::from_millis(milliseconds));
        slint::platform::update_timers_and_animations();
        native.window().request_redraw();
        let mut pixels =
            vec![slint::Rgb8Pixel::default(); size.width as usize * size.height as usize];
        native.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, size.width as usize);
        });
        pixels
    };
    let first = render(0);
    let later = render(600);
    assert!(first != later, "the splash must change while starting");
    // All three lines share this column beside the icon in the 384 × 144 test window.
    for row in 30..120 {
        let start = row * size.width as usize;
        let text = start + 132..start + 357;
        assert!(
            first[text.clone()] == later[text],
            "the splash text must stay still"
        );
    }

    splash.set_reduce_motion(true);
    assert!(
        render(900) == render(1500),
        "reduced motion must freeze the stars"
    );
}
