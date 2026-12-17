//! The text size, line-ending and syntax colour choices: painted by the worker, saved
//! through the preference listener, and given to windows opened later.
use midnight_compare_ui::{ComparatorWindow, ComparatorWindows};
use midnight_core::{
    FileCompareLaunch, FileCompareSource, ViewerAppearance, ViewerPreferenceChange,
};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[path = "support/resident.rs"]
mod resident;
#[path = "support/mod.rs"]
mod support;
use support::{TestPlatform, wait_for};

fn rows(window: &ComparatorWindow) -> usize {
    window.get_accessible_text().lines().count()
}

#[test]
fn size_line_endings_and_syntax_colours_are_saved_and_open_later_windows() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(TestPlatform(native))).unwrap();
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .join("_build/qa")
        .join(format!("compare-text-choices-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let paths = [directory.join("left.txt"), directory.join("right.txt")];
    let text: String = (0..200).map(|line| format!("line {line}\r\n")).collect();
    std::fs::write(&paths[0], &text).unwrap();
    std::fs::write(&paths[1], text.replace("line 3\r\n", "line three\r\n")).unwrap();
    let runtime = resident::TestRuntime::new(tokio::runtime::Runtime::new().unwrap());
    let manager = ComparatorWindows::new(midnight_compare_engine::Service::new(
        runtime.handle().clone(),
        runtime.spawner(),
    ));
    let saved = Rc::new(RefCell::new(Vec::new()));
    let changes = saved.clone();
    manager.set_preference_listener(Rc::new(move |change| changes.borrow_mut().push(change)));
    let snapshot = midnight_core::FileComparatorSnapshot::default();
    let open = || {
        manager
            .open(
                FileCompareLaunch {
                    sources: paths
                        .iter()
                        .cloned()
                        .map(FileCompareSource::Focused)
                        .collect(),
                    disabled_plugins: Arc::from([]),
                    comparators: snapshot.preferences.clone(),
                    comparator_policy: snapshot.id,
                },
                ViewerAppearance {
                    family: "monospace".into(),
                    font_size: 14.0,
                    foreground: [240, 240, 240, 255],
                    background: [20, 20, 20, 255],
                    selection: [60, 80, 120, 255],
                    selection_text: [0; 4],
                    accent: [100, 150, 220, 255],
                },
                slint::LogicalSize::new(900.0, 700.0),
                Rc::new(|_, _| None),
            )
            .unwrap()
            .upgrade()
            .unwrap()
    };
    let first = open();
    wait_for(&first, "show the compared text", || rows(&first) > 10);
    assert_eq!(first.get_text_font_size(), 14);
    assert!(!first.get_line_endings());
    assert!(first.get_highlighting(), "syntax colours are on by default");
    // Hidden by default: the endings are the same on both sides.
    assert!(!first.get_accessible_text().contains('␍'));
    let small = rows(&first);

    first.invoke_change_font_size(30);
    first.invoke_show_line_endings(true);
    wait_for(&first, "paint the larger text with line endings", || {
        first.get_accessible_text().contains("␍␊") && rows(&first) < small
    });
    assert_eq!(first.get_text_font_size(), 30);
    assert!(first.get_line_endings());
    first.invoke_highlight_syntax(false);
    assert!(!first.get_highlighting());
    // Sizes outside the field's range are refused and not saved.
    first.invoke_change_font_size(7);
    first.invoke_change_font_size(49);
    assert_eq!(first.get_text_font_size(), 30);
    assert_eq!(
        *saved.borrow(),
        [
            ViewerPreferenceChange::ComparisonFontSize(30),
            ViewerPreferenceChange::ComparisonLineEndings(true),
            ViewerPreferenceChange::ComparisonHighlighting(false),
        ]
    );

    // A window opened later starts with the last choices, without saving them again.
    let second = open();
    assert_eq!(second.get_text_font_size(), 30);
    assert!(second.get_line_endings());
    assert!(!second.get_highlighting());
    wait_for(&second, "open with the chosen line endings", || {
        second.get_accessible_text().contains("␍␊")
    });
    assert_eq!(saved.borrow().len(), 3);

    // Loaded settings apply to the open windows and are not saved.
    manager.restore_text(Some(16), false, true);
    for window in [&first, &second] {
        assert_eq!(window.get_text_font_size(), 16);
        assert!(!window.get_line_endings());
        assert!(window.get_highlighting());
        wait_for(window, "paint the restored choices", || {
            !window.get_accessible_text().contains('␍') && rows(window) > small / 2
        });
    }
    assert_eq!(saved.borrow().len(), 3);
    manager.close_all();
    drop(runtime);
    std::fs::remove_dir_all(&directory).unwrap();
}
