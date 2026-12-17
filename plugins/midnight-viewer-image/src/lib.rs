//! Retained image pixels and viewport rendering in the restricted provider process.
#![forbid(unsafe_code)]

use image::RgbaImage;
use midnight_image_viewer_sdk::{
    Image, ReadSeek,
    api::{Exif, Frame, Metadata, Viewport},
};
use std::{io, sync::Arc};

pub mod exif;
mod frame_cache;
mod pool;
mod sampling;

/// A single oriented, color-managed original image, owned entirely by the restricted process.
pub struct DecodedImage {
    pixels: Arc<RgbaImage>,
    frames: frame_cache::FrameCache,
    /// Threads that draw reduced views.
    pool: pool::Pool,
    /// The photo details of a JPEG, PNG or WebP original's EXIF block.
    exif: Exif,
}

/// Decode the first still frame using exactly the codecs and color engine used for thumbnails.
/// Input allocation, decoded dimensions, profile size and final RGBA storage are independently bounded.
pub fn decode(stream: &mut dyn ReadSeek) -> io::Result<DecodedImage> {
    // Started first: a process's first threads may take a while to run (about 90 ms
    // was measured on Windows for a freshly built executable), which then passes
    // while the image decodes instead of delaying the first view.
    let pool = pool::Pool::new();
    let decoded = midnight_image_decoder::decode_with_note(stream, None)?;
    Ok(DecodedImage {
        pixels: Arc::new(decoded.pixels),
        frames: Default::default(),
        pool,
        exif: decoded.exif.as_deref().map(exif::parse).unwrap_or_default(),
    })
}

impl Image for DecodedImage {
    fn metadata(&self) -> Metadata {
        Metadata {
            width: self.pixels.width(),
            height: self.pixels.height(),
        }
    }

    fn render(&self, viewport: Viewport) -> io::Result<Frame> {
        self.frames.render(viewport, || {
            sampling::render(&self.pixels, viewport, Some(&self.pool))
        })
    }

    fn exif(&self) -> Exif {
        self.exif.clone()
    }
}
