//! Shared codecs for the independent image viewer and thumbnail workers.
//! Call only after the caller has entered its restricted process boundary.
#![forbid(unsafe_code)]

use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage, codecs::jpeg::JpegDecoder,
    metadata::Orientation,
};
use moxcms::{ColorProfile, DataColorSpace, Layout};
use std::io::{self, BufRead, Cursor, Read, Seek, SeekFrom};
mod avif;
mod pixels;
mod svg;
mod window;

/// Original dimensions and RGBA storage are bounded independently of requested thumbnails.
pub(crate) const MAX_DECODED_EDGE: u32 = 32768;
/// Maximum retained original RGBA bytes of a full decode, also the decoder's native
/// allocation budget: the image viewer API's `MAX_DECODED_BYTES` (256 MiB since API 0.4.0).
pub(crate) const MAX_DECODED_BYTES: u64 = 256 * 1024 * 1024;
/// The same budget for the original of a thumbnail. Thumbnail workers have 512 MiB of
/// memory, half of an image viewer's, so they keep the former 128 MiB: a decode needs a
/// multiple of its output (a progressive JPEG keeps two bytes of coefficients per sample).
pub(crate) const MAX_THUMBNAIL_SOURCE_BYTES: u64 = 128 * 1024 * 1024;
/// Largest JPEG file, for a full decode and a thumbnail alike. image-rs reads a JPEG to
/// its end into a growing buffer (128 MiB for this file size) before decoding, whatever
/// its dimensions, and a progressive CMYK JPEG then keeps two bytes of coefficients per
/// sample besides its output: about 710 MiB at 256 MiB of RGBA. Measured peak with this
/// bound: 835 MiB of the image workers' 1 GiB (a 128 MiB file grew its buffer to 256 MiB
/// and peaked at 963 MiB). A thumbnail's decoder allocations and original are bounded
/// by `MAX_THUMBNAIL_SOURCE_BYTES` (128 MiB each), so this buffer and both fit its
/// worker's 512 MiB (by this sum; not measured). Without the bound a JPEG of small
/// dimensions padded with huge APP or COM segments (a 300 MiB file buffers 512 MiB)
/// exceeds that worker's limit.
pub(crate) const MAX_JPEG_FILE_BYTES: u64 = 96 * 1024 * 1024;
/// Largest EXIF block returned with a full decode. A JPEG's EXIF segment holds at most
/// 64 KiB; a larger block (PNG eXIf, WebP EXIF chunk) is left out rather than copied.
pub const MAX_EXIF_BYTES: usize = 1024 * 1024;

fn validate_dimensions(width: u32, height: u32, max_bytes: u64) -> io::Result<()> {
    if width == 0
        || height == 0
        || width > MAX_DECODED_EDGE
        || height > MAX_DECODED_EDGE
        || u64::from(width) * u64::from(height) * 4 > max_bytes
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Image dimensions exceed budget",
        ));
    }
    Ok(())
}

/// A decoded still image and what it leaves out.
#[derive(Debug)]
pub struct Decoded {
    /// Oriented straight-alpha sRGB RGBA8 pixels.
    pub pixels: RgbaImage,
    /// For SVG, one short sentence naming content that was skipped instead of drawn
    /// (scripts, HTML in `foreignObject`, linked files, undecodable embedded images), for
    /// a status line: at most 160 printable ASCII characters without `/` or `\`. `None`
    /// when nothing was skipped, and for raster formats.
    pub note: Option<String>,
    /// The raw EXIF block (a TIFF structure from its byte-order mark) of a JPEG, PNG or
    /// WebP original, at most `MAX_EXIF_BYTES`. `None` without one, for other formats and
    /// for thumbnails, which do not read it.
    pub exif: Option<Vec<u8>>,
}

/// Decode a first still frame to oriented straight-alpha sRGB RGBA8.
/// A thumbnail bound preserves aspect ratio and never enlarges the original.
/// SVG rasterizes directly at that size instead of allocating its full original raster.
/// A raster original has at most 256 MiB of RGBA, or 128 MiB for a thumbnail.
pub fn decode<R: Read + Seek + ?Sized>(
    stream: &mut R,
    thumbnail: Option<(u32, u32)>,
) -> io::Result<RgbaImage> {
    decode_with_note(stream, thumbnail).map(|decoded| decoded.pixels)
}

