//! Fitted dialog footers (`DialogFooter`'s `footer-actions`, laid out by `FooterActions`)
//! in the windows that use them, Find, the Find Log, Checksums and Jobs. At any width, font
//! and density every offered action is a whole button inside the footer (and, from the
//! windows' minimum width on, inside the window), 8 px from the next, in its order, with
//! its caption or with its glyph alone; there is no More… menu. The steps that narrow the
//! row are taken in order, each only where the row does not fit without it, judged here
//! from the buttons' real widths: the actions of rank 1 and up as their glyphs, rank 1
//! first (1); the rank 0 actions as their glyphs too (2); the dismiss button as its glyph
//! (3); the actions of rank 1 and up leaving the row in their rank order (4). Widths below
//! the 320 px minimum reach the last steps with any text metrics, so every step runs on
//! every platform. A button that shows its glyph alone keeps its caption as its accessible
//! name and on its tooltip's first line, and the Jobs footer's glyphs differ.
use crate::support::modeless;

use i_slint_core::{
    item_tree::{ItemRc, ItemTreeRc, ParentItemTraversalMode},
    items::{AccessibleRole, ClippedImage, ComplexText, ImageItem, SimpleText},
    layout::Orientation,
    window::{WindowInner, WindowKind},
};
use midnight_core::PreferenceTheme;
use midnight_ui::{
    ChecksumWindow, FindLogRow, FindLogWindow, FindRow, FindWindow, JobsView, JobsWindow,
    OperationRow,
};
use slint::{
    ComponentHandle, Model, ModelRc, VecModel,
    platform::{
        Platform, PlatformError, WindowAdapter, WindowEvent,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    },
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Duration,
};

/// The sweep's window widths, widest first; the first shows every action with its caption.
const WIDTHS: [u32; 22] = [
    2400, 1400, 1000, 800, 640, 560, 480, 440, 400, 360, 340, 320, 300, 280, 260, 240, 220, 200,
    180, 160, 140, 120,
];
const FONTS: [i32; 4] = [12, 15, 32, 48];
/// The windows' minimum width (`ToolWindow`).
const MINIMUM_WIDTH: u32 = 320;
/// Rounding of the software layout; the step checks allow 1 px.
const EPSILON: f32 = 0.5;
/// `FooterActions`' count of glyphed ranks when the rank 0 actions show their glyphs too.
const EVERY_GLYPH: i32 = 9;

/// The actions a footer offers at a window width (some captions follow the width), in
/// their order, each with its `drop` rank.
type Actions = dyn Fn(u32) -> Vec<(&'static str, i32)>;

/// One state of a footer.
struct Offer<'a> {
    name: &'a str,
    actions: &'a Actions,
}

/// A button showing its glyph alone, compact: 8 px of padding and `Theme.icon-size` (14 px,
/// 20 px in touch density), at least 32 px.
fn glyph(_density: i32) -> f32 {
    32.0
}

/// A footer button: its label, and its left and right edges.
type Button = (String, f32, f32);
/// The left and right edges of the footer.
type Bar = (f32, f32);

/// The footer's edges: those of its dismiss button's parent.
fn bar(native: &MinimalSoftwareWindow) -> Bar {
    let close = modeless::accessible_item(native, AccessibleRole::Button, "Close")
        .expect("the footer's Close");
    let bar: ItemRc = close
        .parent_item(ParentItemTraversalMode::StopAtPopups)
        .expect("the footer");
    let (left, _, right, _) = modeless::edges(&bar);
    (left, right)
}

/// The footer row's buttons, Close last, after the shared check that each is whole and
/// 8 px from the next.
fn footer(native: &MinimalSoftwareWindow, case: &str) -> Vec<Button> {
    let labels = modeless::fitted_footer(native, "Close", case);
    let row: Vec<Button> = modeless::footer_row(native, "Close")
        .into_iter()
        .map(|(label, item)| {
            let (left, _, right, _) = modeless::edges(&item);
            (label, left, right)
        })
        .collect();
    assert_eq!(
        row.iter()
            .map(|button| button.0.as_str())
            .collect::<Vec<_>>(),
        labels,
        "{case}"
    );
    row
}

/// What an action shows, in the order of the steps: its caption, its glyph alone, or no
/// button at all.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
enum Shows {
    Caption,
    Glyph,
    Gone,
}

