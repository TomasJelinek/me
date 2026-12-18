//! Installed drag bridge: raw capture, cancellation, panel geometry and internal fallback.
#[path = "support/owned_commands.rs"]
mod owned_commands;
#[path = "support/owned_windows.rs"]
mod owned_windows;
#[path = "support/render.rs"]
mod render;
use crate::support::ui;

use i_slint_core::items::AccessibleRole;
use midnight_core::*;
use midnight_ui::{BeginOwned, Presenter, refresh};
use owned_commands::install;
use slint::{
    ComponentHandle,
    platform::{Key, PointerEventButton, WindowEvent},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

/// The bridge's `MIN_DRAG_DURATION` (src/presenter/drag_drop.rs): a release sooner than
/// this after the press that started the drag cancels it.
const DRAG_HOLD: Duration = Duration::from_millis(400);

struct Harness {
    ui: ui::TestUi,
    /// The 16 ms repeating drag-bridge timer (src/drag_bridge.rs) follows this clock.
    clock: Rc<Cell<Duration>>,
    windows: owned_windows::Windows,
    presenter: Rc<RefCell<Presenter>>,
    commands: Rc<RefCell<Vec<Command>>>,
    refuse_cancel: Rc<Cell<bool>>,
    begin: BeginOwned,
}

impl Harness {
    fn new() -> Self {
        Self::with_targets(1)
    }

    fn with_targets(count: usize) -> Self {
        Self::with_target_kind(count, EntryKind::Directory)
    }

    fn with_target_kind(count: usize, target_kind: EntryKind) -> Self {
        let clock = Rc::new(Cell::new(Duration::ZERO));
        let (mut ui, windows) = owned_windows::with_clock(clock.clone());
        let left = std::env::temp_dir().join("drag source 文档");
        let right = std::env::temp_dir().join("drag target & $(literal)");
        let presenter = Rc::new(RefCell::new(Presenter::new(left.clone(), right.clone())));
        let commands = Rc::new(RefCell::new(Vec::new()));
        let captured = commands.clone();
        let refuse_cancel = Rc::new(Cell::new(false));
        let denied = refuse_cancel.clone();
        let send: Rc<dyn Fn(Command) -> bool> = Rc::new(move |command| {
            if denied.get() && matches!(command, Command::CancelDrag(_)) {
                return false;
            }
            captured.borrow_mut().push(command);
            true
        });
        let begin = install(&ui.window, presenter.clone(), send.clone());
        // Refresh lists both panels again.
        ui.window.invoke_action(0, 3);
        for (pane, path) in [(PaneId::Left, left), (PaneId::Right, right.clone())] {
            let navigation = commands
                .borrow()
                .iter()
                .rev()
                .find_map(|command| match command {
                    Command::Navigate {
                        pane: target,
                        navigation,
                        ..
                    } if *target == pane => Some(*navigation),
                    _ => None,
                })
                .unwrap();
            let entries = if pane == PaneId::Left {
                vec![
                    Entry::new(EntryId(1), path.join("file 文档.bin"), EntryKind::File),
                    Entry::new(
                        EntryId(3),
                        path.join(if target_kind == EntryKind::File {
                            "www"
                        } else {
                            "local destination"
                        }),
                        EntryKind::Directory,
                    ),
                ]
            } else {
                (0..count)
                    .map(|index| {
                        Entry::new(
                            EntryId(index as u64 + 2),
                            path.join(if target_kind == EntryKind::File {
                                format!("screenshot-{index:03}.png")
                            } else if index == 0 {
                                "hovered subfolder".to_owned()
                            } else {
                                format!("Folder {index:03}")
                            }),
                            target_kind,
                        )
                    })
                    .collect()
            };
            presenter.borrow_mut().apply(Event::ListingFinished {
                pane,
                navigation,
                index: Arc::new(DirectoryIndex::from_entries(&entries)),
                entries: entries.into(),
            });
        }
        refresh(&ui.window, &presenter.borrow());
        ui.draw();
        Self {
            ui,
            clock,
            windows,
            presenter,
            commands,
            refuse_cancel,
            begin,
        }
    }

    /// Three periods of the 16 ms drag-bridge timer, each followed by a frame.
    fn settle(&mut self) {
        for _ in 0..3 {
            ui::advance(&self.clock, Duration::from_millis(20));
            self.ui.draw();
        }
    }

    fn start(&mut self) -> DragId {
        self.start_item("file 文档.bin")
    }

    /// Start dragging `name`, holding the button as long as a deliberate drag takes,
    /// so that a later release drops.
    fn start_item(&mut self, name: &str) -> DragId {
        let id = self.flick_item(name);
        ui::advance(&self.clock, DRAG_HOLD);
        id
    }

    /// Press `name` and move it past the drag threshold at once, with no time passing.
    fn start_gesture(&mut self, name: &str) {
        self.press_and_drag(name, PointerEventButton::Left);
    }

    fn press_and_drag(&mut self, name: &str, button: PointerEventButton) {
        let start = ui::root_position(&self.ui.window, name, AccessibleRole::ListItem);
        self.ui
            .window
            .window()
            .dispatch_event(WindowEvent::PointerPressed {
                position: start,
                button,
            });
        self.ui
            .window
            .window()
            .dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(start.x + 16.0, start.y),
            });
    }

    fn flick_item(&mut self, name: &str) -> DragId {
        self.start_gesture(name);
        self.commands
            .borrow()
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::PrepareDrag { id, files, .. } => {
                    assert_eq!(files.fallback.as_ref().unwrap().file_name().unwrap(), name);
                    Some(*id)
                }
                _ => None,
            })
            .expect("threshold crossing prepares the original native row")
    }

    fn prepared(&mut self, id: DragId) {
        owned_commands::run(&self.presenter, &self.begin, |presenter, send| {
            presenter.apply_with_sender(
                Event::DragDrop(DragDropEvent::Prepared { id, item_count: 1 }),
                send,
            )
        });
        refresh(&self.ui.window, &self.presenter.borrow());
        self.ui.draw();
    }

    fn preview_request(
        &self,
        id: DragId,
        pane: PaneId,
        entry: EntryId,
        intent: InternalDropIntent,
    ) -> InternalDropPreviewRequest {
        assert_eq!(self.ui.window.get_drag_feedback_state(), 2);
        assert_eq!(self.ui.window.get_drag_hover_pane(), -1);
        assert_eq!(self.ui.window.get_drag_hover_row(), -1);
        assert_eq!(self.ui.window.get_drag_label(), "Checking destination…");
        let commands = self.commands.borrow();
        let request = commands
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::PreviewInternalDrop(request) if request.id == id => {
                    Some(request.as_ref().clone())
                }
                _ => None,
            })
            .expect("hover must ask the backend to validate its captured destination");
        let navigation = commands
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::Navigate {
                    pane: target,
                    navigation,
                    ..
                } if *target == pane => Some(*navigation),
                _ => None,
            })
            .unwrap();
        assert_eq!(request.intent, intent);
        assert!(!request.cancel.is_cancelled());
        assert!(matches!(request.destination,
            InternalDropDestination::PanelEntry {
                pane: target, navigation: captured, entry: target_entry,
            } if target == pane && captured == navigation && target_entry == entry
        ));
        request
    }

    fn root_preview_request(&self, id: DragId, pane: PaneId) -> InternalDropPreviewRequest {
        assert_eq!(self.ui.window.get_drag_feedback_state(), 2);
        let commands = self.commands.borrow();
        let request = commands
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::PreviewInternalDrop(request) if request.id == id => {
                    Some(request.as_ref().clone())
                }
                _ => None,
            })
            .expect("hover over a file or empty content must validate the receiving panel");
        let navigation = commands
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::Navigate {
                    pane: target,
                    navigation,
                    ..
                } if *target == pane => Some(*navigation),
                _ => None,
            })
            .unwrap();
        assert_eq!(request.intent, InternalDropIntent::Auto);
        assert!(matches!(request.destination,
            InternalDropDestination::PaneRoot { pane: target, navigation: captured }
                if target == pane && captured == navigation
        ));
        request
    }

    fn preview_result(
        &mut self,
        request: &InternalDropPreviewRequest,
        position: slint::LogicalPosition,
        intent: Option<TransferIntent>,
    ) {
        owned_commands::run(&self.presenter, &self.begin, |presenter, send| {
            presenter.apply_with_sender(
                Event::DragDrop(DragDropEvent::InternalPreview {
                    id: request.id,
                    revision: request.revision,
                    intent,
                }),
                send,
            )
        });
        // Refresh the installed bridge at its unchanged pointer position, just
        // as its regular timer does after a worker receipt reaches the presenter.
        self.ui.window.invoke_drag_moved(position.x, position.y);
        self.ui.draw();
    }

    fn target(&self) -> slint::LogicalPosition {
        ui::root_position(
            &self.ui.window,
            "hovered subfolder",
            AccessibleRole::ListItem,
        )
    }

    fn release(&self) {
        self.ui
            .window
            .window()
            .dispatch_event(WindowEvent::PointerReleased {
                position: self.target(),
                button: PointerEventButton::Left,
            });
    }

    fn targets(&self) -> SharedDropTargets {
        self.commands
            .borrow()
            .iter()
            .find_map(|command| match command {
                Command::AttachDragDrop { targets, .. } => Some(targets.clone()),
                _ => None,
            })
            .unwrap()
    }
}

