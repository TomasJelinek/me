//! Actual comparison actions must remain reachable at minimum size.
#[path = "../../midnight-engine/tests/support/qa_fixture.rs"]
mod qa_fixture;
#[path = "support/resident.rs"]
mod resident;
#[path = "support/mod.rs"]
mod support;
use midnight_compare_ui::{ComparatorWindow, ComparatorWindows};
use midnight_core::{FileCompareLaunch, FileCompareSource, ViewerAppearance};
use slint::{
    ComponentHandle,
    platform::{
        PointerEventButton, WindowEvent,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    },
    private_unstable_api::re_exports::{
        AccessibilityAction, AccessibleRole, AccessibleStringProperty, ItemRc, WindowInner,
    },
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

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

/// Whether every visible caption below `item` gets the width it needs.
fn captions_fit(item: &ItemRc, adapter: &Rc<dyn slint::platform::WindowAdapter>) -> bool {
    use slint::private_unstable_api::re_exports::{ComplexText, Orientation, SimpleText};
    let mut pending = vec![item.clone()];
    while let Some(item) = pending.pop() {
        if item.is_visible()
            && (item.downcast::<SimpleText>().is_some() || item.downcast::<ComplexText>().is_some())
        {
            let needed = item
                .borrow()
                .as_ref()
                .layout_info(Orientation::Horizontal, -1.0, adapter, &item)
                .preferred;
            if needed > item.geometry().width() + 0.5 {
                return false;
            }
        }
        let mut child = item.first_child();
        while let Some(next) = child {
            child = next.next_sibling();
            pending.push(next);
        }
    }
    true
}

fn draw(
    native: &MinimalSoftwareWindow,
    window: &ComparatorWindow,
    width: u32,
    height: u32,
    name: &str,
) -> Vec<slint::Rgb8Pixel> {
    native.set_size(slint::PhysicalSize::new(width, height));
    window.window().dispatch_event(WindowEvent::Resized {
        size: slint::LogicalSize::new(width as f32, height as f32),
    });
    window.set_available_width(width as f32);
    window.set_available_height(height as f32);
    let mut pixels = vec![slint::Rgb8Pixel::default(); (width * height) as usize];
    window.window().request_redraw();
    let start = Instant::now();
    loop {
        slint::platform::update_timers_and_animations();
        native.draw_if_needed(|renderer| {
            renderer.set_repaint_buffer_type(RepaintBufferType::NewBuffer);
            renderer.render(&mut pixels, width as usize);
            renderer.set_repaint_buffer_type(RepaintBufferType::ReusedBuffer);
        });
        if !window.window().has_active_animations() {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "Widget animations did not settle"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    if let Some(directory) = std::env::var_os("ME_COMPARE_POLISH_SCREENSHOTS") {
        let directory = std::path::PathBuf::from(directory);
        std::fs::create_dir_all(&directory).unwrap();
        let mut data = format!("P6\n{width} {height}\n255\n").into_bytes();
        for pixel in &pixels {
            data.extend([pixel.r, pixel.g, pixel.b]);
        }
        std::fs::write(directory.join(format!("{name}-{width}x{height}.ppm")), data).unwrap();
    }
    pixels
}

/// A new fixture folder `<name>-...`, removed when the test passes and kept when it
/// fails or while `MIDNIGHT_KEEP_TEST_FIXTURES=1` is set.
fn fixture_directory(name: &str) -> qa_fixture::Folder {
    // Native capture accepts only literal absolute paths without `.` or `..` steps,
    // so the default root is the checkout's own _build, named without dot steps.
    let root = std::env::var_os("ME_COMPARE_POLISH_SCREENSHOTS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(2)
                .unwrap()
                .join("_build")
                .join("qa")
                .join("native-dialogs")
        });
    // The optional screenshot root may itself contain relative/dot components: the
    // folder is created below its canonical path, never below production source paths.
    qa_fixture::Folder::new(&root, &format!("{name}-"))
}

fn wait_until(condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        slint::platform::update_timers_and_animations();
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "Comparator UI timed out"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn identity_strip_colors_only_positive_verdicts_and_keeps_byte_scope_accessible() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(support::TestPlatform(native.clone()))).unwrap();
    let window = ComparatorWindow::new().unwrap();
    window.set_ui_font_family("monospace".into());
    window.set_status("The word identical in status is not proof".into());
    window.show().unwrap();
    for light in [false, true] {
        window.invoke_apply_palette(light);
        window.set_background_color(if light {
            slint::Color::from_rgb_u8(248, 248, 248)
        } else {
            slint::Color::from_rgb_u8(24, 28, 36)
        });
        window.set_foreground(if light {
            slint::Color::from_rgb_u8(24, 28, 36)
        } else {
            slint::Color::from_rgb_u8(240, 240, 240)
        });
        for (width, height, font_size) in [
            (320, 200, 12.0),
            (320, 200, 32.0),
            (1100, 740, 12.0),
            (1100, 740, 32.0),
        ] {
            window.set_ui_font_size(font_size);
            for (state, positive) in [(-1, false), (0, false), (1, true), (2, true), (3, false)] {
                window.set_identity_state(state);
                let name = format!("identity-{state}-light{light}-font{font_size}");
                let pixels = draw(&native, &window, width, height, &name);
                let result = find(
                    ItemRc::new_root(WindowInner::from_pub(window.window()).component()),
                    "Comparison result",
                )
                .expect("The current result must be accessible");
                assert!(result.is_visible());
                let rect = result.geometry();
                let origin = result.map_to_native_window(rect.origin);
                assert!(
                    rect.size.width >= width as f32 * 0.9
                        && rect.size.height >= 24.0
                        && origin.y + rect.size.height <= height as f32 + 0.5,
                    "Result outside {width}x{height}: {origin:?} {rect:?}"
                );
                let pixel = pixels[(origin.y + rect.size.height / 2.0) as usize * width as usize
                    + (origin.x + 2.0) as usize];
                let green = i16::from(pixel.g) > i16::from(pixel.r) + 20
                    && i16::from(pixel.g) > i16::from(pixel.b) + 10;
                assert_eq!(
                    green, positive,
                    "Identity state {state}, light={light}: {pixel:?}"
                );
                let value = result
                    .accessible_string_property(AccessibleStringProperty::Value)
                    .unwrap();
                if state == 1 {
                    assert!(
                        value.contains("file bytes") && value.contains("verified"),
                        "{value}"
                    );
                } else if state == 2 {
                    assert!(
                        value.contains("encoding")
                            && value.contains("BOM")
                            && value.contains("file bytes"),
                        "{value}"
                    );
                }
            }
        }
    }
    window.hide().unwrap();
}

#[test]
fn identical_text_result_is_green_and_cannot_survive_changed_inputs_or_retry() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(support::TestPlatform(native.clone()))).unwrap();
    let runtime = resident::TestRuntime::new(tokio::runtime::Runtime::new().unwrap());
    let manager = ComparatorWindows::new(midnight_compare_engine::Service::new(
        runtime.handle().clone(),
        runtime.spawner(),
    ));
    let directory = fixture_directory("compare-identical");
    let paths = [directory.join("left.txt"), directory.join("right.txt")];
    let text = "Český 世界 🐈\nSame text\n";
    std::fs::write(&paths[0], text).unwrap();
    let mut utf16 = vec![0xff, 0xfe];
    utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    std::fs::write(&paths[1], utf16).unwrap();
    let comparator_snapshot = midnight_core::FileComparatorSnapshot::default();
    let window = manager
        .open(
            FileCompareLaunch {
                sources: paths
                    .iter()
                    .cloned()
                    .map(FileCompareSource::Focused)
                    .collect(),
                disabled_plugins: Arc::from([]),
                comparators: comparator_snapshot.preferences.clone(),
                comparator_policy: comparator_snapshot.id,
            },
            ViewerAppearance {
                family: "monospace".into(),
                font_size: 14.0,
                foreground: [240, 240, 240, 255],
                background: [24, 28, 36, 255],
                selection: [60, 80, 120, 255],
                selection_text: [0; 4],
                accent: [100, 150, 220, 255],
            },
            slint::LogicalSize::new(1100.0, 740.0),
            Rc::new(|_, _| None),
        )
        .unwrap()
        .upgrade()
        .unwrap();
    wait_until(|| window.get_identity_state() == 2);
    for light in [false, true] {
        window.invoke_apply_palette(light);
        for (width, height) in [(320, 200), (1100, 740)] {
            let name = format!("identical-text-light{light}");
            let pixels = draw(&native, &window, width, height, &name);
            let result = find(
                ItemRc::new_root(WindowInner::from_pub(window.window()).component()),
                "Comparison result",
            )
            .expect("A successful comparison needs an accessible result");
            assert!(result.is_visible());
            let value = result
                .accessible_string_property(AccessibleStringProperty::Value)
                .unwrap();
            assert!(value.to_lowercase().contains("identical"), "{value}");
            assert!(
                value.contains("encoding") && value.contains("BOM"),
                "{value}"
            );
            let rect = result.geometry();
            assert!(rect.size.width >= width as f32 * 0.9 && rect.size.height >= 24.0);
            let origin = result.map_to_native_window(rect.origin);
            let x = (origin.x + 2.0) as usize;
            let y = (origin.y + rect.size.height / 2.0) as usize;
            let pixel = pixels[y * width as usize + x];
            assert!(
                i16::from(pixel.g) > i16::from(pixel.r) + 20
                    && i16::from(pixel.g) > i16::from(pixel.b) + 10,
                "Identical result must have a prominent green background: {pixel:?}"
            );
        }
    }

    std::fs::write(
        &paths[1],
        "Český 世界 🐈\nChanged input with different length\n",
    )
    .unwrap();
    window.invoke_seek(0.0);
    wait_until(|| window.get_choosing_files());
    assert!(
        window.get_choice_error(),
        "Changed source must invalidate the successful result"
    );
    window.invoke_compare_chosen_files();
    wait_until(|| window.get_identity_state() == 3);
    let pixels = draw(&native, &window, 1100, 740, "different-text-after-retry");
    let result = find(
        ItemRc::new_root(WindowInner::from_pub(window.window()).component()),
        "Comparison result",
    )
    .unwrap();
    let value = result
        .accessible_string_property(AccessibleStringProperty::Value)
        .unwrap();
    assert!(
        !value.to_lowercase().contains("identical"),
        "Old result survived retry: {value}"
    );
    let rect = result.geometry();
    let origin = result.map_to_native_window(rect.origin);
    let pixel =
        pixels[(origin.y + rect.size.height / 2.0) as usize * 1100 + (origin.x + 2.0) as usize];
    assert!(
        i16::from(pixel.g) <= i16::from(pixel.r) + 20
            || i16::from(pixel.g) <= i16::from(pixel.b) + 10,
        "Different inputs retained the old green result: {pixel:?}"
    );
    manager.close_all();
}

