#[path = "support/file_conflicts.rs"]
mod conflicts;
#[allow(dead_code)]
#[path = "support/modeless.rs"]
mod modeless;
#[path = "support/owned_commands.rs"]
mod owned_commands;
#[path = "support/owned_windows.rs"]
mod owned_windows;
#[path = "support/selection.rs"]
mod selection;
use crate::support::ui;

use i_slint_core::{
    accessibility::{AccessibilityAction, AccessibleStringProperty},
    items::AccessibleRole,
    window::{WindowInner, WindowKind},
};
use midnight_core::*;
use midnight_ui::{BeginOwned, Presenter, refresh};
use owned_commands::install;
use slint::{
    ComponentHandle, Model,
    platform::{Key, PointerEventButton, WindowAdapter, WindowEvent},
};
use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::Arc};

struct Harness {
    ui: ui::TestUi,
    windows: owned_windows::Windows,
    presenter: Rc<RefCell<Presenter>>,
    commands: Rc<RefCell<Vec<Command>>>,
    base: PathBuf,
    begin: BeginOwned,
}

impl Harness {
    fn new() -> Self {
        let (ui, windows) = owned_windows::new();
        let base = std::env::temp_dir().join("UI clipboard 文档 & $(literal)");
        let presenter = Rc::new(RefCell::new(Presenter::new(
            base.clone(),
            base.join("right"),
        )));
        let commands = Rc::new(RefCell::new(Vec::new()));
        let sent = commands.clone();
        let begin = install(
            &ui.window,
            presenter.clone(),
            Rc::new(move |command| {
                sent.borrow_mut().push(command);
                true
            }),
        );
        let mut h = Self {
            ui,
            windows,
            presenter,
            commands,
            base,
            begin,
        };
        h.complete();
        h.commands.borrow_mut().clear();
        h
    }

    fn complete(&mut self) {
        let navigation = self
            .commands
            .borrow()
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::Navigate {
                    pane: PaneId::Left,
                    navigation,
                    ..
                }
                | Command::Refresh {
                    pane: PaneId::Left,
                    navigation,
                    ..
                } => Some(*navigation),
                _ => None,
            })
            .unwrap();
        let entries: Arc<[Entry]> = vec![
            Entry::new(EntryId(1), self.base.join("a.txt"), EntryKind::File),
            Entry::new(EntryId(2), self.base.join("文件夹"), EntryKind::Directory),
            Entry::new(EntryId(3), self.base.join("c.txt"), EntryKind::File),
        ]
        .into();
        self.presenter.borrow_mut().apply(Event::ListingFinished {
            pane: PaneId::Left,
            navigation,
            index: Arc::new(DirectoryIndex::from_entries(&entries)),
            entries,
        });
        self.draw();
    }

    fn draw(&mut self) {
        refresh(&self.ui.window, &self.presenter.borrow());
        slint::platform::update_timers_and_animations();
        self.ui.draw();
    }

    fn apply(&mut self, event: Event) {
        owned_commands::run(&self.presenter, &self.begin, |presenter, send| {
            presenter.apply_with_sender(event, send);
        });
        self.draw();
    }

    fn row(&self, row: usize) -> slint::LogicalPosition {
        let columns = self.ui.window.get_left_view_columns() as usize;
        let rows = self.ui.window.get_left_view_rows() as usize;
        let (column, band) = match self.ui.window.get_left_view_mode() {
            1 => (row / rows, row % rows),
            2 => (row % columns, row / columns),
            _ => (0, row),
        };
        slint::LogicalPosition::new(
            self.ui.window.get_left_list_left()
                + (column as f32 + 0.5) * self.ui.window.get_left_list_width() / columns as f32,
            self.ui.window.get_left_list_top()
                + self.ui.window.get_left_view_row_height() * (band as f32 + 0.5),
        )
    }

    fn right(&self, position: slint::LogicalPosition, down: bool) {
        self.ui
            .window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        self.ui.window.window().dispatch_event(if down {
            WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Right,
            }
        } else {
            WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Right,
            }
        });
    }

    fn menu_request(&self) -> DesktopRequestId {
        self.commands
            .borrow()
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::ShowShellMenu { request, .. } => Some(*request),
                _ => None,
            })
            .expect("right click must request a system menu")
    }
}

#[test]
fn clipboard_shortcuts_follow_actual_file_focus_and_leave_text_editors_native() {
    let mut h = Harness::new();
    ui::click(&h.ui.window, h.row(1).x, h.row(1).y);
    ui::chord(&h.ui.window, &[Key::Control], "c");
    {
        let captured = h.commands.borrow();
        let Command::CopyFiles { files, .. } = captured.last().unwrap() else {
            panic!("file Ctrl+C must publish a file clipboard payload")
        };
        assert_eq!(files.fallback.as_ref(), Some(&h.base.join("a.txt")));
    }
    h.commands.borrow_mut().clear();
    ui::chord(&h.ui.window, &[Key::Control], "x");
    assert!(matches!(
        h.commands.borrow().last(),
        Some(Command::CutFiles { .. })
    ));
    h.commands.borrow_mut().clear();
    ui::chord(&h.ui.window, &[Key::Control], "v");
    assert!(matches!(h.commands.borrow().last(),
        Some(Command::ReadFileClipboard { destination, .. }) if destination == &h.base));
    h.commands.borrow_mut().clear();
    h.ui.window.invoke_set_command("editable text".into(), 13);
    ui::chord(&h.ui.window, &[Key::Control], "a");
    ui::chord(&h.ui.window, &[Key::Control], "c");
    ui::chord(&h.ui.window, &[Key::Control], "v");
    ui::chord(&h.ui.window, &[Key::Control], "x");
    assert!(
        h.commands.borrow().is_empty(),
        "command edit owns native clipboard shortcuts"
    );
    h.ui.window.invoke_focus_files();
    ui::key(&h.ui.window, "a");
    h.draw();
    h.commands.borrow_mut().clear();
    ui::chord(&h.ui.window, &[Key::Control], "c");
    ui::chord(&h.ui.window, &[Key::Control], "v");
    assert!(
        h.commands.borrow().iter().all(|command| !matches!(
            command,
            Command::CopyFiles { .. }
                | Command::CutFiles { .. }
                | Command::ReadFileClipboard { .. }
        )),
        "quick search owns its text clipboard while active"
    );
}