#[test]
fn internal_drop_highlights_the_exact_folder_and_captures_its_identity() {
    let mut h = Harness::new();
    let id = h.start();
    h.prepared(id);
    let background = slint::LogicalPosition::new(
        h.ui.window.get_right_list_left() + 70.0,
        h.ui.window.get_right_list_top() + h.ui.window.get_right_view_row_height() * 4.5,
    );
    h.ui.window
        .window()
        .dispatch_event(WindowEvent::PointerMoved {
            position: background,
        });
    h.ui.draw();
    let stale = h.root_preview_request(id, PaneId::Right);
    h.ui.window
        .window()
        .dispatch_event(WindowEvent::PointerMoved {
            position: h.target(),
        });
    h.ui.draw();
    let request = h.preview_request(id, PaneId::Right, EntryId(2), InternalDropIntent::Auto);
    assert!(stale.cancel.is_cancelled());
    assert_ne!(stale.revision, request.revision);
    h.preview_result(&stale, h.target(), Some(TransferIntent::Move));
    assert_eq!(h.ui.window.get_drag_feedback_state(), 2);
    assert_eq!(h.ui.window.get_drag_hover_pane(), -1);
    h.preview_result(&request, h.target(), Some(TransferIntent::Copy));
    assert_eq!(h.ui.window.get_drag_feedback_state(), 3);
    assert_eq!(h.ui.window.get_drag_hover_pane(), 1);
    assert_eq!(h.ui.window.get_drag_hover_row(), 1);
    assert!(h.ui.window.get_drag_label().contains("hovered subfolder"));
    render::snapshot(&h.ui, "drag-copy-target");
    h.release();
    assert!(!h.ui.window.get_drag_active());
    assert!(request.cancel.is_cancelled());
    let commands = h.commands.borrow();
    let drops: Vec<_> = commands
        .iter()
        .filter_map(|command| match command {
            Command::InternalDrop(request) => {
                assert_eq!(request.id, id);
                assert_eq!(request.intent, InternalDropIntent::Auto);
                Some(&request.destination)
            }
            _ => None,
        })
        .collect();
    assert_eq!(drops.len(), 1);
    assert!(matches!(
        drops[0],
        InternalDropDestination::PanelEntry {
            pane: PaneId::Right,
            entry: EntryId(2),
            ..
        }
    ));
    assert!(!commands.iter().any(|command| matches!(
        command,
        Command::StartDrag { .. } | Command::OpenEntry { .. }
    )));
}