#[test]
fn file_choice_aligns_browse_with_cancel_across_scroll_and_resize() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(support::TestPlatform(native.clone()))).unwrap();
    let window = ComparatorWindow::new().unwrap();
    window.set_choosing_files(true);
    window.set_picker_available(true);
    window.show().unwrap();

    for (width, height, error) in [(760, 360, false), (320, 200, true), (1000, 700, false)] {
        window.set_choice_error(error);
        window.set_choice_message(if error {
            "long-unbroken-filename".repeat(32).into()
        } else {
            "".into()
        });
        draw(&native, &window, width, height, "file-choice-alignment");
        let root = ItemRc::new_root(WindowInner::from_pub(window.window()).component());
        // The form is centred at up to 760 px, with a 14 px scroll bar column.
        let margin = width.saturating_sub(760) as f32 / 2.0 + 14.0;
        for label in ["Browse for File A", "Browse for File B", "Cancel"] {
            let item = find(root.clone(), label).unwrap_or_else(|| panic!("missing {label}"));
            let rect = item.geometry();
            let position = item.map_to_native_window(rect.origin);
            let right = position.x + rect.size.width;
            if label != "Cancel" {
                let cancel = find(root.clone(), "Cancel").unwrap();
                let top = cancel.map_to_native_window(cancel.geometry().origin).y;
                assert!(
                    position.y + rect.height() <= top - 8.0,
                    "{label} crosses the viewport at {width}x{height}"
                );
            }
            assert!(
                (width as f32 - right - margin).abs() <= 0.5,
                "{label} ends at {right} in {width}x{height}, expected a {margin} px margin"
            );
        }
    }
}

