use super::*;
use midnight_image_viewer_host::{ExifText, SignedRatio};

fn text(value: &str) -> Option<ExifText> {
    Some(ExifText::new(value).unwrap())
}

const SIZE: Metadata = Metadata {
    width: 4000,
    height: 3000,
};

fn photo() -> Exif {
    Exif {
        make: text("Example"),
        model: text("Example X100"),
        lens: text("35mm F2"),
        software: text("Firmware 2.0"),
        captured: Some(CaptureTime {
            year: 2024,
            month: 5,
            day: 17,
            hour: 9,
            minute: 5,
            second: 3,
            offset_minutes: Some(330),
        }),
        exposure_time: Some(Ratio {
            numerator: 1,
            denominator: 250,
        }),
        f_number: Some(Ratio {
            numerator: 28,
            denominator: 10,
        }),
        iso: Some(400),
        focal_length: Some(Ratio {
            numerator: 230,
            denominator: 10,
        }),
        focal_length_35mm: Some(35),
        exposure_bias: Some(SignedRatio {
            numerator: -2,
            denominator: 3,
        }),
        flash: Some(0x19),
        gps: Some(GpsPosition {
            latitude: -33.856_784_4,
            longitude: 151.215_297,
            altitude: Some(-3.04),
        }),
    }
}

fn rows(details: &ViewerPhotoDetails) -> Vec<(&str, &str)> {
    details
        .fields
        .iter()
        .map(|field| (field.label.as_str(), field.value.as_str()))
        .collect()
}

#[test]
fn every_field_reads_as_a_labelled_row() {
    let details = format(&photo(), SIZE).unwrap();
    assert_eq!(
        rows(&details),
        [
            ("Camera", "Example X100"),
            ("Lens", "35mm F2"),
            ("Taken", "2024-05-17 09:05:03 UTC+05:30"),
            ("Exposure", "1/250 s"),
            ("Aperture", "f/2.8"),
            ("ISO", "ISO 400"),
            ("Focal length", "23 mm (35 mm in 35 mm film)"),
            ("Exposure compensation", "\u{2212}0.7 EV"),
            ("Flash", "Fired, auto mode"),
            ("Dimensions", "4000 × 3000 pixels (12.0 MP)"),
            ("Location", "33.856784° S, 151.215297° E"),
            ("Altitude", "3 m below sea level"),
            ("Software", "Firmware 2.0"),
        ]
    );
    assert_eq!(
        details.captured.as_deref(),
        Some("2024-05-17 09:05:03 UTC+05:30")
    );
    assert_eq!(
        details.summary,
        [
            "Taken 2024-05-17 09:05:03 UTC+05:30",
            "Example X100 · 35mm F2",
            "1/250 s · f/2.8 · ISO 400 · 23 mm (35 mm in 35 mm film)",
            "4000 × 3000 pixels (12.0 MP)",
            "Taken at 33.856784° S, 151.215297° E",
        ]
    );
    assert_eq!(details.location, Some([-33.856_784_4, 151.215_297]));
    assert_eq!(
        details.map_url().unwrap().as_str(),
        "https://www.google.com/maps?q=-33.856784,151.215297"
    );
}

