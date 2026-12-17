//! A clipboard image as one immutable file for the image viewer. Only the header is read
//! here, to name the format and refuse sizes beyond the image viewer's limits; the pixels
//! are decoded by the restricted image viewer process, as a file's are.
use midnight_core::{ClipboardImage, ClipboardImageView, FsError, GeneratedTextSource};
use midnight_image_viewer_host::{MAX_DECODED_BYTES, MAX_DECODED_EDGE, Metadata};
use std::{io, path::Path, sync::Arc};

pub(crate) const PNG_NAME: &str = "Clipboard image.png";
pub(crate) const BITMAP_NAME: &str = "Clipboard image.bmp";
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
/// The BITMAPFILEHEADER that turns a packed DIB into a BMP file.
const FILE_HEADER: usize = 14;
const INFO_HEADER: u32 = 40;
const BI_RGB: u32 = 0;
const BI_RLE8: u32 = 1;
const BI_RLE4: u32 = 2;
const BI_BITFIELDS: u32 = 3;

pub(crate) fn prepare(image: ClipboardImage) -> Result<ClipboardImageView, FsError> {
    let (name, (width, height), bytes) = match image {
        ClipboardImage::Png(bytes) => (PNG_NAME, png_size(&bytes)?, bytes),
        ClipboardImage::Dib(dib) => {
            let (size, bytes) = bitmap_file(dib)?;
            (BITMAP_NAME, size, bytes)
        }
    };
    Ok(ClipboardImageView {
        name,
        width,
        height,
        content: Arc::new(Content(bytes)),
    })
}

/// The width and height in a PNG's leading IHDR chunk.
fn png_size(bytes: &[u8]) -> Result<(u32, u32), FsError> {
    if bytes.len() < 33 || bytes[..8] != PNG_SIGNATURE || bytes[8..16] != *b"\0\0\0\x0dIHDR" {
        return Err(invalid("The clipboard PNG image has no valid header."));
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().expect("four bytes"));
    let height = u32::from_be_bytes(bytes[20..24].try_into().expect("four bytes"));
    viewable(width, height)
}

/// A BMP file of the packed DIB: a file header that locates its pixels, then the DIB.
fn bitmap_file(mut dib: Vec<u8>) -> Result<((u32, u32), Vec<u8>), FsError> {
    let header = read_u32(&dib, 0).unwrap_or(0);
    // BITMAPINFOHEADER, the V2 and V3 extensions, BITMAPV4HEADER and BITMAPV5HEADER.
    if ![40, 52, 56, 108, 124].contains(&header) || dib.len() < header as usize {
        return Err(invalid("The clipboard bitmap has no supported header."));
    }
    let width = read_u32(&dib, 4).expect("in the header") as i32;
    let height = read_u32(&dib, 8).expect("in the header") as i32;
    let planes = read_u16(&dib, 12).expect("in the header");
    let depth = read_u16(&dib, 14).expect("in the header");
    let compression = read_u32(&dib, 16).expect("in the header");
    let colors_used = read_u32(&dib, 32).expect("in the header");
    if width <= 0 || height == 0 || height == i32::MIN || planes != 1 {
        return Err(invalid("The clipboard bitmap has invalid dimensions."));
    }
    let size = viewable(width as u32, height.unsigned_abs())?;
    let supported = match compression {
        BI_RGB => [1, 4, 8, 16, 24, 32].contains(&depth),
        BI_RLE8 => depth == 8,
        BI_RLE4 => depth == 4,
        BI_BITFIELDS => [16, 32].contains(&depth),
        _ => false,
    };
    if !supported {
        return Err(invalid(
            "The clipboard bitmap uses an unsupported color depth or compression.",
        ));
    }
    let palette = match (depth, colors_used) {
        (1..=8, 0) => 1u64 << depth,
        (1..=8, used) if u64::from(used) > 1 << depth => {
            return Err(invalid("The clipboard bitmap has an invalid palette."));
        }
        (_, used) => u64::from(used),
    };
    // A BITMAPINFOHEADER bitmap with bitfields keeps its three masks after the header;
    // later headers hold them.
    let masks = if header == INFO_HEADER && compression == BI_BITFIELDS {
        12
    } else {
        0
    };
    let mut offset = u64::from(header) + masks + palette * 4;
    let length = dib.len() as u64;
    if compression != BI_RLE8 && compression != BI_RLE4 {
        let stride = (u64::from(size.0) * u64::from(depth)).div_ceil(32) * 4;
        let pixels = stride * u64::from(size.1);
        // Some programs also write the masks after a V4 or V5 header that already holds
        // them: twelve more bytes, repeating the header's masks. (Windows may round the
        // clipboard allocation up, so the length can exceed the pixels' end.)
        if header > INFO_HEADER
            && compression == BI_BITFIELDS
            && offset + 12 + pixels <= length
            && dib[header as usize..header as usize + 12] == dib[40..52]
        {
            offset += 12;
        }
        if offset + pixels > length {
            return Err(invalid("The clipboard bitmap is shorter than its pixels."));
        }
        if depth == 32 && compression == BI_BITFIELDS && header >= 56 {
            opaque_unless_alpha(&mut dib, offset as usize, pixels as usize);
        }
    } else if offset >= length {
        return Err(invalid("The clipboard bitmap is shorter than its pixels."));
    }
    let total = FILE_HEADER as u64 + length;
    let (Ok(total), Ok(start)) = (u32::try_from(total), u32::try_from(offset + 14)) else {
        return Err(too_large(size));
    };
    let mut file = Vec::new();
    file.try_reserve_exact(FILE_HEADER + dib.len())
        .map_err(|_| short_of_memory())?;
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&total.to_le_bytes());
    file.extend_from_slice(&[0; 4]);
    file.extend_from_slice(&start.to_le_bytes());
    file.extend_from_slice(&dib);
    Ok((size, file))
}

