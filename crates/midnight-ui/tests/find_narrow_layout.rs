//! A narrow Find window keeps its labels at their natural height: "Search folders"
//! stays above its picker instead of collapsing to nothing when the query area is short.
use crate::support::modeless;

use i_slint_core::{
    item_tree::ItemRc,
    items::{AccessibleRole, ComplexText, Orientation, SimpleText},
    window::WindowInner,
};
use midnight_core::PreferenceTheme;
use midnight_ui::{FindRootRow, FindWindow};
use slint::{ComponentHandle, ModelRc, VecModel, platform::WindowAdapter};
use std::{cell::RefCell, rc::Rc};

fn text_item(item: ItemRc, caption: &str) -> Option<ItemRc> {
    let text = item
        .downcast::<SimpleText>()
        .map(|text| text.as_pin_ref().text())
        .or_else(|| {
            item.downcast::<ComplexText>()
                .map(|text| text.as_pin_ref().text())
        });
    if item.is_visible() && text.is_some_and(|text| text == caption) {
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

/// The label's drawn height and the height its text needs at its width.
fn heights(
    native: &Rc<slint::platform::software_renderer::MinimalSoftwareWindow>,
    item: &ItemRc,
) -> (f32, f32) {
    let adapter: Rc<dyn WindowAdapter> = native.clone();
    let rect = item.geometry();
    let needed = item
        .borrow()
        .as_ref()
        .layout_info(Orientation::Vertical, rect.width(), &adapter, item)
        .preferred;
    (rect.height(), needed)
}

#[test]
fn a_narrow_find_window_keeps_search_folders_above_its_picker() {
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(modeless::Windows(windows.clone()))).unwrap();
    let window = FindWindow::new().unwrap();
    window.set_roots(ModelRc::new(VecModel::from(vec![
        FindRootRow {
            label: "/home/user/資料".into(),
            searched: true,
        },
        FindRootRow {
            label: "/srv/shared".into(),
            searched: false,
        },
    ])));
    window.set_searched_roots(1);
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    // The UI review's sizes, below the narrow layout's 620 px, and a shorter one.
    for (theme, width, height) in [
        (PreferenceTheme::Blue, 560, 560),
        (PreferenceTheme::Dark, 560, 520),
        (PreferenceTheme::Blue, 560, 420),
        (PreferenceTheme::Dark, 480, 520),
    ] {
        let case = format!("{theme:?} {width}x{height}");
        window.invoke_apply_preferences(theme.index(), 0, "".into(), 12, 15);
        modeless::draw(
            &native,
            width,
            height,
            &format!("find-narrow-{theme:?}").to_lowercase(),
        );
        let root = ItemRc::new_root(WindowInner::from_pub(native.window()).component());
        for caption in ["Search folders (1 of 2)", "File name"] {
            let label = text_item(root.clone(), caption)
                .unwrap_or_else(|| panic!("{case}: {caption} is not shown"));
            let (drawn, needed) = heights(&native, &label);
            assert!(
                drawn > 0.0 && drawn + 0.5 >= needed,
                "{case}: {caption} is {}x{drawn} but needs {needed}",
                label.geometry().width()
            );
        }
        let label = text_item(root.clone(), "Search folders (1 of 2)").unwrap();
        let picker = modeless::accessible_item(&native, AccessibleRole::Combobox, "Search folders")
            .unwrap_or_else(|| panic!("{case}: no Search folders picker"));
        let label_bottom =
            label.map_to_native_window(label.geometry().origin).y + label.geometry().height();
        let picker_top = picker.map_to_native_window(picker.geometry().origin).y;
        assert!(
            label_bottom <= picker_top + 0.5,
            "{case}: the label must be above the picker ({label_bottom} > {picker_top})"
        );
    }
}

/// The label of the button that holds the keyboard focus.
fn focused_button(native: &slint::platform::software_renderer::MinimalSoftwareWindow) -> String {
    use i_slint_core::{
        accessibility::AccessibleStringProperty, item_tree::ParentItemTraversalMode,
    };
    let mut item = WindowInner::from_pub(native.window())
        .focus_item
        .borrow()
        .upgrade();
    while let Some(current) = item {
        if current.accessible_role() == AccessibleRole::Button {
            return current
                .accessible_string_property(AccessibleStringProperty::Label)
                .unwrap_or_default()
                .to_string();
        }
        item = current.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
    String::new()
}

fn key(
    native: &slint::platform::software_renderer::MinimalSoftwareWindow,
    text: impl Into<slint::SharedString>,
) {
    let text = text.into();
    let window = native.window();
    window.dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
}

/// Every query action stays a whole button, 8 px from the next, in its order; where the
/// captions do not fit beside Close the actions show their glyphs alone (Copy details first),
/// named by their captions, and they still run by pointer and from the keyboard.
#[test]
fn find_footers_show_whole_evenly_spaced_actions_as_glyphs_where_captions_do_not_fit() {
    use midnight_ui::FindRow;
    use slint::platform::Key;
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(modeless::Windows(windows.clone()))).unwrap();
    let window = FindWindow::new().unwrap();
    window.set_rows(ModelRc::new(VecModel::from(vec![FindRow {
        token: "3:1".into(),
        name: "report.txt".into(),
        ..Default::default()
    }])));
    window.set_selected_row(0);
    let chosen = Rc::new(RefCell::new(Vec::new()));
    window.on_reveal({
        let chosen = chosen.clone();
        move |token| chosen.borrow_mut().push(format!("Go to file {token}"))
    });
    window.on_file_action({
        let chosen = chosen.clone();
        move |token, action| chosen.borrow_mut().push(format!("action {action} {token}"))
    });
    window.on_copy_details({
        let chosen = chosen.clone();
        move || chosen.borrow_mut().push("Copy details".into())
    });
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    let query = ["Find", "Go to file", "View", "Edit", "Open", "Copy details"];
    // The order in which the actions of rank 1 and up show their glyphs alone, and in a
    // footer narrower than its glyphs leave the row.
    let ranks = ["Copy details", "Open", "Edit", "View", "Go to file"];
    let mut glyphed = false;
    for (theme, density, font, width, height) in [
        (PreferenceTheme::Dark, 1, 15, 320, 200),
        (PreferenceTheme::Blue, 0, 12, 320, 200),
        (PreferenceTheme::Blue, 0, 12, 560, 420),
        (PreferenceTheme::Dark, 1, 15, 560, 420),
        (PreferenceTheme::Blue, 0, 12, 1000, 620),
        // The tool_reflow minimum: even the glyphs may not all fit beside Close's.
        (PreferenceTheme::Dark, 1, 32, 320, 200),
    ] {
        window.invoke_apply_preferences(theme.index(), density, "".into(), font, font);
        let case = format!("{theme:?} density {density} font {font} {width}x{height}");
        modeless::draw(&native, width, height, "find-footer-fit");
        // Every footer button whole, 8 px from the next one, Close last.
        let row = modeless::fitted_footer(&native, "Close", &case);
        let names: Vec<&str> = row.iter().map(String::as_str).collect();
        // A glyph-only button: 24 px of padding and the 14 px (touch: 20 px) icon.
        let glyph = if density == 1 { 44.5 } else { 38.5 };
        let glyph_only: Vec<String> = modeless::footer_row(&native, "Close")
            .into_iter()
            .filter(|(label, item)| {
                let (left, _, right, _) = modeless::edges(item);
                label != "Close" && right - left <= glyph
            })
            .map(|(label, _)| label)
            .collect();
        assert_eq!(
            (window.get_footer_buttons(), window.get_footer_glyphs()),
            (names.len() as i32 - 1, glyph_only.len() as i32),
            "{case}: {names:?}, glyphs {glyph_only:?}"
        );
        // The buttons keep the actions' order, and the row holds nothing else.
        let in_row: Vec<&str> = query
            .iter()
            .copied()
            .filter(|label| names.contains(label))
            .collect();
        assert_eq!(in_row, names[..names.len() - 1], "{case}");
        // Find always stays; along their ranks the others leave the row first, then show
        // their glyphs alone, then their captions.
        assert!(names.contains(&"Find"), "{case}: {names:?}");
        let step = |label: &&str| {
            if !names.contains(label) {
                2
            } else if glyph_only.iter().any(|glyph| glyph == label) {
                1
            } else {
                0
            }
        };
        let steps: Vec<u8> = ranks.iter().map(step).collect();
        assert!(
            steps.windows(2).all(|pair| pair[0] >= pair[1]),
            "{case}: the actions take each step in their rank order {ranks:?}: {steps:?}"
        );
        if font < 32 {
            assert_eq!(in_row, query, "{case}: every action is a button: {names:?}");
        }
        if width == 1000 {
            assert!(
                glyph_only.is_empty(),
                "{case}: every caption fits: {glyph_only:?}"
            );
            continue;
        }
        if width == 320 {
            assert!(
                !glyph_only.is_empty(),
                "{case}: some actions show their glyphs alone: {names:?}"
            );
        }
        glyphed |= !glyph_only.is_empty();
    }
    assert!(glyphed, "the narrow cases show glyph-only actions");

    // At 320×200 the glyph-only actions run, by pointer and from the keyboard.
    window.invoke_apply_preferences(PreferenceTheme::Blue.index(), 0, "".into(), 12, 15);
    modeless::draw(&native, 320, 200, "find-footer-fit-glyphs");
    assert!(window.get_footer_glyphs() > 0);
    chosen.borrow_mut().clear();
    modeless::click(&native, "Copy details");
    assert_eq!(chosen.borrow().as_slice(), ["Copy details"]);
    // Tab reaches Go to file, shown as its glyph; Enter runs it.
    let mut tabs = 0;
    while focused_button(&native) != "Go to file" {
        key(&native, Key::Tab);
        tabs += 1;
        assert!(tabs < 80, "Tab never reaches Go to file");
    }
    chosen.borrow_mut().clear();
    key(&native, Key::Return);
    assert_eq!(
        chosen.borrow().as_slice(),
        ["Go to file 3:1"],
        "Enter runs Go to file"
    );
    window.hide().unwrap();
}

/// The lines under the results (the progress, and the folder being searched) are as tall
/// as a line of their small font needs at every font size, measured as the window's
/// status probe measures it rather than assumed to be the font size and 4 px (wave 3 of
/// the layout review: fonts such as Adwaita Sans have taller lines).
#[test]
fn find_status_lines_hold_a_measured_line_of_their_text() {
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(modeless::Windows(windows.clone()))).unwrap();
    let window = FindWindow::new().unwrap();
    window.set_running(true);
    window.set_progress("Searching: 1,204 folders, 18 errors".into());
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    let mut findings = Vec::new();
    for (density, font) in [(0, 12), (0, 24), (0, 32), (1, 15), (1, 32)] {
        window.invoke_apply_preferences(
            PreferenceTheme::Dark.index(),
            density,
            "".into(),
            font,
            font,
        );
        modeless::layout(&native, 780, 560);
        let root = ItemRc::new_root(WindowInner::from_pub(native.window()).component());
        let caption = "Searching: 1,204 folders, 18 errors";
        let Some(text) = text_item(root.clone(), caption) else {
            findings.push(format!(
                "density {density}, font {font}: the progress is not shown"
            ));
            continue;
        };
        let (drawn, needed) = heights(&native, &text);
        if drawn + 0.5 < needed {
            findings.push(format!(
                "density {density}, font {font}: the progress is {drawn}px tall, its line needs {needed}px"
            ));
        }
    }
    assert!(findings.is_empty(), "{findings:#?}");
}