/// Sweeps one footer state over `WIDTHS`; returns the steps it saw.
fn sweep(
    native: &MinimalSoftwareWindow,
    offer: &Offer,
    label: &str,
    glyph: f32,
    height: u32,
) -> [bool; 5] {
    let mut seen = [false; 5];
    // Each captioned button's width where it showed its caption: a caption that follows
    // the width may first show below the widest window.
    let mut captioned: HashMap<String, f32> = HashMap::new();
    // The step and what each action showed in the next wider window, while the captions
    // stay the same (a caption that follows the width makes a new row).
    let mut previous = 0;
    let mut wider: Vec<Shows> = Vec::new();
    let mut wider_captions: Vec<&str> = Vec::new();
    for (index, &width) in WIDTHS.iter().enumerate() {
        modeless::layout(native, width, height);
        let case = format!("{label} {} {width}x{height}", offer.name);
        let actions = (offer.actions)(width);
        let captions: Vec<&str> = actions.iter().map(|(name, _)| *name).collect();
        if captions != wider_captions {
            previous = 0;
            wider.clear();
            wider_captions = captions;
        }
        let ranked = || actions.iter().filter(|(_, rank)| *rank > 0);
        let rank0 = || actions.iter().filter(|(_, rank)| *rank == 0);
        // The rank 0 actions and the dismiss button always stay: below the minimum width a
        // footer can be narrower than their glyphs, and nothing keeps them whole there.
        let bar = bar(native);
        if rank0().count() as f32 * (glyph + 8.0) > (bar.1 - bar.0) - glyph + 1.0 {
            assert!(
                width < MINIMUM_WIDTH,
                "{case}: the rank 0 glyphs and the Close glyph do not fit in {bar:?}"
            );
            continue;
        }
        let row = footer(native, &case);
        let shown = |name: &str| {
            row.iter()
                .find(|button| button.0 == name)
                .map(|b| b.2 - b.1)
        };
        let glyph_only = |name: &str| shown(name).is_some_and(|width| width <= glyph + EPSILON);
        let shows = |name: &str| match shown(name) {
            None => Shows::Gone,
            Some(_) if glyph_only(name) => Shows::Glyph,
            Some(_) => Shows::Caption,
        };
        for (name, left, right) in &row {
            if !glyph_only(name) {
                captioned.insert(name.clone(), right - left);
            }
        }
        if index == 0 {
            for name in actions.iter().map(|(name, _)| *name).chain(["Close"]) {
                assert_eq!(
                    shows(name),
                    Shows::Caption,
                    "{case}: {name} shows its caption: {row:?}"
                );
            }
        }
        // Only the offered actions that are buttons, in their order, then Close.
        let names: Vec<&str> = row.iter().map(|button| button.0.as_str()).collect();
        let expected: Vec<&str> = actions
            .iter()
            .map(|(name, _)| *name)
            .filter(|name| shown(name).is_some())
            .chain(["Close"])
            .collect();
        assert_eq!(
            names, expected,
            "{case}: the offered actions, in their order"
        );
        // Inside the footer, and from the minimum width on inside the window.
        for (name, left, right) in &row {
            assert!(
                *left >= bar.0 - EPSILON && *right <= bar.1 + EPSILON,
                "{case}: {name} at {left}..{right} leaves the footer at {bar:?}"
            );
            if width >= MINIMUM_WIDTH {
                assert!(
                    *left >= -EPSILON && *right <= width as f32 + EPSILON,
                    "{case}: {name} at {left}..{right} leaves the window"
                );
            }
        }
        // The step the row took, read from the buttons: the last rank that left the row,
        // and the last that shows its glyph alone.
        let gone = ranked()
            .filter(|(name, _)| shows(name) == Shows::Gone)
            .map(|(_, rank)| *rank)
            .max();
        let glyphed = ranked()
            .filter(|(name, _)| shows(name) == Shows::Glyph)
            .map(|(_, rank)| *rank)
            .max();
        let level = if gone.is_some() {
            4
        } else if glyph_only("Close") {
            3
        } else if rank0().any(|(name, _)| glyph_only(name)) {
            2
        } else if glyphed.is_some() {
            1
        } else {
            0
        };
        seen[level] = true;
        // From the windows' minimum width on, every offered action stays reachable: a
        // button, with its caption or its glyph alone (More… used to hold the others).
        assert!(
            level < 4 || width < MINIMUM_WIDTH,
            "{case}: step 4 takes actions out of a window at or above its minimum width: {row:?} in {bar:?}"
        );
        assert!(
            level >= previous,
            "{case}: step {level} after step {previous} in a wider window"
        );
        previous = level;
        // No action goes back a step in a narrower window.
        let now: Vec<Shows> = actions.iter().map(|(name, _)| shows(name)).collect();
        if !wider.is_empty() {
            assert_eq!(wider.len(), now.len(), "{case}");
            for ((name, _), (was, is)) in actions.iter().zip(wider.iter().zip(&now)) {
                assert!(
                    is >= was,
                    "{case}: {name} shows {is:?} after {was:?} in a wider window"
                );
            }
        }
        wider = now;
        assert_eq!(
            glyph_only("Close"),
            level >= 3,
            "{case}: Close shows its glyph alone from step 3 on: {row:?}"
        );
        for (name, _) in rank0() {
            assert!(
                shown(name).is_some(),
                "{case}: the rank 0 {name} stays a button: {row:?}"
            );
            assert_eq!(
                glyph_only(name),
                level >= 2,
                "{case}: the rank 0 {name} shows its glyph alone from step 2 on: {row:?}"
            );
        }
        // The ranks take steps 1 and 4 in their order: every rank up to the last one that
        // took the step took it, no later rank did.
        for (name, rank) in ranked() {
            let expected = match (level, glyphed, gone) {
                (4, _, Some(last)) if *rank <= last => Shows::Gone,
                (2.., _, _) => Shows::Glyph,
                (1, Some(last), _) if *rank <= last => Shows::Glyph,
                _ => Shows::Caption,
            };
            assert_eq!(
                shows(name),
                expected,
                "{case}: step {level}, {name} of rank {rank}: {row:?}"
            );
        }
        // Each step only where the row does not fit without it, and taken where it does
        // not: the real widths of the captioned buttons and of the footer. A row with a
        // caption not seen yet is not judged.
        let room = (bar.1 - bar.0) - captioned["Close"] - 8.0;
        let compact_room = (bar.1 - bar.0) - glyph - 8.0;
        // The row when the ranks 1 to `glyphs` show their glyphs alone (with
        // `EVERY_GLYPH`, rank 0 too) and the ranks 1 to `removed` left it.
        let row_width = |glyphs: i32, removed: i32| -> Option<f32> {
            actions
                .iter()
                .filter(|(_, rank)| *rank == 0 || *rank > removed)
                .map(|(name, rank)| {
                    if glyphs >= EVERY_GLYPH || (*rank > 0 && *rank <= glyphs) {
                        Some(glyph + 8.0)
                    } else {
                        captioned.get(*name).map(|width| width + 8.0)
                    }
                })
                .sum()
        };
        // The gap before the first button may lie outside the room.
        let fits = |row: Option<f32>, room: f32| row.map(|row| row <= room + 8.0);
        let fails = |row: Option<f32>, room: f32| fits(row, room).map(|fits| !fits);
        let check = |judged: Option<bool>, what: &str| {
            assert!(
                judged != Some(false),
                "{case}: step {level}, {what} (room {room}, compact {compact_room}): {row:?}"
            );
        };
        if level == 0 {
            check(
                fits(row_width(0, 0), room + 1.0),
                "though the captions do not fit",
            );
        } else {
            check(
                fails(row_width(0, 0), room - 1.0),
                "though the captions fit",
            );
        }
        if let (1, Some(last)) = (level, glyphed) {
            check(
                fits(row_width(last, 0), room + 1.0),
                "though its glyphs do not fit beside the captioned Close",
            );
            check(
                fails(row_width(last - 1, 0), room - 1.0),
                "though one rank fewer as glyphs fits",
            );
        }
        if level >= 2 {
            check(
                fails(row_width(EVERY_GLYPH - 1, 0), room - 1.0),
                "though the rank 0 captions fit beside the other glyphs",
            );
        }
        if level == 2 {
            check(
                fits(row_width(EVERY_GLYPH, 0), room + 1.0),
                "though the glyphs do not fit beside the captioned Close",
            );
        } else if level >= 3 {
            check(
                fails(row_width(EVERY_GLYPH, 0), room - 1.0),
                "though the glyphs fit beside the captioned Close",
            );
        }
        if level == 3 {
            check(
                fits(row_width(EVERY_GLYPH, 0), compact_room + 1.0),
                "though the glyphs do not fit beside the Close glyph",
            );
        }
        if let (4, Some(last)) = (level, gone) {
            check(
                fits(row_width(EVERY_GLYPH, last), compact_room + 1.0),
                "though the glyphs left do not fit beside the Close glyph",
            );
            check(
                fails(row_width(EVERY_GLYPH, last - 1), compact_room - 1.0),
                "though one rank fewer leaving fits beside the Close glyph",
            );
        }
    }
    seen
}

