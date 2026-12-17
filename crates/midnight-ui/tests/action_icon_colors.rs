//! Action glyphs share one style in every palette: a monochrome glyph tinted with the
//! theme's dimmed foreground, subdued but recognizable when disabled.
#[path = "support/toolbar.rs"]
mod toolbar;
use crate::support::ui;

use i_slint_core::{
    item_tree::ItemRc,
    items::{AccessibleRole, ImageItem},
};
use midnight_core::PreferenceTheme;
use midnight_ui::{ActionIcons, NavigationChoiceRow, Theme};
use slint::{Color, ComponentHandle, ModelRc, VecModel, platform::WindowEvent};

fn visible_image(item: ItemRc) -> Option<ItemRc> {
    if item.is_visible() && item.downcast::<ImageItem>().is_some() {
        return Some(item);
    }
    let mut child = item.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        if let Some(found) = visible_image(item) {
            return Some(found);
        }
    }
    None
}

fn icon_pixels(test: &ui::TestUi, label: &str, role: AccessibleRole) -> Vec<slint::Rgb8Pixel> {
    let control = ui::root_item(&test.window, label, role);
    let icon = visible_image(control).expect("command icon");
    let rect = icon.geometry();
    let origin = icon.map_to_native_window(rect.origin);
    let scale = test.window.window().scale_factor();
    let [x0, y0, x1, y1] = [
        origin.x,
        origin.y,
        origin.x + rect.width(),
        origin.y + rect.height(),
    ]
    .map(|edge| (edge * scale).round() as usize);
    let mut pixels = Vec::new();
    for y in y0..y1 {
        let row = y * test.width;
        pixels.extend_from_slice(&test.pixels[row + x0..row + x1]);
    }
    pixels
}

fn channels(pixel: slint::Rgb8Pixel) -> [f32; 3] {
    [pixel.r, pixel.g, pixel.b].map(f32::from)
}

fn background(pixels: &[slint::Rgb8Pixel]) -> [f32; 3] {
    let mut counts = std::collections::HashMap::new();
    for pixel in pixels {
        *counts.entry((pixel.r, pixel.g, pixel.b)).or_insert(0) += 1;
    }
    let (&(r, g, b), _) = counts.iter().max_by_key(|(_, count)| **count).unwrap();
    [r, g, b].map(f32::from)
}

