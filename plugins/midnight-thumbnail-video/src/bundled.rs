//! The bundled FFmpeg profile. FFmpeg only sees the bounded public broker stream after worker
//! lockdown. Sources whose video this profile cannot decode end in `NoDecoder`, so the host can
//! try the platform helper.
#[cfg(test)]
use crate::playback;
use crate::{
    media::{Codec, NoDecoder, OutputBounds, Tried, fit},
    native::{self, ColourDetails},
    orient::{Alpha, orient},
};
pub(crate) use ffmpeg_next as ffmpeg;
use midnight_thumbnail_sdk::{
    ReadSeek,
    api::{Frame, Request},
};
use std::{
    io::{self, SeekFrom},
    ops::Range,
};

#[cfg(test)]
#[path = "video_selection_tests.rs"]
mod video_selection_tests;

pub fn decode(request: &Request, source: &mut dyn ReadSeek) -> io::Result<Frame> {
    midnight_thumbnail_sdk::api::rgba_length(request.width, request.height)?;
    if request.frame >= midnight_thumbnail_sdk::api::MAX_ANIMATION_FRAMES
        || request.source_length > i64::MAX as u64
    {
        return Err(io::Error::other("Invalid video request"));
    }
    with_decoder(|| {
        let mut steps = 0..4096;
        let mut sample = |source: &mut dyn ReadSeek, seek_to_sample| {
            native::with_input(source, request.source_length, |input| {
                thumbnail(input, request, seek_to_sample, &mut steps)
            })
        };
        if let Some(frame) = sample(source, true)? {
            return Ok(frame);
        }
        // A failed or misleading seek can discard the initial keyframe. Reopen the demuxer
        // and decode toward the same sample from the start, using the remaining packet budget.
        source.seek(SeekFrom::Start(0))?;
        sample(source, false)?.ok_or_else(no_thumbnail_frame)
    })
}

pub(crate) fn with_decoder<T>(decode: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    // The minimal runtime has no internal threading support. Each worker owns one decoder;
    // serialize direct library consumers for both sampled and consecutive-frame entry points.
    static DECODE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _decode = DECODE
        .lock()
        .map_err(|_| io::Error::other("Previous native decode panicked"))?;
    ffmpeg::init().map_err(io::Error::other)?;
    decode()
}

pub(crate) struct Video {
    pub(crate) index: usize,
    pub(crate) time_base: ffmpeg::Rational,
    pub(crate) decoder: ffmpeg::codec::decoder::Video,
    pub(crate) rotation: i32,
}

fn supported_video_codec(codec: ffmpeg::codec::Id) -> bool {
    matches!(
        codec,
        ffmpeg::codec::Id::VP8
            | ffmpeg::codec::Id::VP9
            | ffmpeg::codec::Id::THEORA
            | ffmpeg::codec::Id::FFV1
            | ffmpeg::codec::Id::RAWVIDEO
    )
}

fn eligible_video(
    medium: ffmpeg::media::Type,
    codec: ffmpeg::codec::Id,
    disposition: ffmpeg::format::stream::Disposition,
) -> bool {
    medium == ffmpeg::media::Type::Video
        && !disposition.contains(ffmpeg::format::stream::Disposition::ATTACHED_PIC)
        && supported_video_codec(codec)
}

fn video_index(
    preferred: Option<usize>,
    tracks: impl Iterator<Item = (usize, bool)>,
) -> Option<usize> {
    let mut first = None;
    for (index, eligible) in tracks {
        if !eligible {
            continue;
        }
        if Some(index) == preferred {
            return Some(index);
        }
        if first.is_none() {
            first = Some(index);
        }
    }
    first
}

/// The source's video is outside this profile. Name the codec of its main video (FFmpeg names
/// codecs whose decoders it does not include) so the host can try the platform helper.
fn no_decoder(input: &ffmpeg::format::context::Input) -> io::Error {
    let codec = input
        .streams()
        .best(ffmpeg::media::Type::Video)
        .into_iter()
        .chain(input.streams())
        .find(|stream| {
            stream.parameters().medium() == ffmpeg::media::Type::Video
                && !stream
                    .disposition()
                    .contains(ffmpeg::format::stream::Disposition::ATTACHED_PIC)
        })
        .map_or(Codec::Unknown, |stream| {
            Codec::from_ffmpeg_name(stream.parameters().id().name())
        });
    NoDecoder {
        codec,
        tried: Tried::BUNDLED,
    }
    .into()
}