/// The fonts with large ones in a taller window, so that the footer stays in view.
fn height(font: i32) -> u32 {
    if font > 32 { 400 } else { 200 }
}

#[test]
fn find_minimum_width_keeps_help_beside_every_footer_action() {
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(modeless::Windows(windows.clone()))).unwrap();
    let window = FindWindow::new().unwrap();
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    let component = WindowInner::from_pub(native.window()).component();
    let component = ItemTreeRc::borrow_pin(&component);
    let help_edges = || {
        let help = modeless::accessible_item(&native, AccessibleRole::Button, "Help").unwrap();
        modeless::edges(&help)
    };
    let close_edges = || {
        let close = modeless::accessible_item(&native, AccessibleRole::Button, "Close").unwrap();
        modeless::edges(&close)
    };

    // At full height Find has its largest horizontal padding.
    for (density, font) in [(0, 12), (1, 15), (0, 32), (1, 32)] {
        window.invoke_apply_preferences(
            PreferenceTheme::Dark.index(),
            density,
            "".into(),
            font,
            font,
        );
        modeless::layout(&native, 780, 620);
        let minimum = component
            .as_ref()
            .layout_info(Orientation::Horizontal)
            .min
            .ceil() as u32;
        let case = format!("Find at {minimum}px, density {density}, {font}px text");
        modeless::draw(
            &native,
            minimum,
            620,
            &format!("find-minimum-footer-{density}-{font}"),
        );
        assert_eq!(
            modeless::fitted_footer(&native, "Close", &case),
            [
                "Find",
                "Go to file",
                "View",
                "Edit",
                "Open",
                "Copy details",
                "Close"
            ],
        );
        let (left, top, right, bottom) = help_edges();
        let (_, close_top, _, close_bottom) = close_edges();
        assert!(
            (top - close_top).abs() < EPSILON && (bottom - close_bottom).abs() < EPSILON,
            "{case}: Help at {top}..{bottom} must share the footer row at {close_top}..{close_bottom}"
        );
        let find = modeless::accessible_item(&native, AccessibleRole::Button, "Find").unwrap();
        assert!(
            left >= 0.0 && right <= modeless::edges(&find).0,
            "{case}: Help must fit before Find"
        );

        modeless::layout(&native, minimum - 1, 620);
        assert!(
            help_edges().1 > close_edges().3,
            "{case}: Help moves down when the window is narrower"
        );
        modeless::layout(&native, minimum, 620);
    }
    modeless::click(&native, "Help");
    assert!(window.get_show_help());
    let text: slint::SharedString = slint::platform::Key::F1.into();
    native
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    native
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    assert!(!window.get_show_help());
    window.hide().unwrap();
}

