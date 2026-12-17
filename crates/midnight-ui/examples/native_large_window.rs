//! Explicit desktop probe: the main window at a large size, opened inactive (it takes no
//! focus), with synthetic rows only.
//!
//! `cargo run -p midnight-ui --example native_large_window -- WIDTHxHEIGHT` (logical pixels)
//!
//! It prints the snapshot's size against the window's physical size, then how a Details
//! row icon, a Thumbnails tile's icon (an entry without a preview), a Thumbnails preview
//! and a drive bar icon draw an image prepared at their own size in screen pixels. The
//! icons are made at the edges the host asks the platform's icon provider for
//! (`midnight_ui::icon_view`), which both providers deliver exactly; the preview at its
//! drawn box. `MIDNIGHT_UI_DENSITY=1` selects touch density, `MIDNIGHT_PROBE_THUMBNAIL_SIZE`
//! the thumbnail size, and `MIDNIGHT_PROBE_ICON_LIMIT` the largest artwork the platform
//! has (Windows 256): a tile icon asked for above it is made at that size. Each first shows a solid marker, whose drawn box gives that size; then a
//! checkerboard of single pixels exactly that size. `exact` is the share of the box whose
//! pixels keep the checkerboard: 1.000 is every image pixel on its own screen pixel; an
//! image drawn smaller and stretched, or between pixels, blurs it to grey. With
//! `MIDNIGHT_UI_RENDER_DIR` set, each snapshot is also written there as a bitmap.
//!
//! With `MIDNIGHT_PROBE_REAL_ICONS` set, the checkerboards give way to the platform's own
//! folder (or, with `MIDNIGHT_PROBE_REAL_ICON_TYPE`, a file type's) and drive artwork,
//! loaded through its icon provider at the edge the backend asks
//! for (`IconService::icon_edge`) and premultiplied as the presenter keeps it: the Details
//! row's, the tile's and the drive bar's. Each box is first snapshotted under a
//! transparent icon of the artwork's size, and `exact` is the share of the box equal to the
//! artwork composited over it, one image pixel per screen pixel. The probe ends there.
//!
//! Then the application icon: the host's fitted copies (`AppBranding.fitted`, for the
//! toolbar's About button and the Options page) and the About sky's frames
//! (`AboutView.logo-frames`) are replaced by a ring of one marker color around a
//! checkerboard, made at the size asked for. The Options page and About are opened in
//! turn; each icon's ring gives its box, and `exact` is the share of the box drawn as
//! made. About is measured in three snapshots, as its clouds may pass over the icon.
//!
//! Last, with `MIDNIGHT_PROBE_PHOTOS` naming a folder of real photos (raw RGBA after a
//! little-endian width and height, at least 1024 pixels wide: `photo-3x2.rgba`,
//! `photo-2x1.rgba`), each is scaled to the size the host requests for the Thumbnails
//! tile (the thumbnail cache's next size at or above the tile's preview edge in screen
//! pixels) and shown as its preview: a solid marker of the frame's size first gives its
//! drawn box, then `exact` is the share of that box equal (within 2 per channel) to the
//! host's copy fitted to it (`midnight_ui::preview_fit::fitted`). `MIDNIGHT_PROBE_NO_FIT=1` leaves the fit out, as
//! before it existed: the renderer then reduces the frame itself.
//!
//! Or, with `MIDNIGHT_PROBE_ACTION_ICON` set, an embedded operation dialog: its title
//! shows host action artwork, made at the edge the host asks for (the largest action
//! box, `icon_view`'s `action`). The artwork's every pixel has green 255, which any
//! reduction keeps, so those pixels give its drawn box; `exact` is the share of the box
//! equal (within 2 per channel) to the host's copy fitted to it
//! (`midnight_ui::preview_fit::fitted`). `MIDNIGHT_PROBE_NO_FIT=1` leaves the fit out.
#[path = "../tests/support/bitmap.rs"]
mod bitmap;

