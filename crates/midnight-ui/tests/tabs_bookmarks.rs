//! Real keyboard and pointer routing for tab identities and persistent bookmarks.
use crate::support::ui;

use i_slint_core::{
    accessibility::AccessibleStringProperty,
    item_tree::{ItemRc, ParentItemTraversalMode},
    items::AccessibleRole,
    window::WindowInner,
};
use midnight_ui::{
    BookmarkRow, LocationRole, LocationRow, MainWindow, NavigationChoiceRow, TabRow,
};
use slint::{
    ComponentHandle, ModelRc, SharedString, VecModel,
    platform::{Key, PointerEventButton, WindowEvent},
};
use std::{cell::RefCell, rc::Rc, time::Duration};

use ui::platform_keys;

fn chord(window: &MainWindow, modifiers: &[Key], text: impl Into<SharedString>) {
    for modifier in modifiers {
        window.window().dispatch_event(WindowEvent::KeyPressed {
            text: (*modifier).into(),
        });
    }
    platform_keys::key(window, text.into());
    for modifier in modifiers.iter().rev() {
        window.window().dispatch_event(WindowEvent::KeyReleased {
            text: (*modifier).into(),
        });
    }
}
fn click(window: &MainWindow, x: f32, y: f32) {
    let position = slint::LogicalPosition::new(x, y);
    pointer_click(window, position, PointerEventButton::Left);
}
fn pointer_click(
    window: &MainWindow,
    position: slint::LogicalPosition,
    button: PointerEventButton,
) {
    window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    window
        .window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    window
        .window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
}
fn tab(identity: &str, label: &str, active: bool) -> TabRow {
    TabRow {
        identity: identity.into(),
        label: label.into(),
        path: format!("D:\\文档\\{label}").into(),
        active,
    }
}

fn close_tab_hint(label: &str) -> String {
    format!(
        "Close tab: {label}\nD:\\文档\\{label}\nClose active tab (Ctrl+W). The last tab stays open."
    )
}

fn active_overflow_tab(window: &MainWindow) -> slint::LogicalPosition {
    fn find(item: ItemRc) -> Option<ItemRc> {
        if item.accessible_role() == AccessibleRole::Button
            && item
                .accessible_string_property(AccessibleStringProperty::Label)
                .is_some_and(|value| {
                    value == "Long folder title 文档\nD:\\文档\\Long folder title 文档"
                })
            && item
                .accessible_string_property(AccessibleStringProperty::Checked)
                .is_some_and(|value| value == "true")
        {
            return Some(item);
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            child = item.next_sibling();
            if let Some(found) = find(item) {
                return Some(found);
            }
        }
        None
    }
    let item = find(ItemRc::new_root(
        WindowInner::from_pub(window.window()).component(),
    ))
    .expect("the active folder tab remains accessible among equal captions");
    let rect = item.geometry();
    let origin = item.map_to_native_window(rect.origin);
    assert!(origin.x >= window.get_left_list_left() - 1.0);
    assert!(
        origin.x + rect.size.width <= window.get_left_list_left() + window.get_left_list_width()
    );
    slint::LogicalPosition::new(
        origin.x + rect.size.width / 2.0,
        origin.y + rect.size.height / 2.0,
    )
}