/// Every pixel is a blend of the background and the tint (anti-aliased edges included),
/// and the glyph's strokes reach the tint itself: no accent color survives.
fn assert_tinted(pixels: &[slint::Rgb8Pixel], tint: Color, case: &str) {
    let background = background(pixels);
    let tint = [tint.red(), tint.green(), tint.blue()].map(f32::from);
    let span: [f32; 3] = std::array::from_fn(|i| tint[i] - background[i]);
    let length = span.iter().map(|value| value * value).sum::<f32>();
    let mut at_tint = 0;
    for pixel in pixels {
        let pixel = channels(*pixel);
        let t = if length > 0.0 {
            ((0..3)
                .map(|i| (pixel[i] - background[i]) * span[i])
                .sum::<f32>()
                / length)
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let off = (0..3)
            .map(|i| (pixel[i] - (background[i] + t * span[i])).abs())
            .fold(0.0, f32::max);
        assert!(
            off <= 40.0,
            "{case}: {pixel:?} is neither the background {background:?} nor the tint {tint:?}"
        );
        if (0..3).all(|i| (pixel[i] - tint[i]).abs() <= 32.0) {
            at_tint += 1;
        }
    }
    assert!(at_tint >= 2, "{case}: no stroke reaches the tint {tint:?}");
}

/// Compare the same strokes against their rendered backgrounds. Well-defined parts of
/// the enabled outline must still be discernible when disabled, at a lower contrast.
fn assert_subdued(enabled: &[slint::Rgb8Pixel], disabled: &[slint::Rgb8Pixel], case: &str) {
    fn strengths(pixels: &[slint::Rgb8Pixel]) -> Vec<f32> {
        let bg = background(pixels);
        pixels
            .iter()
            .map(|pixel| {
                let rgb = channels(*pixel);
                (0..3).map(|i| (rgb[i] - bg[i]).abs()).fold(0.0, f32::max)
            })
            .collect()
    }
    let on = strengths(enabled);
    let off = strengths(disabled);
    assert_eq!(on.len(), off.len(), "{case}: disabled glyph size");
    let peak = on.iter().copied().fold(0.0, f32::max);
    let dimmed = off.iter().copied().fold(0.0, f32::max);
    assert!(
        dimmed <= 0.58 * peak,
        "{case}: enabled {peak}, disabled {dimmed}"
    );
    let mut strokes = 0;
    for (a, b) in on.into_iter().zip(off) {
        if a <= 1.0 {
            assert!(b <= 2.0, "{case}: disabling added ink outside the outline");
        } else if a >= 0.5 * peak {
            assert!(
                b >= 16.0,
                "{case}: disabled stroke disappeared ({a} -> {b})"
            );
            strokes += 1;
        }
    }
    assert!(strokes >= 2, "{case}: missing outline");
}

#[test]
fn action_glyphs_share_the_dimmed_theme_tint_and_ignore_native_artwork() {
    let mut test = ui::TestUi::new();
    test.window.set_left_native_filesystem(true);
    for theme in PreferenceTheme::ALL {
        test.window.set_theme_index(theme.index());
        toolbar::reveal(&mut test, "Checksums", AccessibleRole::Button);
        test.draw();
        let palette = test.window.global::<Theme>();
        let enabled = palette.get_secondary_text();
        let pixels = icon_pixels(&test, "Checksums", AccessibleRole::Button);
        assert_tinted(&pixels, enabled, &format!("Checksums, {theme:?}"));
        // Checksums also verifies a manifest without a selection; its availability
        // follows the active filesystem, not whether a file is selected.
        test.window.set_left_native_filesystem(false);
        test.draw();
        let muted = icon_pixels(&test, "Checksums", AccessibleRole::Button);
        assert_subdued(&pixels, &muted, &format!("Checksums, {theme:?}"));
        test.window.set_left_native_filesystem(true);
        test.draw();
        assert!(
            icon_pixels(&test, "Checksums", AccessibleRole::Button) == pixels,
            "{theme:?}: re-enabling did not restore the original glyph"
        );
    }
    // Host artwork, colored here, never replaces the shared glyph of an action.
    test.window.set_action_icons(ActionIcons {
        folder_sizes: slint::Image::from_rgb8(slint::SharedPixelBuffer::clone_from_slice(
            &[251, 7, 13],
            1,
            1,
        )),
        ..Default::default()
    });
    toolbar::reveal(&mut test, "Folder sizes", AccessibleRole::Button);
    test.draw();
    let pixels = icon_pixels(&test, "Folder sizes", AccessibleRole::Button);
    assert!(
        !pixels.iter().any(|p| p.r > 200 && p.g < 60 && p.b < 60),
        "native artwork stays out of the action glyph"
    );
    let tint = test.window.global::<Theme>().get_secondary_text();
    assert_tinted(&pixels, tint, "Folder sizes with native artwork");
}

const HISTORY_GLYPHS: [(&str, AccessibleRole); 4] = [
    ("Back (Alt+Left)", AccessibleRole::Button),
    ("Back (Alt+Left) history", AccessibleRole::Combobox),
    ("Forward (Alt+Right)", AccessibleRole::Button),
    ("Forward (Alt+Right) history", AccessibleRole::Combobox),
];

#[test]
fn both_halves_of_each_history_button_dim_when_its_history_is_empty() {
    let mut test = ui::TestUi::new();
    let history = ModelRc::new(VecModel::from(vec![NavigationChoiceRow {
        identity: "folder".into(),
        label: "Folder".into(),
        ..Default::default()
    }]));
    for scale in [1.0, 1.25, 1.5, 2.25] {
        set_scale(&test, scale);
        for theme in [PreferenceTheme::Blue, PreferenceTheme::Light] {
            test.window.set_theme_index(theme.index());
            test.window.set_left_back_history(Default::default());
            test.window.set_left_forward_history(Default::default());
            test.draw();
            let disabled = HISTORY_GLYPHS.map(|(label, role)| icon_pixels(&test, label, role));
            test.window.set_left_back_history(history.clone());
            test.window.set_left_forward_history(history.clone());
            test.draw();
            for ((label, role), pixels) in HISTORY_GLYPHS.into_iter().zip(disabled) {
                assert_subdued(
                    &icon_pixels(&test, label, role),
                    &pixels,
                    &format!("{label}, {theme:?}, {scale}"),
                );
            }
        }
    }
}

fn set_scale(test: &ui::TestUi, scale: f32) {
    test.window
        .window()
        .dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: scale,
        });
    test.window.window().dispatch_event(WindowEvent::Resized {
        size: slint::LogicalSize::new(test.width as f32 / scale, test.height as f32 / scale),
    });
}

#[test]
fn toolbar_glyphs_land_on_device_pixels_at_fractional_scales() {
    let test = ui::TestUi::new();
    for scale in [1.25, 1.5, 2.25] {
        set_scale(&test, scale);
        ui::settle_layout(test.window.window());
        for (label, role) in HISTORY_GLYPHS
            .into_iter()
            .chain([("Checksums", AccessibleRole::Button)])
        {
            let icon =
                visible_image(ui::root_item(&test.window, label, role)).expect("toolbar glyph");
            let rect = icon.geometry();
            let origin = icon.map_to_native_window(rect.origin);
            for v in [origin.x, origin.y, rect.width(), rect.height()] {
                let physical = v * scale;
                assert!(
                    (physical.round() - physical).abs() <= 0.02,
                    "{label} at {scale}: {origin:?} {rect:?} lands at {physical} device px"
                );
            }
        }
    }
}
