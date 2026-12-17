//! The video stream: one source reader that selects only the first video stream, decodes it
//! (in software, or through DXVA for playback when a GPU device is given) to a YCbCr layout this
//! helper converts itself, and drops frames before a seek target.
use super::{
    convert::{self, Format, Layout, Matrix},
    failure,
    gpu::{self, Gpu},
    probe::Probe,
    remote::Reads,
    source_reader,
};
use crate::{
    decode_budget::DecodeBudget,
    media::{
        Codec, Frame, Metadata, NoDecoder, OutputBounds, PresentationTimes, Tried, output_length,
    },
};
use std::io;
use windows::{
    Win32::{
        Foundation::S_OK,
        Media::MediaFoundation::{
            CODECAPI_AVDecNumWorkerThreads, ICodecAPI, IMF2DBuffer2, IMFActivate, IMFDXGIBuffer,
            IMFMediaBuffer, IMFMediaType, IMFSample, IMFSourceReader, IMFSourceReaderEx,
            MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE,
            MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION,
            MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES, MF_MT_VIDEO_ROTATION,
            MF_MT_YUV_MATRIX, MF_PD_DURATION, MF_SOURCE_READER_ALL_STREAMS,
            MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READER_MEDIASOURCE,
            MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_ENDOFSTREAM,
            MF_SOURCE_READERF_ERROR, MF2DBuffer_LockFlags_Read, MFCreateMediaType,
            MFGetStrideForBitmapInfoHeader, MFMediaType_Video, MFNominalRange_0_255,
            MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_LOCALMFT,
            MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT, MFT_REGISTER_TYPE_INFO, MFTEnumEx,
            MFVideoArea, MFVideoFormat_I420, MFVideoFormat_MPEG2, MFVideoFormat_NV12,
            MFVideoFormat_P010, MFVideoFormat_YUY2, MFVideoFormat_YV12, MFVideoPrimaries_BT2020,
            MFVideoTransFunc_2084, MFVideoTransFunc_HLG, MFVideoTransFunc_sRGB,
            MFVideoTransferMatrix_BT601, MFVideoTransferMatrix_BT709,
        },
        System::{
            Com::{
                CoTaskMemFree,
                StructuredStorage::{PROPVARIANT, PropVariantClear},
            },
            Variant::{VARIANT, VT_I8, VT_UI8},
        },
    },
    core::{GUID, Interface},
};

const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const MEDIA_SOURCE: u32 = MF_SOURCE_READER_MEDIASOURCE.0 as u32;
/// Decoder outputs this helper converts, in order of preference.
const OUTPUTS: [(GUID, Layout); 5] = [
    (MFVideoFormat_NV12, Layout::Nv12),
    (MFVideoFormat_P010, Layout::P010),
    (MFVideoFormat_YUY2, Layout::Yuy2),
    (MFVideoFormat_I420, Layout::I420),
    (MFVideoFormat_YV12, Layout::Yv12),
];
/// A thumbnail reads at most this many samples, preroll included.
const BUDGET: usize = 4096;

/// What a reader decodes for.
#[derive(Clone, Copy)]
pub(super) enum Purpose<'a> {
    /// One picture, in software, with the worker threads the decoder chooses: a thumbnail has
    /// a deadline, not a frame rate to keep up with at the least processor time.
    Thumbnail,
    /// Playback, through DXVA on the device when one is given, else in software; the decoder
    /// gets `worker_threads` threads. The helper opens playback over its probe instead
    /// (`open_probed`); tests open readers directly.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the helper opens probed sources")
    )]
    Playback(Option<&'a Gpu>),
}

