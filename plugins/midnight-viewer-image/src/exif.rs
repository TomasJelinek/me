//! The photo details of an image's EXIF block, read in the restricted process.
//!
//! The block is a TIFF structure: a byte-order mark, then directories (IFDs) of 12-byte
//! entries whose values sit inline or at an offset. Only the first directory (IFD0) and
//! the Exif and GPS directories it points to are read, each once, so no offset can make
//! the reader loop; every count and offset is checked against the block. A field that
//! is missing, malformed or out of range is left out; the rest are kept.
use midnight_image_viewer_sdk::api::{
    CaptureTime, Exif, ExifText, GpsPosition, Ratio, SignedRatio,
};

/// Entries read from one directory; real images have a few dozen.
const MAX_ENTRIES: usize = 512;

// IFD0.
const MAKE: u16 = 0x010f;
const MODEL: u16 = 0x0110;
const SOFTWARE: u16 = 0x0131;
const EXIF_IFD: u16 = 0x8769;
const GPS_IFD: u16 = 0x8825;
// Exif IFD.
const EXPOSURE_TIME: u16 = 0x829a;
const F_NUMBER: u16 = 0x829d;
const ISO: u16 = 0x8827;
const DATE_TIME_ORIGINAL: u16 = 0x9003;
const OFFSET_TIME_ORIGINAL: u16 = 0x9011;
const EXPOSURE_BIAS: u16 = 0x9204;
const FLASH: u16 = 0x9209;
const FOCAL_LENGTH: u16 = 0x920a;
const FOCAL_LENGTH_35MM: u16 = 0xa405;
const LENS_MODEL: u16 = 0xa434;
// GPS IFD.
const LATITUDE_REF: u16 = 1;
const LATITUDE: u16 = 2;
const LONGITUDE_REF: u16 = 3;
const LONGITUDE: u16 = 4;
const ALTITUDE_REF: u16 = 5;
const ALTITUDE: u16 = 6;

// TIFF field types.
const BYTE: u16 = 1;
const ASCII: u16 = 2;
const SHORT: u16 = 3;
const LONG: u16 = 4;
const RATIONAL: u16 = 5;
const UNDEFINED: u16 = 7;
const SRATIONAL: u16 = 10;

/// The photo details of `block`; empty when it is not a readable TIFF structure. A
/// leading `Exif\0\0` (the JPEG APP1 signature) is accepted.
pub fn parse(block: &[u8]) -> Exif {
    let block = block.strip_prefix(b"Exif\0\0").unwrap_or(block);
    let Some(tiff) = Tiff::new(block) else {
        return Exif::default();
    };
    let mut exif = Exif::default();
    let Some(ifd0) = tiff.u32(4).and_then(|offset| tiff.directory(offset)) else {
        return exif;
    };
    exif.make = ifd0.text(MAKE);
    exif.model = ifd0.text(MODEL);
    exif.software = ifd0.text(SOFTWARE);
    if let Some(details) = ifd0
        .pointer(EXIF_IFD)
        .and_then(|offset| tiff.directory(offset))
    {
        exif.lens = details.text(LENS_MODEL);
        exif.exposure_time = details.ratio(EXPOSURE_TIME);
        exif.f_number = details.ratio(F_NUMBER);
        exif.focal_length = details.ratio(FOCAL_LENGTH);
        exif.iso = details.number(ISO).filter(|&iso| iso > 0);
        exif.focal_length_35mm = details
            .number(FOCAL_LENGTH_35MM)
            .filter(|&length| length > 0);
        exif.flash = details
            .number(FLASH)
            .and_then(|flash| u16::try_from(flash).ok());
        exif.exposure_bias = details.signed_ratio(EXPOSURE_BIAS);
        exif.captured = details
            .ascii(DATE_TIME_ORIGINAL)
            .and_then(|text| capture_time(text, details.ascii(OFFSET_TIME_ORIGINAL)));
    }
    if let Some(gps) = ifd0
        .pointer(GPS_IFD)
        .and_then(|offset| tiff.directory(offset))
    {
        exif.gps = position(&gps);
    }
    // Each field is checked where it is read (a ratio's denominator, a positive number,
    // a real date, a place in range), so a value the wire refuses never reaches the
    // message.
    debug_assert!(exif.validate().is_ok(), "unchecked EXIF field: {exif:?}");
    exif
}

