//! Find actions use normal control heights without clipping labels or artwork.
use crate::support::modeless;

use i_slint_core::{
    accessibility::AccessibilityAction,
    item_tree::ItemRc,
    items::{AccessibleRole, ComplexText, ImageItem, Orientation, SimpleText},
};
use midnight_core::PreferenceTheme;
use midnight_ui::{FindRootRow, FindWindow};
use slint::{
    ComponentHandle, VecModel,
    platform::{WindowAdapter, WindowEvent, software_renderer::MinimalSoftwareWindow},
};
use std::{cell::RefCell, rc::Rc};

fn draw(native: &MinimalSoftwareWindow) {
    let (width, height) = (1250, 1000);
    native.set_size(slint::PhysicalSize::new(width, height));
    native.window().dispatch_event(WindowEvent::Resized {
        size: slint::LogicalSize::new(width as f32, height as f32),
    });
    slint::platform::update_timers_and_animations();
    let mut pixels = vec![slint::Rgb8Pixel::default(); (width * height) as usize];
    native.window().request_redraw();
    native.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
}

fn descendant(item: ItemRc, matches: &dyn Fn(&ItemRc) -> bool) -> Option<ItemRc> {
    if matches(&item) {
        return Some(item);
    }
    let mut child = item.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        if let Some(found) = descendant(item, matches) {
            return Some(found);
        }
    }
    None
}

fn assert_inside(button: &ItemRc, content: &ItemRc, label: &str) {
    let bounds = button.geometry();
    let at = button.map_to_native_window(bounds.origin);
    let content_bounds = content.geometry();
    let content_at = content.map_to_native_window(content_bounds.origin);
    assert!(
        content_at.x >= at.x - 0.5
            && content_at.y >= at.y - 0.5
            && content_at.x + content_bounds.width() <= at.x + bounds.width() + 0.5
            && content_at.y + content_bounds.height() <= at.y + bounds.height() + 0.5,
        "{label} content must fit its clickable bounds: {at:?} {bounds:?}, \
         content={content_at:?} {content_bounds:?}"
    );
}

fn painted_caption(item: &ItemRc, label: &str) -> Option<ItemRc> {
    descendant(item.clone(), &|item| {
        item.is_visible()
            && (item
                .downcast::<SimpleText>()
                .is_some_and(|text| text.as_pin_ref().text() == label)
                || item
                    .downcast::<ComplexText>()
                    .is_some_and(|text| text.as_pin_ref().text() == label))
    })
}

fn assert_action(
    native: &Rc<MinimalSoftwareWindow>,
    label: &str,
    normal_height: f32,
    icon_size: f32,
    exact_height: bool,
    case: &str,
) {
    let button = modeless::accessible_item(native, AccessibleRole::Button, label)
        .unwrap_or_else(|| panic!("missing {label}: {case}"));
    assert!(button.is_visible(), "{label}: {case}");
    let height = button.geometry().height();
    assert!(
        height + 0.5 >= normal_height,
        "{label}: {case}, height={height}"
    );
    if exact_height {
        assert!(
            (height - normal_height).abs() <= 1.0,
            "{label} must use the normal control height: {case}, \
             height={height}, expected={normal_height}"
        );
    }
    let caption = painted_caption(&button, label);
    if label == "Help" {
        assert!(caption.is_none(), "Help is an icon button");
    } else {
        let caption =
            caption.unwrap_or_else(|| panic!("missing painted caption for {label}: {case}"));
        let adapter: Rc<dyn WindowAdapter> = native.clone();
        for orientation in [Orientation::Horizontal, Orientation::Vertical] {
            let required = caption.borrow().as_ref().layout_info(
                orientation,
                caption.geometry().width(),
                &adapter,
                &caption,
            );
            let available = match orientation {
                Orientation::Horizontal => caption.geometry().width(),
                Orientation::Vertical => caption.geometry().height(),
            };
            assert!(
                available + 0.5 >= required.preferred,
                "{label} caption must not be clipped: {case}, \
             available={available}, required={}",
                required.preferred
            );
        }
        assert_inside(&button, &caption, label);
    }
    let icon = descendant(button.clone(), &|item| {
        item.is_visible() && item.downcast::<ImageItem>().is_some()
    });
    let icon = icon.unwrap_or_else(|| panic!("missing {label} icon: {case}"));
    assert!((icon.geometry().width() - icon_size).abs() <= 0.5);
    assert!((icon.geometry().height() - icon_size).abs() <= 0.5);
    assert_inside(&button, &icon, label);
}

