//! The previous and next file buttons sit in the footer of every viewer stage, below the
//! content, with their glyph boxes on whole device pixels at fractional scales, and
//! they leave room for the footer's other controls down to the 320 px minimum width.
use crate::ViewerWindow;
use i_slint_core::{
    accessibility::AccessibleStringProperty, item_tree::ItemRc, window::WindowInner,
};
use slint::{
    ComponentHandle,
    platform::{
        Platform, PlatformError, WindowAdapter, WindowEvent,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    },
};
use std::rc::Rc;

struct TestPlatform(Rc<MinimalSoftwareWindow>);

impl Platform for TestPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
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

fn control(window: &ViewerWindow, label: &str) -> Option<ItemRc> {
    find(
        ItemRc::new_root(WindowInner::from_pub(window.window()).component()),
        label,
    )
}

/// Window-space rectangle of an item.
fn rect(item: &ItemRc) -> [f32; 4] {
    let geometry = item.geometry();
    let origin = item.map_to_native_window(geometry.origin);
    [
        origin.x,
        origin.y,
        geometry.size.width,
        geometry.size.height,
    ]
}

fn bounds(window: &ViewerWindow, label: &str) -> [f32; 4] {
    rect(&control(window, label).unwrap_or_else(|| panic!("Missing {label}")))
}

/// The glyph's box inside a button: its one square item smaller than the button.
fn glyph(button: &ItemRc, size: [f32; 2]) -> Option<[f32; 4]> {
    let mut child = button.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        let r = rect(&item);
        if r[2] > 4.0 && (r[2] - r[3]).abs() < 0.01 && r[2] < size[0] - 4.0 {
            return Some(r);
        }
        if let Some(found) = glyph(&item, size) {
            return Some(found);
        }
    }
    None
}

fn whole(value: f32, scale: f32) -> bool {
    let device = value * scale;
    (device - device.round()).abs() < 0.02
}

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] - 0.01
        && b[0] < a[0] + a[2] - 0.01
        && a[1] < b[1] + b[3] - 0.01
        && b[1] < a[1] + a[3] - 0.01
}

struct Stage {
    name: &'static str,
    set: fn(&ViewerWindow),
    /// Other footer controls that must keep their room beside the buttons.
    neighbours: &'static [&'static str],
}

const STAGES: &[Stage] = &[
    Stage {
        name: "text",
        set: |_| {},
        neighbours: &["Word wrap", "Viewer mode", "Full screen"],
    },
    Stage {
        name: "source",
        set: |window| window.set_source_mode(true),
        neighbours: &["Word wrap", "Viewer mode", "Full screen"],
    },
    Stage {
        name: "image",
        set: |window| window.set_image_mode(true),
        neighbours: &["Fit image to window", "Zoom image in", "Full screen"],
    },
    Stage {
        name: "pdf",
        set: |window| {
            window.set_image_mode(true);
            window.set_document_page(2);
            window.set_document_pages(9);
            window.set_document_layout(0);
        },
        neighbours: &["Previous document page (Ctrl+PageUp)", "Zoom image in"],
    },
    Stage {
        name: "html",
        set: |window| {
            window.set_image_mode(true);
            window.set_web_mode(true);
        },
        neighbours: &[],
    },
    Stage {
        name: "video",
        set: |window| {
            window.set_media_controls(crate::MediaControlsState {
                session: "7".into(),
                ..Default::default()
            })
        },
        neighbours: &[],
    },
];

/// Every stage at 225 % and 175 %, wide and at the minimum width (compact).
#[test]
fn every_stage_shows_both_buttons_below_the_content_on_whole_device_pixels() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(TestPlatform(native.clone()))).unwrap();
    for stage in STAGES {
        for (scale, logical, compact) in [
            (2.25_f32, [900.0_f32, 600.0_f32], false),
            (1.75, [900.0, 600.0], false),
            (2.25, [320.0, 480.0], true),
        ] {
            let window = ViewerWindow::new().unwrap();
            window.set_compact(compact);
            window.set_available_width(logical[0]);
            window.set_available_height(logical[1]);
            (stage.set)(&window);
            window.set_other_files(true);
            window.show().unwrap();
            window
                .window()
                .dispatch_event(WindowEvent::ScaleFactorChanged {
                    scale_factor: scale,
                });
            native.set_size(slint::PhysicalSize::new(
                (logical[0] * scale).round() as u32,
                (logical[1] * scale).round() as u32,
            ));
            window.window().dispatch_event(WindowEvent::Resized {
                size: slint::LogicalSize::new(logical[0], logical[1]),
            });
            slint::platform::update_timers_and_animations();
            let case = format!("{} at {scale}, {}×{}", stage.name, logical[0], logical[1]);
            let content = bounds(&window, "File content");
            let mut buttons = Vec::new();
            for label in ["Previous file", "Next file"] {
                let item = control(&window, label).unwrap_or_else(|| panic!("{case}: no {label}"));
                let button = rect(&item);
                assert!(
                    button[2] >= 20.0 && button[3] >= 20.0,
                    "{case}: {label} {button:?}"
                );
                assert!(
                    button[0] >= 0.0 && button[0] + button[2] <= logical[0] + 0.01,
                    "{case}: {label} {button:?} outside the window"
                );
                assert!(
                    !overlaps(button, content) && button[1] >= content[1] + content[3] - 0.01,
                    "{case}: {label} {button:?} covers the content {content:?}"
                );
                let icon = glyph(&item, [button[2], button[3]])
                    .unwrap_or_else(|| panic!("{case}: {label} has no glyph"));
                for value in icon {
                    assert!(
                        whole(value, scale),
                        "{case}: {label} glyph {icon:?} off device pixels"
                    );
                }
                buttons.push(button);
            }
            assert!(!overlaps(buttons[0], buttons[1]), "{case}: {buttons:?}");
            for neighbour in stage.neighbours {
                let Some(item) = control(&window, neighbour) else {
                    continue;
                };
                let other = rect(&item);
                for button in &buttons {
                    assert!(
                        !overlaps(*button, other),
                        "{case}: {neighbour} {other:?} under {button:?}"
                    );
                }
                assert!(
                    other[0] + other[2] <= logical[0] + 0.01,
                    "{case}: {neighbour} {other:?} pushed out of the window"
                );
            }
            window.hide().unwrap();
        }
    }
}

