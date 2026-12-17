//! Every image in the main window, in Options, in Jobs and in the footers that show their
//! actions' glyphs alone (Jobs, Find, the Find Log, Checksums) is drawn texel for pixel at fractional scales: each
//! box is a whole number of device pixels, and host artwork (the platform's action,
//! location and user command icons) is drawn as a bitmap of exactly its box's size, so
//! the renderer never shrinks or stretches it. The renderers place an image's origin on
//! the device pixel grid themselves (FemtoVG's `pixel_align_origin`, the software
//! renderer's rounded target), so only sizes are checked here.
use crate::support::ui;

use i_slint_core::{
    accessibility::AccessibleStringProperty,
    graphics::ImageInner,
    item_tree::{ItemRc, ParentItemTraversalMode},
    items::{ClippedImage, ImageItem, Opacity},
    window::{WindowInner, WindowKind},
};
use midnight_core::*;
use midnight_ui::{
    LocationRole, LocationRow, Presenter, UserCommandRow, icon_view, install, refresh,
};
use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel,
    platform::{WindowAdapter, WindowEvent},
};
use std::{cell::RefCell, rc::Rc, sync::Arc};

/// Every visible image item with a source, and whether that source is a bitmap (an SVG
/// glyph is rasterized at its box's size).
fn images(item: ItemRc, found: &mut Vec<(ItemRc, bool)>) {
    if !item.is_visible() {
        return;
    }
    // A fully transparent layer draws nothing: `WrappingCheckBox` keeps the stock check
    // box under its own mark, at opacity 0, for its keyboard and accessibility.
    if let Some(layer) = item.downcast::<Opacity>()
        && layer.as_pin_ref().opacity() <= 0.0
    {
        return;
    }
    if let Some(source) = source(&item) {
        let inner: &ImageInner = (&source).into();
        match inner {
            ImageInner::None => {}
            ImageInner::Svg(_) => found.push((item.clone(), false)),
            _ => found.push((item.clone(), true)),
        }
    }
    let mut child = item.first_child();
    while let Some(next) = child {
        child = next.next_sibling();
        images(next, found);
    }
}

fn source(item: &ItemRc) -> Option<Image> {
    if let Some(image) = item.downcast::<ImageItem>() {
        return Some(image.as_pin_ref().source());
    }
    item.downcast::<ClippedImage>()
        .map(|image| image.as_pin_ref().source())
}

