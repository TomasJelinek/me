//! The Find Log window: it takes the keyboard from the Find window it is opened from
//! (the main window, its owner, has not got it then), and it follows the main window's
//! fonts while its search stands still. The software windows here have no platform:
//! the tests read which window the application asks to activate and play the window
//! manager's part by moving the active state. Its column headings sort the messages and
//! their grips resize the columns.
use crate::{
    dialog_host::activation_requested,
    fitted_footer_focus_tests::{key, resize},
    test_harness::Harness,
};
use i_slint_core::{
    accessibility::{AccessibilityAction, AccessibleStringProperty},
    item_tree::ItemRc,
    items::{AccessibleRole, ComplexText, SimpleText},
    window::WindowInner,
};
use midnight_core::{PaneId, UserPreferences};
use slint::{
    ComponentHandle,
    platform::{
        Key, PointerEventButton, WindowAdapter, WindowEvent,
        software_renderer::MinimalSoftwareWindow,
    },
};
use std::rc::Rc;

/// The Find window, shown and holding the keyboard as it does when the user works in it.
fn working_find(h: &mut Harness) -> (midnight_core::FindSessionId, Rc<MinimalSoftwareWindow>) {
    let id = h.presenter.borrow_mut().create_find(PaneId::Left).unwrap();
    h.refresh();
    let find = h.children.borrow().last().cloned().expect("a Find window");
    h.window
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(false));
    find.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    (id, find)
}

fn open_log(h: &mut Harness, id: midnight_core::FindSessionId) -> Rc<MinimalSoftwareWindow> {
    h.presenter.borrow_mut().open_find_log(id);
    h.refresh();
    h.children.borrow().last().cloned().expect("a Find Log")
}

/// The size of the log's heading text, which a log tall enough for its text shows.
fn heading_size(log: &MinimalSoftwareWindow) -> f32 {
    let window = WindowInner::from_pub(log.window());
    window.ensure_tree_instantiated();
    let root = ItemRc::new_root(window.component());
    let mut pending = vec![root];
    while let Some(item) = pending.pop() {
        let found = if let Some(text) = item.downcast::<SimpleText>() {
            let text = text.as_pin_ref();
            (text.text() == "Messages generated during searching:").then(|| text.font_size())
        } else {
            item.downcast::<ComplexText>().and_then(|text| {
                let text = text.as_pin_ref();
                (text.text() == "Messages generated during searching:").then(|| text.font_size())
            })
        };
        if let Some(size) = found {
            return size.get();
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            child = item.next_sibling();
            pending.push(item);
        }
    }
    panic!("the Find Log has no heading");
}

#[test]
fn the_find_log_takes_the_keyboard_from_the_find_window_it_is_opened_from() {
    let mut h = Harness::new(UserPreferences::default());
    let (id, find) = working_find(&mut h);
    let log = open_log(&mut h, id);
    assert!(!Rc::ptr_eq(&find, &log) && log.window().is_visible());
    assert!(
        activation_requested(log.window()),
        "the log opened from the Find window that has the keyboard takes it"
    );

    // With another application in front, a log opened later leaves the keyboard alone.
    h.presenter.borrow_mut().close_find_log(id);
    h.refresh();
    find.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(false));
    let log = open_log(&mut h, id);
    assert!(log.window().is_visible());
    assert!(
        !activation_requested(log.window()),
        "a log never takes another application's keyboard"
    );
}

#[test]
fn the_log_of_a_search_standing_still_follows_the_main_windows_fonts() {
    let mut h = Harness::new(UserPreferences::default());
    let (id, _find) = working_find(&mut h);
    let log = open_log(&mut h, id);
    resize(&mut h, &log, 1300, 800);
    let before = heading_size(&log);
    // Nothing in the search changes; only the text size does.
    h.presenter
        .borrow_mut()
        .preferences
        .values
        .desktop_font_size = 32;
    h.refresh();
    assert!(
        heading_size(&log) > before,
        "the log restyles with its Find window: {before} px stayed"
    );
}

