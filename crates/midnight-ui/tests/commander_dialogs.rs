//! Compare/filter dialogs retain drafts on validation and keep actions in the viewport.
#[path = "support/render.rs"]
mod render;
use crate::support::ui;

use i_slint_core::{accessibility::AccessibleStringProperty, items::AccessibleRole};
use midnight_ui::{ComparisonChoices, ComparisonView};
use slint::{ComponentHandle, platform::Key};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

fn settle(test: &mut ui::TestUi) {
    for _ in 0..2 {
        slint::platform::update_timers_and_animations();
        test.draw();
    }
}

fn action_in_viewport(test: &ui::TestUi, label: &str) {
    let item = ui::popup_item(&test.window, label, AccessibleRole::Button);
    let bounds = item.geometry();
    let origin = item.map_to_native_window(bounds.origin);
    assert!(
        origin.x >= 0.0
            && origin.y >= 0.0
            && origin.x + bounds.width() <= test.width as f32
            && origin.y + bounds.height() <= test.height as f32,
        "{label} outside viewport: {origin:?} {bounds:?}"
    );
}

fn footer_actions_aligned(test: &ui::TestUi, action: &str, dismissal: &str) {
    let action = ui::popup_item(&test.window, action, AccessibleRole::Button);
    let dismissal = ui::popup_item(&test.window, dismissal, AccessibleRole::Button);
    let action_bounds = action.geometry();
    let dismiss_bounds = dismissal.geometry();
    let action_top = action.map_to_native_window(action_bounds.origin).y;
    let dismiss_top = dismissal.map_to_native_window(dismiss_bounds.origin).y;
    assert!(
        (action_top - dismiss_top).abs() < 1.0,
        "footer actions must share a top edge: {action_top} vs {dismiss_top}"
    );
    assert!((action_bounds.height() - dismiss_bounds.height()).abs() < 1.0);
}

// Tab through the real native focus chain. At the minimum size some body
// controls can be clipped; only send Space when its checkbox is in view.
// Returns `None` when Tab never focuses the checkbox, else whether Space toggled it.
fn toggle_reachable_checkbox_by_keyboard(test: &mut ui::TestUi, label: &str) -> Option<bool> {
    let mut reached = false;
    use i_slint_core::{item_tree::ParentItemTraversalMode, items::Flickable, window::WindowInner};
    for _ in 0..24 {
        ui::key(&test.window, Key::Tab);
        settle(test);
        let checkbox = ui::popup_item(&test.window, label, AccessibleRole::Checkbox);
        let inner = WindowInner::from_pub(test.window.window());
        let mut focused = inner.focus_item.borrow().upgrade();
        let mut matches = false;
        while let Some(item) = focused {
            if item == checkbox {
                matches = true;
                break;
            }
            focused = item.parent_item(ParentItemTraversalMode::StopAtPopups);
        }
        if !matches {
            continue;
        }
        reached = true;
        let bounds = checkbox.geometry();
        let origin = checkbox.map_to_native_window(bounds.origin);
        let mut visible = checkbox.is_visible()
            && origin.x >= 0.0
            && origin.y >= 0.0
            && origin.x + bounds.width() <= test.width as f32 + 0.5
            && origin.y + bounds.height() <= test.height as f32 + 0.5;
        let mut parent = checkbox.parent_item(ParentItemTraversalMode::StopAtPopups);
        while let Some(item) = parent {
            if item.downcast::<Flickable>().is_some() {
                let clip = item.map_to_native_window(item.geometry().origin);
                visible &= origin.x >= clip.x
                    && origin.y >= clip.y
                    && origin.x + bounds.width() <= clip.x + item.geometry().width() + 0.5
                    && origin.y + bounds.height() <= clip.y + item.geometry().height() + 0.5;
            }
            parent = item.parent_item(ParentItemTraversalMode::StopAtPopups);
        }
        if visible {
            ui::key(&test.window, Key::Space);
            settle(test);
            return Some(true);
        }
    }
    reached.then_some(false)
}

