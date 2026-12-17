//! A photo's details in the image viewer, through the installed image viewer plugin
//! (manifest protocol 3): a generated JPEG carries an EXIF block (camera, aperture, ISO,
//! capture time and a GPS position, all generic). Pointing at the image gives its size
//! and capture time; the Exif button's tooltip summarises the details, one line each,
//! leaving out what the photo lacks; the button opens the panel with those rows; Open in
//! Google Maps hands `https://www.google.com/maps?q=<lat>,<lon>` to the desktop stand-in
//! (`Launch::OpenUrl`, nothing starts) and the status line says so; a click in a value,
//! Ctrl+A and Ctrl+C copy it; Escape from that value closes the panel first and leaves
//! the viewer open. A PNG without EXIF has no Exif button and its tooltip gives only the
//! size.
use crate::{
    Context,
    app::{App, Config},
    encode, input,
    launches::Launch,
    panel, viewers_stage,
    viewers_support::{self as support, Failures, Viewing, generated},
};
use i_slint_core::items::AccessibleRole;
use midnight_core::PaneId;
use slint::{Model, platform::Key};
use std::time::Duration;

pub const TIMEOUT: Duration = Duration::from_secs(5 * 60);
const OPEN_LIMIT: Duration = Duration::from_secs(60);
const STEP: Duration = Duration::from_secs(15);
const PHOTO: &str = "photo.jpg";
const PLAIN: &str = "plain.png";
const MAP: &str = "https://www.google.com/maps?q=-33.856783,151.215297";
/// The Exif button's tooltip lines before its "Click for…" line: no lens, exposure time
/// or focal length in this photo, so neither the lens nor those parts show.
const SUMMARY: &str = "Taken 2024-05-17 09:05:03\nExample X100\nf/2.8 · ISO 400\n64 × 48 pixels\nTaken at 33.856783° S, 151.215297° E";

pub fn photo(context: &mut Context) -> Result<(), String> {
    viewers_stage::run(context, TIMEOUT, run)
}

fn run(context: &mut Context) -> Result<(), String> {
    let root = context.work.join("photo");
    let jpeg = encode::jpeg(8, 6, |x, y| ((x + y) * 20) as u8);
    // The APP1 segment goes directly after the start-of-image marker.
    let mut tagged = jpeg[..2].to_vec();
    let mut segment = b"Exif\0\0".to_vec();
    segment.extend(exif_block());
    tagged.extend_from_slice(&[0xFF, 0xE1]);
    tagged.extend_from_slice(&((segment.len() + 2) as u16).to_be_bytes());
    tagged.extend(segment);
    tagged.extend_from_slice(&jpeg[2..]);
    generated::write(&root, PHOTO, tagged)?;
    generated::write(
        &root,
        PLAIN,
        encode::png(64, 48, |x, y| [x as u8, y as u8, 90]),
    )?;
    let mut app = App::start(Config {
        desktop: true,
        plugins: Some(context.work.join("plugins")),
        ..Config::new(&root, &context.work)
    });
    let failures = Failures::default();
    failures.check("a photo's details", with_viewer(&mut app, PHOTO, details));
    failures.check(
        "an image without details",
        with_viewer(&mut app, PLAIN, plain),
    );
    app.shutdown()?;
    failures.finish(context)
}

fn with_viewer(
    app: &mut App,
    file: &str,
    check: fn(&mut App, &Viewing) -> Result<(), String>,
) -> Result<(), String> {
    panel::select_row(app, PaneId::Left, file)?;
    let viewing = support::view(app, false, OPEN_LIMIT)?;
    let result = viewing.result.clone().and_then(|()| {
        viewing.wait(app, "the image", STEP, |window| {
            !window.get_image_tip().is_empty()
        })?;
        check(app, &viewing)
    });
    let closed = viewing.close(app);
    result
        .map_err(|error| format!("{file}: {error}"))
        .and(closed)
}

