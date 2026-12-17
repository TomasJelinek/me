//! Exercise mode changes through the actual picker and virtualized file cells.
#[path = "support/toolbar.rs"]
mod toolbar;
use crate::support::ui;

use i_slint_core::{
    accessibility::AccessibleStringProperty,
    item_tree::ItemRc,
    items::{AccessibleRole, ImageItem},
};
use midnight_core::{
    ArchiveAddress, ArchiveFormat, ArchiveListing, ArchiveLocation, ArchiveNode, Command,
    DirectoryIndex, Entry, EntryId, EntryKind, Event, PaneId, VirtualEntryId,
};
use midnight_ui::{FileRow, Presenter, Theme, install, refresh};
use slint::{
    ComponentHandle, Model, ModelNotify,
    platform::{Key, PointerEventButton},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

struct Rows {
    prefix: &'static str,
    reads: Cell<usize>,
    notify: ModelNotify,
    icon: slint::Image,
    revised: Cell<bool>,
}

impl Model for Rows {
    type Data = FileRow;
    fn row_count(&self) -> usize {
        10_000
    }
    fn row_data(&self, index: usize) -> Option<FileRow> {
        if index >= self.row_count() {
            return None;
        }
        self.reads.set(self.reads.get() + 1);
        Some(FileRow {
            identity: format!("{}-{index}", self.prefix).into(),
            name: format!(
                "{}-{index:05}{}",
                self.prefix,
                if index == 1 && self.revised.get() {
                    "-updated"
                } else {
                    ""
                }
            )
            .into(),
            size: "123 B".into(),
            modified_date: "2026-11-05".into(),
            icon: self.icon.clone(),
            selected: index == 1,
            cursor: index == 0,
            ..Default::default()
        })
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }
}

fn origin(item: &ItemRc) -> (f32, f32) {
    let point = item.map_to_native_window(item.geometry().origin);
    (point.x, point.y)
}

fn largest_icon(item: ItemRc) -> f32 {
    let mut height = if item.downcast::<ImageItem>().is_some() {
        item.geometry().height()
    } else {
        0.0
    };
    let mut child = item.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        height = height.max(largest_icon(item));
    }
    height
}

fn choose(ui: &mut ui::TestUi, pane: &str, mode: &str) {
    ui.window.set_active_pane(i32::from(pane == "Right"));
    let label = format!("{pane} panel view mode");
    ui::click_root(&ui.window, &label, AccessibleRole::Combobox);
    ui.draw();
    ui::click_popup(&ui.window, mode, AccessibleRole::Button);
    ui.draw();
}

fn open_columns(ui: &mut ui::TestUi, pane: PaneId) {
    let mut at = ui::root_position(&ui.window, "Sort by Name", AccessibleRole::Button);
    if pane == PaneId::Right {
        at.x += ui.window.get_right_list_left() - ui.window.get_left_list_left();
    }
    ui::pointer_button(&ui.window, at, PointerEventButton::Right, true);
    ui::pointer_button(&ui.window, at, PointerEventButton::Right, false);
    ui.draw();
}

fn column_checked(ui: &ui::TestUi, name: &str) -> bool {
    ui::popup_item(&ui.window, name, AccessibleRole::Checkbox)
        .accessible_string_property(AccessibleStringProperty::Checked)
        .is_some_and(|value| value.as_str() == "true")
}

#[test]
fn the_view_picker_no_longer_contains_column_configuration() {
    let mut ui = ui::TestUi::new();
    ui::click_root(&ui.window, "Left panel view mode", AccessibleRole::Combobox);
    ui.draw();
    assert!(ui::has_popup(&ui.window));
    assert!(
        ui::try_popup_item(&ui.window, "Show Attributes column", AccessibleRole::Button).is_none()
    );
    assert!(ui::try_popup_item(&ui.window, "Attributes", AccessibleRole::Checkbox).is_none());
}

