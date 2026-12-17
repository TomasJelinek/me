//! An image read from the system clipboard, viewed as a generated source with no panel.
use crate::GeneratedTextSource;
use std::{fmt, sync::Arc};

/// The longest clipboard image a native adapter reads: the largest image the image viewer
/// decodes (256 MiB of RGBA pixels, as an uncompressed 32-bit bitmap) plus its header,
/// palette, masks and an embedded color profile.
pub const MAX_CLIPBOARD_IMAGE_BYTES: usize = 257 * 1024 * 1024;

/// Encoded clipboard image bytes, exactly as their owner published them. The host never
/// decodes them: it checks their header and hands them to the restricted image viewer.
#[derive(Clone, PartialEq, Eq)]
pub enum ClipboardImage {
    /// A PNG file: the Windows "PNG" format, or `image/png` on Linux.
    Png(Vec<u8>),
    /// A Windows packed device-independent bitmap (`CF_DIB` or `CF_DIBV5`): a
    /// BITMAPINFOHEADER or later header, then any masks and palette, then the pixels.
    Dib(Vec<u8>),
}

impl fmt::Debug for ClipboardImage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (format, bytes) = match self {
            Self::Png(bytes) => ("Png", bytes),
            Self::Dib(bytes) => ("Dib", bytes),
        };
        write!(formatter, "ClipboardImage::{format}({} bytes)", bytes.len())
    }
}

/// The pixels of an image a viewer shows, for the clipboard (Copy in the image viewer):
/// straight-alpha sRGB RGBA8, `width × height × 4` bytes, as the restricted image viewer
/// rendered them at their original size. The host encodes and publishes them; it never
/// decodes the viewed file itself.
#[derive(Clone)]
pub struct ClipboardPixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}

impl ClipboardPixels {
    /// Whether the pixels fill exactly their stated size, which is never empty.
    pub fn is_complete(&self) -> bool {
        self.width > 0
            && self.height > 0
            && u64::from(self.width) * u64::from(self.height) * 4 == self.rgba.len() as u64
    }
}

impl fmt::Debug for ClipboardPixels {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "ClipboardPixels({} × {}, {} bytes)",
            self.width,
            self.height,
            self.rgba.len()
        )
    }
}

/// An image to publish on the clipboard: its pixels (`ClipboardPixels`) and the same
/// image encoded as PNG, so that each native adapter offers the formats its programs read.
pub struct ClipboardImageCopy<'a> {
    pub width: u32,
    pub height: u32,
    /// Straight-alpha sRGB RGBA8 rows, top row first.
    pub rgba: &'a [u8],
    pub png: &'a [u8],
}

/// A clipboard image ready for the image viewer: one immutable file with no folder, panel
/// or other files behind it, so commands that act on the viewed file in its panel (Insert,
/// next or previous file) have nothing to act on.
#[derive(Clone, Debug)]
pub struct ClipboardImageView {
    /// The viewer's file name: its extension (`.png`, `.bmp`) chooses the image viewer.
    pub name: &'static str,
    pub width: u32,
    pub height: u32,
    pub content: Arc<dyn GeneratedTextSource>,
}
