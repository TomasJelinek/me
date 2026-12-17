//! Insert and the status line's mark button toggle the viewed file's mark in the panel
//! or Find window the viewer came from (`source_mark.rs`).
use super::image_presentation_tests::{self, present as present_outputs};
use super::*;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

/// A source listing `listed`, with its marks.
fn source(listed: &[&str]) -> (SourceMark, Rc<RefCell<HashSet<PathBuf>>>) {
    let listed: HashSet<PathBuf> = listed.iter().map(PathBuf::from).collect();
    let marks = Rc::new(RefCell::new(HashSet::new()));
    let state = marks.clone();
    let mark = Rc::new(move |path: &std::path::Path, toggle: bool| {
        if !listed.contains(path) {
            return None;
        }
        let mut marks = state.borrow_mut();
        if toggle && !marks.remove(path) {
            marks.insert(path.to_path_buf());
        }
        Some(marks.contains(path))
    });
    let label = "left panel".into();
    let shown = marks.clone();
    let selected = Rc::new(move || Some(Arc::new(shown.borrow().clone())));
    (
        SourceMark {
            label,
            mark,
            selected,
        },
        marks,
    )
}

fn viewing(open: &OpenWindow, service: &Service, path: &str) {
    present_outputs(
        open,
        service,
        &|_| {},
        vec![ViewerOutput::Viewing {
            path: path.into(),
            others: true,
        }],
    );
}

#[test]
fn insert_and_the_button_toggle_the_viewed_file_and_the_status_line_shows_its_mark() {
    let (_runtime, _manager, open, service) = image_presentation_tests::open();
    let (mark, marks) = source(&["a.jpg", "b.jpg"]);
    source_mark::install(&open, Some(mark));
    assert_eq!(open.window.get_source_mark(), 0, "no file shown yet");
    viewing(&open, &service, "a.jpg");
    assert_eq!(open.window.get_source_mark(), 1);
    assert_eq!(
        open.window.get_source_mark_tip(),
        "Insert selects this file in the left panel."
    );
    assert!(dispatch_key(&open, "viewer.select-file"));
    assert_eq!(open.window.get_source_mark(), 2);
    assert_eq!(
        open.window.get_source_mark_tip(),
        "Selected in the left panel. Insert unselects it."
    );
    assert!(marks.borrow().contains(std::path::Path::new("a.jpg")));
    // Space moved on: Insert marks the file shown now.
    viewing(&open, &service, "b.jpg");
    assert_eq!(open.window.get_source_mark(), 1);
    open.window.invoke_toggle_source_mark();
    assert_eq!(open.window.get_source_mark(), 2);
    assert_eq!(marks.borrow().len(), 2);
    // The panel changed while the window was in the background: activation asks again.
    marks.borrow_mut().clear();
    source_mark::refresh(&open);
    assert_eq!(open.window.get_source_mark(), 1);
    // A followed link's target that the panel does not list has no mark.
    viewing(&open, &service, "linked.md");
    assert_eq!(open.window.get_source_mark(), 0);
    assert_eq!(open.window.get_source_mark_tip(), "");
    assert!(!dispatch_key(&open, "viewer.select-file"));
    assert!(marks.borrow().is_empty());
    close(&open);
}

#[test]
fn without_a_source_insert_does_nothing_and_no_mark_shows() {
    let (_runtime, _manager, open, service) = image_presentation_tests::open();
    viewing(&open, &service, "a.jpg");
    assert_eq!(open.window.get_source_mark(), 0);
    assert!(!dispatch_key(&open, "viewer.select-file"));
    close(&open);
}

#[test]
fn insert_marks_the_video_with_content_or_controls_focused() {
    use midnight_core::{MediaSessionId, ShortcutContext, ShortcutMap};
    use slint::platform::{Key, WindowEvent};

    let (_runtime, _manager, open, service) = image_presentation_tests::open();
    let (mark, marks) = source(&["movie.webm"]);
    source_mark::install(&open, Some(mark));
    viewing(&open, &service, "movie.webm");
    assert!(open.media_controls.begin(MediaSessionId(7)));
    let bindings = ShortcutMap::new(&[]).unwrap();
    *open.key_resolver.borrow_mut() = Rc::new(move |chord, outside_content| {
        let context = if outside_content {
            ShortcutContext::ViewerSearch
        } else {
            ShortcutContext::Viewer
        };
        bindings
            .resolve(chord, context)
            .map(|action| action.id.clone())
    });
    let press = |key: Key| {
        open.window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
        open.window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    };

    open.window.invoke_focus_content();
    assert!(open.window.get_content_focused());
    press(Key::Insert);
    assert_eq!(open.window.get_source_mark(), 2);

    press(Key::Tab);
    assert!(!open.window.get_content_focused());
    press(Key::Insert);
    assert_eq!(open.window.get_source_mark(), 1);
    assert!(marks.borrow().is_empty());

    // A lone video skips the disabled file navigation buttons. The Select button is
    // the next tab stop after the content and supports the keyboard and screen readers.
    open.window.set_other_files(false);
    open.window.invoke_focus_content();
    press(Key::Tab);
    press(Key::Return);
    assert_eq!(open.window.get_source_mark(), 2);

    use i_slint_core::{
        accessibility::{AccessibilityAction, AccessibleStringProperty},
        item_tree::ItemRc,
        items::AccessibleRole,
        window::WindowInner,
    };
    use std::ops::ControlFlow;
    let root = ItemRc::new_root(WindowInner::from_pub(open.window.window()).component());
    let button = root
        .visit_descendants(|item| {
            if item
                .accessible_string_property(AccessibleStringProperty::Label)
                .as_deref()
                == Some("Selected in the panel")
            {
                ControlFlow::Break(item.clone())
            } else {
                ControlFlow::Continue(())
            }
        })
        .expect("selection button");
    assert_eq!(button.accessible_role(), AccessibleRole::Button);
    assert_eq!(
        button
            .accessible_string_property(AccessibleStringProperty::Checked)
            .as_deref(),
        Some("true")
    );
    let size = button.geometry().size;
    button.accessible_action(&AccessibilityAction::Default);
    assert_eq!(open.window.get_source_mark(), 1);
    assert_eq!(
        button.geometry().size,
        size,
        "both captions reserve the same space"
    );
    close(&open);
}

