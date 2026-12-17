use midnight_compare_ui::ComparatorWindows;
use midnight_core::{FileCompareLaunch, ViewerAppearance};
use slint::{
    ComponentHandle,
    platform::{
        Key, WindowEvent,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    },
};
use std::{rc::Rc, sync::Arc};

#[path = "support/resident.rs"]
mod resident;
#[path = "support/mod.rs"]
mod support;
use support::TestPlatform;

#[test]
fn actual_comparator_window_exposes_three_modes_and_always_closes_on_escape() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(TestPlatform(native.clone()))).unwrap();
    let runtime = resident::TestRuntime::new(tokio::runtime::Runtime::new().unwrap());
    let manager = ComparatorWindows::new(midnight_compare_engine::Service::new(
        runtime.handle().clone(),
        runtime.spawner(),
    ));
    let comparator_snapshot = midnight_core::FileComparatorSnapshot::default();
    for escape in [false, true] {
        let window = manager
            .open(
                FileCompareLaunch {
                    sources: Vec::new(),
                    disabled_plugins: Arc::from([]),
                    comparators: comparator_snapshot.preferences.clone(),
                    comparator_policy: comparator_snapshot.id,
                },
                ViewerAppearance {
                    family: "monospace".into(),
                    font_size: 14.0,
                    foreground: [255; 4],
                    background: [20, 20, 20, 255],
                    selection: [60, 80, 120, 255],
                    selection_text: [0; 4],
                    accent: [100, 150, 220, 255],
                },
                slint::LogicalSize::new(1000.0, 700.0),
                Rc::new(|chord, control| {
                    midnight_core::ShortcutMap::new(&[midnight_core::ShortcutBinding {
                        action: "viewer.close".into(),
                        keys: vec!["Ctrl+K".into()],
                    }])
                    .ok()?
                    .resolve(
                        chord,
                        if control {
                            midnight_core::ShortcutContext::ComparisonSearch
                        } else {
                            midnight_core::ShortcutContext::Comparison
                        },
                    )
                    .map(|action| action.id.clone())
                }),
            )
            .unwrap()
            .upgrade()
            .unwrap();
        // Empty launch inputs deliberately stop the backend at its chooser. Wait for
        // that initial output before presenting the image controls synthetically;
        // otherwise the asynchronous chooser can hide the content being measured.
        support::wait_for(&window, "present its initial chooser", || {
            window.get_choosing_files()
        });
        window.set_choosing_files(false);
        window.invoke_focus_content();
        native.set_size(slint::PhysicalSize::new(1000, 700));
        window.window().dispatch_event(WindowEvent::Resized {
            size: slint::LogicalSize::new(1000.0, 700.0),
        });
        window
            .window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        let mut pixels = vec![slint::Rgb8Pixel::default(); 1000 * 700];
        for mode in 0..3 {
            window.set_image_mode(true);
            window.set_mode(mode);
            window.invoke_change_mode(mode);
            native.draw_if_needed(|renderer| {
                renderer.render(&mut pixels, 1000);
            });
            assert!(
                window.get_content_width() > 900.0 && window.get_content_height() > 550.0,
                "image canvas at mode {mode}: {}×{} (choosing={})",
                window.get_content_width(),
                window.get_content_height(),
                window.get_choosing_files(),
            );
        }
        window.set_available_width(320.0);
        native.set_size(slint::PhysicalSize::new(320, 200));
        window.window().dispatch_event(WindowEvent::Resized {
            size: slint::LogicalSize::new(320.0, 200.0),
        });
        let mut compact_pixels = vec![slint::Rgb8Pixel::default(); 320 * 200];
        for mode in 0..3 {
            window.set_mode(mode);
            native.draw_if_needed(|renderer| {
                renderer.render(&mut compact_pixels, 320);
            });
            assert_eq!(window.window().size(), slint::PhysicalSize::new(320, 200));
            assert!((270.0..=308.0).contains(&window.get_content_width()));
            assert!(window.get_content_height() > 50.0);
        }
        if escape {
            // Tab moves focus into the actual mode chooser, whose native keys must not swallow Escape.
            window.window().dispatch_event(WindowEvent::KeyPressed {
                text: Key::Tab.into(),
            });
            window.window().dispatch_event(WindowEvent::KeyReleased {
                text: Key::Tab.into(),
            });
            assert!(
                !window.get_content_focused(),
                "Escape test must focus a toolbar control"
            );
            window.window().dispatch_event(WindowEvent::KeyPressed {
                text: Key::Escape.into(),
            });
            window.window().dispatch_event(WindowEvent::KeyReleased {
                text: Key::Escape.into(),
            });
        } else {
            window.window().dispatch_event(WindowEvent::KeyPressed {
                text: Key::Control.into(),
            });
            window
                .window()
                .dispatch_event(WindowEvent::KeyPressed { text: "k".into() });
            window
                .window()
                .dispatch_event(WindowEvent::KeyReleased { text: "k".into() });
            window.window().dispatch_event(WindowEvent::KeyReleased {
                text: Key::Control.into(),
            });
        }
        assert!(
            !window.window().is_visible(),
            "Escape and the additional configured close chord must both close"
        );
        manager.close_all();
    }
}