pub(super) struct VideoReader {
    reader: IMFSourceReader,
    layout: Layout,
    rotation: u32,
    format: Format,
    output: (u32, u32),
    /// Tables and scratch rows kept from frame to frame.
    converter: convert::Converter,
    /// Container duration in 100 ns units, when known.
    duration: Option<u64>,
    /// Frames before this time (100 ns units) are preroll.
    minimum: i64,
    /// The latest preroll sample since the last seek (a reference, not a copy): shown at the
    /// target when the stream ends before it.
    held: Option<IMFSample>,
    /// A frame was returned since the last seek. Preroll that follows it (timestamps that run
    /// backwards) is dropped, not held: the end of the stream must not show it after the
    /// frames already played.
    shown: bool,
    times: PresentationTimes,
    ended: bool,
    /// The capture's reads, kept while a reader that decodes through DXVA has returned no
    /// frame: until then a failure reopens it in software (`next`). Like the reader, it
    /// belongs to the Media Foundation decoder thread; its reads go to the pipe thread.
    fallback: Option<Reads>,
    /// Reads that fail before reaching Media Foundation, as a decoder that cannot be made does.
    #[cfg(test)]
    failing_reads: u32,
}

impl VideoReader {
    /// A reader for `purpose`. Playback decodes through DXVA on its device when it can, else
    /// in software: a failure to open with the device is retried without it, and so is a
    /// failure before the first frame.
    pub(super) fn open(
        reads: &Reads,
        output: OutputBounds,
        purpose: Purpose<'_>,
    ) -> io::Result<Self> {
        let Purpose::Playback(gpu) = purpose else {
            return Self::open_with(reads, None, output, None, false);
        };
        Self::open_playback(reads, output, gpu)
    }

    /// A playback reader after `probe`: through DXVA on `gpu` when one is given, else in
    /// software with the probe's own reader.
    pub(super) fn open_probed(
        reads: &Reads,
        probe: Probe,
        output: OutputBounds,
        gpu: Option<&Gpu>,
    ) -> io::Result<Self> {
        if gpu.is_none() {
            return Self::open_with(reads, Some(probe.into_reader()), output, None, true);
        }
        // The probe's media source is shut down before the device's reader opens its own.
        drop(probe);
        Self::open_playback(reads, output, gpu)
    }

    fn open_playback(reads: &Reads, output: OutputBounds, gpu: Option<&Gpu>) -> io::Result<Self> {
        let on_gpu = gpu.and_then(|gpu| Self::open_with(reads, None, output, Some(gpu), true).ok());
        if let Some(mut opened) = on_gpu {
            opened.fallback = Some(reads.clone());
            return Ok(opened);
        }
        Self::open_with(reads, None, output, None, true)
    }