#[test]
fn values_read_naturally_at_their_edges() {
    let exposure = |numerator, denominator| {
        exposure_time(Ratio {
            numerator,
            denominator,
        })
    };
    assert_eq!(exposure(10, 4000).as_deref(), Some("1/400 s"));
    assert_eq!(exposure(1, 3).as_deref(), Some("1/3 s"));
    assert_eq!(exposure(3, 10).as_deref(), Some("0.3 s"));
    assert_eq!(exposure(1, 1).as_deref(), Some("1 s"));
    assert_eq!(exposure(6, 10).as_deref(), Some("0.6 s"));
    assert_eq!(exposure(5, 2).as_deref(), Some("2.5 s"));
    assert_eq!(exposure(30, 1).as_deref(), Some("30 s"));
    assert_eq!(exposure(0, 1), None);
    assert_eq!(flash(0x00), "Did not fire");
    assert_eq!(flash(0x01), "Fired");
    assert_eq!(flash(0x18), "Did not fire, auto mode");
    assert_eq!(flash(0x20), "No flash");
    assert_eq!(altitude(12.46), "12.5 m above sea level");
    assert_eq!(altitude(0.0), "0 m above sea level");
    // Zero below sea level (GPSAltitudeRef 1 with 0/1) and depths that round to zero
    // have no sign.
    assert_eq!(altitude(-0.0), "0 m above sea level");
    assert_eq!(altitude(-0.04), "0 m above sea level");
    assert_eq!(altitude(-0.06), "0.1 m below sea level");
    assert_eq!(
        location(GpsPosition {
            latitude: 51.5,
            longitude: -0.000_000_1,
            altitude: None,
        }),
        "51.500000° N, 0.000000° E"
    );
    let mut time = photo().captured.unwrap();
    time.offset_minutes = Some(-90);
    assert_eq!(capture_time(time), "2024-05-17 09:05:03 UTC\u{2212}01:30");
    time.offset_minutes = None;
    assert_eq!(capture_time(time), "2024-05-17 09:05:03");
    assert_eq!(
        dimensions(Metadata {
            width: 16,
            height: 16
        }),
        "16 × 16 pixels"
    );
}

#[test]
fn the_camera_names_the_maker_once() {
    let camera_of = |make: Option<&str>, model: Option<&str>| {
        camera(&Exif {
            make: make.and_then(text),
            model: model.and_then(text),
            ..Exif::default()
        })
    };
    assert_eq!(
        camera_of(Some("MAKER CORPORATION"), Some("MAKER Z9")).as_deref(),
        Some("MAKER Z9")
    );
    assert_eq!(
        camera_of(Some("Maker"), Some("Z9")).as_deref(),
        Some("Maker Z9")
    );
    assert_eq!(camera_of(None, Some("Z9")).as_deref(), Some("Z9"));
    assert_eq!(camera_of(Some("Maker"), None).as_deref(), Some("Maker"));
    assert_eq!(camera_of(None, None), None);
}

#[test]
fn an_image_without_photo_fields_has_no_details() {
    assert_eq!(format(&Exif::default(), SIZE), None);
    // Fields that cannot be shown (a zero exposure or aperture) count as absent.
    let unusable = Exif {
        exposure_time: Some(Ratio {
            numerator: 0,
            denominator: 1,
        }),
        f_number: Some(Ratio {
            numerator: 0,
            denominator: 1,
        }),
        ..Exif::default()
    };
    assert_eq!(format(&unusable, SIZE), None);
    let only_time = Exif {
        captured: photo().captured,
        ..Exif::default()
    };
    let details = format(&only_time, SIZE).unwrap();
    assert_eq!(
        rows(&details),
        [
            ("Taken", "2024-05-17 09:05:03 UTC+05:30"),
            ("Dimensions", "4000 × 3000 pixels (12.0 MP)"),
        ]
    );
    assert_eq!(
        details.summary,
        [
            "Taken 2024-05-17 09:05:03 UTC+05:30",
            "4000 × 3000 pixels (12.0 MP)"
        ]
    );
    assert_eq!(details.location, None);
    assert!(details.map_url().is_none());
}

#[test]
fn the_tooltip_leaves_out_what_the_photo_does_not_record() {
    // No time, lens, exposure time or place: those lines and parts are left out.
    let partial = Exif {
        model: text("Z9"),
        f_number: Some(Ratio {
            numerator: 56,
            denominator: 10,
        }),
        iso: Some(100),
        ..Exif::default()
    };
    let details = format(&partial, SIZE).unwrap();
    assert_eq!(
        details.summary,
        ["Z9", "f/5.6 · ISO 100", "4000 × 3000 pixels (12.0 MP)"]
    );
    assert_eq!(details.captured, None);
}
