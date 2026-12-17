//! Run explicitly on a Windows desktop: cargo run -p midnight-ui --example command_menu_probe.
//! Shows the main window with one custom command on its toolbar, right-clicks the command
//! through Slint and reports whether its context menu ("Custom Commands settings…")
//! appeared: as a native Windows menu (class `#32768`, which the probe then closes with
//! Escape) or as a Slint popup. The renderer is the application's;
//! `MIDNIGHT_PROBE_ADAPTER_CHECK=1` restores Slint's per-window adapter check.
//! `MIDNIGHT_PROBE_COMMAND_DISABLED=1` shows the command disabled; `MIDNIGHT_PROBE_HOVER_MS=N`
//! hovers N ms first, so its tooltip shows before the right-click.
#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use i_slint_core::{
        accessibility::AccessibleStringProperty, item_tree::ItemRc, items::AccessibleRole,
        window::WindowInner,
    };
    use midnight_ui::{MainWindow, UserCommandRow};
    use slint::{
        ComponentHandle, ModelRc, VecModel,
        platform::{PointerEventButton, WindowEvent},
    };
    use std::{
        rc::Rc,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::{Duration, Instant},
    };
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::VK_ESCAPE,
        WindowsAndMessaging::{FindWindowW, PostMessageW, WM_KEYDOWN, WM_KEYUP},
    };

    fn find(item: ItemRc, label: &str) -> Option<ItemRc> {
        if item.accessible_role() == AccessibleRole::Button
            && item
                .accessible_string_property(AccessibleStringProperty::Label)
                .is_some_and(|value| value.as_str() == label)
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

    let selector = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("femtovg-wgpu".into())
        .require_wgpu_30(midnight_ui::windows_gpu_configuration(true));
    if std::env::var_os("MIDNIGHT_PROBE_ADAPTER_CHECK").is_some_and(|value| value == "1") {
        // SAFETY: changing the process environment is always safe on Windows.
        unsafe { std::env::remove_var("SLINT_WGPU_CPU") };
    }
    selector.select()?;
    let window = MainWindow::new()?;
    window.set_preferences_ready(true);
    window.set_user_commands(ModelRc::from(Rc::new(VecModel::from(vec![
        UserCommandRow {
            identity: "probe".into(),
            revision: "1".into(),
            name: "Probe command".into(),
            label: "Probe".into(),
            hint: "A probe".into(),
            icon: Default::default(),
            enabled: std::env::var_os("MIDNIGHT_PROBE_COMMAND_DISABLED").is_none(),
            separator: false,
        },
    ]))));
    window
        .window()
        .set_size(slint::LogicalSize::new(1100.0, 700.0));
    window.show()?;

    // A native menu is a top-level window of class "#32768" while TrackPopupMenu runs.
    let native = Arc::new(AtomicBool::new(false));
    let watching = Arc::new(AtomicBool::new(false));
    {
        let native = native.clone();
        let watching = watching.clone();
        std::thread::spawn(move || {
            let class: Vec<u16> = "#32768\0".encode_utf16().collect();
            let end = Instant::now() + Duration::from_secs(20);
            while Instant::now() < end {
                if watching.load(Ordering::Acquire) {
                    // SAFETY: a NUL-terminated class name; no window name.
                    let menu = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
                    if !menu.is_null() {
                        native.store(true, Ordering::Release);
                        std::thread::sleep(Duration::from_millis(300));
                        // SAFETY: posting keys to the menu window this process opened.
                        unsafe {
                            PostMessageW(menu, WM_KEYDOWN, VK_ESCAPE as usize, 0);
                            PostMessageW(menu, WM_KEYUP, VK_ESCAPE as usize, 0);
                        }
                        return;
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
    }
    let weak = window.as_weak();
    let timer = slint::Timer::default();
    let result_native = native.clone();
    timer.start(
        slint::TimerMode::SingleShot,
        Duration::from_millis(1500),
        move || {
            let Some(window) = weak.upgrade() else {
                return;
            };
            let root = WindowInner::from_pub(window.window()).component();
            let Some(item) = find(ItemRc::new_root(root), "Probe command") else {
                println!("RESULT: the toolbar shows no command button");
                let _ = slint::quit_event_loop();
                return;
            };
            let rect = item.geometry();
            let origin = item.map_to_native_window(rect.origin);
            let position = slint::LogicalPosition::new(
                origin.x + rect.size.width / 2.0,
                origin.y + rect.size.height / 2.0,
            );
            // MIDNIGHT_PROBE_HOVER_MS: hover that long first, as a user does, so the
            // command's tooltip shows before the right-click.
            let hover = std::env::var("MIDNIGHT_PROBE_HOVER_MS")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(0u64);
            window
                .window()
                .dispatch_event(WindowEvent::PointerMoved { position });
            let weak = window.as_weak();
            let native = result_native.clone();
            let watching = watching.clone();
            slint::Timer::single_shot(Duration::from_millis(hover), move || {
                let Some(window) = weak.upgrade() else {
                    return;
                };
                let tooltip = WindowInner::from_pub(window.window())
                    .active_popups()
                    .iter()
                    .any(|popup| {
                        matches!(popup.window_kind, i_slint_core::window::WindowKind::ToolTip)
                    });
                watching.store(true, Ordering::Release);
                let button = PointerEventButton::Right;
                let target = window.window();
                target.dispatch_event(WindowEvent::PointerPressed { position, button });
                target.dispatch_event(WindowEvent::PointerReleased { position, button });
                let popup = WindowInner::from_pub(window.window())
                    .active_popups()
                    .iter()
                    .any(|popup| {
                        !matches!(popup.window_kind, i_slint_core::window::WindowKind::ToolTip)
                    });
                println!("tooltip shown before the click: {tooltip}");
                let weak = window.as_weak();
                let native = native.clone();
                slint::Timer::single_shot(Duration::from_millis(2500), move || {
                    let check = if std::env::var_os("SLINT_WGPU_CPU").is_some() {
                        "adapter check skipped"
                    } else {
                        "adapter check per window"
                    };
                    println!(
                        "RESULT ({check}): native menu {}, Slint popup {}",
                        native.load(Ordering::Acquire),
                        popup
                    );
                    drop(weak);
                    let _ = slint::quit_event_loop();
                });
            });
        },
    );
    window.run()?;
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
