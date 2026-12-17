//! Display text of an image's photo details: the provider's checked EXIF values become
//! the rows of the viewer's Exif panel, the summary of its Exif button's tooltip and the
//! capture time of the image's tooltip. Runs on the image actor, never on the UI thread.
use midnight_core::{ViewerPhotoDetails, ViewerPhotoField};
use midnight_image_viewer_host::{CaptureTime, Exif, GpsPosition, Metadata, Ratio};

/// The details of `exif` for an image of `size`, or None when it has no field to show.
pub(crate) fn format(exif: &Exif, size: Metadata) -> Option<ViewerPhotoDetails> {
    let bias = exif.exposure_bias.map(|bias| {
        let value = (bias.value() * 10.0).round() / 10.0;
        if value > 0.0 {
            format!("+{} EV", decimal(value))
        } else if value < 0.0 {
            format!("\u{2212}{} EV", decimal(-value))
        } else {
            "0 EV".into()
        }
    });
    let camera = camera(exif);
    let lens = exif.lens.as_ref().map(|lens| lens.as_str().to_owned());
    let taken = exif.captured.map(capture_time);
    let exposure = exif.exposure_time.and_then(exposure_time);
    let aperture = exif
        .f_number
        .filter(|ratio| ratio.numerator != 0)
        .map(|ratio| format!("f/{}", decimal(ratio.value())));
    let iso = exif.iso.map(|iso| format!("ISO {iso}"));
    let focal_length = focal_length(exif);
    let dimensions = dimensions(size);
    let place = exif.gps.map(location);
    let summary = [
        taken.as_ref().map(|taken| format!("Taken {taken}")),
        joined([&camera, &lens]),
        joined([&exposure, &aperture, &iso, &focal_length]),
        Some(dimensions.clone()),
        place.as_ref().map(|place| format!("Taken at {place}")),
    ]
    .into_iter()
    .flatten()
    .collect();
    let rows = [
        ("Camera", camera),
        ("Lens", lens),
        ("Taken", taken.clone()),
        ("Exposure", exposure),
        ("Aperture", aperture),
        ("ISO", iso),
        ("Focal length", focal_length),
        ("Exposure compensation", bias),
        ("Flash", exif.flash.map(flash)),
        ("Dimensions", Some(dimensions)),
        ("Location", place),
        (
            "Altitude",
            exif.gps.and_then(|gps| gps.altitude).map(altitude),
        ),
        (
            "Software",
            exif.software
                .as_ref()
                .map(|software| software.as_str().into()),
        ),
    ];
    let fields: Vec<_> = rows
        .into_iter()
        .filter_map(|(label, value)| {
            value.map(|value| ViewerPhotoField {
                label: label.into(),
                value,
            })
        })
        .collect();
    // The dimensions alone are no photo details.
    if fields.len() < 2 {
        return None;
    }
    Some(ViewerPhotoDetails {
        fields,
        summary,
        captured: taken,
        location: exif.gps.map(|gps| [gps.latitude, gps.longitude]),
    })
}

/// The present values of one tooltip line, separated by middle dots
/// (`1/250 s · f/2.8 · ISO 400`), or None when the image has none of them.
fn joined<const N: usize>(values: [&Option<String>; N]) -> Option<String> {
    let present: Vec<&str> = values.into_iter().flatten().map(String::as_str).collect();
    (!present.is_empty()).then(|| present.join(" · "))
}

/// Maker and model, without repeating a maker the model already names
/// ("Example" and "Example X100" give "Example X100").
fn camera(exif: &Exif) -> Option<String> {
    let make = exif.make.as_ref().map(|make| make.as_str());
    let model = exif.model.as_ref().map(|model| model.as_str());
    match (make, model) {
        (Some(make), Some(model)) => {
            let first = make.split_whitespace().next().unwrap_or(make);
            if model.to_lowercase().starts_with(&first.to_lowercase()) {
                Some(model.into())
            } else {
                Some(format!("{make} {model}"))
            }
        }
        (make, model) => make.or(model).map(Into::into),
    }
}