#[test]
fn attributes_column_toggle_shows_native_and_archive_metadata_in_detailed_view() {
    let mut ui = ui::TestUi::bare();
    let folder = std::env::temp_dir();
    let state = Rc::new(RefCell::new(Presenter::new(folder.clone(), folder.clone())));
    state
        .borrow_mut()
        .apply(Event::PreferencesLoaded(Ok(Box::default())));
    let commands = Rc::new(RefCell::new(Vec::new()));
    let captured = commands.clone();
    install(
        &ui.window,
        state.clone(),
        Rc::new(move |command| {
            captured.borrow_mut().push(command);
            true
        }),
    );
    let navigation = |expected| {
        commands
            .borrow()
            .iter()
            .find_map(|command| match command {
                Command::Navigate {
                    pane, navigation, ..
                } if *pane == expected => Some(*navigation),
                _ => None,
            })
            .unwrap()
    };
    let mut file = Entry::new(EntryId(1), folder.join("native-file"), EntryKind::File);
    file.metadata.unix_mode = Some(0o100640);
    file.metadata.native_attributes = Some(0x21);
    let native: Arc<[Entry]> = vec![file].into();
    let archived: Arc<[Entry]> = vec![Entry::from_archive(ArchiveNode {
        id: VirtualEntryId {
            mount: 42,
            entry: 2,
        },
        parent: 1,
        raw_name: Arc::from(&b"archive-folder"[..]),
        display_name: "archive-folder".into(),
        kind: EntryKind::Directory,
        size: None,
        readable: true,
        modified: None,
        unix_mode: Some(0o750),
        windows_attributes: Some(0x10),
        access: Default::default(),
    })]
    .into();
    state.borrow_mut().apply(Event::ListingFinished {
        pane: PaneId::Left,
        navigation: navigation(PaneId::Left),
        index: Arc::new(DirectoryIndex::from_entries(&native)),
        entries: native,
    });
    state.borrow_mut().apply(Event::ArchiveListed {
        pane: PaneId::Right,
        navigation: navigation(PaneId::Right),
        result: Ok(ArchiveListing {
            location: ArchiveLocation {
                mount: None,
                address: ArchiveAddress {
                    nested: Vec::new(),
                    format: Some(ArchiveFormat::Tar),
                    provider: "fixture".into(),
                    container: folder.join("fixture.tar"),
                    source_version: vec![],
                    components: Vec::new(),
                },
                directory: 1,
                trail: vec![(1, "fixture.tar".into())],
            },
            index: Arc::new(DirectoryIndex::from_entries(&archived)),
            entries: archived,
        }),
    });
    refresh(&ui.window, &state.borrow());
    ui.draw();
    let row_has = |ui: &ui::TestUi, name, value| {
        let row = ui::root_item(&ui.window, name, AccessibleRole::ListItem);
        ui::visible_text_values(row)
            .iter()
            .any(|text| text == value)
    };
    let native_mode = if cfg!(windows) { "RA" } else { "-rw-r-----" };
    let archive_mode = "drwxr-x--- · D";
    assert!(!row_has(&ui, "native-file", native_mode));
    assert!(!row_has(&ui, "archive-folder", archive_mode));

    ui.resize(1920, 820);
    open_columns(&mut ui, PaneId::Right);
    assert_eq!(ui.window.get_active_pane(), PaneId::Right.index() as i32);
    for name in ["Attributes", "Creation time", "File type", "Link target"] {
        assert!(!column_checked(&ui, name));
        ui::click_popup(&ui.window, name, AccessibleRole::Checkbox);
        ui.draw();
        assert!(column_checked(&ui, name));
    }
    ui::key(&ui.window, Key::Escape);
    ui.draw();
    assert!(!ui::has_popup(&ui.window));
    assert_eq!(ui.window.get_focused_pane(), PaneId::Right.index() as i32);
    assert!(row_has(&ui, "native-file", native_mode));
    assert!(row_has(&ui, "archive-folder", archive_mode));
    for heading in ["Attributes", "Creation time", "File type", "Link target"] {
        assert!(ui::try_root_item(&ui.window, heading, AccessibleRole::Text).is_some());
    }
    assert!(commands.borrow().iter().any(|command| matches!(
        command, Command::SavePreferences { preferences, .. }
            if preferences.show_attributes_column && preferences.show_creation_time_column
                && preferences.show_file_type_column && preferences.show_link_target_column
    )));

    ui.resize(320, 600);
    assert!(!row_has(&ui, "native-file", native_mode));
    assert!(!row_has(&ui, "archive-folder", archive_mode));
    ui.resize(1920, 820);
    assert!(row_has(&ui, "archive-folder", archive_mode));

    for mode in ["Brief", "Thumbnails"] {
        choose(&mut ui, "Right", mode);
        assert!(row_has(&ui, "native-file", native_mode));
        assert!(!row_has(&ui, "archive-folder", archive_mode));
    }
    choose(&mut ui, "Right", "Detailed");
    assert!(row_has(&ui, "archive-folder", archive_mode));
    ui::chord(&ui.window, &[Key::Control, Key::Shift], "H");
    ui.draw();
    assert!(row_has(&ui, "archive-folder", archive_mode));

    open_columns(&mut ui, PaneId::Left);
    assert!(column_checked(&ui, "Attributes"));
    ui::key(&ui.window, Key::Space);
    ui.draw();
    assert!(!column_checked(&ui, "Attributes"));
    ui::key(&ui.window, Key::Escape);
    ui.draw();
    assert!(!row_has(&ui, "native-file", native_mode));
    assert!(!row_has(&ui, "archive-folder", archive_mode));
}