#[test]
fn find_footers_fit_every_width_font_and_density_in_order() {
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(modeless::Windows(windows.clone()))).unwrap();
    let window = FindWindow::new().unwrap();
    window.set_rows(ModelRc::new(VecModel::from(vec![FindRow {
        token: "3:1".into(),
        name: "report.txt".into(),
        ..Default::default()
    }])));
    window.set_selected_row(0);
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    // Copy details shows its glyph alone first, then Open, Edit, View and Go to file.
    let query = |_: u32| {
        vec![
            ("Find", 0),
            ("Go to file", 5),
            ("View", 4),
            ("Edit", 3),
            ("Open", 2),
            ("Copy details", 1),
        ]
    };
    let find = Offer {
        name: "query",
        actions: &query,
    };
    // The Find Log's own window: Focus, then Copy; Close dismisses it.
    let log = FindLogWindow::new().unwrap();
    log.set_rows(ModelRc::new(VecModel::from(vec![FindLogRow {
        kind: 0,
        text: "Error reading directory: Access is denied.".into(),
        path: "C:\\locked".into(),
        details: "Access is denied.".into(),
    }])));
    log.set_current(0);
    log.show().unwrap();
    let log_native = windows.borrow()[1].clone();
    let copy = |_: u32| vec![("Focus", 0), ("Copy", 1)];
    let messages = Offer {
        name: "log",
        actions: &copy,
    };
    let mut seen = [false; 5];
    for (density, theme) in [(0, PreferenceTheme::Blue), (1, PreferenceTheme::Dark)] {
        for font in FONTS {
            window.invoke_apply_preferences(theme.index(), density, "".into(), font, font);
            log.invoke_apply_preferences(theme.index(), density, "".into(), font, font);
            for (native, offer, name) in [
                (&native, &find, "Find"),
                (&log_native, &messages, "Find Log"),
            ] {
                let label = format!("{name} density {density} font {font}");
                let steps = sweep(native, offer, &label, glyph(density), height(font));
                for (step, reached) in steps.iter().enumerate() {
                    seen[step] |= reached;
                }
            }
        }
    }
    log.hide().unwrap();
    assert_eq!(seen, [true; 5], "the sweep reaches every step: {seen:?}");
    window.hide().unwrap();
}