#[test]
fn comparison_opened_at_minimum_size_keeps_keyboard_draft_and_escape() {
    let mut test = ui::TestUi::new();
    test.resize(320, 200);
    let submissions = Rc::new(RefCell::new(Vec::new()));
    let captured = submissions.clone();
    test.window.on_submit_comparison(move |choices| {
        captured.borrow_mut().push((
            choices.by_size,
            choices.by_modified,
            choices.case_sensitive,
            choices.tolerance_seconds,
            choices.unmatched_directories,
        ));
    });
    let weak = test.window.as_weak();
    test.window.on_cancel_comparison(move || {
        let window = weak.upgrade().unwrap();
        let mut model = window.get_comparison_view();
        model.open = false;
        window.set_comparison_view(model);
    });
    test.window.set_comparison_view(ComparisonView {
        open: true,
        left_path: "C:\\文档\\left".into(),
        right_path: "C:\\文档\\right".into(),
        choices: ComparisonChoices {
            by_size: false,
            by_modified: true,
            case_sensitive: true,
            tolerance_seconds: "17".into(),
            unmatched_directories: true,
            ..Default::default()
        },
        ..Default::default()
    });
    settle(&mut test);
    let toggled = toggle_reachable_checkbox_by_keyboard(&mut test, "Compare file size")
        .expect("Tab must reach the Compare file size checkbox at 320x200");
    assert!(
        submissions.borrow().is_empty(),
        "Tab and Space never submit a comparison"
    );
    assert_eq!(
        ui::popup_item(
            &test.window,
            "Time tolerance in seconds",
            AccessibleRole::TextInput
        )
        .accessible_string_property(AccessibleStringProperty::Value)
        .unwrap(),
        "17"
    );
    assert_eq!(
        ui::popup_item(&test.window, "Compare file size", AccessibleRole::Checkbox)
            .accessible_string_property(AccessibleStringProperty::Checked)
            .unwrap()
            .as_str(),
        if toggled { "true" } else { "false" }
    );
    // No pointer event repairs focus before this Escape.
    ui::key(&test.window, Key::Escape);
    settle(&mut test);
    assert!(!test.window.get_comparison_view().open);
}

#[test]
fn comparison_dialog_keeps_draft_and_actions_visible_at_large_fonts() {
    let mut test = ui::TestUi::new();
    test.resize(1040, 820);
    let submissions = Rc::new(RefCell::new(Vec::new()));
    let captured = submissions.clone();
    test.window.on_submit_comparison(move |choices| {
        captured.borrow_mut().push((
            choices.by_size,
            choices.by_modified,
            choices.case_sensitive,
            choices.tolerance_seconds,
            choices.unmatched_directories,
        ));
    });
    let weak = test.window.as_weak();
    test.window.on_cancel_comparison(move || {
        let window = weak.upgrade().unwrap();
        let mut model = window.get_comparison_view();
        model.open = false;
        window.set_comparison_view(model);
    });
    for density in [0, 1] {
        for font in [8, 12, 32] {
            test.window.invoke_apply_fonts("".into(), font, font);
            test.window.invoke_apply_preferences(0, density);
            test.window.set_comparison_view(ComparisonView {
                open: true,
                left_path: "C:\\文档\\left".into(),
                right_path: "C:\\文档\\right".into(),
                choices: ComparisonChoices {
                    by_size: true,
                    by_modified: true,
                    tolerance_seconds: "2".into(),
                    ..Default::default()
                },
                ..Default::default()
            });
            settle(&mut test);
            action_in_viewport(&test, "Compare");
            action_in_viewport(&test, "Close");
            footer_actions_aligned(&test, "Compare", "Close");
            ui::click_popup(
                &test.window,
                "Time tolerance in seconds",
                AccessibleRole::TextInput,
            );
            ui::chord(&test.window, &[Key::Control], "a");
            ui::key(&test.window, "86401");
            let mut model = test.window.get_comparison_view();
            model.error = "Validation feedback preserves the typed draft.".into();
            test.window.set_comparison_view(model);
            settle(&mut test);
            render::snapshot(&test, &format!("comparison-{density}-{font}"));
            let mut model = test.window.get_comparison_view();
            model.busy = true;
            model.running = true;
            model.progress_counts =
                "Folder 1 of 3 · 10 folders and 200 files compared · 4 differences found".into();
            model.current_left = "C:\\文档\\left\\a very long folder name\\deeper".into();
            model.current_left_tail = "\\deeper".into();
            model.current_right = "C:\\文档\\right\\a very long folder name\\deeper".into();
            model.current_right_tail = "\\deeper".into();
            model.fraction = 0.33;
            test.window.set_comparison_view(model);
            settle(&mut test);
            action_in_viewport(&test, "Cancel");
            render::snapshot(&test, &format!("comparison-progress-{density}-{font}"));
            let mut model = test.window.get_comparison_view();
            model.busy = false;
            model.running = false;
            test.window.set_comparison_view(model);
            settle(&mut test);
            ui::click_popup(&test.window, "Compare", AccessibleRole::Button);
            assert_eq!(submissions.borrow().last().unwrap().3, "86401");
            ui::key(&test.window, Key::Escape);
            settle(&mut test);
            assert!(!test.window.get_comparison_view().open);
        }
    }
}