/// The nearest labelled ancestor, to name an image in a failure.
fn owner(item: &ItemRc) -> String {
    let mut at = item.parent_item(ParentItemTraversalMode::StopAtPopups);
    while let Some(parent) = at {
        if let Some(label) = parent.accessible_string_property(AccessibleStringProperty::Label)
            && !label.is_empty()
        {
            return format!("{:?} {label}", parent.accessible_role());
        }
        at = parent.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
    "the window".into()
}

/// The images under `root` whose box is not whole device pixels at `scale`, or whose
/// bitmap is not its box's size; and how many bitmaps were drawn.
fn misdrawn(root: ItemRc, scale: f32, case: &str) -> (Vec<String>, usize) {
    let mut found = Vec::new();
    images(root, &mut found);
    let mut failures = Vec::new();
    let mut bitmaps = 0;
    for (item, bitmap) in &found {
        let size = item.geometry().size * scale;
        let source = source(item).unwrap().size();
        let resampled = *bitmap
            && (source.width as f32 != size.width.round()
                || source.height as f32 != size.height.round());
        bitmaps += usize::from(*bitmap);
        if !whole(size.width) || !whole(size.height) || resampled {
            failures.push(format!(
                "{case}: {} drew {}x{} {} in a {:.2}x{:.2} px box",
                owner(item),
                source.width,
                source.height,
                if *bitmap { "bitmap" } else { "glyph" },
                size.width,
                size.height,
            ));
        }
    }
    (failures, bitmaps)
}

/// The labels of the elements that draw the images under `root`.
fn image_owners(root: ItemRc) -> Vec<String> {
    let mut found = Vec::new();
    images(root, &mut found);
    found.iter().map(|(item, _)| owner(item)).collect()
}

fn whole(value: f32) -> bool {
    (value - value.round()).abs() <= 0.02
}

fn square(edge: u32) -> Image {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(edge, edge);
    buffer
        .make_mut_slice()
        .fill(Rgba8Pixel::new(0, 255, 0, 255));
    Image::from_rgba8_premultiplied(buffer)
}

fn artwork(edge: u16) -> Arc<IconPixels> {
    let edge = u32::from(edge);
    Arc::new(IconPixels::new(edge, edge, vec![255; (edge * edge * 4) as usize]).unwrap())
}

#[test]
fn every_image_box_is_whole_device_pixels_and_host_artwork_is_drawn_at_its_size() {
    let mut test = ui::TestUi::new();
    let path = std::env::current_dir().unwrap();
    let presenter = Rc::new(RefCell::new(Presenter::new(path.clone(), path)));
    presenter
        .borrow_mut()
        .apply(Event::PreferencesLoaded(Ok(Box::new(
            AcceptedPreferences {
                preferences: UserPreferences::default(),
                comparators: Default::default(),
            },
        ))));
    let send: Rc<dyn Fn(Command) -> bool> = Rc::new(|_| true);
    install(&test.window, presenter.clone(), send.clone());
    let mut failures = Vec::new();
    let mut bitmaps = 0;
    for density in [0, 1] {
        for scale in [1.1f32, 1.25, 1.5, 1.75, 2.25] {
            test.window
                .window()
                .dispatch_event(WindowEvent::ScaleFactorChanged {
                    scale_factor: scale,
                });
            let (width, height) = (1340.0f32, 820.0f32);
            let physical = (
                (width * scale).round() as usize,
                (height * scale).round() as usize,
            );
            test.native.set_size(slint::PhysicalSize::new(
                physical.0 as u32,
                physical.1 as u32,
            ));
            test.window.window().dispatch_event(WindowEvent::Resized {
                size: slint::LogicalSize::new(width, height),
            });
            (test.width, test.height) = physical;
            test.pixels
                .resize(physical.0 * physical.1, slint::Rgb8Pixel::default());
            refresh(&test.window, &presenter.borrow());
            test.window.invoke_apply_preferences(0, density);
            test.native.request_redraw();
            test.draw();

            // The platform's artwork for every action at every edge the host asks for,
            // and a drive and a user command with artwork of their own.
            let view = icon_view(&test.window);
            presenter.borrow_mut().sync_icon_view(view, &*send);
            for action in ActionIcon::ALL {
                let key = IconKey::action(action);
                for edge in view.edges.of(key.kind) {
                    presenter.borrow_mut().apply(Event::IconLoaded {
                        key: key.clone().sized(edge),
                        pixels: artwork(edge),
                    });
                }
            }
            refresh(&test.window, &presenter.borrow());
            test.window.invoke_apply_preferences(0, density);
            let drives = ModelRc::new(VecModel::from(vec![LocationRow {
                identity: "drive".into(),
                kind: LocationRole::Drive,
                label: "C:".into(),
                compact_label: "C".into(),
                is_drive: true,
                icon: square(u32::from(view.edges.location)),
                ..Default::default()
            }]));
            test.window.set_left_locations(drives.clone());
            test.window.set_right_locations(drives);
            test.window
                .set_user_commands(ModelRc::new(VecModel::from(vec![UserCommandRow {
                    identity: "command".into(),
                    revision: "1".into(),
                    name: "Custom command".into(),
                    enabled: true,
                    icon: square(u32::from(view.edges.action)),
                    ..Default::default()
                }])));
            test.native.request_redraw();
            test.draw();

            let root = WindowInner::from_pub(test.window.window()).component();
            // The toolbar's View image from clipboard (0.8.0) is among the images measured.
            assert!(
                image_owners(ItemRc::new_root(root.clone()))
                    .iter()
                    .any(|owner| owner.ends_with("View image from clipboard")),
                "density {density} at {scale}: the clipboard button's glyph was drawn"
            );
            let (misdrawn, drawn) = misdrawn(
                ItemRc::new_root(root),
                scale,
                &format!("density {density} at {scale}"),
            );
            failures.extend(misdrawn);
            bitmaps += drawn;
        }
    }
    assert!(bitmaps >= 80, "host artwork was drawn ({bitmaps} bitmaps)");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Jobs is a window of its own: its rows' icons are the host's action artwork, made at
/// the largest action box (`icon_view`'s `action` edge, 32 px at the scale).
#[test]
fn jobs_icons_are_drawn_at_their_box_size_at_every_scale() {
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(crate::support::modeless::Windows(windows.clone())))
        .unwrap();
    let window = midnight_ui::JobsWindow::new().unwrap();
    midnight_ui::preview_fit::install_icons(&window);
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    let mut failures = Vec::new();
    let mut bitmaps = 0;
    for scale in [1.1f32, 1.25, 1.5, 1.75, 2.25] {
        let edge = (32.0 * scale).round() as u32;
        window.set_rows(ModelRc::new(VecModel::from(
            (0..3)
                .map(|index| midnight_ui::OperationRow {
                    identity: format!("job-{index}").into(),
                    title: format!("Copy {index}").into(),
                    kind: index,
                    icon: square(edge),
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        )));
        native
            .window()
            .dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        let (width, height) = (
            (820.0 * scale).round() as u32,
            (500.0 * scale).round() as u32,
        );
        native.set_size(slint::PhysicalSize::new(width, height));
        native.window().dispatch_event(WindowEvent::Resized {
            size: slint::LogicalSize::new(820.0, 500.0),
        });
        slint::platform::update_timers_and_animations();
        let mut pixels = vec![slint::Rgb8Pixel::default(); (width * height) as usize];
        native.window().request_redraw();
        native.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, width as usize);
        });
        let root = WindowInner::from_pub(native.window()).component();
        let (misdrawn, drawn) =
            misdrawn(ItemRc::new_root(root), scale, &format!("Jobs at {scale}"));
        failures.extend(misdrawn);
        bitmaps += drawn;
    }
    assert!(
        bitmaps >= 15,
        "the jobs' artwork was drawn ({bitmaps} bitmaps)"
    );
    assert!(
        failures.is_empty(),
        "{}",
        failures.join(
            "
"
        )
    );
}

