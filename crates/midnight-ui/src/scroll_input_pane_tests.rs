//! Regression through the real MainWindow, FilePane, presenter model and timer.
use super::*;
use crate::{Presenter, Theme};
use i_slint_core::{item_tree::ItemRc, items::Flickable, lengths::LogicalPoint};
use midnight_core::{DirectoryIndex, Entry, EntryId, EntryKind, Event, NavigationId, PaneId};
use slint::platform::{
    Platform, PlatformError, WindowAdapter,
    software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
};
use std::{cell::Cell, path::PathBuf, sync::Arc};

#[path = "scroll_input_fling_measure.rs"]
mod fling_measure;
#[path = "scroll_input_kinetic_tests.rs"]
mod kinetic_tests;
#[path = "scroll_input_reveal_tests.rs"]
mod reveal_tests;
#[path = "scroll_input_rows_tests.rs"]
mod rows_tests;
#[cfg(feature = "acceptance-seams")]
#[path = "scroll_input_seam_tests.rs"]
mod seam_tests;
#[path = "scroll_input_toolbar_tests.rs"]
mod toolbar_tests;

struct TestPlatform(Rc<MinimalSoftwareWindow>, Rc<Cell<Duration>>);

impl Platform for TestPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }

    fn duration_since_start(&self) -> Duration {
        self.1.get()
    }
}

struct Harness {
    window: MainWindow,
    native: Rc<MinimalSoftwareWindow>,
    time: Rc<Cell<Duration>>,
    presenter: Rc<RefCell<Presenter>>,
    state: Rc<RefCell<InputState>>,
    timer: Rc<slint::Timer>,
    auxiliary: RefCell<NativeScroll>,
    kinetic_shown: Cell<bool>,
    pixels: RefCell<Vec<slint::Rgb8Pixel>>,
    /// Frames are software-rendered into `pixels`; otherwise they only lay the window
    /// out, for tests that read geometry alone.
    render: bool,
    /// Frames also reach this fixture's observer (`input`). The acceptance seam's tests
    /// turn that off: their frames reach only the window's stored observer.
    fixture_frames: Cell<bool>,
}