/// Ctrl+Space and Ctrl+Backspace hand the worker the source's selected paths, taken at the
/// key, and open a new file as Space does; without a source the keys do nothing.
#[test]
fn ctrl_space_and_ctrl_backspace_cycle_selected_files_in_images_and_video() {
    let (_runtime, _manager, open, service) = image_presentation_tests::open();
    open.timer.stop();
    let inputs = Rc::new(RefCell::new(Vec::new()));
    let capture = inputs.clone();
    *open.input.borrow_mut() = Rc::new(move |input| {
        capture.borrow_mut().push(input);
        true
    });
    assert!(!dispatch_key(&open, "viewer.next-selected"), "no source");
    let (mark, marks) = source(&["a.jpg", "b.jpg", "clip.webm"]);
    source_mark::install(&open, Some(mark));
    viewing(&open, &service, "a.jpg");
    marks.borrow_mut().insert(PathBuf::from("b.jpg"));
    assert!(dispatch_key(&open, "viewer.next-selected"));
    assert!(dispatch_key(&open, "viewer.previous-selected"));

    viewing(&open, &service, "clip.webm");
    assert!(open.media_controls.begin(midnight_core::MediaSessionId(7)));
    assert!(dispatch_key(&open, "viewer.next-selected"));
    assert!(dispatch_key(&open, "viewer.previous-selected"));

    let sent: Vec<_> = inputs
        .borrow()
        .iter()
        .filter_map(|input| match input {
            ViewerInput::SelectedFile {
                backwards,
                selected,
            } => Some((*backwards, selected.iter().cloned().collect::<Vec<_>>())),
            _ => None,
        })
        .collect();
    let b = vec![PathBuf::from("b.jpg")];
    assert_eq!(
        sent,
        [
            (false, b.clone()),
            (true, b.clone()),
            (false, b.clone()),
            (true, b),
        ]
    );
    close(&open);
}

/// Images and text show the same Select button as video: a checkable button as tall as
/// the footer's file buttons, also in a compact window where it heads the status row.
#[test]
fn images_and_text_show_the_select_button_as_tall_as_the_file_buttons() {
    use i_slint_core::{
        accessibility::AccessibleStringProperty, item_tree::ItemRc, items::AccessibleRole,
        window::WindowInner,
    };
    use std::ops::ControlFlow;

    let (_runtime, _manager, open, service) = image_presentation_tests::open();
    open.timer.stop();
    let (mark, _marks) = source(&["a.jpg", "notes.txt"]);
    source_mark::install(&open, Some(mark));
    let find = |label: &str| {
        let root = ItemRc::new_root(WindowInner::from_pub(open.window.window()).component());
        root.visit_descendants(|item| {
            if item
                .accessible_string_property(AccessibleStringProperty::Label)
                .as_deref()
                == Some(label)
                && item.is_visible()
            {
                ControlFlow::Break(item.clone())
            } else {
                ControlFlow::Continue(())
            }
        })
    };
    let check = |what: &str| {
        image_presentation_tests::bitmap();
        let button = find("Selected in the panel").expect("Select button");
        assert_eq!(button.accessible_role(), AccessibleRole::Button, "{what}");
        let file = find("Next file").expect("file button");
        assert_eq!(
            button.geometry().size.height,
            file.geometry().size.height,
            "{what}: Select is as tall as the file buttons"
        );
    };
    viewing(&open, &service, "a.jpg");
    check("image");
    open.window.set_compact(true);
    check("compact image");
    open.window.set_compact(false);
    present_outputs(
        &open,
        &service,
        &|_| {},
        vec![text_presentation_tests::frame(open.frame.get() + 1, 0, 0.2)],
    );
    viewing(&open, &service, "notes.txt");
    assert_eq!(open.window.get_source_mark(), 1);
    check("text");
    close(&open);
}