    /// A reader through `gpu` or in software (`opened`, when given, is one in software); for
    /// `playback`, the decoder's worker threads are limited (`limit_threads`).
    fn open_with(
        reads: &Reads,
        opened: Option<IMFSourceReader>,
        output: OutputBounds,
        gpu: Option<&Gpu>,
        playback: bool,
    ) -> io::Result<Self> {
        output_length(output.width, output.height)?;
        let reader = match opened {
            Some(reader) => reader,
            None => source_reader(reads, gpu)?,
        };
        // SAFETY: every call below uses the live reader on its owning thread.
        unsafe {
            reader.SetStreamSelection(ALL, false).map_err(failure)?;
            if reader.SetStreamSelection(VIDEO, true).is_err() {
                // Playback and thumbnails need a video stream.
                return Err(NoDecoder {
                    codec: Codec::Unknown,
                    tried: Tried::MEDIA_FOUNDATION,
                }
                .into());
            }
            let native = reader.GetNativeMediaType(VIDEO, 0).map_err(failure)?;
            let subtype = native.GetGUID(&MF_MT_SUBTYPE).map_err(failure)?;
            displayable(&native)?;
            let layout = choose_output(&reader, &subtype)?;
            let rotation = upright(native.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0))?;
            let current = reader.GetCurrentMediaType(VIDEO).map_err(failure)?;
            displayable(&current)?;
            let format = format(&current, &native, layout, rotation)?;
            if playback {
                let rate = native.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0);
                let parallelism = std::thread::available_parallelism().map_or(1, usize::from);
                limit_threads(
                    &reader,
                    worker_threads(
                        format.width,
                        format.height,
                        (rate >> 32, rate & u64::from(u32::MAX)),
                        parallelism,
                    ),
                );
            }
            Ok(Self {
                duration: duration(&reader),
                reader,
                layout,
                rotation,
                format,
                output: (output.width, output.height),
                converter: convert::Converter::default(),
                minimum: 0,
                held: None,
                shown: false,
                times: PresentationTimes::default(),
                ended: false,
                fallback: None,
                #[cfg(test)]
                failing_reads: 0,
            })
        }
    }

    pub(super) fn metadata(&self) -> Metadata {
        let (width, height) = if matches!(self.rotation, 90 | 270) {
            (self.format.height, self.format.width)
        } else {
            (self.format.width, self.format.height)
        };
        Metadata {
            duration_micros: self.duration.map(|duration| duration / 10),
            width,
            height,
        }
    }

    /// The next frame at or after the last seek target, or, when the stream ends before one, the
    /// last frame before it at the target's time (a seek to the end shows the last frame). Times
    /// stay nondecreasing until the next seek: a frame whose timestamp runs backwards keeps the
    /// previous frame's time.
    /// `spare` is an allocation for the frame's pixels.
    ///
    /// DXVA makes its decoder and surfaces at the first read, so a profile, picture size or
    /// memory the device cannot decode, or a driver the image policy refuses, fails only there,
    /// after `open` succeeded. Until a reader on the device has returned its first frame, a
    /// failure reopens it once in software, at the same seek target, and decodes again.
    pub(super) fn next(&mut self, spare: Vec<u8>) -> io::Result<Option<Frame>> {
        let decoded = self.next_decoded(spare);
        let Some(reads) = self.fallback.take() else {
            return decoded;
        };
        if decoded.is_ok() {
            return decoded;
        }
        let output = OutputBounds {
            width: self.output.0,
            height: self.output.1,
        };
        let mut software = Self::open_with(&reads, None, output, None, true)?;
        if self.minimum > 0 {
            seek(&software.reader, self.minimum)?;
            software.minimum = self.minimum;
        }
        // A fresh reader's presentation times equal those of one that has shown no frame.
        *self = software;
        self.next_decoded(Vec::new())
    }

    fn next_decoded(&mut self, spare: Vec<u8>) -> io::Result<Option<Frame>> {
        // Decoded frames and reads, not samples: a seek far into a long group of pictures
        // decodes every frame from the key frame before the target within one pull, as in the
        // other families. Media Foundation demuxes on its own, so its bytes are not counted.
        let mut budget = DecodeBudget::video();
        loop {
            let Some((sample, time)) = self.read(&mut budget)? else {
                return match self.held.take() {
                    Some(sample) => self.timed(&sample, self.minimum, spare).map(Some),
                    None => Ok(None),
                };
            };
            if time >= self.minimum {
                self.held = None;
                self.shown = true;
                return self.timed(&sample, time, spare).map(Some);
            }
            if !self.shown {
                self.held = Some(sample);
            }
            budget.skip()?;
        }
    }

    /// Convert the frames from the next one on within `bounds`. Decoded samples wait
    /// unconverted (`held` too), so none is repeated or skipped, and none comes at the old size.
    pub(super) fn resize(&mut self, bounds: OutputBounds) -> io::Result<()> {
        output_length(bounds.width, bounds.height)?;
        self.output = (bounds.width, bounds.height);
        Ok(())
    }

    pub(super) fn seek(&mut self, position_micros: u64) -> io::Result<()> {
        let target = i64::try_from(position_micros)
            .ok()
            .and_then(|micros| micros.checked_mul(10))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Video seek exceeds timestamp range",
                )
            })?;
        seek(&self.reader, target)?;
        self.minimum = target;
        self.held = None;
        self.shown = false;
        self.times.seek();
        self.ended = false;
        Ok(())
    }

    /// The first frame at or after 10% to 85% of the duration, or the latest earlier frame when
    /// none decodes there (a header that overstates a partial download).
    pub(super) fn thumbnail(&mut self, sample: u8) -> io::Result<Frame> {
        let duration = self
            .duration
            .and_then(|duration| i64::try_from(duration).ok())
            .unwrap_or(0);
        let target = duration.saturating_mul(10 + i64::from(sample) * 15) / 100;
        if target > 0 {
            seek(&self.reader, target)?;
        }
        let mut earlier = None;
        let mut budget = DecodeBudget::video();
        for _ in 0..BUDGET {
            match self.read(&mut budget)? {
                None => break,
                Some((sample, time)) if time < target => earlier = Some((sample, time)),
                Some((sample, time)) => return self.frame(&sample, time, Vec::new()),
            }
        }
        match earlier {
            Some((sample, time)) => self.frame(&sample, time, Vec::new()),
            None => Err(io::Error::other(
                "No representative frame within decode budget",
            )),
        }
    }

    /// The next decoded sample and its time, or `None` at the end of the stream. Each read,
    /// stream ticks included, is a step of `budget`.
    fn read(&mut self, budget: &mut DecodeBudget) -> io::Result<Option<(IMFSample, i64)>> {
        if self.ended {
            return Ok(None);
        }
        #[cfg(test)]
        if self.failing_reads > 0 {
            self.failing_reads -= 1;
            return Err(io::Error::other("Test decoder failure"));
        }
        loop {
            budget.step()?;
            let (mut flags, mut time, mut sample) = (0u32, 0i64, None);
            // SAFETY: valid output pointers for one synchronous read on the owning thread.
            unsafe {
                self.reader.ReadSample(
                    VIDEO,
                    0,
                    None,
                    Some(&raw mut flags),
                    Some(&raw mut time),
                    Some(&raw mut sample),
                )
            }
            .map_err(failure)?;
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                return Err(io::Error::other("Media Foundation reported a stream error"));
            }
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                self.reload()?;
            }
            if let Some(sample) = sample {
                return Ok(Some((sample, time)));
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                self.ended = true;
                return Ok(None);
            }
            // A stream tick: a gap without a sample.
        }
    }

    /// `sample` as output at `time` (100 ns units), in the nondecreasing playback order.
    fn timed(&mut self, sample: &IMFSample, time: i64, spare: Vec<u8>) -> io::Result<Frame> {
        let mut frame = self.frame(sample, time, spare)?;
        frame.presentation_micros = self.times.next(frame.presentation_micros);
        Ok(frame)
    }

    /// The decoder changed its output (a new picture size mid-stream). A held sample has the
    /// earlier format, so it goes.
    fn reload(&mut self) -> io::Result<()> {
        self.held = None;
        // SAFETY: the live reader on its owning thread.
        unsafe {
            let current = self.reader.GetCurrentMediaType(VIDEO).map_err(failure)?;
            let native = self.reader.GetNativeMediaType(VIDEO, 0).map_err(failure)?;
            displayable(&current)?;
            self.format = format(&current, &native, self.layout, self.rotation)?;
        }
        Ok(())
    }

    /// `sample` converted into `rgba`, whose allocation is reused when it has the frame's length.
    fn frame(&mut self, sample: &IMFSample, time: i64, mut rgba: Vec<u8>) -> io::Result<Frame> {
        // SAFETY: the sample is live; its contiguous buffer is locked only for this conversion and
        // the slice is dropped before the unlock.
        let (width, height) = unsafe {
            let buffer = sample.ConvertToContiguousBuffer().map_err(failure)?;
            if let Some(converted) = self.convert_surface(&buffer, &mut rgba) {
                converted?
            } else {
                self.convert_locked(&buffer, &mut rgba)?
            }
        };
        Ok(Frame {
            presentation_micros: time.max(0) / 10,
            width,
            height,
            rgba,
        })
    }

    /// A picture decoded on the GPU, converted where its read-back copy is mapped: at the
    /// mapping's pitch, with the chroma plane after as many rows as the texture is high. Locking
    /// it as one contiguous buffer would copy it once more. `None` when `buffer` is no GPU surface
    /// of a two-plane layout, or its mapping does not hold the frame.
    ///
    /// # Safety
    /// `buffer` is live and used only on this thread.
    unsafe fn convert_surface(
        &mut self,
        buffer: &IMFMediaBuffer,
        rgba: &mut Vec<u8>,
    ) -> Option<io::Result<(u32, u32)>> {
        if !matches!(self.format.layout, Layout::Nv12 | Layout::P010) {
            return None;
        }
        // SAFETY: the caller's live buffer, on this thread.
        let rows = unsafe { gpu::texture_rows(&buffer.cast::<IMFDXGIBuffer>().ok()?) }?;
        let surface = buffer.cast::<IMF2DBuffer2>().ok()?;
        let (mut first, mut pitch, mut start, mut length) =
            (std::ptr::null_mut(), 0i32, std::ptr::null_mut(), 0u32);
        // SAFETY: valid output pointers; the mapping stays valid until `Unlock2D`, and the slice
        // made from it is dropped before that.
        unsafe {
            surface
                .Lock2DSize(
                    MF2DBuffer_LockFlags_Read,
                    &raw mut first,
                    &raw mut pitch,
                    &raw mut start,
                    &raw mut length,
                )
                .ok()?;
            let converted = u32::try_from(pitch)
                .ok()
                .filter(|&pitch| pitch > 0 && first == start && !start.is_null())
                .and_then(|pitch| {
                    let format = Format {
                        rows,
                        stride: pitch,
                        ..self.format
                    };
                    format.fits(length as usize).then(|| {
                        self.converter.convert_into(
                            std::slice::from_raw_parts(start, length as usize),
                            &format,
                            self.output,
                            rgba,
                        )
                    })
                });
            let _ = surface.Unlock2D();
            converted
        }
    }

    /// `buffer` locked as one contiguous buffer and converted.
    ///
    /// # Safety
    /// `buffer` is live and used only on this thread.
    unsafe fn convert_locked(
        &mut self,
        buffer: &IMFMediaBuffer,
        rgba: &mut Vec<u8>,
    ) -> io::Result<(u32, u32)> {
        // SAFETY: the buffer is locked only for this conversion and the slice is dropped before
        // the unlock.
        unsafe {
            let mut data = std::ptr::null_mut();
            let mut length = 0u32;
            buffer
                .Lock(&mut data, None, Some(&raw mut length))
                .map_err(failure)?;
            let converted = if data.is_null() {
                Err(io::Error::other("Decoded video buffer is empty"))
            } else {
                self.converter.convert_into(
                    std::slice::from_raw_parts(data, length as usize),
                    &self.format,
                    self.output,
                    rgba,
                )
            };
            let _ = buffer.Unlock();
            converted
        }
    }
}

