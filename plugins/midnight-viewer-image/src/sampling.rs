//! Bounded viewport sampling from retained pixels. Never allocates a full scaled image.
use crate::pool::Pool;
use image::RgbaImage;
use midnight_image_viewer_sdk::api::{self, Frame, Viewport};
use std::{io, sync::Arc, sync::mpsc};

/// Below this many covered source pixels a reduced view is drawn on one thread: handing
/// out bands costs more than it saves.
const PARALLEL_SOURCE_PIXELS: f64 = 128.0 * 1024.0;

pub(super) fn render(
    image: &Arc<RgbaImage>,
    viewport: Viewport,
    pool: Option<&Pool>,
) -> io::Result<Frame> {
    viewport.validate()?;
    let mut rgba = vec![0; api::rgba_length(viewport.width, viewport.height)?];
    if viewport.scale == 1.0 && viewport.origin_x.fract() == 0.0 && viewport.origin_y.fract() == 0.0
    {
        copy_original(image, viewport, &mut rgba);
    } else if viewport.scale >= 1.0 {
        for y in 0..viewport.height {
            for x in 0..viewport.width {
                // Original pixels stay exact at 1:1; magnification exposes the source pixel grid.
                let pixel = nearest(
                    image,
                    viewport.origin_x + (f64::from(x) + 0.5) / viewport.scale,
                    viewport.origin_y + (f64::from(y) + 0.5) / viewport.scale,
                );
                let offset = (y as usize * viewport.width as usize + x as usize) * 4;
                rgba[offset..offset + 4].copy_from_slice(&pixel);
            }
        }
    } else {
        reduce(image, viewport, &mut rgba, pool);
    }
    Ok(Frame {
        width: viewport.width,
        height: viewport.height,
        rgba,
    })
}

/// At original scale the viewer requests integer-aligned tiles. Copy their overlap
/// with the source by scanline. The rest of the viewport already contains transparent pixels.
fn copy_original(image: &RgbaImage, viewport: Viewport, rgba: &mut [u8]) {
    let x = viewport.origin_x as i64;
    let y = viewport.origin_y as i64;
    let left = x.max(0);
    let right = (x + i64::from(viewport.width)).min(i64::from(image.width()));
    if left >= right {
        return;
    }
    let count = (right - left) as usize * 4;
    for row in y.max(0)..(y + i64::from(viewport.height)).min(i64::from(image.height())) {
        let source = (row as usize * image.width() as usize + left as usize) * 4;
        let output = ((row - y) as usize * viewport.width as usize + (left - x) as usize) * 4;
        rgba[output..output + count].copy_from_slice(&image.as_raw()[source..source + count]);
    }
}

/// Source coverage along one axis. Only the two edge pixels can have
/// fractional weights, even when one output pixel spans thousands of samples.
#[derive(Clone, Copy, Default)]
struct Span {
    first: usize,
    end: usize,
    first_weight: f64,
    last_weight: f64,
}

struct Spans {
    weights: Vec<Span>,
}

impl Spans {
    fn new(count: u32, origin: f64, scale: f64, extent: u32) -> Self {
        let span = 1.0 / scale;
        let limit = f64::from(extent);
        let weights = (0..count)
            .map(|index| {
                let start = origin + f64::from(index) / scale;
                let end = (start + span).min(limit);
                let start = start.max(0.0);
                if end <= start {
                    return Span::default();
                }
                let first = start.floor() as usize;
                let after = end.ceil() as usize;
                Span {
                    first,
                    end: after,
                    first_weight: end.min(first as f64 + 1.0) - start,
                    // With just one sample the first weight already covers both edges.
                    last_weight: end - (after - 1) as f64,
                }
            })
            .collect();
        Self { weights }
    }
}

