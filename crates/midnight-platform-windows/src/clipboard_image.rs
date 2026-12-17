//! Which clipboard image format to read. PNG keeps transparency exactly; CF_DIBV5 keeps
//! an alpha channel; CF_DIB is what every bitmap offers, since Windows synthesizes it
//! (and CF_DIBV5) from a program's CF_BITMAP.
use midnight_core::{ClipboardImage, ClipboardImageCopy, FsError};
use std::{io, path::Path};
use windows_sys::Win32::System::{
    DataExchange::RegisterClipboardFormatW,
    Ole::{CF_DIB, CF_DIBV5},
};

/// The registered PNG formats: "PNG" (browsers, Office, Snipping Tool) and the MIME name
/// some cross-platform toolkits use.
fn png_formats() -> [u32; 2] {
    // SAFETY: registering returns the existing format of each static NUL-terminated name.
    unsafe {
        [
            RegisterClipboardFormatW(windows_sys::w!("PNG")),
            RegisterClipboardFormatW(windows_sys::w!("image/png")),
        ]
    }
}

/// The registered "PNG" format that Copy publishes an image in; 0 when registering failed.
pub(crate) fn png_format() -> u32 {
    png_formats()[0]
}

/// The layout of a 32-bit CF_DIBV5 bitmap of an image: a BITMAPV5HEADER with the
/// channel masks of BGRA pixels and the sRGB color space, then the rows bottom-up, as
/// most programs expect.
pub(crate) struct BitmapV5 {
    pub length: usize,
}

const V5_HEADER: usize = 124;