/// Open the best video stream of `input` with a decoder on `threads` threads.
pub(crate) fn open_video(
    input: &mut ffmpeg::format::context::Input,
    threads: usize,
) -> io::Result<Video> {
    let preferred = input
        .streams()
        .best(ffmpeg::media::Type::Video)
        .map(|stream| stream.index());
    let index = video_index(
        preferred,
        input.streams().map(|stream| {
            let parameters = stream.parameters();
            (
                stream.index(),
                eligible_video(parameters.medium(), parameters.id(), stream.disposition()),
            )
        }),
    )
    .ok_or_else(|| no_decoder(input))?;
    let stream = input
        .stream(index)
        .ok_or_else(|| io::Error::other("Selected video stream is unavailable"))?;
    let index = stream.index();
    let time_base = stream.time_base();
    let context = ffmpeg::codec::context::Context::from_parameters(stream.parameters())
        .map_err(io::Error::other)?;
    if !supported_video_codec(context.id()) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Video codec is outside the installed baseline",
        ));
    }
    let rotation = native::rotation(&stream)?;
    if !matches!(rotation, 0 | 90 | 180 | 270) {
        return Err(io::Error::other("Unsupported video orientation"));
    }
    let mut context = context;
    native::limit_decoder(&mut context, threads);
    let decoder = context.decoder().video().map_err(io::Error::other)?;
    if decoder.width() == 0
        || decoder.height() == 0
        || u64::from(decoder.width()) * u64::from(decoder.height()) > 32 * 1024 * 1024
    {
        return Err(io::Error::other("Video dimensions exceed decoder bound"));
    }
    Ok(Video {
        index,
        time_base,
        decoder,
        rotation,
    })
}

fn thumbnail(
    input: &mut ffmpeg::format::context::Input,
    request: &Request,
    seek_to_sample: bool,
    steps: &mut Range<u32>,
) -> io::Result<Option<Frame>> {
    let Video {
        index,
        time_base,
        mut decoder,
        rotation,
    } = open_video(input, 1)?;
    // Every request is independently seekable and cacheable. Sample between 10% and 85%
    // of the duration, counted from the container's start time.
    let duration = input.duration().max(0);
    let fraction = 10 + i64::from(request.frame) * 15;
    let offset = duration.saturating_mul(fraction) / 100;
    let target = native::start_time(input).saturating_add(offset);
    let mut needs_keyframe = seek_to_sample && offset > 0;
    if needs_keyframe {
        if input.seek(target, ..target).is_err() {
            return Ok(None);
        }
        decoder.flush();
    }
    let target_timestamp = if time_base.numerator() > 0 && time_base.denominator() > 0 {
        i64::try_from(
            i128::from(target) * i128::from(time_base.denominator())
                / (1_000_000 * i128::from(time_base.numerator())),
        )
        .map_err(|_| io::Error::other("Video timestamp exceeds supported range"))?
    } else {
        0
    };
    let mut decoded = ffmpeg::frame::Video::empty();
    // The latest frame before the target, kept by swapping buffers rather than copying.
    let mut earlier = ffmpeg::frame::Video::empty();
    let mut has_earlier = false;
    let mut ended = false;
    for _ in steps {
        if !ended {
            let mut packet = ffmpeg::Packet::empty();
            match packet.read(input) {
                Ok(()) => {
                    if packet.stream() != index {
                        continue;
                    }
                    if needs_keyframe && !packet.is_key() {
                        return Ok(None);
                    }
                    needs_keyframe = false;
                    decoder.send_packet(&packet).map_err(io::Error::other)?;
                }
                Err(ffmpeg::Error::Eof) => {
                    // Signal end of input once; the decoder then drains its frames.
                    decoder.send_eof().map_err(io::Error::other)?;
                    ended = true;
                }
                Err(error) => return Err(io::Error::other(error)),
            }
        }
        while decoder.receive_frame(&mut decoded).is_ok() {
            if decoded
                .timestamp()
                .is_some_and(|timestamp| timestamp < target_timestamp)
            {
                std::mem::swap(&mut decoded, &mut earlier);
                has_earlier = true;
                continue;
            }
            return thumbnail_pixels(&decoded, request, rotation).map(Some);
        }
        if ended {
            break;
        }
    }
    // A header can overstate the decodable content (incomplete downloads), and sparse
    // keyframes can exhaust the packet budget: show the latest frame decoded instead.
    if has_earlier {
        return thumbnail_pixels(&earlier, request, rotation).map(Some);
    }
    if needs_keyframe {
        return Ok(None);
    }
    Err(no_thumbnail_frame())
}