/// Area-average each output pixel over the source pixels it covers, weighting
/// colors by alpha so transparent neighbours add no color halo. With a pool, bands of
/// output rows are drawn on its threads at the same time; every output row is computed
/// with the same operations either way, so the frame does not depend on the split.
fn reduce(image: &Arc<RgbaImage>, viewport: Viewport, rgba: &mut [u8], pool: Option<&Pool>) {
    let columns = Arc::new(Spans::new(
        viewport.width,
        viewport.origin_x,
        viewport.scale,
        image.width(),
    ));
    let rows = Arc::new(Spans::new(
        viewport.height,
        viewport.origin_y,
        viewport.scale,
        image.height(),
    ));
    let height = viewport.height as usize;
    let row_bytes = viewport.width as usize * 4;
    // The source area the view covers, clipped to the image.
    let covered = (f64::from(viewport.width) / viewport.scale).min(f64::from(image.width()))
        * (f64::from(viewport.height) / viewport.scale).min(f64::from(image.height()));
    let bands = match pool {
        Some(pool) if covered >= PARALLEL_SOURCE_PIXELS => (pool.workers() + 1).min(height),
        _ => 1,
    };
    let band = |index: usize| height * index / bands..height * (index + 1) / bands;
    let (done, results) = mpsc::channel();
    // Bands this thread draws: its own, and any a worker could not take or finish.
    let mut local = vec![0];
    for index in 1..bands {
        let (image, columns, rows, done) =
            (image.clone(), columns.clone(), rows.clone(), done.clone());
        let range = band(index);
        let job: Box<dyn FnOnce() + Send> = Box::new(move || {
            let mut pixels = vec![0; range.len() * row_bytes];
            reduce_rows(
                &image,
                &columns,
                &rows,
                viewport.scale,
                range.clone(),
                &mut pixels,
            );
            let _ = done.send((index, pixels));
        });
        if pool.is_none_or(|pool| pool.run(index - 1, job).is_err()) {
            local.push(index);
        }
    }
    drop(done);
    let draw = |index: usize, rgba: &mut [u8]| {
        let range = band(index);
        let output = &mut rgba[range.start * row_bytes..range.end * row_bytes];
        reduce_rows(image, &columns, &rows, viewport.scale, range, output);
    };
    let mut pending = vec![true; bands];
    for &index in &local {
        draw(index, rgba);
        pending[index] = false;
    }
    // The channel ends when every job has run or been dropped; a worker that panicked
    // leaves its band pending.
    for (index, pixels) in results {
        let range = band(index);
        rgba[range.start * row_bytes..range.end * row_bytes].copy_from_slice(&pixels);
        pending[index] = false;
    }
    for index in (0..bands).filter(|&index| pending[index]) {
        draw(index, rgba);
    }
}

/// Output rows `range` of a reduced view into `rgba`, which holds just those rows.
/// Separable: each source row is reduced horizontally once, and a row shared by two
/// output rows is kept for the second (at a scale of 0.27 a quarter of the rows were
/// reduced twice).
fn reduce_rows(
    image: &RgbaImage,
    columns: &Spans,
    rows: &Spans,
    scale: f64,
    range: std::ops::Range<usize>,
    rgba: &mut [u8],
) {
    let span = 1.0 / scale;
    let stride = image.width() as usize * 4;
    let source = image.as_raw();
    let width = columns.weights.len();
    let mut sums = vec![[0.0f64; 4]; width];
    // Output rows visit source rows in order. The only possible repeated
    // horizontal reduction is the last one, already in the line buffer.
    let mut line = vec![[0.0f64; 4]; width];
    let mut last = None;
    for (y, output) in range.zip(rgba.chunks_exact_mut(width * 4)) {
        sums.fill([0.0; 4]);
        let weights = rows.weights[y];
        for index in weights.first..weights.end {
            let height = if index == weights.first {
                weights.first_weight
            } else if index + 1 == weights.end {
                weights.last_weight
            } else {
                1.0
            };
            if last != Some(index) {
                horizontal(&source[index * stride..][..stride], columns, &mut line);
                last = Some(index);
            }
            for (total, value) in sums.iter_mut().zip(&line) {
                for channel in 0..4 {
                    total[channel] += value[channel] * height;
                }
            }
        }
        for (pixel, sum) in output.as_chunks_mut::<4>().0.iter_mut().zip(&sums) {
            *pixel = if sum[3] == 0.0 {
                [0; 4]
            } else {
                [
                    (sum[0] / sum[3]).round() as u8,
                    (sum[1] / sum[3]).round() as u8,
                    (sum[2] / sum[3]).round() as u8,
                    (sum[3] / (span * span)).round() as u8,
                ]
            };
        }
    }
}

/// One source row reduced to the output columns: alpha-weighted color sums and the
/// alpha weight of each, with the same operations in the same order as before rows
/// were kept, so frames are unchanged.
fn horizontal(row: &[u8], columns: &Spans, line: &mut [[f64; 4]]) {
    let source = row.as_chunks::<4>().0;
    for (weights, sum) in columns.weights.iter().zip(line) {
        let mut values = [0.0f64; 4];
        let mut add = |pixel: &[u8; 4], width: f64| {
            let alpha_weight = width * f64::from(pixel[3]);
            values[0] += f64::from(pixel[0]) * alpha_weight;
            values[1] += f64::from(pixel[1]) * alpha_weight;
            values[2] += f64::from(pixel[2]) * alpha_weight;
            values[3] += alpha_weight;
        };
        if let Some((first, rest)) = source[weights.first..weights.end].split_first() {
            add(first, weights.first_weight);
            if let Some((last, middle)) = rest.split_last() {
                for pixel in middle {
                    add(pixel, 1.0);
                }
                add(last, weights.last_weight);
            }
        }
        *sum = values;
    }
}