#[test]
fn drops_sooner_than_the_minimum_drag_duration_on_the_other_panel_or_a_folder_are_cancelled() {
    use slint::Model;
    let mut h = Harness::new();
    let quick = DRAG_HOLD - Duration::from_millis(1);
    // The left panel's cursor and marks, as the window shows them.
    let marks = |h: &Harness| {
        refresh(&h.ui.window, &h.presenter.borrow());
        let rows = h.ui.window.get_left_rows();
        let marks = (0..rows.row_count())
            .map(|row| rows.row_data(row).unwrap().selected)
            .collect::<Vec<_>>();
        (h.ui.window.get_left_cursor(), marks)
    };
    for onto_folder in [false, true] {
        for held in [quick, DRAG_HOLD] {
            let id = h.flick_item("file 文档.bin");
            h.prepared(id);
            // Empty content of the other panel targets its folder; a folder row itself.
            let position = if onto_folder {
                h.target()
            } else {
                slint::LogicalPosition::new(
                    h.ui.window.get_right_list_left() + 70.0,
                    h.ui.window.get_right_list_top()
                        + h.ui.window.get_right_view_row_height() * 4.5,
                )
            };
            h.ui.window
                .window()
                .dispatch_event(WindowEvent::PointerMoved { position });
            h.ui.draw();
            let preview = if onto_folder {
                h.preview_request(id, PaneId::Right, EntryId(2), InternalDropIntent::Auto)
            } else {
                h.root_preview_request(id, PaneId::Right)
            };
            h.preview_result(&preview, position, Some(TransferIntent::Move));
            assert_eq!(h.ui.window.get_drag_feedback_state(), 4);
            assert_eq!(h.ui.window.get_drag_hover_pane(), 1);
            assert_eq!(
                h.ui.window.get_drag_hover_row(),
                if onto_folder { 1 } else { -1 }
            );
            let before = marks(&h);
            ui::advance(&h.clock, held);
            h.ui.window
                .window()
                .dispatch_event(WindowEvent::PointerReleased {
                    position,
                    button: PointerEventButton::Left,
                });
            let drops = h
                .commands
                .borrow()
                .iter()
                .filter_map(|command| match command {
                    Command::InternalDrop(request) if request.id == id => {
                        Some(request.destination.clone())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert!(!h.ui.window.get_drag_active());
            assert_eq!(h.ui.window.get_drag_hover_pane(), -1);
            assert_eq!(h.ui.window.get_drag_hover_row(), -1);
            assert_eq!(h.ui.window.get_drag_feedback_state(), 0);
            let noted =
                h.ui.window
                    .get_left_details()
                    .row_data(0)
                    .is_some_and(|field| field.value == "Drag cancelled: released within 0.4 s");
            if held < DRAG_HOLD {
                assert!(drops.is_empty(), "a release {held:?} after the press");
                assert!(h.commands.borrow().iter().any(|command| {
                    matches!(command, Command::CancelDrag(actual) if *actual == id)
                }));
                assert!(noted, "the source panel's status line says why");
                assert_eq!(marks(&h), before, "selection and cursor stay");
            } else {
                assert_eq!(drops.len(), 1, "a release {held:?} after the press");
                assert!(match &drops[0] {
                    InternalDropDestination::PanelEntry { pane, entry, .. } => {
                        onto_folder && *pane == PaneId::Right && *entry == EntryId(2)
                    }
                    InternalDropDestination::PaneRoot { pane, .. } => {
                        !onto_folder && *pane == PaneId::Right
                    }
                    _ => false,
                });
                assert!(!noted, "the new drag removed the note");
            }
        }
    }
}

#[test]
fn release_escape_and_navigation_cannot_be_revived_by_late_preparation() {
    let mut h = Harness::new();
    for kind in 0..3 {
        let id = h.start();
        match kind {
            0 => h.release(),
            1 => ui::key(&h.ui.window, Key::Escape),
            _ => h.ui.window.invoke_action(0, 2),
        }
        h.prepared(id);
        h.release();
        assert!(!h.ui.window.get_drag_active());
        assert!(!h.commands.borrow().iter().any(|command| matches!(
            command,
            Command::StartDrag { .. } | Command::InternalDrop(_)
        )));
        assert!(h.commands.borrow().iter().any(|command| matches!(command,
            Command::CancelDrag(actual) if *actual == id)));
    }
}

#[test]
fn published_regions_follow_swapping_zoom_and_modal_exclusion() {
    let mut h = Harness::new();
    let _ = h.start();
    h.release();
    h.settle();
    let targets = h.targets();
    assert_eq!(targets.lock().unwrap().targets.len(), 2);
    h.ui.window.invoke_swap_panels();
    h.settle();
    {
        let snapshot = targets.lock().unwrap();
        let left = snapshot
            .targets
            .iter()
            .find(|target| target.pane == PaneId::Left)
            .unwrap();
        let right = snapshot
            .targets
            .iter()
            .find(|target| target.pane == PaneId::Right)
            .unwrap();
        assert!(
            right.rect.x < left.rect.x,
            "native identities follow swapped geometry"
        );
        assert!(right.rect.y as f32 >= h.ui.window.get_right_list_top());
    }
    h.ui.window.invoke_toggle_panel_zoom(1);
    h.settle();
    assert_eq!(targets.lock().unwrap().targets.len(), 1);
    assert_eq!(targets.lock().unwrap().targets[0].pane, PaneId::Right);
    h.ui.window.invoke_show_options();
    h.settle();
    assert!(h.ui.window.get_embedded_modal_open());
    assert!(
        targets.lock().unwrap().targets.is_empty(),
        "a dialog cannot receive a file drop"
    );
    ui::key(&h.ui.window, Key::Escape);
    h.settle();
    assert!(!targets.lock().unwrap().targets.is_empty());
    h.ui.window.invoke_activate(0);
    h.ui.window.invoke_focus_files();
    ui::key(&h.ui.window, Key::End);
    ui::key(&h.ui.window, Key::F5);
    h.settle();
    assert!(!h.ui.window.get_copy_draft_token().is_empty());
    assert!(h.ui.window.get_embedded_modal_open());
    assert!(
        !h.ui.window.get_dialog_input_blocked(),
        "the embedded form keeps its input host enabled"
    );
    assert_eq!(
        h.windows.borrow().len(),
        1,
        "the transfer form must use the main adapter"
    );
    assert!(
        !i_slint_core::window::WindowInner::from_pub(h.ui.window.window())
            .active_popups()
            .is_empty()
    );
    assert!(
        targets.lock().unwrap().targets.is_empty(),
        "the embedded copy form excludes native drops on every poll"
    );
    owned_windows::child_key(&h.windows, Key::Escape);
    h.settle();
    assert!(h.ui.window.get_copy_draft_token().is_empty());
    assert!(!h.ui.window.get_embedded_modal_open());
    assert!(h.ui.window.window().is_visible());
    assert!(!targets.lock().unwrap().targets.is_empty());
}

#[test]
fn touch_scrolling_and_right_click_jitter_never_prepare_file_drags() {
    let mut h = Harness::new();
    for (touch, button) in [
        (true, PointerEventButton::Left),
        (false, PointerEventButton::Right),
    ] {
        h.ui.window.set_touch_contact(touch);
        h.ui.draw();
        let position = ui::root_position(&h.ui.window, "file 文档.bin", AccessibleRole::ListItem);
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        let moved = slint::LogicalPosition::new(
            position.x + if touch { 30.0 } else { 3.0 },
            position.y + 2.0,
        );
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position: moved });
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::PointerReleased {
                position: moved,
                button,
            });
        assert!(!h.ui.window.get_drag_active());
        assert!(
            !h.commands
                .borrow()
                .iter()
                .any(|command| matches!(command, Command::PrepareDrag { .. }))
        );
    }
}