/// Ctrl+Insert and Shift+Insert are shortcuts of the panel's file Copy and Paste, as
/// Ctrl+C and Ctrl+V are; in the command line they stay the field's own text keys.
#[test]
fn insert_chords_copy_and_paste_files_and_leave_text_fields_their_own() {
    let h = Harness::new();
    ui::click(&h.ui.window, h.row(1).x, h.row(1).y);
    ui::chord(&h.ui.window, &[Key::Control], Key::Insert);
    assert!(
        matches!(h.commands.borrow().last(), Some(Command::CopyFiles { files, .. })
            if files.fallback.as_ref() == Some(&h.base.join("a.txt"))),
        "Ctrl+Insert copies the focused file: {:?}",
        h.commands.borrow()
    );
    h.commands.borrow_mut().clear();
    ui::chord(&h.ui.window, &[Key::Shift], Key::Insert);
    assert!(
        matches!(h.commands.borrow().last(),
            Some(Command::ReadFileClipboard { destination, .. }) if destination == &h.base),
        "Shift+Insert pastes into the folder"
    );
    h.commands.borrow_mut().clear();
    h.ui.window.invoke_set_command("editable text".into(), 13);
    ui::chord(&h.ui.window, &[Key::Control], Key::Insert);
    ui::chord(&h.ui.window, &[Key::Shift], Key::Insert);
    assert!(
        h.commands.borrow().is_empty(),
        "the command line keeps its clipboard keys: {:?}",
        h.commands.borrow()
    );
}

/// Files cut to the clipboard look cut (a pale icon) once the clipboard has them, and
/// stop when it lets them go.
#[test]
fn cut_files_look_cut_until_the_clipboard_lets_them_go() {
    let mut h = Harness::new();
    ui::click(&h.ui.window, h.row(1).x, h.row(1).y);
    ui::chord(&h.ui.window, &[Key::Control], "x");
    let request = match h.commands.borrow().last() {
        Some(Command::CutFiles { request, .. }) => *request,
        other => panic!("Ctrl+X must cut the focused file: {other:?}"),
    };
    let dimmed = |h: &Harness| -> Vec<bool> {
        let rows = h.ui.window.get_left_rows();
        (0..rows.row_count())
            .filter_map(|row| rows.row_data(row))
            .filter(|row| !row.parent_entry)
            .map(|row| row.dim_icon)
            .collect()
    };
    assert_eq!(
        dimmed(&h),
        [false, false, false],
        "not before the clipboard has them"
    );
    h.apply(Event::DesktopActionFinished {
        request,
        result: Ok(DesktopActionResult::ClipboardCopied),
    });
    assert_eq!(dimmed(&h), [true, false, false]);
    h.apply(Event::FileClipboardReleased);
    assert_eq!(dimmed(&h), [false, false, false]);
}

#[test]
fn native_cut_paste_requires_move_confirmation_before_shared_queue_admission() {
    clipboard_move(true);
}

#[test]
fn a_clipboard_move_keeps_links_unless_the_user_chooses_to_copy_their_files() {
    clipboard_move(false);
}

fn clipboard_move(follow_directory_links: bool) {
    let mut h = Harness::new();
    ui::click(&h.ui.window, h.row(1).x, h.row(1).y);
    ui::chord(&h.ui.window, &[Key::Control], "x");
    assert!(matches!(
        h.commands.borrow().last(),
        Some(Command::CutFiles { .. })
    ));
    h.commands.borrow_mut().clear();
    ui::chord(&h.ui.window, &[Key::Control], "v");
    let request = h
        .commands
        .borrow()
        .iter()
        .find_map(|command| match command {
            Command::ReadFileClipboard { request, .. } => Some(*request),
            _ => None,
        })
        .unwrap();
    h.commands.borrow_mut().clear();
    h.apply(Event::ClipboardFilesRead {
        request,
        destination: h.base.clone(),
        result: Ok(FileClipboard {
            paths: vec![h.base.join("a.txt")],
            intent: FileClipboardIntent::Move,
        }),
    });
    assert!(h.ui.window.get_copy_draft_move());
    assert!(!h.ui.window.get_copy_draft_token().is_empty());
    assert_eq!(
        h.windows.borrow().len(),
        1,
        "Move confirmation must reuse the main adapter"
    );
    assert!(h.ui.window.get_embedded_modal_open());
    assert!(!h.ui.window.get_dialog_input_blocked());
    assert_eq!(
        WindowInner::from_pub(h.ui.window.window())
            .active_popups()
            .iter()
            .filter(|popup| !matches!(popup.window_kind, WindowKind::ToolTip))
            .count(),
        1,
        "Move confirmation must be an active main-window popup"
    );
    assert!(h.commands.borrow().iter().all(|command| !matches!(
        command,
        Command::EnqueueCopy(_)
            | Command::EnqueueMove(_)
            | Command::EnqueueClipboardMove(_)
            | Command::EnqueueCopyWithOptions(_)
    )));
    let native = h.windows.borrow()[0].clone();
    let links = modeless::accessible_popup_item(
        &native,
        AccessibleRole::Combobox,
        crate::support::link_option::LABEL,
    )
    .filter(|item| item.is_visible());
    assert_eq!(
        links.is_some(),
        crate::support::link_option::shown(true),
        "a clipboard Move shows the link choice as a Copy does"
    );
    if let Some(links) = links {
        // No backend answers which default the destination has: links stay links.
        assert_eq!(
            links
                .accessible_string_property(AccessibleStringProperty::Value)
                .unwrap(),
            crate::support::link_option::KEEP_LINKS
        );
        if follow_directory_links {
            // From the destination field past Browse beside it to the choice, the
            // first option.
            owned_windows::child_key(&h.windows, Key::Tab);
            owned_windows::child_key(&h.windows, Key::Tab);
            owned_windows::child_key(&h.windows, Key::UpArrow);
            assert_eq!(
                links
                    .accessible_string_property(AccessibleStringProperty::Value)
                    .unwrap(),
                crate::support::link_option::COPY_FILES
            );
        }
    }
    owned_windows::child_key(&h.windows, Key::Return);
    h.draw();
    let commands = h.commands.borrow();
    let options = commands
        .iter()
        .find_map(|command| match command {
            Command::EnqueueCopyWithOptions(options) => Some(options),
            _ => None,
        })
        .expect("explicit Enter must admit the captured clipboard Move");
    assert_eq!(
        options.links,
        crate::support::link_option::sent(true, follow_directory_links)
    );
    let CopyOptionsInput::Native(request) = &options.input else {
        panic!("clipboard Move requires its native request");
    };
    assert_eq!(request.intent, TransferIntent::Move);
    assert_eq!(
        request.metadata,
        TransferMetadataPolicy::PreserveTimesAndAttributes
    );
    let MetadataTransferInput::Clipboard(request) = &request.input else {
        panic!("clipboard Move must preserve its captured clipboard");
    };
    assert_eq!(request.clipboard.paths, vec![h.base.join("a.txt")]);
    assert_eq!(request.destination, h.base);
    assert!(h.ui.window.get_copy_draft_token().is_empty());
    assert!(!h.ui.window.get_embedded_modal_open());
    assert!(
        WindowInner::from_pub(h.ui.window.window())
            .active_popups()
            .iter()
            .all(|popup| matches!(popup.window_kind, WindowKind::ToolTip)),
        "Enter must retire the admitted Move confirmation popup"
    );
}