#[test]
fn checksum_footers_fit_every_width_font_and_density_in_order() {
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(modeless::Windows(windows.clone()))).unwrap();
    let window = ChecksumWindow::new().unwrap();
    window.set_has_output(true);
    window.set_output_available(Rc::new(VecModel::from(vec![true; 5])).into());
    window.set_copy_lines(1);
    window.set_copy_lines_text("1".into());
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    // Save… shows its glyph alone first, then Copy.
    let calculate = |width: u32| {
        if width < 460 {
            vec![("Calculate", 0), ("Copy", 2), ("Save…", 1)]
        } else {
            vec![("Calculate", 0), ("Copy SHA-256", 2), ("Save manifest…", 1)]
        }
    };
    let verify = |_: u32| vec![("Verify", 0)];
    let details = |_: u32| vec![("Back", 0), ("Copy details", 1)];
    // Two rank 0 actions while a run's details show.
    let running = |_: u32| vec![("Back", 0), ("Copy details", 1), ("Stop", 0)];
    // Page, details shown, running.
    let offers = [
        (
            0,
            false,
            false,
            Offer {
                name: "calculate",
                actions: &calculate,
            },
        ),
        (
            1,
            false,
            false,
            Offer {
                name: "verify",
                actions: &verify,
            },
        ),
        (
            0,
            true,
            false,
            Offer {
                name: "details",
                actions: &details,
            },
        ),
        (
            0,
            true,
            true,
            Offer {
                name: "running details",
                actions: &running,
            },
        ),
    ];
    let mut seen = [false; 5];
    for (density, theme) in [(0, PreferenceTheme::Blue), (1, PreferenceTheme::Dark)] {
        for font in FONTS {
            window.invoke_apply_preferences(theme.index(), density, "".into(), font, font);
            for (page, details, running, offer) in &offers {
                window.set_page(*page);
                // A page change closes the details: let that run before they open.
                modeless::layout(&native, WIDTHS[0], height(font));
                window.set_show_details(*details);
                window.set_running(*running);
                let label = format!("Checksums density {density} font {font}");
                let steps = sweep(&native, offer, &label, glyph(density), height(font));
                for (step, reached) in steps.iter().enumerate() {
                    seen[step] |= reached;
                }
            }
        }
    }
    assert_eq!(seen, [true; 5], "the sweep reaches every step: {seen:?}");
    window.hide().unwrap();
}

/// Software windows whose Slint timers (tooltip delays) follow a virtual clock.
struct Clocked {
    windows: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>,
    clock: Rc<Cell<Duration>>,
}

impl Platform for Clocked {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        self.windows.borrow_mut().push(window.clone());
        Ok(window)
    }
    fn duration_since_start(&self) -> Duration {
        self.clock.get()
    }
}

