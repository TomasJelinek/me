//! Tool bodies retain geometry, artwork and keyboard dismissal coverage.
//! Backend identity and window-owner semantics live in the installed adapter tests.
#[path = "support/embedded_form.rs"]
mod form;
#[path = "support/window_input.rs"]
mod input;
#[path = "support/owned_windows.rs"]
mod owned_windows;
use crate::support::{modeless, ui};

use i_slint_core::{
    accessibility::AccessibleStringProperty,
    item_tree::{ItemRc, ItemTreeRc, ParentItemTraversalMode},
    items::{AccessibleRole, ComplexText, Flickable, SimpleText, WindowItem},
    layout::Orientation,
    window::WindowInner,
};
use midnight_ui::{
    BookmarkRow, DecisionWindow, HotPathsPresentation, JobsView, JobsWindow, OperationRow,
};
use slint::{
    ComponentHandle, Model,
    platform::{Key, WindowAdapter, WindowEvent, software_renderer::MinimalSoftwareWindow},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

fn platform() -> Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>> {
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(modeless::Windows(windows.clone()))).unwrap();
    windows
}
fn appearances() -> [(i32, i32, i32); 4] {
    use midnight_core::PreferenceTheme;
    [
        (PreferenceTheme::Light.index(), 0, 11),
        (PreferenceTheme::Dark.index(), 1, 15),
        (PreferenceTheme::HighContrastDark.index(), 0, 32),
        (PreferenceTheme::HighContrastLight.index(), 1, 32),
    ]
}
fn marker() -> slint::Image {
    let mut pixels = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 16);
    pixels.make_mut_slice().fill(slint::Rgb8Pixel {
        r: 241,
        g: 17,
        b: 199,
    });
    slint::Image::from_rgb8(pixels)
}
fn render(
    window: &MinimalSoftwareWindow,
    width: u32,
    height: u32,
    name: &str,
) -> Vec<slint::Rgb8Pixel> {
    window.set_size(slint::PhysicalSize::new(width, height));
    window.window().dispatch_event(WindowEvent::Resized {
        size: slint::LogicalSize::new(width as f32, height as f32),
    });
    for _ in 0..2 {
        slint::platform::update_timers_and_animations();
    }
    let mut pixels = vec![slint::Rgb8Pixel::default(); width as usize * height as usize];
    window.window().request_redraw();
    assert!(window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    }));
    modeless::bitmap::snapshot(&pixels, width as usize, height as usize, name);
    pixels
}
fn visible_controls(item: ItemRc, label: &str, found: &mut Vec<ItemRc>) {
    // Native titlebars suppress the embedded header, whose close button can
    // share the client footer's label. Validate the actual visible controls.
    if item.accessible_role() == AccessibleRole::Button
        && item.is_visible()
        && item
            .accessible_string_property(AccessibleStringProperty::Label)
            .is_some_and(|value| value == label)
    {
        found.push(item.clone());
    }
    let mut child = item.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        visible_controls(item, label, found);
    }
}
fn visible(window: &MinimalSoftwareWindow, label: &str) -> Vec<ItemRc> {
    let root = ItemRc::new_root(WindowInner::from_pub(window.window()).component());
    let mut found = Vec::new();
    visible_controls(root, label, &mut found);
    found
}
fn inside(window: &MinimalSoftwareWindow, label: &str) -> ItemRc {
    let item = visible(window, label)
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("Missing visible native control: {label}"));
    check_inside(window, &item, label);
    item
}
/// Each of the `count` visible controls that share `label`, such as a header close
/// and a footer button, checked as [`inside`] checks one.
fn inside_each(window: &MinimalSoftwareWindow, label: &str, count: usize) {
    let controls = visible(window, label);
    assert_eq!(controls.len(), count, "visible {label} controls");
    for item in &controls {
        check_inside(window, item, label);
    }
}
fn check_inside(window: &MinimalSoftwareWindow, item: &ItemRc, label: &str) {
    let rect = item.geometry();
    let at = item.map_to_native_window(rect.origin);
    let size = window.window().size();
    assert!(
        item.is_visible()
            && rect.size.width > 0.0
            && rect.size.height > 0.0
            && at.x >= 0.0
            && at.y >= 0.0
            && at.x + rect.size.width <= size.width as f32 + 1.0
            && at.y + rect.size.height <= size.height as f32 + 1.0,
        "{label} clipped in {size:?}: {at:?}, {rect:?}"
    );
    let mut parent = item.parent_item(ParentItemTraversalMode::StopAtPopups);
    while let Some(ancestor) = parent {
        if ancestor.downcast::<Flickable>().is_some() {
            let clip = ancestor.geometry();
            let origin = ancestor.map_to_native_window(clip.origin);
            assert!(
                at.x >= origin.x - 1.0
                    && at.y >= origin.y - 1.0
                    && at.x + rect.size.width <= origin.x + clip.size.width + 1.0
                    && at.y + rect.size.height <= origin.y + clip.size.height + 1.0,
                "{label} is inside the window but hidden by a scroll viewport"
            );
        }
        parent = ancestor.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
}
fn painted_icon(pixels: &[slint::Rgb8Pixel], name: &str) {
    let count = pixels
        .iter()
        // Icons are dimmed into the theme, so match the marker's magenta hue, not its exact value.
        .filter(|pixel| {
            i16::from(pixel.r) > i16::from(pixel.g) + 40
                && i16::from(pixel.b) > i16::from(pixel.g) + 40
        })
        .count();
    assert!(
        count >= 64,
        "{name} lost its native artwork: {count} marker pixels"
    );
}
fn find_text(item: ItemRc, value: &str) -> Option<ItemRc> {
    let text = item
        .downcast::<SimpleText>()
        .map(|text| text.as_pin_ref().text())
        .or_else(|| {
            item.downcast::<ComplexText>()
                .map(|text| text.as_pin_ref().text())
        });
    if text.is_some_and(|text| text == value) {
        return Some(item);
    }
    let mut child = item.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        if let Some(found) = find_text(item, value) {
            return Some(found);
        }
    }
    None
}