#[test]
fn actual_right_click_preserves_group_and_fallback_copy_uses_captured_selection() {
    let mut h = Harness::new();
    h.ui.window.invoke_bulk_selection(0, 0);
    let a = h.base.join("a.txt");
    let folder = h.base.join("文件夹");
    selection::acknowledge(&h.presenter, &h.commands, PaneId::Left, &[&a, &folder]);
    for mode in 0..3 {
        h.ui.window.invoke_view_mode(0, mode);
        h.draw();
        h.commands.borrow_mut().clear();
        let point = ui::root_position(&h.ui.window, "a.txt", AccessibleRole::ListItem);
        h.right(point, true);
        h.draw();
        h.right(point, false);
        let request = h.menu_request();
        {
            let captured = h.commands.borrow();
            let Command::ShowShellMenu {
                files,
                target,
                position,
                ..
            } = captured.last().unwrap()
            else {
                unreachable!()
            };
            assert_eq!(files.selection.len(), 2);
            assert_eq!(*target, ShellMenuTarget::Items);
            assert_eq!(position.x, point.x.round() as i32);
            assert_eq!(position.y, point.y.round() as i32);
        }
        h.apply(Event::ShellMenuFinished {
            request,
            result: Ok(ShellMenuOutcome::Unavailable),
        });
        h.commands.borrow_mut().clear();
        ui::click_popup(&h.ui.window, "Copy", AccessibleRole::Button);
        let captured = h.commands.borrow();
        let Command::CopyFiles { files, .. } = captured.last().unwrap() else {
            unreachable!()
        };
        assert_eq!(files.selection.len(), 2);
        assert!(files.selection.contains_path(&a));
        assert!(files.selection.contains_path(&folder));
    }
}

#[test]
fn row_refresh_invalidates_a_held_right_click_and_drive_picker_targets_its_root() {
    let mut h = Harness::new();
    let point = h.row(1);
    h.right(point, true);
    h.ui.window.invoke_action(0, 3);
    h.complete();
    h.commands.borrow_mut().clear();
    h.right(point, false);
    assert!(
        h.commands
            .borrow()
            .iter()
            .all(|command| !matches!(command, Command::ShowShellMenu { .. }))
    );
    let drive = h.base.ancestors().last().unwrap().to_owned();
    h.apply(Event::VolumesUpdated(vec![Volume {
        id: "test-drive".into(),
        label: "Test drive".into(),
        root: drive.clone(),
    }]));
    h.commands.borrow_mut().clear();
    let point = ui::root_position(&h.ui.window, "Drive or volume", AccessibleRole::Combobox);
    h.right(point, true);
    h.right(point, false);
    let captured = h.commands.borrow();
    let Command::ShowShellMenu { files, target, .. } = captured.last().unwrap() else {
        panic!("the closed drive picker needs a root context menu")
    };
    assert_eq!(*target, ShellMenuTarget::Drive);
    assert_eq!(files.fallback.as_ref(), Some(&drive));
    assert!(files.selection.is_empty());
}

#[test]
fn drive_menu_delivered_while_the_presenter_is_borrowed_opens_on_the_next_tick() {
    let mut h = Harness::new();
    let drive = h.base.ancestors().last().unwrap().to_owned();
    h.apply(Event::VolumesUpdated(vec![Volume {
        id: "test-drive".into(),
        label: "Test drive".into(),
        root: drive.clone(),
    }]));
    let token =
        h.ui.window
            .get_left_locations()
            .iter()
            .find(|row| row.is_drive)
            .expect("the drive button")
            .identity;
    h.commands.borrow_mut().clear();
    {
        // A refresh holds this shared borrow while Slint can still deliver input.
        let _refreshing = h.presenter.borrow();
        h.ui.window
            .invoke_drive_context_menu(0, token, 10.0, 10.0, false, false);
        assert!(
            h.commands.borrow().is_empty(),
            "nothing runs inside the borrow"
        );
    }
    slint::platform::update_timers_and_animations();
    let captured = h.commands.borrow();
    let Some(Command::ShowShellMenu { files, target, .. }) = captured.last() else {
        panic!("the deferred drive menu opens on the next tick: {captured:?}")
    };
    assert_eq!(*target, ShellMenuTarget::Drive);
    assert_eq!(files.fallback.as_ref(), Some(&drive));
}

