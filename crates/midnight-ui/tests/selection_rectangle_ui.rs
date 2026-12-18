//! Actual child-first mouse input through the installed bridge and virtualized panels.
#[path = "support/selection.rs"]
mod selection;
use crate::support::ui;
use midnight_core::*;
use midnight_ui::{Presenter, SelectionRectangle, install, refresh};
use slint::{
    ComponentHandle, Model,
    platform::{Key, PointerEventButton, WindowEvent},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

struct Harness {
    ui: ui::TestUi,
    presenter: Rc<RefCell<Presenter>>,
    commands: Rc<RefCell<Vec<Command>>>,
    refuse: Rc<Cell<bool>>,
    navigation: NavigationId,
}
impl Harness {
    fn new(count: usize) -> Self {
        Self::with_ui(count, ui::TestUi::new())
    }
    /// The 30 ms repeated rectangle timer (src/selection_bridge.rs) follows `clock`.
    fn with_clock(count: usize) -> (Self, Rc<Cell<std::time::Duration>>) {
        let (ui, clock) = ui::TestUi::with_virtual_clock();
        (Self::with_ui(count, ui), clock)
    }
    fn with_ui(count: usize, ui: ui::TestUi) -> Self {
        let root = std::env::temp_dir().join("selection 文档");
        let presenter = Rc::new(RefCell::new(Presenter::new(
            root.clone(),
            root.join("right"),
        )));
        let commands = Rc::new(RefCell::new(Vec::new()));
        let sent = commands.clone();
        let refuse = Rc::new(Cell::new(false));
        let denied = refuse.clone();
        install(
            &ui.window,
            presenter.clone(),
            Rc::new(move |command| {
                if denied.get()
                    && matches!(
                        command,
                        Command::Selection(_) | Command::ArchiveSelect { .. }
                    )
                {
                    return false;
                }
                sent.borrow_mut().push(command);
                true
            }),
        );
        let navigation = commands
            .borrow()
            .iter()
            .find_map(|command| match command {
                Command::Navigate {
                    pane: PaneId::Left,
                    navigation,
                    ..
                } => Some(*navigation),
                _ => None,
            })
            .unwrap();
        let entries: Arc<[Entry]> = (0..count)
            .map(|row| {
                Entry::new(
                    EntryId(100 + row as u64 * 17),
                    root.join(format!("é{row}.txt")),
                    EntryKind::File,
                )
            })
            .collect::<Vec<_>>()
            .into();
        let send = commands.clone();
        presenter.borrow_mut().apply_with_sender(
            Event::ListingFinished {
                pane: PaneId::Left,
                navigation,
                index: Arc::new(DirectoryIndex::from_entries(&entries)),
                entries,
            },
            &|command| {
                send.borrow_mut().push(command);
                true
            },
        );
        selection::acknowledge(&presenter, &commands, PaneId::Left, &[]);
        commands.borrow_mut().clear();
        let mut harness = Self {
            ui,
            presenter,
            commands,
            refuse,
            navigation,
        };
        harness.draw();
        harness
    }
    fn draw(&mut self) {
        refresh(&self.ui.window, &self.presenter.borrow());
        self.ui.draw();
    }
    fn pointer(&self, x: f32, y: f32, kind: i32) {
        let position = slint::LogicalPosition::new(x, y);
        self.ui.window.window().dispatch_event(match kind {
            0 => WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            },
            2 => WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            },
            _ => WindowEvent::PointerMoved { position },
        });
    }
    fn start(&self) -> (f32, f32) {
        let x =
            self.ui.window.get_left_list_left() + self.ui.window.get_left_list_grid_width() + 5.0;
        let y = self.ui.window.get_left_list_top() + self.ui.window.get_left_list_height() - 35.0;
        self.pointer(x, y, 1);
        self.pointer(x, y, 0);
        assert_eq!(
            self.ui.window.global::<SelectionRectangle>().get_pane(),
            0,
            "empty gutter starts the gesture"
        );
        (x, y)
    }
    fn top(&self) -> (f32, f32) {
        (
            self.ui.window.get_left_list_left() + 1.0,
            self.ui.window.get_left_list_top() + 1.0,
        )
    }
    fn flags(&self) -> Vec<bool> {
        let rows = self.ui.window.get_left_rows();
        (1..rows.row_count())
            .map(|row| rows.row_data(row).unwrap().selected)
            .collect()
    }
    fn range_request(&self) -> SelectionRequest {
        self.commands
            .borrow()
            .iter()
            .find_map(|command| match command {
                Command::Selection(request) => Some(request.clone()),
                _ => None,
            })
            .unwrap()
    }
}