#[test]
fn native_jobs_keeps_normal_action_heights_artwork_and_compact_close() {
    let windows = platform();
    let window = JobsWindow::new().unwrap();
    window.global::<JobsView>().on_find(|rows, identity| {
        rows.iter()
            .position(|row| row.identity == identity)
            .map_or(-1, |index| index as i32)
    });
    window.set_rows(slint::ModelRc::new(slint::VecModel::from(vec![OperationRow {
        identity: "copy-job:1".into(), title: "Copy · 文档 · waiting for a decision".into(),
        detail: "123 456 bytes copied · 123 456 bytes verified with SHA-256\n/very/long/文档/source-file.txt".into(),
        cancellable: true, attention: true, icon: marker(), ..Default::default()
    }])));
    window.set_requested_identity("copy-job:1".into());
    let weak = window.as_weak();
    window.on_request_dismiss(move || weak.upgrade().unwrap().hide().unwrap());
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    for (scheme, density, font) in appearances() {
        window.show().unwrap();
        window.invoke_apply_preferences(scheme, density, "".into(), font, font);
        let pixels = render(
            &native,
            1040,
            720,
            &format!("native-jobs-{scheme}-{density}-{font}"),
        );
        for label in ["Cancel job", "Resolve", "Close"] {
            assert!(
                inside(&native, label).geometry().height() <= 100.0,
                "Job actions must not stretch to fill the viewport"
            );
        }
        painted_icon(&pixels, "Jobs row");
        render(&native, 320, 200, "native-jobs-compact");
        inside(&native, "Close");
        input::key(&native, Key::Escape);
        assert!(
            !window.window().is_visible(),
            "compact Jobs Escape must dismiss at scheme {scheme}, density {density}, font {font}"
        );
    }
}

fn check_conflict_tip(
    window: &DecisionWindow,
    native: &MinimalSoftwareWindow,
    clock: &Cell<Duration>,
    label: &str,
    expected: Option<&str>,
    snapshot: &str,
) {
    let item = modeless::accessible_item(native, AccessibleRole::Text, label)
        .or_else(|| modeless::accessible_item(native, AccessibleRole::TextInput, label))
        .unwrap_or_else(|| panic!("missing accessible label {label}"));
    let rect = item.geometry();
    let origin = item.map_to_native_window(rect.origin);
    let position = slint::LogicalPosition::new(origin.x + 15.0, origin.y + rect.height() / 2.0);
    let tip = hover_conflict(window, native, clock, position, snapshot);
    if let Some(text) = expected {
        assert!(
            tip.and_then(|root| find_text(root, text)).is_some(),
            "missing tooltip for {label}"
        );
    } else {
        assert!(tip.is_none(), "unnecessary tooltip for {label}");
    }
    window.window().dispatch_event(WindowEvent::PointerExited);
    slint::platform::update_timers_and_animations();
}

