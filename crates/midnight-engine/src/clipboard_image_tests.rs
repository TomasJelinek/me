use super::*;

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = PNG_SIGNATURE.to_vec();
    bytes.extend_from_slice(b"\0\0\0\x0dIHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
    bytes.extend_from_slice(&[0x12, 0x34, 0x56, 0x78]);
    bytes.extend_from_slice(b"\0\0\0\0IEND\xae\x42\x60\x82");
    bytes
}

/// A packed DIB: a `header`-byte header, then `extra` (masks, palette), then `pixels`.
fn dib(
    header: u32,
    (width, height): (i32, i32),
    depth: u16,
    compression: u32,
    colors_used: u32,
    extra: &[u8],
    pixels: &[u8],
) -> Vec<u8> {
    let mut bytes = vec![0; header as usize];
    bytes[0..4].copy_from_slice(&header.to_le_bytes());
    bytes[4..8].copy_from_slice(&width.to_le_bytes());
    bytes[8..12].copy_from_slice(&height.to_le_bytes());
    bytes[12..14].copy_from_slice(&1u16.to_le_bytes());
    bytes[14..16].copy_from_slice(&depth.to_le_bytes());
    bytes[16..20].copy_from_slice(&compression.to_le_bytes());
    bytes[32..36].copy_from_slice(&colors_used.to_le_bytes());
    bytes.extend_from_slice(extra);
    bytes.extend_from_slice(pixels);
    bytes
}

/// A V5 header with BGRA masks, as Windows writes them for 32-bit bitfields.
fn v5_bgra((width, height): (i32, i32), pixels: &[u8]) -> Vec<u8> {
    let mut bytes = dib(124, (width, height), 32, BI_BITFIELDS, 0, &[], pixels);
    for (index, mask) in [0x00ff_0000u32, 0xff00, 0xff, 0xff00_0000]
        .iter()
        .enumerate()
    {
        bytes[40 + index * 4..44 + index * 4].copy_from_slice(&mask.to_le_bytes());
    }
    bytes
}

fn content(view: &ClipboardImageView) -> Vec<u8> {
    let mut bytes = vec![0; view.content.length() as usize];
    assert_eq!(view.content.read_at(0, &mut bytes).unwrap(), bytes.len());
    bytes
}

/// The file header of a wrapped bitmap: its length and where its pixels start.
fn file_header(bytes: &[u8]) -> (u32, u32) {
    assert_eq!(&bytes[..2], b"BM");
    (read_u32(bytes, 2).unwrap(), read_u32(bytes, 10).unwrap())
}

fn message(error: FsError) -> String {
    error.to_string()
}

#[test]
fn png_is_viewed_unchanged_as_a_png_file() {
    let bytes = png(3, 2);
    let view = prepare(ClipboardImage::Png(bytes.clone())).unwrap();
    assert_eq!((view.name, view.width, view.height), (PNG_NAME, 3, 2));
    assert_eq!(content(&view), bytes);
}

#[test]
fn png_without_its_header_is_refused() {
    let mut bytes = png(3, 2);
    bytes[12..16].copy_from_slice(b"IDAT");
    assert!(prepare(ClipboardImage::Png(bytes)).is_err());
    assert!(prepare(ClipboardImage::Png(b"GIF89a".to_vec())).is_err());
    assert!(prepare(ClipboardImage::Png(png(0, 2))).is_err());
}