impl Harness {
    fn draw(&self) {
        if !self.render {
            // What a frame instantiates (lazy repeaters and conditionals), unrendered.
            WindowInner::from_pub(self.window.window()).ensure_tree_instantiated();
            return;
        }
        let mut pixels = self.pixels.borrow_mut();
        self.native.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, 1340);
        });
    }

    fn advance(&self, frames: usize) {
        for _ in 0..frames {
            self.time.set(self.time.get() + Duration::from_millis(16));
            slint::platform::update_timers_and_animations();
            // Folder-size/metadata acknowledgements redraw visible rows. They
            // must not reveal an unchanged cursor or reset the scroll offset.
            crate::refresh(&self.window, &self.presenter.borrow());
            if self.fixture_frames.get() {
                self.input(WindowEvent::RedrawRequested);
            }
            self.draw();
        }
    }

    /// Bound the virtual frames needed for wheel motion to end and offsets to stabilize.
    fn settle(&self, max: usize) {
        // Longer than the panel list's idle interval (100 ms) before its row
        // alignment, so a settled offset has also finished aligning.
        const STABLE_FRAMES: usize = 12;
        let mut previous = (self.offset(0), self.offset(1));
        let mut stable = 0;
        for _ in 0..max {
            self.advance(1);
            let current = (self.offset(0), self.offset(1));
            let idle = !self.timer.running() && !self.window.get_scroll_interaction_active();
            stable = if idle && current == previous {
                stable + 1
            } else {
                0
            };
            if stable == STABLE_FRAMES {
                if self.window.get_left_view_mode() == 1 {
                    assert_eq!(self.window.get_left_list_content_y(), 0.0);
                }
                return;
            }
            previous = current;
        }
        panic!("panel scrolling did not settle within {max} frames");
    }

    /// The production order of the native hook: shared tracking, panel routing,
    /// then auxiliary routing and momentum.
    fn input(&self, event: WindowEvent) -> bool {
        let source = self
            .auxiliary
            .borrow_mut()
            .track(self.window.window(), &event);
        let replaced = observe(
            &self.window,
            &self.state,
            &self.timer,
            &event,
            source == midnight_ui_input::WheelSource::Touchpad,
        );
        let mut shown = self.kinetic_shown.get();
        let auxiliary = route_auxiliary(
            &self.window,
            &self.state,
            &self.auxiliary,
            &event,
            replaced,
            &mut shown,
        );
        self.kinetic_shown.set(shown);
        replaced || auxiliary
    }

    fn point(&self, x: f32, y: f32) {
        self.input(WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: PhysicalPosition::new(x.into(), y.into()),
        });
    }

    fn wheel(&self, lines: f32) -> bool {
        self.input(WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta: MouseScrollDelta::LineDelta(0.0, lines),
            phase: TouchPhase::Moved,
        })
    }

    fn offset(&self, pane: usize) -> f32 {
        if pane == 0 && self.window.get_left_view_mode() == 1 {
            return self.window.get_left_list_content_x();
        }
        let (x, y) = if pane == 0 {
            (
                self.window.get_left_list_left(),
                self.window.get_left_list_top(),
            )
        } else {
            (
                self.window.get_right_list_left(),
                self.window.get_right_list_top(),
            )
        };
        fn find(item: ItemRc, x: f32, y: f32) -> Option<f32> {
            if let Some(flickable) = item.downcast::<Flickable>() {
                let position = item.map_to_window(LogicalPoint::default());
                if (position.x - x).abs() < 1.0 && (position.y - y).abs() < 1.0 {
                    return Some(flickable.as_pin_ref().content_y().get());
                }
            }
            let mut child = item.first_child();
            while let Some(item) = child {
                child = item.next_sibling();
                if let Some(offset) = find(item, x, y) {
                    return Some(offset);
                }
            }
            None
        }
        find(
            ItemRc::new_root(WindowInner::from_pub(self.window.window()).component()),
            x,
            y,
        )
        .expect("real file-list Flickable")
    }
}

/// The viewers' notch distance at the default wheel setting (three lines per notch).
fn line_pixels() -> f32 {
    notch_pixels_for(WheelSetting::default(), 0.0)
}

/// What one notch moves in a list of `row` px rows: the whole rows nearest to the
/// viewers' notch distance, at least one.
fn notch(row: f32) -> f32 {
    (line_pixels() / row).round().max(1.0) * row
}

/// The panels in a 1340×820 window whose frames are software-rendered.
fn harness() -> Harness {
    harness_with(true)
}

/// [`harness`] whose frames only lay the window out: for tests that check scroll offsets,
/// not pixels.
fn layout_harness() -> Harness {
    harness_with(false)
}

fn harness_with(render: bool) -> Harness {
    harness_entries(render, true, || {
        (0..1000)
            .map(|id| {
                Entry::new(
                    EntryId(id),
                    PathBuf::from(format!("file-{id:04}.txt")),
                    EntryKind::File,
                )
            })
            .collect()
    })
}

/// Both panels list `entries`. `momentum` selects the Linux policy (the app adds
/// touchpad momentum) or the Windows and macOS one (the system delivers it).
fn harness_entries(render: bool, momentum: bool, entries: impl Fn() -> Arc<[Entry]>) -> Harness {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    let time = Rc::new(Cell::new(Duration::ZERO));
    slint::platform::set_platform(Box::new(TestPlatform(native.clone(), time.clone()))).unwrap();
    let window = MainWindow::new().unwrap();
    let presenter = Rc::new(RefCell::new(Presenter::new(
        PathBuf::from("left"),
        PathBuf::from("right"),
    )));
    crate::install(&window, presenter.clone(), Rc::new(|_| true));
    for pane in [PaneId::Left, PaneId::Right] {
        let entries = entries();
        let index = Arc::new(DirectoryIndex::from_entries(&entries));
        presenter.borrow_mut().apply(Event::ListingFinished {
            pane,
            navigation: NavigationId(1),
            entries,
            index,
        });
    }
    crate::refresh(&window, &presenter.borrow());
    window.show().unwrap();
    native.set_size(slint::PhysicalSize::new(1340, 820));
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::Resized {
            size: slint::LogicalSize::new(1340.0, 820.0),
        });
    let state = Rc::new(RefCell::new(InputState::default()));
    let timer = wheel_timer(&window, &state);
    let auxiliary = RefCell::new(NativeScroll::new(&window).synthesize_momentum(momentum));
    let h = Harness {
        window,
        native,
        time,
        presenter,
        state,
        timer,
        auxiliary,
        kinetic_shown: Cell::new(false),
        pixels: RefCell::new(vec![slint::Rgb8Pixel::default(); 1340 * 820]),
        render,
        fixture_frames: Cell::new(true),
    };
    h.draw();
    h
}

