//! RGBA8 conversion and EXIF orientation of decoded pixels. image-rs does both one pixel
//! at a time through generic accessors: expanding a 24-megapixel RGB image took about
//! 30 ms and rotating it a quarter turn about 135 ms
//! (docs/verification/2026-12-07-image-decoding-speed.md).
use image::{DynamicImage, ImageBuffer, RgbaImage, metadata::Orientation};

/// Pixels of a square of the source per orientation step, so that both the rows read and
/// the columns written stay in cache.
const TILE: usize = 64;

/// The same samples as image-rs's `into_rgba8`, expanded without per-pixel dispatch.
pub(crate) fn into_rgba8(image: DynamicImage) -> RgbaImage {
    let (width, height) = (image.width(), image.height());
    let expand = |pixels: usize, fill: &mut dyn FnMut(&mut Vec<u8>)| {
        let mut rgba = Vec::with_capacity(pixels * 4);
        fill(&mut rgba);
        ImageBuffer::from_raw(width, height, rgba).expect("four samples per pixel")
    };
    let pixels = width as usize * height as usize;
    match image {
        DynamicImage::ImageRgba8(rgba) => rgba,
        DynamicImage::ImageRgb8(rgb) => expand(pixels, &mut |rgba| {
            for pixel in rgb.as_raw().as_chunks::<3>().0 {
                rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
            }
        }),
        DynamicImage::ImageLuma8(luma) => expand(pixels, &mut |rgba| {
            for &value in luma.as_raw() {
                rgba.extend_from_slice(&[value, value, value, 255]);
            }
        }),
        DynamicImage::ImageLumaA8(luma) => expand(pixels, &mut |rgba| {
            for pixel in luma.as_raw().as_chunks::<2>().0 {
                rgba.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
            }
        }),
        other => other.into_rgba8(),
    }
}

/// Apply an EXIF orientation as image-rs's `apply_orientation` does: flips and the half
/// turn in place, the quarter turns and transpositions through a tiled copy.
pub(crate) fn orient(image: RgbaImage, orientation: Orientation) -> RgbaImage {
    let (width, height) = (image.width() as usize, image.height() as usize);
    let mut samples = image.into_raw();
    // ImageBuffer permits trailing storage. Transform only the declared picture.
    samples.truncate(width * height * 4);
    let pixels = samples.as_chunks_mut::<4>().0;
    match orientation {
        Orientation::NoTransforms => {}
        Orientation::Rotate180 => pixels.reverse(),
        Orientation::FlipHorizontal => {
            for row in pixels.chunks_exact_mut(width) {
                row.reverse();
            }
        }
        Orientation::FlipVertical => {
            for y in 0..height / 2 {
                let (top, bottom) = pixels.split_at_mut((height - 1 - y) * width);
                top[y * width..(y + 1) * width].swap_with_slice(&mut bottom[..width]);
            }
        }
        Orientation::Rotate90 => return transpose::<false, true>(pixels, width, height),
        Orientation::Rotate270 => return transpose::<true, false>(pixels, width, height),
        Orientation::Rotate90FlipH => return transpose::<false, false>(pixels, width, height),
        Orientation::Rotate270FlipH => return transpose::<true, true>(pixels, width, height),
    }
    rebuild(width, height, samples)
}

/// A source column becomes one output row. Choose its direction once per image,
/// then write contiguous pieces of the row while the source tile is in cache.
fn transpose<const FLIP_ROWS: bool, const FLIP_COLUMNS: bool>(
    source: &[[u8; 4]],
    width: usize,
    height: usize,
) -> RgbaImage {
    let mut rotated = vec![0u8; source.len() * 4];
    let target = rotated.as_chunks_mut::<4>().0;
    for top in (0..height).step_by(TILE) {
        let bottom = (top + TILE).min(height);
        let rows = source[top * width..bottom * width].chunks_exact(width);
        for left in (0..width).step_by(TILE) {
            for x in left..(left + TILE).min(width) {
                let y = if FLIP_ROWS { width - 1 - x } else { x };
                let output = &mut target[y * height..][..height];
                let start = if FLIP_COLUMNS { height - bottom } else { top };
                let pixels = &mut output[start..][..bottom - top];
                for (i, row) in rows.clone().enumerate() {
                    let column = if FLIP_COLUMNS {
                        pixels.len() - 1 - i
                    } else {
                        i
                    };
                    pixels[column] = row[x];
                }
            }
        }
    }
    rebuild(height, width, rotated)
}