/// Clear the alpha mask of 32-bit pixels whose alpha is zero everywhere. Programs that
/// draw with GDI leave that byte zero, which would show the image fully transparent;
/// any nonzero alpha means the image has real transparency, which is kept.
fn opaque_unless_alpha(dib: &mut [u8], offset: usize, length: usize) {
    let mask = read_u32(dib, 52).expect("in a V3 or later header");
    if mask == 0 {
        return;
    }
    let pixels = &dib[offset..offset + length];
    let transparent = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .all(|pixel| u32::from_le_bytes(*pixel) & mask == 0);
    if transparent {
        dib[52..56].fill(0);
    }
}

/// The size, if the image viewer can decode an image this large.
fn viewable(width: u32, height: u32) -> Result<(u32, u32), FsError> {
    if width == 0 || height == 0 {
        return Err(invalid("The clipboard image has no pixels."));
    }
    Metadata { width, height }
        .validate()
        .map(|_| (width, height))
        .map_err(|_| too_large((width, height)))
}

fn too_large((width, height): (u32, u32)) -> FsError {
    error(
        io::ErrorKind::InvalidData,
        format!(
            "The clipboard image is {width} × {height} pixels. The image viewer shows images of \
             at most {MAX_DECODED_EDGE} pixels on a side and {} pixels in all.",
            MAX_DECODED_BYTES / 4
        ),
    )
}

fn invalid(message: &str) -> FsError {
    error(io::ErrorKind::InvalidData, message.to_owned())
}

fn short_of_memory() -> FsError {
    error(
        io::ErrorKind::OutOfMemory,
        "There is not enough memory to view the clipboard image.".to_owned(),
    )
}

fn error(kind: io::ErrorKind, message: String) -> FsError {
    FsError::from_io(
        "view clipboard image",
        Path::new(""),
        io::Error::new(kind, message),
    )
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

/// The viewer's pixels as a PNG file for the clipboard (Copy in the image viewer),
/// encoded on the clipboard worker. The pixels come from the restricted image viewer,
/// which decoded the file; nothing is decoded here. The encoded bytes grow fallibly, so
/// an image that memory cannot hold fails with an error.
pub(crate) fn encode_png(pixels: &midnight_core::ClipboardPixels) -> Result<Vec<u8>, FsError> {
    use image::ImageEncoder;
    if !pixels.is_complete() {
        return Err(copy_error(
            io::ErrorKind::InvalidInput,
            "The copied image has no complete pixels.",
        ));
    }
    let mut output = Fallible(Vec::new());
    image::codecs::png::PngEncoder::new_with_quality(
        &mut output,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Adaptive,
    )
    .write_image(
        &pixels.rgba,
        pixels.width,
        pixels.height,
        image::ExtendedColorType::Rgba8,
    )
    .map_err(|failure| match failure {
        image::ImageError::IoError(failure) if failure.kind() == io::ErrorKind::OutOfMemory => {
            copy_error(
                io::ErrorKind::OutOfMemory,
                "There is not enough memory to copy this image.",
            )
        }
        failure => copy_error(io::ErrorKind::InvalidData, &failure.to_string()),
    })?;
    Ok(output.0)
}

/// A byte sink whose growth fails with `OutOfMemory` instead of ending the process.
struct Fallible(Vec<u8>);

impl io::Write for Fallible {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .try_reserve(bytes.len())
            .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn copy_error(kind: io::ErrorKind, message: &str) -> FsError {
    FsError::from_io("copy image", Path::new(""), io::Error::new(kind, message))
}

/// The image's bytes, read by the viewer as a generated file's.
#[derive(Debug)]
struct Content(Vec<u8>);

impl GeneratedTextSource for Content {
    fn length(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_at(&self, offset: u64, output: &mut [u8]) -> io::Result<usize> {
        let start = usize::try_from(offset)
            .ok()
            .filter(|start| *start <= self.0.len())
            .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
        let count = output.len().min(self.0.len() - start);
        output[..count].copy_from_slice(&self.0[start..start + count]);
        Ok(count)
    }
}

#[cfg(test)]
#[path = "clipboard_image_tests.rs"]
mod tests;