fn nearest(image: &RgbaImage, x: f64, y: f64) -> [u8; 4] {
    if x < 0.0 || y < 0.0 || x >= f64::from(image.width()) || y >= f64::from(image.height()) {
        return [0; 4];
    }
    image.get_pixel(x.floor() as u32, y.floor() as u32).0
}

#[cfg(test)]
fn area(image: &RgbaImage, x: f64, y: f64, span: f64) -> [u8; 4] {
    let right = (x + span).min(f64::from(image.width()));
    let bottom = (y + span).min(f64::from(image.height()));
    let left = x.max(0.0);
    let top = y.max(0.0);
    if right <= left || bottom <= top {
        return [0; 4];
    }
    let mut sums = [0.0; 4];
    for iy in top.floor() as u32..bottom.ceil() as u32 {
        let height = (bottom.min(f64::from(iy) + 1.0) - top.max(f64::from(iy))).max(0.0);
        for ix in left.floor() as u32..right.ceil() as u32 {
            let width = (right.min(f64::from(ix) + 1.0) - left.max(f64::from(ix))).max(0.0);
            let pixel = image.get_pixel(ix, iy).0;
            let alpha_weight = width * height * f64::from(pixel[3]);
            for channel in 0..3 {
                sums[channel] += f64::from(pixel[channel]) * alpha_weight;
            }
            sums[3] += alpha_weight;
        }
    }
    if sums[3] == 0.0 {
        return [0; 4];
    }
    [
        (sums[0] / sums[3]).round() as u8,
        (sums[1] / sums[3]).round() as u8,
        (sums[2] / sums[3]).round() as u8,
        (sums[3] / (span * span)).round() as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_scale_copies_exact_pixels_and_clips_all_four_edges() {
        let image = RgbaImage::from_fn(7, 5, |x, y| {
            image::Rgba([x as u8, y as u8, 77, (x * y * 11) as u8])
        });
        for (origin_x, origin_y) in [
            (1.0, 1.0),
            (0.0, 0.0),
            (-2.0, -1.0),
            (4.0, 3.0),
            (-20.0, 0.0),
            (0.0, 20.0),
            (-0.75, 0.5),
            (3.25, 3.5),
        ] {
            let viewport = Viewport {
                width: 5,
                height: 3,
                scale: 1.0,
                origin_x,
                origin_y,
            };
            let frame = render(&Arc::new(image.clone()), viewport, None).unwrap();
            for (i, pixel) in frame.rgba.as_chunks::<4>().0.iter().enumerate() {
                let sx = viewport.origin_x + f64::from(i as u32 % viewport.width) + 0.5;
                let sy = viewport.origin_y + f64::from(i as u32 / viewport.width) + 0.5;
                assert_eq!(*pixel, nearest(&image, sx, sy));
            }
        }
    }

    /// The separable filter reproduces the direct per-pixel area average, including
    /// partial coverage at fractional origins, panned edges and transparency.
    #[test]
    fn separable_reduction_matches_the_direct_area_average() {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut compared = 0;
        let pool = Pool::new();
        for (width, height) in [(1, 1), (7, 3), (64, 41), (257, 130)] {
            let image = RgbaImage::from_fn(width, height, |_, _| {
                let value = next().to_le_bytes();
                // Every eighth pixel is fully transparent; the rest vary in alpha.
                let alpha = if value[4] % 8 == 0 { 0 } else { value[3] };
                image::Rgba([value[0], value[1], value[2], alpha])
            });
            let shared = Arc::new(image.clone());
            for (scale, origin_x, origin_y) in [
                (0.5, 0.0, 0.0),
                (0.26, 0.0, 0.0),
                (0.3333, 0.25, 0.75),
                (0.9, -3.5, 2.25),
                (0.07, -100.0, -50.0),
                (0.61, 40.0, 1000.0),
            ] {
                let viewport = Viewport {
                    width: 37,
                    height: 23,
                    scale,
                    origin_x,
                    origin_y,
                };
                let frame = render(&shared, viewport, None).unwrap();
                // Bands drawn on the pool's threads give the same frame.
                assert_eq!(frame, render(&shared, viewport, Some(&pool)).unwrap());
                for y in 0..viewport.height {
                    for x in 0..viewport.width {
                        let expected = area(
                            &image,
                            origin_x + f64::from(x) / scale,
                            origin_y + f64::from(y) / scale,
                            1.0 / scale,
                        );
                        let offset = (y * viewport.width + x) as usize * 4;
                        assert_eq!(
                            frame.rgba[offset..offset + 4],
                            expected,
                            "{width}x{height} at {scale} from ({origin_x}, {origin_y}), pixel ({x}, {y})"
                        );
                        compared += 1;
                    }
                }
            }
        }
        assert_eq!(compared, 4 * 6 * 37 * 23);
    }

    #[test]
    fn large_reductions_store_only_edge_weights_and_include_every_interior_pixel() {
        // Each output column covers 64 source pixels. The two edges can have
        // fractional coverage, but recording the interior ones wastes space.
        let image = Arc::new(RgbaImage::from_fn(256, 64, |x, _| {
            if x % 2 == 0 {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 0, 255, 255])
            }
        }));
        let viewport = Viewport {
            width: 4,
            height: 1,
            scale: 1.0 / 64.0,
            origin_x: 0.0,
            origin_y: 0.0,
        };
        let frame = render(&image, viewport, None).unwrap();
        assert_eq!(frame.rgba, [128, 0, 128, 255].repeat(4));

        let spans = Spans::new(1, 0.0, api::MIN_SCALE, api::MAX_DECODED_EDGE);
        let bytes = std::mem::size_of_val(spans.weights.as_slice());
        assert!(bytes <= 32, "one output column retained {bytes} bytes");
    }

    /// Tiles large enough to be split into bands on the pool's threads are the frames
    /// one thread draws, at fitted and fractional origins, with transparency.
    #[test]
    fn bands_on_threads_draw_the_same_frame() {
        let image = Arc::new(RgbaImage::from_fn(1500, 1100, |x, y| {
            let value = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)).to_le_bytes();
            image::Rgba([value[0], value[1], value[2], value[3] | 7])
        }));
        let pool = Pool::new();
        for (scale, origin_x, origin_y, height) in [
            (0.3, 0.0, 0.0, 256),
            (0.27, 853.25, 400.5, 256),
            (0.5, -10.0, 1000.0, 256),
            (0.31, 0.0, 0.0, 341),
            (0.2, 0.0, 0.0, 3),
        ] {
            let viewport = Viewport {
                width: 256,
                height,
                scale,
                origin_x,
                origin_y,
            };
            assert_eq!(
                render(&image, viewport, Some(&pool)).unwrap(),
                render(&image, viewport, None).unwrap(),
                "{scale} from ({origin_x}, {origin_y})"
            );
        }
    }

    /// Time a fitted frame of opaque 12 and 24 megapixel images:
    /// `cargo test --release --lib measure_reduction -- --ignored --nocapture`.
    #[test]
    #[ignore = "measurement; run in a release build with --ignored --nocapture"]
    fn measure_reduction() {
        for (width, height, scale) in [(4000, 3000, 0.36), (6000, 4000, 0.27)] {
            let image = RgbaImage::from_fn(width, height, |x, y| {
                let value = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)).to_le_bytes();
                image::Rgba([value[0], value[1], value[2], 255])
            });
            let viewport = Viewport {
                width: (f64::from(width) * scale).round() as u32,
                height: (f64::from(height) * scale).round() as u32,
                scale,
                origin_x: 0.0,
                origin_y: 0.0,
            };
            let image = Arc::new(image);
            let started = std::time::Instant::now();
            let pool = Pool::new();
            let spawned = started.elapsed().as_secs_f64() * 1000.0;
            let started = std::time::Instant::now();
            std::hint::black_box(render(&image, viewport, Some(&pool)).unwrap());
            println!(
                "pool start {spawned:.1} ms, first pooled frame {:.1} ms",
                started.elapsed().as_secs_f64() * 1000.0
            );
            for (name, pool) in [("one thread", None), ("pool", Some(&pool))] {
                let best = (0..9)
                    .map(|_| {
                        let started = std::time::Instant::now();
                        std::hint::black_box(render(&image, viewport, pool).unwrap());
                        started.elapsed().as_secs_f64() * 1000.0
                    })
                    .fold(f64::MAX, f64::min);
                println!("{width}x{height} at {scale}, {name}: {best:.1} ms");
            }
        }
    }
}