#[test]
fn image_mode_buttons_select_and_preserve_acknowledged_composition_until_ready() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(support::TestPlatform(native.clone()))).unwrap();
    let window = ComparatorWindow::new().unwrap();
    let changes = Rc::new(RefCell::new(Vec::new()));
    let capture = changes.clone();
    window.on_change_mode(move |mode| capture.borrow_mut().push(mode));
    let image = |pixel: [u8; 4]| {
        slint::Image::from_rgba8_premultiplied(
            slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&pixel, 1, 1),
        )
    };
    window.set_image_mode(true);
    window.set_left_surface(image([255, 0, 0, 255]));
    window.set_right_surface(image([0, 0, 255, 255]));
    window.show().unwrap();

    for (width, height, font_size) in [(320, 200, 12.0), (1100, 740, 12.0), (1100, 740, 32.0)] {
        window.set_ui_font_size(font_size);
        window.set_mode(0);
        window.set_rendered_mode(0);
        window.set_amount(0.0);
        let name = format!("image-mode-buttons-font{font_size}-requested0-rendered0-initial");
        let _ = draw(&native, &window, width, height, &name);
        for (mode, label, pending, ready) in [
            (1, "Swipe", [[255, 0, 0], [0, 0, 255]], [[0, 0, 255]; 2]),
            (2, "Onion skin", [[0, 0, 255]; 2], [[255, 0, 0]; 2]),
            (
                0,
                "Side by side",
                [[255, 0, 0]; 2],
                [[255, 0, 0], [0, 0, 255]],
            ),
        ] {
            for name in [
                "Side by side",
                "Swipe",
                "Onion skin",
                "Fit",
                "Zoom out",
                "Zoom in",
                "Close",
            ] {
                let item = find(
                    ItemRc::new_root(WindowInner::from_pub(window.window()).component()),
                    name,
                )
                .unwrap_or_else(|| panic!("Missing image comparison button {name}"));
                assert_eq!(item.accessible_role(), AccessibleRole::Button, "{name}");
                assert!(
                    item.is_visible(),
                    "{name} must be visible without opening a menu"
                );
                let adapter: Rc<dyn slint::platform::WindowAdapter> = native.clone();
                assert!(
                    captions_fit(&item, &adapter),
                    "{name} cuts its caption at {width}x{height}, font {font_size}"
                );
                let rect = item.geometry();
                let origin = item.map_to_native_window(rect.origin);
                assert!(
                    origin.x >= 0.0
                        && origin.y >= 0.0
                        && origin.x + rect.size.width <= width as f32 + 0.5
                        && origin.y + rect.size.height <= height as f32 + 0.5,
                    "{name} outside {width}x{height}: {origin:?} {rect:?}"
                );
                if name == label {
                    let position = slint::LogicalPosition::new(
                        origin.x + rect.size.width / 2.0,
                        origin.y + rect.size.height / 2.0,
                    );
                    for event in [
                        WindowEvent::PointerMoved { position },
                        WindowEvent::PointerPressed {
                            position,
                            button: PointerEventButton::Left,
                        },
                        WindowEvent::PointerReleased {
                            position,
                            button: PointerEventButton::Left,
                        },
                    ] {
                        window.window().dispatch_event(event);
                    }
                }
            }
            assert_eq!(
                window.get_mode(),
                mode,
                "{label} must select its image mode"
            );
            assert!(
                window.get_content_focused(),
                "{label} must return focus to image gestures"
            );
            for (index, name) in ["Side by side", "Swipe", "Onion skin"]
                .into_iter()
                .enumerate()
            {
                let item = find(
                    ItemRc::new_root(WindowInner::from_pub(window.window()).component()),
                    name,
                )
                .unwrap();
                assert_eq!(
                    item.accessible_string_property(AccessibleStringProperty::Checked)
                        .as_deref(),
                    Some(if index == mode as usize {
                        "true"
                    } else {
                        "false"
                    }),
                    "Only {label} should be selected"
                );
            }
            for (acknowledged, expected) in [(false, pending), (true, ready)] {
                if acknowledged {
                    window.set_rendered_mode(mode);
                }
                let name = format!(
                    "image-mode-buttons-font{font_size}-requested{mode}-rendered{}-{}",
                    window.get_rendered_mode(),
                    if acknowledged { "ready" } else { "pending" }
                );
                let pixels = draw(&native, &window, width, height, &name);
                let root = ItemRc::new_root(WindowInner::from_pub(window.window()).component());
                // A hidden slider would still take width from the pan hint.
                for (slider_mode, slider) in [(1, "Swipe divider"), (2, "Right image opacity")] {
                    assert_eq!(
                        find(root.clone(), slider).is_some(),
                        mode == slider_mode,
                        "{label} must lay out only its own controls"
                    );
                }
                let canvas = find(root, "Compared file contents").unwrap();
                let rect = canvas.geometry();
                let origin = canvas.map_to_native_window(rect.origin);
                for (fraction, expected) in [0.25, 0.75].into_iter().zip(expected) {
                    let x = (origin.x + rect.size.width * fraction) as usize;
                    let y = (origin.y + rect.size.height * 0.5) as usize;
                    let actual = pixels[y * width as usize + x];
                    assert_eq!(
                        [actual.r, actual.g, actual.b],
                        expected,
                        "{label} acknowledged={acknowledged} at {width}x{height}"
                    );
                }
            }
        }
    }
    assert_eq!(*changes.borrow(), [1, 2, 0].repeat(3));
    window.hide().unwrap();
}