#[test]
fn sizes_are_refused_beyond_the_image_viewer_limits_only() {
    // 256 MiB of RGBA pixels at the longest edge is the largest viewable image.
    let largest = MAX_DECODED_BYTES / 4 / u64::from(MAX_DECODED_EDGE);
    let largest = u32::try_from(largest).unwrap();
    assert!(prepare(ClipboardImage::Png(png(MAX_DECODED_EDGE, largest))).is_ok());
    for (width, height) in [
        (MAX_DECODED_EDGE, largest + 1),
        (MAX_DECODED_EDGE + 1, 1),
        (1, MAX_DECODED_EDGE + 1),
        (u32::MAX, u32::MAX),
    ] {
        let error = prepare(ClipboardImage::Png(png(width, height))).unwrap_err();
        assert_eq!(error.kind, io::ErrorKind::InvalidData);
        let text = message(error);
        assert!(
            text.contains(&format!("{width} × {height} pixels")),
            "{text}"
        );
        assert!(text.contains(&MAX_DECODED_EDGE.to_string()), "{text}");
    }
    // A bitmap's size is checked before its pixels are looked at.
    let wide = dib(40, (40_000, 1), 24, BI_RGB, 0, &[], &[]);
    assert!(message(prepare(ClipboardImage::Dib(wide)).unwrap_err()).contains("40000 × 1"));
}

#[test]
fn bitmap_becomes_a_bmp_file_whose_header_locates_the_pixels() {
    // 24-bit rows are padded to four bytes: 3 pixels take 9 + 3 bytes.
    let pixels: Vec<u8> = (0..24).collect();
    let packed = dib(40, (3, -2), 24, BI_RGB, 0, &[], &pixels);
    let view = prepare(ClipboardImage::Dib(packed.clone())).unwrap();
    assert_eq!((view.name, view.width, view.height), (BITMAP_NAME, 3, 2));
    let file = content(&view);
    assert_eq!(file_header(&file), (14 + packed.len() as u32, 14 + 40));
    assert_eq!(&file[6..10], &[0; 4]);
    assert_eq!(&file[14..], packed.as_slice());
}

#[test]
fn masks_and_palettes_come_before_the_pixels() {
    let masks: Vec<u8> = [0xf800u32, 0x07e0, 0x001f]
        .iter()
        .flat_map(|mask| mask.to_le_bytes())
        .collect();
    let with_masks = dib(40, (2, 1), 16, BI_BITFIELDS, 0, &masks, &[0; 4]);
    let file = content(&prepare(ClipboardImage::Dib(with_masks)).unwrap());
    assert_eq!(file_header(&file).1, 14 + 40 + 12);
    // An eight-bit bitmap without a color count has all 256 colors; two are two.
    let full = dib(40, (4, 1), 8, BI_RGB, 0, &[0; 1024], &[0; 4]);
    let file = content(&prepare(ClipboardImage::Dib(full)).unwrap());
    assert_eq!(file_header(&file).1, 14 + 40 + 1024);
    let two = dib(40, (4, 1), 8, BI_RGB, 2, &[0; 8], &[0; 4]);
    let file = content(&prepare(ClipboardImage::Dib(two)).unwrap());
    assert_eq!(file_header(&file).1, 14 + 40 + 8);
    let excess = dib(40, (4, 1), 8, BI_RGB, 257, &[0; 1028], &[0; 4]);
    assert!(prepare(ClipboardImage::Dib(excess)).is_err());
}

#[test]
fn a_v5_bitmap_with_repeated_masks_keeps_its_pixels_in_place() {
    let pixels = [1, 2, 3, 0xff, 4, 5, 6, 0x80];
    let mut packed = v5_bgra((2, 1), &[]);
    let masks = packed[40..52].to_vec();
    packed.extend_from_slice(&masks);
    packed.extend_from_slice(&pixels);
    let file = content(&prepare(ClipboardImage::Dib(packed)).unwrap());
    assert_eq!(file_header(&file).1, 14 + 124 + 12);
    assert_eq!(&file[file.len() - 8..], &pixels);
    // Without the repeat the pixels follow the header.
    let file = content(&prepare(ClipboardImage::Dib(v5_bgra((2, 1), &pixels))).unwrap());
    assert_eq!(file_header(&file).1, 14 + 124);
}

