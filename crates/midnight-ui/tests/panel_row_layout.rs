//! Disclosure gutters and partial-size indicators remain aligned in real row widgets.
#[path = "support/render.rs"]
mod render;
use crate::support::ui;

use i_slint_core::{
    item_tree::ItemRc,
    items::{AccessibleRole, ComplexText, ImageItem, Orientation, SimpleText},
    window::WindowInner,
};
use midnight_ui::FileRow;
use slint::{ComponentHandle, Model, ModelRc, VecModel, platform::WindowAdapter};
use std::{rc::Rc, sync::Arc};

fn list_entries(
    test: &mut ui::TestUi,
    listings: impl IntoIterator<Item = (midnight_core::PaneId, Arc<[midnight_core::Entry]>)>,
) {
    use midnight_core::*;
    use midnight_ui::{Presenter, install, refresh};
    use std::cell::RefCell;
    let path = std::path::PathBuf::from(std::path::MAIN_SEPARATOR_STR);
    let state = Rc::new(RefCell::new(Presenter::new(path.clone(), path.clone())));
    let navigation = Rc::new(RefCell::new([None; 2]));
    let captured = navigation.clone();
    install(
        &test.window,
        state.clone(),
        Rc::new(move |command| {
            if let Command::Navigate {
                pane, navigation, ..
            } = command
            {
                captured.borrow_mut()[pane.index()] = Some(navigation);
            }
            true
        }),
    );
    state
        .borrow_mut()
        .apply(Event::PreferencesLoaded(Ok(Box::new(
            midnight_core::AcceptedPreferences {
                preferences: UserPreferences {
                    size_display: SizeDisplay::Bytes,
                    ..Default::default()
                },
                comparators: midnight_core::FileComparatorSnapshot::default(),
            },
        ))));
    for (pane, entries) in listings {
        state.borrow_mut().apply(Event::ListingFinished {
            pane,
            navigation: navigation.borrow()[pane.index()].unwrap(),
            index: Arc::new(DirectoryIndex::from_entries(&entries)),
            entries,
        });
    }
    refresh(&test.window, &state.borrow());
    test.draw();
}

fn localized_rows(test: &mut ui::TestUi) {
    use midnight_core::*;
    let path = std::path::PathBuf::from(std::path::MAIN_SEPARATOR_STR);
    let entries: Arc<[Entry]> = [
        ("first", "05.11.2025", "9:04:03"),
        ("second", "5. listopadu 2026", "12:34:56 PM"),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (name, date, time))| {
        let mut entry = Entry::new(EntryId(index as u64 + 1), path.join(name), EntryKind::File);
        entry.metadata.size = Some(index as u64 + 17499);
        entry.metadata.localized_modified = Some(LocalizedDateTime {
            date: date.into(),
            time: time.into(),
        });
        entry
    })
    .collect::<Vec<_>>()
    .into();
    list_entries(test, [(PaneId::Left, entries)]);
}

#[test]
fn brief_fits_filenames_and_reflows_with_the_font_and_panel() {
    use midnight_core::{Entry, EntryId, EntryKind, PaneId};
    let mut test = ui::TestUi::new();
    let path = std::path::PathBuf::from(std::path::MAIN_SEPARATOR_STR);
    let entries = (0..256)
        .map(|i| {
            let name = format!("Quarterly report – Zürich {i:03}.pdf");
            Entry::new(EntryId(i + 1), path.join(name), EntryKind::File)
        })
        .collect();
    let short = (0..256)
        .map(|i| {
            Entry::new(
                EntryId(i + 1),
                path.join(format!("{i:03}.txt")),
                EntryKind::File,
            )
        })
        .collect();
    list_entries(&mut test, [(PaneId::Left, entries), (PaneId::Right, short)]);
    test.window.invoke_view_mode(1, 1);
    test.window.invoke_view_mode(0, 1);
    test.draw();
    let columns = test.window.get_left_page_columns();
    assert!(columns >= 2);
    assert!(test.window.get_right_page_columns() > columns);
    assert_name_fits(&test, "Quarterly report – Zürich 000.pdf");
    render::snapshot(&test, "brief-reports");
    test.window.invoke_scroll_selection(0, -600.0);
    test.draw();
    assert!(test.window.get_left_visible_row_start() > 0);
    assert_eq!(test.window.get_left_page_columns(), columns);

    test.window.invoke_key(0, 7); // End
    test.draw();
    let rows = test.window.get_left_view_rows();
    assert_eq!(test.window.get_left_view_columns(), (256 + rows - 1) / rows);
    assert_eq!(test.window.get_left_list_content_y(), 0.0);
    assert_eq!(test.window.get_left_visible_row_end(), 256);
    assert_name_fits(&test, "Quarterly report – Zürich 255.pdf");
    render::snapshot(&test, "brief-last-column");
    test.resize(2400, 820);
    let wide = test.window.get_left_page_columns();
    assert!(wide > columns);
    test.window.invoke_apply_fonts("".into(), 24, 24);
    test.draw();
    assert!(test.window.get_left_page_columns() < wide);
    test.window.invoke_key(0, 6); // Home, irrespective of total column width.
    test.draw();
    assert_name_fits(&test, "Quarterly report – Zürich 000.pdf");
    test.resize(500, 600);
    assert_eq!(test.window.get_left_page_columns(), 1);
}

