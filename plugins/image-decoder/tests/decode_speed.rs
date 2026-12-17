//! Decoding speed of the image workers' paths, on photo-like images generated here: a full
//! decode as the image viewer retains it and a 256-pixel thumbnail as the thumbnailer
//! requests it. The JPEG encodings come from `support/jpeg.rs`, so no encoder dependency
//! is needed and every run measures the same files.
//!
//! The measurement is ignored by default; run it from the plugin directory with
//! `cargo test --release --test decode_speed -- --ignored --nocapture`.
//! `MIDNIGHT_DECODE_SPEED_RUNS` sets the runs per case (default 5),
//! `MIDNIGHT_DECODE_SPEED_FILTER` keeps cases whose name contains it, and
//! `MIDNIGHT_DECODE_SPEED_DIR` also writes the encoded files there.
use std::io::Cursor;
use std::time::{Duration, Instant};

#[path = "support/jpeg.rs"]
mod jpeg;

use jpeg::{Options, Sampling};

fn hash(x: u32, y: u32, seed: u32) -> f32 {
    let mut h =
        x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    f32::from((h & 0xFFFF) as u16) / 65535.0
}

/// Smooth value noise in 0..1 with cells of `cell` pixels.
fn noise(x: u32, y: u32, cell: u32, seed: u32) -> f32 {
    let (cx, cy) = (x / cell, y / cell);
    let fade = |t: f32| t * t * (3.0 - 2.0 * t);
    let tx = fade((x % cell) as f32 / cell as f32);
    let ty = fade((y % cell) as f32 / cell as f32);
    let top = hash(cx, cy, seed) * (1.0 - tx) + hash(cx + 1, cy, seed) * tx;
    let bottom = hash(cx, cy + 1, seed) * (1.0 - tx) + hash(cx + 1, cy + 1, seed) * tx;
    top * (1.0 - ty) + bottom * ty
}

/// A deterministic photo-like RGB picture: broad light and color gradients, structure
/// at two scales and sensor-like grain, which at quality 90 encodes to about the bit
/// rate of a camera photo.
fn scene(width: u32, height: u32) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for y in 0..height {
        for x in 0..width {
            let light = 0.5 + 0.5 * ((x as f32 * 0.0011).sin() * (y as f32 * 0.0013).cos());
            for channel in 0..3u32 {
                let tint = (x as f32 * 0.0007 + channel as f32 * 2.1).sin() * 25.0;
                let value = 40.0
                    + 140.0 * light
                    + tint
                    + 70.0 * (noise(x, y, 53, channel) - 0.5)
                    + 40.0 * (noise(x, y, 7, channel + 3) - 0.5)
                    + 36.0 * (hash(x, y, channel + 7) - 0.5);
                rgb.push(value.clamp(0.0, 255.0) as u8);
            }
        }
    }
    rgb
}

fn jpeg_options(sampling: Sampling, progressive: bool) -> Options {
    Options {
        quality: 90,
        sampling,
        progressive,
        icc: None,
        orientation: None,
    }
}

fn decode(bytes: &[u8], thumbnail: Option<(u32, u32)>) -> image::RgbaImage {
    midnight_image_decoder::decode(&mut Cursor::new(bytes), thumbnail).expect("decodes")
}

/// Baseline and progressive encodings of the same coefficients decode to the same
/// pixels, which checks the progressive encoder, and both stay close to the picture.
#[test]
fn generated_jpegs_decode_to_the_picture_they_encode() {
    let (width, height) = (203, 157);
    let rgb = scene(width, height);
    for sampling in [Sampling::S444, Sampling::S420] {
        let baseline = decode(
            &jpeg::encode(&rgb, width, height, &jpeg_options(sampling, false)),
            None,
        );
        let progressive = decode(
            &jpeg::encode(&rgb, width, height, &jpeg_options(sampling, true)),
            None,
        );
        assert_eq!(baseline.dimensions(), (width, height));
        assert!(
            baseline == progressive,
            "{sampling:?}: progressive differs from baseline"
        );
        let error: u64 = baseline
            .pixels()
            .zip(rgb.as_chunks::<3>().0)
            .map(|(decoded, original)| {
                (0..3)
                    .map(|c| u64::from(decoded[c].abs_diff(original[c])))
                    .sum::<u64>()
            })
            .sum();
        let mean = error as f64 / f64::from(width * height * 3);
        // Quality 90 loses some of the fine grain; a wrong coefficient order or table
        // would be off by tens of levels.
        assert!(mean < 8.0, "{sampling:?}: mean error {mean:.2}");
        assert!(baseline.pixels().all(|pixel| pixel[3] == 255));
    }
}

