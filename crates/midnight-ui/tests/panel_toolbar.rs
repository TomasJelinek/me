//! Real toolbar events across view modes; sorting must not depend on visible headers.
#[path = "support/render.rs"]
mod render;
use crate::support::ui;

use i_slint_core::items::AccessibleRole;
use midnight_ui::{LocationRole, NavigationChoiceRow};
use slint::{ComponentHandle, VecModel};
use std::{cell::RefCell, rc::Rc, time::Duration};

#[test]
fn each_panel_owns_its_filter_next_to_its_view_picker() {
    let mut ui = ui::TestUi::new();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let capture = calls.clone();
    ui.window
        .on_open_panel_filter(move |pane| capture.borrow_mut().push(pane));
    ui.window.set_active_pane(1);
    ui.window.set_left_filter_label("*.rs".into());
    ui.draw();
    for (pane, label, view) in [
        (0, "Left panel filter", "Left panel view mode"),
        (1, "Right panel filter", "Right panel view mode"),
    ] {
        let button = ui::root_item(&ui.window, label, AccessibleRole::Button);
        let picker = ui::root_item(&ui.window, view, AccessibleRole::Combobox);
        let button_rect = button.geometry();
        let picker_rect = picker.geometry();
        let button_origin = button.map_to_native_window(button_rect.origin);
        let picker_origin = picker.map_to_native_window(picker_rect.origin);
        assert!(button_origin.x + button_rect.width() <= picker_origin.x + 0.5);
        assert!((button_origin.y - picker_origin.y).abs() <= 1.0);
        drop((button, picker));
        ui::click_root(&ui.window, label, AccessibleRole::Button);
        assert_eq!(calls.borrow().last(), Some(&pane));
    }
}

#[test]
fn sort_and_hot_path_actions_are_available_without_detailed_headers() {
    let mut ui = ui::TestUi::new();
    let sorts = Rc::new(RefCell::new(Vec::new()));
    let capture = sorts.clone();
    ui.window
        .on_sort(move |pane, column| capture.borrow_mut().push((pane, column)));
    for mode in [1, 2, 0] {
        ui.window.set_left_view_mode(mode);
        ui.draw();
        ui::click_root(&ui.window, "Left panel sort", AccessibleRole::Combobox);
        ui.draw();
        ui::click_popup(&ui.window, "Size", AccessibleRole::Button);
        ui.draw();
        assert_eq!(sorts.borrow().last(), Some(&(0, 1)));
    }
    let added = Rc::new(RefCell::new(Vec::new()));
    let capture = added.clone();
    ui.window.on_bookmark_add(move |pane, name, slot| {
        capture.borrow_mut().push((pane, name.to_string(), slot));
    });
    ui.window.set_left_bookmark_name("文档".into());
    ui.window.set_hot_path_choices(
        Rc::new(VecModel::from(vec![
            NavigationChoiceRow {
                identity: "add-hot-path".into(),
                label: "Add path".into(),
                kind: LocationRole::HotPath,
                ..Default::default()
            },
            NavigationChoiceRow {
                identity: "manage-hot-paths".into(),
                label: "Manage Hot Paths…".into(),
                kind: LocationRole::HotPath,
                ..Default::default()
            },
        ]))
        .into(),
    );
    ui.draw();
    render::snapshot(&ui, "toolbar-hot-paths-centered");
    let star = ui::root_item(
        &ui.window,
        "Add current path to Hot Paths",
        AccessibleRole::Button,
    );
    let arrow = ui::root_item(&ui.window, "Hot Paths", AccessibleRole::Combobox);
    let star_rect = star.geometry();
    let arrow_rect = arrow.geometry();
    let star_origin = star.map_to_native_window(star_rect.origin);
    let arrow_origin = arrow.map_to_native_window(arrow_rect.origin);
    assert!(
        star_origin.x + star_rect.width() <= arrow_origin.x + 0.5,
        "the star and dropdown must have disjoint hit targets"
    );
    ui.window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(
                arrow_origin.x + arrow_rect.width() / 2.0,
                arrow_origin.y + arrow_rect.height() / 2.0,
            ),
        });
    ui.draw();
    render::snapshot(&ui, "toolbar-hot-paths-hover");
    drop((star, arrow));
    ui::click_root(
        &ui.window,
        "Add current path to Hot Paths",
        AccessibleRole::Button,
    );
    assert_eq!(added.borrow().as_slice(), &[(0, "文档".into(), 0)]);
    assert!(
        !ui::has_popup(&ui.window),
        "star adds directly; arrow opens menu"
    );
    ui::click_root(&ui.window, "Hot Paths", AccessibleRole::Combobox);
    ui.draw();
    ui::click_popup(&ui.window, "Add path", AccessibleRole::Button);
    assert_eq!(added.borrow().len(), 2);
    ui.window.hide().unwrap();
}

