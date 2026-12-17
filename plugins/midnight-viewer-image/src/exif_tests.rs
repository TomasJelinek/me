use super::*;

/// One directory entry for [`block`]: tag, TIFF type, value count and value bytes in the
/// block's byte order.
struct Entry {
    tag: u16,
    kind: u16,
    count: u32,
    value: Vec<u8>,
}

/// Builds EXIF blocks: IFD0 at offset 8, then the Exif and GPS directories, values that
/// do not fit inline after each directory.
struct Writer {
    big_endian: bool,
}

impl Writer {
    fn u16(&self, value: u16) -> Vec<u8> {
        if self.big_endian {
            value.to_be_bytes().to_vec()
        } else {
            value.to_le_bytes().to_vec()
        }
    }

    fn u32(&self, value: u32) -> Vec<u8> {
        if self.big_endian {
            value.to_be_bytes().to_vec()
        } else {
            value.to_le_bytes().to_vec()
        }
    }

    fn ascii(&self, tag: u16, text: &str) -> Entry {
        let mut value = text.as_bytes().to_vec();
        value.push(0);
        Entry {
            tag,
            kind: ASCII,
            count: value.len() as u32,
            value,
        }
    }

    fn short(&self, tag: u16, number: u16) -> Entry {
        Entry {
            tag,
            kind: SHORT,
            count: 1,
            value: self.u16(number),
        }
    }

    fn rationals(&self, tag: u16, kind: u16, parts: &[(u32, u32)]) -> Entry {
        let value = parts
            .iter()
            .flat_map(|&(numerator, denominator)| {
                [self.u32(numerator), self.u32(denominator)].concat()
            })
            .collect();
        Entry {
            tag,
            kind,
            count: parts.len() as u32,
            value,
        }
    }

    fn rational(&self, tag: u16, numerator: u32, denominator: u32) -> Entry {
        self.rationals(tag, RATIONAL, &[(numerator, denominator)])
    }

    /// The block: IFD0 with `ifd0`, and the Exif and GPS directories when given.
    fn block(
        &self,
        ifd0: Vec<Entry>,
        details: Option<Vec<Entry>>,
        gps: Option<Vec<Entry>>,
    ) -> Vec<u8> {
        let mut bytes = if self.big_endian {
            b"MM\0\x2a".to_vec()
        } else {
            b"II\x2a\0".to_vec()
        };
        bytes.extend(self.u32(8));
        let mut ifd0 = ifd0;
        // Pointer entries are patched once the directories' offsets are known.
        let pointers: Vec<(u16, Vec<Entry>)> = [(EXIF_IFD, details), (GPS_IFD, gps)]
            .into_iter()
            .filter_map(|(tag, entries)| entries.map(|entries| (tag, entries)))
            .collect();
        for (tag, _) in &pointers {
            ifd0.push(Entry {
                tag: *tag,
                kind: LONG,
                count: 1,
                value: self.u32(0),
            });
        }
        let ifd0_at = bytes.len();
        self.directory(&mut bytes, &ifd0);
        for (tag, entries) in pointers {
            let offset = bytes.len() as u32;
            let index = ifd0.iter().position(|entry| entry.tag == tag).unwrap();
            let slot = ifd0_at + 2 + index * 12 + 8;
            bytes[slot..slot + 4].copy_from_slice(&self.u32(offset));
            self.directory(&mut bytes, &entries);
        }
        bytes
    }

    fn directory(&self, bytes: &mut Vec<u8>, entries: &[Entry]) {
        let start = bytes.len();
        let table = 2 + entries.len() * 12 + 4;
        let mut data: Vec<u8> = Vec::new();
        bytes.extend(self.u16(entries.len() as u16));
        for entry in entries {
            bytes.extend(self.u16(entry.tag));
            bytes.extend(self.u16(entry.kind));
            bytes.extend(self.u32(entry.count));
            if entry.value.len() <= 4 {
                let mut inline = entry.value.clone();
                inline.resize(4, 0);
                bytes.extend(inline);
            } else {
                bytes.extend(self.u32((start + table + data.len()) as u32));
                data.extend(&entry.value);
            }
        }
        bytes.extend(self.u32(0));
        bytes.extend(data);
    }