/// Pictures a second one decoder worker thread is given: 1080p at 60 frames a second.
const PIXELS_PER_THREAD: u64 = 1920 * 1080 * 60;
/// Decoder worker threads at the least, so a busy core does not stall the picture.
const MIN_THREADS: u64 = 2;
/// The frame rate assumed for a stream that states none.
const DEFAULT_RATE: (u64, u64) = (60, 1);

/// Worker threads for a decoder of `width` x `height` pictures at `rate` (frames per second as
/// a numerator and denominator): one per 1080p60 of pictures, at least `MIN_THREADS` and at
/// most `parallelism`.
fn worker_threads(width: u32, height: u32, rate: (u64, u64), parallelism: usize) -> i32 {
    let (frames, seconds) = if rate.0 == 0 || rate.1 == 0 {
        DEFAULT_RATE
    } else {
        rate
    };
    let pixels = (u64::from(width) * u64::from(height)).saturating_mul(frames) / seconds;
    let threads = pixels
        .div_ceil(PIXELS_PER_THREAD)
        .max(MIN_THREADS)
        .min(parallelism.max(1) as u64);
    i32::try_from(threads).unwrap_or(i32::MAX)
}

/// Give the decoder `threads` worker threads. Left to choose, Media Foundation's software H.264
/// decoder ran about twelve threads more and cost 1.4 to 2.1 times the processor time per frame
/// of two (docs/verification/2026-12-04-video-playback-speed.md). A decoder without the
/// setting keeps its own; the call precedes the first read, before the decoder starts its
/// threads. Playback only: a thumbnail decodes one picture against a deadline, so its decoder
/// keeps the threads it chooses.
fn limit_threads(reader: &IMFSourceReader, threads: i32) {
    // SAFETY: the live reader on its owning thread; the transform and the codec interface are
    // counted references released at the end of the block.
    unsafe {
        let Ok(reader) = reader.cast::<IMFSourceReaderEx>() else {
            return;
        };
        let mut transform = None;
        if reader
            .GetTransformForStream(VIDEO, 0, None, &mut transform)
            .is_err()
        {
            return;
        }
        if let Some(codec) = transform.and_then(|transform| transform.cast::<ICodecAPI>().ok()) {
            set_worker_threads(&codec, threads);
        }
    }
}