#[test]
fn swipe_slider_and_font_chooser_keep_following_shared_state_after_user_changes() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(support::TestPlatform(native.clone()))).unwrap();
    let window = ComparatorWindow::new().unwrap();
    let amounts = Rc::new(RefCell::new(Vec::new()));
    let record = amounts.clone();
    window.on_change_amount(move |value| record.borrow_mut().push(value));
    window.show().unwrap();
    let value = |label: &str| {
        find(
            ItemRc::new_root(WindowInner::from_pub(window.window()).component()),
            label,
        )
        .unwrap_or_else(|| panic!("Missing {label}"))
        .accessible_string_property(AccessibleStringProperty::Value)
        .unwrap()
    };
    window.set_image_mode(true);
    window.set_mode(1);
    draw(&native, &window, 1100, 740, "swipe-slider");
    find(
        ItemRc::new_root(WindowInner::from_pub(window.window()).component()),
        "Swipe divider",
    )
    .unwrap()
    .accessible_action(&AccessibilityAction::SetValue("0.3".into()));
    assert!((window.get_amount() - 0.3).abs() < 1e-6);
    assert_eq!(amounts.borrow().len(), 1);
    assert!((amounts.borrow()[0] - 0.3).abs() < 1e-6);
    // A canvas drag or the backend later moves the divider; the thumb must follow it.
    window.set_amount(0.8);
    draw(&native, &window, 1100, 740, "swipe-slider-moved");
    let thumb: f32 = value("Swipe divider").parse().unwrap();
    assert!((thumb - 0.8).abs() < 1e-6, "slider thumb stayed at {thumb}");

    window.set_image_mode(false);
    window.set_font_families(slint::ModelRc::new(slint::VecModel::from(vec![
        slint::SharedString::from("System monospace"),
        "Alpha Mono".into(),
        "Beta Mono".into(),
    ])));
    window.set_fonts_ready(true);
    window.set_font_index(1);
    draw(&native, &window, 1100, 740, "font-chooser");
    assert_eq!(value("Text comparison font"), "Alpha Mono");
    // The replaced model must not detach the chooser from later backend selections.
    window.set_font_index(2);
    draw(&native, &window, 1100, 740, "font-chooser-reselected");
    assert_eq!(value("Text comparison font"), "Beta Mono");
    window.hide().unwrap();
}

