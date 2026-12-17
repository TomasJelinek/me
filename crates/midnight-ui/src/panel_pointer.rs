//! Observe panel ownership after child input dispatch without consuming the event.
use crate::{InlineRename, MainWindow, SelectionRectangle};
use i_slint_core::window::{WindowInner, WindowKind};
use slint::{
    ComponentHandle, LogicalPosition,
    platform::{PointerEventButton, WindowEvent},
};

pub(crate) fn install(window: &MainWindow) {
    let window_ref = window.as_weak();
    let rename = window.global::<InlineRename>();
    let inner = WindowInner::from_pub(window.window());
    if let Some(ctx) = inner.try_context() {
        rename.set_delay((ctx.platform().click_interval().as_millis() + 10) as i64);
    }
    rename.on_restore_focus(move || {
        if let Some(window) = window_ref.upgrade() {
            window.invoke_focus_files();
        }
    });
}

fn contains(position: LogicalPosition, rect: (f32, f32, f32, f32)) -> bool {
    let (left, top, width, height) = rect;
    [left, top, width, height, position.x, position.y]
        .into_iter()
        .all(f32::is_finite)
        && position.x >= left
        && position.x < left + width
        && position.y >= top
        && position.y < top + height
}

pub(crate) fn observe(window: &MainWindow, event: &WindowEvent) {
    let rename = window.global::<InlineRename>();
    if matches!(
        event,
        WindowEvent::WindowActiveChanged(false) | WindowEvent::CloseRequested
    ) {
        rename.invoke_cancel();
    } else if matches!(event, WindowEvent::PointerScrolled { .. }) {
        rename.set_pending_row("".into());
    }
    if matches!(
        event,
        WindowEvent::WindowActiveChanged(false)
            | WindowEvent::CloseRequested
            | WindowEvent::PointerExited
    ) {
        window.global::<SelectionRectangle>().invoke_cancel();
    }
    let WindowEvent::PointerPressed { position, button } = event else {
        return;
    };
    rename.set_pending_row("".into());
    let popup_open = WindowInner::from_pub(window.window())
        .active_popups()
        .iter()
        .any(|popup| !matches!(popup.window_kind, WindowKind::ToolTip));
    let had_editor = !rename.get_row().is_empty();
    if had_editor {
        let inside = contains(
            *position,
            (
                rename.get_left(),
                rename.get_top(),
                rename.get_width(),
                rename.get_height(),
            ),
        );
        let in_list = [
            (
                window.get_left_list_left(),
                window.get_left_list_top(),
                window.get_left_list_width(),
                window.get_left_list_height(),
            ),
            (
                window.get_right_list_left(),
                window.get_right_list_top(),
                window.get_right_list_width(),
                window.get_right_list_height(),
            ),
        ]
        .into_iter()
        .enumerate()
        .any(|(pane, rect)| {
            (!window.get_panel_zoomed() || window.get_active_pane() == pane as i32)
                && contains(*position, rect)
        });
        if *button == PointerEventButton::Left
            && !popup_open
            && (inside || (in_list && !rename.invoke_commit()))
        {
            return;
        }
        rename.invoke_cancel();
    }
    if !window.window().is_visible() || popup_open {
        return;
    }
    let bounds = [
        (
            window.get_left_pane_left(),
            window.get_left_pane_top(),
            window.get_left_pane_width(),
            window.get_left_pane_height(),
        ),
        (
            window.get_right_pane_left(),
            window.get_right_pane_top(),
            window.get_right_pane_width(),
            window.get_right_pane_height(),
        ),
    ];
    for (pane, (left, top, width, height)) in bounds.into_iter().enumerate() {
        let pane = pane as i32;
        if (window.get_panel_zoomed() && pane != window.get_active_pane())
            || !contains(*position, (left, top, width, height))
        {
            continue;
        }
        // Blank presses can focus the outer shortcut scope before this observer.
        // Restore file input there, or transfer the other list's existing focus;
        // native editors and child controls retain their own focus.
        let focused = window.get_focused_pane();
        let focus_files =
            had_editor || window.get_shell_focused() || (focused >= 0 && focused != pane);
        if pane != window.get_active_pane() {
            window.invoke_activate(pane);
        }
        if focus_files {
            window.invoke_focus_files();
        }
        break;
    }
}