/// `YYYY:MM:DD HH:MM:SS`, as EXIF writes a date, with an offset such as `+05:30`.
fn capture_time(text: &[u8], offset: Option<&[u8]>) -> Option<CaptureTime> {
    let text = text.strip_suffix(b"\0").unwrap_or(text);
    let [
        y0,
        y1,
        y2,
        y3,
        b':',
        m0,
        m1,
        b':',
        d0,
        d1,
        b' ',
        h0,
        h1,
        b':',
        n0,
        n1,
        b':',
        s0,
        s1,
    ] = *text
    else {
        return None;
    };
    let number = |digits: &[u8]| -> Option<u16> {
        digits.iter().try_fold(0u16, |value, &digit| {
            digit
                .is_ascii_digit()
                .then(|| value * 10 + u16::from(digit - b'0'))
        })
    };
    let time = CaptureTime {
        year: number(&[y0, y1, y2, y3])?,
        month: number(&[m0, m1])? as u8,
        day: number(&[d0, d1])? as u8,
        hour: number(&[h0, h1])? as u8,
        minute: number(&[n0, n1])? as u8,
        second: number(&[s0, s1])? as u8,
        offset_minutes: offset.and_then(|offset| {
            let offset = offset.strip_suffix(b"\0").unwrap_or(offset);
            let [sign @ (b'+' | b'-'), h0, h1, b':', m0, m1] = *offset else {
                return None;
            };
            let minutes = (number(&[h0, h1])? * 60 + number(&[m0, m1])?) as i16;
            Some(if sign == b'-' { -minutes } else { minutes })
        }),
    };
    let check = Exif {
        captured: Some(time),
        ..Exif::default()
    };
    check.validate().ok().map(|()| time)
}

/// Degrees from the GPS directory's degrees, minutes and seconds and their references.
fn position(gps: &Directory<'_>) -> Option<GpsPosition> {
    let degrees = |value: u16, reference: u16, negative: u8| -> Option<f64> {
        let parts = gps.ratios(value, 3)?;
        let degrees = parts[0] + parts[1] / 60.0 + parts[2] / 3600.0;
        let reference = gps.ascii(reference)?.first().copied()?;
        Some(if reference.eq_ignore_ascii_case(&negative) {
            -degrees
        } else {
            degrees
        })
    };
    let latitude = degrees(LATITUDE, LATITUDE_REF, b'S')?;
    let longitude = degrees(LONGITUDE, LONGITUDE_REF, b'W')?;
    let altitude = gps.ratio(ALTITUDE).map(|altitude| {
        let below = gps.number(ALTITUDE_REF) == Some(1);
        let meters = altitude.value();
        if below { -meters } else { meters }
    });
    let position = GpsPosition {
        latitude,
        longitude,
        altitude,
    };
    let check = |position| Exif {
        gps: Some(position),
        ..Exif::default()
    };
    if check(position).validate().is_ok() {
        return Some(position);
    }
    // An altitude out of range does not hide the place.
    let without = GpsPosition {
        altitude: None,
        ..position
    };
    check(without).validate().ok().map(|()| without)
}

struct Tiff<'a> {
    bytes: &'a [u8],
    big_endian: bool,
}

impl<'a> Tiff<'a> {
    fn new(bytes: &'a [u8]) -> Option<Self> {
        let big_endian = match bytes.get(..4)? {
            [b'I', b'I', 42, 0] => false,
            [b'M', b'M', 0, 42] => true,
            _ => return None,
        };
        Some(Self { bytes, big_endian })
    }

    fn slice(&self, offset: u32, length: usize) -> Option<&'a [u8]> {
        let start = usize::try_from(offset).ok()?;
        self.bytes.get(start..start.checked_add(length)?)
    }

    fn u16(&self, offset: u32) -> Option<u16> {
        let bytes: [u8; 2] = self.slice(offset, 2)?.try_into().ok()?;
        Some(if self.big_endian {
            u16::from_be_bytes(bytes)
        } else {
            u16::from_le_bytes(bytes)
        })
    }

    fn u32(&self, offset: u32) -> Option<u32> {
        let bytes: [u8; 4] = self.slice(offset, 4)?.try_into().ok()?;
        Some(if self.big_endian {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        })
    }

    fn directory(&self, offset: u32) -> Option<Directory<'_>> {
        let count = usize::from(self.u16(offset)?);
        if count > MAX_ENTRIES {
            return None;
        }
        // The whole entry table must be inside the block.
        self.slice(offset.checked_add(2)?, count * 12)?;
        Some(Directory {
            tiff: self,
            start: offset + 2,
            count,
        })
    }
}

