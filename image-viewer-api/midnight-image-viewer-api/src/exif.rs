//! Photo details from an image's EXIF block (API 0.5.0, protocol 3).
//!
//! A protocol-3 provider sends one `Exif` message right after `Metadata`; every field is
//! optional and an image without EXIF sends an empty one. The values come from untrusted
//! content: text is bounded and free of control and direction characters, numbers are
//! range-checked, and a host shows them as plain text only. The wire form is a list of
//! fields, each a one-byte ID, a one-byte length and its value, in any order. A reader
//! skips IDs it does not know, so a later minor version can add fields without
//! negotiation; a known ID with a wrong length or value, or one given twice, is invalid.
use crate::invalid;
use std::io;

/// Longest text field in bytes (UTF-8).
pub const MAX_EXIF_TEXT_BYTES: usize = 128;
/// Longest `Exif` message payload, the tag byte excluded.
pub const MAX_EXIF_BYTES: usize = 4096;

/// Display text from EXIF: 1 to `MAX_EXIF_TEXT_BYTES` bytes of UTF-8 that are not only
/// whitespace, without control characters or Unicode direction controls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExifText(String);

impl ExifText {
    /// Accept text that already has the wire form; anything else is invalid.
    pub fn new(text: &str) -> io::Result<Self> {
        if text.is_empty()
            || text.len() > MAX_EXIF_TEXT_BYTES
            || text.trim().is_empty()
            || text != text.trim()
            || text.chars().any(forbidden)
        {
            return Err(invalid());
        }
        Ok(Self(text.to_owned()))
    }

    /// Reduce EXIF ASCII or UTF-8 bytes to the wire form: the text ends at the first NUL
    /// (EXIF strings are NUL-terminated), invalid UTF-8 becomes U+FFFD, control and
    /// direction characters become spaces, runs of whitespace one space, and longer text is
    /// cut at a character boundary. `None` when nothing printable remains.
    pub fn sanitize(bytes: &[u8]) -> Option<Self> {
        let end = bytes
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(bytes.len());
        let text = String::from_utf8_lossy(&bytes[..end]);
        let mut cleaned = String::with_capacity(MAX_EXIF_TEXT_BYTES);
        for word in text
            .split(|character: char| character.is_whitespace() || forbidden(character))
            .filter(|word| !word.is_empty())
        {
            let separator = usize::from(!cleaned.is_empty());
            if cleaned.len() + separator >= MAX_EXIF_TEXT_BYTES {
                break;
            }
            if separator == 1 {
                cleaned.push(' ');
            }
            for character in word.chars() {
                if cleaned.len() + character.len_utf8() > MAX_EXIF_TEXT_BYTES {
                    break;
                }
                cleaned.push(character);
            }
        }
        Self::new(cleaned.trim_end()).ok()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Control characters and the Unicode bidirectional formatting characters, which could
/// reorder the text shown around a value.
fn forbidden(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

/// An unsigned EXIF RATIONAL with a nonzero denominator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ratio {
    pub numerator: u32,
    pub denominator: u32,
}

impl Ratio {
    pub fn value(self) -> f64 {
        f64::from(self.numerator) / f64::from(self.denominator)
    }
}

/// A signed EXIF SRATIONAL with a nonzero denominator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignedRatio {
    pub numerator: i32,
    pub denominator: i32,
}

impl SignedRatio {
    pub fn value(self) -> f64 {
        f64::from(self.numerator) / f64::from(self.denominator)
    }
}

/// When the photo was taken (DateTimeOriginal), as the camera's clock showed it, with the
/// offset from UTC in minutes when the image records one (OffsetTimeOriginal).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureTime {
    /// 1 to 9999.
    pub year: u16,
    /// 1 to 12.
    pub month: u8,
    /// 1 to the month's last day.
    pub day: u8,
    /// 0 to 23.
    pub hour: u8,
    /// 0 to 59.
    pub minute: u8,
    /// 0 to 60 (a leap second).
    pub second: u8,
    /// -1080 to 1080 (±18 hours).
    pub offset_minutes: Option<i16>,
}

impl CaptureTime {
    fn valid(&self) -> bool {
        (1..=9999).contains(&self.year)
            && (1..=12).contains(&self.month)
            && (1..=days_in_month(self.year, self.month)).contains(&self.day)
            && self.hour < 24
            && self.minute < 60
            && self.second <= 60
            && self
                .offset_minutes
                .is_none_or(|offset| (-1080..=1080).contains(&offset))
    }
}

