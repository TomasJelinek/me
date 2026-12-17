use super::*;
use crate::{Message, read_message, write_message};
use std::io::Cursor;

fn text(value: &str) -> Option<ExifText> {
    Some(ExifText::new(value).unwrap())
}

fn full() -> Exif {
    Exif {
        make: text("Example Camera Co."),
        model: text("Model 7 Ü"),
        lens: text("24-70mm f/2.8"),
        software: text("Firmware 1.2"),
        captured: Some(CaptureTime {
            year: 2024,
            month: 2,
            day: 29,
            hour: 14,
            minute: 3,
            second: 9,
            offset_minutes: Some(-330),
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
            numerator: 50,
            denominator: 1,
        }),
        focal_length_35mm: Some(75),
        exposure_bias: Some(SignedRatio {
            numerator: -2,
            denominator: 3,
        }),
        flash: Some(0x19),
        gps: Some(GpsPosition {
            latitude: -33.856_784,
            longitude: 151.215_297,
            altitude: Some(12.5),
        }),
    }
}

fn round_trip(exif: &Exif) -> Exif {
    let mut wire = Vec::new();
    write_message(&mut wire, &Message::Exif(exif.clone())).unwrap();
    let Message::Exif(read) = read_message(&mut Cursor::new(wire)).unwrap() else {
        panic!("not an Exif message");
    };
    read
}

/// The payload of an `Exif` message with the given fields.
fn wire(fields: &[(u8, &[u8])]) -> Vec<u8> {
    let mut payload = vec![11];
    for (id, value) in fields {
        payload.push(*id);
        payload.push(value.len() as u8);
        payload.extend_from_slice(value);
    }
    let mut wire = b"MIV1".to_vec();
    wire.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    wire.extend_from_slice(&payload);
    wire
}

#[test]
fn every_field_and_the_empty_value_round_trip() {
    assert_eq!(round_trip(&full()), full());
    assert_eq!(round_trip(&Exif::default()), Exif::default());
    assert!(Exif::default().is_empty() && !full().is_empty());
    let mut without_offset = full();
    without_offset.captured.as_mut().unwrap().offset_minutes = None;
    without_offset.gps.as_mut().unwrap().altitude = None;
    assert_eq!(round_trip(&without_offset), without_offset);
}

#[test]
fn a_reader_skips_fields_of_a_later_version_in_any_order() {
    let read = read_message(&mut Cursor::new(wire(&[
        (200, b"future"),
        (8, &800u32.to_le_bytes()),
        (1, b"Maker"),
    ])))
    .unwrap();
    assert_eq!(
        read,
        Message::Exif(Exif {
            make: text("Maker"),
            iso: Some(800),
            ..Exif::default()
        })
    );
}

#[test]
fn malformed_or_out_of_range_fields_are_invalid() {
    let bad: [&[(u8, &[u8])]; 12] = [
        &[(8, &[1, 0, 0])],                             // ISO of 3 bytes
        &[(8, &0u32.to_le_bytes())],                    // ISO zero
        &[(6, &[1, 0, 0, 0, 0, 0, 0, 0])],              // zero denominator
        &[(1, b"A"), (1, b"B")],                        // repeated field
        &[(1, b"")],                                    // empty text
        &[(1, b" padded")],                             // untrimmed text
        &[(1, b"line\nbreak")],                         // control character
        &[(1, "left\u{202e}right".as_bytes())],         // direction override
        &[(1, &[0xff, 0xfe])],                          // not UTF-8
        &[(5, &[0xe8, 0x07, 2, 30, 0, 0, 0, 0, 0x80])], // 30 February
        &[(5, &[0xe8, 0x07, 1, 1, 24, 0, 0, 0, 0x80])], // hour 24
        &[(
            13,
            &[&91f64.to_le_bytes()[..], &0f64.to_le_bytes()].concat(),
        )], // latitude 91
    ];
    for fields in bad {
        assert!(
            read_message(&mut Cursor::new(wire(fields))).is_err(),
            "{fields:?}"
        );
    }
    // A field whose declared length runs past the message.
    let mut truncated = wire(&[(1, b"Maker")]);
    truncated[9 + 1] = 9;
    assert!(read_message(&mut Cursor::new(truncated)).is_err());
    let mut invalid = full();
    invalid.gps.as_mut().unwrap().longitude = f64::NAN;
    assert!(write_message(&mut Vec::new(), &Message::Exif(invalid)).is_err());
}

#[test]
fn sanitize_reduces_exif_strings_to_display_text() {
    let clean = |bytes: &[u8]| ExifText::sanitize(bytes).map(|text| text.0);
    assert_eq!(clean(b"Maker\0\0\0garbage").as_deref(), Some("Maker"));
    assert_eq!(clean(b"  Two\twords \r\n").as_deref(), Some("Two words"));
    assert_eq!(clean("a\u{202e}b".as_bytes()).as_deref(), Some("a b"));
    assert_eq!(clean(b"\xffOK").as_deref(), Some("\u{fffd}OK"));
    assert_eq!(clean(b"   \0"), None);
    assert_eq!(clean(b""), None);
    let long = "é".repeat(100);
    let cut = clean(long.as_bytes()).unwrap();
    assert_eq!(cut.len(), MAX_EXIF_TEXT_BYTES);
    assert!(cut.chars().all(|character| character == 'é'));
}

#[test]
fn days_in_month_follows_the_gregorian_calendar() {
    assert_eq!(days_in_month(2024, 2), 29);
    assert_eq!(days_in_month(1900, 2), 28);
    assert_eq!(days_in_month(2000, 2), 29);
    assert_eq!(days_in_month(2023, 4), 30);
    assert_eq!(days_in_month(2023, 12), 31);
}