use midnight_core::{IconKey, IconService};
use midnight_ui::{
    AboutView, AppBranding, FileRow, LocationRole, LocationRow, MainWindow, OperationPresentation,
};
use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use std::{
    cell::RefCell,
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

/// The row whose icon is measured: not the cursor row, whose highlight would tint it.
const MEASURED: usize = 3;
/// The Thumbnails row whose tile icon (a folder, without a preview) is measured: in the
/// first row of tiles, beside the cursor's, so it is in view at every thumbnail size.
const TILE_ICON: usize = 1;

fn image(width: u32, height: u32, pixel: impl Fn(u32, u32) -> Rgba8Pixel) -> Image {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
    let pixels = buffer.make_mut_slice();
    for y in 0..height {
        for x in 0..width {
            pixels[(y * width + x) as usize] = pixel(x, y);
        }
    }
    Image::from_rgba8(buffer)
}

fn marker(edge: u32) -> Image {
    image(edge, edge, |_, _| Rgba8Pixel::new(255, 0, 255, 255))
}

/// The drive bar's marker, in another color than the panels' markers.
fn drive_marker(edge: u32) -> Image {
    image(edge, edge, |_, _| Rgba8Pixel::new(0, 255, 255, 255))
}

/// A marker of `frame`'s size.
fn marker_like(frame: &SharedPixelBuffer<Rgba8Pixel>) -> Image {
    image(frame.width(), frame.height(), |_, _| {
        Rgba8Pixel::new(255, 0, 255, 255)
    })
}

fn is_marker(p: Rgba8Pixel) -> bool {
    p.r > 235 && p.g < 30 && p.b > 235
}

fn is_drive_marker(p: Rgba8Pixel) -> bool {
    p.r < 30 && p.g > 235 && p.b > 235
}

/// The left panel's drive bar with one drive, whose icon is `icon`.
fn drives(icon: Image) -> ModelRc<LocationRow> {
    ModelRc::new(VecModel::from(vec![LocationRow {
        identity: "drive".into(),
        kind: LocationRole::Drive,
        label: "C:".into(),
        compact_label: "C".into(),
        is_drive: true,
        icon,
        ..Default::default()
    }]))
}

fn checkerboard(width: u32, height: u32) -> Image {
    image(width, height, |x, y| {
        let value = if (x + y) % 2 == 0 { 255 } else { 0 };
        Rgba8Pixel::new(value, value, value, 255)
    })
}

/// The ring colors: the first fitted size asked for, every later one, the About sky.
const RINGS: [(u8, u8, u8); 3] = [(255, 128, 0), (0, 160, 255), (255, 0, 128)];

/// A `size` px square: a one-pixel ring of `ring` around a single-pixel checkerboard.
fn ringed(size: u32, (r, g, b): (u8, u8, u8)) -> SharedPixelBuffer<Rgba8Pixel> {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(size, size);
    for (index, pixel) in buffer.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (index as u32 % size, index as u32 / size);
        *pixel = if x == 0 || y == 0 || x + 1 == size || y + 1 == size {
            Rgba8Pixel::new(r, g, b, 255)
        } else {
            let value = if (x + y) % 2 == 0 { 255 } else { 0 };
            Rgba8Pixel::new(value, value, value, 255)
        };
    }
    buffer
}

/// The About sky's frames: `steps` cells of a ringed square, each a row taller.
fn ringed_frames(size: u32, steps: u32) -> Image {
    let square = ringed(size, RINGS[2]);
    let mut frames = SharedPixelBuffer::<Rgba8Pixel>::new(size, steps * (size + 1));
    for cell in frames
        .make_mut_slice()
        .chunks_exact_mut((size * (size + 1)) as usize)
    {
        cell[..(size * size) as usize].copy_from_slice(square.as_slice());
    }
    Image::from_rgba8(frames)
}

fn near(p: Rgba8Pixel, (r, g, b): (u8, u8, u8)) -> bool {
    [p.r.abs_diff(r), p.g.abs_diff(g), p.b.abs_diff(b)]
        .iter()
        .all(|&d| d <= 24)
}

/// The bounding box of `ring` pixels in the snapshot: (x, y, width, height).
fn ring_box(
    snapshot: &SharedPixelBuffer<Rgba8Pixel>,
    ring: (u8, u8, u8),
) -> Option<(u32, u32, u32, u32)> {
    let width = snapshot.width();
    let mut found: Option<(u32, u32, u32, u32)> = None;
    for (index, &p) in snapshot.as_slice().iter().enumerate() {
        if near(p, ring) {
            let (x, y) = (index as u32 % width, index as u32 / width);
            found = Some(match found {
                None => (x, y, x, y),
                Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
            });
        }
    }
    found.map(|(x0, y0, x1, y1)| (x0, y0, x1 - x0 + 1, y1 - y0 + 1))
}