#[test]
fn tabs_and_bookmark_shortcuts_follow_actual_file_focus() {
    // Double clicks follow this virtual clock, never real elapsed time.
    let (ui, clock) = ui::TestUi::with_virtual_clock();
    let window = ui.window.clone_strong();
    let native = ui.native.clone();
    window.set_left_tabs(ModelRc::new(VecModel::from(vec![
        tab("11", "A", true),
        tab("12", "B", false),
    ])));
    window.set_right_tabs(ModelRc::new(VecModel::from(vec![
        tab("21", "C", true),
        tab("22", "D", false),
    ])));
    window.set_bookmarks(ModelRc::new(VecModel::from(vec![BookmarkRow {
        identity: "31".into(),
        label: "文档 [work]".into(),
        path: "D:\\文档\\work".into(),
        path_tail: "\\work".into(),
        slot: 1,
        note: Default::default(),
    }])));
    window.set_left_path("D:\\文档".into());
    window.set_left_locations(ModelRc::new(VecModel::from(vec![
        LocationRow {
            identity: "bookmark:0:31".into(),
            kind: LocationRole::HotPath,
            compact_label: "1".into(),
            tooltip: "D:\\文档\\work".into(),
            ..Default::default()
        },
        LocationRow {
            identity: "bookmark:0:32".into(),
            kind: LocationRole::HotPath,
            compact_label: "0".into(),
            tooltip: "D:\\zero".into(),
            ..Default::default()
        },
    ])));
    window.set_left_bookmark_name("文档".into());
    window.set_hot_path_choices(ModelRc::new(VecModel::from(vec![NavigationChoiceRow {
        identity: "manage-hot-paths".into(),
        label: "Manage Hot Paths…".into(),
        ..Default::default()
    }])));
    let events = Rc::new(RefCell::new(Vec::<String>::new()));
    let captured = events.clone();
    window.on_tab_new(move |pane| captured.borrow_mut().push(format!("new:{pane}")));
    let captured = events.clone();
    window.on_tab_cycle(move |pane, direction| {
        captured
            .borrow_mut()
            .push(format!("cycle:{pane}:{direction}"))
    });
    let captured = events.clone();
    window.on_tab_close_active(move |pane| {
        captured.borrow_mut().push(format!("close-active:{pane}"))
    });
    let captured = events.clone();
    window.on_tab_number(move |pane, number| {
        captured
            .borrow_mut()
            .push(format!("tab-number:{pane}:{number}"))
    });
    let captured = events.clone();
    window.on_bookmark_jump(move |pane, slot| {
        captured.borrow_mut().push(format!("jump:{pane}:{slot}"))
    });
    let captured = events.clone();
    window.on_bookmark_slot(move |pane, slot| {
        captured.borrow_mut().push(format!("slot:{pane}:{slot}"))
    });
    let captured = events.clone();
    window.on_bookmark_add(move |pane, name, slot| {
        captured
            .borrow_mut()
            .push(format!("add:{pane}:{name}:{slot}"))
    });
    window.invoke_focus_files();
    chord(&window, &[], "1");
    chord(&window, &[], "0");
    assert_eq!(window.get_left_search_query().as_str(), "10");
    assert!(events.borrow().is_empty());
    chord(&window, &[Key::Alt], "1");
    assert_eq!(window.get_left_search_query().as_str(), "10");
    chord(&window, &[Key::Control], "1");
    assert_eq!(events.borrow().as_slice(), ["jump:0:1"]);
    chord(&window, &[], Key::Escape);
    window.set_native_digit_event(true);
    chord(&window, &[Key::Alt], "1");
    assert!(!window.get_left_search_active());
    window.set_native_digit_event(false);
    events.borrow_mut().clear();
    chord(&window, &[Key::Control], "t");
    chord(&window, &[Key::Control], "w");
    chord(&window, &[Key::Control], Key::Tab);
    assert!(window.get_command_focused());
    chord(&window, &[Key::Control], Key::Tab);
    chord(&window, &[Key::Control, Key::Shift], Key::Tab);
    chord(&window, &[Key::Control], "1");
    chord(&window, &[Key::Control], "0");
    chord(&window, &[Key::Shift], "0");
    chord(&window, &[Key::Control, Key::Alt], "2");
    chord(&window, &[Key::Shift, Key::Alt], "3");
    chord(&window, &[Key::Control, Key::Shift], "0");
    chord(&window, &[Key::Control, Key::Shift], "1");
    chord(&window, &[Key::Control, Key::Shift], "9");
    chord(&window, &[Key::Control, Key::Shift], "+");
    assert_eq!(
        *events.borrow(),
        [
            "new:0",
            "close-active:0",
            "cycle:0:-1",
            "jump:0:1",
            "jump:0:10",
            "slot:0:10",
            "tab-number:0:1",
            "tab-number:0:9",
            "add:0:文档:0"
        ]
    );
    assert_eq!(window.get_focused_pane(), 0);
    window.set_active_pane(1);
    window.invoke_focus_files();
    chord(&window, &[Key::Control], "1");
    assert_eq!(events.borrow().last().unwrap(), "jump:1:1");
    window.set_native_shortcuts_authoritative(true);
    let native_count = events.borrow().len();
    chord(&window, &[Key::Control], "1");
    chord(&window, &[Key::Control, Key::Alt], "2");
    chord(&window, &[Key::Shift], "3");
    assert_eq!(
        events.borrow().len(),
        native_count,
        "native physical handling must disable logical fallback, including rejected AltGr chords"
    );
    window.set_native_shortcuts_authoritative(false);
    window.invoke_focus_command();
    let count = events.borrow().len();
    for digit in ["1", "2", "3", "0"] {
        chord(&window, &[], digit);
    }
    assert_eq!(window.get_command_text().as_str(), "1230");
    for (mods, text) in [
        (vec![Key::Control], "t"),
        (vec![Key::Control], "w"),
        (vec![Key::Control], "1"),
        (vec![Key::Control, Key::Shift], "1"),
    ] {
        chord(&window, &mods, text);
    }
    assert_eq!(
        events.borrow().len(),
        count,
        "navigation shortcuts must not steal command editing"
    );
    chord(&window, &[Key::Control], Key::Tab);
    assert_eq!(window.get_focused_pane(), 1);
    chord(&window, &[Key::Control], "g");
    for digit in ["1", "2", "3", "0"] {
        chord(&window, &[], digit);
    }
    assert_eq!(window.get_right_path_draft().as_str(), "1230");
    chord(&window, &[Key::Control], "t");
    chord(&window, &[Key::Control], "1");
    assert_eq!(
        events.borrow().len(),
        count,
        "navigation shortcuts must not steal path editing"
    );
    chord(&window, &[], Key::Escape);
    window.set_right_search_query("".into());
    chord(&window, &[], "a");
    chord(&window, &[], "1");
    assert_eq!(window.get_right_search_query().as_str(), "a1");
    assert_eq!(
        events.borrow().len(),
        count,
        "digit must edit an active filename search"
    );
    chord(&window, &[], Key::Escape);
    let selected = Rc::new(RefCell::new(Vec::new()));
    let captured = selected.clone();
    window.on_tab_select(move |pane, identity| captured.borrow_mut().push((pane, identity)));
    let closed = Rc::new(RefCell::new(Vec::new()));
    let captured = closed.clone();
    window.on_tab_close(move |pane, identity| captured.borrow_mut().push((pane, identity)));
    let weak = window.as_weak();
    window.on_activate(move |pane| weak.upgrade().unwrap().set_active_pane(pane));
    let mut pixels = vec![slint::Rgb8Pixel::default(); 1340 * 820];
    let draw = |pixels: &mut [slint::Rgb8Pixel]| {
        native.draw_if_needed(|renderer| {
            renderer.render(pixels, 1340);
        });
    };
    draw(&mut pixels);
    for (path, number) in [("D:\\文档\\work", "1"), ("D:\\zero", "0")] {
        assert!(
            ui::text_values(ui::root_item(&window, path, AccessibleRole::Button))
                .iter()
                .any(|text| text == number),
            "drive button must display its Hot Path digit"
        );
    }
    let button_pixels = |path| {
        let center = ui::root_position(&window, path, AccessibleRole::Button);
        let mut sample = Vec::new();
        for y in center.y as usize - 8..center.y as usize + 8 {
            for x in center.x as usize - 8..center.x as usize + 8 {
                sample.push(pixels[y * 1340 + x]);
            }
        }
        sample
    };
    assert_ne!(
        button_pixels("D:\\文档\\work"),
        button_pixels("D:\\zero"),
        "numbered Hot Paths must render distinct digits, not identical star icons"
    );
    ui::click_root(&window, "B\nD:\\文档\\B", AccessibleRole::Button);
    assert_eq!(*selected.borrow(), vec![(0, SharedString::from("12"))]);
    assert_eq!(window.get_focused_pane(), 0);
    draw(&mut pixels);
    let position = ui::root_position(&window, "B\nD:\\文档\\B", AccessibleRole::Button);
    pointer_click(&window, position, PointerEventButton::Middle);
    assert_eq!(*closed.borrow(), vec![(0, SharedString::from("12"))]);
    assert_eq!(
        selected.borrow().len(),
        1,
        "middle-click must only close its tab"
    );
    closed.borrow_mut().clear();
    window.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Middle,
    });
    window.set_left_tabs(ModelRc::new(VecModel::from(vec![
        tab("12", "B", false),
        tab("11", "A", true),
    ])));
    draw(&mut pixels);
    window
        .window()
        .dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Middle,
        });
    assert!(
        closed.borrow().is_empty(),
        "reordering during middle press must not close a tab"
    );
    window.set_left_tabs(ModelRc::new(VecModel::from(vec![
        tab("11", "A", true),
        tab("12", "B", false),
    ])));
    draw(&mut pixels);
    let tab_item = ui::root_item(&window, "B\nD:\\文档\\B", AccessibleRole::Button);
    let close = ui::root_item(&window, &close_tab_hint("B"), AccessibleRole::Button);
    let mut ancestors = std::iter::successors(
        close.parent_item(ParentItemTraversalMode::StopAtPopups),
        |item| item.parent_item(ParentItemTraversalMode::StopAtPopups),
    );
    assert!(
        ancestors.any(|item| item == tab_item),
        "close belongs to the tab frame"
    );

    let tab_rect = tab_item.geometry();
    let close_rect = close.geometry();
    let tab_origin = tab_item.map_to_native_window(tab_rect.origin);
    let close_origin = close.map_to_native_window(close_rect.origin);
    let right_inset = tab_origin.x + tab_rect.size.width - close_origin.x - close_rect.size.width;
    let top_inset = close_origin.y - tab_origin.y;
    let bottom_inset =
        tab_origin.y + tab_rect.size.height - close_origin.y - close_rect.size.height;
    for (edge, inset) in [
        ("right", right_inset),
        ("top", top_inset),
        ("bottom", bottom_inset),
    ] {
        assert!(
            (inset - 3.0).abs() <= 0.5,
            "{edge} close inset was {inset}px"
        );
    }

    let close_center = slint::LogicalPosition::new(
        close_origin.x + close_rect.size.width / 2.0,
        close_origin.y + close_rect.size.height / 2.0,
    );
    for button in [PointerEventButton::Left, PointerEventButton::Middle] {
        pointer_click(&window, close_center, button);
        assert_eq!(*closed.borrow(), vec![(0, SharedString::from("12"))]);
        assert_eq!(
            selected.borrow().len(),
            1,
            "{button:?} on close must not select the tab"
        );
        closed.borrow_mut().clear();
    }
    let position = ui::root_position(&window, &close_tab_hint("A"), AccessibleRole::Button);
    window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    window.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Middle,
    });
    window.set_left_tabs(ModelRc::new(VecModel::from(vec![
        tab("12", "B", false),
        tab("11", "A", true),
    ])));
    draw(&mut pixels);
    window
        .window()
        .dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Middle,
        });
    assert!(
        closed.borrow().is_empty(),
        "reordering during middle press on X must not close a tab"
    );
    window.set_left_tabs(ModelRc::new(VecModel::from(vec![
        tab("11", "A", true),
        tab("12", "B", false),
    ])));
    draw(&mut pixels);
    let button = PointerEventButton::Left;
    window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    window
        .window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    window.set_left_tabs(ModelRc::new(VecModel::from(vec![
        tab("12", "B", false),
        tab("11", "A", true),
    ])));
    draw(&mut pixels);
    window
        .window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
    assert!(
        closed.borrow().is_empty(),
        "reordering tabs during a press must not close either identity"
    );
    ui::click_root(&window, &close_tab_hint("B"), AccessibleRole::Button);
    assert_eq!(*closed.borrow(), vec![(0, SharedString::from("12"))]);
    window.set_left_tabs(ModelRc::new(VecModel::from(vec![tab("11", "A", true)])));
    draw(&mut pixels);
    ui::click_root(&window, &close_tab_hint("A"), AccessibleRole::Button);
    let position = ui::root_position(&window, "A\nD:\\文档\\A", AccessibleRole::Button);
    pointer_click(&window, position, PointerEventButton::Middle);
    let close_position = ui::root_position(&window, &close_tab_hint("A"), AccessibleRole::Button);
    pointer_click(&window, close_position, PointerEventButton::Middle);
    assert_eq!(
        closed.borrow().len(),
        1,
        "the last tab must not expose a close action"
    );
    ui::click_root(
        &window,
        "Open a new folder tab (Ctrl+T)",
        AccessibleRole::Button,
    );
    assert_eq!(events.borrow().last().unwrap(), "new:0");
    // The blank part of either tab strip duplicates its own active location.
    for (pane, label) in [(0, "A\nD:\\文档\\A"), (1, "D\nD:\\文档\\D")] {
        let tab_position = ui::root_position(&window, label, AccessibleRole::Button);
        let blank = slint::LogicalPosition::new(tab_position.x + 180.0, tab_position.y);
        let before = events.borrow().len();
        // No earlier click can pair with this one; the next one, at the same
        // virtual instant, is a double click.
        ui::advance(&clock, Duration::from_secs(1));
        pointer_click(&window, blank, PointerEventButton::Left);
        assert_eq!(events.borrow().len(), before, "single blank click");
        pointer_click(&window, blank, PointerEventButton::Left);
        assert_eq!(
            events.borrow().len(),
            before + 1,
            "double blank click in pane {pane}"
        );
        assert_eq!(events.borrow().last().unwrap(), &format!("new:{pane}"));
        for button in [PointerEventButton::Middle, PointerEventButton::Right] {
            pointer_click(&window, blank, button);
            pointer_click(&window, blank, button);
        }
        assert_eq!(
            events.borrow().len(),
            before + 1,
            "only a left double click creates a tab"
        );
        pointer_click(&window, tab_position, PointerEventButton::Left);
        pointer_click(&window, tab_position, PointerEventButton::Left);
        assert_eq!(
            events.borrow().len(),
            before + 1,
            "tab bodies do not create tabs"
        );
    }
    window.set_left_tabs(ModelRc::new(VecModel::from(
        (0..32)
            .map(|index| {
                tab(
                    &format!("overflow-{index}"),
                    "Long folder title 文档",
                    index == 31,
                )
            })
            .collect::<Vec<_>>(),
    )));
    draw(&mut pixels);
    let position = active_overflow_tab(&window);
    click(&window, position.x, position.y);
    assert_eq!(
        selected.borrow().last(),
        Some(&(0, SharedString::from("overflow-31"))),
        "the last active tab must be revealed across an overflowing strip"
    );
    window.set_left_tabs(ModelRc::new(VecModel::from(
        (0..32)
            .map(|index| {
                tab(
                    &format!("overflow-{index}"),
                    "Long folder title 文档",
                    index == 0,
                )
            })
            .collect::<Vec<_>>(),
    )));
    draw(&mut pixels);
    let position = active_overflow_tab(&window);
    click(&window, position.x, position.y);
    assert_eq!(
        selected.borrow().last(),
        Some(&(0, SharedString::from("overflow-0"))),
        "cycling back must reveal the first tab"
    );
    window.set_left_tabs(ModelRc::new(VecModel::from(vec![tab("11", "A", true)])));
    draw(&mut pixels);
    let captured = events.clone();
    window.on_bookmark_remove(move |identity| {
        captured.borrow_mut().push(format!("remove:{identity}"))
    });
    let captured = events.clone();
    window.on_bookmark_open(move |pane, identity| {
        captured
            .borrow_mut()
            .push(format!("open:{pane}:{identity}"))
    });
    let captured = events.clone();
    window
        .on_open_hot_paths_window(move |pane| captured.borrow_mut().push(format!("manage:{pane}")));
    draw(&mut pixels);
    ui::click_root(&window, "Hot Paths", AccessibleRole::Combobox);
    chord(&window, &[], Key::Return);
    assert_eq!(
        events.borrow().last().unwrap(),
        "manage:0",
        "dropdown opens the captured pane's native manager"
    );
    window.hide().unwrap();
}