#[test]
fn copy_conflict_native_choices_cancel_and_later_keep_exact_job_identity() {
    let mut h = conflicts::Harness::new();
    for (index, label) in ["Skip", "Skip all", "Copy as"].into_iter().enumerate() {
        let (id, version) = h.open(index as u64 + 4, false, false);
        if index == 2 {
            h.type_name("renamed 文档.txt");
        }
        let child = h.ui.child();
        h.ui.click(label);
        match (index, h.decision(id, version)) {
            (0, CopyChoice::Skip) | (1, CopyChoice::SkipAll) => {}
            (2, CopyChoice::Rename(name)) => assert_eq!(name, "renamed 文档.txt"),
            (_, choice) => panic!("{label} emitted {choice:?}"),
        }
        assert!(!child.window().is_visible());
    }

    let (id, version) = h.open(20, false, false);
    let child = h.ui.child();
    h.ui.click_owner(5.0, 5.0);
    h.ui.draw();
    assert!(
        child.window().is_visible(),
        "outside click leaves the modeless decision open"
    );
    assert!(h.commands.borrow().is_empty());
    h.ui.click("Decide later");
    assert!(!child.window().is_visible());
    assert!(
        h.commands.borrow().is_empty(),
        "Later must not send a decision"
    );
    h.refresh();
    assert_eq!(
        h.ui.visible_count(),
        h.ui.window
            .get_operations()
            .iter()
            .filter(|row| row.active)
            .count(),
        "operation progress remains; refresh must not reopen the deferred decision"
    );
    h.ui.window
        .invoke_resolve_copy(format!("copy-job:{}", id.0).into());
    h.ui.draw();
    let reopened = h.ui.child();
    assert!(!Rc::ptr_eq(&child, &reopened));
    assert_eq!(
        h.ui.window.get_copy_token(),
        format!("copy:{}:{version}", id.0)
    );
    // Escape and the native X close only the window, like Decide later; the
    // footer Cancel job of the reopened decision cancels this exact job.
    h.ui.key(Key::Escape);
    assert!(!reopened.window().is_visible());
    assert!(
        h.commands.borrow().is_empty(),
        "Escape must not send a decision"
    );
    h.ui.window
        .invoke_resolve_copy(format!("copy-job:{}", id.0).into());
    h.ui.draw();
    h.ui.click("Cancel job");
    assert!(matches!(h.decision(id, version), CopyChoice::Cancel));

    let (id, version) = h.open(21, false, false);
    let child = h.ui.child();
    child.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(
        !child.window().is_visible(),
        "native X closes only the decision window"
    );
    assert!(
        h.commands.borrow().is_empty(),
        "native X must not send a decision"
    );
    h.ui.window
        .invoke_resolve_copy(format!("copy-job:{}", id.0).into());
    h.ui.draw();
    assert_eq!(
        h.ui.window.get_copy_token(),
        format!("copy:{}:{version}", id.0)
    );
    h.ui.click("Cancel job");
    assert!(matches!(h.decision(id, version), CopyChoice::Cancel));
}

#[test]
fn overwrite_cards_never_enlarge_row_icons() {
    let mut h = conflicts::Harness::new();
    let key = IconKey::for_path(std::path::Path::new("original.txt"), EntryKind::File);
    let row = [237, 11, 199, 255];
    h.state.borrow_mut().apply(Event::IconLoaded {
        key: key.clone().sized(20),
        pixels: Arc::new(IconPixels::new(20, 20, row.repeat(400)).unwrap()),
    });
    h.open(1, true, false);
    let pixels = modeless::render(&h.ui.child(), 700, 400, "overwrite-before-icon");
    assert!(
        !pixels.iter().any(|p| [p.r, p.g, p.b] == row[..3]),
        "a list row bitmap must never be stretched across the 64px card"
    );
    let sync = |h: &conflicts::Harness, accept: bool| {
        let sent = RefCell::new(Vec::new());
        h.state.borrow_mut().sync_conflict_icons(
            &h.ui.window.get_copy_token(),
            h.ui.window.invoke_visible_conflict_edge(),
            &|command| {
                let Command::SetConflictIcons(keys) = command else {
                    panic!("expected only a conflict icon request")
                };
                sent.borrow_mut().push(keys);
                accept
            },
        );
        sent.into_inner()
    };
    let normal = key.clone().sized(64);
    for accept in [false, true] {
        assert_eq!(
            sync(&h, accept),
            [vec![normal.clone()]],
            "same type on both cards"
        );
    }
    assert!(sync(&h, true).is_empty());
    let marker = [17, 211, 183, 255];
    let deliver = |key: IconKey, color: [u8; 4]| {
        let size = u32::from(key.size);
        h.state.borrow_mut().apply(Event::ConflictIconLoaded {
            key,
            pixels: Arc::new(
                IconPixels::new(size, size, color.repeat((size * size) as usize)).unwrap(),
            ),
        });
        h.ui.window.invoke_refresh_decision_windows();
    };
    deliver(normal.clone(), marker);
    let child = h.ui.child();
    let pixels = modeless::render(&child, 700, 400, "overwrite-sharp-icons");
    assert_eq!(
        pixels
            .iter()
            .filter(|p| [p.r, p.g, p.b] == marker[..3])
            .count(),
        2 * 64 * 64
    );
    // The main window remains on the original monitor.
    for (scale_factor, size) in [(1.25, 80), (1.5, 96), (2.0, 128)] {
        child
            .window()
            .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor });
        assert_eq!(sync(&h, true), [vec![key.clone().sized(size)]]);
        deliver(key.clone().sized(size), marker);
        deliver(normal.clone(), row);
        let width = (700.0 * scale_factor) as usize;
        let height = (400.0 * scale_factor) as usize;
        let mut dense = vec![slint::Rgb8Pixel::default(); width * height];
        child.window().request_redraw();
        child.window().dispatch_event(WindowEvent::Resized {
            size: slint::LogicalSize::new(700.0, 400.0),
        });
        child.draw_if_needed(|renderer| {
            renderer.render(&mut dense, width);
        });
        assert_eq!(
            dense
                .iter()
                .filter(|p| [p.r, p.g, p.b] == marker[..3])
                .count(),
            2 * usize::from(size).pow(2),
            "both cards at {scale_factor}x"
        );
    }
    child
        .window()
        .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
    h.ui.click("Skip");
    assert_eq!(sync(&h, true), [Vec::<IconKey>::new()]);
    h.open(2, false, true);
    assert_eq!(sync(&h, true), [vec![IconKey::folder().sized(64)]]);
}