/// The share of the box's pixels drawn as the ringed square of its size made them.
fn ringed_exact(
    snapshot: &SharedPixelBuffer<Rgba8Pixel>,
    (x0, y0, w, h): (u32, u32, u32, u32),
    ring: (u8, u8, u8),
) -> f64 {
    let width = snapshot.width();
    let pixels = snapshot.as_slice();
    let mut kept = 0;
    for y in 0..h {
        for x in 0..w {
            let p = pixels[((y0 + y) * width + x0 + x) as usize];
            let ok = if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                near(p, ring)
            } else {
                let value = if (x + y) % 2 == 0 { 255 } else { 0 };
                near(p, (value, value, value))
            };
            if ok {
                kept += 1;
            }
        }
    }
    f64::from(kept) / f64::from(w * h)
}

/// Prints one fitted icon's box, the size it was made at and how exactly it is drawn.
fn report(
    snapshot: &SharedPixelBuffer<Rgba8Pixel>,
    name: &str,
    ring: (u8, u8, u8),
    made: i32,
) -> Result<(), String> {
    let found = ring_box(snapshot, ring).ok_or(format!("no {name} ring"))?;
    println!(
        "{name} {}x{} at ({}, {}), made at {made}: exact {:.3}",
        found.2,
        found.3,
        found.0,
        found.1,
        ringed_exact(snapshot, found, ring)
    );
    Ok(())
}

fn rows(preview: bool) -> Rc<VecModel<FileRow>> {
    let mut rows = vec![FileRow {
        identity: "parent".into(),
        name: "..".into(),
        parent_entry: true,
        directory: true,
        cursor: true,
        ..Default::default()
    }];
    rows.extend((1..60).map(|index| {
        FileRow {
            identity: format!("entry-{index}").into(),
            name: if index < 8 {
                format!("Folder {index} — Projekt Ünïcode")
            } else {
                format!("report-{index:03}-quarterly summary (final).txt")
            }
            .into(),
            directory: index < 8,
            size: if index < 8 {
                "<DIR>".into()
            } else {
                format!("{},{:03}", index * 37, index * 113 % 1000).into()
            },
            modified_date: "12/07/2026".into(),
            modified_time: "10:42:17 AM".into(),
            preview: preview && index == MEASURED,
            ..Default::default()
        }
    }));
    Rc::new(VecModel::from(rows))
}

/// Shows `icon` as row `index`'s icon.
fn set_row_icon(model: &VecModel<FileRow>, index: usize, icon: Image) {
    let mut row = model.row_data(index).unwrap();
    row.icon = icon;
    model.set_row_data(index, row);
}

/// The bounding box of marker pixels among columns `columns`: (x, y, width, height).
fn marker_box(
    snapshot: &SharedPixelBuffer<Rgba8Pixel>,
    columns: std::ops::Range<u32>,
    is_marker: fn(Rgba8Pixel) -> bool,
) -> Option<(u32, u32, u32, u32)> {
    let width = snapshot.width();
    let pixels = snapshot.as_slice();
    let mut found: Option<(u32, u32, u32, u32)> = None;
    for y in 0..snapshot.height() {
        for x in columns.clone() {
            let p = pixels[(y * width + x) as usize];
            if is_marker(p) {
                found = Some(match found {
                    None => (x, y, x, y),
                    Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
                });
            }
        }
    }
    found.map(|(x0, y0, x1, y1)| (x0, y0, x1 - x0 + 1, y1 - y0 + 1))
}

/// The share of `area`'s pixels that keep the checkerboard drawn from its corner.
fn exact(snapshot: &SharedPixelBuffer<Rgba8Pixel>, (x0, y0, w, h): (u32, u32, u32, u32)) -> f64 {
    let width = snapshot.width();
    let pixels = snapshot.as_slice();
    let mut kept = 0;
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            let p = pixels[(y * width + x) as usize];
            let expected = if (x - x0 + y - y0) % 2 == 0 { 255 } else { 0 };
            if [p.r, p.g, p.b].iter().all(|&c| c.abs_diff(expected) <= 24) {
                kept += 1;
            }
        }
    }
    f64::from(kept) / f64::from(w * h)
}

/// The thumbnail cache's sizes (`midnight_thumbnail_host::cache::RESOLUTION_EDGES`).
const CACHE_EDGES: [u32; 8] = [96, 128, 192, 256, 384, 512, 768, 1024];

/// `photo` scaled to the frame the host delivers for a preview edge of `edge` screen
/// pixels: its longer side the cache's next size at or above it.
fn delivered(photo: &SharedPixelBuffer<Rgba8Pixel>, edge: f32) -> SharedPixelBuffer<Rgba8Pixel> {
    let wanted = edge.ceil() as u32;
    let side = CACHE_EDGES
        .into_iter()
        .find(|&e| e >= wanted)
        .unwrap_or(1024);
    let scale = side as f32 / photo.width().max(photo.height()) as f32;
    let (width, height) = (
        (photo.width() as f32 * scale).round() as i32,
        (photo.height() as f32 * scale).round() as i32,
    );
    midnight_ui::preview_fit::fitted(&Image::from_rgba8(photo.clone()), width, height)
        .to_rgba8()
        .expect("a delivered frame")
}