/// [`decode`], also returning the note about skipped SVG content.
///
/// Errors: `InvalidData` for damaged or incomplete content, whose text continues the
/// sentence "This image is damaged or incomplete:"; for an SVG limit (`FileTooLarge`) or
/// unsupported construct (`Unsupported`), a complete sentence that starts with "This ".
pub fn decode_with_note<R: Read + Seek + ?Sized>(
    stream: &mut R,
    thumbnail: Option<(u32, u32)>,
) -> io::Result<Decoded> {
    if let Some((width, height)) = thumbnail {
        validate_dimensions(width, height, MAX_DECODED_BYTES)?;
    }
    // Each broker read crosses a process boundary and validates the captured
    // source. Batch decoder reads without preloading the complete file, and keep
    // fetched bytes across codec seeks.
    let buffered = window::Window::new(stream)?;
    let reader = ImageReader::new(buffered).with_guessed_format()?;
    if reader.format().is_none() {
        return svg::decode(reader.into_inner(), thumbnail);
    }
    let reader = if reader.format() == Some(ImageFormat::Jpeg) {
        // Every broker stream (image viewer and thumbnail SDKs) seeks from its captured
        // length, so the end is known without reading the file.
        let mut source = reader.into_inner();
        let start = source.stream_position()?;
        let end = source.seek(SeekFrom::End(0))?;
        source.seek(SeekFrom::Start(start))?;
        if end.saturating_sub(start) > MAX_JPEG_FILE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                format!(
                    "This JPEG file is larger than {} MiB, the limit for JPEG images.",
                    MAX_JPEG_FILE_BYTES >> 20
                ),
            ));
        }
        ImageReader::with_format(source, ImageFormat::Jpeg)
    } else {
        reader
    };
    let budget = if thumbnail.is_some() {
        MAX_THUMBNAIL_SOURCE_BYTES
    } else {
        MAX_DECODED_BYTES
    };
    let (pixels, exif) = raster(reader, thumbnail, budget, thumbnail.is_none())?;
    Ok(Decoded {
        pixels,
        note: None,
        exif,
    })
}

/// Decode an image that an SVG embeds as a `data:` URI: PNG, JPEG, GIF or WebP, with
/// every limit of a raster file, but at most `max_bytes` of pixels. Never SVG, so
/// embedding cannot recurse.
pub(crate) fn embedded_raster(bytes: &[u8], max_bytes: u64) -> io::Result<RgbaImage> {
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    match reader.format() {
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP) => {
            raster(reader, None, max_bytes, false).map(|(pixels, _)| pixels)
        }
        _ => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Embedded image format is not supported",
        )),
    }
}

/// Decode a raster whose native and RGBA8 pixels each fit `max_bytes`, and its EXIF
/// block when `exif` asks for it.
fn raster<R: BufRead + Seek>(
    mut reader: ImageReader<R>,
    thumbnail: Option<(u32, u32)>,
    max_bytes: u64,
    exif: bool,
) -> io::Result<(RgbaImage, Option<Vec<u8>>)> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODED_EDGE);
    limits.max_image_height = Some(MAX_DECODED_EDGE);
    limits.max_alloc = Some(max_bytes);
    let mut decoder = match reader.format() {
        Some(ImageFormat::Avif) => {
            let mut decoder = avif::decoder(reader.into_inner())?;
            decoder.set_limits(limits).map_err(io::Error::other)?;
            Source::Other(Box::new(decoder))
        }
        Some(ImageFormat::Jpeg) => {
            let mut decoder = JpegDecoder::new(reader.into_inner()).map_err(io::Error::other)?;
            decoder.set_limits(limits).map_err(io::Error::other)?;
            Source::Jpeg(decoder)
        }
        _ => {
            reader.limits(limits);
            Source::Other(Box::new(reader.into_decoder().map_err(io::Error::other)?))
        }
    };
    let (width, height) = decoder.as_mut().dimensions();
    validate_dimensions(width, height, max_bytes)?;
    if decoder.as_mut().total_bytes() > max_bytes {
        return Err(io::Error::other("Decoded image exceeds allocation budget"));
    }
    let (orientation, exif) = orientation_and_exif(decoder.as_mut(), exif)?;
    let icc = decoder.as_mut().icc_profile().map_err(io::Error::other)?;
    if icc
        .as_ref()
        .is_some_and(|profile| profile.len() > 4 * 1024 * 1024)
    {
        return Err(io::Error::other("Embedded color profile exceeds budget"));
    }
    let profile = icc
        .map(|icc| ColorProfile::new_from_slice(&icc))
        .transpose()
        .map_err(io::Error::other)?;
    // CICP-only color signalling (AVIF nclx, PNG cICP) is not converted: image-rs
    // tags every decoded image as sRGB, so its pixels are used as sRGB as before.
    let mut decoded = match decoder {
        // A full JPEG decode is retained as RGBA: decoding to it directly skips an RGB
        // copy of the image. A thumbnail keeps the smaller RGB original for its reduction.
        Source::Jpeg(jpeg) if thumbnail.is_none() && jpeg.decodes_to_rgba8() => {
            let mut rgba = vec![0; width as usize * height as usize * 4];
            jpeg.read_image_rgba8(&mut rgba).map_err(io::Error::other)?;
            let rgba = RgbaImage::from_raw(width, height, rgba).expect("four samples per pixel");
            DynamicImage::ImageRgba8(rgba)
        }
        Source::Jpeg(jpeg) => DynamicImage::from_decoder(jpeg).map_err(io::Error::other)?,
        Source::Other(other) => DynamicImage::from_decoder(other).map_err(io::Error::other)?,
    };
    let gray = !decoded.color().has_color();
    let conversion = profile
        .map(|profile| Conversion::new(profile, gray))
        .transpose()?
        .flatten();
    if let Some((width, height)) = thumbnail {
        // Reduce first so orientation only moves the small result.
        let (width, height) = if transposes(orientation) {
            (height, width)
        } else {
            (width, height)
        };
        decoded = reduce(decoded, width, height);
    }
    let mut pixels = pixels::orient(pixels::into_rgba8(decoded), orientation);
    if let Some(conversion) = conversion {
        conversion.apply(&mut pixels)?;
    }
    Ok((pixels, exif))
}