#[test]
fn hidden_find_bar_adds_no_layout_gap_to_image_comparison() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(support::TestPlatform(native.clone()))).unwrap();
    let window = ComparatorWindow::new().unwrap();
    window.set_ui_font_size(14.0);
    window.set_left_name("left.png".into());
    window.set_right_name("right.png".into());
    window.set_image_mode(true);
    window.show().unwrap();
    for search_visible in [false, true] {
        window.set_search_visible(search_visible);
        draw(&native, &window, 1000, 700, "image-no-hidden-find-spacing");
        let root = ItemRc::new_root(WindowInner::from_pub(window.window()).component());
        let header = find(root.clone(), "left.png")
            .unwrap()
            .geometry()
            .size
            .height;
        let modes = find(root.clone(), "Side by side")
            .unwrap()
            .geometry()
            .size
            .height;
        let controls = find(root.clone(), "Fit").unwrap().geometry().size.height;
        let result = find(root, "Comparison result")
            .unwrap()
            .geometry()
            .size
            .height;
        // Five visible rows (paths, modes, controls, canvas, verdict) have four 5 px
        // gaps and 6 px outer padding. A hidden Find row must add no sixth item.
        let expected = 700.0 - 12.0 - 4.0 * 5.0 - header - modes - controls - result;
        assert!(
            (window.get_content_height() - expected).abs() < 1.0,
            "canvas {} vs visible-row budget {expected}; header {header}, modes {modes}, controls {controls}, result {result}",
            window.get_content_height()
        );
    }
    window.hide().unwrap();
}