/// A preview frame: raw RGBA after its width and height (little-endian `u32`s).
fn load_frame(path: &Path) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let bytes = std::fs::read(path).ok()?;
    let width = u32::from_le_bytes(bytes.get(0..4)?.try_into().ok()?);
    let height = u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?);
    let pixels = bytes.get(8..)?;
    (pixels.len() == width as usize * height as usize * 4)
        .then(|| SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(pixels, width, height))
}

/// Action artwork of `edge` pixels whose every pixel has green 255 and alternating red
/// and blue: a reduction blends them but keeps green 255.
fn action_art(edge: u32) -> Image {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(edge, edge);
    for (index, pixel) in buffer.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (index as u32 % edge, index as u32 / edge);
        let on = (x + y) % 2 == 0;
        *pixel = Rgba8Pixel::new(
            if on { 30 } else { 180 },
            255,
            ((x * 23 + y * 11) % 150) as u8 + 20,
            255,
        );
    }
    Image::from_rgba8(buffer)
}

/// The bounding box of the action artwork's pixels (green 255, red and blue at most 200).
fn action_box(snapshot: &SharedPixelBuffer<Rgba8Pixel>) -> Option<(u32, u32, u32, u32)> {
    let width = snapshot.width();
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (index, p) in snapshot.as_slice().iter().enumerate() {
        if p.g == 255 && p.r <= 200 && p.b <= 200 {
            let (x, y) = (index as u32 % width, index as u32 / width);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    (x0 <= x1).then(|| (x0, y0, x1 - x0 + 1, y1 - y0 + 1))
}

/// The share of `area`'s pixels equal, within 2 per channel, to `expected` from its corner.
fn matching(
    snapshot: &SharedPixelBuffer<Rgba8Pixel>,
    (x0, y0, w, h): (u32, u32, u32, u32),
    expected: &SharedPixelBuffer<Rgba8Pixel>,
) -> f64 {
    if (expected.width(), expected.height()) != (w, h) {
        return 0.0;
    }
    let width = snapshot.width();
    let pixels = snapshot.as_slice();
    let wanted = expected.as_slice();
    let mut kept = 0;
    for y in 0..h {
        for x in 0..w {
            let p = pixels[((y0 + y) * width + x0 + x) as usize];
            let e = wanted[(y * w + x) as usize];
            if p.r.abs_diff(e.r) <= 2 && p.g.abs_diff(e.g) <= 2 && p.b.abs_diff(e.b) <= 2 {
                kept += 1;
            }
        }
    }
    f64::from(kept) / f64::from(w * h)
}

fn save(snapshot: &SharedPixelBuffer<Rgba8Pixel>, name: &str) {
    if !bitmap::enabled(name) {
        return;
    }
    let pixels = snapshot
        .as_slice()
        .iter()
        .map(|p| slint::Rgb8Pixel {
            r: p.r,
            g: p.g,
            b: p.b,
        })
        .collect::<Vec<_>>();
    bitmap::snapshot(
        &pixels,
        snapshot.width() as usize,
        snapshot.height() as usize,
        name,
    );
}

/// The edge the platform's icon provider is asked for an icon drawn at `drawn` device
/// pixels (`IconService::icon_edge`), as the backend asks it.
fn provider_edge(drawn: u16) -> u16 {
    midnight_platform::LocalFileSystem::new(None).icon_edge(drawn)
}

/// The platform's artwork for `key` drawn at `drawn` device pixels, loaded as the backend
/// loads it (on a thread of its own) and premultiplied as the presenter keeps it.
fn real_icon(key: IconKey, drawn: u16) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let pixels = std::thread::spawn(move || {
        let icons = midnight_platform::LocalFileSystem::new(None);
        icons
            .load_icon(&key.sized(icons.icon_edge(drawn)))
            .ok()
            .flatten()
    })
    .join()
    .ok()??;
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        &pixels.rgba,
        pixels.width,
        pixels.height,
    );
    for pixel in buffer.make_mut_slice() {
        let alpha = u16::from(pixel.a);
        let premultiply = |channel: u8| ((u16::from(channel) * alpha + 127) / 255) as u8;
        (pixel.r, pixel.g, pixel.b) = (
            premultiply(pixel.r),
            premultiply(pixel.g),
            premultiply(pixel.b),
        );
    }
    Some(buffer)
}