/// The decoder of a raster original: JPEG's own type, for its RGBA8 output.
enum Source<'a, R: BufRead + Seek + 'a> {
    Jpeg(JpegDecoder<R>),
    Other(Box<dyn ImageDecoder + 'a>),
}

impl<'a, R: BufRead + Seek + 'a> Source<'a, R> {
    fn as_mut(&mut self) -> &mut (dyn ImageDecoder + 'a) {
        match self {
            Self::Jpeg(jpeg) => jpeg,
            Self::Other(other) => other.as_mut(),
        }
    }
}

/// The orientation, and the EXIF block when `exif` asks for it. The block is read
/// first: image-rs's JPEG and WebP decoders find the orientation by reading the block
/// and keep it, so asking for the orientation afterwards reads nothing more. In the
/// other order a JPEG's headers are parsed twice and a WebP's EXIF chunk is read twice
/// through the brokered source. Unreadable EXIF leaves the details out and never fails
/// the image; the orientation then reads it again and fails as before.
fn orientation_and_exif<D: ImageDecoder + ?Sized>(
    decoder: &mut D,
    exif: bool,
) -> io::Result<(Orientation, Option<Vec<u8>>)> {
    let exif = if exif {
        decoder
            .exif_metadata()
            .ok()
            .flatten()
            .filter(|exif| exif.len() <= MAX_EXIF_BYTES)
    } else {
        None
    };
    let orientation = decoder.orientation().map_err(io::Error::other)?;
    Ok((orientation, exif))
}