/// Set the decoder's worker threads when it supports the setting. `IsSupported` answers S_FALSE
/// for a setting the decoder lacks, which the projection's `Result` counts as success, so only
/// S_OK means supported.
fn set_worker_threads(codec: &ICodecAPI, threads: i32) {
    // SAFETY: a live codec interface on the decoder's owning thread; the GUID and the variant
    // outlive the calls.
    unsafe {
        let supported = (Interface::vtable(codec).IsSupported)(
            Interface::as_raw(codec),
            &CODECAPI_AVDecNumWorkerThreads,
        );
        if supported == S_OK {
            let _ = codec.SetValue(&CODECAPI_AVDecNumWorkerThreads, &VARIANT::from(threads));
        }
    }
}

/// Ask the decoder for each layout this helper converts. When none is accepted, tell a missing
/// decoder (none registered for the subtype) from a decoder that cannot produce these layouts.
fn choose_output(reader: &IMFSourceReader, subtype: &GUID) -> io::Result<Layout> {
    for (output, layout) in OUTPUTS {
        // SAFETY: a new media type owned here and the live reader on its owning thread.
        let accepted = unsafe {
            let wanted = MFCreateMediaType().map_err(failure)?;
            wanted
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(failure)?;
            wanted.SetGUID(&MF_MT_SUBTYPE, &output).map_err(failure)?;
            reader.SetCurrentMediaType(VIDEO, None, &wanted).is_ok()
        };
        if accepted {
            return Ok(layout);
        }
    }
    if !decoder_registered(subtype)? {
        return Err(NoDecoder {
            codec: codec(subtype),
            tried: Tried::MEDIA_FOUNDATION,
        }
        .into());
    }
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "The Windows video decoder produces no picture format this viewer converts",
    ))
}