#[test]
fn zero_alpha_everywhere_is_shown_opaque_and_real_alpha_is_kept() {
    let mask = |file: &[u8]| read_u32(file, 14 + 52).unwrap();
    let drawn = v5_bgra((2, 1), &[10, 20, 30, 0, 40, 50, 60, 0]);
    let file = content(&prepare(ClipboardImage::Dib(drawn)).unwrap());
    assert_eq!(mask(&file), 0);
    assert_eq!(&file[14 + 124..], &[10, 20, 30, 0, 40, 50, 60, 0]);
    let translucent = v5_bgra((2, 1), &[10, 20, 30, 0, 40, 50, 60, 1]);
    let file = content(&prepare(ClipboardImage::Dib(translucent)).unwrap());
    assert_eq!(mask(&file), 0xff00_0000);
}

#[test]
fn malformed_bitmaps_are_refused() {
    let short = dib(40, (3, 2), 24, BI_RGB, 0, &[], &[0; 23]);
    assert!(message(prepare(ClipboardImage::Dib(short)).unwrap_err()).contains("shorter"));
    for packed in [
        dib(40, (0, 2), 24, BI_RGB, 0, &[], &[]),
        dib(40, (-3, 2), 24, BI_RGB, 0, &[], &[]),
        dib(40, (3, 0), 24, BI_RGB, 0, &[], &[]),
        dib(40, (3, i32::MIN), 24, BI_RGB, 0, &[], &[]),
        // BI_JPEG, a 12-byte core header, and depths that do not match the compression.
        dib(40, (1, 1), 24, 4, 0, &[], &[0; 4]),
        [12, 0, 0, 0, 1, 0, 1, 0, 1, 0, 24, 0, 0, 0, 0, 0].to_vec(),
        dib(40, (1, 1), 24, BI_BITFIELDS, 0, &[0; 12], &[0; 4]),
        dib(40, (1, 1), 8, BI_RLE4, 0, &[0; 1024], &[0; 4]),
        dib(40, (1, 1), 4, BI_RLE4, 0, &[0; 64], &[]),
        vec![40, 0, 0],
        Vec::new(),
    ] {
        assert!(prepare(ClipboardImage::Dib(packed)).is_err());
    }
    let mut planes = dib(40, (1, 1), 24, BI_RGB, 0, &[], &[0; 4]);
    planes[12] = 2;
    assert!(prepare(ClipboardImage::Dib(planes)).is_err());
}

#[test]
fn run_length_bitmaps_are_checked_by_their_header_only() {
    let packed = dib(40, (4, 2), 8, BI_RLE8, 1, &[0; 4], &[4, 1, 0, 1]);
    let file = content(&prepare(ClipboardImage::Dib(packed)).unwrap());
    assert_eq!(file_header(&file).1, 14 + 40 + 4);
}

#[test]
fn reads_past_the_end_return_what_remains() {
    let view = prepare(ClipboardImage::Png(png(1, 1))).unwrap();
    let length = view.content.length();
    let mut output = [0; 8];
    assert_eq!(view.content.read_at(length - 3, &mut output).unwrap(), 3);
    assert_eq!(view.content.read_at(length, &mut output).unwrap(), 0);
    assert!(view.content.read_at(length + 1, &mut output).is_err());
}

#[test]
fn a_viewers_copy_is_encoded_as_a_lossless_png_with_its_transparency() {
    let rgba: Vec<u8> = (0..3 * 2 * 4).map(|value| (value * 10) as u8).collect();
    let pixels = midnight_core::ClipboardPixels {
        width: 3,
        height: 2,
        rgba: Arc::new(rgba.clone()),
    };
    let png = encode_png(&pixels).unwrap();
    // The image viewer reads it back as it reads any pasted PNG.
    let view = prepare(ClipboardImage::Png(png.clone())).unwrap();
    assert_eq!((view.width, view.height), (3, 2));
    let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
        .unwrap()
        .into_rgba8();
    assert_eq!(decoded.dimensions(), (3, 2));
    assert_eq!(decoded.into_raw(), rgba);
}

#[test]
fn a_copy_without_complete_pixels_is_refused() {
    let pixels = midnight_core::ClipboardPixels {
        width: 3,
        height: 2,
        rgba: Arc::new(vec![0; 23]),
    };
    let error = encode_png(&pixels).unwrap_err();
    assert_eq!(error.kind, io::ErrorKind::InvalidInput);
}