fn transposes(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

/// Reduce without enlarging. image-rs's box filter averages straight-alpha color
/// channels independently, which darkens or tints edges next to transparent
/// pixels; colors are therefore averaged with alpha weights.
fn reduce(image: DynamicImage, width: u32, height: u32) -> DynamicImage {
    if width >= image.width() && height >= image.height() {
        // Nothing to reduce: keep the decoded samples exactly (an icon smaller than
        // its cell must not pass through 8-bit premultiplication).
        return image;
    }
    let (width, height) = (width.min(image.width()), height.min(image.height()));
    if !image.color().has_alpha() {
        return pixels::thumbnail(&image, width, height);
    }
    let mut pixels = image.into_rgba8();
    for pixel in pixels.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        for channel in &mut pixel.0[..3] {
            *channel = ((u32::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    let mut reduced =
        pixels::thumbnail(&DynamicImage::ImageRgba8(pixels), width, height).into_rgba8();
    for pixel in reduced.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        if alpha == 0 {
            pixel.0 = [0; 4];
            continue;
        }
        for channel in &mut pixel.0[..3] {
            *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
        }
    }
    DynamicImage::ImageRgba8(reduced)
}

/// Whether a profile's conversion to sRGB keeps every probed sample. For a gray profile
/// the probe is every level, so the answer is exact. For an RGB profile it is every
/// level of each primary, secondary and gray, a lattice of 18 levels per channel and
/// some alpha values: a profile that moves none of them differs from sRGB by at most
/// rounding elsewhere, and its pixels are kept as decoded.
fn leaves_samples(
    transform: &(dyn moxcms::TransformExecutor<u8> + Send + Sync),
    gray: bool,
) -> io::Result<bool> {
    let mut probe: Vec<[u8; 4]> = Vec::new();
    if gray {
        probe.extend((0..=255).map(|level| [level, level, level, 255]));
    } else {
        for level in 0..=255u8 {
            for mask in 1..8u8 {
                let channel = |bit: u8| if mask & bit != 0 { level } else { 0 };
                probe.push([channel(1), channel(2), channel(4), 255]);
            }
        }
        let lattice = (0..=255u8).step_by(15);
        for red in lattice.clone() {
            for green in lattice.clone() {
                for blue in lattice.clone() {
                    probe.push([red, green, blue, 255]);
                }
            }
        }
    }
    let (green, blue) = if gray { (200, 200) } else { (120, 40) };
    probe.extend([0, 1, 128, 254].map(|alpha| [200, green, blue, alpha]));
    let source: Vec<u8> = if gray {
        probe
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[3]])
            .collect()
    } else {
        probe.concat()
    };
    let mut converted = vec![0; probe.len() * 4];
    transform
        .transform(&source, &mut converted)
        .map_err(io::Error::other)?;
    Ok(converted == probe.concat())
}

/// Embedded ICC handling. RGB profiles, and gray profiles of gray images, are
/// converted to sRGB; anything else is rejected rather than claiming sRGB, except
/// CMYK (see `new`).
struct Conversion {
    transform: std::sync::Arc<moxcms::Transform8BitExecutor>,
    gray: bool,
}

impl Conversion {
    fn new(profile: ColorProfile, gray_image: bool) -> io::Result<Option<Self>> {
        let srgb = ColorProfile::new_srgb();
        let source = match profile.color_space {
            DataColorSpace::Rgb => Layout::Rgba,
            // A gray profile describes only gray samples.
            DataColorSpace::Gray if gray_image => Layout::GrayAlpha,
            // image-rs has already converted CMYK samples to RGB without a profile,
            // exactly as for CMYK files that carry none; the CMYK profile cannot
            // describe those RGB samples, so it is not applied.
            DataColorSpace::Cmyk => return Ok(None),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Unsupported ICC color model",
                ));
            }
        };
        let transform = profile
            .create_transform_8bit(source, &srgb, Layout::Rgba, Default::default())
            .map_err(io::Error::other)?;
        let gray = source == Layout::GrayAlpha;
        if leaves_samples(transform.as_ref(), gray)? {
            // An sRGB profile, as phones and photo editors embed: converting would rewrite
            // every pixel with itself (moxcms 0.8.1 maps all 16.7 million colors of its
            // own sRGB profile to themselves), about a millisecond per megapixel.
            return Ok(None);
        }
        Ok(Some(Self { transform, gray }))
    }

    fn apply(&self, pixels: &mut RgbaImage) -> io::Result<()> {
        // Row-sized conversion buffers avoid retaining a second full image.
        let stride = pixels.width() as usize * 4;
        let mut row = vec![0; stride];
        let mut gray = Vec::new();
        for bytes in pixels.as_mut().chunks_exact_mut(stride) {
            let source = if self.gray {
                // Gray samples were replicated into R, G and B.
                gray.clear();
                gray.extend(
                    bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|pixel| [pixel[0], pixel[3]]),
                );
                gray.as_slice()
            } else {
                &*bytes
            };
            self.transform
                .transform(source, &mut row)
                .map_err(io::Error::other)?;
            bytes.copy_from_slice(&row);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_profile_policy_by_model() {
        let profile = |space| {
            let mut profile = ColorProfile::new_srgb();
            profile.color_space = space;
            profile
        };
        assert!(
            Conversion::new(ColorProfile::new_display_p3(), false)
                .unwrap()
                .is_some()
        );
        // sRGB itself converts nothing.
        assert!(
            Conversion::new(profile(DataColorSpace::Rgb), false)
                .unwrap()
                .is_none()
        );
        let gamma_gray = ColorProfile::new_gray_with_gamma(2.2);
        assert!(Conversion::new(gamma_gray, true).unwrap().is_some());
        let gray = ColorProfile::new_gray_with_gamma(1.0);
        assert!(Conversion::new(gray.clone(), true).unwrap().is_some());
        assert_eq!(
            Conversion::new(gray, false).err().unwrap().kind(),
            io::ErrorKind::Unsupported
        );
        assert!(
            Conversion::new(profile(DataColorSpace::Cmyk), false)
                .unwrap()
                .is_none()
        );
        for space in [DataColorSpace::Lab, DataColorSpace::YCbr] {
            assert_eq!(
                Conversion::new(profile(space), false).err().unwrap().kind(),
                io::ErrorKind::Unsupported
            );
        }
    }

    #[test]
    fn alpha_weighted_reduction_keeps_edge_color_and_reduces_before_orientation() {
        // Opaque red beside transparent black: the plain box filter yields (128,0,0,128).
        let mut image = RgbaImage::new(4, 2);
        for (x, _, pixel) in image.enumerate_pixels_mut() {
            *pixel = if x < 2 {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 0, 0, 0])
            };
        }
        let reduced = reduce(DynamicImage::ImageRgba8(image), 1, 1).into_rgba8();
        assert_eq!(reduced.get_pixel(0, 0).0, [255, 0, 0, 128]);
        assert!(transposes(Orientation::Rotate90));
        assert!(!transposes(Orientation::FlipVertical));
    }

    #[test]
    fn images_within_the_bound_keep_their_exact_samples() {
        // A faint pixel loses most of its color precision through 8-bit
        // premultiplication; an icon smaller than its cell must not be touched.
        let icon =
            DynamicImage::ImageRgba8(RgbaImage::from_pixel(16, 16, image::Rgba([201, 37, 99, 4])));
        assert_eq!(reduce(icon.clone(), 96, 96), icon);
        assert_eq!(reduce(icon.clone(), 16, 16), icon);
        let mut wide = RgbaImage::from_pixel(32, 16, image::Rgba([201, 37, 99, 4]));
        wide.put_pixel(0, 0, image::Rgba([0, 0, 0, 255]));
        let wide = DynamicImage::ImageRgba8(wide);
        // One bound below the image still reduces it.
        assert_eq!(reduce(wide.clone(), 16, 96).width(), 16);
        let gray = DynamicImage::ImageLumaA16(image::ImageBuffer::from_pixel(
            8,
            8,
            image::LumaA([40_000u16, 300]),
        ));
        assert_eq!(reduce(gray.clone(), 8, 8), gray);
    }

    /// A decoder that, like image-rs's JPEG and WebP decoders, reads its EXIF block for the
    /// orientation unless it has read it already, and counts the reads.
    struct ExifReads {
        reads: usize,
        orientation: Option<Orientation>,
    }

    /// A little-endian TIFF structure with one entry: Orientation 6 (rotate 90°).
    const ROTATED: [u8; 26] = [
        b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
    ];

    impl ImageDecoder for ExifReads {
        fn dimensions(&self) -> (u32, u32) {
            (1, 1)
        }

        fn color_type(&self) -> image::ColorType {
            image::ColorType::Rgba8
        }

        fn read_image(self, _: &mut [u8]) -> image::ImageResult<()> {
            unreachable!("only metadata is read")
        }

        fn read_image_boxed(self: Box<Self>, _: &mut [u8]) -> image::ImageResult<()> {
            unreachable!("only metadata is read")
        }

        fn exif_metadata(&mut self) -> image::ImageResult<Option<Vec<u8>>> {
            self.reads += 1;
            self.orientation = Orientation::from_exif_chunk(&ROTATED);
            Ok(Some(ROTATED.to_vec()))
        }

        fn orientation(&mut self) -> image::ImageResult<Orientation> {
            if self.orientation.is_none() {
                self.exif_metadata()?;
            }
            Ok(self.orientation.expect("read with the block"))
        }
    }

    #[test]
    fn the_exif_block_is_read_once_for_details_and_orientation() {
        for details in [true, false] {
            let mut decoder = ExifReads {
                reads: 0,
                orientation: None,
            };
            let (orientation, exif) = orientation_and_exif(&mut decoder, details).unwrap();
            assert_eq!(orientation, Orientation::Rotate90);
            assert_eq!(exif, details.then(|| ROTATED.to_vec()));
            assert_eq!(decoder.reads, 1);
        }
    }
}