/// The footers that show their actions' glyphs alone as their window narrows (Jobs, Find,
/// the Find Log and Checksums, 0.8.0) draw every glyph and caption box on whole device
/// pixels at every scale, from a wide window down to the narrowest.
#[test]
fn narrow_footers_draw_their_glyphs_on_whole_device_pixels_at_every_scale() {
    use midnight_ui::{
        ChecksumWindow, FindLogWindow, FindRow, FindWindow, JobsView, JobsWindow, OperationRow,
    };
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(crate::support::modeless::Windows(windows.clone())))
        .unwrap();
    let jobs = JobsWindow::new().unwrap();
    let view = jobs.global::<JobsView>();
    view.on_find(|rows, id| {
        rows.iter()
            .position(|row| row.identity == id)
            .map_or(if rows.row_count() == 0 { -1 } else { 0 }, |i| i as i32)
    });
    view.on_has_finished(|rows, _| rows.iter().any(|row| !row.active));
    jobs.set_rows(ModelRc::new(VecModel::from(vec![
        OperationRow {
            identity: "a".into(),
            title: "Job a".into(),
            active: true,
            cancellable: true,
            ..Default::default()
        },
        OperationRow {
            identity: "b".into(),
            title: "Job b".into(),
            ..Default::default()
        },
    ])));
    jobs.show().unwrap();
    let find = FindWindow::new().unwrap();
    find.set_rows(ModelRc::new(VecModel::from(vec![FindRow {
        token: "3:1".into(),
        name: "report.txt".into(),
        ..Default::default()
    }])));
    find.set_selected_row(0);
    find.show().unwrap();
    let log = FindLogWindow::new().unwrap();
    log.show().unwrap();
    let checksums = ChecksumWindow::new().unwrap();
    checksums.set_has_output(true);
    checksums.set_output_available(Rc::new(VecModel::from(vec![true; 5])).into());
    checksums.set_copy_lines(1);
    checksums.set_copy_lines_text("1".into());
    checksums.show().unwrap();
    let natives = windows.borrow().clone();
    assert_eq!(natives.len(), 4);
    let mut failures = Vec::new();
    let mut glyphs = 0;
    for (native, name) in natives
        .iter()
        .zip(["Jobs", "Find", "Find Log", "Checksums"])
    {
        for scale in [1.1f32, 1.25, 1.5, 1.75, 2.25] {
            native
                .window()
                .dispatch_event(WindowEvent::ScaleFactorChanged {
                    scale_factor: scale,
                });
            for width in [900.0f32, 620.0, 460.0, 360.0, 320.0] {
                let height = 450.0f32;
                let physical = (
                    (width * scale).round() as u32,
                    (height * scale).round() as u32,
                );
                native.set_size(slint::PhysicalSize::new(physical.0, physical.1));
                native.window().dispatch_event(WindowEvent::Resized {
                    size: slint::LogicalSize::new(width, height),
                });
                slint::platform::update_timers_and_animations();
                let mut pixels =
                    vec![slint::Rgb8Pixel::default(); (physical.0 * physical.1) as usize];
                native.window().request_redraw();
                native.draw_if_needed(|renderer| {
                    renderer.render(&mut pixels, physical.0 as usize);
                });
                let root = WindowInner::from_pub(native.window()).component();
                let (misdrawn, drawn) = misdrawn(
                    ItemRc::new_root(root.clone()),
                    scale,
                    &format!("{name} {width}x{height} at {scale}"),
                );
                failures.extend(misdrawn);
                let mut found = Vec::new();
                images(ItemRc::new_root(root), &mut found);
                glyphs += found.len() - drawn;
            }
        }
    }
    assert!(
        glyphs >= 400,
        "the footers' glyphs were drawn ({glyphs} glyphs)"
    );
    assert!(
        failures.is_empty(),
        "{}",
        failures.join(
            "
"
        )
    );
}