/// A fully transparent image of `art`'s size.
fn clear(art: &SharedPixelBuffer<Rgba8Pixel>) -> Image {
    Image::from_rgba8_premultiplied(SharedPixelBuffer::new(art.width(), art.height()))
}

/// The snapshot's pixels in `area`, row by row.
fn region(
    snapshot: &SharedPixelBuffer<Rgba8Pixel>,
    (x0, y0, w, h): (u32, u32, u32, u32),
) -> Vec<Rgba8Pixel> {
    let width = snapshot.width();
    let pixels = snapshot.as_slice();
    (y0..y0 + h)
        .flat_map(|y| (x0..x0 + w).map(move |x| pixels[(y * width + x) as usize]))
        .collect()
}

/// The share of `area` equal (within 3 per channel) to the premultiplied `art`, one image
/// pixel per screen pixel from the area's corner, over `background` (the area's pixels
/// before). An area of another size than the art is not one to one: 0.
fn composited(
    snapshot: &SharedPixelBuffer<Rgba8Pixel>,
    area: (u32, u32, u32, u32),
    art: &SharedPixelBuffer<Rgba8Pixel>,
    background: &[Rgba8Pixel],
) -> f64 {
    let (_, _, w, h) = area;
    if (w, h) != (art.width(), art.height()) || background.len() != (w * h) as usize {
        return 0.0;
    }
    let drawn = region(snapshot, area);
    let kept = drawn
        .iter()
        .zip(art.as_slice())
        .zip(background)
        .filter(|((seen, icon), under)| {
            let over = |top: u8, bottom: u8| {
                u16::from(top) + (u16::from(bottom) * (255 - u16::from(icon.a)) + 127) / 255
            };
            [
                (seen.r, over(icon.r, under.r)),
                (seen.g, over(icon.g, under.g)),
                (seen.b, over(icon.b, under.b)),
            ]
            .iter()
            .all(|(seen, expected)| u16::from(*seen).abs_diff(*expected) <= 3)
        })
        .count();
    kept as f64 / f64::from(w * h)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let size = std::env::args()
        .nth(1)
        .ok_or("usage: native_large_window WIDTHxHEIGHT")?;
    let (width, height) = size
        .split_once('x')
        .and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?)))
        .ok_or("expected WIDTHxHEIGHT")?;
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .with_winit_window_attributes_hook(|attributes| attributes.with_active(false))
        .renderer_name("femtovg-wgpu".into())
        .select()?;
    let window = MainWindow::new()?;
    window.invoke_apply_fonts("".into(), 13, 15);
    // MIDNIGHT_UI_DENSITY=1 selects touch density (larger drive bar icons).
    if let Ok(density) = std::env::var("MIDNIGHT_UI_DENSITY") {
        window.set_density_index(density.parse()?);
    }
    window.set_left_locations(drives(drive_marker(512)));
    let (left, right) = (rows(false), rows(true));
    window.set_left_rows(ModelRc::from(left.clone()));
    window.set_right_rows(ModelRc::from(right.clone()));
    window.set_left_view_mode(0);
    window.set_right_view_mode(2);
    if let Ok(size) = std::env::var("MIDNIGHT_PROBE_THUMBNAIL_SIZE") {
        window.set_thumbnail_size(size.parse()?);
    }
    let icon_limit: u32 = match std::env::var("MIDNIGHT_PROBE_ICON_LIMIT") {
        Ok(limit) => limit.parse()?,
        Err(_) => u32::MAX,
    };
    window
        .window()
        .set_size(slint::LogicalSize::new(width, height));
    let set_icon = |model: &VecModel<FileRow>, icon: Image| set_row_icon(model, MEASURED, icon);
    // The fitted icons: the first size asked for (the toolbar's) has one ring color, any
    // later size (the Options page's) another.
    let sizes = Rc::new(RefCell::new(Vec::<i32>::new()));
    let asked = sizes.clone();
    window.global::<AppBranding>().on_fitted(move |_, pixels| {
        let Ok(size) = u32::try_from(pixels) else {
            return Image::default();
        };
        let mut asked = asked.borrow_mut();
        if !asked.contains(&pixels) {
            asked.push(pixels);
        }
        let color = asked.iter().position(|&s| s == pixels).unwrap_or(0).min(1);
        Image::from_rgba8(ringed(size, RINGS[color]))
    });
    window
        .global::<AboutView>()
        .on_logo_frames(
            |_, pixels, steps| match (u32::try_from(pixels), u32::try_from(steps)) {
                (Ok(size), Ok(steps)) if size > 2 && steps > 0 => ringed_frames(size, steps),
                _ => Image::default(),
            },
        );
    if std::env::var_os("MIDNIGHT_PROBE_NO_FIT").is_none() {
        midnight_ui::preview_fit::install(&window);
    }
    let photos: Vec<(&str, SharedPixelBuffer<Rgba8Pixel>)> =
        std::env::var_os("MIDNIGHT_PROBE_PHOTOS")
            .map(|folder| {
                ["photo-3x2.rgba", "photo-2x1.rgba"]
                    .into_iter()
                    .filter_map(|name| Some((name, load_frame(&Path::new(&folder).join(name))?)))
                    .collect()
            })
            .unwrap_or_default();
    let photo_box = RefCell::new(None);
    let action_icon = std::env::var_os("MIDNIGHT_PROBE_ACTION_ICON").is_some();
    let action = RefCell::new(None::<Image>);
    let jump = std::cell::Cell::new(None::<u32>);
    let frames = RefCell::new(Vec::<(&str, SharedPixelBuffer<Rgba8Pixel>)>::new());
    set_icon(&left, marker(512));
    set_icon(&right, marker(1024));
    set_row_icon(&right, TILE_ICON, drive_marker(512));
    let outcome = Rc::new(RefCell::new(Ok::<(), String>(())));
    let result = outcome.clone();
    let weak = window.as_weak();
    let boxes = RefCell::new(None);
    let real_icons = std::env::var_os("MIDNIGHT_PROBE_REAL_ICONS").is_some();
    // The Details and tile icons' type: a folder, or a file of the extension named
    // (`none` for a file without one).
    let real_key = match std::env::var("MIDNIGHT_PROBE_REAL_ICON_TYPE") {
        Ok(extension) if extension == "none" => IconKey::file(),
        Ok(extension) => IconKey {
            extension: Some(extension.into()),
            ..IconKey::file()
        },
        Err(_) => IconKey::folder(),
    };
    let real = RefCell::new(Vec::<SharedPixelBuffer<Rgba8Pixel>>::new());
    let backgrounds = RefCell::new(Vec::<Vec<Rgba8Pixel>>::new());
    let timer = slint::Timer::default();
    let mut step = 0;
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(800),
        move || {
            let Some(window) = weak.upgrade() else { return };
            let run = || -> Result<bool, String> {
                let snapshot = window.window().take_snapshot().map_err(|e| e.to_string())?;
                let physical = window.window().size();
                let scale = window.window().scale_factor();
                let half = snapshot.width() / 2;
                match step {
                    // Let fonts and the first layout settle; the tile icon's marker is
                    // the size its icon is delivered at, which may be less than its box.
                    0 => {
                        let edge = midnight_ui::icon_view(&window).edges.tile;
                        let made = if real_icons {
                            u32::from(provider_edge(edge))
                        } else {
                            u32::from(edge).min(icon_limit)
                        };
                        set_row_icon(&right, TILE_ICON, drive_marker(made));
                    }
                    1 => {
                        println!(
                            "window {width}x{height} logical at {scale}: physical {}x{}, \
                             snapshot {}x{}",
                            physical.width,
                            physical.height,
                            snapshot.width(),
                            snapshot.height()
                        );
                        save(&snapshot, "native-large-window-markers");
                        let icon = marker_box(&snapshot, 0..half, is_marker)
                            .ok_or("no Details icon marker in the left panel")?;
                        let tile = marker_box(&snapshot, half..snapshot.width(), is_marker)
                            .ok_or("no Thumbnails marker in the right panel")?;
                        let drive = marker_box(&snapshot, 0..half, is_drive_marker)
                            .ok_or("no drive bar marker in the left panel")?;
                        let tile_icon =
                            marker_box(&snapshot, half..snapshot.width(), is_drive_marker)
                                .ok_or("no Thumbnails tile icon marker in the right panel")?;
                        let edges = midnight_ui::icon_view(&window).edges;
                        println!(
                            "details icon box {icon:?}, thumbnail box {tile:?}, tile icon box \
                             {tile_icon:?}, drive icon box {drive:?}; icon edges asked for: \
                             entry {}, tile {}, location {}",
                            edges.entry, edges.tile, edges.location
                        );
                        let (entry, tile_edge, location) = (
                            u32::from(edges.entry),
                            u32::from(edges.tile).min(icon_limit),
                            u32::from(edges.location),
                        );
                        *boxes.borrow_mut() = Some((icon, tile, tile_icon, drive));
                        if real_icons {
                            // The platform's own folder and drive artwork, as the backend
                            // requests it; first transparent stand-ins of its size, so
                            // the next snapshot shows what each icon is drawn over.
                            let loaded = [
                                (real_key.clone(), edges.entry),
                                (real_key.clone(), edges.tile),
                                (IconKey::drive(), edges.location),
                            ]
                            .map(|(key, drawn)| real_icon(key, drawn));
                            let [Some(entry), Some(tile_art), Some(location)] = loaded else {
                                return Err("the platform delivered no folder or drive icon".into());
                            };
                            set_icon(&left, clear(&entry));
                            set_row_icon(&right, TILE_ICON, clear(&tile_art));
                            window.set_left_locations(drives(clear(&location)));
                            *real.borrow_mut() = vec![entry, tile_art, location];
                            return Ok(false);
                        }
                        set_icon(&left, checkerboard(entry, entry));
                        set_icon(&right, checkerboard(tile.2, tile.3));
                        set_row_icon(&right, TILE_ICON, checkerboard(tile_edge, tile_edge));
                        window.set_left_locations(drives(checkerboard(location, location)));
                    }
                    // The backgrounds under the real icons' boxes, then the icons.
                    2 if real_icons => {
                        let (icon, _, tile_icon, drive) =
                            boxes.borrow().ok_or("no marker boxes")?;
                        let real = real.borrow();
                        *backgrounds.borrow_mut() = [icon, tile_icon, drive]
                            .iter()
                            .map(|area| region(&snapshot, *area))
                            .collect();
                        set_icon(&left, Image::from_rgba8_premultiplied(real[0].clone()));
                        set_row_icon(
                            &right,
                            TILE_ICON,
                            Image::from_rgba8_premultiplied(real[1].clone()),
                        );
                        window.set_left_locations(drives(Image::from_rgba8_premultiplied(
                            real[2].clone(),
                        )));
                    }
                    3 if real_icons => {
                        save(&snapshot, "native-large-window-real-icons");
                        let (icon, _, tile_icon, drive) =
                            boxes.borrow().ok_or("no marker boxes")?;
                        let real = real.borrow();
                        let backgrounds = backgrounds.borrow();
                        for (index, (name, area)) in
                            [("details", icon), ("tile", tile_icon), ("drive", drive)]
                                .into_iter()
                                .enumerate()
                        {
                            let art = &real[index];
                            println!(
                                "real {name} icon {}x{} in box {}x{}: exact {:.3}",
                                art.width(),
                                art.height(),
                                area.2,
                                area.3,
                                composited(&snapshot, area, art, &backgrounds[index])
                            );
                        }
                        return Ok(true);
                    }
                    2 => {
                        save(&snapshot, "native-large-window-checkerboards");
                        let (icon, tile, tile_icon, drive) =
                            boxes.borrow().ok_or("no marker boxes")?;
                        println!(
                            "details icon {}x{}: exact {:.3}; thumbnail {}x{}: exact {:.3}; \
                             tile icon {}x{}: exact {:.3}; drive icon {}x{}: exact {:.3}",
                            icon.2,
                            icon.3,
                            exact(&snapshot, icon),
                            tile.2,
                            tile.3,
                            exact(&snapshot, tile),
                            tile_icon.2,
                            tile_icon.3,
                            exact(&snapshot, tile_icon),
                            drive.2,
                            drive.3,
                            exact(&snapshot, drive)
                        );
                        let made = sizes.borrow().first().copied().unwrap_or(0);
                        report(&snapshot, "toolbar About icon", RINGS[0], made)?;
                        window.set_options_topic_index(1);
                        window.set_options_open(true);
                    }
                    // Let the Options page lay out.
                    3 => {}
                    4 => {
                        save(&snapshot, "native-large-window-options");
                        let asked = sizes.borrow().clone();
                        println!("fitted sizes asked for: {asked:?}");
                        let made = asked.get(1).copied().unwrap_or(0);
                        report(&snapshot, "Options icon", RINGS[1], made)?;
                        window.set_options_open(false);
                        window.set_about_open(true);
                    }
                    // Let About lay out.
                    5 => {}
                    6..=8 => {
                        save(&snapshot, &format!("native-large-window-about-{step}"));
                        let ring = ring_box(&snapshot, RINGS[2]).ok_or("no About icon ring")?;
                        println!(
                            "About icon {}x{} at ({}, {}): exact {:.3}",
                            ring.2,
                            ring.3,
                            ring.0,
                            ring.1,
                            ringed_exact(&snapshot, ring, RINGS[2])
                        );
                        if step == 8 && action_icon {
                            window.set_about_open(false);
                            let edge = u32::from(midnight_ui::icon_view(&window).edges.action);
                            let art = action_art(edge);
                            let operation = window.global::<OperationPresentation>();
                            operation.set_title_text("Copy".into());
                            operation.set_confirm_text("Copy".into());
                            operation.set_body("Copy 1 file to the other panel".into());
                            operation.set_native_icon(art.clone());
                            operation.set_token("probe".into());
                            operation.set_active(true);
                            // The overlay opens its popup when a form begins.
                            operation.set_begin_revision(operation.get_begin_revision() + 1);
                            println!("action artwork asked for at {edge} pixels");
                            *action.borrow_mut() = Some(art);
                            jump.set(Some(100));
                        } else if step == 8 {
                            window.set_about_open(false);
                            let edge = midnight_ui::tile_preview_edges(&window)[1] as f32 * scale;
                            *frames.borrow_mut() = photos
                                .iter()
                                .map(|(name, photo)| (*name, delivered(photo, edge)))
                                .collect();
                            let frames = frames.borrow();
                            let Some((_, frame)) = frames.first() else {
                                return Ok(true);
                            };
                            println!("preview edge {edge} screen pixels");
                            set_icon(&right, marker_like(frame));
                        }
                    }
                    // Each photo: its marker's box, then the photo drawn in it.
                    9..=99 => {
                        let index = ((step - 9) / 2) as usize;
                        let frames = frames.borrow();
                        let (name, frame) = frames.get(index).ok_or("no photo left")?;
                        if (step - 9) % 2 == 0 {
                            let found = marker_box(&snapshot, half..snapshot.width(), is_marker)
                                .ok_or("no photo marker in the right panel")?;
                            *photo_box.borrow_mut() = Some(found);
                            set_icon(&right, Image::from_rgba8(frame.clone()));
                        } else {
                            save(&snapshot, &format!("native-large-window-{name}"));
                            let area = photo_box.borrow().ok_or("no photo box")?;
                            // A copy of its own, so the timing includes the fit.
                            let fresh = Image::from_rgba8(SharedPixelBuffer::clone_from_slice(
                                frame.as_bytes(),
                                frame.width(),
                                frame.height(),
                            ));
                            let started = Instant::now();
                            let fitted = midnight_ui::preview_fit::fitted(
                                &fresh,
                                area.2 as i32,
                                area.3 as i32,
                            );
                            let took = started.elapsed();
                            let expected = fitted.to_rgba8().ok_or("no fitted pixels")?;
                            println!(
                                "{name}: frame {}x{} drawn in {}x{} at ({}, {}): exact {:.3} \
                                 (fit made in {:.2} ms)",
                                frame.width(),
                                frame.height(),
                                area.2,
                                area.3,
                                area.0,
                                area.1,
                                matching(&snapshot, area, &expected),
                                took.as_secs_f64() * 1000.0
                            );
                            let Some((_, next)) = frames.get(index + 1) else {
                                return Ok(true);
                            };
                            set_icon(&right, marker_like(next));
                        }
                    }
                    // The operation dialog's title icon: let it lay out, then measure.
                    100 => {}
                    101 => {
                        save(&snapshot, "native-large-window-action-icon");
                        let area = action_box(&snapshot).ok_or("no action artwork shown")?;
                        let art = action.borrow().clone().ok_or("no action artwork")?;
                        let fitted =
                            midnight_ui::preview_fit::fitted(&art, area.2 as i32, area.3 as i32);
                        let expected = fitted.to_rgba8().ok_or("no fitted pixels")?;
                        println!(
                            "operation dialog icon {}x{} drawn in {}x{} at ({}, {}): exact {:.3}",
                            art.size().width,
                            art.size().height,
                            area.2,
                            area.3,
                            area.0,
                            area.1,
                            matching(&snapshot, area, &expected)
                        );
                        return Ok(true);
                    }
                    _ => return Err("the probe ran past its last step".into()),
                }
                Ok(false)
            };
            match run() {
                Ok(false) => step = jump.take().unwrap_or(step + 1),
                Ok(true) => slint::quit_event_loop().unwrap(),
                Err(error) => {
                    *result.borrow_mut() = Err(error);
                    slint::quit_event_loop().unwrap();
                }
            }
        },
    );
    window.run()?;
    let result = outcome.borrow().clone();
    result.map_err(Into::into)
}
