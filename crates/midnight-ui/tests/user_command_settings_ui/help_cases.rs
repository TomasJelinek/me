//! Contextual help stays inside Options, including when there are no commands.
use super::*;
use i_slint_core::{
    item_tree::ItemRc,
    items::{ClippedImage, Flickable, ImageItem},
    window::{WindowInner, WindowKind},
};
use slint::platform::WindowEvent;
use std::ops::ControlFlow;

const HELP: &str = "Custom Commands help";
const CLOSE: &str = "Close help";

fn front_popup(h: &Harness, tooltip: bool) -> ItemRc {
    let inner = WindowInner::from_pub(h.ui.window.window());
    let popups = inner.active_popups();
    let popup = popups
        .iter()
        .rev()
        .find(|popup| matches!(popup.window_kind, WindowKind::ToolTip) == tooltip)
        .expect("expected an active popup");
    ItemRc::new_root(popup.component.clone())
}

fn bounds(item: &ItemRc) -> (f32, f32, f32, f32) {
    let area = item.geometry();
    let at = item.map_to_native_window(area.origin);
    (at.x, at.y, at.x + area.width(), at.y + area.height())
}

#[test]
fn empty_options_shows_a_compact_help_button_and_returns_to_the_empty_list() {
    let mut h = Harness::with_count(0);
    h.open();
    for (width, height) in [(1340, 820), (320, 600)] {
        h.ui.resize(width, height);
        let add = bounds(&ui::popup_item(
            &h.ui.window,
            "Add command",
            AccessibleRole::Button,
        ));
        let help = ui::popup_item(&h.ui.window, HELP, AccessibleRole::Button);
        let (left, top, right, bottom) = bounds(&help);
        let heading = bounds(&ui::popup_item(
            &h.ui.window,
            "Custom Commands heading",
            AccessibleRole::Text,
        ));
        let gap = left - heading.2;
        assert!(
            (0.0..=8.0).contains(&gap) && top < heading.3 && bottom > heading.1,
            "Help belongs immediately after the heading at {width} px"
        );
        assert!(add.0 >= right && (width < 400 || add.0 - right > 100.0));
        assert!(
            left >= 0.0
                && right <= width as f32 + 1.0
                && (right - left - (bottom - top)).abs() <= 1.0
        );
        assert!(
            ui::visible_text_values(help.clone())
                .iter()
                .all(|text| text.trim().is_empty())
        );
        assert!(
            help.visit_descendants(|item| {
                if item.is_visible()
                    && item.geometry().width() > 1.0
                    && (item.downcast::<ImageItem>().is_some()
                        || item.downcast::<ClippedImage>().is_some())
                {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            })
            .is_some(),
            "the help icon is painted at {width} px"
        );
    }

    let help = bounds(&ui::popup_item(&h.ui.window, HELP, AccessibleRole::Button));
    h.ui.window
        .window()
        .dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new((help.0 + help.2) / 2.0, (help.1 + help.3) / 2.0),
        });
    h.ui.draw();
    h.advance(650);
    let texts = ui::visible_text_values(front_popup(&h, true));
    let tooltip = texts
        .iter()
        .map(|text| text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        tooltip.trim_start().starts_with(HELP) && tooltip.contains("F1"),
        "shown tooltip: {tooltip}"
    );
    ui::click_popup(&h.ui.window, HELP, AccessibleRole::Button);
    h.ui.draw();
    let content = ui::visible_text_values(front_popup(&h, false));
    assert!(
        content.iter().any(|text| text == HELP),
        "the dialog paints its own title"
    );
    let close = bounds(&ui::popup_item(&h.ui.window, CLOSE, AccessibleRole::Button));
    assert!(
        close.0 >= 0.0 && close.1 >= 0.0 && close.2 <= 321.0 && close.3 <= 601.0,
        "Close remains visible on a narrow window"
    );
    bitmap::snapshot(
        &h.ui.pixels,
        h.ui.width,
        h.ui.height,
        "custom-commands-help-narrow",
    );
    ui::click_popup(&h.ui.window, CLOSE, AccessibleRole::Button);
    h.ui.draw();
    assert!(ui::try_popup_item(&h.ui.window, CLOSE, AccessibleRole::Button).is_none());
    assert!(ui::popup_item(&h.ui.window, "Add command", AccessibleRole::Button).is_visible());
    assert!(h.rows().is_empty());
    assert_eq!(h.save_count(), 0);
}

