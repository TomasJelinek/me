//! Bridge this window's generated tooltip state to the shared pinned runtime contract, as
//! the comparator does (`midnight-compare-ui/src/tooltip.rs`): the window's size, scale
//! and pointer let `TooltipPlacement` keep every tip inside the window, above the
//! pointer when there is no room below it, as for the footer's buttons.
use super::{OpenWindow, generated::TooltipPlacement};
use midnight_ui_input::{
    PostWindowEventObserver, observe_post_window_events, synchronize_tooltip_anchors,
};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, PlatformError, platform::WindowEvent};
use std::rc::Rc;

#[cfg(test)]
#[path = "tooltip_tests.rs"]
mod tests;

/// Keep this window's tips inside it until it closes (`OpenWindow::tooltip_observer`).
pub(super) fn install(open: &Rc<OpenWindow>) -> Result<(), PlatformError> {
    let observer = observe(open)?;
    *open.tooltip_observer.borrow_mut() = Some(observer);
    Ok(())
}

fn observe(open: &Rc<OpenWindow>) -> Result<PostWindowEventObserver, PlatformError> {
    let weak = Rc::downgrade(open);
    open.window
        .global::<TooltipPlacement>()
        .on_synchronize(move || {
            weak.upgrade()
                .is_some_and(|open| !open.closed.get() && synchronize(&open))
        });
    synchronize(open);
    let weak = Rc::downgrade(open);
    observe_post_window_events(move |window, event| {
        let Some(open) = weak.upgrade() else { return };
        if open.closed.get() || !std::ptr::eq(window, open.window.window()) {
            return;
        }
        let size = match event {
            WindowEvent::Resized { size } => *size,
            _ => window.size().to_logical(window.scale_factor()),
        };
        set_bounds(&open, size);
        let placement = open.window.global::<TooltipPlacement>();
        // Tooltip frames snap to whole device pixels of this scale (`snap`); after
        // dispatch it already reflects a ScaleFactorChanged event.
        placement.set_scale(window.scale_factor());
        match event {
            WindowEvent::PointerMoved { position }
            | WindowEvent::PointerPressed { position, .. }
            | WindowEvent::PointerReleased { position, .. }
            | WindowEvent::PointerScrolled { position, .. } => {
                placement.set_cursor_x(position.x);
                placement.set_cursor_y(position.y);
            }
            WindowEvent::PointerExited => {
                placement.set_cursor_x(-1.0);
                placement.set_cursor_y(-1.0);
            }
            _ => {}
        }
        synchronize_anchors(&open);
    })
}

fn set_bounds(open: &OpenWindow, size: LogicalSize) {
    if size.width > 0.0 && size.height > 0.0 {
        let placement = open.window.global::<TooltipPlacement>();
        placement.set_surface_width(size.width);
        placement.set_surface_height(size.height);
    }
}

fn synchronize_anchors(open: &OpenWindow) -> bool {
    let placement = open.window.global::<TooltipPlacement>();
    synchronize_tooltip_anchors(
        open.window.window(),
        LogicalPosition::new(placement.get_cursor_x(), placement.get_cursor_y()),
    )
}

fn synchronize(open: &OpenWindow) -> bool {
    let scale = open.window.window().scale_factor();
    open.window.global::<TooltipPlacement>().set_scale(scale);
    set_bounds(open, open.window.window().size().to_logical(scale));
    synchronize_anchors(open)
}