/// image-rs's `thumbnail`: the largest size within `width` x `height` with the image's
/// aspect ratio, rounded as image-rs rounds it, then [`thumbnail_exact`].
pub(crate) fn thumbnail(image: &DynamicImage, width: u32, height: u32) -> DynamicImage {
    let ratio = (f64::from(width) / f64::from(image.width()))
        .min(f64::from(height) / f64::from(image.height()));
    let fitted = |extent: u32| ((f64::from(extent) * ratio).round() as u32).max(1);
    thumbnail_exact(image, fitted(image.width()), fitted(image.height()))
}

/// image-rs's `thumbnail_exact` for 8-bit images reduced in both directions (or kept): the
/// same box of whole source pixels and the same rounding for each output pixel, from
/// column sums over slices instead of a bounds-checked read of every pixel per box.
/// Other images, and an enlargement, use image-rs's own.
pub(crate) fn thumbnail_exact(image: &DynamicImage, width: u32, height: u32) -> DynamicImage {
    let (source_width, source_height) = (image.width(), image.height());
    if width == 0 || height == 0 || width > source_width || height > source_height {
        return image.thumbnail_exact(width, height);
    }
    let (samples, channels) = match image {
        DynamicImage::ImageLuma8(pixels) => (pixels.as_raw(), 1),
        DynamicImage::ImageLumaA8(pixels) => (pixels.as_raw(), 2),
        DynamicImage::ImageRgb8(pixels) => (pixels.as_raw(), 3),
        DynamicImage::ImageRgba8(pixels) => (pixels.as_raw(), 4),
        _ => return image.thumbnail_exact(width, height),
    };
    // image-rs computes each box's bounds in f32; so does this, to choose the same pixels.
    let bounds = |count: u32, extent: u32| -> Vec<(usize, usize)> {
        let ratio = extent as f32 / count as f32;
        (0..count)
            .map(|index| {
                let start = index as f32 * ratio;
                let first = (start.ceil() as u32).min(extent - 1);
                let end = ((start + ratio).ceil() as u32).clamp(first, extent);
                (first as usize, end as usize)
            })
            .collect()
    };
    let columns = bounds(width, source_width);
    let rows = bounds(height, source_height);
    let stride = source_width as usize * channels;
    let mut column_sums = vec![0u32; stride];
    let mut out = Vec::with_capacity(width as usize * height as usize * channels);
    for &(top, bottom) in &rows {
        column_sums.fill(0);
        for row in samples[top * stride..bottom * stride].chunks_exact(stride) {
            for (sum, &sample) in column_sums.iter_mut().zip(row) {
                *sum += u32::from(sample);
            }
        }
        for &(left, right) in &columns {
            let count = ((right - left) * (bottom - top)) as u64;
            let mut totals = [0u64; 4];
            for pixel in column_sums[left * channels..right * channels].chunks_exact(channels) {
                for (total, &sum) in totals.iter_mut().zip(pixel) {
                    *total += u64::from(sum);
                }
            }
            for &total in &totals[..channels] {
                out.push(((total + count / 2) / count).min(255) as u8);
            }
        }
    }
    match channels {
        1 => DynamicImage::ImageLuma8(ImageBuffer::from_raw(width, height, out).expect("sized")),
        2 => DynamicImage::ImageLumaA8(ImageBuffer::from_raw(width, height, out).expect("sized")),
        3 => DynamicImage::ImageRgb8(ImageBuffer::from_raw(width, height, out).expect("sized")),
        _ => DynamicImage::ImageRgba8(ImageBuffer::from_raw(width, height, out).expect("sized")),
    }
}