/// Days in `month` (1 to 12) of the proleptic Gregorian `year`.
pub fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Where the photo was taken, in WGS 84 degrees (north and east positive), with the
/// altitude in meters above sea level when the image records it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpsPosition {
    /// -90 to 90.
    pub latitude: f64,
    /// -180 to 180.
    pub longitude: f64,
    /// Finite, within ±100,000 m.
    pub altitude: Option<f64>,
}

impl GpsPosition {
    fn valid(&self) -> bool {
        self.latitude.is_finite()
            && self.longitude.is_finite()
            && (-90.0..=90.0).contains(&self.latitude)
            && (-180.0..=180.0).contains(&self.longitude)
            && self
                .altitude
                .is_none_or(|altitude| altitude.is_finite() && altitude.abs() <= 100_000.0)
    }
}

/// The photo details of one image. `Default` is the empty value of an image without
/// EXIF (or without any field listed here).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Exif {
    /// Camera maker (Make).
    pub make: Option<ExifText>,
    /// Camera model (Model).
    pub model: Option<ExifText>,
    /// Lens model (LensModel).
    pub lens: Option<ExifText>,
    /// The program that wrote the image (Software).
    pub software: Option<ExifText>,
    pub captured: Option<CaptureTime>,
    /// Exposure time in seconds (ExposureTime).
    pub exposure_time: Option<Ratio>,
    /// Aperture as an f-number (FNumber).
    pub f_number: Option<Ratio>,
    /// ISO speed (PhotographicSensitivity); positive.
    pub iso: Option<u32>,
    /// Focal length in millimeters (FocalLength).
    pub focal_length: Option<Ratio>,
    /// Focal length for 35 mm film in millimeters (FocalLengthIn35mmFilm); positive.
    pub focal_length_35mm: Option<u32>,
    /// Exposure compensation in EV (ExposureBiasValue).
    pub exposure_bias: Option<SignedRatio>,
    /// The EXIF Flash value; bit 0 says whether the flash fired.
    pub flash: Option<u16>,
    pub gps: Option<GpsPosition>,
}

const MAKE: u8 = 1;
const MODEL: u8 = 2;
const LENS: u8 = 3;
const SOFTWARE: u8 = 4;
const CAPTURED: u8 = 5;
const EXPOSURE_TIME: u8 = 6;
const F_NUMBER: u8 = 7;
const ISO: u8 = 8;
const FOCAL_LENGTH: u8 = 9;
const FOCAL_LENGTH_35MM: u8 = 10;
const EXPOSURE_BIAS: u8 = 11;
const FLASH: u8 = 12;
const GPS: u8 = 13;
/// No offset in a `CAPTURED` field.
const NO_OFFSET: i16 = i16::MIN;