fn assert_name_fits(test: &ui::TestUi, caption: &str) {
    let name = rendered_text(test, caption);
    let adapter: Rc<dyn WindowAdapter> = test.native.clone();
    let natural = name
        .borrow()
        .as_ref()
        .layout_info(
            Orientation::Horizontal,
            name.geometry().height(),
            &adapter,
            &name,
        )
        .preferred;
    assert!(
        name.geometry().width() >= natural,
        "filename elided: {caption}"
    );
}

#[test]
fn brief_shows_a_partial_second_column_and_scrolls_it_into_view() {
    use midnight_core::{Entry, EntryId, EntryKind, PaneId};
    let mut test = ui::TestUi::new();
    test.resize(1560, 940);
    let path = std::path::PathBuf::from(std::path::MAIN_SEPARATOR_STR);
    let filename =
        |i| format!("tests-python-omni.physx.clashdetection.viewport.integration-{i:02}.sh");
    let entries = (0..54)
        .map(|i| {
            let (name, kind) = if i < 8 {
                (format!("dir-{i}"), EntryKind::Directory)
            } else {
                (filename(i), EntryKind::File)
            };
            Entry::new(EntryId(i + 1), path.join(name), kind)
        })
        .collect();
    list_entries(&mut test, [(PaneId::Left, entries)]);
    test.window.invoke_view_mode(0, 1);
    test.draw();
    render::snapshot(&test, "brief-shared-prefix");
    assert_eq!(test.window.get_left_view_columns(), 2);
    let panel = test.window.get_left_list_width();
    let grid = test.window.get_left_list_grid_width();
    let first = test.window.get_left_brief_edges().row_data(0).unwrap();
    assert!(first < panel && grid > panel);
    assert_eq!(test.window.get_left_list_content_x(), 0.0);
    assert_name_fits(&test, &filename(8));
    assert_name_fits(&test, &filename(9));
    let second = filename(test.window.get_left_view_rows() as u64);
    let row = ui::root_item(&test.window, &second, AccessibleRole::ListItem);
    assert_eq!(
        row.map_to_native_window(row.geometry().origin).x,
        test.window.get_left_list_left() + first
    );

    // Drag the actual horizontal thumb underneath the last row.
    let x = test.window.get_left_list_left() + 40.0;
    let y = test.window.get_left_list_top() + test.window.get_left_list_height() + 7.0;
    for (x, pressed) in [(x, true), (x + panel - 70.0, false)] {
        ui::pointer_button(
            &test.window,
            slint::LogicalPosition::new(x, y),
            slint::platform::PointerEventButton::Left,
            pressed,
        );
        test.draw();
    }
    assert!(test.window.get_left_list_content_x() + grid <= panel);
    render::snapshot(&test, "brief-scrolled");
    test.window.invoke_key(0, 6); // Home
    test.draw();
    assert_eq!(test.window.get_left_list_content_x(), 0.0);
    test.window.invoke_key(0, 12); // Right
    test.draw();
    assert!(test.window.get_left_list_content_x() + grid <= panel);
    test.window.invoke_key(0, 11); // Left
    test.draw();
    assert_eq!(test.window.get_left_list_content_x(), 0.0);
    test.resize(2800, 940);
    assert_eq!(test.window.get_left_view_columns(), 2);
    assert_name_fits(&test, &filename(53));

    test.resize(720, 940);
    render::snapshot(&test, "brief-narrow");
    for i in [8, 9] {
        let name = filename(i);
        let row = ui::root_item(&test.window, &name, AccessibleRole::ListItem);
        let ending = format!("-{i:02}.sh");
        let labels = ui::visible_text_values(row);
        assert!(
            labels.iter().any(|label| {
                let tail = label.trim_matches(['\u{2066}', '\u{2069}']);
                tail != name && tail.ends_with(&ending) && name.ends_with(tail)
            }),
            "missing distinguishing ending in {labels:?}"
        );
    }
}

#[test]
fn brief_keeps_short_columns_compact_despite_an_isolated_long_name() {
    use midnight_core::{Entry, EntryId, EntryKind, PaneId};
    let mut test = ui::TestUi::new();
    let path = std::path::PathBuf::from(std::path::MAIN_SEPARATOR_STR);
    let long = "Quarterly report – Zürich 2026.pdf".to_string();
    let listing = |outlier| {
        (0..70)
            .map(|i| {
                let name = if outlier && i == 2 {
                    long.clone()
                } else {
                    format!("{i:02}.txt")
                };
                Entry::new(EntryId(i + 1), path.join(name), EntryKind::File)
            })
            .collect()
    };
    list_entries(
        &mut test,
        [
            (PaneId::Left, listing(true)),
            (PaneId::Right, listing(false)),
        ],
    );
    test.window.invoke_view_mode(1, 1);
    test.window.invoke_view_mode(0, 1);
    test.draw();
    let columns = test.window.get_left_view_columns();
    assert!(columns >= 2);
    assert_eq!(columns, test.window.get_right_view_columns());
    let short = test.window.get_right_list_grid_width() / columns as f32;
    assert!(short < 120.0, "short columns spread to {short}px");
    let row = ui::root_item(&test.window, &long, AccessibleRole::ListItem);
    assert_eq!(row.geometry().width(), short);
    assert_eq!(
        test.window.get_left_list_grid_width(),
        test.window.get_right_list_grid_width()
    );
    let next = format!("{:02}.txt", test.window.get_left_view_rows());
    let second = ui::root_item(&test.window, &next, AccessibleRole::ListItem);
    assert_eq!(second.geometry().width(), short);
    assert_eq!(
        second.map_to_native_window(second.geometry().origin).x,
        test.window.get_left_list_left() + short
    );
    render::snapshot(&test, "brief-outlier");
}