/// Every visible text of the open dialog popup.
fn popup_texts(window: &midnight_ui::MainWindow) -> Vec<String> {
    use i_slint_core::{
        item_tree::ItemRc,
        window::{WindowInner, WindowKind},
    };
    let inner = WindowInner::from_pub(window.window());
    let popups = inner.active_popups();
    let popup = popups
        .iter()
        .rev()
        .find(|popup| !matches!(popup.window_kind, WindowKind::ToolTip))
        .expect("an open dialog popup");
    ui::visible_text_values(ItemRc::new_root(popup.component.clone()))
        .into_iter()
        .map(|text| text.to_string())
        .collect()
}

/// A check box's accessible property in the open dialog popup.
fn checkbox(
    window: &midnight_ui::MainWindow,
    label: &str,
    which: AccessibleStringProperty,
) -> String {
    ui::popup_item(window, label, AccessibleRole::Checkbox)
        .accessible_string_property(which)
        .unwrap()
        .to_string()
}

#[test]
fn contents_and_subfolders_are_submitted_and_subfolders_disable_one_sided_folders() {
    let mut test = ui::TestUi::new();
    test.resize(1040, 820);
    let submissions = Rc::new(RefCell::new(Vec::new()));
    let captured = submissions.clone();
    test.window.on_submit_comparison(move |choices| {
        captured.borrow_mut().push((
            choices.unmatched_directories,
            choices.by_content,
            choices.recursive,
        ));
    });
    test.window.set_comparison_view(ComparisonView {
        open: true,
        choices: ComparisonChoices {
            by_size: true,
            by_modified: true,
            by_content: true,
            unmatched_directories: true,
            tolerance_seconds: "2".into(),
            ..Default::default()
        },
        ..Default::default()
    });
    settle(&mut test);
    assert_eq!(
        checkbox(
            &test.window,
            "Compare contents",
            AccessibleStringProperty::Checked
        ),
        "true"
    );
    assert_eq!(
        checkbox(
            &test.window,
            "Compare subfolders",
            AccessibleStringProperty::Checked
        ),
        "false"
    );
    assert_eq!(
        checkbox(
            &test.window,
            "Select one-sided folders",
            AccessibleStringProperty::Enabled
        ),
        "true"
    );
    assert!(
        popup_texts(&test.window)
            .iter()
            .any(|text| text == "Files with different content are selected."),
        "each criterion says what it selects"
    );
    ui::click_popup(&test.window, "Compare subfolders", AccessibleRole::Checkbox);
    settle(&mut test);
    assert_eq!(
        checkbox(
            &test.window,
            "Select one-sided folders",
            AccessibleStringProperty::Enabled
        ),
        "false",
        "with subfolders, one-sided folders always count"
    );
    ui::click_popup(&test.window, "Compare", AccessibleRole::Button);
    assert_eq!(submissions.borrow().last(), Some(&(true, true, true)));
    // A running comparison shows what it compares now, its counts and its bytes.
    let mut model = test.window.get_comparison_view();
    model.busy = true;
    model.running = true;
    model.current_left = "C:\\left\\src".into();
    model.current_right = "D:\\right\\src".into();
    model.progress_counts =
        "Folder 1 of 4 · 3 folders and 40 files compared · 0 differences found".into();
    model.progress_detail = "Contents: 1 of 4 file pairs read · 2 KiB of 8 KiB".into();
    test.window.set_comparison_view(model);
    settle(&mut test);
    let texts = popup_texts(&test.window);
    for expected in [
        "Comparing",
        "with",
        "Folder 1 of 4",
        "Contents: 1 of 4 file pairs read",
    ] {
        assert!(
            texts.iter().any(|text| text.starts_with(expected)),
            "the dialog shows {expected:?}: {texts:?}"
        );
    }
    assert!(
        !texts
            .iter()
            .any(|text| text == "Files with different content are selected."),
        "the options give way to the progress"
    );
    // Escape and Alt+C cancel a running comparison, as the Cancel button does.
    let cancelled = Rc::new(Cell::new(0));
    let count = cancelled.clone();
    test.window
        .on_cancel_comparison(move || count.set(count.get() + 1));
    ui::key(&test.window, Key::Escape);
    settle(&mut test);
    ui::chord(&test.window, &[Key::Alt], "c");
    settle(&mut test);
    ui::click_popup(&test.window, "Cancel", AccessibleRole::Button);
    settle(&mut test);
    assert_eq!(cancelled.get(), 3);
}