/// `2024-02-29 14:03:09`, and the offset from UTC when the image records it
/// (`2024-02-29 14:03:09 UTC+05:30`). The camera's clock, not converted.
pub(crate) fn capture_time(time: CaptureTime) -> String {
    let mut text = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        time.year, time.month, time.day, time.hour, time.minute, time.second
    );
    if let Some(offset) = time.offset_minutes {
        let sign = if offset < 0 { '\u{2212}' } else { '+' };
        let offset = offset.unsigned_abs();
        text.push_str(&format!(" UTC{sign}{:02}:{:02}", offset / 60, offset % 60));
    }
    text
}

/// An exact `1/n` as recorded (`1/250 s`); otherwise, as exiftool shows it, the nearest
/// whole fraction up to a quarter second (`1/400 s`) and a decimal above (`0.6 s`, `2.5 s`).
fn exposure_time(time: Ratio) -> Option<String> {
    if time.numerator == 0 {
        return None;
    }
    if time.numerator == 1 && time.denominator > 1 {
        return Some(format!("1/{} s", time.denominator));
    }
    let seconds = time.value();
    if seconds <= 0.25 {
        return Some(format!("1/{} s", (1.0 / seconds).round()));
    }
    Some(format!("{} s", decimal(seconds)))
}

/// `50 mm`, with the 35 mm film equivalent when the image records it.
fn focal_length(exif: &Exif) -> Option<String> {
    let actual = exif
        .focal_length
        .filter(|ratio| ratio.numerator != 0)
        .map(|ratio| format!("{} mm", decimal(ratio.value())));
    let film = exif
        .focal_length_35mm
        .map(|length| format!("{length} mm in 35 mm film"));
    match (actual, film) {
        (Some(actual), Some(film)) => Some(format!("{actual} ({film})")),
        (actual, film) => actual.or(film),
    }
}

/// Whether the flash fired, from the EXIF Flash bits: 0 fired, 3–4 the mode (3 auto),
/// 5 no flash function.
fn flash(value: u16) -> String {
    if value & 0x20 != 0 {
        return "No flash".into();
    }
    let fired = if value & 1 != 0 {
        "Fired"
    } else {
        "Did not fire"
    };
    if (value >> 3) & 3 == 3 {
        format!("{fired}, auto mode")
    } else {
        fired.into()
    }
}

/// `4000 × 3000 pixels (12.0 MP)`, the decoded and oriented size.
fn dimensions(size: Metadata) -> String {
    let megapixels = f64::from(size.width) * f64::from(size.height) / 1e6;
    if megapixels < 0.1 {
        format!("{} × {} pixels", size.width, size.height)
    } else {
        format!(
            "{} × {} pixels ({megapixels:.1} MP)",
            size.width, size.height
        )
    }
}

/// `33.856784° S, 151.215297° E`.
pub(crate) fn location(gps: GpsPosition) -> String {
    let degrees = |value: f64, positive: char, negative: char| {
        let rounded = (value * 1e6).round() / 1e6;
        let hemisphere = if rounded < 0.0 { negative } else { positive };
        format!("{:.6}° {hemisphere}", rounded.abs())
    };
    format!(
        "{}, {}",
        degrees(gps.latitude, 'N', 'S'),
        degrees(gps.longitude, 'E', 'W')
    )
}

/// `12.5 m above sea level`, or below it.
fn altitude(meters: f64) -> String {
    let rounded = (meters * 10.0).round() / 10.0;
    if rounded < 0.0 {
        format!("{} m below sea level", decimal(-rounded))
    } else {
        format!("{} m above sea level", decimal(rounded))
    }
}

/// At most one decimal, without a trailing `.0`: `2.8`, `11`, `0.3`.
fn decimal(value: f64) -> String {
    // A value that rounds to zero from below (an altitude of 0 m below sea level, or
    // -0.04 m) is negative zero, which would print as `-0`.
    let rounded = (value * 10.0).round() / 10.0;
    let rounded = if rounded == 0.0 { 0.0 } else { rounded };
    let text = format!("{rounded:.1}");
    text.strip_suffix(".0").map_or(text.clone(), Into::into)
}

#[cfg(test)]
#[path = "photo_details_tests.rs"]
mod tests;