/// Whether Media Foundation can decode `subtype`: a layout this helper converts itself, or one
/// a decoder is registered for.
pub(super) fn decodable(subtype: &GUID) -> io::Result<bool> {
    if OUTPUTS.iter().any(|(output, _)| output == subtype) {
        return Ok(true);
    }
    decoder_registered(subtype)
}

/// Whether any software decoder (local, system or Store) is registered for `subtype`.
fn decoder_registered(subtype: &GUID) -> io::Result<bool> {
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: *subtype,
    };
    let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: valid input and output pointers. Every returned activation object is released and
    // the array is freed with the COM allocator, as MFTEnumEx requires.
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_DECODER,
            MFT_ENUM_FLAG_SYNCMFT
                | MFT_ENUM_FLAG_ASYNCMFT
                | MFT_ENUM_FLAG_LOCALMFT
                | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&raw const input),
            None,
            &mut activates,
            &mut count,
        )
        .map_err(failure)?;
        if !activates.is_null() {
            for index in 0..count as usize {
                drop(std::ptr::read(activates.add(index)));
            }
            CoTaskMemFree(Some(activates.cast_const().cast()));
        }
    }
    Ok(count > 0)
}

/// The wire codec for a Media Foundation video subtype (FourCC-based GUIDs and MPEG-2).
pub(super) fn codec(subtype: &GUID) -> Codec {
    if *subtype == MFVideoFormat_MPEG2 {
        return Codec::Mpeg2;
    }
    let fourcc = subtype.data1.to_le_bytes();
    match &fourcc {
        b"H264" | b"h264" | b"AVC1" | b"avc1" => Codec::H264,
        b"HEVC" | b"H265" | b"hvc1" | b"hev1" => Codec::Hevc,
        b"AV01" | b"av01" => Codec::Av1,
        b"VP90" | b"vp09" => Codec::Vp9,
        b"VP80" | b"vp08" => Codec::Vp8,
        b"MP4V" | b"M4S2" | b"MP4S" | b"MP43" | b"MP42" | b"DIVX" | b"XVID" | b"mp4v" => {
            Codec::Mpeg4Part2
        }
        b"WMV1" | b"WMV2" | b"WMV3" | b"WVC1" | b"WMVA" => Codec::Vc1,
        b"MJPG" | b"mjpg" => Codec::MotionJpeg,
        b"H263" | b"h263" | b"s263" => Codec::H263,
        b"MPG1" => Codec::Mpeg1,
        b"apch" | b"apcn" | b"apcs" | b"apco" | b"ap4h" | b"ap4x" => Codec::ProRes,
        b"theo" | b"THEO" => Codec::Theora,
        _ => Codec::Unknown,
    }
}