#[test]
fn folder_drops_request_volume_default_or_explicit_modifiers_and_reject_link_requests() {
    let mut h = Harness::new();
    for (control, shift, link, expected, resolved) in [
        (
            false,
            false,
            false,
            Some(InternalDropIntent::Auto),
            Some(TransferIntent::Copy),
        ),
        (
            false,
            false,
            false,
            Some(InternalDropIntent::Auto),
            Some(TransferIntent::Move),
        ),
        (
            true,
            false,
            false,
            Some(InternalDropIntent::Copy),
            Some(TransferIntent::Copy),
        ),
        (
            false,
            true,
            false,
            Some(InternalDropIntent::Move),
            Some(TransferIntent::Move),
        ),
        (true, true, false, None, None),
        (false, false, true, None, None),
    ] {
        let id = h.start();
        h.prepared(id);
        let modifiers: Vec<_> = [
            (control, Key::Control),
            (shift, Key::Shift),
            (link, Key::Alt),
        ]
        .into_iter()
        .filter_map(|(held, key)| held.then_some(key))
        .collect();
        for key in &modifiers {
            h.ui.window
                .window()
                .dispatch_event(WindowEvent::KeyPressed {
                    text: (*key).into(),
                });
        }
        let position = h.target();
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        h.ui.draw();
        if let Some(intent) = expected {
            let preview = h.preview_request(id, PaneId::Right, EntryId(2), intent);
            h.preview_result(&preview, position, resolved);
            assert_eq!(
                h.ui.window.get_drag_feedback_state(),
                if resolved == Some(TransferIntent::Move) {
                    4
                } else {
                    3
                }
            );
        } else {
            assert_eq!(h.ui.window.get_drag_feedback_state(), 5);
        }
        assert_eq!(
            h.ui.window.get_drag_hover_pane(),
            if expected.is_some() { 1 } else { -1 }
        );
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
        for key in modifiers.iter().rev() {
            h.ui.window
                .window()
                .dispatch_event(WindowEvent::KeyReleased {
                    text: (*key).into(),
                });
        }
        let commands = h.commands.borrow();
        let drop = commands.iter().find_map(|command| match command {
            Command::InternalDrop(request) if request.id == id => Some(request),
            _ => None,
        });
        assert_eq!(drop.map(|request| request.intent), expected);
        if let Some(request) = drop {
            assert!(matches!(
                request.destination,
                InternalDropDestination::PanelEntry {
                    pane: PaneId::Right,
                    entry: EntryId(2),
                    ..
                }
            ));
        }
    }
}

#[test]
fn folder_targets_follow_actual_scrolled_cells_in_details_brief_and_thumbnail_modes() {
    use slint::Model;
    let mut h = Harness::with_targets(100);
    for mode in [0, 1, 2] {
        h.ui.window.invoke_view_mode(1, mode);
        h.ui.window.invoke_scroll_selection(1, 100000.0);
        h.ui.draw();
        for offset in [0.0, -100.0] {
            h.ui.window.invoke_scroll_selection(1, offset);
            h.ui.draw();
            let first = h.ui.window.get_right_visible_row_start().max(1);
            let last = h.ui.window.get_right_visible_row_end();
            let mut checked = 0;
            let id = h.start();
            h.prepared(id);
            for row in first..last.min(first + 20) {
                let item = h.ui.window.get_right_rows().row_data(row as usize).unwrap();
                // The center of a partially visible cell may lie outside the viewport.
                let Some(position) =
                    ui::try_root_position(&h.ui.window, &item.name, AccessibleRole::ListItem)
                else {
                    continue;
                };
                let left = h.ui.window.get_right_list_left();
                if position.x < left || position.x >= left + h.ui.window.get_right_list_width() {
                    continue;
                }
                let top = h.ui.window.get_right_list_top();
                if position.y < top || position.y >= top + h.ui.window.get_right_list_height() {
                    continue;
                }
                // A cell whose row band the viewport edge cuts is drawn, and it is
                // that folder's drop target like any other cell.
                h.ui.window
                    .window()
                    .dispatch_event(WindowEvent::PointerMoved { position });
                h.ui.draw();
                let preview = h.preview_request(
                    id,
                    PaneId::Right,
                    EntryId(row as u64 + 1),
                    InternalDropIntent::Auto,
                );
                h.preview_result(&preview, position, Some(TransferIntent::Copy));
                assert_eq!(
                    h.ui.window.get_drag_hover_row(),
                    row,
                    "mode {mode}, scroll {offset}"
                );
                assert!(h.ui.window.get_drag_label().contains(item.name.as_str()));
                checked += 1;
            }
            assert!(checked > 0);
            ui::key(&h.ui.window, Key::Escape);
            h.ui.window
                .window()
                .dispatch_event(WindowEvent::PointerReleased {
                    position: slint::LogicalPosition::new(0.0, 0.0),
                    button: PointerEventButton::Left,
                });
            assert!(!h.commands.borrow().iter().any(
                |command| matches!(command, Command::InternalDrop(request) if request.id == id)
            ));
        }
    }
}