/// Every Options page draws its glyphs (check marks, pickers' arrows, the pages' own
/// artwork) on whole device pixels at every scale.
#[test]
fn options_pages_draw_their_glyphs_on_whole_device_pixels_at_every_scale() {
    let mut test = ui::TestUi::new();
    let path = std::env::current_dir().unwrap();
    let presenter = Rc::new(RefCell::new(Presenter::new(path.clone(), path)));
    presenter
        .borrow_mut()
        .apply(Event::PreferencesLoaded(Ok(Box::new(
            AcceptedPreferences {
                preferences: UserPreferences::default(),
                comparators: Default::default(),
            },
        ))));
    install(&test.window, presenter.clone(), Rc::new(|_| true));
    refresh(&test.window, &presenter.borrow());
    test.window.invoke_show_options();
    test.draw();
    let mut failures = Vec::new();
    let mut glyphs = 0;
    for scale in [1.1f32, 1.25, 1.5, 1.75, 2.25] {
        test.window
            .window()
            .dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        let (width, height) = (1100.0f32, 760.0f32);
        let physical = (
            (width * scale).round() as usize,
            (height * scale).round() as usize,
        );
        test.native.set_size(slint::PhysicalSize::new(
            physical.0 as u32,
            physical.1 as u32,
        ));
        test.window.window().dispatch_event(WindowEvent::Resized {
            size: slint::LogicalSize::new(width, height),
        });
        (test.width, test.height) = physical;
        test.pixels
            .resize(physical.0 * physical.1, slint::Rgb8Pixel::default());
        for topic in ui::OPTIONS_TOPIC_ORDER {
            test.options_topic(topic);
            test.native.request_redraw();
            test.draw();
            // Options is a popup over the main window, with its own item tree.
            let inner = WindowInner::from_pub(test.window.window());
            let root = inner
                .active_popups()
                .iter()
                .rev()
                .find(|popup| !matches!(popup.window_kind, WindowKind::ToolTip))
                .expect("Options is open")
                .component
                .clone();
            let (misdrawn, _) = misdrawn(
                ItemRc::new_root(root.clone()),
                scale,
                &format!("Options topic {topic} at {scale}"),
            );
            failures.extend(misdrawn);
            let mut found = Vec::new();
            images(ItemRc::new_root(root), &mut found);
            glyphs += found.len();
        }
    }
    assert!(
        glyphs >= 300,
        "the pages' glyphs were drawn ({glyphs} glyphs)"
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
