//! Exercise native identities through the installed tab/bookmark UI bridge.
use crate::support::ui;

use i_slint_core::items::AccessibleRole;
use midnight_core::*;
use midnight_ui::{Presenter, Theme, install};
use slint::{ComponentHandle, Model};
use std::{cell::RefCell, rc::Rc};

#[test]
fn hot_path_star_fill_tracks_the_active_location() {
    let mut ui = ui::TestUi::bare();
    let window = ui.window.clone_strong();
    let root = std::env::temp_dir();
    // Equal folder names in different parents are distinct Hot Paths.
    let presenter = Rc::new(RefCell::new(Presenter::new(
        root.join("left").join("projects"),
        root.join("right").join("projects"),
    )));
    presenter
        .borrow_mut()
        .apply(Event::PreferencesLoaded(Ok(Box::default())));
    install(&window, presenter.clone(), Rc::new(|_| true));
    midnight_ui::refresh(&window, &presenter.borrow());

    // The outline leaves the centre transparent. The filled star paints it
    // with the same theme tint as its strokes.
    let mut filled = || {
        ui.draw();
        let center = ui::root_position(
            &window,
            "Add current path to Hot Paths",
            AccessibleRole::Button,
        );
        let pixel = ui.pixels[center.y as usize * ui.width + center.x as usize];
        let tint = window.global::<Theme>().get_secondary_text();
        [pixel.r, pixel.g, pixel.b]
            .into_iter()
            .zip([tint.red(), tint.green(), tint.blue()])
            .all(|(actual, expected)| actual.abs_diff(expected) <= 2)
    };
    assert!(!filled());
    window.invoke_bookmark_add(0, "Projects".into(), 0);
    assert!(filled());
    let saved = window.get_bookmarks().row_data(0).unwrap().identity;
    window.invoke_activate(1);
    assert!(!filled(), "the other projects folder is unsaved");
    window.invoke_bookmark_open(1, saved.clone());
    assert!(filled(), "the other panel now displays the saved path");
    window.invoke_bookmark_remove(saved);
    assert!(!filled(), "removing the saved path clears the star");
    window.hide().unwrap();
}

#[test]
fn installed_navigation_bridge_uses_ids_and_focuses_requested_panel() {
    let ui = ui::TestUi::bare();
    let window = ui.window.clone_strong();
    let left = std::env::temp_dir().join("left 文档");
    let right = std::env::temp_dir().join("right 👩🏽‍💻");
    let presenter = Rc::new(RefCell::new(Presenter::new(left.clone(), right.clone())));
    presenter
        .borrow_mut()
        .apply(Event::PreferencesLoaded(Ok(Box::default())));
    let commands = Rc::new(RefCell::new(Vec::new()));
    let sent = commands.clone();
    install(
        &window,
        presenter.clone(),
        Rc::new(move |command| {
            sent.borrow_mut().push(command);
            true
        }),
    );
    midnight_ui::refresh(&window, &presenter.borrow());
    assert_eq!(window.get_left_tabs().row_count(), 1);
    assert_eq!(window.get_right_tabs().row_count(), 1);
    window.invoke_tab_new(1);
    assert_eq!(window.get_active_pane(), 1);
    assert_eq!(window.get_focused_pane(), 1);
    assert_eq!(window.get_right_tabs().row_count(), 2);
    let first = window.get_right_tabs().row_data(0).unwrap().identity;
    window.invoke_tab_select(1, first);
    assert_eq!(window.get_right_tabs().row_count(), 2);

    commands.borrow_mut().clear();
    // Toolbar, menu and manager additions pass zero for automatic assignment.
    window.invoke_bookmark_add(0, "文档 $(literal) & Žlutý".into(), 0);
    let bookmark = window.get_bookmarks().row_data(0).unwrap();
    assert_eq!(bookmark.label, "文档 $(literal) & Žlutý");
    assert_eq!(bookmark.slot, 1);
    let saved = commands.borrow().iter().any(|command| {
        matches!(command,
        Command::SavePreferences { preferences, .. }
            if preferences.bookmarks[0].path == left)
    });
    assert!(saved, "bookmark persistence captures the raw path");
    window.invoke_bookmark_add(0, "Same path again".into(), 0);
    assert_eq!(window.get_bookmarks().row_count(), 1);
    window.invoke_bookmark_add(1, "Other folder".into(), 0);
    let second = window.get_bookmarks().row_data(1).unwrap();
    assert_eq!(second.slot, 2);
    assert_eq!(window.get_bookmarks().row_data(0).unwrap().slot, 1);
    assert!(commands.borrow().iter().any(|command| matches!(command,
        Command::SavePreferences { preferences, .. }
            if preferences.bookmarks.len() == 2
                && preferences.bookmarks[0].path == left
                && preferences.bookmarks[0].slot == Some(1)
                && preferences.bookmarks[1].path == right
                && preferences.bookmarks[1].slot == Some(2))));
    for choices in [
        window.get_hot_path_choices(),
        window.get_navigation_choices(),
    ] {
        let labels: Vec<_> = choices
            .iter()
            .filter(|row| row.identity.starts_with("bookmark:"))
            .map(|row| row.compact_label.to_string())
            .collect();
        assert_eq!(labels, ["1", "2"]);
    }
    // Numbers follow the places: removing the second leaves the first as number 1.
    window.invoke_bookmark_remove(second.identity);
    for toolbar in [window.get_left_locations(), window.get_right_locations()] {
        assert!(
            toolbar
                .iter()
                .all(|row| row.kind != midnight_ui::LocationRole::HotPath),
            "saved paths appear in menus, not as individual toolbar buttons"
        );
    }
    let hot_path = window
        .get_hot_path_choices()
        .iter()
        .find(|row| row.kind == midnight_ui::LocationRole::HotPath)
        .unwrap();
    assert_eq!(hot_path.compact_label, "1");
    assert_eq!(hot_path.label.as_str(), format!("1  {}", left.display()));
    assert!(!hot_path.tooltip.contains("$(literal)"));
    assert!(window.get_navigation_choices().iter().any(|row| {
        row.kind == midnight_ui::LocationRole::HotPath
            && row.identity == hot_path.identity
            && row.label == hot_path.label
    }));
    commands.borrow_mut().clear();
    window.invoke_bookmark_open(1, bookmark.identity.clone());
    assert!(commands.borrow().iter().any(|command| matches!(command,
        Command::Navigate { pane: PaneId::Right, path, .. } if path == &left)));
    assert_eq!(window.get_active_pane(), 1);
    assert_eq!(window.get_focused_pane(), 1);
    assert!(!commands.borrow().iter().any(|command| matches!(
        command,
        Command::OpenEntry { .. } | Command::LaunchTerminal { .. }
    )));

    window.invoke_bookmark_remove(bookmark.identity.clone());
    assert_eq!(window.get_bookmarks().row_count(), 0);
    commands.borrow_mut().clear();
    window.invoke_bookmark_open(1, bookmark.identity);
    assert!(
        commands.borrow().is_empty(),
        "stale identities cannot navigate"
    );
    window.invoke_tab_close_active(1);
    window.invoke_tab_close_active(1);
    assert_eq!(
        window.get_right_tabs().row_count(),
        1,
        "last tab stays open"
    );
    window.hide().unwrap();
}