#[test]
fn comparison_actions_fit_small_window_and_do_not_expand_across_normal_window() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(support::TestPlatform(native.clone()))).unwrap();
    let window = ComparatorWindow::new().unwrap();
    let changes = Rc::new(RefCell::new(Vec::new()));
    let capture = changes.clone();
    window.on_difference(move |backwards| capture.borrow_mut().push(backwards));
    window.set_identity_state(3);
    window.set_has_previous_difference(true);
    window.set_has_next_difference(true);
    window.show().unwrap();
    for light in [false, true] {
        window.invoke_apply_palette(light);
        window.set_background_color(if light {
            slint::Color::from_rgb_u8(248, 248, 248)
        } else {
            slint::Color::from_rgb_u8(24, 28, 36)
        });
        window.set_foreground(if light {
            slint::Color::from_rgb_u8(24, 28, 36)
        } else {
            slint::Color::from_rgb_u8(240, 240, 240)
        });
        for (width, height, font_size, short) in [
            (320, 200, 12.0, true),
            (500, 300, 12.0, false),
            (500, 300, 32.0, true),
            (1100, 740, 12.0, false),
        ] {
            window.set_ui_font_size(font_size);
            let name = if light { "text-light" } else { "text-dark" };
            draw(
                &native,
                &window,
                width,
                height,
                &format!("{name}-{font_size}"),
            );
            let adapter: Rc<dyn slint::platform::WindowAdapter> = native.clone();
            let (previous, next) = if short {
                ("‹ Difference", "Difference ›")
            } else {
                ("Previous difference", "Next difference")
            };
            for label in [
                previous,
                next,
                "Compare bytes (hex)",
                "Find",
                "Text comparison font",
                "Text comparison font size",
                "Highlight syntax",
                "Show line endings",
            ] {
                let item = find(
                    ItemRc::new_root(WindowInner::from_pub(window.window()).component()),
                    label,
                )
                .unwrap_or_else(|| panic!("Missing {label}"));
                assert!(item.is_visible(), "{label} hidden at {width}x{height}");
                if item.accessible_role() == AccessibleRole::Button {
                    assert!(captions_fit(&item, &adapter), "{label} clipped at {width}");
                }
                let rect = item.geometry();
                let origin = item.map_to_native_window(rect.origin);
                assert!(
                    origin.x >= 0.0
                        && origin.y >= 0.0
                        && origin.x + rect.size.width <= width as f32 + 0.5
                        && origin.y + rect.size.height <= height as f32 + 0.5,
                    "{label} outside {width}x{height}: {origin:?} {rect:?}"
                );
                if width > 500 {
                    assert!(
                        rect.size.width < 230.0,
                        "{label} should fit its caption, not expand across the toolbar: {rect:?}"
                    );
                }
                if label != previous && label != next {
                    continue;
                }
                let position = slint::LogicalPosition::new(
                    origin.x + rect.size.width / 2.0,
                    origin.y + rect.size.height / 2.0,
                );
                for event in [
                    WindowEvent::PointerMoved { position },
                    WindowEvent::PointerPressed {
                        position,
                        button: PointerEventButton::Left,
                    },
                    WindowEvent::PointerReleased {
                        position,
                        button: PointerEventButton::Left,
                    },
                ] {
                    window.window().dispatch_event(event);
                }
            }
        }
    }
    assert_eq!(*changes.borrow(), [true, false].repeat(8));
    window.hide().unwrap();
}

#[test]
fn comparator_appearance_grows_ui_controls_for_large_selected_font() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(support::TestPlatform(native.clone()))).unwrap();
    let runtime = resident::TestRuntime::new(tokio::runtime::Runtime::new().unwrap());
    let manager = ComparatorWindows::new(midnight_compare_engine::Service::new(
        runtime.handle().clone(),
        runtime.spawner(),
    ));
    let directory = fixture_directory("compare-font");
    let paths = [directory.join("left.txt"), directory.join("right.txt")];
    std::fs::write(&paths[0], "Shared text\nEarlier value\nČeský 世界\n").unwrap();
    std::fs::write(&paths[1], "Shared text\nUpdated value\nČeský 世界\n").unwrap();
    let comparator_snapshot = midnight_core::FileComparatorSnapshot::default();
    let window = manager
        .open(
            FileCompareLaunch {
                sources: paths.into_iter().map(FileCompareSource::Focused).collect(),
                disabled_plugins: Arc::from([]),
                comparators: comparator_snapshot.preferences.clone(),
                comparator_policy: comparator_snapshot.id,
            },
            ViewerAppearance {
                family: "sans-serif".into(),
                font_size: 32.0,
                foreground: [240, 240, 240, 255],
                background: [24, 28, 36, 255],
                selection: [60, 80, 120, 255],
                selection_text: [0; 4],
                accent: [100, 150, 220, 255],
            },
            slint::LogicalSize::new(1100.0, 740.0),
            Rc::new(|_, _| None),
        )
        .unwrap()
        .upgrade()
        .unwrap();
    let _ = draw(&native, &window, 1100, 740, "text-large-font");
    let item = find(
        ItemRc::new_root(WindowInner::from_pub(window.window()).component()),
        "Next difference",
    )
    .unwrap();
    assert!(
        item.geometry().size.height >= 40.0,
        "Selected UI font needs a taller button: {:?}",
        item.geometry()
    );
    manager.close_all();
}