    fn photo(&self) -> Vec<u8> {
        self.block(
            vec![
                self.ascii(MAKE, "Example"),
                self.ascii(MODEL, "Example X100"),
                self.ascii(SOFTWARE, "Firmware 2.0"),
            ],
            Some(vec![
                self.rational(EXPOSURE_TIME, 1, 250),
                self.rational(F_NUMBER, 28, 10),
                self.short(ISO, 400),
                self.ascii(DATE_TIME_ORIGINAL, "2024:05:17 09:05:03"),
                self.ascii(OFFSET_TIME_ORIGINAL, "-03:30"),
                self.rationals(EXPOSURE_BIAS, SRATIONAL, &[((-2i32) as u32, 3)]),
                self.short(FLASH, 0x19),
                self.rational(FOCAL_LENGTH, 230, 10),
                self.short(FOCAL_LENGTH_35MM, 35),
                self.ascii(LENS_MODEL, "35mm F2"),
            ]),
            Some(vec![
                self.ascii(LATITUDE_REF, "S"),
                self.rationals(LATITUDE, RATIONAL, &[(33, 1), (51, 1), (2_442, 100)]),
                self.ascii(LONGITUDE_REF, "E"),
                self.rationals(LONGITUDE, RATIONAL, &[(151, 1), (12, 1), (5_507, 100)]),
                Entry {
                    tag: ALTITUDE_REF,
                    kind: BYTE,
                    count: 1,
                    value: vec![1],
                },
                self.rational(ALTITUDE, 305, 100),
            ]),
        )
    }
}

fn text(value: &str) -> Option<ExifText> {
    Some(ExifText::new(value).unwrap())
}

#[test]
fn every_field_is_read_in_both_byte_orders() {
    for big_endian in [false, true] {
        let writer = Writer { big_endian };
        let exif = parse(&writer.photo());
        assert_eq!(exif.make, text("Example"));
        assert_eq!(exif.model, text("Example X100"));
        assert_eq!(exif.software, text("Firmware 2.0"));
        assert_eq!(exif.lens, text("35mm F2"));
        assert_eq!(
            exif.exposure_time,
            Some(Ratio {
                numerator: 1,
                denominator: 250
            })
        );
        assert_eq!(exif.f_number.unwrap().value(), 2.8);
        assert_eq!(exif.iso, Some(400));
        assert_eq!(exif.focal_length.unwrap().value(), 23.0);
        assert_eq!(exif.focal_length_35mm, Some(35));
        assert_eq!(
            exif.exposure_bias,
            Some(SignedRatio {
                numerator: -2,
                denominator: 3
            })
        );
        assert_eq!(exif.flash, Some(0x19));
        assert_eq!(
            exif.captured,
            Some(CaptureTime {
                year: 2024,
                month: 5,
                day: 17,
                hour: 9,
                minute: 5,
                second: 3,
                offset_minutes: Some(-210),
            })
        );
        let gps = exif.gps.unwrap();
        assert!((gps.latitude + 33.856_783).abs() < 1e-6, "{}", gps.latitude);
        assert!(
            (gps.longitude - 151.215_297).abs() < 1e-6,
            "{}",
            gps.longitude
        );
        assert_eq!(gps.altitude, Some(-3.05));
        assert!(exif.validate().is_ok());
    }
}

#[test]
fn the_jpeg_signature_is_accepted_and_other_blocks_give_no_details() {
    let writer = Writer { big_endian: false };
    let mut signed = b"Exif\0\0".to_vec();
    signed.extend(writer.photo());
    assert_eq!(parse(&signed), parse(&writer.photo()));
    for block in [
        &b""[..],
        b"II",
        b"XX\x2a\0\x08\0\0\0",
        b"II\x2a\0\xff\xff\0\0",
    ] {
        assert!(parse(block).is_empty(), "{block:?}");
    }
}

