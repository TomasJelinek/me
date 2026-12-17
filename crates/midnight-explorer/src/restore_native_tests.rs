use super::*;
use crate::native_events::{MainWindowEvents, Observer};
use midnight_ui::MainWindow;
use slint::{
    ComponentHandle, GraphicsAPI, RenderingState,
    winit_030::{
        SlintEvent,
        winit::{event_loop::EventLoop, platform::windows::EventLoopBuilderExtWindows},
    },
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

/// A redraw request while the main window is minimized, as a folder change or the focus
/// leaving the window makes, is answered once without rendering; the window then draws
/// nothing until it is restored, and the restore draws at once. Before the renderer patch
/// in vendor/i-slint-renderer-femtovg (docs/developer/window-restore.md) the minimized
/// window reconfigured its swap chain at the display's refresh rate until the restore.
#[test]
#[ignore = "requires an interactive Windows desktop with a GPU; run by itself with --test-threads=1"]
fn a_minimized_main_window_draws_nothing_until_its_restore_draws_at_once() {
    let mut event_loop = EventLoop::<SlintEvent>::with_user_event();
    event_loop.with_any_thread(true);
    let events = Rc::new(MainWindowEvents::default());
    let reports = Rc::new(RefCell::new(Vec::new()));
    let sink = reports.clone();
    let probe = Probe::new(move |restore| sink.borrow_mut().push(restore));
    // The production renderer and GPU configuration (window_backend_windows.rs).
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("femtovg-wgpu".into())
        .require_wgpu_30(midnight_ui::windows_gpu_configuration(true))
        .with_winit_event_loop_builder(event_loop)
        .with_winit_custom_application_handler(Observer::with_restore_probe(
            None,
            Some(probe),
            events.clone(),
        ))
        .select()
        .unwrap();
    let window = MainWindow::new().unwrap();
    events.bind(&window);
    let gpu = Rc::new(Cell::new(false));
    let rendered_by_gpu = gpu.clone();
    window
        .window()
        .set_rendering_notifier(move |state, api| {
            if matches!(state, RenderingState::AfterRendering) {
                rendered_by_gpu.set(matches!(api, GraphicsAPI::WGPU30 { .. }));
            }
        })
        .unwrap();
    window.show().unwrap();
    let at = |ms: u64, step: fn(&MainWindow)| {
        let weak = window.as_weak();
        let timer = slint::Timer::default();
        timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(ms),
            move || {
                if let Some(main) = weak.upgrade() {
                    step(&main);
                }
            },
        );
        timer
    };
    let timers = [
        at(1000, |main| main.window().set_minimized(true)),
        at(1300, |main| main.window().request_redraw()),
        at(2300, |main| main.window().set_minimized(false)),
        at(3300, |_| {
            let _ = slint::quit_event_loop();
        }),
    ];
    slint::run_event_loop().unwrap();
    drop(timers);
    let _ = window.hide();
    let reports = reports.borrow();
    println!("restores: {reports:#?}");
    assert!(gpu.get(), "the window was not drawn by the WGPU renderer");
    let [restore] = reports.as_slice() else {
        panic!("one restore was expected, not {}", reports.len());
    };
    // The request and possibly the focus leaving the window on minimize; the patch answers
    // each with one draw that renders nothing. Without it, about one per display refresh.
    assert!(
        restore.minimized_draws <= 3,
        "a minimized window kept drawing: {restore}"
    );
    assert!(
        restore.first_frame < Duration::from_millis(250),
        "the restored window drew late: {restore}"
    );
}
