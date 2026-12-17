//! Native startup-placement hints; persisted geometry stays outside the UI adapter.

use i_slint_core::{
    item_tree::ItemTreeRc,
    layout::{LayoutInfo, Orientation},
    window::WindowInner,
};
use slint::ComponentHandle;

#[cfg(target_os = "linux")]
#[path = "window_position_linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "window_position_windows.rs"]
mod platform;

/// Request a restored physical outer-frame origin before the native window is shown.
///
/// Returns whether a supported native backend submitted the request. Wayland owns
/// absolute placement and returns false. Window size and state are managed separately.
pub fn restore_window_position(window: &slint::Window, position: slint::PhysicalPosition) -> bool {
    platform::restore(window, position)
}

/// The main window's preferred physical client size before its first show.
/// A hidden native window can still report a placeholder size at this point.
pub fn preferred_main_window_size(main: &crate::MainWindow) -> slint::PhysicalSize {
    physical_client_size(main.window(), LayoutInfo::preferred_bounded)
}

pub(crate) fn minimum_client_size(window: &slint::Window) -> slint::PhysicalSize {
    physical_client_size(window, |layout| layout.min)
}

fn physical_client_size(
    window: &slint::Window,
    logical_length: impl Fn(&LayoutInfo) -> f32,
) -> slint::PhysicalSize {
    let component = WindowInner::from_pub(window).component();
    let layout = ItemTreeRc::borrow_pin(&component);
    let pixels = |axis| {
        let length = logical_length(&layout.as_ref().layout_info(axis));
        (length * window.scale_factor()).ceil() as u32
    };
    slint::PhysicalSize::new(
        pixels(Orientation::Horizontal),
        pixels(Orientation::Vertical),
    )
}