#[test]
fn overwrite_cards_reject_enlarged_shell_bitmaps_in_the_cache_and_on_delivery() {
    let mut h = conflicts::Harness::new();
    let key = IconKey::for_path(std::path::Path::new("original.txt"), EntryKind::File);
    let marker = [237, 11, 199, 255];
    let enlarged = |size| {
        let mut pixels =
            IconPixels::new(size, size, marker.repeat((size * size) as usize)).unwrap();
        pixels.source_edge = 48;
        Arc::new(pixels)
    };
    h.state.borrow_mut().apply(Event::IconLoaded {
        key: key.clone().sized(96),
        pixels: enlarged(96),
    });
    h.open(1, true, false);
    let check = |name| {
        let pixels = modeless::render(&h.ui.child(), 700, 400, name);
        assert!(
            !pixels.iter().any(|p| [p.r, p.g, p.b] == marker[..3]),
            "{name}"
        );
    };
    check("overwrite-enlarged-tile");
    h.state
        .borrow_mut()
        .sync_conflict_icons(&h.ui.window.get_copy_token(), 64, &|_| true);
    h.state.borrow_mut().apply(Event::ConflictIconLoaded {
        key: key.sized(64),
        pixels: enlarged(64),
    });
    h.ui.window.invoke_refresh_decision_windows();
    check("overwrite-enlarged-reply");
}

#[test]
fn overwrite_cards_filter_large_previews_before_drawing() {
    let mut h = conflicts::Harness::new();
    h.open(1, true, false);
    let token = h.ui.window.invoke_visible_copy_conflict();
    let rows = h
        .state
        .borrow_mut()
        .thumbnail_targets_with_conflict([(0, 0); 2], ["", ""], &token);
    // At 4:1 reduction, nearest-neighbour rendering would sample one solid
    // colour. A filtered card shows the average of both stripes.
    let rgba = [240, 0, 160, 255, 0, 200, 200, 255].repeat(256 * 128 / 2);
    assert!(h.state.borrow_mut().receive_thumbnail_at_resolution(
        &rows[0].identity,
        0,
        256,
        128,
        256,
        &rgba
    ));
    h.ui.window.invoke_refresh_decision_windows();
    let pixels = modeless::render(&h.ui.child(), 700, 400, "overwrite-filtered-preview");
    let blended = pixels
        .iter()
        .filter(|p| p.r.abs_diff(120) <= 2 && p.g.abs_diff(100) <= 2 && p.b.abs_diff(180) <= 2)
        .count();
    assert!(blended >= 56 * 32, "only {blended} blended pixels");
}

#[test]
fn copy_conflict_previews_update_independently_and_retire_with_the_question() {
    let mut h = conflicts::Harness::new();
    let targets = |h: &conflicts::Harness| {
        let token = h.ui.window.invoke_visible_copy_conflict();
        h.state
            .borrow_mut()
            .thumbnail_targets_with_conflict([(0, 0); 2], ["", ""], &token)
    };
    let colors = [[241, 17, 199, 255], [17, 241, 199, 255]];
    let painted = |h: &conflicts::Harness, name| {
        let pixels = modeless::render(&h.ui.child(), 700, 400, name);
        colors.map(|color| {
            let marker = |p: &slint::Rgb8Pixel| [p.r, p.g, p.b] == color[..3];
            let first = pixels.iter().position(marker)?;
            let last = pixels.iter().rposition(marker)?;
            // A 2:1 frame must fit the 64px square without being stretched.
            assert_eq!(last % 700 - first % 700 + 1, 64);
            assert_eq!(last / 700 - first / 700 + 1, 32);
            Some(last % 700 + 1)
        })
    };
    assert!(h.ui.window.invoke_visible_copy_conflict().is_empty());
    h.open(1, true, false);
    let rows = targets(&h);
    assert_eq!(rows.len(), 2);
    assert_eq!(painted(&h, "conflict-icons"), [None, None]);
    for (i, folder) in ["conflict source", "conflict destination"]
        .iter()
        .enumerate()
    {
        let row = &rows[i];
        assert_eq!(row.edge, 256);
        assert!(
            matches!(&row.content, midnight_ui::ThumbnailContent::LocalOnly(path)
            if path == &std::env::temp_dir().join(folder).join("original.txt"))
        );
        assert!(h.state.borrow_mut().receive_thumbnail_at_resolution(
            &row.identity,
            0,
            2,
            1,
            96,
            &colors[i].repeat(2)
        ));
        midnight_ui::refresh_thumbnail_rows(
            &h.ui.window,
            &h.state.borrow(),
            std::slice::from_ref(&row.identity),
        );
        let edges = painted(&h, ["conflict-source-only", "conflict-previews"][i]);
        for (side, label) in ["Source", "Existing destination"].into_iter().enumerate() {
            let heading = h.ui.item(label, AccessibleRole::Text);
            let origin = heading.map_to_native_window(heading.geometry().origin);
            let expected = (side <= i).then_some(origin.x.round() as usize - 6);
            assert_eq!(edges[side], expected, "thumbnail before {label}");
        }
    }
    assert!(h.commands.borrow().is_empty());
    h.ui.click("Skip");
    assert!(h.ui.window.invoke_visible_copy_conflict().is_empty());
    h.open_with_intent(2, true, false, TransferIntent::Move);
    assert_eq!(targets(&h).len(), 2);
    assert!(!h.state.borrow_mut().receive_thumbnail_at_resolution(
        &rows[0].identity,
        0,
        2,
        1,
        192,
        &colors[0].repeat(2)
    ));
    assert_eq!(painted(&h, "conflict-move-icons"), [None, None]);
    h.ui.click("Skip");
    h.open(3, false, true);
    assert!(targets(&h).is_empty());
}