#[test]
fn real_file_panes_keep_fractional_wheel_positions_during_model_refresh() {
    let h = harness();
    let left_x = h.window.get_left_list_left() + 100.0;
    let list_y = h.window.get_left_list_top() + 100.0;
    h.point(left_x, list_y);
    assert!(h.wheel(-1.0), "the file list replaces discrete line input");
    h.point(left_x + 1.0, list_y + 1.0);
    assert!(
        h.timer.running(),
        "same-pane pointer jitter preserves a queued notch"
    );
    assert_eq!(
        h.offset(0),
        0.0,
        "a notch queues movement rather than jumping"
    );
    h.time.set(Duration::from_millis(16));
    slint::platform::update_timers_and_animations();
    assert_eq!(
        h.offset(0),
        0.0,
        "timer wakeups cannot spend unpresented wheel frames"
    );
    let mut previous = 0.0;
    let row = h.window.global::<Theme>().get_row_height();
    let mut drawn_inside = 0;
    for _ in 0..7 {
        h.advance(1);
        let offset = h.offset(0);
        // The glide leaves at once and eases out: the first presented frame, 32 ms after
        // the notch, moves about a third of it, and no frame moves all of it.
        assert!(
            offset < previous && offset > previous - 0.4 * notch(row),
            "fractional frame: {previous} -> {offset}"
        );
        assert!(
            h.window.get_scroll_interaction_active(),
            "drag targets track ongoing interpolation"
        );
        assert_eq!(h.offset(1), 0.0, "the other pane remains stationary");
        previous = offset;
        // Between row boundaries, a row boundary is drawn inside the list's top row band.
        let inside = (-offset).rem_euclid(row);
        if inside > 2.0 && inside < row - 2.0 {
            drawn_inside += 1;
            let x = (h.window.get_left_list_left() + 8.0) as usize;
            let top = h.window.get_left_list_top() as usize;
            let row = row as usize;
            let pixels = h.pixels.borrow();
            let first = pixels[(top + 1) * 1340 + x];
            assert!(
                (2..row).any(|y| pixels[(top + y) * 1340 + x] != first),
                "rendered row boundary must move through pixel positions inside a row"
            );
        }
    }
    assert!(drawn_inside > 0, "no frame stood between row boundaries");
    h.advance(6);
    // A notch moves the rows nearest to the line distance and lands on a row.
    assert!(
        (h.offset(0) + notch(row)).abs() < 0.01,
        "all wheel pixels delivered once"
    );
    assert!(!h.window.get_scroll_interaction_active());
    h.settle(40);
    assert!(
        (h.offset(0) + notch(row)).abs() < 0.01,
        "the notch rests on its row: {}",
        h.offset(0)
    );
    assert!(!h.timer.running(), "no perpetual animation timer");

    assert!(h.wheel(-1.0));
    h.point(h.window.get_right_list_left() + 100.0, list_y);
    assert!(
        !h.timer.running(),
        "cross-pane movement cancels before the next frame"
    );
    h.advance(1);
    assert!((h.offset(0) + notch(row)).abs() < 0.01);
    assert_eq!(
        h.offset(1),
        0.0,
        "an old notch cannot scroll a different pane"
    );
    h.point(left_x, list_y);

    // A reverse notch changes direction on the next frame, without draining
    // pending downward motion first, even while presenter refreshes continue.
    assert!(h.wheel(-3.0));
    h.advance(1);
    let down = h.offset(0);
    assert!(h.wheel(1.0));
    h.advance(1);
    assert!(h.offset(0) > down);
    h.input(WindowEvent::Focused(false));
    assert!(!h.timer.running());
    h.window.set_left_cursor(0);
    h.window.invoke_reveal_left();
    h.settle(30);
    assert_eq!(
        h.offset(0),
        0.0,
        "explicit cursor reveal cancels residual motion"
    );

    h.window.invoke_view_mode(0, 2);
    h.advance(1);
    h.point(left_x, h.window.get_left_list_top() + 100.0);
    assert!(h.wheel(-1.0));
    h.settle(60);
    assert!(
        h.offset(0) < -60.0,
        "a discrete thumbnail notch keeps the band-sized input policy"
    );
    h.window.invoke_view_mode(0, 0);
    h.window.invoke_reveal_left();
    h.settle(30);

    // Other scrollable controls keep native behavior. A popup covering the
    // list must never have its input transformed into delayed panel frames.
    h.point(5.0, 5.0);
    assert!(!h.wheel(-1.0));
    h.point(left_x, list_y);
    assert!(h.wheel(-1.0));
    h.window.invoke_show_options();
    h.advance(1);
    assert!(
        !h.timer.running(),
        "opening a popup cancels queued panel motion"
    );
    assert_eq!(h.offset(0), 0.0);
    assert!(
        !h.wheel(-1.0),
        "popup input remains native even above the list"
    );
}