fn walk(item: &ItemRc, found: &mut dyn FnMut(&ItemRc)) {
    found(item);
    let mut child = item.first_child();
    while let Some(current) = child {
        child = current.next_sibling();
        walk(&current, found);
    }
}

/// The glyph a button draws: its image and its window rectangle (left, top, right,
/// bottom).
fn drawn_glyph(button: &ItemRc) -> Option<(slint::Image, (f32, f32, f32, f32))> {
    let mut found = None;
    walk(button, &mut |item| {
        if found.is_some() || !item.is_visible() || item.geometry().width() <= 1.0 {
            return;
        }
        let source = if let Some(image) = item.downcast::<ImageItem>() {
            image.as_pin_ref().source()
        } else if let Some(image) = item.downcast::<ClippedImage>() {
            image.as_pin_ref().source()
        } else {
            return;
        };
        found = Some((source, modeless::edges(item)));
    });
    found
}

/// Whether a button draws a caption.
fn draws_text(button: &ItemRc) -> bool {
    let mut text = false;
    walk(button, &mut |item| {
        text |= item.is_visible()
            && (item.downcast::<SimpleText>().is_some()
                || item.downcast::<ComplexText>().is_some());
    });
    text
}

/// The pixels of a glyph that differ from the button's fill: a mask of its rectangle.
fn ink(pixels: &[slint::Rgb8Pixel], width: u32, button: &ItemRc, glyph: (f32, f32)) -> Vec<bool> {
    let at = |x: f32, y: f32| pixels[y.round() as usize * width as usize + x.round() as usize];
    let (left, top, _, bottom) = modeless::edges(button);
    // Inside the frame, left of the glyph: the button's fill.
    let fill = at(left + 3.0, (top + bottom) / 2.0);
    let size = 14;
    let mut mask = Vec::with_capacity(size * size);
    for row in 0..size {
        for column in 0..size {
            let pixel = at(glyph.0 + column as f32, glyph.1 + row as f32);
            let difference = [
                pixel.r.abs_diff(fill.r),
                pixel.g.abs_diff(fill.g),
                pixel.b.abs_diff(fill.b),
            ];
            mask.push(difference.into_iter().max().unwrap_or(0) > 48);
        }
    }
    mask
}

/// The texts of the tooltip that resting the pointer on `item` shows.
fn tooltip_of(
    native: &MinimalSoftwareWindow,
    clock: &Cell<Duration>,
    item: &ItemRc,
    (width, height): (u32, u32),
) -> Vec<String> {
    let advance = |by: Duration| {
        clock.set(clock.get() + by);
        slint::platform::update_timers_and_animations();
    };
    let window = native.window();
    window.dispatch_event(WindowEvent::PointerExited);
    advance(Duration::from_millis(200));
    let (left, top, right, bottom) = modeless::edges(item);
    window.dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new((left + right) / 2.0, (top + bottom) / 2.0),
    });
    advance(Duration::from_millis(1200));
    modeless::draw(native, width, height, "jobs-footer-tooltip");
    let mut texts = Vec::new();
    for popup in WindowInner::from_pub(window).active_popups().iter() {
        if matches!(popup.window_kind, WindowKind::ToolTip) {
            walk(&ItemRc::new_root(popup.component.clone()), &mut |item| {
                if let Some(text) = item.downcast::<ComplexText>() {
                    texts.push(text.as_pin_ref().text().to_string());
                } else if let Some(text) = item.downcast::<SimpleText>() {
                    texts.push(text.as_pin_ref().text().to_string());
                }
            });
        }
    }
    window.dispatch_event(WindowEvent::PointerExited);
    advance(Duration::from_millis(200));
    texts.retain(|text| !text.trim().is_empty());
    texts
}