fn hover_conflict(
    window: &DecisionWindow,
    native: &MinimalSoftwareWindow,
    clock: &Cell<Duration>,
    position: slint::LogicalPosition,
    snapshot: &str,
) -> Option<ItemRc> {
    let inner = WindowInner::from_pub(window.window());
    let placement = window.global::<midnight_ui::TooltipPlacement>();
    let size = native.size();
    placement.set_surface_width(size.width as f32);
    placement.set_surface_height(size.height as f32);
    placement.set_cursor_x(position.x);
    placement.set_cursor_y(position.y);
    window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    slint::platform::update_timers_and_animations();
    clock.set(clock.get() + Duration::from_millis(600));
    slint::platform::update_timers_and_animations();
    modeless::draw(native, size.width, size.height, snapshot);
    inner
        .active_popups()
        .iter()
        .find(|popup| matches!(popup.window_kind, i_slint_core::window::WindowKind::ToolTip))
        .map(|popup| ItemRc::new_root(popup.component.clone()))
}

#[test]
fn native_decision_keeps_recovery_details_artwork_and_reachable_footer() {
    let clock = Rc::new(Cell::new(Duration::ZERO));
    let windows = owned_windows::install_clocked(
        clock.clone(),
        slint::platform::software_renderer::RepaintBufferType::NewBuffer,
    );
    let window = DecisionWindow::new().unwrap();
    window.on_shown_name(|name| midnight_core::visible_name(&name).as_ref().into());
    window.set_token("copy:3:7".into());
    window.set_title_text("Name conflict".into());
    window.set_initial_name("Quarterly report.txt".into());
    window.set_allow_alternate_name(true);
    window.set_can_compare(true);
    window.set_native_icon(marker());
    let source = midnight_ui::ConflictDetails {
        name: "Quarterly report.txt".into(),
        directory: r"C:\Users\Example\Documents".into(),
        full_path: r"C:\Users\Example\Documents\Quarterly report.txt".into(),
        kind: "File".into(),
        size: "123 456 bytes (120.6 KiB)".into(),
        modified_date: "7. 11. 2026".into(),
        modified_time: "14:22:11".into(),
        newer: true,
        ..Default::default()
    };
    let target = midnight_ui::ConflictDetails {
        directory: r"D:\Work\Reports".into(),
        full_path: r"D:\Work\Reports\Quarterly report.txt".into(),
        size: "234 567 bytes (229.1 KiB)".into(),
        modified_date: "6. 11. 2026".into(),
        modified_time: "18:10:01".into(),
        newer: false,
        ..source.clone()
    };
    window.set_target_details(target.clone());
    window.set_body("Replace saves the existing destination file in a private recovery folder. Copy its location from Recent Jobs before closing the app.".into());
    let dismissed = Rc::new(Cell::new(0));
    let observed = dismissed.clone();
    let weak = window.as_weak();
    window.on_request_dismiss(move || {
        observed.set(observed.get() + 1);
        weak.upgrade().unwrap().hide().unwrap();
    });
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    for (scheme, density, font) in appearances() {
        window.invoke_apply_preferences(scheme, density, "".into(), font, font);
        window.set_can_replace(false);
        // The recovery detail block has its own scrolling; check all actions
        // in the representative no-details state, then restore full details.
        window.set_native_icon(marker());
        window.set_source_details(Default::default());
        let pixels = render(
            &native,
            1040,
            720,
            &format!("native-decision-{scheme}-{density}-{font}"),
        );
        for label in ["Skip", "Skip all", "Copy as", "Cancel job"] {
            inside(&native, label);
        }
        // The native frame's X closes the window; the header has no second X, so
        // Decide later is only the footer button.
        inside_each(&native, "Decide later", 1);
        painted_icon(&pixels, "Decision body");
        window.set_native_icon(Default::default());
        window.set_source_details(source.clone());
        window.set_can_replace(true);
        for (width, height) in [(1040, 720), (700, 500), (660, 500), (520, 620), (320, 200)] {
            render(
                &native,
                width,
                height,
                &format!("native-decision-recovery-{font}-{width}-{density}"),
            );
            inside_each(&native, "Decide later", 1);
            let root = ItemRc::new_root(WindowInner::from_pub(window.window()).component());
            if font == 11 && matches!(width, 520 | 700) {
                let position = |label| {
                    let item = find_text(root.clone(), label).unwrap();
                    item.map_to_native_window(item.geometry().origin)
                };
                let from = position("Source");
                let to = position("Existing destination");
                if width == 520 {
                    assert!(from.y < to.y && (from.x - to.x).abs() <= 1.0);
                } else {
                    assert!(from.x < to.x && (from.y - to.y).abs() <= 1.0);
                }
            }
            for text in [
                "Source",
                "Existing destination",
                "Newer",
                &source.name,
                &source.directory,
                &target.directory,
                &source.modified_date,
                &target.modified_date,
                &source.modified_time,
                &target.modified_time,
            ] {
                assert!(
                    find_text(root.clone(), text).is_some(),
                    "missing comparison text {text}"
                );
            }
            if width == 700 && font <= 15 {
                let skip = inside(&native, "Skip");
                let compare = inside(&native, "Compare files");
                let compare_at = compare.map_to_native_window(compare.geometry().origin);
                let heading = find_text(root.clone(), "Existing destination").unwrap();
                let heading_at = heading.map_to_native_window(heading.geometry().origin);
                assert!(compare_at.x < heading_at.x && compare_at.x > width as f32 * 0.4);
                // The button between the cards is centred on their heading rows with
                // every density (0.8.6 put it 10 px lower with Touch density).
                let compare_centre = compare_at.y + compare.geometry().height() / 2.0;
                let heading_centre = heading_at.y + heading.geometry().height() / 2.0;
                assert!(
                    (compare_centre - heading_centre).abs() <= 1.0,
                    "Compare files is not centred on the heading with density {density}: \
                     {compare_centre} against {heading_centre}"
                );
                let row = skip.map_to_native_window(skip.geometry().origin).y;
                let mut right =
                    skip.map_to_native_window(skip.geometry().origin).x + skip.geometry().width();
                for label in [
                    "Skip all",
                    "Replace",
                    "Replace all",
                    "Cancel job",
                    "Decide later",
                ] {
                    let button = inside(&native, label);
                    let origin = button.map_to_native_window(button.geometry().origin);
                    assert!(
                        (origin.y - row).abs() <= 1.0,
                        "{label} is outside the action row"
                    );
                    let gap = origin.x - right;
                    let starts_pair = matches!(label, "Replace" | "Cancel job");
                    assert!(
                        if starts_pair {
                            gap >= 16.0
                        } else {
                            (3.0..=6.0).contains(&gap)
                        },
                        "unexpected spacing before {label}: {gap}"
                    );
                    right = origin.x + button.geometry().width();
                }
                for text in ["Newer", &source.directory, &target.directory] {
                    check_inside(&native, &find_text(root.clone(), text).unwrap(), text);
                }
                for text in [
                    &source.directory,
                    &target.directory,
                    &source.size,
                    &target.size,
                    &source.modified_date,
                    &target.modified_date,
                    &source.modified_time,
                    &target.modified_time,
                ] {
                    let item = find_text(root.clone(), text).unwrap();
                    let weight = item
                        .downcast::<SimpleText>()
                        .map(|t| t.as_pin_ref().font_weight())
                        .or_else(|| {
                            item.downcast::<ComplexText>()
                                .map(|t| t.as_pin_ref().font_weight())
                        });
                    assert_eq!(weight, Some(700), "{text} should be bold on both sides");
                }
                let tree = WindowInner::from_pub(window.window()).component();
                let height = ItemTreeRc::borrow_pin(&tree)
                    .as_ref()
                    .layout_info(Orientation::Vertical)
                    .preferred
                    .ceil() as u32;
                assert!(height < 500, "comparison preferred height {height}");
                render(
                    &native,
                    width,
                    height,
                    &format!("native-conflict-fit-{font}"),
                );
                let field = modeless::accessible_item(
                    &native,
                    AccessibleRole::TextInput,
                    "Copy under a different name",
                )
                .unwrap();
                let button = inside(&native, "Copy as");
                let field_at = field.map_to_native_window(field.geometry().origin);
                let button_at = button.map_to_native_window(button.geometry().origin);
                assert!(button_at.x >= field_at.x + field.geometry().width());
                assert!((field_at.y - button_at.y).abs() <= 6.0);
                let skip = inside(&native, "Skip");
                let gap = skip.map_to_native_window(skip.geometry().origin).y
                    - button_at.y
                    - button.geometry().height();
                assert!((0.0..=14.0).contains(&gap), "gap above footer {gap}");
                if font == 11 {
                    check_conflict_tip(
                        &window,
                        &native,
                        &clock,
                        &source.name,
                        None,
                        "conflict-fit-name",
                    );
                    check_conflict_tip(
                        &window,
                        &native,
                        &clock,
                        &source.directory,
                        None,
                        "conflict-fit-folder",
                    );
                }
            }
        }
    }
    // Both names and paths need ellipses. Keep their complete strings
    // available while the fixed name editor and footer use the full client width.
    let filename = concat!(
        "North Sea Offshore Wind Farm - Environmental Impact Assessment - ",
        "Marine Mammal Monitoring and Underwater Noise Measurements - ",
        "Final Technical Report - Appendix 12 - Revision 04.pdf"
    );
    let from = concat!(
        r"C:\Users\Example\Documents\Renewable Energy Projects\North Sea Offshore Wind Farm",
        r"\Environmental Impact Assessment\Field Surveys\2026\November\Acoustic Monitoring",
        r"\Technical Reports\Approved for Publication"
    );
    let to = concat!(
        r"D:\Project Archive\European Offshore Wind Programme\North Sea Offshore Wind Farm",
        r"\Engineering and Environment\Regulatory Submissions\2026\Supporting Documentation",
        r"\Marine Ecology\Technical Appendices"
    );
    window.set_source_details(midnight_ui::ConflictDetails {
        name: filename.into(),
        name_tail: "ision 04.pdf".into(),
        directory: from.into(),
        directory_tail: r"\Approved for Publication".into(),
        full_path: format!(r"{from}\{filename}").into(),
        ..source.clone()
    });
    window.set_target_details(midnight_ui::ConflictDetails {
        name: filename.into(),
        name_tail: "ision 04.pdf".into(),
        directory: to.into(),
        directory_tail: r"\Technical Appendices".into(),
        full_path: format!(r"{to}\{filename}").into(),
        ..target.clone()
    });
    window.set_initial_name(filename.into());
    window.set_token("copy:3:8".into());
    for (scheme, density, width) in [(0, 0, 700), (1, 1, 700), (1, 1, 1080)] {
        window.invoke_apply_preferences(scheme, density, "".into(), 12, 15);
        modeless::layout(&native, width, 500);
        let tree = WindowInner::from_pub(window.window()).component();
        let height = ItemTreeRc::borrow_pin(&tree)
            .as_ref()
            .layout_info(Orientation::Vertical)
            .preferred
            .ceil() as u32;
        for h in [height, 300] {
            render(
                &native,
                width,
                h,
                &format!("conflict-long-{density}-{width}-{h}"),
            );
            let root = ItemRc::new_root(tree.clone());
            for value in [filename, from, to] {
                assert!(find_text(root.clone(), value).is_some(), "lost {value}");
            }
            if density == 0 && h == height {
                for (value, hint, snapshot) in [
                    (filename, filename.to_string(), "conflict-tip-name"),
                    (from, format!(r"{from}\{filename}"), "conflict-tip-source"),
                    (to, format!(r"{to}\{filename}"), "conflict-tip-target"),
                    (
                        "Copy under a different name",
                        filename.to_string(),
                        "conflict-tip-edit",
                    ),
                ] {
                    check_conflict_tip(&window, &native, &clock, value, Some(&hint), snapshot);
                }
            }
            let field = modeless::accessible_item(
                &native,
                AccessibleRole::TextInput,
                "Copy under a different name",
            )
            .unwrap();
            assert_eq!(
                field
                    .accessible_string_property(AccessibleStringProperty::Value)
                    .unwrap(),
                filename
            );
            let action = inside(&native, "Copy as");
            let later = inside(&native, "Decide later");
            let right = |item: &ItemRc| {
                item.map_to_native_window(item.geometry().origin).x + item.geometry().width()
            };
            assert!((right(&action) - right(&later)).abs() <= 1.0);
            let label = find_text(root, "Alternate name").unwrap();
            for item in [label, field, action] {
                check_inside(&native, &item, "alternate name");
                let mut parent = item.parent_item(ParentItemTraversalMode::StopAtPopups);
                while let Some(ancestor) = parent {
                    assert!(
                        ancestor.downcast::<Flickable>().is_none(),
                        "editor scrolls with the comparison"
                    );
                    parent = ancestor.parent_item(ParentItemTraversalMode::StopAtPopups);
                }
            }
        }
    }
    window.invoke_apply_preferences(0, 0, "".into(), 12, 15);
    let preview = |directory: &str, variant: &str, details: midnight_ui::ConflictDetails| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/branding/variants")
            .join(variant)
            .join("midnight-explorer.png");
        midnight_ui::ConflictDetails {
            name: "Logo.png".into(),
            directory: directory.into(),
            full_path: format!(r"{directory}\Logo.png").into(),
            preview: slint::Image::load_from_path(&path).unwrap(),
            ..details
        }
    };
    window.set_initial_name("Logo.png".into());
    window.set_token("copy:3:10".into());
    modeless::layout(&native, 700, 500);
    let tree = WindowInner::from_pub(window.window()).component();
    let preferred = || {
        ItemTreeRc::borrow_pin(&tree)
            .as_ref()
            .layout_info(Orientation::Vertical)
            .preferred
            .ceil() as u32
    };
    let height = preferred();
    let icon_center = |label| {
        let heading = find_text(ItemRc::new_root(tree.clone()), label).unwrap();
        let rect = heading.geometry();
        let origin = heading.map_to_native_window(rect.origin);
        slint::LogicalPosition::new(origin.x - 38.0, origin.y + rect.height() / 2.0)
    };
    assert!(
        hover_conflict(
            &window,
            &native,
            &clock,
            icon_center("Source"),
            "conflict-icon-no-tip"
        )
        .is_none()
    );
    window.window().dispatch_event(WindowEvent::PointerExited);
    window.set_source_details(preview(r"C:\Design\New artwork", "origami-trail", source));
    window.set_target_details(preview(r"D:\Website\Images", "porcelain", target.clone()));
    render(&native, 700, height, "conflict-artwork");
    assert_eq!(preferred(), height, "loading previews resized the dialog");
    for (heading, snapshot) in [
        ("Source", "conflict-tip-preview-source"),
        ("Existing destination", "conflict-tip-preview-target"),
    ] {
        let tip = hover_conflict(&window, &native, &clock, icon_center(heading), snapshot)
            .expect("an available thumbnail has a hover preview");
        let popup = tip.downcast::<WindowItem>().unwrap();
        // A 256px thumbnail and the 6px inset on all four sides.
        assert_eq!(popup.as_pin_ref().width().get(), 268.0);
        assert_eq!(popup.as_pin_ref().height().get(), 268.0);
        window.window().dispatch_event(WindowEvent::PointerExited);
        slint::platform::update_timers_and_animations();
    }
    window.set_initial_name(format!("{filename}\u{202e}gpj.exe").into());
    window.set_token("copy:3:9".into());
    window.set_target_details(midnight_ui::ConflictDetails {
        icon: marker(),
        directory: "資料/".repeat(300).into(),
        ..target
    });
    let pixels = render(&native, 700, 500, "native-decision-long-path");
    painted_icon(&pixels, "Existing destination");
    check_conflict_tip(
        &window,
        &native,
        &clock,
        "Copy under a different name",
        Some(&format!(r"{filename}\u202Egpj.exe")),
        "conflict-tip-direction",
    );
    inside(&native, "Copy as");
    input::key(&native, Key::Escape);
    assert_eq!(
        dismissed.get(),
        1,
        "Escape uses the window's own dismissal, which defers like its X"
    );
    assert!(!window.window().is_visible());
}