fn details(app: &mut App, viewing: &Viewing) -> Result<(), String> {
    let window = &viewing.window;
    let tip = window.get_image_tip();
    if tip != "64 × 48 pixels · Taken 2024-05-17 09:05:03" {
        return Err(format!("the image's tooltip is \"{tip}\""));
    }
    let summary = window.get_photo_tip();
    if summary != SUMMARY {
        return Err(format!("the Exif button's tooltip is {summary:?}"));
    }
    input::click_button(viewing.slint(), "Photo details")?;
    viewing.wait(app, "the Exif panel", STEP, |window| {
        window.get_photo_open()
    })?;
    let rows: Vec<(String, String)> = window
        .get_photo_fields()
        .iter()
        .map(|field| (field.label.to_string(), field.value.to_string()))
        .collect();
    let expected = [
        ("Camera", "Example X100"),
        ("Taken", "2024-05-17 09:05:03"),
        ("Aperture", "f/2.8"),
        ("ISO", "ISO 400"),
        ("Dimensions", "64 × 48 pixels"),
        ("Location", "33.856783° S, 151.215297° E"),
    ];
    if rows
        .iter()
        .map(|(label, value)| (label.as_str(), value.as_str()))
        .ne(expected)
    {
        return Err(format!("the Exif panel shows {rows:?}"));
    }
    input::click_button(viewing.slint(), "Open in Google Maps")?;
    viewing.wait(app, "the map's status", STEP, |window| {
        window.get_status().contains("Opened in your browser")
    })?;
    let launched = app.launches.all();
    if !matches!(launched.as_slice(), [Launch::OpenUrl(url)] if url == MAP) {
        return Err(format!("the map opened {launched:?}"));
    }
    // A value is selectable text: a click in it, Ctrl+A and Ctrl+C copy it.
    input::click(viewing.slint(), AccessibleRole::TextInput, "Camera")?;
    input::chord(viewing.slint(), &[Key::Control], "a");
    input::chord(viewing.slint(), &[Key::Control], "c");
    let copied = app.copied_text();
    if copied.as_deref() != Some("Example X100") {
        return Err(format!("Ctrl+C in the camera's value copied {copied:?}"));
    }
    // Escape from that value closes the panel first; the viewer stays.
    input::key(viewing.slint(), Key::Escape);
    viewing.wait(app, "Escape to close the Exif panel", STEP, |window| {
        !window.get_photo_open()
    })?;
    if !viewing.slint().is_visible() {
        return Err("Escape closed the viewer with the Exif panel open".into());
    }
    Ok(())
}

fn plain(_: &mut App, viewing: &Viewing) -> Result<(), String> {
    let window = &viewing.window;
    let tip = window.get_image_tip();
    let fields = window.get_photo_fields().row_count();
    if tip != "64 × 48 pixels" || fields != 0 {
        return Err(format!("the tooltip is \"{tip}\" with {fields} Exif rows"));
    }
    Ok(())
}

/// A big-endian TIFF block: IFD0 with the model and the Exif and GPS pointers, the Exif
/// directory (aperture, ISO, capture time) and the GPS directory (a place in the
/// southern and eastern hemispheres). Values longer than four bytes follow each
/// directory.
fn exif_block() -> Vec<u8> {
    type Entry = (u16, u16, u32, Vec<u8>);
    fn ascii(tag: u16, text: &str) -> Entry {
        let mut value = text.as_bytes().to_vec();
        value.push(0);
        (tag, 2, value.len() as u32, value)
    }
    fn rationals(tag: u16, parts: &[(u32, u32)]) -> Entry {
        let value = parts
            .iter()
            .flat_map(|(numerator, denominator)| {
                [numerator.to_be_bytes(), denominator.to_be_bytes()].concat()
            })
            .collect();
        (tag, 5, parts.len() as u32, value)
    }
    fn directory(bytes: &mut Vec<u8>, entries: &[Entry]) {
        let data_at = bytes.len() + 2 + entries.len() * 12 + 4;
        let mut data: Vec<u8> = Vec::new();
        bytes.extend((entries.len() as u16).to_be_bytes());
        for (tag, kind, count, value) in entries {
            bytes.extend(tag.to_be_bytes());
            bytes.extend(kind.to_be_bytes());
            bytes.extend(count.to_be_bytes());
            if value.len() <= 4 {
                let mut inline = value.clone();
                inline.resize(4, 0);
                bytes.extend(inline);
            } else {
                bytes.extend(((data_at + data.len()) as u32).to_be_bytes());
                data.extend(value);
            }
        }
        bytes.extend(0u32.to_be_bytes());
        bytes.extend(data);
    }
    let exif = vec![
        rationals(0x829D, &[(28, 10)]),
        (0x8827, 3, 1, 400u16.to_be_bytes().to_vec()),
        ascii(0x9003, "2024:05:17 09:05:03"),
    ];
    let gps = vec![
        ascii(0x0001, "S"),
        rationals(0x0002, &[(33, 1), (51, 1), (2_442, 100)]),
        ascii(0x0003, "E"),
        rationals(0x0004, &[(151, 1), (12, 1), (5_507, 100)]),
    ];
    let model = ascii(0x0110, "Example X100");
    // IFD0 holds three entries and the model's 13 bytes; the Exif directory follows it.
    let exif_at = 8 + 2 + 3 * 12 + 4 + model.3.len();
    let exif_data: usize = exif
        .iter()
        .map(|entry| entry.3.len())
        .filter(|&n| n > 4)
        .sum();
    let gps_at = exif_at + 2 + exif.len() * 12 + 4 + exif_data;
    let ifd0 = [
        model,
        (0x8769, 4, 1, (exif_at as u32).to_be_bytes().to_vec()),
        (0x8825, 4, 1, (gps_at as u32).to_be_bytes().to_vec()),
    ];
    let mut bytes = b"MM\0\x2a\0\0\0\x08".to_vec();
    directory(&mut bytes, &ifd0);
    directory(&mut bytes, &exif);
    directory(&mut bytes, &gps);
    bytes
}