#[test]
fn copy_conflict_compare_keeps_the_job_and_typed_name_pending() {
    let mut h = conflicts::Harness::new();
    let tokens = Rc::new(RefCell::new(Vec::new()));
    let captured = tokens.clone();
    h.ui.window.on_compare_conflict(move |token| {
        captured.borrow_mut().push(token);
        Default::default()
    });
    for (version, intent) in [(1, TransferIntent::Copy), (2, TransferIntent::Move)] {
        let (id, version) = h.open_with_intent(version, true, false, intent);
        let child = h.ui.child();
        h.type_name("renamed.txt");
        h.ui.click("Compare files");
        assert_eq!(
            tokens.borrow_mut().pop().unwrap(),
            format!("copy:{}:{version}", id.0)
        );
        assert!(child.window().is_visible());
        assert!(h.commands.borrow().is_empty());
        h.ui.click(if intent == TransferIntent::Move {
            "Move as"
        } else {
            "Copy as"
        });
        assert!(
            matches!(h.decision(id, version), CopyChoice::Rename(name) if name == "renamed.txt")
        );
    }
    h.open(3, false, true);
    assert!(
        modeless::accessible_item(&h.ui.child(), AccessibleRole::Button, "Compare files").is_none()
    );
}

#[test]
fn keep_replaced_files_updates_an_open_conflict_before_consent() {
    let mut h = conflicts::Harness::new();
    let (id, version) = h.open(1, true, false);
    let body = h.ui.window.get_copy_body();
    assert!(body.contains("without keeping a recovery copy"));
    h.ui.item(&body, AccessibleRole::Text);
    h.state
        .borrow_mut()
        .apply(Event::PreferencesLoaded(Ok(Box::new(
            AcceptedPreferences {
                preferences: UserPreferences {
                    keep_replaced_files: true,
                    ..Default::default()
                },
                comparators: FileComparatorSnapshot::default(),
            },
        ))));
    h.refresh();
    let body = h.ui.window.get_copy_body();
    assert!(body.contains("private recovery folder"));
    h.ui.item(&body, AccessibleRole::Text);
    h.ui.click("Replace");
    assert!(matches!(
        h.decision(id, version),
        CopyChoice::Replace {
            all: false,
            keep_original: true
        }
    ));
}

#[test]
fn enter_replaces_a_file_merges_a_folder_and_skips_when_neither_is_offered() {
    let mut h = conflicts::Harness::new();
    for (version, intent) in [(1, TransferIntent::Copy), (2, TransferIntent::Move)] {
        let (id, version) = h.open_with_intent(version, true, false, intent);
        h.ui.key(Key::Return);
        assert!(matches!(
            h.decision(id, version),
            CopyChoice::Replace {
                all: false,
                keep_original: false
            }
        ));
    }
    // As in Salamander, whose folder question defaults to Yes (merge).
    let (id, version) = h.open(3, false, true);
    h.ui.key(Key::Return);
    assert!(matches!(
        h.decision(id, version),
        CopyChoice::Merge { all: false }
    ));
    let (id, version) = h.open(5, false, false);
    h.ui.key(Key::Return);
    assert!(matches!(h.decision(id, version), CopyChoice::Skip));
    let (id, version) = h.open(4, true, false);
    h.type_name("alternate.txt");
    h.ui.key(Key::Return);
    assert!(matches!(h.decision(id, version), CopyChoice::Rename(name) if name == "alternate.txt"));
}

#[test]
fn move_conflict_names_the_operation_and_sends_the_alternate_name() {
    let mut h = conflicts::Harness::new();
    let (id, version) = h.open_with_intent(9, true, false, TransferIntent::Move);
    let source = h.ui.window.get_copy_source_details();
    let target = h.ui.window.get_copy_target_details();
    assert!(source.directory.ends_with("conflict source"));
    assert!(target.directory.ends_with("conflict destination"));
    h.type_name("moved 文档.txt");
    h.ui.click("Move as");
    assert!(
        matches!(h.decision(id, version), CopyChoice::Rename(name) if name == "moved 文档.txt")
    );
}

#[test]
fn copy_conflict_exposes_separate_recovery_and_merge_choices() {
    let mut h = conflicts::Harness::new();
    for (index, (replace, label)) in [
        (true, "Replace"),
        (true, "Replace all"),
        (false, "Merge folders"),
        (false, "Merge all folders"),
    ]
    .into_iter()
    .enumerate()
    {
        let (id, version) = h.open(index as u64 + 2, replace, !replace);
        let child = h.ui.child();
        h.ui.click(label);
        match (index, h.decision(id, version)) {
            (
                0,
                CopyChoice::Replace {
                    all: false,
                    keep_original: false,
                },
            )
            | (
                1,
                CopyChoice::Replace {
                    all: true,
                    keep_original: false,
                },
            )
            | (2, CopyChoice::Merge { all: false })
            | (3, CopyChoice::Merge { all: true }) => {}
            (_, choice) => panic!("{label} emitted {choice:?}"),
        }
        assert!(!child.window().is_visible());
    }
}

