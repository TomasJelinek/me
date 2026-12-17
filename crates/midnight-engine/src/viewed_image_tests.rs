use super::*;
use std::path::PathBuf;

/// 3 × 2 pixels: opaque colours and one half-transparent pixel.
fn pixels() -> ClipboardPixels {
    ClipboardPixels {
        width: 3,
        height: 2,
        rgba: Arc::new(vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, //
            255, 255, 255, 255, 0, 0, 0, 255, 40, 80, 120, 128,
        ]),
    }
}

#[derive(Debug)]
struct Original;

impl GeneratedTextSource for Original {
    fn length(&self) -> u64 {
        7
    }
    fn read_at(&self, _: u64, _: &mut [u8]) -> io::Result<usize> {
        Ok(0)
    }
}

#[test]
fn every_offered_format_is_written_and_reads_back_at_the_image_size() {
    let image = pixels();
    for (index, (label, extensions)) in IMAGE_SAVE_FORMATS.iter().enumerate() {
        let bytes = encode(&image, index).unwrap_or_else(|error| panic!("{label}: {error}"));
        let format = image::ImageFormat::from_extension(extensions[0])
            .unwrap_or_else(|| panic!("{label}: no format for .{}", extensions[0]));
        let decoded = image::load_from_memory_with_format(&bytes, format)
            .unwrap_or_else(|error| panic!("{label}: {error}"));
        assert_eq!((decoded.width(), decoded.height()), (3, 2), "{label}");
        let lossless = ["png", "webp", "bmp", "tif", "tga", "qoi", "ff", "ico"];
        if lossless.contains(&extensions[0]) {
            assert_eq!(
                decoded.to_rgba8().into_raw(),
                *image.rgba,
                "{label} keeps every pixel"
            );
        }
    }
}

#[test]
fn formats_without_transparency_show_the_image_over_white() {
    let bytes = encode(&pixels(), 8).unwrap();
    let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Pnm).unwrap();
    assert!(bytes.starts_with(b"P6"), "a binary pixmap, not PAM");
    // 40, 80, 120 at half opacity over white.
    assert_eq!(decoded.to_rgb8().get_pixel(2, 1).0, [147, 167, 187]);
}

#[test]
fn the_files_own_format_saves_the_file_as_it_is_and_others_are_encoded() {
    let original: Arc<dyn GeneratedTextSource> = Arc::new(Original);
    let same = content(
        &pixels(),
        "holiday.JPG",
        &PathBuf::from("/saved/holiday.jpeg"),
        original.clone(),
    )
    .unwrap();
    assert!(
        Arc::ptr_eq(&same, &original),
        "no re-encoding to its own format"
    );
    let png = content(
        &pixels(),
        "holiday.jpg",
        &PathBuf::from("/saved/holiday.png"),
        original.clone(),
    )
    .unwrap();
    assert!(!Arc::ptr_eq(&png, &original));
    let mut head = [0; 8];
    assert_eq!(png.read_at(0, &mut head).unwrap(), 8);
    assert_eq!(&head, b"\x89PNG\r\n\x1a\n");
    // A name without a known extension is written as PNG.
    let unknown = content(
        &pixels(),
        "holiday.jpg",
        &PathBuf::from("/saved/holiday.unknown"),
        original,
    )
    .unwrap();
    assert_eq!(unknown.read_at(0, &mut head).unwrap(), 8);
    assert_eq!(&head, b"\x89PNG\r\n\x1a\n");
}

#[test]
fn an_icon_larger_than_256_pixels_is_refused_with_its_size() {
    let large = ClipboardPixels {
        width: 300,
        height: 10,
        rgba: Arc::new(vec![255; 300 * 10 * 4]),
    };
    let error = encode(&large, 6).unwrap_err();
    assert!(error.contains("300 × 10"), "{error}");
}
