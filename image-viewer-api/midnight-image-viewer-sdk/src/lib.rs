//! Public runtime for restricted image-viewer providers.
#![forbid(unsafe_code)]

pub use midnight_image_viewer_api as api;
use std::io::{self, Read, Seek, SeekFrom, Write};
mod document;
pub use document::{Document, serve_document};

/// An opaque seekable source. Its length is captured; it has no filesystem name or handle.
pub trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

/// Provider-owned retained pixels. Rendering must not access or decode the original source again.
pub trait Image {
    fn metadata(&self) -> api::Metadata;
    fn render(&self, viewport: api::Viewport) -> io::Result<api::Frame>;
    /// Photo details for [`serve_with_exif`] (SDK 0.6.0); `serve` never sends them. The
    /// default is none, the empty value.
    fn exif(&self) -> api::Exif {
        api::Exif::default()
    }
}

struct Broker<'a, R, W> {
    input: &'a mut R,
    output: &'a mut W,
    length: u64,
    position: u64,
}

impl<'a, R: Read, W: Write> Broker<'a, R, W> {
    fn new(input: &'a mut R, output: &'a mut W, length: u64) -> Self {
        Self {
            input,
            output,
            length,
            position: 0,
        }
    }
}

impl<R: Read, W: Write> Read for Broker<'_, R, W> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let length = (self.length - self.position)
            .min(bytes.len() as u64)
            .min(api::MAX_READ_BYTES as u64) as usize;
        if length == 0 {
            return Ok(0);
        }
        api::write_message(
            self.output,
            &api::Message::Read {
                offset: self.position,
                length: length as u32,
            },
        )?;
        let api::Message::Data(data) = api::read_message(self.input)? else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid source-read reply",
            ));
        };
        if data.len() != length {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Captured source read changed length",
            ));
        }
        bytes[..length].copy_from_slice(&data);
        self.position += length as u64;
        Ok(length)
    }
}

impl<R: Read, W: Write> Seek for Broker<'_, R, W> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.position = match from {
            SeekFrom::Start(position) => Some(position),
            SeekFrom::Current(delta) => self.position.checked_add_signed(delta),
            SeekFrom::End(delta) => self.length.checked_add_signed(delta),
        }
        .filter(|position| *position <= self.length)
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "Seek outside captured source")
        })?;
        Ok(self.position)
    }
}

/// Enter the required native sandbox, decode once, then render bounded viewports until EOF.
/// Sandbox startup failure is terminal and occurs before any untrusted content is parsed.
/// For packages whose manifest declares protocol 1.
pub fn serve<I: Image>(decode: impl FnOnce(&mut dyn ReadSeek) -> io::Result<I>) -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    midnight_worker_sdk::enter(&mut input, &mut output)?;
    session(&mut input, &mut output, decode, false)
}

/// [`serve`] for packages whose manifest declares protocol 3 (SDK 0.6.0): after the
/// metadata, the session also sends [`Image::exif`], an empty value when there is none.
/// Hosts before API 0.5.0 refuse protocol 3 packages at discovery.
pub fn serve_with_exif<I: Image>(
    decode: impl FnOnce(&mut dyn ReadSeek) -> io::Result<I>,
) -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    midnight_worker_sdk::enter(&mut input, &mut output)?;
    session(&mut input, &mut output, decode, true)
}

fn session<R: Read, W: Write, I: Image>(
    input: &mut R,
    output: &mut W,
    decode: impl FnOnce(&mut dyn ReadSeek) -> io::Result<I>,
    exif: bool,
) -> io::Result<()> {
    let api::Message::Open { source_length } = api::read_message(input)? else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Expected image open",
        ));
    };
    let image = match decode(&mut Broker::new(input, output, source_length)) {
        Ok(image) if image.metadata().validate().is_ok() => image,
        Ok(_) => return fail(output, "The image dimensions exceed the viewer's limits"),
        Err(error) => return fail(output, &error.to_string()),
    };
    if exif {
        // One write, so the host reads both or the stream ends; details that fail their
        // own validation are left out rather than failing the image.
        let mut opened = Vec::new();
        api::write_message(&mut opened, &api::Message::Metadata(image.metadata()))?;
        let details = Some(image.exif())
            .filter(|details| details.validate().is_ok())
            .unwrap_or_default();
        api::write_message(&mut opened, &api::Message::Exif(details))?;
        output.write_all(&opened)?;
        output.flush()?;
    } else {
        api::write_message(output, &api::Message::Metadata(image.metadata()))?;
    }
    loop {
        let api::Message::Viewport { id, viewport } = api::read_message(input)? else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Expected image viewport",
            ));
        };
        let message = match image.render(viewport) {
            Ok(frame) if frame.width == viewport.width && frame.height == viewport.height => {
                api::Message::Rgba { id, frame }
            }
            Ok(_) => return fail(output, "The view was drawn at the wrong size"),
            Err(error) => return fail(output, &error.to_string()),
        };
        api::write_message(output, &message)?;
    }
}

/// End a session with `Failure` and then the sanitized reason trailer, the session's
/// last output. Hosts before API 0.3.0 stop reading at `Failure` and never see the
/// trailer; newer hosts read it until the stream ends, then stop the worker.
fn fail(output: &mut impl Write, reason: &str) -> io::Result<()> {
    let mut bytes = Vec::with_capacity(32 + api::MAX_REASON_BYTES);
    api::write_message(&mut bytes, &api::Message::Failure)?;
    if let Some(reason) = api::FailureReason::sanitize(reason) {
        api::write_message(&mut bytes, &api::Message::FailureReason(reason))?;
    }
    output.write_all(&bytes)?;
    output.flush()
}

#[cfg(test)]
mod tests;