/// Wide-gamut and HDR pictures wait for a reviewed tone mapper, as in the bundled profile.
fn displayable(media: &IMFMediaType) -> io::Result<()> {
    // SAFETY: a live media type; missing attributes read as their defaults.
    let (transfer, primaries, matrix) = unsafe {
        (
            media.GetUINT32(&MF_MT_TRANSFER_FUNCTION).unwrap_or(0),
            media.GetUINT32(&MF_MT_VIDEO_PRIMARIES).unwrap_or(0),
            media.GetUINT32(&MF_MT_YUV_MATRIX).unwrap_or(0),
        )
    };
    let hdr = [MFVideoTransFunc_2084.0, MFVideoTransFunc_HLG.0].contains(&(transfer as i32));
    // BT.2020 matrices (4, 5) and primaries, and SMPTE 240M (3), have no reviewed conversion.
    if hdr || primaries as i32 == MFVideoPrimaries_BT2020.0 || matches!(matrix, 3..=5) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Video color space requires unsupported gamut or HDR conversion",
        ));
    }
    Ok(())
}

/// Clockwise turn that shows the picture upright. Media Foundation states how far the stored
/// picture is turned counterclockwise (from the MP4 track matrix): a phone's portrait movie,
/// whose matrix turns it a quarter clockwise for display, reads 90. This turn undoes it.
fn upright(rotation: u32) -> io::Result<u32> {
    match rotation {
        0 | 90 | 180 | 270 => Ok(rotation),
        _ => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Unsupported video orientation",
        )),
    }
}

/// The decoder output's geometry and color, from the current type with the stream's own type
/// as fallback for color attributes the decoder leaves out.
fn format(
    current: &IMFMediaType,
    native: &IMFMediaType,
    layout: Layout,
    rotation: u32,
) -> io::Result<Format> {
    // SAFETY: live media types; missing attributes read as errors or defaults.
    unsafe {
        let size = current.GetUINT64(&MF_MT_FRAME_SIZE).map_err(failure)?;
        let (columns, rows) = ((size >> 32) as u32, size as u32);
        if columns == 0 || rows == 0 || u64::from(columns) * u64::from(rows) > 32 * 1024 * 1024 {
            return Err(io::Error::other("Video dimensions exceed decoder bound"));
        }
        let stride = match current.GetUINT32(&MF_MT_DEFAULT_STRIDE) {
            Ok(stride) => (stride as i32).unsigned_abs(),
            Err(_) => {
                let subtype = current.GetGUID(&MF_MT_SUBTYPE).map_err(failure)?;
                MFGetStrideForBitmapInfoHeader(subtype.data1, columns)
                    .map_err(failure)?
                    .unsigned_abs()
            }
        };
        let (mut left, mut top, mut width, mut height) = (0, 0, columns, rows);
        let mut area = [0u8; size_of::<MFVideoArea>()];
        let mut written = 0u32;
        if current
            .GetBlob(
                &MF_MT_MINIMUM_DISPLAY_APERTURE,
                &mut area,
                Some(&raw mut written),
            )
            .is_ok()
            && written as usize == area.len()
        {
            let area: MFVideoArea = std::ptr::read_unaligned(area.as_ptr().cast());
            let (x, y) = (area.OffsetX.value, area.OffsetY.value);
            let (cx, cy) = (area.Area.cx, area.Area.cy);
            if x >= 0 && y >= 0 && cx > 0 && cy > 0 {
                (left, top, width, height) = (x as u32, y as u32, cx as u32, cy as u32);
            }
        }
        let attribute = |key: &GUID| {
            current
                .GetUINT32(key)
                .or_else(|_| native.GetUINT32(key))
                .unwrap_or(0)
        };
        let matrix = match attribute(&MF_MT_YUV_MATRIX) as i32 {
            value if value == MFVideoTransferMatrix_BT709.0 => Matrix::Bt709,
            value if value == MFVideoTransferMatrix_BT601.0 => Matrix::Bt601,
            _ if height <= 576 => Matrix::Bt601,
            _ => Matrix::Bt709,
        };
        Ok(Format {
            layout,
            rows,
            stride,
            left,
            top,
            width,
            height,
            matrix,
            full_range: attribute(&MF_MT_VIDEO_NOMINAL_RANGE) as i32 == MFNominalRange_0_255.0,
            transfer_709: attribute(&MF_MT_TRANSFER_FUNCTION) as i32 != MFVideoTransFunc_sRGB.0,
            rotation,
        })
    }
}