fn text_bounds(test: &ui::TestUi, caption: &str) -> (f32, f32) {
    let item = rendered_text(test, caption);
    let rect = item.geometry();
    let left = item.map_to_native_window(rect.origin).x;
    (left, left + rect.width())
}

#[test]
fn size_heading_and_values_share_the_same_right_edge() {
    let mut test = ui::TestUi::new();
    localized_rows(&mut test);
    for (width, font) in [(1340, 11), (2000, 18)] {
        test.resize(width, 820);
        test.window.invoke_apply_fonts("".into(), font, font);
        for column in [0, 1, 2, 3] {
            test.window.set_left_sort(column);
            test.draw();
            let heading = text_bounds(&test, "Size");
            let value = text_bounds(&test, "17499");
            assert!(
                (heading.1 - value.1).abs() < 1.0,
                "size column shifted at width {width}, font {font}, sort {column}: {heading:?} / {value:?}"
            );
        }
    }
}

fn visible_image(item: ItemRc) -> Option<ItemRc> {
    if item.is_visible() && item.downcast::<ImageItem>().is_some() {
        return Some(item);
    }
    let mut child = item.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        if let Some(found) = visible_image(item) {
            return Some(found);
        }
    }
    None
}

#[test]
fn sorted_size_heading_keeps_text_clear_of_its_direction_icon() {
    let mut test = ui::TestUi::new();
    localized_rows(&mut test);
    test.window.set_left_sort(1);
    // A narrow panel hides Size before it squeezes the name (time, date, then Size go),
    // so only the combinations that still show the Size heading are measured; the widest
    // window with the smaller font must be one of them.
    let mut measured = 0;
    for width in [640, 760] {
        test.resize(width, 820);
        for font in [24, 32] {
            test.window.invoke_apply_fonts("".into(), font, font);
            for descending in [false, true] {
                test.window.set_left_descending(descending);
                test.draw();
                let icon = ui::try_root_item(&test.window, "Sort by Size", AccessibleRole::Button)
                    .filter(|header| header.is_visible())
                    .and_then(visible_image);
                let Some(icon) = icon else {
                    assert!(
                        !(width == 760 && font == 24),
                        "the Size heading and its arrow must show at width 760 with font 24"
                    );
                    continue;
                };
                measured += 1;
                let icon_bounds = icon.geometry();
                let icon_end =
                    icon.map_to_native_window(icon_bounds.origin).x + icon_bounds.width();
                let text = rendered_text(&test, "Size");
                let text_rect = text.geometry();
                let adapter: Rc<dyn WindowAdapter> = test.native.clone();
                let natural_width = text
                    .borrow()
                    .as_ref()
                    .layout_info(Orientation::Horizontal, text_rect.height(), &adapter, &text)
                    .preferred;
                // Right-aligned text starts after unused space; an elided title
                // may use its entire allocated width, but never the icon slot.
                let text_start = text.map_to_native_window(text_rect.origin).x
                    + (text_rect.width() - natural_width).max(0.0);
                assert!(
                    text_start >= icon_end + 2.0,
                    "Size text overlaps its arrow: width={width}, font={font}, \
                     descending={descending}, text_start={text_start}, icon_end={icon_end}"
                );
                let title_right = text_bounds(&test, "Size").1;
                let value_right = text_bounds(&test, "17499").1;
                assert!((title_right - value_right).abs() < 1.0);
            }
        }
    }
    assert!(
        measured >= 2,
        "the Size heading was measured in {measured} combinations"
    );
}

#[test]
fn modified_date_and_time_are_independent_aligned_locale_fields() {
    let mut test = ui::TestUi::new();
    localized_rows(&mut test);
    for (width, font) in [(1340, 11), (2000, 18)] {
        test.resize(width, 820);
        test.window.invoke_apply_fonts("".into(), font, font);
        test.draw();
        let date = text_bounds(&test, "05.11.2025");
        let other_date = text_bounds(&test, "5. listopadu 2026");
        let time = text_bounds(&test, "9:04:03");
        let other_time = text_bounds(&test, "12:34:56 PM");
        assert!((date.0 - other_date.0).abs() < 1.0);
        assert!((time.0 - other_time.0).abs() < 1.0);
        assert!(date.1 <= time.0, "date and time overlap");
        assert!((text_bounds(&test, "Modified").0 - date.0).abs() < 1.0);
        assert!((text_bounds(&test, "Time").0 - time.0).abs() < 1.0);
        render::snapshot(&test, &format!("panel-date-time-{width}-{font}"));
    }
    let sorts = Rc::new(std::cell::RefCell::new(Vec::new()));
    let captured = sorts.clone();
    test.window
        .on_sort(move |pane, column| captured.borrow_mut().push((pane, column)));
    ui::click_root(&test.window, "Sort by Modified", AccessibleRole::Button);
    ui::click_root(
        &test.window,
        "Sort by Modified time",
        AccessibleRole::Button,
    );
    assert_eq!(sorts.borrow().as_slice(), &[(0, 2), (0, 2)]);
}

