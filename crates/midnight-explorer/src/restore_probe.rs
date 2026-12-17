//! Opt-in QA measurement of how long the main window takes to show a frame after it
//! leaves the minimized state.
//!
//! With `MIDNIGHT_RESTORE_PROBE=1` the explorer prints one line to stderr for each
//! restore of its main window: the time from the first native event that finds the
//! window no longer minimized to the end of the first draw after it, and the draws the
//! window ran while it was minimized. Without the variable nothing is measured. A draw
//! is the UI thread's handling of `RedrawRequested`, which Slint renders and presents
//! synchronously; it ends at the next callback of the explorer's application handler
//! (`native_events`), which sees every event before Slint. The probe changes no
//! dispatch and keeps the user's preferences, so combine it with
//! `MIDNIGHT_IDLE_WAKEUP_PROBE` for in-memory default preferences.
//! docs/developer/window-restore.md describes the measurement.
use std::{
    fmt,
    time::{Duration, Instant},
};

#[cfg(all(test, windows))]
#[path = "restore_native_tests.rs"]
mod native_tests;

pub(crate) const VARIABLE: &str = "MIDNIGHT_RESTORE_PROBE";

pub(crate) fn from_env() -> Option<Probe> {
    (std::env::var_os(VARIABLE)?.to_str()? == "1")
        .then(|| Probe::new(|restore| eprintln!("restore_probe: {restore}")))
}

/// One restore of the main window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Restore {
    /// From the first native event of the restored window to the end of its first draw.
    pub(crate) first_frame: Duration,
    /// That first draw alone.
    pub(crate) draw: Duration,
    /// How long the window was minimized.
    pub(crate) minimized: Duration,
    /// Draws while the window was minimized: none, or one for a redraw request that a
    /// minimized window answers without rendering.
    pub(crate) minimized_draws: u32,
    pub(crate) longest_minimized_draw: Duration,
    pub(crate) minimized_draw_total: Duration,
}

impl fmt::Display for Restore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "first_frame_ms={:.1} draw_ms={:.1} minimized_s={:.1} draws_while_minimized={} \
             longest_minimized_draw_ms={:.1} minimized_draw_total_ms={:.1}",
            ms(self.first_frame),
            ms(self.draw),
            self.minimized.as_secs_f64(),
            self.minimized_draws,
            ms(self.longest_minimized_draw),
            ms(self.minimized_draw_total),
        )
    }
}

pub(crate) struct Probe {
    minimized: Option<Minimized>,
    /// The window left the minimized state at this instant; no draw has ended since.
    restored: Option<(Instant, Minimized)>,
    /// A draw of the main window began here and has not ended yet.
    drawing: Option<Instant>,
    report: Box<dyn FnMut(Restore)>,
}

#[derive(Clone, Copy)]
struct Minimized {
    since: Instant,
    draws: u32,
    longest: Duration,
    total: Duration,
}

impl Probe {
    pub(crate) fn new(report: impl FnMut(Restore) + 'static) -> Self {
        Self {
            minimized: None,
            restored: None,
            drawing: None,
            report: Box::new(report),
        }
    }

    /// A native event of the main window at `now`, before Slint handles it: whether winit
    /// reports the window minimized, and whether the event is a draw.
    pub(crate) fn main_event(&mut self, now: Instant, minimized: Option<bool>, redraw: bool) {
        self.callback(now);
        match (minimized, self.minimized) {
            (Some(true), None) => {
                self.restored = None;
                self.minimized = Some(Minimized {
                    since: now,
                    draws: 0,
                    longest: Duration::ZERO,
                    total: Duration::ZERO,
                });
            }
            (Some(false), Some(state)) => {
                self.minimized = None;
                self.restored = Some((now, state));
            }
            _ => {}
        }
        if redraw {
            self.drawing = Some(now);
        }
    }

    /// Any callback of the application handler at `now`: a draw that began has ended.
    pub(crate) fn callback(&mut self, now: Instant) {
        let Some(began) = self.drawing.take() else {
            return;
        };
        let took = now.saturating_duration_since(began);
        if let Some(state) = &mut self.minimized {
            state.draws += 1;
            state.longest = state.longest.max(took);
            state.total += took;
        } else if let Some((restored, state)) = self.restored.take() {
            (self.report)(Restore {
                first_frame: now.saturating_duration_since(restored),
                draw: took,
                minimized: restored.saturating_duration_since(state.since),
                minimized_draws: state.draws,
                longest_minimized_draw: state.longest,
                minimized_draw_total: state.total,
            });
        }
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    fn probe() -> (Probe, Rc<RefCell<Vec<Restore>>>) {
        let reports = Rc::new(RefCell::new(Vec::new()));
        let sink = reports.clone();
        (
            Probe::new(move |restore| sink.borrow_mut().push(restore)),
            reports,
        )
    }

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn a_restore_is_reported_at_the_end_of_its_first_draw_with_the_minimized_draws() {
        let (mut probe, reports) = probe();
        let start = Instant::now();
        let at = |ms: u32| start + MS * ms;
        // A shown window draws: nothing is reported.
        probe.main_event(at(0), Some(false), true);
        probe.callback(at(5));
        probe.main_event(at(100), Some(true), false);
        // Two draws while minimized, 3 ms and 1 ms long; a callback without a draw.
        probe.main_event(at(110), Some(true), true);
        probe.callback(at(113));
        probe.callback(at(150));
        probe.main_event(at(200), Some(true), true);
        probe.main_event(at(201), Some(true), false);
        assert!(reports.borrow().is_empty());
        // The restore's resize, other events, then its first draw.
        probe.main_event(at(1100), Some(false), false);
        probe.callback(at(1102));
        probe.main_event(at(1104), Some(false), true);
        probe.callback(at(1110));
        // Later draws are not restores.
        probe.main_event(at(1200), Some(false), true);
        probe.callback(at(1210));
        assert_eq!(
            *reports.borrow(),
            [Restore {
                first_frame: MS * 10,
                draw: MS * 6,
                minimized: MS * 1000,
                minimized_draws: 2,
                longest_minimized_draw: MS * 3,
                minimized_draw_total: MS * 4,
            }]
        );
        assert_eq!(
            reports.borrow()[0].to_string(),
            "first_frame_ms=10.0 draw_ms=6.0 minimized_s=1.0 draws_while_minimized=2 \
             longest_minimized_draw_ms=3.0 minimized_draw_total_ms=4.0"
        );
    }

    #[test]
    fn an_unknown_state_neither_starts_nor_ends_a_minimized_period() {
        let (mut probe, reports) = probe();
        let start = Instant::now();
        let at = |ms: u32| start + MS * ms;
        // Platforms that cannot tell (Wayland) never report a restore.
        probe.main_event(at(0), None, true);
        probe.callback(at(1));
        probe.main_event(at(2), Some(true), false);
        probe.main_event(at(3), None, true);
        probe.callback(at(4));
        assert!(reports.borrow().is_empty());
        // Minimized again before a draw: the restore without a frame is dropped.
        probe.main_event(at(5), Some(false), false);
        probe.main_event(at(6), Some(true), false);
        probe.main_event(at(7), Some(false), true);
        probe.callback(at(9));
        // Only the second minimized period, without draws, is reported.
        let reports = reports.borrow();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].first_frame, MS * 2);
        assert_eq!(reports[0].minimized, MS);
        assert_eq!(reports[0].minimized_draws, 0);
    }
}