#[test]
fn file_panel_scrollbar_wheel_releases_explicit_cursor_reveal_and_keeps_panel_policy() {
    let h = layout_harness();
    for (pane, side) in [(PaneId::Left, 0), (PaneId::Right, 1)] {
        let last = h.window.get_left_rows().row_count() - 1;
        h.presenter
            .borrow_mut()
            .select_row(pane, last, false, &|_| true);
        crate::refresh(&h.window, &h.presenter.borrow());
        let (left, top, width, height) = if side == 0 {
            h.window.invoke_reveal_left();
            (
                h.window.get_left_list_left(),
                h.window.get_left_list_top(),
                h.window.get_left_list_width(),
                h.window.get_left_list_height(),
            )
        } else {
            h.window.invoke_reveal_right();
            (
                h.window.get_right_list_left(),
                h.window.get_right_list_top(),
                h.window.get_right_list_width(),
                h.window.get_right_list_height(),
            )
        };
        h.advance(4);
        let initial = h.offset(side);
        let other = h.offset(1 - side);
        let row = h.window.global::<Theme>().get_row_height();
        assert!(
            initial < -1000.0,
            "fixture must explicitly reveal the final row"
        );
        h.point(left + width - 3.0, top + height / 2.0);
        assert!(
            h.wheel(1.0),
            "panel observer must retain scrollbar ownership"
        );
        let mut previous = initial;
        for _ in 0..13 {
            h.advance(1);
            let current = h.offset(side);
            // A notch lands on a row: from the cut bottom bound, its rows and
            // up to half a row more, a sixth of that at most per 16 ms frame.
            assert!(
                current > previous && current < previous + (notch(row) + row / 2.0) / 6.0,
                "scrollbar frame was lost to cursor-following or jumped: {previous} -> {current}"
            );
            assert_eq!(
                h.offset(1 - side),
                other,
                "other panel must stay stationary"
            );
            previous = current;
        }
        let landed = h.offset(side);
        assert!(
            (landed - initial - notch(row)).abs() <= row / 2.0 + 0.02
                && ((landed / row).round() * row - landed).abs() < 0.02,
            "a panel notch moves its rows and lands on a row: {initial} -> {landed}"
        );
        let selected = if side == 0 {
            h.window.get_left_cursor()
        } else {
            h.window.get_right_cursor()
        };
        assert_eq!(
            selected, last as i32,
            "wheel does not move the selected file"
        );
        h.settle(40);
        assert!(
            (h.offset(side) - landed).abs() < 0.02,
            "the scrollbar preserves the final pixel position"
        );
    }
}