#[test]
fn scrolling_during_a_stationary_drag_drops_on_the_newly_visible_folder() {
    use slint::Model;
    // Keep columns off screen even when Brief packs short folder names tightly.
    let mut h = Harness::with_targets(250);
    for mode in [0, 1, 2] {
        h.ui.window.invoke_view_mode(1, mode);
        h.ui.window.invoke_scroll_selection(1, 100000.0);
        h.ui.draw();
        let id = h.start();
        h.prepared(id);
        let position = h.target();
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        h.ui.draw();
        let preview = h.preview_request(id, PaneId::Right, EntryId(2), InternalDropIntent::Auto);
        h.preview_result(&preview, position, Some(TransferIntent::Copy));
        assert!(h.ui.window.get_drag_label().contains("hovered subfolder"));

        let next_row = match mode {
            1 => 1 + h.ui.window.get_right_view_rows(),
            2 => 1 + h.ui.window.get_right_view_columns(),
            _ => 2,
        };
        let next =
            h.ui.window
                .get_right_rows()
                .row_data(next_row as usize)
                .unwrap();
        let step = if mode == 1 {
            h.ui.window.get_right_brief_edges().row_data(0).unwrap()
        } else {
            h.ui.window.get_right_view_row_height()
        };
        h.ui.window.invoke_scroll_selection(1, -step);
        h.ui.draw();
        if mode == 1 {
            assert!(h.ui.window.get_right_list_content_x() < 0.0);
            assert_eq!(h.ui.window.get_right_list_content_y(), 0.0);
        } else {
            assert!(h.ui.window.get_right_list_content_y() < 0.0);
        }
        let next_position = ui::root_position(&h.ui.window, &next.name, AccessibleRole::ListItem);
        if mode != 1 {
            assert!((next_position.x - position.x).abs() < 1.0);
        }
        assert!((next_position.y - position.y).abs() < 1.0);
        // No pointer-moved event follows scrolling. Release must read the live layout,
        // not the last highlighted folder or a row cached before the scroll.
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
        assert!(preview.cancel.is_cancelled());
        let commands = h.commands.borrow();
        let request = commands.iter().find_map(|command| match command {
            Command::InternalDrop(request) if request.id == id => Some(request),
            _ => None,
        });
        assert!(matches!(
            &request.expect("stationary drag still drops into the visible folder").destination,
            InternalDropDestination::PanelEntry {
                pane: PaneId::Right,
                entry,
                ..
            } if *entry == EntryId(next_row as u64 + 1)
        ));
    }
}

#[test]
fn rejected_directory_and_late_preview_cannot_highlight_or_submit_a_drop() {
    let mut h = Harness::new();
    let id = h.start_item("local destination");
    h.prepared(id);
    let position = h.target();
    h.ui.window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    h.ui.draw();
    let preview = h.preview_request(id, PaneId::Right, EntryId(2), InternalDropIntent::Auto);
    h.preview_result(&preview, position, None);
    assert_eq!(h.ui.window.get_drag_feedback_state(), 5);
    assert_eq!(h.ui.window.get_drag_hover_pane(), -1);
    assert_eq!(h.ui.window.get_drag_hover_row(), -1);
    // A second receipt cannot replace the backend's completed rejection.
    h.preview_result(&preview, position, Some(TransferIntent::Move));
    assert_eq!(h.ui.window.get_drag_feedback_state(), 5);
    h.ui.window
        .window()
        .dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    assert!(preview.cancel.is_cancelled());
    h.preview_result(&preview, position, Some(TransferIntent::Copy));
    assert!(!h.ui.window.get_drag_active());
    assert_eq!(h.ui.window.get_drag_feedback_state(), 0);
    assert!(
        !h.commands.borrow().iter().any(|command| {
            matches!(command, Command::InternalDrop(request) if request.id == id)
        })
    );
}

/// The parent row ".." takes a drop into the parent of the panel's folder, a second
/// gesture too. The strip beside the rows is the panel
/// (`the_strip_beside_folder_rows_takes_a_drop_into_the_panel`).
#[test]
fn parent_rows_take_internal_drops_into_the_parent_folder() {
    let mut h = Harness::new();
    // The other panel's `..`, twice, and the source panel's own.
    for pane in [PaneId::Right, PaneId::Right, PaneId::Left] {
        let id = h.start();
        h.prepared(id);
        let window = &h.ui.window;
        let position = if pane == PaneId::Right {
            slint::LogicalPosition::new(
                window.get_right_list_left() + 70.0,
                window.get_right_list_top() + window.get_right_view_row_height() / 2.0,
            )
        } else {
            slint::LogicalPosition::new(
                window.get_left_list_left() + 70.0,
                window.get_left_list_top() + window.get_left_view_row_height() / 2.0,
            )
        };
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        h.ui.draw();
        let preview = h
            .commands
            .borrow()
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::PreviewInternalDrop(request) if request.id == id => {
                    Some(request.as_ref().clone())
                }
                _ => None,
            })
            .expect("hover over \"..\" must validate the parent folder");
        assert!(matches!(
            preview.destination,
            InternalDropDestination::PanelParent { pane: target, .. } if target == pane
        ));
        h.preview_result(&preview, position, Some(TransferIntent::Copy));
        assert_eq!(h.ui.window.get_drag_hover_pane(), pane.index() as i32);
        assert_eq!(
            h.ui.window.get_drag_hover_row(),
            0,
            "the \"..\" row is the target"
        );
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
        assert!(h.commands.borrow().iter().any(|command| matches!(command,
            Command::InternalDrop(request) if request.id == id
                && matches!(request.destination, InternalDropDestination::PanelParent { pane: target, .. } if target == pane)
        )));
    }
}

/// A panel full of folders still takes a drop into its own folder: the strip beside
/// its rows at the list's right edge, where the scrollbar runs, is the panel, as the
/// empty space under its rows is, not the folder on that row.
#[test]
fn the_strip_beside_folder_rows_takes_a_drop_into_the_panel() {
    let mut h = Harness::with_targets(60);
    let id = h.start();
    h.prepared(id);
    let window = &h.ui.window;
    // Beside the first folder row, under the parent row "..".
    let position = slint::LogicalPosition::new(
        window.get_right_list_left() + window.get_right_list_width() - 2.0,
        window.get_right_list_top() + window.get_right_view_row_height() * 1.5,
    );
    assert!(
        position.x - window.get_right_list_left() >= window.get_right_list_grid_width(),
        "the strip is beside the rows, not on them"
    );
    window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    h.ui.draw();
    let preview = h.root_preview_request(id, PaneId::Right);
    h.preview_result(&preview, position, Some(TransferIntent::Move));
    assert_eq!(h.ui.window.get_drag_feedback_state(), 4);
    assert_eq!(h.ui.window.get_drag_hover_pane(), 1);
    assert_eq!(
        h.ui.window.get_drag_hover_row(),
        -1,
        "highlight the receiving panel, not a folder"
    );
    assert_eq!(
        h.ui.window.get_drag_label(),
        "Move 1 item(s) into this panel"
    );
    h.ui.window
        .window()
        .dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    assert!(h.commands.borrow().iter().any(|command| matches!(command,
        Command::InternalDrop(request) if request.id == id
            && matches!(request.destination, InternalDropDestination::PaneRoot { pane: PaneId::Right, .. })
    )));
}