#[test]
fn hot_path_toast_stays_below_the_button_for_three_seconds() {
    let (mut ui, clock) = ui::TestUi::with_virtual_clock();
    let message = "Added to Hot Paths: /srv/work";
    ui.window.set_toast_text(message.into());
    ui.draw();
    let picker = ui::root_item(&ui.window, "Hot Paths", AccessibleRole::Combobox);
    let toast = ui::root_item(&ui.window, message, AccessibleRole::Text);
    let picker_rect = picker.geometry();
    let picker_origin = picker.map_to_native_window(picker_rect.origin);
    let toast_rect = toast.geometry();
    let toast_origin = toast.map_to_native_window(toast_rect.origin);
    let gap = toast_origin.y - picker_origin.y - picker_rect.height();
    assert!(
        (0.0..=8.0).contains(&gap),
        "toast should sit below the button, gap was {gap}"
    );
    assert!(
        (toast_origin.x + toast_rect.width() - picker_origin.x - picker_rect.width()).abs() <= 1.0
    );

    let sample = (
        toast_origin.x + 12.0,
        toast_origin.y + toast_rect.height() / 2.0,
    );
    let background = ui.pixel(sample.0, sample.1);
    ui.window.set_toast_generation(1);
    ui.draw();
    let visible = ui.pixel(sample.0, sample.1);
    assert_ne!(visible, background, "toast appears immediately");
    for step in [2500, 500] {
        ui::advance(&clock, Duration::from_millis(step));
        ui.draw();
        assert_eq!(
            ui.pixel(sample.0, sample.1),
            visible,
            "toast stays fully visible for three seconds"
        );
    }
    ui::advance(&clock, Duration::from_millis(200));
    ui.draw();
    assert_eq!(
        ui.pixel(sample.0, sample.1),
        background,
        "toast fades out on its own"
    );
}

#[test]
fn pointer_action_does_not_leave_a_checked_looking_outline_but_keyboard_focus_is_visible() {
    let mut test = ui::TestUi::new();
    // A narrow window scrolls the toolbar. Its scroll buttons keep the focus a click gives
    // them (other toolbar actions return it to the file list or open a dialog).
    test.resize(360, 600);
    let label = "Scroll toolbar right";
    let button = ui::root_item(&test.window, label, AccessibleRole::Button);
    assert!(button.is_visible(), "the toolbar must overflow at 360px");
    let rect = button.geometry();
    let origin = button.map_to_native_window(rect.origin);
    let points = [
        (origin.x, origin.y + rect.height() / 2.0),
        (origin.x + rect.width() / 2.0, origin.y),
        (
            origin.x + rect.width() - 1.0,
            origin.y + rect.height() / 2.0,
        ),
        (
            origin.x + rect.width() / 2.0,
            origin.y + rect.height() - 1.0,
        ),
    ];
    test.draw();
    let idle = points.map(|(x, y)| test.pixel(x, y));
    ui::click_root(&test.window, label, AccessibleRole::Button);
    test.window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerExited);
    test.draw();
    assert!(
        ui::root_item(&test.window, "Scroll toolbar left", AccessibleRole::Button).is_visible()
    );
    assert_eq!(
        points.map(|(x, y)| test.pixel(x, y)),
        idle,
        "a pointer action leaves no checked-looking outline"
    );
    render::snapshot(&test, "toolbar-after-pointer-action");
    // A key press while the button keeps its focus is keyboard navigation: the focus
    // frame appears, in the theme's active frame color, on every edge.
    ui::key(&test.window, slint::platform::Key::Shift);
    test.draw();
    let focused = points.map(|(x, y)| test.pixel(x, y));
    let frame = test
        .window
        .global::<midnight_ui::Theme>()
        .get_active_frame();
    let distance = |pixel: slint::Rgb8Pixel| {
        u32::from(pixel.r.abs_diff(frame.red()))
            + u32::from(pixel.g.abs_diff(frame.green()))
            + u32::from(pixel.b.abs_diff(frame.blue()))
    };
    for (pixel, idle) in focused.iter().zip(idle) {
        assert!(
            distance(*pixel) < distance(idle),
            "keyboard focus must be visible on every edge, in the active frame color: \
             {pixel:?} (idle {idle:?}, frame {frame:?})"
        );
    }
    render::snapshot(&test, "toolbar-keyboard-focus");
}

/// A panel's filter line holds a line of its hint font where that font's line is taller
/// than the font size and 8 px: the test stands in for such a font (Adwaita Sans) by
/// raising `Theme.text-line` as the window's probe would measure it (wave 3 of the
/// layout review). Its text keeps the line's room at every font size and density.
#[test]
fn the_filter_line_holds_a_measured_line_of_its_text() {
    use midnight_ui::Theme;
    let mut ui = ui::TestUi::new();
    ui.window.set_left_filter_label("*.rs;*.toml".into());
    let mut findings = Vec::new();
    for (density, font) in [(0, 12), (0, 32), (1, 15), (1, 32)] {
        ui.window.invoke_apply_fonts("".into(), font, font);
        ui.window.invoke_apply_preferences(0, density);
        for scale in [None, Some(1.45_f32)] {
            let theme = ui.window.global::<Theme>();
            if let Some(scale) = scale {
                theme.set_text_line((theme.get_font_size() * scale).ceil());
            }
            ui.draw();
            let theme = ui.window.global::<Theme>();
            let line =
                (theme.get_text_line() * theme.get_hint_font() / theme.get_font_size()).ceil();
            let strip = ui::root_item(&ui.window, "*.rs;*.toml", AccessibleRole::Button);
            let height = strip.geometry().height();
            if height + 0.5 < line + 4.0 || height + 0.5 < theme.get_hint_font() + 8.0 {
                findings.push(format!(
                    "density {density}, font {font}, line {:?}: the filter line is {height}px for a {line}px line",
                    scale
                ));
            }
        }
    }
    assert!(findings.is_empty(), "{findings:#?}");
}