impl Exif {
    /// True when no field is present.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Check every present value against its documented range.
    pub fn validate(&self) -> io::Result<()> {
        let ratios = [self.exposure_time, self.f_number, self.focal_length];
        if ratios.iter().flatten().any(|ratio| ratio.denominator == 0)
            || self.exposure_bias.is_some_and(|bias| bias.denominator == 0)
            || self.iso == Some(0)
            || self.focal_length_35mm == Some(0)
            || self.captured.is_some_and(|time| !time.valid())
            || self.gps.is_some_and(|gps| !gps.valid())
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub(crate) fn encode(&self, out: &mut Vec<u8>) -> io::Result<()> {
        self.validate()?;
        let start = out.len();
        let mut field = |id: u8, value: &[u8]| {
            out.push(id);
            out.push(value.len() as u8);
            out.extend_from_slice(value);
        };
        for (id, text) in [
            (MAKE, &self.make),
            (MODEL, &self.model),
            (LENS, &self.lens),
            (SOFTWARE, &self.software),
        ] {
            if let Some(text) = text {
                field(id, text.as_str().as_bytes());
            }
        }
        if let Some(time) = self.captured {
            let mut value = Vec::with_capacity(9);
            value.extend_from_slice(&time.year.to_le_bytes());
            value.extend_from_slice(&[time.month, time.day, time.hour, time.minute, time.second]);
            value.extend_from_slice(&time.offset_minutes.unwrap_or(NO_OFFSET).to_le_bytes());
            field(CAPTURED, &value);
        }
        for (id, ratio) in [
            (EXPOSURE_TIME, self.exposure_time),
            (F_NUMBER, self.f_number),
            (FOCAL_LENGTH, self.focal_length),
        ] {
            if let Some(ratio) = ratio {
                let mut value = ratio.numerator.to_le_bytes().to_vec();
                value.extend_from_slice(&ratio.denominator.to_le_bytes());
                field(id, &value);
            }
        }
        for (id, number) in [(ISO, self.iso), (FOCAL_LENGTH_35MM, self.focal_length_35mm)] {
            if let Some(number) = number {
                field(id, &number.to_le_bytes());
            }
        }
        if let Some(bias) = self.exposure_bias {
            let mut value = bias.numerator.to_le_bytes().to_vec();
            value.extend_from_slice(&bias.denominator.to_le_bytes());
            field(EXPOSURE_BIAS, &value);
        }
        if let Some(flash) = self.flash {
            field(FLASH, &flash.to_le_bytes());
        }
        if let Some(gps) = self.gps {
            let mut value = gps.latitude.to_le_bytes().to_vec();
            value.extend_from_slice(&gps.longitude.to_le_bytes());
            if let Some(altitude) = gps.altitude {
                value.extend_from_slice(&altitude.to_le_bytes());
            }
            field(GPS, &value);
        }
        if out.len() - start > MAX_EXIF_BYTES {
            return Err(invalid());
        }
        Ok(())
    }

    pub(crate) fn decode(mut bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() > MAX_EXIF_BYTES {
            return Err(invalid());
        }
        let mut exif = Self::default();
        let mut seen = [false; 256];
        while let [id, length, rest @ ..] = bytes {
            let length = usize::from(*length);
            let (value, rest) = rest.split_at_checked(length).ok_or_else(invalid)?;
            bytes = rest;
            if std::mem::replace(&mut seen[usize::from(*id)], true) {
                return Err(invalid());
            }
            let text = || {
                std::str::from_utf8(value)
                    .map_err(|_| invalid())
                    .and_then(ExifText::new)
                    .map(Some)
            };
            let u32_at = |offset: usize| -> io::Result<u32> {
                Ok(u32::from_le_bytes(
                    value[offset..offset + 4]
                        .try_into()
                        .map_err(|_| invalid())?,
                ))
            };
            let f64_at = |offset: usize| -> io::Result<f64> {
                Ok(f64::from_le_bytes(
                    value[offset..offset + 8]
                        .try_into()
                        .map_err(|_| invalid())?,
                ))
            };
            let ratio = || -> io::Result<Option<Ratio>> {
                if value.len() != 8 {
                    return Err(invalid());
                }
                Ok(Some(Ratio {
                    numerator: u32_at(0)?,
                    denominator: u32_at(4)?,
                }))
            };
            let number = || -> io::Result<Option<u32>> {
                if value.len() != 4 {
                    return Err(invalid());
                }
                u32_at(0).map(Some)
            };
            match *id {
                MAKE => exif.make = text()?,
                MODEL => exif.model = text()?,
                LENS => exif.lens = text()?,
                SOFTWARE => exif.software = text()?,
                CAPTURED => {
                    let [y0, y1, month, day, hour, minute, second, o0, o1] = *value else {
                        return Err(invalid());
                    };
                    let offset = i16::from_le_bytes([o0, o1]);
                    exif.captured = Some(CaptureTime {
                        year: u16::from_le_bytes([y0, y1]),
                        month,
                        day,
                        hour,
                        minute,
                        second,
                        offset_minutes: (offset != NO_OFFSET).then_some(offset),
                    });
                }
                EXPOSURE_TIME => exif.exposure_time = ratio()?,
                F_NUMBER => exif.f_number = ratio()?,
                FOCAL_LENGTH => exif.focal_length = ratio()?,
                ISO => exif.iso = number()?,
                FOCAL_LENGTH_35MM => exif.focal_length_35mm = number()?,
                EXPOSURE_BIAS => {
                    let ratio = ratio()?.ok_or_else(invalid)?;
                    exif.exposure_bias = Some(SignedRatio {
                        numerator: ratio.numerator as i32,
                        denominator: ratio.denominator as i32,
                    });
                }
                FLASH => {
                    let [low, high] = *value else {
                        return Err(invalid());
                    };
                    exif.flash = Some(u16::from_le_bytes([low, high]));
                }
                GPS => {
                    if value.len() != 16 && value.len() != 24 {
                        return Err(invalid());
                    }
                    exif.gps = Some(GpsPosition {
                        latitude: f64_at(0)?,
                        longitude: f64_at(8)?,
                        altitude: (value.len() == 24).then(|| f64_at(16)).transpose()?,
                    });
                }
                // A field of a later minor version.
                _ => {}
            }
        }
        if !bytes.is_empty() {
            return Err(invalid());
        }
        exif.validate()?;
        Ok(exif)
    }
}

#[cfg(test)]
#[path = "exif_tests.rs"]
mod tests;