/// The container duration in 100 ns units, when the source states one.
fn duration(reader: &IMFSourceReader) -> Option<u64> {
    // SAFETY: the live reader; the returned variant is cleared after its value is read.
    unsafe {
        let mut value = reader
            .GetPresentationAttribute(MEDIA_SOURCE, &MF_PD_DURATION)
            .ok()?;
        let duration = (value.Anonymous.Anonymous.vt == VT_UI8)
            .then(|| value.Anonymous.Anonymous.Anonymous.uhVal);
        let _ = PropVariantClear(&mut value);
        duration
    }
}

/// Reposition a reader to `target` (100 ns units). Media Foundation lands on a key frame at or
/// before it; the callers drop the preroll.
pub(super) fn seek(reader: &IMFSourceReader, target: i64) -> io::Result<()> {
    let mut position = PROPVARIANT::default();
    // SAFETY: writes the active union member of a zeroed variant, which needs no clearing.
    unsafe {
        (*position.Anonymous.Anonymous).vt = VT_I8;
        (*position.Anonymous.Anonymous).Anonymous.hVal = target.max(0);
        reader
            .SetCurrentPosition(&GUID::zeroed(), &position)
            .map_err(failure)
    }
}

#[cfg(test)]
#[path = "video_probe_tests.rs"]
mod probe_tests;

#[cfg(test)]
#[path = "video_reader_tests.rs"]
mod reader_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn fourcc(code: &[u8; 4]) -> GUID {
        GUID::from_values(
            u32::from_le_bytes(*code),
            0x0000,
            0x0010,
            [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
        )
    }

    #[test]
    fn video_subtypes_map_to_their_wire_codecs() {
        for (code, expected) in [
            (b"H264", Codec::H264),
            (b"HEVC", Codec::Hevc),
            (b"AV01", Codec::Av1),
            (b"VP90", Codec::Vp9),
            (b"WVC1", Codec::Vc1),
            (b"MP4V", Codec::Mpeg4Part2),
            (b"MJPG", Codec::MotionJpeg),
            (b"apcn", Codec::ProRes),
            (b"ZZZZ", Codec::Unknown),
        ] {
            assert_eq!(codec(&fourcc(code)), expected, "{code:?}");
        }
        assert_eq!(codec(&MFVideoFormat_MPEG2), Codec::Mpeg2);
    }

    #[test]
    fn a_decoder_gets_one_thread_per_1080p60_of_pictures() {
        assert_eq!(worker_threads(1920, 1080, (60, 1), 20), 2);
        assert_eq!(worker_threads(1920, 1080, (30_000, 1001), 20), 2);
        assert_eq!(worker_threads(3840, 2160, (30, 1), 20), 2);
        assert_eq!(worker_threads(3840, 2160, (60, 1), 20), 4);
        assert_eq!(worker_threads(7680, 4320, (60, 1), 20), 16);
        // A stream without a rate counts as 60 frames a second; few processors cap it.
        assert_eq!(worker_threads(3840, 2160, (0, 0), 20), 4);
        assert_eq!(worker_threads(7680, 4320, (60, 1), 4), 4);
        assert_eq!(worker_threads(1920, 1080, (60, 1), 1), 1);
    }

    #[test]
    fn only_quarter_turns_are_shown_upright() {
        assert_eq!(upright(0).unwrap(), 0);
        assert_eq!(upright(90).unwrap(), 90);
        assert_eq!(upright(270).unwrap(), 270);
        assert!(upright(45).is_err());
    }
}