fn no_thumbnail_frame() -> io::Error {
    io::Error::other("No representative frame within decode budget")
}
fn thumbnail_pixels(
    decoded: &ffmpeg::frame::Video,
    request: &Request,
    rotation: i32,
) -> io::Result<Frame> {
    let pixels = pixels(decoded, request.width, request.height, rotation)?;
    Ok(Frame {
        id: request.id,
        frame: request.frame,
        width: pixels.width,
        height: pixels.height,
        rgba: pixels.rgba,
    })
}

pub(crate) use crate::colour::Pixels;

/// `decoded` as oriented sRGB RGBA within the bounds, through a scaler of its own.
fn pixels(
    decoded: &ffmpeg::frame::Video,
    bound_width: u32,
    bound_height: u32,
    rotation: i32,
) -> io::Result<Pixels> {
    Converter::default().pixels(decoded, bound_width, bound_height, rotation)
}

/// What a scaler was made for: the source format and size, the output size and the colour
/// conversion.
type ScalerKey = (ffmpeg::format::Pixel, u32, u32, u32, u32, ColourDetails);

/// The scaler of the latest frame's format, size and colour, with its output frame: playback
/// converts every frame of a stream through one, and makes another only when they change.
pub(crate) struct Converter {
    scaler: Option<(ScalerKey, native::Scaler)>,
    resized: ffmpeg::frame::Video,
    threads: usize,
}

impl Default for Converter {
    /// A converter on one thread, for a thumbnail.
    fn default() -> Self {
        Self::with_threads(1)
    }
}

impl Converter {
    /// A converter whose scaler converts bands of rows on `threads` threads.
    pub(crate) fn with_threads(threads: usize) -> Self {
        Self {
            scaler: None,
            resized: ffmpeg::frame::Video::empty(),
            threads,
        }
    }

    /// `decoded` as oriented sRGB RGBA fitted within `bound_width` x `bound_height` after
    /// `rotation`, never enlarged. Its colour is checked for every frame.
    pub(crate) fn pixels(
        &mut self,
        decoded: &ffmpeg::frame::Video,
        bound_width: u32,
        bound_height: u32,
        rotation: i32,
    ) -> io::Result<Pixels> {
        if decoded.width() == 0
            || decoded.height() == 0
            || u64::from(decoded.width()) * u64::from(decoded.height()) > 32 * 1024 * 1024
        {
            return Err(io::Error::other("Decoded video dimensions exceed bound"));
        }
        let bounds = OutputBounds {
            width: bound_width,
            height: bound_height,
        };
        let (width, height) = fit(
            decoded.width(),
            decoded.height(),
            bounds,
            rotation == 90 || rotation == 270,
        )?;
        let details = native::colour_details(decoded)?;
        let key = (
            decoded.format(),
            decoded.width(),
            decoded.height(),
            width,
            height,
            details,
        );
        let mut scaling = match self.scaler.take() {
            Some((cached, scaling)) if cached == key => scaling,
            _ => {
                self.resized =
                    ffmpeg::frame::Video::new(ffmpeg::format::Pixel::RGBA, width, height);
                native::Scaler::new(decoded, width, height, details, self.threads)?
            }
        };
        let scaled = scaling.run(decoded, &mut self.resized);
        self.scaler = Some((key, scaling));
        scaled?;
        // The scaler's alpha is kept: the frames are straight-alpha RGBA.
        orient(
            self.resized.data(0),
            self.resized.stride(0),
            width,
            height,
            rotation,
            details.transfer_709,
            Alpha::Source,
        )
    }
}