/// The bitmap's layout, or why the image cannot be one.
pub(crate) fn bitmap_v5(image: &ClipboardImageCopy<'_>) -> Result<BitmapV5, &'static str> {
    let pixels = u64::from(image.width) * u64::from(image.height) * 4;
    if image.width == 0
        || image.height == 0
        || image.width > i32::MAX as u32
        || image.height > i32::MAX as u32
        || pixels != image.rgba.len() as u64
        || pixels > u64::from(u32::MAX)
    {
        return Err("The copied image has no complete pixels.");
    }
    Ok(BitmapV5 {
        length: V5_HEADER + image.rgba.len(),
    })
}

impl BitmapV5 {
    /// Write the header and the pixels into `output`, `self.length` zeroed bytes.
    pub(crate) fn write(&self, image: &ClipboardImageCopy<'_>, output: &mut [u8]) {
        const BI_BITFIELDS: u32 = 3;
        const LCS_SRGB: u32 = u32::from_be_bytes(*b"sRGB");
        const LCS_GM_IMAGES: u32 = 4;
        let (header, rows) = output.split_at_mut(V5_HEADER);
        let mut put =
            |at: usize, value: u32| header[at..at + 4].copy_from_slice(&value.to_le_bytes());
        put(0, V5_HEADER as u32);
        put(4, image.width);
        // A positive height: the rows are stored bottom-up.
        put(8, image.height);
        put(12, 1 | (32 << 16));
        put(16, BI_BITFIELDS);
        put(20, image.rgba.len() as u32);
        put(40, 0x00ff_0000);
        put(44, 0x0000_ff00);
        put(48, 0x0000_00ff);
        put(52, 0xff00_0000);
        put(56, LCS_SRGB);
        put(108, LCS_GM_IMAGES);
        let stride = image.width as usize * 4;
        for (target, source) in rows
            .chunks_exact_mut(stride)
            .zip(image.rgba.chunks_exact(stride).rev())
        {
            let (targets, _) = target.as_chunks_mut::<4>();
            let (sources, _) = source.as_chunks::<4>();
            for (target, [red, green, blue, alpha]) in targets.iter_mut().zip(sources) {
                *target = [*blue, *green, *red, *alpha];
            }
        }
    }
}

/// The clipboard's image in the first offered format, read with `read` while the caller
/// holds the clipboard open; `read` returns None for a format the clipboard lacks.
pub(crate) fn read(
    mut read: impl FnMut(u32) -> Result<Option<Vec<u8>>, FsError>,
) -> Result<ClipboardImage, FsError> {
    for format in png_formats() {
        if format != 0
            && let Some(bytes) = read(format)?
        {
            return Ok(ClipboardImage::Png(bytes));
        }
    }
    for format in [CF_DIBV5, CF_DIB] {
        if let Some(bytes) = read(u32::from(format))? {
            return Ok(ClipboardImage::Dib(bytes));
        }
    }
    Err(FsError::from_io(
        "Windows clipboard image",
        Path::new(""),
        io::Error::new(io::ErrorKind::NotFound, "The clipboard contains no image."),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn offered(formats: &[(u32, &[u8])]) -> Result<ClipboardImage, FsError> {
        let formats: HashMap<u32, Vec<u8>> = formats
            .iter()
            .map(|(format, bytes)| (*format, bytes.to_vec()))
            .collect();
        read(|format| Ok(formats.get(&format).cloned()))
    }

    #[test]
    fn a_copied_image_becomes_a_bottom_up_bgra_v5_bitmap_with_alpha_masks() {
        // Two rows of two pixels: red, green / blue, half-transparent white.
        let rgba = [
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 128,
        ];
        let image = ClipboardImageCopy {
            width: 2,
            height: 2,
            rgba: &rgba,
            png: b"png",
        };
        let layout = bitmap_v5(&image).unwrap();
        let mut bitmap = vec![0; layout.length];
        layout.write(&image, &mut bitmap);
        let at = |offset: usize| u32::from_le_bytes(bitmap[offset..offset + 4].try_into().unwrap());
        assert_eq!(bitmap.len(), 124 + 16);
        assert_eq!((at(0), at(4), at(8)), (124, 2, 2));
        assert_eq!(at(12), 1 | (32 << 16));
        assert_eq!((at(16), at(20)), (3, 16));
        assert_eq!(
            (at(40), at(44), at(48), at(52)),
            (0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0xff00_0000)
        );
        assert_eq!(at(56), u32::from_be_bytes(*b"sRGB"));
        // The bottom row first, each pixel as B, G, R, A.
        assert_eq!(
            &bitmap[124..],
            &[
                255, 0, 0, 255, 255, 255, 255, 128, 0, 0, 255, 255, 0, 255, 0, 255
            ]
        );
        let short = ClipboardImageCopy {
            rgba: &rgba[..15],
            ..image
        };
        assert!(bitmap_v5(&short).is_err());
    }

    #[test]
    fn png_is_preferred_then_the_v5_bitmap_then_the_plain_bitmap() {
        let [png, mime] = png_formats();
        assert!(png != 0 && mime != 0 && png != mime);
        let (dib, v5) = (u32::from(CF_DIB), u32::from(CF_DIBV5));
        let all: [(u32, &[u8]); 4] = [(dib, b"dib"), (v5, b"v5"), (mime, b"mime"), (png, b"png")];
        assert_eq!(offered(&all).unwrap(), ClipboardImage::Png(b"png".to_vec()));
        assert_eq!(
            offered(&all[..3]).unwrap(),
            ClipboardImage::Png(b"mime".to_vec())
        );
        assert_eq!(
            offered(&all[..2]).unwrap(),
            ClipboardImage::Dib(b"v5".to_vec())
        );
        assert_eq!(
            offered(&all[..1]).unwrap(),
            ClipboardImage::Dib(b"dib".to_vec())
        );
        let error = offered(&[(13, b"text")]).unwrap_err();
        assert_eq!(error.kind, io::ErrorKind::NotFound);
    }

    #[test]
    fn a_format_that_cannot_be_read_ends_the_read() {
        let mut asked = Vec::new();
        let result = read(|format| {
            asked.push(format);
            Err(FsError::from_io(
                "Windows clipboard",
                Path::new(""),
                io::ErrorKind::InvalidData.into(),
            ))
        });
        assert_eq!(result.unwrap_err().kind, io::ErrorKind::InvalidData);
        assert_eq!(
            asked.len(),
            1,
            "no other format is tried after a failed read"
        );
    }
}