#[test]
fn keyboard_help_scrolls_the_working_folder_example_and_preserves_a_dirty_command() {
    let mut h = Harness::new();
    h.open();
    h.text("Command name", "Unsaved build command");
    h.action("Run settings");
    h.ui.draw();
    popup_scroll::click(&mut h.ui, "Working folder", AccessibleRole::Combobox);
    popup_scroll::click(&mut h.ui, "Custom folder…", AccessibleRole::Button);
    popup_scroll::click(&mut h.ui, "Folder path", AccessibleRole::TextInput);
    ui::chord(&h.ui.window, &[Key::Control], "a");
    ui::key(&h.ui.window, "${active.path}/build/work");
    h.settle();
    h.ui.resize(320, 400);
    let window = h.ui.window.clone_strong();
    let view = window.global::<UserCommandSettingsView>();
    let token = view.get_token();
    let staged_name = h.rows()[0].name.clone();
    let inner = WindowInner::from_pub(window.window());
    for (visit, close) in [Some(Key::Escape), Some(Key::F1), None]
        .into_iter()
        .enumerate()
    {
        popup_scroll::click(&mut h.ui, "Folder path", AccessibleRole::TextInput);
        let editing = inner
            .focus_item
            .borrow()
            .upgrade()
            .expect("folder path has focus");
        ui::key(&window, Key::F1);
        h.ui.draw();
        assert!(ui::popup_item(&window, CLOSE, AccessibleRole::Button).is_visible());
        assert_eq!(
            inner.focus_item.borrow().upgrade(),
            Some(ui::popup_item(&window, HELP, AccessibleRole::Region)),
            "a screen reader can identify the open guide at the keyboard focus"
        );
        if visit == 0 {
            let help = front_popup(&h, false);
            let body = help
                .visit_descendants(|item| {
                    if item.downcast::<Flickable>().is_some_and(|f| {
                        f.as_pin_ref().content_height().get() > item.geometry().height() + 1.0
                    }) {
                        ControlFlow::Break(item.clone())
                    } else {
                        ControlFlow::Continue(())
                    }
                })
                .expect("long help has its own scrolling body");
            let scroll = body.downcast::<Flickable>().unwrap();
            let y = || scroll.as_pin_ref().content_y().get();
            let start = y();
            ui::key(&window, Key::PageDown);
            h.ui.draw();
            assert!(y() < start - 1.0, "Page Down scrolls the open guide");
            ui::key(&window, Key::PageUp);
            h.ui.draw();
            assert!(
                (y() - start).abs() <= 1.0,
                "Page Up returns to the preceding text"
            );
            ui::key(&window, Key::End);
            h.ui.draw();
            let bottom = body.geometry().height() - scroll.as_pin_ref().content_height().get();
            assert!((y() - bottom).abs() <= 1.0, "End reaches the final section");
            ui::key(&window, Key::Home);
            h.ui.draw();
            assert!((y() - start).abs() <= 1.0, "Home returns to the example");
            assert!(
                ui::visible_text_values(help)
                    .iter()
                    .any(|text| text.contains("${active.path}/build")),
                "help includes a literal custom working folder that users can type"
            );
        }
        match close {
            Some(key) => ui::key(&window, key),
            None => ui::click_popup(&window, CLOSE, AccessibleRole::Button),
        }
        h.ui.draw();
        assert!(ui::try_popup_item(&window, CLOSE, AccessibleRole::Button).is_none());
        assert_eq!(inner.focus_item.borrow().upgrade().as_ref(), Some(&editing));
        assert!(ui::popup_item(&window, "Folder path", AccessibleRole::TextInput).is_visible());
        assert_eq!(view.get_token(), token);
        assert_eq!(view.get_draft().name, "Unsaved build command");
        assert_eq!(
            view.get_draft().working_directory,
            "${active.path}/build/work"
        );
        assert!(
            view.get_dirty(),
            "help leaves the edit available to Apply or Discard"
        );
        assert_eq!(h.rows()[0].name, staged_name);
    }
    assert!(h.commands.borrow().iter().all(|command| !matches!(
        command,
        Command::SavePreferences { .. }
            | Command::ExecuteUserCommand(_)
            | Command::PreviewUserCommand(_)
    )));
}