struct Directory<'t> {
    tiff: &'t Tiff<'t>,
    start: u32,
    count: usize,
}

/// One entry's type, value count, and its value's offset and bytes in the block.
struct Field<'a> {
    kind: u16,
    count: usize,
    offset: u32,
    bytes: &'a [u8],
}

impl<'t> Directory<'t> {
    fn field(&self, tag: u16) -> Option<Field<'t>> {
        let tiff = self.tiff;
        (0..self.count).find_map(|index| {
            let entry = self.start + index as u32 * 12;
            if tiff.u16(entry)? != tag {
                return None;
            }
            let kind = tiff.u16(entry + 2)?;
            let count = usize::try_from(tiff.u32(entry + 4)?).ok()?;
            let size = match kind {
                BYTE | ASCII | UNDEFINED => 1,
                SHORT => 2,
                LONG => 4,
                RATIONAL | SRATIONAL => 8,
                _ => return None,
            };
            let length = count.checked_mul(size)?;
            let offset = if length <= 4 {
                entry + 8
            } else {
                tiff.u32(entry + 8)?
            };
            let bytes = tiff.slice(offset, length)?;
            Some(Field {
                kind,
                count,
                offset,
                bytes,
            })
        })
    }

    fn ascii(&self, tag: u16) -> Option<&'t [u8]> {
        let field = self.field(tag)?;
        matches!(field.kind, ASCII | UNDEFINED).then_some(field.bytes)
    }

    fn text(&self, tag: u16) -> Option<ExifText> {
        ExifText::sanitize(self.ascii(tag)?)
    }

    /// The first BYTE, SHORT or LONG value.
    fn number(&self, tag: u16) -> Option<u32> {
        let field = self.field(tag)?;
        if field.count == 0 {
            return None;
        }
        match field.kind {
            BYTE => field.bytes.first().map(|&byte| u32::from(byte)),
            SHORT => self.tiff.u16(field.offset).map(u32::from),
            LONG => self.tiff.u32(field.offset),
            _ => None,
        }
    }

    /// The first RATIONAL, with a nonzero denominator.
    fn ratio(&self, tag: u16) -> Option<Ratio> {
        let field = self.field(tag)?;
        if field.kind != RATIONAL || field.count == 0 {
            return None;
        }
        let offset = field.offset;
        let ratio = Ratio {
            numerator: self.tiff.u32(offset)?,
            denominator: self.tiff.u32(offset + 4)?,
        };
        (ratio.denominator != 0).then_some(ratio)
    }

    fn signed_ratio(&self, tag: u16) -> Option<SignedRatio> {
        let field = self.field(tag)?;
        if field.kind != SRATIONAL || field.count == 0 {
            return None;
        }
        let offset = field.offset;
        let ratio = SignedRatio {
            numerator: self.tiff.u32(offset)? as i32,
            denominator: self.tiff.u32(offset + 4)? as i32,
        };
        (ratio.denominator != 0).then_some(ratio)
    }

    /// `count` RATIONAL values as numbers; None when one has a zero denominator.
    fn ratios(&self, tag: u16, count: usize) -> Option<Vec<f64>> {
        let field = self.field(tag)?;
        if field.kind != RATIONAL || field.count != count {
            return None;
        }
        let offset = field.offset;
        (0..count as u32)
            .map(|index| {
                let numerator = self.tiff.u32(offset + index * 8)?;
                let denominator = self.tiff.u32(offset + index * 8 + 4)?;
                (denominator != 0).then(|| f64::from(numerator) / f64::from(denominator))
            })
            .collect()
    }

    /// A directory offset: a LONG (or, as some writers store it, a SHORT).
    fn pointer(&self, tag: u16) -> Option<u32> {
        self.number(tag)
    }
}

#[cfg(test)]
#[path = "exif_tests.rs"]
mod tests;
