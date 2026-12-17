//! Images resampled on the CPU to the device pixels they are drawn in.
//!
//! Neither renderer filters a reduction: FemtoVG on WGPU samples bilinearly without
//! mipmaps and the software renderer takes the nearest pixel, so an image drawn smaller
//! than it is made loses detail unevenly. [`resized`] scales premultiplied pixels with a
//! Catmull-Rom filter widened by the reduction, which the application icon
//! ([`crate::about_logo`]) and Thumbnails previews ([`crate::preview_fit`]) then draw
//! one to one.
use slint::{Rgba8Pixel, SharedPixelBuffer};

/// `source` (premultiplied) scaled to exactly `width` × `height`, each axis on its own.
/// `None` for an empty source or size.
pub(crate) fn resized(
    source: &SharedPixelBuffer<Rgba8Pixel>,
    width: u32,
    height: u32,
) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let (source_width, source_height) = (source.width(), source.height());
    if source_width == 0 || source_height == 0 || width == 0 || height == 0 {
        return None;
    }
    // The picture fills the result, so its edge pixels are weighed only by the source
    // pixels inside it, not faded by the transparency beyond.
    let columns = inside(taps(
        source_width,
        width,
        width as f32 / source_width as f32,
        0.0,
    ));
    let lines = inside(taps(
        source_height,
        height,
        height as f32 / source_height as f32,
        0.0,
    ));
    let rows = scaled_rows(source, &columns);
    let mut result = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
    let mut line = vec![[0.0_f32; 4]; width as usize];
    for (taps, out) in lines
        .iter()
        .zip(result.make_mut_slice().chunks_exact_mut(width as usize))
    {
        blend_line(&rows, width as usize, taps, &mut line, out);
    }
    Some(result)
}

/// `taps` with each output pixel's weights scaled to sum to one.
fn inside(taps: Vec<Vec<(usize, f32)>>) -> Vec<Vec<(usize, f32)>> {
    taps.into_iter()
        .map(|weights| {
            let total: f32 = weights.iter().map(|(_, weight)| weight).sum();
            weights
                .into_iter()
                .map(|(at, weight)| (at, weight / total))
                .collect()
        })
        .collect()
}

/// Every source row scaled to the output's columns, in premultiplied floating point.
pub(crate) fn scaled_rows(
    source: &SharedPixelBuffer<Rgba8Pixel>,
    columns: &[Vec<(usize, f32)>],
) -> Vec<[f32; 4]> {
    let width = columns.len();
    let mut rows = vec![[0.0_f32; 4]; source.height() as usize * width];
    for (row, scaled) in source
        .as_slice()
        .chunks_exact(source.width() as usize)
        .zip(rows.chunks_exact_mut(width))
    {
        for (out, taps) in scaled.iter_mut().zip(columns) {
            for &(at, weight) in taps {
                let pixel = row[at];
                for (channel, value) in out.iter_mut().zip([pixel.r, pixel.g, pixel.b, pixel.a]) {
                    *channel += weight * f32::from(value);
                }
            }
        }
    }
    rows
}

/// One output line: the scaled `rows` (each `width` wide) blended by `taps`, written to
/// `out` premultiplied and in range. `line` is scratch space of `width` pixels.
pub(crate) fn blend_line(
    rows: &[[f32; 4]],
    width: usize,
    taps: &[(usize, f32)],
    line: &mut [[f32; 4]],
    out: &mut [Rgba8Pixel],
) {
    line.fill([0.0; 4]);
    for &(at, weight) in taps {
        for (sum, scaled) in line.iter_mut().zip(&rows[at * width..(at + 1) * width]) {
            for (channel, value) in sum.iter_mut().zip(scaled) {
                *channel += weight * value;
            }
        }
    }
    for (pixel, [r, g, b, a]) in out.iter_mut().zip(line.iter()) {
        // The filter overshoots a little at hard edges; keep the colour premultiplied
        // and in range.
        let alpha = a.round().clamp(0.0, 255.0);
        let channel = |value: f32| value.round().clamp(0.0, alpha) as u8;
        *pixel = Rgba8Pixel::new(channel(*r), channel(*g), channel(*b), alpha as u8);
    }
}

/// For each of `count` output pixels, the source pixels and their weights: the
/// source of `length` pixels is scaled by `scale` and moved by `offset` output pixels.
/// Outside the source the image is transparent.
pub(crate) fn taps(length: u32, count: u32, scale: f32, offset: f32) -> Vec<Vec<(usize, f32)>> {
    // Shrinking widens the filter to cover every source pixel under an output pixel.
    let stretch = scale.min(1.0);
    let reach = 2.0 / stretch;
    (0..count)
        .map(|index| {
            // The output pixel's centre in source pixels, whose centres are whole.
            let centre = (index as f32 + 0.5 - offset) / scale - 0.5;
            let first = (centre - reach).ceil() as i64;
            let last = (centre + reach).floor() as i64;
            let weights: Vec<(i64, f32)> = (first..=last)
                .map(|at| (at, catmull_rom((at as f32 - centre) * stretch)))
                .collect();
            let total: f32 = weights.iter().map(|(_, weight)| weight).sum();
            weights
                .into_iter()
                .filter(|&(at, weight)| at >= 0 && at < i64::from(length) && weight != 0.0)
                .map(|(at, weight)| (at as usize, weight / total))
                .collect()
        })
        .collect()
}

/// The Catmull-Rom cubic: sharp, with little ringing.
fn catmull_rom(x: f32) -> f32 {
    let x = x.abs();
    if x < 1.0 {
        (1.5 * x - 2.5) * x * x + 1.0
    } else if x < 2.0 {
        ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(width: u32, height: u32, pixel: Rgba8Pixel) -> SharedPixelBuffer<Rgba8Pixel> {
        let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
        buffer.make_mut_slice().fill(pixel);
        buffer
    }

    #[test]
    fn a_resized_image_has_exactly_the_size_asked_for() {
        let source = filled(256, 171, Rgba8Pixel::new(10, 20, 30, 255));
        let result = resized(&source, 230, 154).unwrap();
        assert_eq!((result.width(), result.height()), (230, 154));
        // A flat colour stays that colour everywhere, edges included: nothing fades
        // into the transparency beyond the picture.
        assert!(
            result
                .as_slice()
                .iter()
                .all(|p| *p == Rgba8Pixel::new(10, 20, 30, 255))
        );
    }

    #[test]
    fn the_same_size_is_copied_unchanged() {
        let mut source = SharedPixelBuffer::<Rgba8Pixel>::new(7, 5);
        for (index, pixel) in source.make_mut_slice().iter_mut().enumerate() {
            let value = (index * 7 % 256) as u8;
            *pixel = Rgba8Pixel::new(value, value / 2, value / 3, 255);
        }
        let result = resized(&source, 7, 5).unwrap();
        assert_eq!(result.as_slice(), source.as_slice());
    }

    #[test]
    fn nothing_is_made_from_or_into_an_empty_image() {
        let source = filled(4, 4, Rgba8Pixel::new(0, 0, 0, 255));
        assert!(resized(&source, 0, 4).is_none());
        assert!(resized(&SharedPixelBuffer::new(0, 0), 4, 4).is_none());
    }
}