#[test]
fn independent_modes_preserve_file_identity_and_virtualize_column_and_icon_layouts() {
    let mut ui = ui::TestUi::new();
    let icon = slint::Image::from_rgb8(slint::SharedPixelBuffer::clone_from_slice(
        &[255, 0, 0],
        1,
        1,
    ));
    let left = Rc::new(Rows {
        prefix: "left",
        reads: Cell::new(0),
        notify: ModelNotify::default(),
        icon: icon.clone(),
        revised: Cell::new(false),
    });
    let right = Rc::new(Rows {
        prefix: "right",
        reads: Cell::new(0),
        notify: ModelNotify::default(),
        icon,
        revised: Cell::new(false),
    });
    ui.window.set_left_rows(left.clone().into());
    ui.window.set_right_rows(right.clone().into());
    ui.window.set_left_cursor(0);
    ui.window.set_left_path("C:\\kept\\文档".into());
    ui.window.set_left_sort(2);
    ui.window.set_left_descending(true);
    let clicked = Rc::new(RefCell::new(Vec::new()));
    let capture = clicked.clone();
    ui.window
        .on_row_click(move |pane, row, _, _| capture.borrow_mut().push((pane, row)));
    ui.draw();
    let row = ui::root_item(&ui.window, "left-00000", AccessibleRole::ListItem);
    assert!(
        ui::visible_text_values(row)
            .iter()
            .any(|text| text == "123 B")
    );
    let right_before = origin(&ui::root_item(
        &ui.window,
        "right-00001",
        AccessibleRole::ListItem,
    ));
    left.reads.set(0);

    choose(&mut ui, "Left", "Brief");
    let first = ui::root_item(&ui.window, "left-00000", AccessibleRole::ListItem);
    let second = ui::root_item(&ui.window, "left-00001", AccessibleRole::ListItem);
    let (x0, y0) = origin(&first);
    let (x1, y1) = origin(&second);
    assert!(
        (x1 - x0).abs() < 1.0 && y1 > y0,
        "Brief fills each column downward"
    );
    let rows_per_column = (ui.window.get_left_list_height()
        / ui.window.global::<Theme>().get_row_height())
    .floor() as usize;
    let next_column = ui::root_item(
        &ui.window,
        &format!("left-{rows_per_column:05}"),
        AccessibleRole::ListItem,
    );
    let (x2, y2) = origin(&next_column);
    assert!(
        x2 > x0 + 100.0 && (y2 - y0).abs() < 1.0,
        "Brief starts the next column at its top"
    );
    assert!(
        !ui::visible_text_values(first)
            .iter()
            .any(|text| text == "123 B")
    );
    assert!(
        left.reads.get() < 500,
        "Brief must only read visible cells, got {}",
        left.reads.get()
    );
    assert_eq!(
        origin(&ui::root_item(
            &ui.window,
            "right-00001",
            AccessibleRole::ListItem
        )),
        right_before
    );
    left.reads.set(0);

    choose(&mut ui, "Left", "Thumbnails");
    let first = ui::root_item(&ui.window, "left-00000", AccessibleRole::ListItem);
    let second = ui::root_item(&ui.window, "left-00001", AccessibleRole::ListItem);
    let (x0, y0) = origin(&first);
    let (x1, y1) = origin(&second);
    assert!(
        x1 > x0 + 60.0 && (y1 - y0).abs() < 1.0,
        "Thumbnails fill a row of icon cells"
    );
    assert!(
        largest_icon(first) >= 64.0,
        "Thumbnails use large host icons"
    );
    let selected = ui.window.global::<Theme>().get_selected_background();
    let pixel = ui.pixel(x1 + 8.0, y1 + 8.0);
    assert_eq!(
        (pixel.r, pixel.g, pixel.b),
        (selected.red(), selected.green(), selected.blue())
    );
    assert!(
        left.reads.get() < 500,
        "Thumbnails must only read visible cells, got {}",
        left.reads.get()
    );
    ui::click_root(&ui.window, "left-00001", AccessibleRole::ListItem);
    assert_eq!(
        clicked.borrow().last(),
        Some(&(0, 1)),
        "cell clicks retain source row identity"
    );
    assert_eq!(ui.window.get_left_path().as_str(), "C:\\kept\\文档");
    assert_eq!(ui.window.get_left_cursor(), 0);
    assert_eq!(ui.window.get_left_sort(), 2);
    assert!(ui.window.get_left_descending());
    choose(&mut ui, "Right", "Brief");
    assert_eq!(
        origin(&ui::root_item(
            &ui.window,
            "left-00001",
            AccessibleRole::ListItem
        )),
        (x1, y1)
    );
    left.revised.set(true);
    left.notify.row_changed(1);
    ui.draw();
    let _ = ui::root_item(&ui.window, "left-00001-updated", AccessibleRole::ListItem);
    choose(&mut ui, "Left", "Detailed");
    let first = ui::root_item(&ui.window, "left-00000", AccessibleRole::ListItem);
    assert!(
        ui::visible_text_values(first)
            .iter()
            .any(|text| text == "123 B")
    );

    // A layout switch must reveal the same source identity far beyond the
    // first virtualized viewport, with bounded metadata refresh ranges.
    ui.window.set_left_cursor(1375);
    ui.window.invoke_reveal_left();
    ui.draw();
    for mode in ["Brief", "Thumbnails", "Detailed"] {
        choose(&mut ui, "Left", mode);
        let _ = ui::root_item(&ui.window, "left-01375", AccessibleRole::ListItem);
        assert!(ui.window.get_left_visible_row_start() <= 1375);
        assert!(ui.window.get_left_visible_row_end() > 1375);
        assert!(
            ui.window.get_left_visible_row_end() - ui.window.get_left_visible_row_start() < 500,
            "visible-source notifications stay bounded after a mode switch"
        );
        assert_eq!(ui.window.get_left_cursor(), 1375);
    }

    ui.window.set_density_index(1);
    ui.window.set_panel_ratio(0.0);
    ui.draw();
    let pane_left = 0.0;
    let pane_right = ui.width as f32;
    for (label, role) in [
        ("New empty file (Shift+F4)", AccessibleRole::Button),
        ("Left panel view mode", AccessibleRole::Combobox),
        ("Left panel sort", AccessibleRole::Combobox),
    ] {
        if role == AccessibleRole::Button {
            toolbar::reveal(&mut ui, label, role);
        }
        let item = ui::root_item(&ui.window, label, role);
        let (x, _) = origin(&item);
        assert!(
            x >= pane_left && x + item.geometry().width() <= pane_right + 1.0,
            "{label} must remain inside the narrow Touch pane: {x} + {} <= {pane_right}",
            item.geometry().width()
        );
    }
    let mutations = Rc::new(RefCell::new(Vec::new()));
    let capture = mutations.clone();
    ui.window
        .on_mutation(move |pane, action| capture.borrow_mut().push((pane, action)));
    toolbar::reveal(&mut ui, "New empty file (Shift+F4)", AccessibleRole::Button);
    ui::click_root(
        &ui.window,
        "New empty file (Shift+F4)",
        AccessibleRole::Button,
    );
    assert_eq!(mutations.borrow().last(), Some(&(0, 4)));
    choose(&mut ui, "Left", "Thumbnails");
    assert_eq!(ui.window.get_left_view_mode(), 2);
}