/// Every shown item of the log with this accessible role, in tree order.
pub(super) fn items(log: &MinimalSoftwareWindow, role: AccessibleRole) -> Vec<ItemRc> {
    let window = WindowInner::from_pub(log.window());
    window.ensure_tree_instantiated();
    let mut found = Vec::new();
    let mut pending = vec![ItemRc::new_root(window.component())];
    while let Some(item) = pending.pop() {
        if item.is_visible() && item.accessible_role() == role {
            found.push(item.clone());
        }
        let mut children = Vec::new();
        let mut child = item.first_child();
        while let Some(next) = child {
            child = next.next_sibling();
            children.push(next);
        }
        pending.extend(children.into_iter().rev());
    }
    found
}

fn label(item: &ItemRc) -> String {
    item.accessible_string_property(AccessibleStringProperty::Label)
        .unwrap_or_default()
        .to_string()
}

/// The paths of the shown messages, top to bottom, and the chosen one's.
fn shown_paths(log: &MinimalSoftwareWindow) -> (Vec<String>, Option<String>) {
    let mut rows: Vec<_> = items(log, AccessibleRole::ListItem)
        .into_iter()
        .map(|row| {
            let top = row.map_to_native_window(row.geometry().origin).y;
            let label = label(&row);
            let path = label.rsplit(", ").next().unwrap_or_default().to_owned();
            let chosen = row
                .accessible_string_property(AccessibleStringProperty::ItemSelected)
                .is_some_and(|selected| selected == "true");
            (top, path, chosen)
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let chosen = rows.iter().find(|row| row.2).map(|row| row.1.clone());
    (rows.into_iter().map(|row| row.1).collect(), chosen)
}

fn paths(shown: &[&str], chosen: &str) -> (Vec<String>, Option<String>) {
    (
        shown.iter().map(|path| path.to_string()).collect(),
        Some(chosen.into()),
    )
}

fn heading(log: &MinimalSoftwareWindow, title: &str) -> ItemRc {
    items(log, AccessibleRole::Button)
        .into_iter()
        .find(|item| label(item) == format!("Sort by {title}"))
        .unwrap_or_else(|| panic!("no {title} heading"))
}

fn sort_state(log: &MinimalSoftwareWindow, title: &str) -> String {
    heading(log, title)
        .accessible_string_property(AccessibleStringProperty::Value)
        .unwrap_or_default()
        .to_string()
}

fn sort_by(h: &mut Harness, log: &MinimalSoftwareWindow, title: &str) {
    heading(log, title).accessible_action(&AccessibilityAction::Default);
    h.settle();
}

/// The search reported these failures: an operation and a path each.
fn failures(h: &mut Harness, id: midnight_core::FindSessionId, failures: &[(&'static str, &str)]) {
    {
        let mut p = h.presenter.borrow_mut();
        let s = p.finds.sessions.get_mut(&id).unwrap();
        s.issues = failures
            .iter()
            .map(|(operation, path)| {
                midnight_core::FsError::from_io(
                    operation,
                    std::path::Path::new(path),
                    std::io::Error::new(std::io::ErrorKind::PermissionDenied, "Access is denied."),
                )
            })
            .collect();
        s.progress.errors = failures.len() as u64;
        s.revision += 1;
    }
    h.refresh();
}

#[test]
fn log_headings_sort_the_messages_and_keep_the_chosen_one_chosen() {
    let mut h = Harness::new(UserPreferences::default());
    let (id, _find) = working_find(&mut h);
    let arose = [
        ("find child", "/b"),
        ("find directory", "/c"),
        ("find content", "/a"),
    ];
    failures(&mut h, id, &arose);
    let log = open_log(&mut h, id);
    resize(&mut h, &log, 1100, 700);
    assert_eq!(
        shown_paths(&log),
        paths(&["/b", "/c", "/a"], "/b"),
        "as they arose"
    );
    assert_eq!(sort_state(&log, "Type"), "Not sorted");
    // Choose /c, then sort by File or Directory: /c stays chosen.
    key(&mut h, &log, Key::DownArrow);
    sort_by(&mut h, &log, "File or Directory");
    assert_eq!(shown_paths(&log), paths(&["/a", "/b", "/c"], "/c"));
    assert_eq!(sort_state(&log, "File or Directory"), "Ascending");
    assert_eq!(sort_state(&log, "Text"), "Not sorted");
    // A second click turns the direction.
    sort_by(&mut h, &log, "File or Directory");
    assert_eq!(sort_state(&log, "File or Directory"), "Descending");
    assert_eq!(shown_paths(&log), paths(&["/c", "/b", "/a"], "/c"));
    // A message that arrives takes its place in the sorted log.
    failures(
        &mut h,
        id,
        &[arose[0], arose[1], arose[2], ("find child", "/bb")],
    );
    assert_eq!(shown_paths(&log), paths(&["/c", "/bb", "/b", "/a"], "/c"));
    // The keys move through the messages as they are shown.
    key(&mut h, &log, Key::DownArrow);
    assert_eq!(shown_paths(&log).1.as_deref(), Some("/bb"));
    // By text, what failed: "Error opening" before "Error reading …".
    sort_by(&mut h, &log, "Text");
    assert_eq!(shown_paths(&log), paths(&["/b", "/bb", "/c", "/a"], "/bb"));
}

#[test]
fn log_columns_resize_at_their_grips_and_the_rows_follow() {
    let mut h = Harness::new(UserPreferences::default());
    let (id, _find) = working_find(&mut h);
    failures(&mut h, id, &[("find child", "/grip")]);
    let log = open_log(&mut h, id);
    resize(&mut h, &log, 1100, 700);
    let text = |log: &MinimalSoftwareWindow, caption: &str| {
        items(log, AccessibleRole::Text)
            .into_iter()
            .find(|item| label(item) == caption)
            .unwrap_or_else(|| panic!("no {caption:?} text"))
    };
    // Left and right edges and the vertical middle.
    let edges = |item: &ItemRc| {
        let origin = item.map_to_native_window(item.geometry().origin);
        let size = item.geometry().size;
        (origin.x, origin.x + size.width, origin.y + size.height / 2.)
    };
    let message = "Error opening: Access is denied.";
    let (left, right, middle) = edges(&heading(&log, "Text"));
    assert!((edges(&text(&log, message)).0 - left).abs() < 0.5);
    let (path_left, ..) = edges(&heading(&log, "File or Directory"));
    let from = slint::LogicalPosition::new(right + 5., middle);
    let window = log.window();
    window.dispatch_event(WindowEvent::PointerMoved { position: from });
    window.dispatch_event(WindowEvent::PointerPressed {
        position: from,
        button: PointerEventButton::Left,
    });
    for step in 1..=4 {
        let position = slint::LogicalPosition::new(from.x + 15. * step as f32, from.y);
        window.dispatch_event(WindowEvent::PointerMoved { position });
    }
    let to = slint::LogicalPosition::new(from.x + 60., from.y);
    window.dispatch_event(WindowEvent::PointerReleased {
        position: to,
        button: PointerEventButton::Left,
    });
    h.settle();
    let (_, widened, _) = edges(&heading(&log, "Text"));
    assert!((widened - right - 60.).abs() <= 1., "{right} -> {widened}");
    let (cell_left, cell_right, _) = edges(&text(&log, message));
    assert!(
        (cell_left - left).abs() < 0.5 && (cell_right - widened).abs() < 0.5,
        "the rows follow the heading"
    );
    let (moved, ..) = edges(&heading(&log, "File or Directory"));
    assert!(
        (moved - path_left - 60.).abs() <= 1.,
        "the next column follows"
    );
    assert!((edges(&text(&log, "/grip")).0 - moved).abs() < 0.5);
}