/// The options and the progress of Compare directories in every theme: the controls
/// keep their colours and the progress view names the pair being compared.
#[test]
fn comparison_dialog_and_progress_in_every_theme() {
    use midnight_core::PreferenceTheme;
    let mut test = ui::TestUi::new();
    test.resize(1040, 820);
    for theme in PreferenceTheme::ALL {
        test.window.set_theme_index(theme.index());
        test.window.set_comparison_view(ComparisonView {
            open: true,
            left_path: "C:\\Projects\\physics".into(),
            right_path: "D:\\Backup\\physics".into(),
            choices: ComparisonChoices {
                by_size: true,
                by_modified: true,
                recursive: true,
                tolerance_seconds: "2".into(),
                ignore_folders: true,
                ignore_folders_masks: ".git".into(),
                ..Default::default()
            },
            ..Default::default()
        });
        settle(&mut test);
        action_in_viewport(&test, "Compare");
        render::snapshot(&test, &format!("comparison-theme-{theme:?}"));
        let mut model = test.window.get_comparison_view();
        model.busy = true;
        model.running = true;
        model.current_left = "C:\\Projects\\physics\\source\\solver\\contacts".into();
        model.current_left_tail = "\\contacts".into();
        model.current_right = "D:\\Backup\\physics\\source\\solver\\contacts".into();
        model.current_right_tail = "\\contacts".into();
        model.progress_counts =
            "Folder 7 of 16 · 2 210 folders and 19 874 files compared · 12 differences found"
                .into();
        model.progress_detail =
            "Contents: 1 532 of 4 410 file pairs read · 180 MiB of 2.1 GiB".into();
        model.fraction = 0.43;
        test.window.set_comparison_view(model);
        settle(&mut test);
        action_in_viewport(&test, "Cancel");
        render::snapshot(&test, &format!("comparison-progress-theme-{theme:?}"));
        let mut model = test.window.get_comparison_view();
        model.open = false;
        model.busy = false;
        model.running = false;
        test.window.set_comparison_view(model);
        settle(&mut test);
    }
}

#[test]
fn narrow_comparison_reserves_editable_space_for_masks_and_tolerance() {
    let mut test = ui::TestUi::new();
    test.window.set_comparison_view(ComparisonView {
        open: true,
        choices: ComparisonChoices {
            by_modified: true,
            tolerance_seconds: "86400".into(),
            ignore_files: true,
            ignore_folders: true,
            ..Default::default()
        },
        ..Default::default()
    });
    for (width, height, density, font) in [(780, 720, 0, 12), (320, 200, 1, 32), (320, 510, 0, 15)]
    {
        test.window.invoke_apply_fonts("".into(), font, font);
        test.window.invoke_apply_preferences(0, density);
        test.resize(width, height);
        settle(&mut test);
        let mut mask_edges = Vec::new();
        for label in [
            "Masks of files to ignore",
            "Masks of folders to ignore",
            "Time tolerance in seconds",
        ] {
            let item = ui::popup_item(&test.window, label, AccessibleRole::TextInput);
            let rect = item.geometry();
            let left = item.map_to_native_window(rect.origin).x;
            let right = left + rect.width();
            assert!(
                left >= 4.0 && right <= width as f32 - 4.0,
                "{label} at {left}..{right}"
            );
            if label.starts_with("Masks") {
                assert!(rect.width() >= 110.0, "{label} at {left}..{right}");
                mask_edges.push((left, right));
            } else {
                assert!(
                    rect.width() >= 4.0 * font as f32,
                    "{label} at {left}..{right}"
                );
            }
        }
        assert_eq!(mask_edges[0], mask_edges[1]);
        action_in_viewport(&test, "Close");
    }
}

/// A visible item of the open dialog with this accessible label and role: its top
/// and bottom edges in the window.
fn edges(window: &midnight_ui::MainWindow, label: &str, role: AccessibleRole) -> (f32, f32) {
    let item = ui::popup_item(window, label, role);
    let bounds = item.geometry();
    let origin = item.map_to_native_window(bounds.origin);
    (origin.y, origin.y + bounds.height())
}