#[test]
fn app_themed_slider_paints_selected_accent_and_preserves_native_pointer_and_keys() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(support::TestPlatform(native.clone()))).unwrap();
    let window = ComparatorWindow::new().unwrap();
    window.set_image_mode(true);
    window.set_mode(1);
    window.set_rendered_mode(1);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let captured = changes.clone();
    window.on_change_amount(move |amount| captured.borrow_mut().push(amount));
    window.show().unwrap();
    for (theme, expected) in [
        (2, [69, 69, 69]),
        (8, [165, 230, 90]),
        (21, [191, 255, 255]),
    ] {
        window.invoke_apply_tool_theme(theme, 0, "Segoe UI".into(), 18, 32);
        let pixels = draw(
            &native,
            &window,
            1100,
            740,
            &format!("themed-slider-accent-theme{theme}"),
        );
        let slider = find(
            ItemRc::new_root(WindowInner::from_pub(window.window()).component()),
            "Swipe divider",
        )
        .unwrap();
        let rect = slider.geometry();
        let origin = slider.map_to_native_window(rect.origin);
        assert!(rect.size.width > 40.0 && rect.size.height >= 20.0);
        let accent = window.get_accent().to_argb_u8();
        assert_eq!([accent.red, accent.green, accent.blue], expected);
        let count = (origin.y.ceil() as usize..(origin.y + rect.size.height).floor() as usize)
            .flat_map(|y| {
                (origin.x.ceil() as usize..(origin.x + rect.size.width).floor() as usize)
                    .map(move |x| y * 1100 + x)
            })
            .filter(|&index| {
                pixels.get(index).is_some_and(|pixel| {
                    pixel.r == accent.red && pixel.g == accent.green && pixel.b == accent.blue
                })
            })
            .count();
        assert!(count >= 8, "the actual slider face must use the app accent");
    }
    let slider = find(
        ItemRc::new_root(WindowInner::from_pub(window.window()).component()),
        "Swipe divider",
    )
    .unwrap();
    let rect = slider.geometry();
    let origin = slider.map_to_native_window(rect.origin);
    let position = slint::LogicalPosition::new(
        origin.x + rect.size.width - 1.0,
        origin.y + rect.size.height / 2.0,
    );
    // Pinned Fluent uses a 20px thumb. Drag it to the edge: an interior
    // track click maps x / full width and does not select the exact maximum.
    let thumb = slint::LogicalPosition::new(
        origin.x + 10.0 + (rect.size.width - 20.0) * window.get_amount(),
        position.y,
    );
    let before_pointer = changes.borrow().len();
    for event in [
        WindowEvent::PointerMoved { position: thumb },
        WindowEvent::PointerPressed {
            position: thumb,
            button: PointerEventButton::Left,
        },
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        },
    ] {
        window.window().dispatch_event(event);
    }
    assert_eq!(changes.borrow().len(), before_pointer + 1);
    assert_eq!(changes.borrow().last().copied(), Some(1.0));
    let before = changes.borrow().len();
    let home: slint::SharedString = slint::platform::Key::Home.into();
    window
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: home.clone() });
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text: home });
    assert_eq!(changes.borrow().len(), before + 1);
    assert_eq!(changes.borrow().last().copied(), Some(0.0));
    window.hide().unwrap();
}

/// Whether every value editor below `item` shows its whole value: an editor's text
/// wider than the clipping viewport around it is cut off ("1" of 14).
fn editors_fit(item: &ItemRc) -> Result<(), String> {
    use slint::private_unstable_api::re_exports::TextInput;
    let mut pending = vec![(item.clone(), None::<ItemRc>)];
    while let Some((item, parent)) = pending.pop() {
        if item.downcast::<TextInput>().is_some()
            && let Some(viewport) = &parent
        {
            let text = item.geometry().size.width;
            let room = viewport.geometry().size.width;
            if text > room - 1.0 + 0.01 {
                return Err(format!("the value needs {text} px of a {room} px field"));
            }
        }
        let mut child = item.first_child();
        while let Some(next) = child {
            child = next.next_sibling();
            pending.push((next, Some(item.clone())));
        }
    }
    Ok(())
}

#[test]
fn the_font_size_field_shows_its_widest_value_at_every_interface_size() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(support::TestPlatform(native.clone()))).unwrap();
    let window = ComparatorWindow::new().unwrap();
    window.set_identity_state(3);
    window.set_text_font_size(48);
    window.show().unwrap();
    for size in [12.0, 15.0, 20.0, 32.0] {
        window.set_ui_font_size(size);
        let _ = draw(
            &native,
            &window,
            1100,
            740,
            &format!("font-size-field-{size}"),
        );
        let field = find(
            ItemRc::new_root(WindowInner::from_pub(window.window()).component()),
            "Text comparison font size",
        )
        .expect("the Size field");
        if let Err(error) = editors_fit(&field) {
            panic!("at a {size} px interface: {error}");
        }
    }
    window.hide().unwrap();
}