/// The Jobs footer's three actions that once shared Close's cross, and Close: shown as
/// their glyphs alone, each draws a glyph of its own, names its action to screen readers
/// and on its tooltip's first line, and still acts.
#[test]
fn jobs_glyph_only_actions_draw_glyphs_of_their_own_and_keep_their_captions() {
    const GLYPHED: [&str; 4] = [
        "Clear all finished",
        "Clear finished without errors",
        "Cancel job",
        "Close",
    ];
    let windows = Rc::new(RefCell::new(Vec::new()));
    let clock = Rc::new(Cell::new(Duration::ZERO));
    slint::platform::set_platform(Box::new(Clocked {
        windows: windows.clone(),
        clock: clock.clone(),
    }))
    .unwrap();
    let window = JobsWindow::new().unwrap();
    let view = window.global::<JobsView>();
    view.on_find(|rows, id| {
        rows.iter()
            .position(|row| row.identity == id)
            .map_or(if rows.row_count() == 0 { -1 } else { 0 }, |i| i as i32)
    });
    view.on_has_finished(|rows, _| rows.iter().any(|row| !row.active));
    let running = OperationRow {
        identity: "a".into(),
        title: "Job a".into(),
        active: true,
        cancellable: true,
        ..Default::default()
    };
    let finished = OperationRow {
        identity: "b".into(),
        title: "Job b".into(),
        ..Default::default()
    };
    window.set_rows(ModelRc::new(VecModel::from(vec![running, finished])));
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    let height = 600;
    let glyph = glyph(0);
    // The widest window whose footer shows them all as their glyphs (step 3).
    let width = (240..=900)
        .rev()
        .step_by(4)
        .find(|&width| {
            modeless::layout(&native, width, height);
            let row = modeless::footer_row(&native, "Close");
            GLYPHED.iter().all(|name| {
                row.iter().any(|(label, item)| {
                    let (left, _, right, _) = modeless::edges(item);
                    label == name && right - left <= glyph + EPSILON
                })
            })
        })
        .expect("a Jobs window narrow enough for glyph-only actions and Close");
    let pixels = modeless::render(&native, width, height, "jobs-footer-glyphs");
    let case = format!("Jobs {width}x{height}");
    let row = modeless::footer_row(&native, "Close");
    let labels: Vec<&str> = row.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Clear all finished",
            "Clear finished without errors",
            "Open",
            "Copy details",
            "Cancel job",
            "Close"
        ],
        "{case}: every action stays a button, named by its caption"
    );
    let mut glyphs = Vec::new();
    for name in GLYPHED {
        let button = &row
            .iter()
            .find(|(label, _)| label == name)
            .expect("a footer button")
            .1;
        assert!(!draws_text(button), "{case}: {name} draws no caption");
        let (source, (left, top, right, bottom)) =
            drawn_glyph(button).unwrap_or_else(|| panic!("{case}: {name} draws a glyph"));
        assert!(
            (right - left - 14.0).abs() < EPSILON && (bottom - top - 14.0).abs() < EPSILON,
            "{case}: {name}'s glyph is 14 px square: {left}..{right} x {top}..{bottom}"
        );
        let mask = ink(&pixels, width, button, (left, top));
        let inked = mask.iter().filter(|&&pixel| pixel).count();
        assert!(
            inked >= 10,
            "{case}: {name}'s glyph shows on its button ({inked} pixels)"
        );
        glyphs.push((name, source, mask));
    }
    for (index, (name, source, mask)) in glyphs.iter().enumerate() {
        for (other, other_source, other_mask) in &glyphs[index + 1..] {
            assert!(
                source != other_source,
                "{case}: {name} and {other} draw the same image"
            );
            let different = mask.iter().zip(other_mask).filter(|(a, b)| a != b).count();
            assert!(
                different >= 10,
                "{case}: {name} and {other} look alike ({different} of 196 pixels differ)"
            );
        }
    }
    // The caption heads the tooltip of a glyph-only action.
    for name in GLYPHED {
        let button = modeless::accessible_item(&native, AccessibleRole::Button, name)
            .unwrap_or_else(|| panic!("{case}: {name}"));
        let tip = tooltip_of(&native, &clock, &button, (width, height));
        assert!(
            tip.iter().any(|text| text.lines().next() == Some(name)),
            "{case}: {name}'s tooltip names the action on its first line: {tip:?}"
        );
    }
    // A glyph-only action still acts.
    let cleared = Rc::new(Cell::new(None));
    let seen = cleared.clone();
    window.on_clear_finished(move |without_errors| seen.set(Some(without_errors)));
    modeless::click(&native, "Clear finished without errors");
    assert_eq!(cleared.get(), Some(true), "{case}: the glyph clears");
    window.hide().unwrap();
}
