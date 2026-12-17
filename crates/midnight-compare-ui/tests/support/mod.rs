use slint::platform::{
    Platform, PlatformError, WindowAdapter, software_renderer::MinimalSoftwareWindow,
};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

pub struct TestPlatform(pub Rc<MinimalSoftwareWindow>);
impl Platform for TestPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

/// The line of the view on which a jump shows a difference or a byte region, a third down:
/// a third of the whole rows in the view (the comparison engine's `page_rows / 3`), at
/// scale 1 with the tests' 14 px text, whose rows are 23 px (font size × 1.6, rounded up).
/// The accessible text also reads out the row that the view's bottom edge cuts.
#[allow(dead_code)]
pub fn third_down(window: &midnight_compare_ui::ComparatorWindow) -> usize {
    const ROW: f32 = 23.0;
    (window.get_content_height() / ROW) as usize / 3
}

/// Pump Slint timers until `done`, failing with the comparator's visible state. The
/// deadline elapses only on failure; the status names the worker phase that is pending.
#[allow(dead_code)]
pub fn wait_for(
    window: &midnight_compare_ui::ComparatorWindow,
    what: &str,
    mut done: impl FnMut() -> bool,
) {
    let started = Instant::now();
    while !done() {
        if started.elapsed() > Duration::from_secs(30) {
            let text = window.get_accessible_text();
            panic!(
                "Comparator did not {what} within {:?}; status {:?}, fonts ready {}, \
                 choosing files {} ({:?}), first row {:?}",
                started.elapsed(),
                window.get_status().as_str(),
                window.get_fonts_ready(),
                window.get_choosing_files(),
                window.get_choice_message().as_str(),
                text.lines().next().unwrap_or(""),
            );
        }
        std::thread::sleep(Duration::from_millis(5));
        slint::platform::update_timers_and_animations();
    }
}