/// The image footer's Copy, Paste and Save as buttons: beside the zoom actions in a wide
/// window, with their glyphs on whole device pixels; left out where the window is too
/// narrow for them, where the keys still work.
#[test]
fn a_wide_image_footer_shows_copy_paste_and_save_as_beside_the_zoom_actions() {
    const CLIPBOARD: [&str; 3] = ["Copy image", "Paste image", "Save image as"];
    const OTHERS: [&str; 6] = [
        "Previous file",
        "Next file",
        "Fit image to window",
        "Actual image pixels",
        "Zoom image in",
        "Full screen",
    ];
    let native = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(TestPlatform(native.clone()))).unwrap();
    for (scale, logical, compact, shown) in [
        (2.25_f32, [900.0_f32, 600.0_f32], false, true),
        (1.75, [900.0, 600.0], false, true),
        (1.5, [900.0, 600.0], false, true),
        (1.25, [900.0, 600.0], false, true),
        (1.1, [900.0, 600.0], false, true),
        (1.0, [900.0, 600.0], false, true),
        (1.0, [560.0, 480.0], false, false),
        (2.25, [320.0, 480.0], true, false),
    ] {
        let window = ViewerWindow::new().unwrap();
        window.set_compact(compact);
        window.set_available_width(logical[0]);
        window.set_available_height(logical[1]);
        window.set_image_mode(true);
        window.set_other_files(true);
        window.show().unwrap();
        window
            .window()
            .dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        native.set_size(slint::PhysicalSize::new(
            (logical[0] * scale).round() as u32,
            (logical[1] * scale).round() as u32,
        ));
        window.window().dispatch_event(WindowEvent::Resized {
            size: slint::LogicalSize::new(logical[0], logical[1]),
        });
        slint::platform::update_timers_and_animations();
        let case = format!("{scale}, {}×{}", logical[0], logical[1]);
        let others: Vec<(&str, [f32; 4])> = OTHERS
            .iter()
            .map(|label| (*label, bounds(&window, label)))
            .collect();
        let mut placed: Vec<(&str, [f32; 4])> = Vec::new();
        for label in CLIPBOARD {
            let Some(item) = control(&window, label) else {
                assert!(!shown, "{case}: no {label}");
                continue;
            };
            assert!(shown, "{case}: {label} in a window too narrow for it");
            let button = rect(&item);
            assert!(
                button[0] >= 0.0 && button[0] + button[2] <= logical[0] + 0.01,
                "{case}: {label} {button:?} outside the window"
            );
            let icon = glyph(&item, [button[2], button[3]])
                .unwrap_or_else(|| panic!("{case}: {label} has no glyph"));
            assert!(
                icon.iter().all(|value| whole(*value, scale)),
                "{case}: {label} glyph {icon:?} off device pixels"
            );
            for (other, bounds) in others.iter().chain(placed.iter()) {
                assert!(
                    !overlaps(button, *bounds),
                    "{case}: {label} {button:?} covers {other} {bounds:?}"
                );
            }
            placed.push((label, button));
        }
        for (label, bounds) in &others {
            assert!(
                bounds[0] + bounds[2] <= logical[0] + 0.01,
                "{case}: {label} {bounds:?} pushed out of the window"
            );
        }
        window.hide().unwrap();
    }
}

/// The image footer's zoom actions keep their own width in a wide window: the spare width
/// goes to the status text, not to the buttons (a stretching spacer once widened Fit, 1:1,
/// − and + to a third of the footer).
#[test]
fn image_zoom_buttons_keep_their_width_in_a_wide_window() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(TestPlatform(native.clone()))).unwrap();
    for (scale, width) in [(1.0_f32, 1200.0_f32), (2.25, 900.0), (1.0, 1900.0)] {
        let window = ViewerWindow::new().unwrap();
        window.set_available_width(width);
        window.set_available_height(600.0);
        window.set_image_mode(true);
        window.show().unwrap();
        window
            .window()
            .dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        native.set_size(slint::PhysicalSize::new(
            (width * scale).round() as u32,
            (600.0 * scale).round() as u32,
        ));
        window.window().dispatch_event(WindowEvent::Resized {
            size: slint::LogicalSize::new(width, 600.0),
        });
        slint::platform::update_timers_and_animations();
        let case = format!("{scale}, {width} wide");
        assert!(
            control(&window, "Copy image").is_some(),
            "{case}: the clipboard buttons are shown"
        );
        for (label, widest) in [
            ("Fit image to window", 60.0),
            ("Actual image pixels", 60.0),
            ("Zoom image out", 48.0),
            ("Image zoom percentage", 80.0),
            ("Zoom image in", 48.0),
        ] {
            let bounds = rect(&control(&window, label).unwrap());
            assert!(
                bounds[2] <= widest,
                "{case}: {label} is {} px wide, at most {widest}",
                bounds[2]
            );
        }
        let full_screen = rect(&control(&window, "Full screen").unwrap());
        assert!(
            full_screen[0] + full_screen[2] >= width - 8.0,
            "{case}: the zoom row ends at the window's right edge"
        );
    }
}
