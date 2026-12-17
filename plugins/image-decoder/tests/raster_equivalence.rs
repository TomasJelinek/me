//! The decoder's faster paths (JPEG decoded straight to RGBA, the tiled orientation and
//! the slice-based thumbnail filter) give exactly the pixels of image-rs's generic
//! pipeline: decode, reduce with `thumbnail`, `apply_orientation`, `into_rgba8`.
use image::{DynamicImage, ImageDecoder, metadata::Orientation};
use std::io::Cursor;

#[path = "support/jpeg.rs"]
mod jpeg;

use jpeg::{Options, Sampling};

fn picture(width: u32, height: u32) -> Vec<u8> {
    let mut rgb = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let grain = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) % 61;
            rgb.extend_from_slice(&[
                (x * 255 / width) as u8,
                (y * 255 / height) as u8,
                ((x + y) * 3 + grain) as u8,
            ]);
        }
    }
    rgb
}

fn reference(bytes: &[u8], thumbnail: Option<(u32, u32)>) -> image::RgbaImage {
    let mut decoder =
        image::codecs::jpeg::JpegDecoder::new(Cursor::new(bytes)).expect("valid JPEG");
    let orientation = decoder.orientation().expect("readable orientation");
    let mut image = DynamicImage::from_decoder(decoder).expect("decodes");
    if let Some((width, height)) = thumbnail {
        let transposed = matches!(
            orientation,
            Orientation::Rotate90
                | Orientation::Rotate270
                | Orientation::Rotate90FlipH
                | Orientation::Rotate270FlipH
        );
        let (width, height) = if transposed {
            (height, width)
        } else {
            (width, height)
        };
        image = image.thumbnail(width.min(image.width()), height.min(image.height()));
    }
    image.apply_orientation(orientation);
    image.into_rgba8()
}

#[test]
fn jpeg_pixels_match_the_generic_pipeline() {
    let (width, height) = (203, 157);
    let rgb = picture(width, height);
    for sampling in [Sampling::S444, Sampling::S420] {
        for progressive in [false, true] {
            for orientation in 1..=8 {
                let options = Options {
                    quality: 85,
                    sampling,
                    progressive,
                    icc: None,
                    orientation: Some(orientation),
                };
                let bytes = jpeg::encode(&rgb, width, height, &options);
                for thumbnail in [None, Some((64, 64)), Some((150, 40))] {
                    let decoded =
                        midnight_image_decoder::decode(&mut Cursor::new(&bytes), thumbnail)
                            .expect("decodes");
                    assert!(
                        decoded == reference(&bytes, thumbnail),
                        "{sampling:?} progressive={progressive} orientation={orientation} \
                         thumbnail={thumbnail:?}"
                    );
                }
            }
        }
    }
}