#[test]
fn fallback_menu_escape_and_outside_click_release_the_captured_menu() {
    let mut h = Harness::new();
    for escape in [true, false] {
        let point = h.row(1);
        h.right(point, true);
        h.right(point, false);
        let request = h.menu_request();
        h.apply(Event::ShellMenuFinished {
            request,
            result: Ok(ShellMenuOutcome::Unavailable),
        });
        assert!(ui::has_popup(&h.ui.window));
        h.commands.borrow_mut().clear();
        if escape {
            ui::key(&h.ui.window, Key::Escape);
        } else {
            ui::click(&h.ui.window, 5.0, 5.0);
        }
        h.draw();
        assert!(!ui::has_popup(&h.ui.window));
        assert!(h.ui.window.get_file_menu_token().is_empty());
        assert!(
            h.commands.borrow().is_empty(),
            "dismissal never invokes a file action"
        );
    }
}

#[test]
fn busy_fallback_menu_action_releases_the_captured_menu() {
    let mut h = Harness::new();
    let point = h.row(1);
    h.right(point, true);
    h.right(point, false);
    h.apply(Event::ShellMenuFinished {
        request: h.menu_request(),
        result: Ok(ShellMenuOutcome::Unavailable),
    });
    assert!(ui::has_popup(&h.ui.window));
    h.commands.borrow_mut().clear();
    // Hold the fixture's only owned-command scope, as a full reclamation batch
    // does, so the chosen action cannot run.
    let held = (h.begin)().expect("no owned action is running");
    ui::click_popup(&h.ui.window, "Copy", AccessibleRole::Button);
    drop(held);
    h.draw();
    assert!(
        h.commands.borrow().is_empty(),
        "the refused action must not run"
    );
    assert_eq!(h.ui.window.get_message_title().as_str(), "File action busy");
    assert!(
        h.ui.window.get_file_menu_token().is_empty(),
        "the refused action must still release the captured menu"
    );
    ui::key(&h.ui.window, Key::Escape);
    h.draw();
    assert!(
        !ui::has_popup(&h.ui.window),
        "Escape closes the busy notice"
    );
    h.right(point, true);
    h.right(point, false);
    assert!(
        matches!(
            h.commands.borrow().last(),
            Some(Command::ShowShellMenu { .. })
        ),
        "a later right-click must open a new menu"
    );
}

/// An opaque captured source: the UI hands it on and never resolves its targets.
#[derive(Debug)]
struct OpaqueSource(FileClipboardIntent);
impl CapturedClipboardFiles for OpaqueSource {
    fn intent(&self) -> FileClipboardIntent {
        self.0
    }
    fn resolve(&self, _: &Cancellation) -> Result<FileClipboard, FsError> {
        panic!("the UI must not resolve captured tree targets")
    }
}

/// The tree-mode counterpart of `busy_fallback_menu_action_releases_the_captured_menu`:
/// a busy action cancels the captured tree menu, whose owner then waits in its slot
/// for the next owned action to retire it, so that action can open a new menu.
/// Meanwhile the released menu blocks no other context menu.
#[test]
fn busy_tree_fallback_menu_action_releases_the_captured_menu() {
    let mut h = Harness::new();
    let drive = h.base.ancestors().last().unwrap().to_owned();
    h.apply(Event::VolumesUpdated(vec![Volume {
        id: "test-drive".into(),
        label: "Test drive".into(),
        root: drive.clone(),
    }]));
    let disclosure = ui::root_position(
        &h.ui.window,
        "Discover folders in 文件夹",
        AccessibleRole::Button,
    );
    ui::click(&h.ui.window, disclosure.x, disclosure.y);
    let root = h
        .commands
        .borrow()
        .iter()
        .find_map(|command| match command {
            Command::Tree(command) => match command.as_ref() {
                TreeCommand::Enable { root, .. } => Some(root.clone()),
                _ => None,
            },
            _ => None,
        })
        .expect("the disclosure must request a backend tree session");
    let folder = root
        .entries
        .iter()
        .find(|entry| entry.kind == EntryKind::Directory)
        .expect("the listing has a folder")
        .clone();
    let mut display = folder.clone();
    display.id = EntryId(7);
    let stamp = TreeViewStamp {
        pane: PaneId::Left,
        navigation: root.navigation,
        session: TreeSessionId(19),
        revision: TreeRevision(1),
    };
    let row = TreeDisplayRow {
        id: TreeRowId(7),
        entry: display,
        parent: None,
        depth: 0,
        disclosure: TreeDisclosure::Unknown,
        expanded: false,
        selectable: true,
        navigable: true,
        context_only: false,
        error: None,
        error_details: None,
        original_root_entry: Some(folder.id),
        prefix_end: 0,
        search_match: false,
    };
    let view =
        Arc::new(TreeProjection::new(root, stamp, TreeLayoutRevision(1), vec![row]).unwrap());
    let selection = Arc::new(TreeSelectionSnapshot::from_bits(view.clone(), vec![0]).unwrap());
    h.apply(Event::Tree(Box::new(TreeEvent::Published(
        TreePublication::new(view, SelectionRevision(0), selection).unwrap(),
    ))));
    let position =
        h.ui.window
            .get_left_rows()
            .iter()
            .position(|row| row.name == "文件夹")
            .expect("the adopted tree shows the folder");
    let point = h.row(position);
    let menu_capture = |h: &Harness| {
        h.commands
            .borrow()
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::Tree(command) => match command.as_ref() {
                    TreeCommand::Clipboard(request) => Some(request.clone()),
                    _ => None,
                },
                _ => None,
            })
    };
    h.commands.borrow_mut().clear();
    h.right(point, true);
    h.right(point, false);
    let capture = menu_capture(&h).expect("a tree right-click captures its occurrence");
    assert_eq!(capture.scope, TreeClipboardScope::Dragged(TreeRowId(7)));
    h.apply(Event::Tree(Box::new(TreeEvent::Clipboard {
        stamp: capture.view.stamp,
        request: capture.request,
        result: Ok(Arc::new(OpaqueSource(capture.intent))),
    })));
    let request = h
        .commands
        .borrow()
        .iter()
        .find_map(|command| match command {
            Command::ShowCapturedShellMenu { request, .. } => Some(*request),
            _ => None,
        })
        .expect("the captured occurrence opens the system menu");
    h.apply(Event::ShellMenuFinished {
        request,
        result: Ok(ShellMenuOutcome::Unavailable),
    });
    assert!(ui::has_popup(&h.ui.window));
    assert!(!h.ui.window.get_file_menu_token().is_empty());
    h.commands.borrow_mut().clear();
    // Hold the fixture's only owned-command scope, as a full reclamation batch
    // does, so the chosen action cannot run.
    let held = (h.begin)().expect("no owned action is running");
    ui::click_popup(&h.ui.window, "Copy", AccessibleRole::Button);
    // The batch stays full while the deferred dismissal runs, so no owned action
    // can retire the released owner yet.
    h.draw();
    assert!(
        h.commands.borrow().is_empty(),
        "the refused action must not run"
    );
    assert_eq!(h.ui.window.get_message_title().as_str(), "File action busy");
    assert!(
        h.ui.window.get_file_menu_token().is_empty(),
        "the refused action must still release the captured tree menu"
    );
    assert!(
        capture.cancel.is_cancelled(),
        "the released tree menu cancels its capture"
    );
    // The released owner waits in its slot. A drive menu is not an owned action
    // and must not be refused because of it (the busy notice blocks pointer input,
    // so the picker's callback is invoked directly).
    let token =
        h.ui.window
            .get_left_locations()
            .iter()
            .find(|row| row.is_drive)
            .expect("the drive button")
            .identity;
    h.ui.window
        .invoke_drive_context_menu(0, token, 10.0, 10.0, false, false);
    let drive_menu = match h.commands.borrow().last() {
        Some(Command::ShowShellMenu {
            request,
            target: ShellMenuTarget::Drive,
            files,
            ..
        }) => {
            assert_eq!(files.fallback.as_ref(), Some(&drive));
            *request
        }
        other => panic!("the drive picker must open its root menu: {other:?}"),
    };
    drop(held);
    h.apply(Event::ShellMenuFinished {
        request: drive_menu,
        result: Ok(ShellMenuOutcome::Dismissed),
    });
    ui::key(&h.ui.window, Key::Escape);
    h.draw();
    assert!(
        !ui::has_popup(&h.ui.window),
        "Escape closes the busy notice"
    );
    h.right(point, true);
    h.right(point, false);
    let next = menu_capture(&h).expect("the next right-click must open a new tree menu");
    assert_eq!(next.scope, TreeClipboardScope::Dragged(TreeRowId(7)));
    assert!(!next.cancel.is_cancelled());
}