#[test]
fn a_malformed_field_is_left_out_and_the_others_kept() {
    let writer = Writer { big_endian: true };
    let block = writer.block(
        vec![writer.ascii(MAKE, "Example")],
        Some(vec![
            // Zero denominators, an impossible date, an unknown type and a zero ISO.
            writer.rational(EXPOSURE_TIME, 1, 0),
            writer.rationals(EXPOSURE_BIAS, SRATIONAL, &[(1, 0)]),
            writer.ascii(DATE_TIME_ORIGINAL, "2023:02:29 10:00:00"),
            Entry {
                tag: F_NUMBER,
                kind: 99,
                count: 1,
                value: writer.u32(1),
            },
            writer.short(ISO, 0),
            writer.ascii(LENS_MODEL, "\u{202e}Lens\tName"),
        ]),
        Some(vec![
            writer.ascii(LATITUDE_REF, "N"),
            writer.rationals(LATITUDE, RATIONAL, &[(91, 1), (0, 1), (0, 1)]),
            writer.ascii(LONGITUDE_REF, "W"),
            writer.rationals(LONGITUDE, RATIONAL, &[(10, 1), (0, 1), (0, 1)]),
        ]),
    );
    let exif = parse(&block);
    assert_eq!(
        exif,
        Exif {
            make: text("Example"),
            lens: text("Lens Name"),
            ..Exif::default()
        }
    );
}

#[test]
fn offsets_outside_the_block_and_oversized_counts_are_refused() {
    let writer = Writer { big_endian: false };
    let mut block = writer.photo();
    // IFD0's first entry (Make) claims a huge count: its value lies outside the block.
    block[8 + 2 + 4..8 + 2 + 8].copy_from_slice(&u32::MAX.to_le_bytes());
    let exif = parse(&block);
    assert_eq!(exif.make, None);
    assert_eq!(exif.model, text("Example X100"));
    // Directory counts whose entry tables would run past the block.
    for count in [600u16, 0xffff] {
        let mut block = writer.photo();
        block[8..10].copy_from_slice(&count.to_le_bytes());
        assert!(parse(&block).is_empty());
    }
    // An Exif pointer back at IFD0 reads IFD0 once more as the Exif directory, no further.
    let looped = writer.block(
        vec![
            writer.ascii(MAKE, "Example"),
            Entry {
                tag: EXIF_IFD,
                kind: LONG,
                count: 1,
                value: writer.u32(8),
            },
        ],
        None,
        None,
    );
    let exif = parse(&looped);
    assert_eq!(exif.make, text("Example"));
    assert_eq!(exif.iso, None);
}

#[test]
fn a_directory_of_more_than_512_entries_is_refused_even_inside_the_block() {
    let writer = Writer { big_endian: false };
    // `entries` entries in IFD0: fillers with a tag no reader asks for, then Make, so a
    // lookup walks the whole table.
    let block = |entries: usize| {
        let mut ifd0: Vec<Entry> = (1..entries).map(|_| writer.short(0xfffe, 0)).collect();
        ifd0.push(writer.ascii(MAKE, "Example"));
        writer.block(ifd0, None, None)
    };
    assert_eq!(parse(&block(512)).make, text("Example"));
    // One more entry still lies inside the block; the count alone refuses the directory.
    let oversized = block(513);
    assert!(oversized.len() >= 8 + 2 + 513 * 12);
    assert!(parse(&oversized).is_empty());
}

#[test]
fn a_gps_altitude_out_of_range_keeps_the_place() {
    let writer = Writer { big_endian: false };
    let block = writer.block(
        Vec::new(),
        None,
        Some(vec![
            writer.ascii(LATITUDE_REF, "N"),
            writer.rationals(LATITUDE, RATIONAL, &[(48, 1), (51, 1), (30, 1)]),
            writer.ascii(LONGITUDE_REF, "E"),
            writer.rationals(LONGITUDE, RATIONAL, &[(2, 1), (17, 1), (40, 1)]),
            writer.rational(ALTITUDE, u32::MAX, 1),
        ]),
    );
    let gps = parse(&block).gps.unwrap();
    assert_eq!(gps.altitude, None);
    assert!((gps.latitude - 48.858_333).abs() < 1e-6);
    assert!((gps.longitude - 2.294_444).abs() < 1e-6);
}