fn draw_at(native: &MinimalSoftwareWindow, width: u32, height: u32) {
    native.set_size(slint::PhysicalSize::new(width, height));
    native.window().dispatch_event(WindowEvent::Resized {
        size: slint::LogicalSize::new(width as f32, height as f32),
    });
    slint::platform::update_timers_and_animations();
    let mut pixels = vec![slint::Rgb8Pixel::default(); (width * height) as usize];
    native.window().request_redraw();
    native.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
}

#[test]
fn query_footer_never_cuts_an_action_and_keeps_copy_details_captioned_where_it_fits() {
    use i_slint_core::item_tree::ParentItemTraversalMode;
    use i_slint_core::items::Flickable;
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(modeless::Windows(windows.clone()))).unwrap();
    let window = FindWindow::new().unwrap();
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    let adapter: Rc<dyn WindowAdapter> = native.clone();
    // The UI review's Find window at 960x600 is 672x450; at 1340x820 it is 938x615. Copy
    // details is a button at each: with its caption where it fits, else its glyph alone.
    // At 672x450 in the desktop density whether its caption fits depends on the platform's
    // font (it does with Windows' and not with Linux's), so only the button is checked.
    for (density, width, height, copy_details) in [
        (1, 672, 450, Some(false)),
        (0, 672, 450, None),
        (1, 938, 615, Some(true)),
    ] {
        let case = format!("density={density}, {width}x{height}");
        window.invoke_apply_preferences(0, density, "".into(), 12, 15);
        draw_at(&native, width, height);
        let copy = modeless::accessible_item(&native, AccessibleRole::Button, "Copy details")
            .unwrap_or_else(|| panic!("{case}: Copy details is a button"));
        let has_caption = |button: &ItemRc| {
            descendant(button.clone(), &|item| {
                item.is_visible()
                    && (item.downcast::<SimpleText>().is_some()
                        || item.downcast::<ComplexText>().is_some())
            })
            .is_some()
        };
        if let Some(captioned) = copy_details {
            assert_eq!(
                has_caption(&copy),
                captioned,
                "{case}: Copy details' caption"
            );
        }
        for label in [
            "Find",
            "Go to file",
            "View",
            "Edit",
            "Open",
            "Copy details",
            "Close",
        ] {
            let Some(button) = modeless::accessible_item(&native, AccessibleRole::Button, label)
            else {
                continue;
            };
            let bounds = button.geometry();
            let at = button.map_to_native_window(bounds.origin);
            // Inside the footer's scroller (when it has one) and inside the window.
            let mut ancestor = button.parent_item(ParentItemTraversalMode::StopAtPopups);
            while let Some(item) = ancestor {
                if item.downcast::<Flickable>().is_some() {
                    let area = item.geometry();
                    let clip = item.map_to_native_window(area.origin);
                    if at.x + bounds.width() <= clip.x + area.width() + 0.5 && at.x >= clip.x - 0.5
                    {
                        break;
                    }
                    // A scrolled-out action is fine; a half-shown one is not.
                    assert!(
                        at.x >= clip.x + area.width() - 0.5
                            || at.x + bounds.width() <= clip.x + 0.5,
                        "{case}: {label} is cut by the footer scroller: {at:?} {bounds:?} in {clip:?} {area:?}"
                    );
                    break;
                }
                ancestor = item.parent_item(ParentItemTraversalMode::StopAtPopups);
            }
            let Some(caption) = descendant(button.clone(), &|item| {
                item.is_visible()
                    && (item.downcast::<SimpleText>().is_some()
                        || item.downcast::<ComplexText>().is_some())
            }) else {
                // A button that shows its glyph alone: the glyph, whole inside it.
                let icon = descendant(button.clone(), &|item| {
                    item.is_visible() && item.downcast::<ImageItem>().is_some()
                })
                .unwrap_or_else(|| panic!("{case}: {label} has neither caption nor glyph"));
                assert_inside(&button, &icon, label);
                continue;
            };
            let needed = caption
                .borrow()
                .as_ref()
                .layout_info(Orientation::Horizontal, -1.0, &adapter, &caption)
                .preferred;
            assert!(
                needed <= caption.geometry().width() + 0.5,
                "{case}: {label} needs {needed}px, has {}",
                caption.geometry().width()
            );
        }
    }
    window.hide().unwrap();
}