#[test]
fn empty_gutter_selects_every_layout_with_immediate_preview_and_one_backend_commit() {
    let mut h = Harness::new(5);
    for mode in [0, 1, 2] {
        h.ui.window.invoke_view_mode(0, mode);
        h.draw();
        assert_eq!(h.ui.window.get_left_view_mode(), mode);
        h.start();
        let (x, y) = h.top();
        h.pointer(x, y, 1);
        assert!(h.ui.window.global::<SelectionRectangle>().get_active());
        assert_eq!(h.flags(), vec![true; 5]);
        assert!(
            h.commands
                .borrow()
                .iter()
                .all(|command| !matches!(command, Command::Selection(_))),
            "preview must not flood the backend"
        );
        h.pointer(x, y, 2);
        let requests: Vec<_> = h
            .commands
            .borrow()
            .iter()
            .filter_map(|command| match command {
                Command::Selection(request) => Some(request.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(requests.len(), 1);
        let SelectionAction::Ranges {
            ranges,
            mode: action_mode,
        } = &requests[0].action
        else {
            panic!()
        };
        assert_eq!(*action_mode, SelectionMode::Replace);
        assert_eq!(ranges.spans(), &[SelectionSpan { first: 0, last: 4 }]);
        selection::acknowledge(&h.presenter, &h.commands, PaneId::Left, &[]);
        h.draw();
    }
}

#[test]
fn escape_focus_loss_and_refused_release_remove_preview_without_phantom_selection() {
    let mut h = Harness::new(5);
    for focus_loss in [false, true] {
        h.start();
        let (x, y) = h.top();
        h.pointer(x, y, 1);
        h.ui.window.window().dispatch_event(if focus_loss {
            WindowEvent::WindowActiveChanged(false)
        } else {
            WindowEvent::KeyPressed {
                text: Key::Escape.into(),
            }
        });
        assert_eq!(h.ui.window.global::<SelectionRectangle>().get_pane(), -1);
        assert_eq!(h.flags(), vec![false; 5]);
        h.pointer(x, y, 2);
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
    }
    h.start();
    let (x, y) = h.top();
    h.pointer(x, y, 1);
    h.refuse.set(true);
    h.pointer(x, y, 2);
    assert_eq!(h.flags(), vec![false; 5]);
    assert!(
        h.commands
            .borrow()
            .iter()
            .all(|command| !matches!(command, Command::Selection(_)))
    );
    assert!(h.ui.window.get_left_error().contains("queue is busy"));
    h.draw();
}

#[test]
fn long_details_view_starts_in_gutter_autoscrolls_and_reaches_offscreen_rows() {
    let (mut h, clock) = Harness::with_clock(500);
    let (x, _) = h.start();
    let y = h.ui.window.get_left_list_top() + h.ui.window.get_left_list_height() - 1.0;
    h.pointer(h.ui.window.get_left_list_left() + 1.0, y, 1);
    for _ in 0..12 {
        // One period of the repeated 30 ms autoscroll timer per frame.
        ui::advance(&clock, std::time::Duration::from_millis(35));
        h.ui.draw();
    }
    assert!(h.ui.window.get_left_list_content_y() < -100.0);
    h.pointer(x - h.ui.window.get_left_list_grid_width(), y, 2);
    let request = h
        .commands
        .borrow()
        .iter()
        .find_map(|command| match command {
            Command::Selection(request) => Some(request.clone()),
            _ => None,
        })
        .unwrap();
    let SelectionAction::Ranges { ranges, .. } = request.action else {
        panic!()
    };
    assert!(
        ranges.spans().last().unwrap().last > h.ui.window.get_left_view_rows() as usize,
        "rectangle must include newly reached offscreen cells"
    );
    selection::acknowledge(&h.presenter, &h.commands, PaneId::Left, &[]);
    h.draw();
    let before = h.ui.window.get_left_list_content_y();
    let bar_x = h.ui.window.get_left_list_left() + h.ui.window.get_left_list_width() - 7.0;
    let bar_y = h.ui.window.get_left_list_top() + h.ui.window.get_left_list_height() * 0.8;
    h.pointer(bar_x, bar_y, 1);
    h.pointer(bar_x, bar_y, 0);
    h.pointer(bar_x, bar_y + 20.0, 1);
    h.pointer(bar_x, bar_y + 20.0, 2);
    assert_eq!(h.ui.window.global::<SelectionRectangle>().get_pane(), -1);
    assert_ne!(
        h.ui.window.get_left_list_content_y(),
        before,
        "reserved scrollbar must still scroll independently"
    );
    assert!(
        h.commands
            .borrow()
            .iter()
            .all(|command| !matches!(command, Command::Selection(_)))
    );
}

#[test]
fn cancellation_during_presenter_borrow_defers_repaint_without_reentrant_borrow() {
    let (h, clock) = Harness::with_clock(5);
    h.start();
    let (x, y) = h.top();
    h.pointer(x, y, 1);
    let borrowed = h.presenter.borrow_mut();
    assert!(h.ui.window.global::<SelectionRectangle>().invoke_cancel());
    drop(borrowed);
    assert_eq!(h.flags(), vec![false; 5]);
    // The deferred repaint runs on the next 30 ms timer period.
    ui::advance(&clock, std::time::Duration::from_millis(35));
    assert_eq!(h.ui.window.global::<SelectionRectangle>().get_pane(), -1);
    assert!(
        h.commands
            .borrow()
            .iter()
            .all(|command| !matches!(command, Command::Selection(_)))
    );
}

#[test]
fn captured_ctrl_shift_modifiers_survive_release_before_mouse_up() {
    let mut h = Harness::new(5);
    for (control, shift, expected_mode) in [
        (false, true, SelectionMode::Add),
        (true, false, SelectionMode::Toggle),
        (true, true, SelectionMode::Add),
    ] {
        for (enabled, key) in [(control, Key::Control), (shift, Key::Shift)] {
            if enabled {
                h.ui.window
                    .window()
                    .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
            }
        }
        h.start();
        let (x, y) = h.top();
        h.pointer(x, y, 1);
        for (enabled, key) in [(control, Key::Control), (shift, Key::Shift)] {
            if enabled {
                h.ui.window
                    .window()
                    .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
            }
        }
        h.pointer(x, y, 2);
        let request = h.range_request();
        let SelectionAction::Ranges { mode, .. } = request.action else {
            panic!()
        };
        assert_eq!(mode, expected_mode);
        assert_eq!(h.flags(), vec![expected_mode != SelectionMode::Toggle; 5]);
        let paths: Vec<_> = if expected_mode == SelectionMode::Add {
            request.view.unwrap().by_path.keys().cloned().collect()
        } else {
            vec![]
        };
        selection::acknowledge(
            &h.presenter,
            &h.commands,
            PaneId::Left,
            &paths.iter().map(|p| p.as_path()).collect::<Vec<_>>(),
        );
        h.draw();
    }
}

#[derive(Debug)]
struct ArchiveFixture;
impl ArchiveMount for ArchiveFixture {
    fn id(&self) -> u64 {
        77
    }
    fn list(&self, _: u64, _: &Cancellation) -> Result<Vec<ArchiveNode>, FsError> {
        panic!("UI listed archive")
    }
    fn read(&self, _: u64, _: u64, _: u32, _: &Cancellation) -> Result<Vec<u8>, FsError> {
        panic!("UI read archive")
    }
    fn validate(&self) -> Result<(), FsError> {
        panic!("UI validated archive")
    }
}

#[test]
fn archive_thumbnail_rectangle_keeps_disjoint_opaque_ids_and_preview_until_ack() {
    let mut h = Harness::new(5);
    let entries: Arc<[Entry]> = (0..5)
        .map(|row| {
            Entry::from_archive(ArchiveNode {
                modified: None,
                id: VirtualEntryId {
                    mount: 77,
                    entry: 100 + row * 17,
                },
                parent: 1,
                raw_name: vec![0xff, row as u8].into(),
                display_name: "same 文档".into(),
                kind: EntryKind::File,
                size: Some(row),
                readable: true,
                unix_mode: None,
                windows_attributes: None,
                access: Default::default(),
            })
        })
        .collect::<Vec<_>>()
        .into();
    h.presenter.borrow_mut().apply(Event::ArchiveListed {
        pane: PaneId::Left,
        navigation: h.navigation,
        result: Ok(ArchiveListing {
            location: ArchiveLocation {
                mount: Some(Arc::new(ArchiveFixture)),
                directory: 1,
                address: ArchiveAddress {
                    nested: Vec::new(),
                    format: None,
                    provider: "test-archive".into(),
                    container: std::env::temp_dir().join("文档.zip"),
                    source_version: vec![1],
                    components: vec![],
                },
                trail: vec![(1, "文档.zip".into())],
            },
            index: Arc::new(DirectoryIndex::from_entries(&entries)),
            entries,
        }),
    });
    h.ui.window.invoke_view_mode(0, 2);
    h.draw();
    assert_eq!(h.ui.window.get_left_view_mode(), 2);
    let columns = h.ui.window.get_left_view_columns();
    assert!(columns >= 3);
    let cell = h.ui.window.get_left_list_grid_width() / columns as f32;
    let left = h.ui.window.get_left_list_left();
    let top = h.ui.window.get_left_list_top();
    let height = h.ui.window.get_left_view_row_height();
    let (sx, sy) = (left + 2.5 * cell, top + 1.5 * height);
    h.pointer(sx, sy, 1);
    h.pointer(sx, sy, 0);
    assert_eq!(h.ui.window.global::<SelectionRectangle>().get_pane(), 0);
    let (x, y) = (left + 1.5 * cell, top + 0.5 * height);
    h.pointer(x, y, 1);
    assert_eq!(h.flags(), vec![true, true, false, false, true]);
    h.pointer(x, y, 2);
    assert_eq!(h.flags(), vec![true, true, false, false, true]);
    let command = h.commands.borrow_mut().pop().unwrap();
    let Command::ArchiveSelect {
        revision,
        view,
        action,
        ..
    } = command
    else {
        panic!()
    };
    assert!(view.by_path.is_empty());
    let ArchiveSelectionAction::Ranges { ranges, mode } = action else {
        panic!()
    };
    assert_eq!(mode, SelectionMode::Replace);
    assert_eq!(
        ranges.spans(),
        &[
            SelectionSpan { first: 0, last: 1 },
            SelectionSpan { first: 4, last: 4 }
        ]
    );
    let mut totals = ArchiveSelectionTotals::default();
    for size in [0, 1, 4] {
        totals.change(EntryKind::File, Some(size), true);
    }
    h.presenter.borrow_mut().apply(Event::ArchiveSelection {
        pane: PaneId::Left,
        navigation: h.navigation,
        revision,
        view,
        result: Ok(ArchiveSelectionResult {
            selected: Arc::new(
                [EntryId(100), EntryId(117), EntryId(168)]
                    .into_iter()
                    .collect(),
            ),
            totals,
        }),
    });
    h.draw();
    assert_eq!(h.flags(), vec![true, true, false, false, true]);
}

#[test]
fn logical_gutter_and_grid_math_survive_density_font_and_window_changes() {
    let mut h = Harness::new(5);
    for (width, height, font) in [(1340, 820, 11), (900, 640, 20), (780, 550, 20)] {
        h.ui.resize(width, height);
        h.ui.window.invoke_font_options_changed(0, font, font, 1);
        for density in [0, 1] {
            h.ui.window
                .invoke_preferences_changed(h.ui.window.get_theme_index(), density, 1);
            for mode in [0, 1, 2] {
                h.ui.window.invoke_view_mode(0, mode);
                h.draw();
                assert_eq!(h.ui.window.get_left_view_mode(), mode);
                assert_eq!(h.ui.window.get_density_index(), density);
                assert_eq!(h.ui.window.get_desktop_font_size(), font);
                let grid = h.ui.window.get_left_list_grid_width();
                let gutter = h.ui.window.get_left_list_width() - grid;
                if mode == 1 {
                    // Brief leaves spare space after the last column.
                    assert!(grid > 0.0 && gutter >= 24.0 - 0.02);
                } else {
                    assert!((gutter - 24.0).abs() < 0.02);
                }
                h.start();
                let (x, y) = h.top();
                h.pointer(x, y, 1);
                h.pointer(x, y, 2);
                let request = h.range_request();
                let SelectionAction::Ranges { ranges, .. } = request.action else {
                    panic!()
                };
                assert_eq!(ranges.source_len(), 5);
                selection::acknowledge(&h.presenter, &h.commands, PaneId::Left, &[]);
            }
        }
    }
}

#[test]
fn navigation_during_drag_rejects_late_release_without_a_selection_command() {
    let mut h = Harness::new(5);
    h.start();
    let (x, y) = h.top();
    h.pointer(x, y, 1);
    h.ui.window.invoke_navigate(
        0,
        std::env::temp_dir()
            .join("new source")
            .to_string_lossy()
            .as_ref()
            .into(),
    );
    h.draw();
    h.pointer(x, y, 2);
    assert_eq!(h.ui.window.global::<SelectionRectangle>().get_pane(), -1);
    assert!(h.commands.borrow().iter().all(|command| !matches!(
        command,
        Command::Selection(SelectionRequest {
            action: SelectionAction::Ranges { .. },
            ..
        })
    )));
}

#[test]
fn brief_rectangle_uses_the_scrolled_column_and_screen_position() {
    let mut h = Harness::new(200);
    h.ui.resize(800, 820);
    h.ui.window.invoke_view_mode(0, 1);
    h.draw();
    let window = &h.ui.window;
    let left = window.get_left_list_left();
    let top = window.get_left_list_top();
    let panel = window.get_left_list_width();
    let grid = window.get_left_list_grid_width();
    assert!(grid > panel);
    let bar = top + window.get_left_list_height() + 7.0;
    h.pointer(left + 40.0, bar, 1);
    h.pointer(left + 40.0, bar, 0);
    h.pointer(left + panel - 20.0, bar, 1);
    h.pointer(left + panel - 20.0, bar, 2);
    h.ui.draw();

    let window = &h.ui.window;
    let offset = window.get_left_list_content_x();
    assert!(offset < 0.0 && grid + offset <= panel);
    let first = ((window.get_left_view_columns() - 1) * window.get_left_view_rows()) as usize;
    let height = window.get_left_view_row_height();
    let right = left + grid + offset;
    h.pointer(right + 5.0, top + 4.5 * height, 1);
    h.pointer(right + 5.0, top + 4.5 * height, 0);
    h.pointer(right - 35.0, top + 1.5 * height, 1);
    let outline = window.global::<SelectionRectangle>();
    assert!(outline.get_active());
    assert!((outline.get_left() - (right - 35.0)).abs() < 0.1);
    h.pointer(right - 35.0, top + 1.5 * height, 2);
    let SelectionAction::Ranges { ranges, .. } = h.range_request().action else {
        panic!()
    };
    assert_eq!(
        ranges.spans(),
        &[SelectionSpan {
            first,
            last: first + 3
        }]
    );
}

#[test]
fn brief_partial_columns_produce_disjoint_ranges_through_actual_cells() {
    let mut h = Harness::new(100);
    h.ui.window.invoke_view_mode(0, 1);
    h.draw();
    assert_eq!(h.ui.window.get_left_view_mode(), 1);
    let rows = h.ui.window.get_left_view_rows() as usize;
    let columns = h.ui.window.get_left_view_columns() as usize;
    assert!(columns >= 3);
    let first = (columns - 2) * rows;
    assert!(rows > 5);
    let left = h.ui.window.get_left_list_left();
    let top = h.ui.window.get_left_list_top();
    let width = h.ui.window.get_left_list_grid_width();
    let height = h.ui.window.get_left_view_row_height();
    let (sx, sy) = (left + width + 5.0, top + 4.5 * height);
    h.pointer(sx, sy, 1);
    h.pointer(sx, sy, 0);
    assert_eq!(h.ui.window.global::<SelectionRectangle>().get_pane(), 0);
    let (x, y) = (
        left + width * (1.0 - 1.5 / columns as f32),
        top + 1.5 * height,
    );
    h.pointer(x, y, 1);
    h.pointer(x, y, 2);
    let request = h.range_request();
    let SelectionAction::Ranges { ranges, .. } = request.action else {
        panic!()
    };
    assert_eq!(
        ranges.spans(),
        &[
            SelectionSpan {
                first,
                last: first + 3
            },
            SelectionSpan {
                first: first + rows,
                last: first + rows + 3
            }
        ]
    );
    assert!(h.flags()[first]);
    assert!(!h.flags()[first + 4]);
}

#[test]
fn live_rectangle_row_and_details_notifications_release_presenter_borrows() {
    use i_slint_core::model::{ModelChangeListener, ModelChangeListenerBox};
    use std::pin::Pin;

    struct BorrowProbe {
        presenter: Rc<RefCell<Presenter>>,
        calls: Cell<usize>,
    }
    impl BorrowProbe {
        fn changed(&self) {
            assert!(
                self.presenter.try_borrow_mut().is_ok(),
                "notification holds presenter borrow"
            );
            self.calls.set(self.calls.get() + 1);
        }
    }
    impl ModelChangeListener for BorrowProbe {
        fn row_changed(self: Pin<&Self>, _: usize) {
            self.changed();
        }
        fn row_added(self: Pin<&Self>, _: usize, _: usize) {
            self.changed();
        }
        fn row_removed(self: Pin<&Self>, _: usize, _: usize) {
            self.changed();
        }
        fn reset(self: Pin<&Self>) {
            self.changed();
        }
    }

    let h = Harness::new(5);
    h.start();
    let rows = h.ui.window.get_left_rows();
    let row_probe = ModelChangeListenerBox::new(BorrowProbe {
        presenter: h.presenter.clone(),
        calls: Cell::new(0),
    });
    rows.model_tracker()
        .attach_peer(row_probe.as_ref().model_peer());
    let (x, y) = h.top();
    h.pointer(x, y, 1);
    assert!(row_probe.calls.get() > 0);
    assert!(h.ui.window.global::<SelectionRectangle>().get_active());

    // Retain the live projection's identities while forcing a status repaint.
    // Its notification must be allowed to synchronously cancel or edit state.
    let details = h.ui.window.get_left_details();
    let values: Vec<_> = (0..details.row_count())
        .map(|index| {
            let mut row = details.row_data(index).unwrap();
            row.value = "Previous status".into();
            row
        })
        .collect();
    assert!(!values.is_empty());
    let details = Rc::new(slint::VecModel::from(values));
    h.ui.window.set_left_details(details.clone().into());
    let detail_probe = ModelChangeListenerBox::new(BorrowProbe {
        presenter: h.presenter.clone(),
        calls: Cell::new(0),
    });
    details
        .model_tracker()
        .attach_peer(detail_probe.as_ref().model_peer());
    h.pointer(x + 1.0, y, 1);
    assert!(detail_probe.calls.get() > 0);
    assert_eq!(details.row_data(0).unwrap().value, "Updating selection…");
    // Detach observers before the unrelated full-window close refresh.
    drop(detail_probe);
    drop(row_probe);
    assert!(h.ui.window.global::<SelectionRectangle>().invoke_cancel());
}

#[test]
fn owner_modal_gate_cancels_live_rectangle_and_refuses_new_gestures() {
    let h = Harness::new(5);
    h.start();
    let (x, y) = h.top();
    h.pointer(x, y, 1);
    assert!(h.ui.window.global::<SelectionRectangle>().get_active());
    h.ui.window.set_dialog_input_blocked(true);
    let rectangle = h.ui.window.global::<SelectionRectangle>();
    assert!(!rectangle.invoke_input(1, 0, x, y, false, false));
    assert!(!rectangle.get_active());
    assert_eq!(rectangle.get_pane(), -1);
    assert!(!rectangle.invoke_input(0, 0, x, y, false, false));
    h.pointer(x, y, 2);
    assert!(
        h.commands
            .borrow()
            .iter()
            .all(|command| !matches!(command, Command::Selection(_)))
    );
    h.ui.window.set_dialog_input_blocked(false);
    h.start();
    assert!(rectangle.invoke_cancel());
}

#[test]
fn rectangle_cancellation_defers_mutations_during_shared_or_exclusive_presenter_borrow() {
    let h = Harness::new(5);
    for mutable in [false, true] {
        h.start();
        let (x, y) = h.top();
        h.pointer(x, y, 1);
        let rectangle = h.ui.window.global::<SelectionRectangle>();
        assert!(rectangle.get_active());
        let cancel = || {
            assert!(rectangle.invoke_cancel());
            assert!(!rectangle.get_active());
            // A synchronous release/update must wait for the same borrow too.
            assert!(!rectangle.invoke_input(2, 0, x, y, false, false));
        };
        if mutable {
            let _guard = h.presenter.borrow_mut();
            cancel();
        } else {
            let _guard = h.presenter.borrow();
            cancel();
        }
        assert!(!rectangle.invoke_input(1, 0, x, y, false, false));
        h.pointer(x, y, 2);
        assert_eq!(rectangle.get_pane(), -1);
        assert!(h.flags().into_iter().all(|selected| !selected));
        assert!(!h.commands.borrow().iter().any(|command| matches!(
            command,
            Command::Selection(SelectionRequest {
                action: SelectionAction::Ranges { .. },
                ..
            })
        )));
        assert!(
            !h.ui
                .window
                .get_left_details()
                .iter()
                .any(|row| row.value == "Updating selection…")
        );
        h.start();
        h.pointer(x, y, 1);
        assert!(
            rectangle.get_active(),
            "old cancellation cannot discard a later rectangle"
        );
        assert!(rectangle.invoke_cancel());
        h.pointer(x, y, 2);
    }
}