#[test]
fn focus_loss_and_escape_defer_exact_cancellation_across_presenter_borrows_and_queue_pressure() {
    let mut h = Harness::new();
    for (mutable, escape) in [(false, false), (true, false), (false, true), (true, true)] {
        let id = h.start();
        h.prepared(id);
        h.refuse_cancel.set(true);
        let target = h.target();
        let cancel = || {
            if escape {
                assert!(h.ui.window.invoke_drag_escape());
            } else {
                h.ui.window
                    .window()
                    .dispatch_event(WindowEvent::WindowActiveChanged(false));
            }
            assert!(!h.ui.window.get_drag_active());
            h.ui.window.invoke_drag_released(target.x, target.y);
        };
        if mutable {
            let _guard = h.presenter.borrow_mut();
            cancel();
        } else {
            let _guard = h.presenter.borrow();
            cancel();
        }
        h.release();
        h.settle();
        assert!(!h.ui.window.get_drag_active());
        assert!(!h.commands.borrow().iter().any(|command| {
            matches!(command, Command::InternalDrop(request) if request.id == id)
                || matches!(command, Command::CancelDrag(actual) if *actual == id)
        }));
        h.refuse_cancel.set(false);
        h.settle();
        assert_eq!(
            h.commands
                .borrow()
                .iter()
                .filter(|command| {
                    matches!(command, Command::CancelDrag(actual) if *actual == id)
                })
                .count(),
            1,
            "deferred cleanup must retain the exact backend cancellation under pressure"
        );
        h.prepared(id);
        assert!(
            !h.ui.window.get_drag_active(),
            "late preparation cannot revive cancelled input"
        );
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
    }
}

#[test]
fn deferred_focus_loss_cannot_cancel_a_later_gesture_after_the_old_backend_receipt() {
    let mut h = Harness::new();
    let old = h.start();
    h.prepared(old);
    {
        let _guard = h.presenter.borrow_mut();
        h.ui.window.invoke_drag_cancel();
    }
    owned_commands::run(&h.presenter, &h.begin, |presenter, send| {
        presenter.apply_with_sender(
            Event::DragDrop(DragDropEvent::Finished {
                id: old,
                outcome: DragFinish::Cancelled,
            }),
            send,
        )
    });
    h.release();
    let current = h.start();
    assert_ne!(current, old);
    h.prepared(current);
    h.settle();
    assert!(h.ui.window.get_drag_active());
    assert!(
        !h.commands
            .borrow()
            .iter()
            .any(|command| { matches!(command, Command::CancelDrag(id) if *id == current) })
    );
    assert!(h.ui.window.invoke_drag_escape());
    h.release();
}

#[test]
fn directory_drop_over_screenshot_tiles_targets_the_panel_in_every_layout() {
    let mut h = Harness::with_target_kind(36, EntryKind::File);
    for mode in [2, 0, 1] {
        // Persist the modes in the presenter: drag preparation refreshes the window.
        h.ui.window.invoke_view_mode(0, mode);
        h.ui.window.invoke_view_mode(1, mode);
        h.ui.draw();
        let id = h.start_item("www");
        h.prepared(id);
        assert_eq!(h.ui.window.get_left_view_mode(), mode);
        assert_eq!(h.ui.window.get_right_view_mode(), mode);
        let position =
            ui::root_position(&h.ui.window, "screenshot-000.png", AccessibleRole::ListItem);
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        h.ui.draw();
        let preview = h.root_preview_request(id, PaneId::Right);
        h.preview_result(&preview, position, Some(TransferIntent::Move));
        assert_eq!(h.ui.window.get_drag_feedback_state(), 4);
        assert_eq!(h.ui.window.get_drag_hover_pane(), 1);
        assert_eq!(
            h.ui.window.get_drag_hover_row(),
            -1,
            "highlight the receiving panel"
        );
        assert_eq!(
            h.ui.window.get_drag_label(),
            "Move 1 item(s) into this panel"
        );
        if mode == 2 {
            render::snapshot(&h.ui, "drag-directory-over-screenshot-tiles");
        }
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
        assert!(!h.ui.window.get_drag_active());
        let commands = h.commands.borrow();
        let drops: Vec<_> = commands
            .iter()
            .filter_map(|command| match command {
                Command::InternalDrop(request) if request.id == id => Some(request),
                _ => None,
            })
            .collect();
        assert_eq!(drops.len(), 1);
        assert_eq!(drops[0].intent, InternalDropIntent::Auto);
        assert!(matches!(drops[0].destination,
            InternalDropDestination::PaneRoot { pane: PaneId::Right, navigation }
                if navigation == match preview.destination {
                    InternalDropDestination::PaneRoot { navigation, .. } => navigation,
                    _ => unreachable!(),
                }
        ));
        assert_eq!(h.ui.window.get_left_view_mode(), mode);
        assert_eq!(h.ui.window.get_right_view_mode(), mode);
    }
}