#[cfg(test)]
mod converter_tests {
    use super::*;
    use ffmpeg::util::color::{Primaries, Range, Space, TransferCharacteristic};

    /// A flat BT.709 YUV 4:4:4 picture of luma 16 and neutral chroma: black in the limited
    /// range, dark grey in the full range.
    fn flat(edge: u32, range: Range) -> ffmpeg::frame::Video {
        let mut frame = ffmpeg::frame::Video::new(ffmpeg::format::Pixel::YUV444P, edge, edge);
        for (plane, value) in [(0, 16), (1, 128), (2, 128)] {
            frame.data_mut(plane).fill(value);
        }
        frame.set_color_primaries(Primaries::BT709);
        frame.set_color_transfer_characteristic(TransferCharacteristic::BT709);
        frame.set_color_space(Space::BT709);
        frame.set_color_range(range);
        frame
    }

    #[test]
    fn playback_keeps_its_scaler_until_the_picture_or_its_colour_changes() {
        ffmpeg::init().unwrap();
        let mut converter = Converter::default();
        let black = converter.pixels(&flat(16, Range::MPEG), 64, 64, 0).unwrap();
        assert_eq!((black.width, black.height), (16, 16));
        assert!(black.rgba[0] <= 2, "{:?}", &black.rgba[..4]);
        let resized = converter.resized.data(0).as_ptr();
        // The same picture again goes through the same scaler and output frame.
        converter.pixels(&flat(16, Range::MPEG), 64, 64, 0).unwrap();
        assert_eq!(converter.resized.data(0).as_ptr(), resized);
        // Only the range changes: the new range applies to this frame.
        let grey = converter.pixels(&flat(16, Range::JPEG), 64, 64, 0).unwrap();
        assert!(grey.rgba[0] >= 16, "{:?}", &grey.rgba[..4]);
        // A new size and a quarter turn get a scaler of their own.
        let turned = converter.pixels(&flat(32, Range::MPEG), 8, 16, 90).unwrap();
        assert_eq!((turned.width, turned.height), (8, 8));
        // Colour is still checked for each frame.
        let mut wide = flat(16, Range::MPEG);
        wide.set_color_primaries(Primaries::BT2020);
        let refused = converter
            .pixels(&wide, 64, 64, 0)
            .err()
            .map(|error| error.kind());
        assert_eq!(refused, Some(io::ErrorKind::Unsupported));
    }

    /// A playing video's scaler converts bands of rows on several threads; the picture must
    /// be the one a single thread makes, also when shrunk to an odd size.
    #[test]
    fn a_picture_converted_on_several_threads_is_the_one_converted_on_one() {
        ffmpeg::init().unwrap();
        let mut source = flat(96, Range::MPEG);
        for plane in 0..3 {
            let stride = source.stride(plane);
            for (row, line) in source
                .data_mut(plane)
                .chunks_mut(stride)
                .take(96)
                .enumerate()
            {
                for (column, value) in line[..96].iter_mut().enumerate() {
                    *value = (16 + (row * 7 + column * (plane + 3)) % 220) as u8;
                }
            }
        }
        let single = Converter::with_threads(1)
            .pixels(&source, 83, 61, 0)
            .unwrap();
        let several = Converter::with_threads(4)
            .pixels(&source, 83, 61, 0)
            .unwrap();
        assert_eq!((single.width, single.height), (61, 61));
        assert_eq!((several.width, several.height), (61, 61));
        assert!(single.rgba == several.rgba, "the threaded picture differs");
    }

    /// The bundled FFmpeg is built with its platform's threads, so a playing video decodes and
    /// scales on several; a runtime built without them would decode on one.
    #[test]
    fn the_runtime_is_built_with_threads() {
        // SAFETY: a static NUL-terminated string owned by libavcodec.
        let configuration = unsafe {
            std::ffi::CStr::from_ptr(ffmpeg::ffi::avcodec_configuration())
                .to_string_lossy()
                .into_owned()
        };
        let threads = if cfg!(windows) {
            "--enable-w32threads"
        } else {
            "--enable-pthreads"
        };
        assert!(configuration.contains(threads), "{configuration}");
    }
}