/// The product of the opacity layers at and above the item.
fn shown_opacity(item: &ItemRc) -> f32 {
    let mut current = Some(item.clone());
    let mut opacity = 1.0;
    while let Some(node) = current {
        if let Some(layer) = node.downcast::<i_slint_core::items::Opacity>() {
            opacity *= layer.as_pin_ref().opacity();
        }
        current = node.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
    opacity
}

#[test]
fn tab_close_shows_on_hover_and_always_on_touch() {
    let mut test = ui::TestUi::new();
    test.window.set_left_tabs(ModelRc::new(VecModel::from(vec![
        tab("11", "A", true),
        tab("12", "B", false),
    ])));
    test.draw();
    let close = |test: &ui::TestUi| {
        ui::root_item(&test.window, &close_tab_hint("B"), AccessibleRole::Button)
    };
    let hover = |test: &mut ui::TestUi, position| {
        test.window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        test.draw();
    };
    assert!(shown_opacity(&close(&test)) < 0.01, "hidden at rest");
    let body = ui::root_item(&test.window, "B\nD:\\文档\\B", AccessibleRole::Button);
    let body_rect = body.geometry();
    let body_origin = body.map_to_native_window(body_rect.origin);
    hover(
        &mut test,
        slint::LogicalPosition::new(
            body_origin.x + 12.0,
            body_origin.y + body_rect.height() / 2.0,
        ),
    );
    assert!(
        shown_opacity(&close(&test)) > 0.99,
        "shown while its tab is hovered"
    );
    let button = close(&test);
    let rect = button.geometry();
    let origin = button.map_to_native_window(rect.origin);
    hover(
        &mut test,
        slint::LogicalPosition::new(
            origin.x + rect.width() / 2.0,
            origin.y + rect.height() / 2.0,
        ),
    );
    assert!(
        shown_opacity(&close(&test)) > 0.99,
        "shown while it is hovered itself"
    );
    test.window
        .window()
        .dispatch_event(WindowEvent::PointerExited);
    test.draw();
    assert!(
        shown_opacity(&close(&test)) < 0.01,
        "hidden again without hover"
    );
    // Touch input has no hover, so the button is always there.
    test.window.invoke_apply_preferences(0, 1);
    test.draw();
    assert!(shown_opacity(&close(&test)) > 0.99, "always shown on touch");
    test.window.invoke_apply_preferences(0, 0);
    test.draw();
    assert!(shown_opacity(&close(&test)) < 0.01);
}