/// A drawn name is wrapped in left-to-right isolation marks; compare what it says.
fn same_caption(text: &str, caption: &str) -> bool {
    text.strip_prefix('\u{2066}')
        .and_then(|text| text.strip_suffix('\u{2069}'))
        .unwrap_or(text)
        == caption
}

fn text_item(item: ItemRc, caption: &str) -> Option<ItemRc> {
    if item.is_visible()
        && (item
            .downcast::<SimpleText>()
            .is_some_and(|text| same_caption(&text.as_pin_ref().text(), caption))
            || item
                .downcast::<ComplexText>()
                .is_some_and(|text| same_caption(&text.as_pin_ref().text(), caption)))
    {
        return Some(item);
    }
    let mut child = item.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        if let Some(found) = text_item(item, caption) {
            return Some(found);
        }
    }
    None
}

fn rendered_text(test: &ui::TestUi, caption: &str) -> ItemRc {
    text_item(
        ItemRc::new_root(WindowInner::from_pub(test.window.window()).component()),
        caption,
    )
    .unwrap_or_else(|| panic!("missing visible text: {caption}"))
}

#[test]
fn mandatory_breaks_in_native_filenames_cannot_shift_glyphs_into_adjacent_rows() {
    let mut test = ui::TestUi::new();
    test.resize(1711, 900);
    test.window.invoke_apply_fonts("".into(), 13, 15);
    test.window
        .set_right_size_column_sample("3,603,169,280".into());
    let base = "qa-h56-static-rows.project.staging.framedata.projectdb";
    let names = [
        base.to_string(),
        format!("{base}-journal\n"),
        format!("{base}-journal\r"),
    ];
    test.window.set_right_rows(ModelRc::new(VecModel::from(
        names
            .iter()
            .enumerate()
            .map(|(index, name)| FileRow {
                identity: format!("file-{index}").into(),
                name: name.as_str().into(),
                size: "591,360".into(),
                modified_date: "11/13/2026".into(),
                modified_time: "01:16:02 PM".into(),
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    )));
    for _ in 0..3 {
        test.draw();
    }
    render::snapshot(&test, "filename-mandatory-breaks");
    let mut bands = Vec::new();
    for name in &names {
        let row = ui::root_item(&test.window, name, AccessibleRole::ListItem);
        let rect = row.geometry();
        let origin = row.map_to_native_window(rect.origin);
        let x0 = origin.x.round() as usize + 56;
        let y0 = origin.y.round() as usize;
        let height = rect.height().round() as usize;
        let ink = (0..height)
            .filter(|dy| {
                (x0..x0 + 80).any(|x| {
                    let p = test.pixels[(y0 + dy) * test.width + x];
                    p.r.max(p.g).max(p.b) > 150
                })
            })
            .collect::<Vec<_>>();
        bands.push((
            *ink.first().expect("painted filename prefix"),
            *ink.last().unwrap(),
        ));
    }
    for band in &bands[1..] {
        assert!(
            bands[0].0.abs_diff(band.0) <= 1 && bands[0].1.abs_diff(band.1) <= 1,
            "a hidden mandatory line break must not recenter a multiline label inside one row: {bands:?}"
        );
    }
}

#[test]
fn long_database_names_keep_one_line_and_align_with_metadata_during_updates() {
    let mut test = ui::TestUi::new();
    test.resize(1711, 900);
    test.window.invoke_apply_fonts("".into(), 13, 15);
    test.window.set_active_pane(1);
    test.window
        .set_right_size_column_sample("3,603,169,280".into());
    let names = [
        "qa-h56-static-rows.project.staging.framedata.projectdb",
        "qa-h56-static-rows.project.staging.framedata.projectdb-journal",
    ];
    let rows = Rc::new(VecModel::from(vec![
        FileRow {
            identity: "parent".into(),
            name: "..".into(),
            parent_entry: true,
            directory: true,
            cursor: true,
            ..Default::default()
        },
        FileRow {
            identity: "database".into(),
            name: names[0].into(),
            size: "3,603,169,280".into(),
            modified_date: "11/13/2026".into(),
            modified_time: "01:16:31 PM".into(),
            ..Default::default()
        },
        FileRow {
            identity: "journal".into(),
            name: names[1].into(),
            size: "591,360".into(),
            modified_date: "11/13/2026".into(),
            modified_time: "01:16:02 PM".into(),
            ..Default::default()
        },
    ]));
    test.window.set_right_rows(ModelRc::from(rows.clone()));
    for phase in 0..3 {
        if phase > 0 {
            use slint::Model;
            let mut row = rows.row_data(2).unwrap();
            row.size = if phase == 1 { "12,345,678" } else { "591,360" }.into();
            rows.set_row_data(2, row);
        }
        for _ in 0..3 {
            test.draw();
        }
        let adapter: Rc<dyn WindowAdapter> = test.native.clone();
        for (name, time) in names.iter().zip(["01:16:31 PM", "01:16:02 PM"]) {
            let row = ui::root_item(&test.window, name, AccessibleRole::ListItem);
            let row_rect = row.geometry();
            let row_top = row.map_to_native_window(row_rect.origin).y;
            let text = rendered_text(&test, name);
            let rect = text.geometry();
            let text_top = text.map_to_native_window(rect.origin).y;
            let metadata = rendered_text(&test, time);
            let meta = metadata.geometry();
            let metadata_top = metadata.map_to_native_window(meta.origin).y;
            let preferred = text
                .borrow()
                .as_ref()
                .layout_info(Orientation::Vertical, rect.width(), &adapter, &text)
                .preferred;
            assert!(
                preferred <= row_rect.height() + 0.5,
                "filename must occupy one row: {name}, preferred={preferred}, row={row_rect:?}"
            );
            assert!(
                text_top >= row_top - 0.5
                    && text_top + rect.height() <= row_top + row_rect.height() + 0.5,
                "filename escapes its row: {name}, text={text_top}/{rect:?}, row={row_top}/{row_rect:?}"
            );
            assert!(
                ((text_top + rect.height() / 2.0) - (metadata_top + meta.height() / 2.0)).abs()
                    <= 0.5,
                "filename and metadata have different row centers: {name}, name={text_top}/{rect:?}, metadata={metadata_top}/{meta:?}"
            );
        }
        render::snapshot(&test, &format!("database-rows-update-{phase}"));
    }
}

#[test]
fn folder_links_files_and_folders_share_the_same_name_gutter() {
    let mut test = ui::TestUi::new();
    test.window.set_left_rows(ModelRc::new(VecModel::from(vec![
        FileRow {
            identity: "folder".into(),
            name: "Ordinary folder".into(),
            directory: true,
            tree_disclosure: 3,
            ..Default::default()
        },
        FileRow {
            identity: "junction".into(),
            name: "Documents and Settings".into(),
            folder_link: true,
            directory: true,
            ..Default::default()
        },
        FileRow {
            identity: "file".into(),
            name: "regular.txt".into(),
            ..Default::default()
        },
    ])));
    for mode in [0, 1] {
        test.window.set_left_view_mode(mode);
        test.draw();
        let positions: Vec<_> = ["Ordinary folder", "Documents and Settings", "regular.txt"]
            .into_iter()
            .map(|name| {
                let item = rendered_text(&test, name);
                item.map_to_native_window(item.geometry().origin).x
            })
            .collect();
        assert!(
            (positions[0] - positions[1]).abs() < 1.0,
            "mode {mode}: {positions:?}"
        );
        assert!(
            (positions[0] - positions[2]).abs() < 1.0,
            "mode {mode}: {positions:?}"
        );
        render::snapshot(&test, &format!("panel-row-gutter-mode-{mode}"));
        // Accessibility announces only the link row as a folder link.
        for label in [
            "Ordinary folder",
            "Documents and Settings · Folder link",
            "regular.txt",
        ] {
            ui::root_item(&test.window, label, AccessibleRole::ListItem);
        }
    }
}

#[test]
fn partial_size_error_stays_beside_the_number_in_a_wide_panel() {
    let mut test = ui::TestUi::new();
    test.resize(2200, 820);
    test.window
        .set_left_rows(ModelRc::new(VecModel::from(vec![FileRow {
            identity: "partial".into(),
            name: "Protected folder".into(),
            directory: true,
            tree_disclosure: 3,
            size: "≈ 129".into(),
            size_state: 3,
            ..Default::default()
        }])));
    test.draw();
    let glyph = ui::root_item(&test.window, "Folder size warning", AccessibleRole::Button);
    let value = rendered_text(&test, "≈ 129");
    let adapter: Rc<dyn WindowAdapter> = test.native.clone();
    let natural_width = value
        .borrow()
        .as_ref()
        .layout_info(
            Orientation::Horizontal,
            value.geometry().size.height,
            &adapter,
            &value,
        )
        .preferred;
    let value_start = value.map_to_native_window(value.geometry().origin).x
        + (value.geometry().size.width - natural_width).max(0.0);
    let glyph_end =
        glyph.map_to_native_window(glyph.geometry().origin).x + glyph.geometry().size.width;
    let gap = value_start - glyph_end;
    assert!(
        (0.0..=8.0).contains(&gap),
        "size warning is detached from its value: gap={gap}"
    );
    render::snapshot(&test, "panel-size-warning-adjacent");
}

#[test]
fn directory_names_use_empty_size_space_without_moving_metadata_or_file_names() {
    let mut test = ui::TestUi::new();
    test.window.set_sizes_in_bytes(true);
    // This fixture exercises borrowing an actually wide measured size column.
    test.window
        .set_left_size_column_sample("999 999 999 999".into());
    test.window
        .set_left_date_column_sample("provider-date".into());
    test.window.set_left_rows(ModelRc::new(VecModel::from(vec![
        FileRow {
            identity: "provider".into(),
            name: "Microsoft Terminal Services".into(),
            directory: true,
            size: "<DIR>".into(),
            modified_date: "provider-date".into(),
            ..Default::default()
        },
        FileRow {
            identity: "folder".into(),
            name: "A long folder name with a numeric size".into(),
            directory: true,
            size: "≈ 129".into(),
            size_state: 3,
            modified_date: "folder-date".into(),
            ..Default::default()
        },
        FileRow {
            identity: "file".into(),
            name: "A regular file keeps its filename column.txt".into(),
            size: "17499".into(),
            modified_date: "file-date".into(),
            ..Default::default()
        },
    ])));
    for (width, font) in [(1340, 11), (2700, 24), (1800, 24)] {
        test.resize(width, 900);
        test.window.invoke_apply_fonts("".into(), font, font);
        test.draw();
        let file = text_bounds(&test, "A regular file keeps its filename column.txt");
        let folder = text_bounds(&test, "Microsoft Terminal Services");
        let directory_size = rendered_text(&test, "<DIR>");
        let rect = directory_size.geometry();
        let adapter: Rc<dyn WindowAdapter> = test.native.clone();
        let natural_width = directory_size
            .borrow()
            .as_ref()
            .layout_info(
                Orientation::Horizontal,
                rect.height(),
                &adapter,
                &directory_size,
            )
            .preferred;
        let directory_name = rendered_text(&test, "Microsoft Terminal Services");
        let name_rect = directory_name.geometry();
        let natural_name_width = directory_name
            .borrow()
            .as_ref()
            .layout_info(
                Orientation::Horizontal,
                name_rect.height(),
                &adapter,
                &directory_name,
            )
            .preferred;
        assert!(
            name_rect.width() >= natural_name_width,
            "the complete provider caption must fit at width {width}, font {font}"
        );
        let size_start = directory_size.map_to_native_window(rect.origin).x
            + (rect.width() - natural_width).max(0.0);
        assert!(
            folder.1 > file.1 + 30.0,
            "unused byte-size space must be available to directory names: {folder:?} / {file:?}"
        );
        assert!(
            (6.0..=12.0).contains(&(size_start - folder.1)),
            "directory label must stop before its actual size text: {folder:?} / {size_start}"
        );
        let warning = ui::root_item(&test.window, "Folder size warning", AccessibleRole::Button);
        let warning_start = warning.map_to_native_window(warning.geometry().origin).x;
        let highlighted = text_bounds(&test, "A long folder name with a numeric size");
        assert!(highlighted.1 <= warning_start - 4.0);
        let date = text_bounds(&test, "provider-date");
        assert!((date.0 - text_bounds(&test, "folder-date").0).abs() < 1.0);
        assert!((date.0 - text_bounds(&test, "file-date").0).abs() < 1.0);
        assert!((text_bounds(&test, "Size").1 - text_bounds(&test, "17499").1).abs() < 1.0);
    }
    render::snapshot(&test, "panel-directory-name-space");
}

#[test]
fn measured_metadata_columns_leave_spare_space_to_names_and_keep_ext_near_name() {
    let mut test = ui::TestUi::new();
    localized_rows(&mut test);
    test.resize(2000, 900);
    for font in [11, 18, 24] {
        test.window.invoke_apply_fonts("".into(), font, font);
        test.draw();
        let adapter: Rc<dyn WindowAdapter> = test.native.clone();
        for caption in ["5. listopadu 2026", "12:34:56 PM"] {
            let item = rendered_text(&test, caption);
            let rect = item.geometry();
            let natural = item
                .borrow()
                .as_ref()
                .layout_info(Orientation::Horizontal, rect.height(), &adapter, &item)
                .preferred;
            assert!(
                rect.width() >= natural,
                "locale text must fit: {caption}, {font}"
            );
            assert!(
                rect.width() <= natural + 10.0,
                "metadata should use measured text, not oversized em widths: {caption}, {font}, {} vs {natural}",
                rect.width()
            );
        }
        let name = text_bounds(&test, "Name");
        let extension = text_bounds(&test, "Ext");
        assert!(
            extension.0 >= name.0 && extension.0 - name.1 < 35.0,
            "Ext must be immediately beside Name: {name:?}, {extension:?}"
        );
        let before = text_bounds(&test, "5. listopadu 2026");
        test.window.set_left_sort(3);
        test.draw();
        assert_eq!(
            text_bounds(&test, "5. listopadu 2026"),
            before,
            "changing sort indicators must not resize metadata"
        );
    }
}

/// The left and right edges and the vertical middle of a column heading of the panel.
fn heading_edges(test: &ui::TestUi, label: &str) -> Option<(f32, f32, f32)> {
    let item = ui::try_root_item(&test.window, label, AccessibleRole::Button)?;
    Some(edges(&item))
}

fn edges(item: &ItemRc) -> (f32, f32, f32) {
    let rect = item.geometry();
    let origin = item.map_to_native_window(rect.origin);
    (
        origin.x,
        origin.x + rect.width(),
        origin.y + rect.height() / 2.0,
    )
}

/// The left panel's heading with this accessible label, if its list shows the column.
fn left_heading(test: &ui::TestUi, label: &str) -> Option<(f32, f32, f32)> {
    fn walk(item: ItemRc, label: &str, found: &mut Vec<ItemRc>) {
        if item.accessible_role() == AccessibleRole::Button
            && item
                .accessible_string_property(
                    i_slint_core::accessibility::AccessibleStringProperty::Label,
                )
                .is_some_and(|value| value.as_str() == label)
        {
            found.push(item.clone());
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            child = item.next_sibling();
            walk(item, label, found);
        }
    }
    let mut found = Vec::new();
    let root = WindowInner::from_pub(test.window.window()).component();
    walk(ItemRc::new_root(root), label, &mut found);
    let left = test.window.get_left_list_left();
    let right = left + test.window.get_left_list_width();
    found
        .iter()
        .map(edges)
        .find(|edges| edges.0 >= left && edges.1 <= right)
}

/// The left and right edges of a row's Size cell: the layout around its value.
fn size_cell(test: &ui::TestUi, value: &str) -> (f32, f32) {
    let cell = rendered_text(test, value)
        .parent_item(i_slint_core::item_tree::ParentItemTraversalMode::StopAtPopups)
        .expect("the size cell");
    let rect = cell.geometry();
    let left = cell.map_to_native_window(rect.origin).x;
    (left, left + rect.width())
}

fn press_and_release(test: &ui::TestUi, at: slint::LogicalPosition) {
    use slint::platform::PointerEventButton;
    ui::pointer_button(&test.window, at, PointerEventButton::Left, true);
    ui::pointer_button(&test.window, at, PointerEventButton::Left, false);
}

#[test]
fn attributes_leave_the_size_date_and_time_grips_at_their_columns() {
    use midnight_ui::PanelChoices;
    use slint::{LogicalPosition, platform::PointerEventButton};

    let mut test = ui::TestUi::new();
    localized_rows(&mut test);
    test.resize(1600, 820);
    test.window
        .global::<PanelChoices>()
        .set_show_attributes_column(true);
    test.draw();
    assert!(ui::try_root_item(&test.window, "Attributes", AccessibleRole::Text).is_some());

    let drag = |test: &mut ui::TestUi, column: (f32, f32, f32), to_x| {
        let from = LogicalPosition::new(column.0 - 4.0, column.2);
        let to = LogicalPosition::new(to_x, column.2);
        ui::pointer_button(&test.window, from, PointerEventButton::Left, true);
        ui::pointer_button(&test.window, to, PointerEventButton::Left, false);
        test.draw();
    };
    for label in ["Sort by Size", "Sort by Modified", "Sort by Modified time"] {
        let before = left_heading(&test, label).unwrap();
        drag(&mut test, before, before.0 - 28.0);
        let after = left_heading(&test, label).unwrap();
        assert!(
            (after.0 - (before.0 - 24.0)).abs() < 1.0 && (after.1 - before.1).abs() < 1.0,
            "{label} must resize at its leading separator with Attributes shown: {before:?} -> {after:?}"
        );
    }

    // A maximized Size column must leave the same space for the name whether or
    // not Attributes is visible. The metadata columns share the remaining room.
    test.window
        .global::<PanelChoices>()
        .set_show_attributes_column(false);
    test.draw();
    let size = left_heading(&test, "Sort by Size").unwrap();
    drag(&mut test, size, 0.0);
    let without_attributes = left_heading(&test, "Sort by Size").unwrap().0;
    test.window
        .global::<PanelChoices>()
        .set_show_attributes_column(true);
    test.draw();
    let with_attributes = left_heading(&test, "Sort by Size").unwrap().0;
    assert!(
        (with_attributes - without_attributes).abs() < 1.0,
        "the name's space shrank with Attributes: {with_attributes} vs {without_attributes}"
    );
}

#[test]
fn optional_detailed_cells_share_header_bounds_and_lose_hidden_gaps() {
    use midnight_ui::PanelChoices;
    use slint::{
        LogicalPosition,
        platform::{Key, PointerEventButton},
    };

    let mut test = ui::TestUi::new();
    test.resize(1920, 820);
    let fields = [
        ("Attributes", "-rw-r--r--"),
        ("Creation time", "2026-12-11 14:59:28"),
        ("File type", "Symbolic link"),
        (
            "Link target",
            "a/path/that/is/much/too/long/to/fit/inside/the/last/column.pdf",
        ),
    ];
    test.window
        .set_left_rows(ModelRc::new(VecModel::from(vec![FileRow {
            identity: "optional-cells".into(),
            name: "link.txt".into(),
            attributes: fields[0].1.into(),
            creation_time: fields[1].1.into(),
            file_type: fields[2].1.into(),
            link_target: fields[3].1.into(),
            ..Default::default()
        }])));
    {
        let columns = test.window.global::<PanelChoices>();
        columns.set_show_attributes_column(true);
        columns.set_show_creation_time_column(true);
        columns.set_show_file_type_column(true);
        columns.set_show_link_target_column(true);
    }
    test.draw();

    let verify_edges = |test: &ui::TestUi, fields: &[(&str, &str)]| {
        let mut previous_right = None;
        for &(heading, value) in fields {
            let (start, end) = text_bounds(test, heading);
            let (cell_start, cell_end) = text_bounds(test, value);
            assert!(
                (start - cell_start).abs() < 1.0 && (end - cell_end).abs() < 1.0,
                "{heading}"
            );
            if let Some(right) = previous_right {
                let gap: f32 = start - right;
                assert!(
                    (gap - 8.0).abs() < 1.0,
                    "{heading} starts after a {gap}px gap"
                );
            }
            previous_right = Some(end);
        }
    };
    verify_edges(&test, &fields);
    let target = ui::root_item(&test.window, fields[3].1, AccessibleRole::Text);
    assert!(target.geometry().width() > 0.0);

    let (size_begin, _, header_center_y) = left_heading(&test, "Sort by Size").unwrap();
    let grip = LogicalPosition::new(size_begin - 4.0, header_center_y);
    ui::pointer_button(&test.window, grip, PointerEventButton::Right, true);
    ui::pointer_button(&test.window, grip, PointerEventButton::Right, false);
    test.draw();
    ui::popup_item(&test.window, "Link target", AccessibleRole::Checkbox);
    ui::key(&test.window, Key::Escape);

    test.window
        .global::<PanelChoices>()
        .set_show_file_type_column(false);
    test.draw();
    verify_edges(&test, &[fields[0], fields[1], fields[3]]);
    let root = WindowInner::from_pub(test.window.window()).component();
    let labels = ui::visible_text_values(ItemRc::new_root(root));
    assert!(
        !labels
            .iter()
            .any(|label| label == fields[2].0 || label == fields[2].1)
    );
}

/// The grip before Size: a drag to the left widens the column and the rows' Size cells
/// with it, the Modified and Time columns stay; a double click gives Size its own width
/// back; and a narrow panel still drops Time first, the dragged width giving way.
#[test]
fn the_size_grip_widens_the_column_and_its_cells_until_a_double_click() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let mut test = ui::TestUi::new();
    localized_rows(&mut test);
    test.resize(1340, 820);
    test.draw();
    let size = |test: &ui::TestUi| heading_edges(test, "Sort by Size").expect("a Size heading");
    let (left, right, middle) = size(&test);
    let date = heading_edges(&test, "Sort by Modified");
    let close = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.5 && (a.1 - b.1).abs() < 0.5;
    assert!(
        close(size_cell(&test, "17499"), (left, right)),
        "the rows' cells are the column"
    );
    let from = slint::LogicalPosition::new(left - 4.0, middle);
    ui::pointer_button(&test.window, from, PointerEventButton::Left, true);
    for step in 1..=4 {
        let position = slint::LogicalPosition::new(from.x - 10.0 * step as f32, middle);
        test.window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
    }
    let to = slint::LogicalPosition::new(from.x - 40.0, middle);
    ui::pointer_button(&test.window, to, PointerEventButton::Left, false);
    test.draw();
    let (wide_left, wide_right, _) = size(&test);
    assert!(
        (wide_left - (left - 40.0)).abs() <= 1.0 && (wide_right - right).abs() < 0.5,
        "Size widens to the left: {left}..{right} -> {wide_left}..{wide_right}"
    );
    for value in ["17499", "17500"] {
        assert!(
            close(size_cell(&test, value), (wide_left, wide_right)),
            "{value}: the rows follow the heading"
        );
    }
    assert_eq!(
        heading_edges(&test, "Sort by Modified"),
        date,
        "Modified stays"
    );
    // A double click on the grip: the column's own width again.
    let grip = slint::LogicalPosition::new(wide_left - 4.0, middle);
    press_and_release(&test, grip);
    press_and_release(&test, grip);
    test.draw();
    let (reset_left, reset_right, _) = size(&test);
    assert!(
        close((reset_left, reset_right), (left, right)),
        "Size is reset"
    );
    assert!(close(size_cell(&test, "17499"), (left, right)));
    // Dragged wide again, then the panel narrowed until it drops a column: Time goes first,
    // and Size shrinks to the room left, its cells with it.
    let from = slint::LogicalPosition::new(left - 4.0, middle);
    ui::pointer_button(&test.window, from, PointerEventButton::Left, true);
    let to = slint::LogicalPosition::new(from.x - 300.0, middle);
    test.window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position: to });
    ui::pointer_button(&test.window, to, PointerEventButton::Left, false);
    let mut ratio = 0.5;
    while left_heading(&test, "Sort by Modified time").is_some() {
        assert!(ratio > 0.0, "a narrow panel drops Time");
        ratio -= 0.01;
        test.window.set_panel_ratio(ratio);
        test.draw();
    }
    assert!(
        left_heading(&test, "Sort by Modified").is_some(),
        "Time goes first"
    );
    let (narrow_left, narrow_right, _) = left_heading(&test, "Sort by Size").expect("Size stays");
    let list_right = test.window.get_left_list_left() + test.window.get_left_list_width();
    assert!(narrow_right <= list_right && narrow_left > test.window.get_left_list_left());
    assert!(close(
        size_cell(&test, "17499"),
        (narrow_left, narrow_right)
    ));
}
