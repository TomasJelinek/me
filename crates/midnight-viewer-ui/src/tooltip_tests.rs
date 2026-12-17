//! A footer button's tip stays inside the viewer window: near the bottom edge it opens
//! above the pointer instead of below the window, at every scale.
use crate::image_presentation_tests::{advance_time, bitmap, open};
use i_slint_core::{
    accessibility::AccessibleStringProperty,
    item_tree::ItemRc,
    items::WindowItem,
    window::{PopupWindowLocation, WindowInner, WindowKind},
};
use slint::{ComponentHandle, platform::WindowEvent};
use std::time::Duration;

fn draw() {
    slint::platform::update_timers_and_animations();
    bitmap();
}

fn find(item: ItemRc, label: &str) -> Option<ItemRc> {
    if item
        .accessible_string_property(AccessibleStringProperty::Label)
        .is_some_and(|value| value == label)
    {
        return Some(item);
    }
    let mut child = item.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        if let Some(found) = find(item, label) {
            return Some(found);
        }
    }
    None
}

#[test]
fn a_footer_tip_opens_above_the_pointer_inside_the_window() {
    let (_runtime, manager, open, _service) = open();
    let window = open.window.window();
    for (scale, label) in [(1.0_f32, "Next file"), (1.5, "Previous file")] {
        window.dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: scale,
        });
        let size = slint::LogicalSize::new(700.0, 420.0);
        window.set_size(size);
        window.dispatch_event(WindowEvent::Resized { size });
        draw();
        let item = find(
            ItemRc::new_root(WindowInner::from_pub(window).component()),
            label,
        )
        .unwrap_or_else(|| panic!("no {label} button"));
        let geometry = item.geometry();
        let origin = item.map_to_native_window(geometry.origin);
        let cursor = slint::LogicalPosition::new(
            origin.x + geometry.size.width / 2.0,
            origin.y + geometry.size.height / 2.0,
        );
        assert!(
            cursor.y > size.height - 40.0,
            "{label} is not in the footer: {cursor:?}"
        );
        window.dispatch_event(WindowEvent::PointerMoved { position: cursor });
        draw();
        advance_time(Duration::from_millis(700));
        draw();
        let inner = WindowInner::from_pub(window);
        let (location, component) = {
            let popups = inner.active_popups();
            let tip = popups
                .iter()
                .find(|popup| matches!(popup.window_kind, WindowKind::ToolTip))
                .unwrap_or_else(|| panic!("{label} shows no tip at {scale}"));
            let PopupWindowLocation::ChildWindow(location) = tip.location else {
                panic!("expected an embedded tip");
            };
            (location, tip.component.clone())
        };
        let root = ItemRc::new_root(component);
        let frame = root.downcast::<WindowItem>().unwrap();
        let width = frame.as_pin_ref().width().get();
        let height = frame.as_pin_ref().height().get();
        assert!(width > 0.0 && height > 0.0);
        assert!(
            location.x >= 7.9
                && location.y >= 7.9
                && location.x + width <= size.width - 7.9
                && location.y + height <= size.height - 7.9,
            "{label} tip at {scale} leaves the {size:?} window: {location:?}, {width}×{height}"
        );
        assert!(
            location.y + height <= cursor.y,
            "{label} tip at {scale} must open above the pointer: {location:?}, {height}, {cursor:?}"
        );
        window.dispatch_event(WindowEvent::PointerExited);
        draw();
        advance_time(Duration::from_millis(700));
        draw();
    }
    manager.close_all();
}