#[test]
fn find_actions_match_normal_controls_and_preserve_scaled_content() {
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(modeless::Windows(windows.clone()))).unwrap();
    let window = FindWindow::new().unwrap();
    window.set_roots(
        Rc::new(VecModel::from(vec![FindRootRow {
            label: r"D:\fixtures\資料".into(),
            searched: true,
        }]))
        .into(),
    );
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    for theme in [PreferenceTheme::Dark, PreferenceTheme::Light] {
        for (density, desktop, touch, normal_height, icon_size, exact_height) in [
            (0, 12, 15, 24.0, 14.0, true),
            (1, 12, 15, 40.0, 20.0, true),
            (0, 24, 24, 34.0, 14.0, false),
            (1, 24, 24, 40.0, 20.0, false),
        ] {
            let case = format!("{theme:?}, density={density}, fonts={desktop}/{touch}");
            window.invoke_apply_preferences(theme.index(), density, "".into(), desktop, touch);
            draw(&native);
            window.invoke_begin();
            for key in [
                slint::platform::Key::Tab,
                slint::platform::Key::DownArrow,
                slint::platform::Key::DownArrow,
            ] {
                let text: slint::SharedString = key.into();
                native
                    .window()
                    .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                native
                    .window()
                    .dispatch_event(WindowEvent::KeyReleased { text });
            }
            window.set_filename_mask("kind = file".into());
            modeless::draw_or_layout(
                &native,
                1250,
                1000,
                &format!("find-expression-{theme:?}-{density}-{desktop}"),
                false,
            );
            let mode =
                modeless::accessible_item(&native, AccessibleRole::Combobox, "Find match mode")
                    .unwrap();
            let caption = painted_caption(&mode, "Expression").expect("selected Expression label");
            let adapter: Rc<dyn WindowAdapter> = native.clone();
            let required = caption
                .borrow()
                .as_ref()
                .layout_info(Orientation::Horizontal, -1.0, &adapter, &caption)
                .preferred;
            assert!(
                caption.geometry().width() + 0.5 >= required,
                "{case}: Expression is clipped"
            );
            // The query's controls share the stock field's height (at least the
            // density's control height): the polish gate's row alignment (U-K32).
            let field_height =
                modeless::accessible_item(&native, AccessibleRole::TextInput, "File name masks")
                    .unwrap()
                    .geometry()
                    .height();
            assert!(
                field_height + 0.5 >= normal_height,
                "{case}: field {field_height}"
            );
            // The footer keeps the density's control height; the query's rows the field's.
            let footer_height = normal_height;
            let normal_height = field_height;
            let folders =
                modeless::accessible_item(&native, AccessibleRole::Combobox, "Search folders")
                    .unwrap();
            assert!(
                (folders.geometry().height() - normal_height).abs() <= 0.5,
                "{case}: folders {} beside a {normal_height}px field",
                folders.geometry().height()
            );
            let check = |label| {
                assert_action(
                    &native,
                    label,
                    normal_height,
                    icon_size,
                    exact_height,
                    &case,
                );
            };
            for label in ["Add", "Remove", "More options"] {
                check(label);
            }
            for label in [
                "Find",
                "Help",
                "Go to file",
                "View",
                "Edit",
                "Open",
                "Copy details",
                "Close",
            ] {
                assert_action(
                    &native,
                    label,
                    footer_height,
                    icon_size,
                    exact_height,
                    &case,
                );
            }
            modeless::accessible_item(&native, AccessibleRole::Button, "More options")
                .unwrap()
                .accessible_action(&AccessibilityAction::Default);
            draw(&native);
            check("Fewer options");
            let item = |role, label| modeless::accessible_item(&native, role, label).unwrap();
            let age = item(AccessibleRole::TextInput, "Modified age");
            let unit = item(AccessibleRole::Combobox, "Modified age unit");
            let modified = item(AccessibleRole::Checkbox, "Modified within");
            let identical = item(AccessibleRole::Checkbox, "Identical files");
            let archives = item(AccessibleRole::Checkbox, "Search inside archives");
            let top = |item: &ItemRc| item.map_to_native_window(Default::default()).y;
            assert_eq!(age.geometry().height(), unit.geometry().height(), "{case}");
            assert!(
                (top(&identical) - top(&modified) - (top(&archives) - top(&identical))).abs()
                    <= 1.0,
                "The three advanced checkboxes must have equal row spacing: {case}"
            );
            let close = item(AccessibleRole::Button, "Close");
            let bottom_margin = 1000.0 - top(&close) - close.geometry().height();
            assert!(bottom_margin >= 17.5, "Find footer bottom padding: {case}");
            modeless::accessible_item(&native, AccessibleRole::Button, "Fewer options")
                .unwrap()
                .accessible_action(&AccessibilityAction::Default);
            window.set_running(true);
            draw(&native);
            check("Remove");
            let footer = |label| {
                assert_action(
                    &native,
                    label,
                    footer_height,
                    icon_size,
                    exact_height,
                    &case,
                );
            };
            footer("Stop");
            window.set_running(false);
            draw(&native);
            for label in ["Find", "Close"] {
                footer(label);
            }
        }
    }
    window.hide().unwrap();
}
