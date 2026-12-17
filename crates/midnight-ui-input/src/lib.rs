//! Shared keyboard, placement, wheel and native presentation policy. No presenter or backend state.
#![deny(unsafe_code)]

mod glide;
mod kinetic;
mod kinetic_native;
mod logical;
mod native;
#[cfg(target_os = "linux")]
#[path = "native_presentation_linux.rs"]
mod native_presentation;
#[cfg(not(target_os = "linux"))]
#[path = "native_presentation_other.rs"]
mod native_presentation;
mod native_scroll;
mod placement;
// Two FFI handle conversions of winit's display and surface.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
mod placement_wayland;
mod post_window_event;
mod scroll_keys;
mod scroll_press;
mod tooltip;
mod wheel_lines;
mod wheel_motion;
mod wheel_speed;

pub use glide::{glide_scale, set_glide_scale};
pub use kinetic::momentum_position;
pub use kinetic_native::{LINE_PIXELS, WheelSource};
pub use logical::{chord, escape_pressed};
pub use native::{ShortcutState, native_escape_pressed};
pub use native_presentation::NativePresentation;
pub use native_scroll::{
    CommandStrip, GlideRegion, KineticSink, KineticSurface, NativeObservers, NativeScroll,
    install as install_native_scroll, notify_scrollbar_wheel, popup_open,
};
pub use placement::WindowPlacement;
pub use post_window_event::{PostWindowEventObserver, observe_post_window_events};
pub use scroll_keys::{KEY_LINE_PIXELS, key_scroll};
pub use scroll_press::PressState;
pub use tooltip::synchronize_tooltip_anchors;
pub use wheel_lines::{WheelSetting, notch_pixels_for};
pub use wheel_motion::{WHEEL_FRAME, WheelMotion};
pub use wheel_speed::{set_wheel_speed_scale, wheel_speed_scale};