/// A text comparison window with a red accent, the vertical bar's thumb a tenth of the
/// text and the horizontal bar's share `horizontal`, as a frame with a wide line sets it.
fn text_window(native: &Rc<MinimalSoftwareWindow>, horizontal: f32) -> ComparatorWindow {
    slint::platform::set_platform(Box::new(support::TestPlatform(native.clone()))).unwrap();
    let window = ComparatorWindow::new().unwrap();
    window.set_identity_state(3);
    window.set_text_view(true);
    window.set_vertical_extent(0.1);
    window.set_horizontal_extent(horizontal);
    window.set_accent(slint::Color::from_rgb_u8(255, 0, 0));
    window.show().unwrap();
    window
}

/// Whether the horizontal bar's thumb (at the start of its row, below the text) is painted.
fn horizontal_thumb_shown(
    window: &ComparatorWindow,
    pixels: &[slint::Rgb8Pixel],
    width: u32,
) -> bool {
    let x = (window.get_content_left() + 6.0) as usize;
    let y = (window.get_content_top() + window.get_content_height() + 4.0 + 7.0) as usize;
    let pixel = pixels[y * width as usize + x];
    pixel.r > 200 && pixel.g < 60 && pixel.b < 60
}

/// Text and bytes keep the horizontal bar's row, as the viewer does: the bar coming or
/// going never changes the text's height, which would repaint the text at a new size and
/// end a drag of the vertical bar under way.
#[test]
fn the_horizontal_bar_keeps_its_row_so_it_never_resizes_the_text_or_ends_a_drag() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let window = text_window(&native, 1.0);
    let seeks = Rc::new(RefCell::new(Vec::new()));
    let capture = seeks.clone();
    window.on_seek(move |value| capture.borrow_mut().push(value));
    let pixels = draw(&native, &window, 900, 600, "horizontal-bar-hidden");
    assert!(!horizontal_thumb_shown(&window, &pixels, 900));
    let height = window.get_content_height();
    // The vertical bar's track, beside the text below its thumb: a press there starts a
    // drag and seeks.
    let x = window.get_content_left() + window.get_content_width() + 4.0 + 7.0;
    let at = |y: f32| slint::LogicalPosition::new(x, window.get_content_top() + y);
    let mut y = height * 0.6;
    window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position: at(y) });
    window.window().dispatch_event(WindowEvent::PointerPressed {
        position: at(y),
        button: PointerEventButton::Left,
    });
    assert_eq!(seeks.borrow().len(), 1, "the press seeks");
    for horizontal in [0.5, 1.0, 0.5] {
        window.set_horizontal_extent(horizontal);
        let pixels = draw(&native, &window, 900, 600, "horizontal-bar-toggled");
        let seeks_before = seeks.borrow().len();
        y += 10.0;
        window
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position: at(y) });
        assert_eq!(
            seeks.borrow().len(),
            seeks_before + 1,
            "the drag goes on with the horizontal bar at a share of {horizontal}"
        );
        assert_eq!(
            horizontal_thumb_shown(&window, &pixels, 900),
            horizontal < 1.0,
            "the horizontal bar at a share of {horizontal}"
        );
        assert_eq!(
            window.get_content_height(),
            height,
            "the text's height with the horizontal bar at a share of {horizontal}"
        );
    }
    window
        .window()
        .dispatch_event(WindowEvent::PointerReleased {
            position: at(y),
            button: PointerEventButton::Left,
        });
    window.hide().unwrap();
}

/// At the smallest window and in a short one, with a 32 px interface font, the shown
/// horizontal bar lies between the text and the result row, inside the window, and the
/// text keeps rows of its own.
#[test]
fn the_horizontal_bar_fits_a_small_window_with_a_large_interface_font() {
    let native = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let window = text_window(&native, 0.5);
    window.set_ui_font_size(32.0);
    window.set_status("Difference 1 of 3".into());
    for (width, height) in [(320, 200), (640, 240), (1100, 740)] {
        let pixels = draw(&native, &window, width, height, "horizontal-bar-large-font");
        let text = window.get_content_height();
        assert!(
            text >= 30.0,
            "the text at {width}x{height} is {text} px high"
        );
        assert!(
            horizontal_thumb_shown(&window, &pixels, width),
            "the horizontal bar at {width}x{height}"
        );
        let bar_bottom = window.get_content_top() + text + 4.0 + 14.0;
        let result = find(
            ItemRc::new_root(WindowInner::from_pub(window.window()).component()),
            "Comparison result",
        )
        .expect("the result row");
        let rect = result.geometry();
        let origin = result.map_to_native_window(rect.origin);
        assert!(
            bar_bottom <= origin.y + 0.5 && origin.y + rect.size.height <= height as f32 + 0.5,
            "at {width}x{height} the bar ends at {bar_bottom}, the result row is {origin:?} {rect:?}"
        );
    }
    window.hide().unwrap();
}