fn rebuild(width: usize, height: usize, samples: Vec<u8>) -> RgbaImage {
    ImageBuffer::from_raw(width as u32, height as u32, samples).expect("four samples per pixel")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba([x as u8, y as u8, (x * 7 + y * 3) as u8, (x ^ y) as u8])
        })
    }

    #[test]
    fn every_orientation_matches_image_rs() {
        // Sizes on both sides of a tile edge, and a single row and column.
        for (width, height) in [(1, 1), (5, 1), (1, 6), (67, 130), (130, 67), (64, 64)] {
            let image = numbered(width, height);
            for orientation in [
                Orientation::NoTransforms,
                Orientation::Rotate90,
                Orientation::Rotate180,
                Orientation::Rotate270,
                Orientation::FlipHorizontal,
                Orientation::FlipVertical,
                Orientation::Rotate90FlipH,
                Orientation::Rotate270FlipH,
            ] {
                let mut expected = DynamicImage::ImageRgba8(image.clone());
                expected.apply_orientation(orientation);
                assert!(
                    orient(image.clone(), orientation) == expected.into_rgba8(),
                    "{width}x{height} {orientation:?}"
                );
            }
        }
    }

    #[test]
    fn rotations_use_only_the_declared_picture() {
        // ImageBuffer permits backing storage longer than the picture. The
        // spare samples must neither enter the rotated image nor leave the codec.
        let image = numbered(65, 17);
        let mut storage = image.as_raw().clone();
        storage.extend_from_slice(&[255; 8]);
        let padded = RgbaImage::from_raw(65, 17, storage).unwrap();
        for orientation in [
            Orientation::Rotate180,
            Orientation::Rotate90,
            Orientation::Rotate270,
            Orientation::Rotate90FlipH,
            Orientation::Rotate270FlipH,
        ] {
            let mut reference = DynamicImage::ImageRgba8(image.clone());
            reference.apply_orientation(orientation);
            let rotated = orient(padded.clone(), orientation);
            assert!(rotated == reference.into_rgba8(), "{orientation:?}");
        }
    }

    #[test]
    fn thumbnails_match_image_rs() {
        for (width, height) in [(1, 1), (7, 5), (97, 61), (640, 427), (300, 1000)] {
            let rgba = numbered(width, height);
            let images = [
                DynamicImage::ImageRgba8(rgba.clone()),
                DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(rgba.clone()).into_rgb8()),
                DynamicImage::ImageLuma8(DynamicImage::ImageRgba8(rgba.clone()).into_luma8()),
                DynamicImage::ImageLumaA8(DynamicImage::ImageRgba8(rgba).into_luma_alpha8()),
            ];
            for image in images {
                for (bound_width, bound_height) in
                    [(1, 1), (3, 200), (96, 96), (256, 256), (width, height)]
                {
                    let (bound_width, bound_height) =
                        (bound_width.min(width), bound_height.min(height));
                    assert!(
                        thumbnail(&image, bound_width, bound_height)
                            == image.thumbnail(bound_width, bound_height),
                        "{width}x{height} {:?} into {bound_width}x{bound_height}",
                        image.color()
                    );
                }
            }
        }
    }

    #[test]
    fn expansion_matches_image_rs() {
        let rgba = numbered(7, 5);
        let images = [
            DynamicImage::ImageRgba8(rgba.clone()),
            DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(rgba.clone()).into_rgb8()),
            DynamicImage::ImageLuma8(DynamicImage::ImageRgba8(rgba.clone()).into_luma8()),
            DynamicImage::ImageLumaA8(DynamicImage::ImageRgba8(rgba.clone()).into_luma_alpha8()),
            DynamicImage::ImageRgb16(DynamicImage::ImageRgba8(rgba).into_rgb16()),
        ];
        for image in images {
            assert!(into_rgba8(image.clone()) == image.into_rgba8());
        }
    }
}