#[test]
fn directory_drop_over_empty_thumbnail_content_still_targets_the_panel() {
    let mut h = Harness::with_targets(0);
    h.ui.window.invoke_view_mode(0, 2);
    h.ui.window.invoke_view_mode(1, 2);
    h.ui.draw();
    let id = h.start_item("local destination");
    h.prepared(id);
    assert_eq!(h.ui.window.get_right_view_mode(), 2);
    let columns = h.ui.window.get_right_view_columns();
    assert!(columns > 1, "there is empty content beside the parent tile");
    let position = slint::LogicalPosition::new(
        h.ui.window.get_right_list_left()
            + h.ui.window.get_right_list_grid_width() * (1.0 - 0.5 / columns as f32),
        h.ui.window.get_right_list_top() + h.ui.window.get_right_view_row_height() / 2.0,
    );
    h.ui.window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    h.ui.draw();
    let preview = h.root_preview_request(id, PaneId::Right);
    h.preview_result(&preview, position, Some(TransferIntent::Move));
    assert_eq!(h.ui.window.get_drag_hover_pane(), 1);
    assert_eq!(h.ui.window.get_drag_hover_row(), -1);
    h.ui.window
        .window()
        .dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    assert!(h.commands.borrow().iter().any(|command| matches!(command,
        Command::InternalDrop(request) if request.id == id
            && matches!(request.destination, InternalDropDestination::PaneRoot { pane: PaneId::Right, .. })
    )));
}

#[test]
fn same_panel_folder_rows_take_moves_and_control_copies() {
    let mut h = Harness::with_targets(2);
    for (source, target, pane, intent, resolved) in [
        (
            "hovered subfolder",
            "Folder 001",
            PaneId::Right,
            InternalDropIntent::Auto,
            TransferIntent::Move,
        ),
        (
            "hovered subfolder",
            "Folder 001",
            PaneId::Right,
            InternalDropIntent::Copy,
            TransferIntent::Copy,
        ),
        (
            "file 文档.bin",
            "local destination",
            PaneId::Left,
            InternalDropIntent::Auto,
            TransferIntent::Move,
        ),
    ] {
        let id = h.start_item(source);
        h.prepared(id);
        if intent == InternalDropIntent::Copy {
            h.ui.window
                .window()
                .dispatch_event(WindowEvent::KeyPressed {
                    text: Key::Control.into(),
                });
        }
        let position = ui::root_position(&h.ui.window, target, AccessibleRole::ListItem);
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        h.ui.draw();
        let preview = h.preview_request(id, pane, EntryId(3), intent);
        h.preview_result(&preview, position, Some(resolved));
        assert_eq!(h.ui.window.get_drag_hover_pane(), pane.index() as i32);
        assert!(h.ui.window.get_drag_label().contains(target));
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
        if intent == InternalDropIntent::Copy {
            h.ui.window
                .window()
                .dispatch_event(WindowEvent::KeyReleased {
                    text: Key::Control.into(),
                });
        }
        assert!(h.commands.borrow().iter().any(|command| matches!(command,
            Command::InternalDrop(request) if request.id == id && request.intent == intent
                && matches!(request.destination, InternalDropDestination::PanelEntry { pane: target, entry: EntryId(3), .. } if target == pane)
        )));
        h.settle();
    }
}

#[test]
fn returning_to_a_source_item_or_file_row_cancels_the_preview_and_drops_nothing() {
    let mut h = Harness::new();
    for (source, target) in [
        ("local destination", "file 文档.bin"),
        ("file 文档.bin", "file 文档.bin"),
        ("hovered subfolder", "hovered subfolder"),
    ] {
        let id = h.start_item(source);
        h.prepared(id);
        let other = if source == "hovered subfolder" {
            "local destination"
        } else {
            "hovered subfolder"
        };
        let over = ui::root_position(&h.ui.window, other, AccessibleRole::ListItem);
        h.ui.window.invoke_drag_moved(over.x, over.y);
        let (pane, entry) = if source == "hovered subfolder" {
            (PaneId::Left, EntryId(3))
        } else {
            (PaneId::Right, EntryId(2))
        };
        let request = h.preview_request(id, pane, entry, InternalDropIntent::Auto);
        let position = ui::root_position(&h.ui.window, target, AccessibleRole::ListItem);
        h.ui.window.invoke_drag_moved(position.x, position.y);
        assert!(request.cancel.is_cancelled());
        h.preview_result(&request, position, Some(TransferIntent::Move));
        assert_eq!(h.ui.window.get_drag_feedback_state(), 5);
        assert_eq!(h.ui.window.get_drag_hover_pane(), -1);
        assert_eq!(h.ui.window.get_drag_hover_row(), -1);
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
        assert!(!h.ui.window.get_drag_active());
        assert!(!h.commands.borrow().iter().any(|command| {
            matches!(command, Command::InternalDrop(request) if request.id == id)
        }));
        h.settle();
        assert_eq!(h.targets().lock().unwrap().targets.len(), 2);
    }
}

#[test]
fn dragging_an_archive_folder_onto_its_parent_extracts_beside_the_archive() {
    #[derive(Debug)]
    struct Mount;
    impl ArchiveMount for Mount {
        fn id(&self) -> u64 {
            42
        }
        fn list(&self, _: u64, _: &Cancellation) -> Result<Vec<ArchiveNode>, FsError> {
            panic!("listing on UI")
        }
        fn read(&self, _: u64, _: u64, _: u32, _: &Cancellation) -> Result<Vec<u8>, FsError> {
            panic!("reading on UI")
        }
        fn validate(&self) -> Result<(), FsError> {
            panic!("validation on UI")
        }
    }

    let mut h = Harness::new();
    let navigation = h
        .commands
        .borrow()
        .iter()
        .rev()
        .find_map(|command| match command {
            Command::Navigate {
                pane: PaneId::Left,
                navigation,
                ..
            } => Some(*navigation),
            _ => None,
        })
        .unwrap();
    let folder = std::env::temp_dir().join("archive folder 文档");
    let location = ArchiveLocation {
        mount: Some(Arc::new(Mount)),
        address: ArchiveAddress {
            nested: vec![],
            provider: "midnight.archive".into(),
            format: None,
            container: folder.join("bundle.zip"),
            source_version: vec![1],
            components: vec![],
        },
        directory: 1,
        trail: vec![(1, "bundle.zip".into())],
    };
    let entries: Arc<[Entry]> = Arc::from([Entry::from_archive(ArchiveNode {
        id: VirtualEntryId {
            mount: 42,
            entry: 2,
        },
        parent: 1,
        raw_name: b"libs".as_slice().into(),
        display_name: "libs".into(),
        kind: EntryKind::Directory,
        size: None,
        readable: false,
        modified: None,
        unix_mode: None,
        windows_attributes: None,
        access: Default::default(),
    })]);
    owned_commands::run(&h.presenter, &h.begin, |p, send| {
        p.apply_with_sender(
            Event::ArchiveListed {
                pane: PaneId::Left,
                navigation,
                result: Ok(ArchiveListing {
                    location,
                    index: Arc::new(DirectoryIndex::from_entries(&entries)),
                    entries,
                }),
            },
            send,
        )
    });
    refresh(&h.ui.window, &h.presenter.borrow());
    h.ui.draw();
    h.start_gesture("libs");
    ui::advance(&h.clock, DRAG_HOLD);
    let window = &h.ui.window;
    let position = slint::LogicalPosition::new(
        window.get_left_list_left() + 70.0,
        window.get_left_list_top() + window.get_left_view_row_height() / 2.0,
    );
    window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    assert_eq!(window.get_drag_feedback_state(), 3);
    assert_eq!(window.get_drag_hover_row(), 0);
    window
        .window()
        .dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    let commands = h.commands.borrow();
    assert!(
        !commands
            .iter()
            .any(|c| matches!(c, Command::PrepareDrag { .. } | Command::InternalDrop(_)))
    );
    let mut requests = commands.iter().filter_map(|c| match c {
        Command::EnqueueArchiveCopy(request) => Some(request),
        _ => None,
    });
    let request = requests.next().expect("drag submitted an archive copy");
    assert_eq!(request.destination, folder);
    assert_eq!(request.fallback, Some(EntryId(2)));
    assert!(requests.next().is_none());
}