struct Case {
    name: String,
    bytes: Vec<u8>,
}

fn cases() -> Vec<Case> {
    let mut cases = Vec::new();
    let sizes = [
        ("4K", 3840, 2160),
        ("12MP", 4000, 3000),
        ("24MP", 6000, 4000),
    ];
    for (label, width, height) in sizes {
        let rgb = scene(width, height);
        for (sampling, sampling_name) in [(Sampling::S420, "420"), (Sampling::S444, "444")] {
            for (progressive, mode) in [(false, "baseline"), (true, "progressive")] {
                let bytes = jpeg::encode(&rgb, width, height, &jpeg_options(sampling, progressive));
                cases.push(Case {
                    name: format!("jpeg-{label}-{mode}-{sampling_name}"),
                    bytes,
                });
            }
        }
        if label == "12MP" {
            // A camera photo's typical extras: an embedded sRGB or Display P3 profile, and
            // a portrait orientation.
            for (profile, name) in [
                (moxcms::ColorProfile::new_srgb(), "srgb-icc"),
                (moxcms::ColorProfile::new_display_p3(), "p3-icc"),
            ] {
                let mut options = jpeg_options(Sampling::S420, false);
                options.icc = Some(profile.encode().expect("encodes"));
                cases.push(Case {
                    name: format!("jpeg-{label}-baseline-420-{name}"),
                    bytes: jpeg::encode(&rgb, width, height, &options),
                });
            }
            let mut options = jpeg_options(Sampling::S420, false);
            options.orientation = Some(6);
            cases.push(Case {
                name: format!("jpeg-{label}-baseline-420-rotated"),
                bytes: jpeg::encode(&rgb, width, height, &options),
            });
            let image = image::RgbImage::from_raw(width, height, rgb.clone()).expect("sized");
            for (format, name) in [
                (image::ImageFormat::Png, "png-rgb"),
                (image::ImageFormat::WebP, "webp-lossless-rgb"),
            ] {
                let mut bytes = Cursor::new(Vec::new());
                image.write_to(&mut bytes, format).expect("encodes");
                cases.push(Case {
                    name: format!("{name}-{label}"),
                    bytes: bytes.into_inner(),
                });
            }
            let rgba = image::DynamicImage::ImageRgb8(image).into_rgba8();
            let mut bytes = Cursor::new(Vec::new());
            rgba.write_to(&mut bytes, image::ImageFormat::Png)
                .expect("encodes");
            cases.push(Case {
                name: format!("png-rgba-{label}"),
                bytes: bytes.into_inner(),
            });
        }
    }
    cases
}

fn time(runs: usize, mut work: impl FnMut()) -> (Duration, Duration) {
    let mut times: Vec<Duration> = (0..runs)
        .map(|_| {
            let started = Instant::now();
            work();
            started.elapsed()
        })
        .collect();
    times.sort();
    (times[0], times[times.len() / 2])
}

#[test]
#[ignore = "measurement; run in a release build with --ignored --nocapture"]
fn measure_decoding() {
    let runs: usize = std::env::var("MIDNIGHT_DECODE_SPEED_RUNS")
        .ok()
        .and_then(|runs| runs.parse().ok())
        .unwrap_or(5)
        .max(1);
    let filter = std::env::var("MIDNIGHT_DECODE_SPEED_FILTER").unwrap_or_default();
    let directory = std::env::var_os("MIDNIGHT_DECODE_SPEED_DIR");
    println!("case | file MiB | full decode min / median ms | 256 thumbnail min / median ms");
    for case in cases()
        .into_iter()
        .filter(|case| case.name.contains(&filter))
    {
        if let Some(directory) = &directory {
            let extension = case.name.split('-').next().expect("named");
            let path = std::path::Path::new(directory).join(format!("{}.{extension}", case.name));
            std::fs::write(path, &case.bytes).expect("writes the file");
        }
        decode(&case.bytes, None);
        let full = time(runs, || {
            std::hint::black_box(decode(&case.bytes, None));
        });
        let thumbnail = time(runs, || {
            std::hint::black_box(decode(&case.bytes, Some((256, 256))));
        });
        println!(
            "{} | {:.1} | {:.0} / {:.0} | {:.0} / {:.0}",
            case.name,
            case.bytes.len() as f64 / 1048576.0,
            full.0.as_secs_f64() * 1000.0,
            full.1.as_secs_f64() * 1000.0,
            thumbnail.0.as_secs_f64() * 1000.0,
            thumbnail.1.as_secs_f64() * 1000.0,
        );
    }
}