/// The embedded Hot Paths manager with one saved path, opened; Close and Escape
/// dismiss it as the adapter does.
fn hot_paths_host() -> form::Host {
    let host = form::Host::new();
    let presentation = host.main.global::<HotPathsPresentation>();
    presentation.set_path("/very/long/文档/👩🏽‍💻/folder".into());
    presentation.set_path_tail("/folder".into());
    presentation.set_model(slint::ModelRc::new(slint::VecModel::from(vec![
        BookmarkRow {
            identity: "1".into(),
            label: "文档 · Saved project".into(),
            path: "/very/long/文档/👩🏽‍💻/project".into(),
            path_tail: "/project".into(),
            slot: 1,
            note: Default::default(),
        },
    ])));
    presentation.set_action_icons(midnight_ui::ActionIcons {
        add_bookmark: marker(),
        ..Default::default()
    });
    let weak = host.main.as_weak();
    presentation.on_dismiss(move |_| {
        if let Some(main) = weak.upgrade() {
            main.global::<HotPathsPresentation>().set_token("".into());
        }
    });
    presentation.set_token("hot-paths".into());
    host
}

#[test]
fn embedded_hot_paths_keeps_actions_artwork_and_compact_close() {
    let host = hot_paths_host();
    for (scheme, density, font) in appearances() {
        host.apply_preferences(scheme, density, "", font, font);
        host.layout(1040, 720);
        // As tall as the main window allows, like the 1040×720 manager window this
        // test used to render; the default height is checked separately below.
        host.stretch_vertically(&host.item(AccessibleRole::Button, "Close"));
        let pixels = host.render(
            1040,
            720,
            &format!("embedded-hot-paths-{scheme}-{density}-{font}"),
        );
        for label in ["Add current", "Close"] {
            form::assert_unclipped(&host.visible_item(AccessibleRole::Button, label), label);
        }
        // A labelled button shows the shared tinted glyph; the host's (magenta) artwork
        // for Add current never replaces it. Only the button is checked: the main
        // window's own artwork (the application icon) may hold such colours.
        let button = host.visible_item(AccessibleRole::Button, "Add current");
        let geometry = button.geometry();
        let origin = button.map_to_native_window(geometry.origin);
        let (left, top) = (origin.x.max(0.0) as usize, origin.y.max(0.0) as usize);
        let right = ((origin.x + geometry.width()).ceil() as usize).min(1040);
        let bottom = ((origin.y + geometry.height()).ceil() as usize).min(720);
        assert!(left < right && top < bottom, "Add current is on screen");
        let magenta = (top..bottom)
            .flat_map(|y| (left..right).map(move |x| y * 1040 + x))
            .map(|index| pixels[index])
            .filter(|pixel| {
                i16::from(pixel.r) > i16::from(pixel.g) + 40
                    && i16::from(pixel.b) > i16::from(pixel.g) + 40
            })
            .count();
        assert_eq!(
            magenta, 0,
            "Add current shows host artwork instead of its glyph"
        );
        host.render(328, 208, "embedded-hot-paths-compact");
        form::assert_unclipped(&host.visible_item(AccessibleRole::Button, "Close"), "Close");
    }
    input::key(&host.native, Key::Escape);
    assert!(
        !host.is_open(),
        "compact Hot Paths Escape must dismiss the embedded manager"
    );
}

/// At its default height in a roomy main window the manager shows Add current
/// without scrolling, including the wrapped hint and the two-row shortcut picker of
/// a 32 px font: the dialog's size follows HotPathsDialog's natural height.
#[test]
fn embedded_hot_paths_default_height_shows_add_current_at_every_font() {
    let host = hot_paths_host();
    for (scheme, density, font) in appearances() {
        host.apply_preferences(scheme, density, "", font, font);
        host.layout(1040, 720);
        for label in ["Add current", "Close"] {
            form::assert_unclipped(
                &host.visible_item(AccessibleRole::Button, label),
                &format!("{label} at a {font} px font"),
            );
        }
    }
}