impl Harness {
    fn right_drop(&mut self) -> DragId {
        self.press_and_drag("file 文档.bin", PointerEventButton::Right);
        let id = self
            .commands
            .borrow()
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::PrepareDrag { id, .. } => Some(*id),
                _ => None,
            })
            .expect("right drag prepared");
        ui::advance(&self.clock, DRAG_HOLD);
        self.prepared(id);
        let position = self.target();
        self.ui
            .window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        self.ui.draw();
        let request = self.preview_request(id, PaneId::Right, EntryId(2), InternalDropIntent::Auto);
        self.preview_result(&request, position, Some(TransferIntent::Move));
        self.ui
            .window
            .window()
            .dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Right,
            });
        self.settle();
        assert_eq!(self.ui.window.get_drop_menu(), 2);
        assert!(!self.ui.window.get_drag_active());
        assert!(
            !self
                .commands
                .borrow()
                .iter()
                .any(|c| matches!(c, Command::InternalDrop(_)))
        );
        id
    }
}

#[test]
fn right_drop_copy_uses_the_captured_folder_and_overrides_move() {
    let mut h = Harness::new();
    let id = h.right_drop();
    render::snapshot(&h.ui, "right-drop-menu");
    ui::click_root(&h.ui.window, "Copy here", AccessibleRole::Button);
    h.settle();
    assert_eq!(h.ui.window.get_drop_menu(), 0);
    assert!(h.commands.borrow().iter().any(|c| matches!(c, Command::InternalDrop(r)
        if r.id == id && r.intent == InternalDropIntent::Copy &&
        matches!(r.destination, InternalDropDestination::PanelEntry { pane: PaneId::Right, entry: EntryId(2), .. }))));
}

#[test]
fn right_drop_escape_cancels_without_a_transfer() {
    let mut h = Harness::new();
    let id = h.right_drop();
    ui::key(&h.ui.window, Key::Escape);
    h.settle();
    assert_eq!(h.ui.window.get_drop_menu(), 0);
    assert!(
        h.commands
            .borrow()
            .iter()
            .any(|c| matches!(c, Command::CancelDrag(d) if *d == id))
    );
    assert!(
        !h.commands
            .borrow()
            .iter()
            .any(|c| matches!(c, Command::InternalDrop(_)))
    );
}

#[test]
fn right_drop_options_asks_before_the_suggested_move() {
    let mut h = Harness::new();
    let id = h.right_drop();
    ui::click_root(&h.ui.window, "Options…", AccessibleRole::Button);
    h.settle();
    assert!(
        h.commands
            .borrow()
            .iter()
            .any(|c| matches!(c, Command::InternalDrop(r)
        if r.id == id && r.intent == InternalDropIntent::Move))
    );
    owned_commands::run(&h.presenter, &h.begin, |p, send| {
        p.apply_with_sender(
            Event::DragDrop(DragDropEvent::DropAccepted {
                confirm_move: false,
                drag: Some(id),
                token: DropToken(42),
                pane: PaneId::Right,
                item_count: 1,
                destination: Arc::new(std::env::temp_dir().join("hovered subfolder")),
                intent: TransferIntent::Move,
                verification: Some(TransferVerification::FullSha256),
            }),
            send,
        );
    });
    refresh(&h.ui.window, &h.presenter.borrow());
    h.settle();
    assert!(!h.ui.window.get_copy_draft_token().is_empty());
    assert!(!h.commands.borrow().iter().any(|c| matches!(
        c,
        Command::AcceptDrop { .. } | Command::AcceptDropWithOptions(_)
    )));
}

#[test]
fn right_drop_move_uses_one_explicit_move() {
    let mut h = Harness::new();
    let id = h.right_drop();
    ui::click_root(&h.ui.window, "Move here", AccessibleRole::Button);
    h.settle();
    let transfers: Vec<_> = h
        .commands
        .borrow()
        .iter()
        .filter_map(|command| match command {
            Command::InternalDrop(request) => Some((request.id, request.intent)),
            _ => None,
        })
        .collect();
    assert_eq!(transfers, [(id, InternalDropIntent::Move)]);
}

#[test]
fn right_drop_cancel_and_click_outside_release_the_capture() {
    let mut h = Harness::new();
    for outside in [false, true] {
        let id = h.right_drop();
        if outside {
            ui::click(&h.ui.window, 100.0, 100.0);
        } else {
            ui::click_root(&h.ui.window, "Cancel", AccessibleRole::Button);
        }
        h.settle();
        assert_eq!(h.ui.window.get_drop_menu(), 0);
        assert!(
            h.commands
                .borrow()
                .iter()
                .any(|c| matches!(c, Command::CancelDrag(d) if *d == id))
        );
        assert!(
            !h.commands
                .borrow()
                .iter()
                .any(|c| matches!(c, Command::InternalDrop(_)))
        );
    }
}
