//! Save as of an image viewer in the format the chosen name asks for
//! ([`IMAGE_SAVE_FORMATS`]): the viewed file as it is when the format is its own, the
//! decoded image encoded otherwise. PNG is the format of a name without a known extension.
use midnight_core::{
    ClipboardPixels, FsError, GeneratedTextSource, IMAGE_SAVE_FORMATS, image_save_format,
};
use std::{io, path::Path, sync::Arc};

const OPERATION: &str = "save image";
/// JPEG's quality: high, with no visible loss in photographs.
const JPEG_QUALITY: u8 = 92;

#[cfg(test)]
#[path = "viewed_image_tests.rs"]
mod tests;

/// What Save as writes to `destination`: `original` when its format is the file's own
/// (named `name`), otherwise `image` encoded in the destination's format.
pub(crate) fn content(
    image: &ClipboardPixels,
    name: &str,
    destination: &Path,
    original: Arc<dyn GeneratedTextSource>,
) -> Result<Arc<dyn GeneratedTextSource>, FsError> {
    let format = image_save_format(destination).unwrap_or(0);
    if image_save_format(Path::new(name)) == Some(format) {
        return Ok(original);
    }
    let bytes = encode(image, format)
        .map_err(|message| FsError::from_io(OPERATION, destination, io::Error::other(message)))?;
    Ok(Arc::new(Encoded(bytes.into())))
}

/// `image` in the format `IMAGE_SAVE_FORMATS[format]`.
pub(crate) fn encode(image: &ClipboardPixels, format: usize) -> Result<Vec<u8>, String> {
    use image::{
        DynamicImage, ImageEncoder, ImageFormat, RgbaImage,
        codecs::{
            jpeg::JpegEncoder,
            pnm::{PnmEncoder, PnmSubtype, SampleEncoding},
        },
    };
    let label = IMAGE_SAVE_FORMATS
        .get(format)
        .map_or("image", |(label, _)| label);
    let rgba = RgbaImage::from_raw(image.width, image.height, image.rgba.to_vec())
        .filter(|_| image.is_complete())
        .ok_or("The image's pixels are incomplete.")?;
    let failed = |error: image::ImageError| format!("The {label} could not be written: {error}");
    let mut bytes = io::Cursor::new(Vec::new());
    match format {
        // Formats without transparency show the image over white, as a viewer does.
        1 => JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY)
            .encode_image(&DynamicImage::ImageRgb8(over_white(&rgba)))
            .map_err(failed)?,
        8 => {
            let rgb = over_white(&rgba);
            PnmEncoder::new(&mut bytes)
                .with_subtype(PnmSubtype::Pixmap(SampleEncoding::Binary))
                .write_image(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(failed)?
        }
        11 => DynamicImage::ImageRgb8(over_white(&rgba))
            .to_rgb32f()
            .write_to(&mut bytes, ImageFormat::Hdr)
            .map_err(failed)?,
        10 => DynamicImage::ImageRgba8(rgba)
            .to_rgba16()
            .write_to(&mut bytes, ImageFormat::Farbfeld)
            .map_err(failed)?,
        6 if image.width > 256 || image.height > 256 => {
            return Err(format!(
                "An icon is at most 256 × 256 pixels; this image is {} × {}. Choose another format.",
                image.width, image.height
            ));
        }
        _ => {
            let format = [
                ImageFormat::Png,
                ImageFormat::Jpeg,
                ImageFormat::WebP,
                ImageFormat::Gif,
                ImageFormat::Bmp,
                ImageFormat::Tiff,
                ImageFormat::Ico,
                ImageFormat::Tga,
                ImageFormat::Pnm,
                ImageFormat::Qoi,
                ImageFormat::Farbfeld,
                ImageFormat::Hdr,
            ]
            .get(format)
            .copied()
            .unwrap_or(ImageFormat::Png);
            rgba.write_to(&mut bytes, format).map_err(failed)?;
        }
    }
    Ok(bytes.into_inner())
}

/// `rgba` composited over white, without its alpha.
fn over_white(rgba: &image::RgbaImage) -> image::RgbImage {
    image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let blend = |channel: u8| {
            ((u32::from(channel) * u32::from(a) + 255 * (255 - u32::from(a)) + 127) / 255) as u8
        };
        image::Rgb([blend(r), blend(g), blend(b)])
    })
}

/// The encoded image, published like a settings export.
#[derive(Debug)]
struct Encoded(Arc<[u8]>);

impl GeneratedTextSource for Encoded {
    fn length(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_at(&self, offset: u64, output: &mut [u8]) -> io::Result<usize> {
        let start = usize::try_from(offset)
            .ok()
            .filter(|start| *start <= self.0.len())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Read past the end."))?;
        let count = output.len().min(self.0.len() - start);
        output[..count].copy_from_slice(&self.0[start..start + count]);
        Ok(count)
    }
}