#[test]
fn fallback_menu_dismissal_blocks_batched_keyboard_and_accessibility_actions() {
    let mut h = Harness::new();
    for escape in [true, false] {
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        let point = h.row(1);
        h.right(point, true);
        h.right(point, false);
        h.apply(Event::ShellMenuFinished {
            request: h.menu_request(),
            result: Ok(ShellMenuOutcome::Unavailable),
        });
        let copy = ui::popup_item(&h.ui.window, "Copy", AccessibleRole::Button);
        h.commands.borrow_mut().clear();
        if escape {
            ui::key(&h.ui.window, Key::Escape);
            ui::key(&h.ui.window, Key::Return);
            ui::key(&h.ui.window, Key::Space);
        } else {
            h.ui.window
                .window()
                .dispatch_event(WindowEvent::WindowActiveChanged(false));
        }
        // Dismissal has reached the component, but the exact-token retirement
        // timer has not run. Even a previously captured accessibility item is inert.
        assert!(!h.ui.window.get_file_menu_token().is_empty());
        copy.accessible_action(&AccessibilityAction::Default);
        assert!(h.commands.borrow().is_empty());
        h.draw();
        assert!(!ui::has_popup(&h.ui.window));
        assert!(h.ui.window.get_file_menu_token().is_empty());
        assert!(h.commands.borrow().is_empty());
    }
}

#[test]
fn copy_progress_can_take_focus_from_a_fallback_menu_without_reentrant_borrow() {
    let mut h = Harness::new();
    h.ui.window.invoke_file_clipboard(0, 1);
    let request = match h.commands.borrow().last().unwrap() {
        Command::ReadFileClipboard { request, .. } => *request,
        _ => unreachable!(),
    };
    let point = h.row(1);
    h.right(point, true);
    h.right(point, false);
    h.apply(Event::ShellMenuFinished {
        request: h.menu_request(),
        result: Ok(ShellMenuOutcome::Unavailable),
    });
    assert!(ui::has_popup(&h.ui.window));
    h.apply(Event::ClipboardFilesRead {
        request,
        destination: h.base.clone(),
        result: Ok(FileClipboard {
            paths: vec![h.base.join("source.txt")],
            intent: FileClipboardIntent::Copy,
        }),
    });
    assert!(
        !h.ui.window.get_operations_visible(),
        "copy owns separate progress"
    );
    let children: Vec<_> = h
        .windows
        .borrow()
        .iter()
        .skip(1)
        .filter(|window| window.window().is_visible())
        .cloned()
        .collect();
    assert_eq!(
        children.len(),
        1,
        "the copy must open its own visible progress window"
    );
    let progress = &children[0];
    assert!(!Rc::ptr_eq(progress, &h.ui.native));
    // The progress window is a separate native window. MinimalSoftwareWindow does
    // not emit the OS activation handoff, unlike the former owner popup. Keep the
    // presenter borrowed while focus leaves to verify dismissal stays deferred.
    {
        let _presenter = h.presenter.borrow();
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::WindowActiveChanged(false));
        progress
            .window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        assert!(!h.ui.window.get_file_menu_token().is_empty());
    }
    h.draw();
    assert!(!ui::has_popup(&h.ui.window));
    assert!(h.ui.window.get_file_menu_token().is_empty());
    assert!(progress.window().is_visible());
    assert!(
        h.commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::EnqueueCopy(_)))
    );
}