/// The running comparison's dialog is as tall as its progress (the user's report,
/// 2 December 2026: a 640 px dialog with a large empty band above Cancel): the footer
/// follows the last progress line by the layout's gaps only, nothing is cut, at fonts
/// 8, 12 and 32 in both densities and at widths from 320 px, where the counts wrap.
/// Where the window is too small for it, the dialog takes the window's room and
/// Cancel stays in view.
#[test]
fn the_progress_dialog_fits_its_contents_without_an_empty_band() {
    let counts = "Folder 13 of 16 · 2,683 folders and 7,983 files compared · 419 differences found";
    let detail = "Contents: 7,605 of 7,672 file pairs read · 2.2 GiB of 2.2 GiB";
    let mut test = ui::TestUi::new();
    for (width, height) in [(1340, 820), (480, 820), (320, 820), (320, 200)] {
        test.resize(width, height);
        for density in [0, 1] {
            for font in [8, 12, 32] {
                test.window.invoke_apply_fonts("".into(), font, font);
                test.window.invoke_apply_preferences(0, density);
                test.window.set_comparison_view(ComparisonView {
                    open: true,
                    busy: true,
                    running: true,
                    left_path:
                        r"D:\work\project-trunk\engine\runtime\data\scenes\tests\Physics\Visual"
                            .into(),
                    right_path: r"D:\work\project\engine\runtime\data\scenes\tests\Physics\Visual"
                        .into(),
                    progress_counts: counts.into(),
                    progress_detail: detail.into(),
                    fraction: 0.75,
                    ..Default::default()
                });
                settle(&mut test);
                let case = format!("{width}x{height}, density {density}, font {font}");
                let (dialog_top, dialog_bottom) = edges(
                    &test.window,
                    "Comparing directories",
                    AccessibleRole::Groupbox,
                );
                let (cancel_top, cancel_bottom) =
                    edges(&test.window, "Cancel", AccessibleRole::Button);
                let (counts_top, counts_bottom) = edges(&test.window, counts, AccessibleRole::Text);
                let (_, detail_bottom) = edges(&test.window, detail, AccessibleRole::Text);
                assert!(
                    cancel_top >= 0.0 && cancel_bottom <= height as f32 + 0.5,
                    "{case}: Cancel in view"
                );
                let fills_window = dialog_bottom - dialog_top >= height as f32 - 2.0 * 12.0 - 0.5;
                if fills_window {
                    // Too small a window: the content scrolls above Cancel.
                    continue;
                }
                assert!(
                    counts_top > dialog_top && detail_bottom > counts_bottom,
                    "{case}: the counts, then the bytes read"
                );
                // The bytes read, the 8 px after the progress, the gap before the footer.
                let compact = dialog_bottom - dialog_top < 280.0;
                let gap = cancel_top - detail_bottom;
                let expected = if compact { 8.0 + 4.0 } else { 8.0 + 10.0 };
                assert!(
                    (gap - expected).abs() <= 1.0,
                    "{case}: {gap} px between the progress and Cancel, not {expected}"
                );
                let padding = if compact { 8.0 } else { 16.0 };
                assert!(
                    (dialog_bottom - cancel_bottom - padding).abs() <= 1.5,
                    "{case}: Cancel {cancel_bottom} at the bottom of the dialog {dialog_bottom}"
                );
            }
        }
    }
}

/// Compare refused because both panels show the same folder says so at the top of
/// the dialog, under its title, not below the options where it was out of view.
#[test]
fn a_refusal_shows_at_the_top_of_the_dialog() {
    let mut test = ui::TestUi::new();
    for (width, height) in [(1040, 820), (320, 200)] {
        test.resize(width, height);
        let error = "Both panels show the same folder. Open another folder in one of them.";
        test.window.set_comparison_view(ComparisonView {
            open: true,
            error: error.into(),
            choices: ComparisonChoices {
                by_size: true,
                by_modified: true,
                tolerance_seconds: "2".into(),
                ..Default::default()
            },
            ..Default::default()
        });
        settle(&mut test);
        assert!(
            popup_texts(&test.window).iter().any(|text| text == error),
            "{width}x{height}: the refusal is shown"
        );
        let (option_top, _) = edges(&test.window, "Compare file size", AccessibleRole::Checkbox);
        let notice = ui::popup_item(&test.window, error, AccessibleRole::Text);
        let bounds = notice.geometry();
        let top = notice.map_to_native_window(bounds.origin).y;
        assert!(
            top < option_top && top >= 0.0 && top + bounds.height() <= height as f32,
            "{width}x{height}: the refusal ({top}) above the first option ({option_top}), in view"
        );
    }
}
