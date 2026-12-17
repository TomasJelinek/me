//! Audited native ownership and custom AVIO bridge. No protocol or secondary-file opens are allowed.
use crate::{
    ffi_guard::contained,
    media::{Codec, NoDecoder, Tried},
    playback_worker::MAX_PLAYBACK_THREADS,
};
use ffmpeg_next::{self as ffmpeg, ffi};
use midnight_thumbnail_sdk::ReadSeek;
use std::{
    ffi::{c_char, c_int, c_void},
    io::{self, SeekFrom},
    ptr,
};

struct Bridge<'a> {
    source: &'a mut dyn ReadSeek,
    length: u64,
}
/// Largest single brokered read.
const MAX_READ: usize = 256 * 1024;
unsafe extern "C" fn read(opaque: *mut c_void, buffer: *mut u8, length: c_int) -> c_int {
    if opaque.is_null() || buffer.is_null() || length <= 0 {
        return -22;
    }
    // avio_read hands a request larger than its 64 KiB buffer (a whole AVI chunk or
    // Matroska block) directly to this callback. A short count is valid for
    // read_packet and FFmpeg continues reading, so clamp instead of failing.
    let length = (length as usize).min(MAX_READ);
    contained(|| {
        // SAFETY: with_input retains Bridge and the decoder-owned writable AVIO buffer until
        // input drop. FFmpeg provides at least the requested length; `length` is clamped below it.
        let bridge = unsafe { &mut *opaque.cast::<Bridge<'_>>() };
        let buffer = unsafe { std::slice::from_raw_parts_mut(buffer, length) };
        match bridge.source.read(buffer) {
            Ok(0) => ffi::AVERROR_EOF,
            Ok(count) => count as c_int,
            Err(_) => -5,
        }
    })
    .unwrap_or(-5)
}
unsafe extern "C" fn seek(opaque: *mut c_void, offset: i64, whence: c_int) -> i64 {
    if opaque.is_null() {
        return -22;
    }
    contained(|| {
        // SAFETY: the exclusive callback borrows the live Bridge owned by with_input.
        let bridge = unsafe { &mut *opaque.cast::<Bridge<'_>>() };
        if whence == ffi::AVSEEK_SIZE {
            return bridge.length as i64;
        }
        let position = match whence & !ffi::AVSEEK_FORCE {
            0 if offset >= 0 => SeekFrom::Start(offset as u64),
            1 => SeekFrom::Current(offset),
            2 => SeekFrom::End(offset),
            _ => return -22,
        };
        match bridge.source.seek(position) {
            Ok(position) if position <= bridge.length => position as i64,
            _ => -5,
        }
    })
    .unwrap_or(-5)
}
unsafe extern "C" fn deny_open(
    _: *mut ffi::AVFormatContext,
    _: *mut *mut ffi::AVIOContext,
    _: *const c_char,
    _: c_int,
    _: *mut *mut ffi::AVDictionary,
) -> c_int {
    -13
}

struct IoGuard(*mut ffi::AVIOContext);
impl Drop for IoGuard {
    fn drop(&mut self) {
        // SAFETY: avio_alloc_context transferred the av_malloc buffer into this exclusively owned
        // context. FFmpeg may replace its buffer, so release the current buffer before the context.
        unsafe {
            ffi::av_free((*self.0).buffer.cast());
            ffi::avio_context_free(&mut self.0);
        }
    }
}
pub(super) fn with_input<T>(
    source: &mut dyn ReadSeek,
    length: u64,
    decode: impl FnOnce(&mut ffmpeg::format::context::Input) -> io::Result<T>,
) -> io::Result<T> {
    let mut bridge = Bridge { source, length };
    // SAFETY: each successful allocation is immediately given exactly one owner; failure paths
    // release only allocations they own. Bridge and IO outlive the format Input and all callbacks.
    unsafe {
        let buffer = ffi::av_malloc(64 * 1024).cast::<u8>();
        if buffer.is_null() {
            return Err(io::Error::other("AVIO allocation failed"));
        }
        let io = ffi::avio_alloc_context(
            buffer,
            64 * 1024,
            0,
            (&mut bridge as *mut Bridge<'_>).cast(),
            Some(read),
            None,
            Some(seek),
        );
        if io.is_null() {
            ffi::av_free(buffer.cast());
            return Err(io::Error::other("AVIO context allocation failed"));
        }
        let io = IoGuard(io);
        let mut context = ffi::avformat_alloc_context();
        if context.is_null() {
            return Err(io::Error::other("Format context allocation failed"));
        }
        (*context).pb = io.0;
        (*context).flags |= ffi::AVFMT_FLAG_CUSTOM_IO;
        (*context).io_open = Some(deny_open);
        (*context).probesize = 1024 * 1024;
        (*context).max_analyze_duration = 2_000_000;
        let mut options = ptr::null_mut();
        ffi::av_dict_set(
            &mut options,
            c"format_whitelist".as_ptr(),
            c"matroska,webm,avi,ogg,mov,mp4,m4a,3gp,3g2,mj2".as_ptr(),
            0,
        );
        ffi::av_dict_set(
            &mut options,
            c"codec_whitelist".as_ptr(),
            c"vp8,vp9,theora,ffv1,rawvideo,opus".as_ptr(),
            0,
        );
        ffi::av_dict_set(
            &mut options,
            c"protocol_whitelist".as_ptr(),
            c"".as_ptr(),
            0,
        );
        let opened = ffi::avformat_open_input(&mut context, ptr::null(), ptr::null(), &mut options);
        ffi::av_dict_free(&mut options);
        if opened < 0 {
            if !context.is_null() {
                ffi::avformat_free_context(context);
            }
            return Err(match ffmpeg::Error::from(opened) {
                // No bundled demuxer recognises the content; a platform decoder may.
                ffmpeg::Error::InvalidData => NoDecoder {
                    codec: Codec::Unknown,
                    tried: Tried::BUNDLED,
                }
                .into(),
                error => io::Error::other(error),
            });
        }
        let mut input = ffmpeg::format::context::Input::wrap(context);
        let info = ffi::avformat_find_stream_info(input.as_mut_ptr(), ptr::null_mut());
        if info < 0 {
            return Err(io::Error::other(ffmpeg::Error::from(info)));
        }
        decode(&mut input)
    }
}
/// Container start time in AV_TIME_BASE units; zero when the container leaves it unset.
pub(super) fn start_time(input: &ffmpeg::format::context::Input) -> i64 {
    // SAFETY: Input owns a live, opened format context for the duration of this borrow.
    let start = unsafe { (*input.as_ptr()).start_time };
    if start == ffi::AV_NOPTS_VALUE {
        0
    } else {
        start
    }
}

/// Seek the selected video, leaving the ordinary thumbnail/global seek path unchanged.
/// `absolute_micros` is in the container's AV_TIME_BASE timeline, including its start time.
pub(super) fn seek_video(
    input: &mut ffmpeg::format::context::Input,
    stream_index: usize,
    absolute_micros: i64,
) -> io::Result<()> {
    let index = c_int::try_from(stream_index).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Video stream index exceeds native range",
        )
    })?;
    let time_base = input
        .stream(stream_index)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Video stream index is unavailable",
            )
        })?
        .time_base();
    let target = crate::media::floor_ticks(
        absolute_micros,
        time_base.numerator(),
        time_base.denominator(),
    )?;
    // SAFETY: `input` exclusively owns a live opened context and the audited AVIO bridge for
    // this synchronous call. The selected stream exists and fits c_int; its positive time base
    // and all converted timestamps were checked before native mutation. min <= target == max
    // permits an earlier keyframe but never a later seek timestamp; decoding skips preroll.
    let result =
        unsafe { ffi::avformat_seek_file(input.as_mut_ptr(), index, i64::MIN, target, target, 0) };
    if result < 0 {
        return Err(io::Error::other(ffmpeg::Error::from(result)));
    }
    Ok(())
}

/// Bound the decoder of `context` and give it `threads` threads. Thumbnails and audio decode
/// on one thread, the host running independent helpers side by side; a playing video decodes
/// on several (`playback_worker::playback_threads`), its frames and the slices within them at
/// once.
pub(super) fn limit_decoder(context: &mut ffmpeg::codec::context::Context, threads: usize) {
    let threads = threads.clamp(1, MAX_PLAYBACK_THREADS);
    // SAFETY: the caller exclusively owns this unopened codec context.
    unsafe {
        let context = context.as_mut_ptr();
        (*context).thread_count = threads as c_int;
        (*context).thread_type = if threads > 1 {
            ffi::FF_THREAD_FRAME | ffi::FF_THREAD_SLICE
        } else {
            0
        };
        (*context).max_pixels = 32 * 1024 * 1024;
    }
}

/// A libswscale context for one source and output size and format, converting on `threads`
/// threads: each converts a band of the output's rows, so the picture is the same as on one.
pub(super) struct Scaler(*mut ffi::SwsContext);

impl Scaler {
    /// Bilinear scaling from `source`'s format and size to RGBA of `width` x `height`, with the
    /// coefficients and range of `details`.
    pub(super) fn new(
        source: &ffmpeg::frame::Video,
        width: u32,
        height: u32,
        details: ColourDetails,
        threads: usize,
    ) -> io::Result<Self> {
        let invalid = || io::Error::other("Video scaling setup failed");
        let dimension = |value: u32| c_int::try_from(value).map_err(|_| invalid());
        // SAFETY: allocation has no preconditions; a null result is refused below.
        let scaler = Self(unsafe { ffi::sws_alloc_context() });
        if scaler.0.is_null() {
            return Err(invalid());
        }
        // SAFETY: the context is live and exclusively owned; every field is a plain integer
        // that libswscale reads at initialization. The decoded frame is live for this call.
        let status = unsafe {
            let context = &mut *scaler.0;
            let frame = &*source.as_ptr();
            context.src_w = frame.width;
            context.src_h = frame.height;
            context.src_format = frame.format;
            context.dst_w = dimension(width)?;
            context.dst_h = dimension(height)?;
            context.dst_format = ffi::AVPixelFormat::AV_PIX_FMT_RGBA as c_int;
            context.flags = ffi::SwsFlags::SWS_BILINEAR as u32;
            context.threads = threads.clamp(1, MAX_PLAYBACK_THREADS) as c_int;
            ffi::sws_init_context(scaler.0, ptr::null_mut(), ptr::null_mut())
        };
        if status < 0 {
            return Err(invalid());
        }
        // SAFETY: the context was initialized above and is exclusively owned.
        set_colour_details(unsafe { &mut *scaler.0 }, details)?;
        Ok(scaler)
    }

    /// Convert `source` into `destination`, an allocated RGBA frame of the output size.
    pub(super) fn run(
        &mut self,
        source: &ffmpeg::frame::Video,
        destination: &mut ffmpeg::frame::Video,
    ) -> io::Result<()> {
        // SAFETY: both frames are live and match the sizes and formats the context was
        // initialized for (the caller keys the scaler on them); the destination's buffer is
        // allocated and exclusively borrowed.
        let status =
            unsafe { ffi::sws_scale_frame(self.0, destination.as_mut_ptr(), source.as_ptr()) };
        if status < 0 {
            return Err(io::Error::other(ffmpeg::Error::from(status)));
        }
        Ok(())
    }
}

impl Drop for Scaler {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the context is exclusively owned; sws_free_context frees and nulls it.
            unsafe { ffi::sws_free_context(&mut self.0) };
        }
    }
}

// SAFETY: the context is exclusively owned and only used through `&mut self`.
unsafe impl Send for Scaler {}

pub(super) fn rotation(stream: &ffmpeg::Stream<'_>) -> io::Result<i32> {
    // SAFETY: stream owns valid codec parameters. Copy exactly nine validated matrix integers;
    // read_unaligned avoids assuming side-data alignment before calling FFmpeg's matrix helper.
    unsafe {
        let parameters = (*stream.as_ptr()).codecpar;
        let side = ffi::av_packet_side_data_get(
            (*parameters).coded_side_data,
            (*parameters).nb_coded_side_data,
            ffi::AVPacketSideDataType::AV_PKT_DATA_DISPLAYMATRIX,
        );
        if !side.is_null() {
            if (*side).size != 36 || (*side).data.is_null() {
                return Err(io::Error::other("Invalid video display matrix"));
            }
            let matrix: [i32; 9] = ptr::read_unaligned((*side).data.cast());
            // The angle is read from the nine matrix integers once they are validated.
            return crate::orient::display_rotation(&matrix, |matrix| {
                ffi::av_display_rotation_get(matrix.as_ptr())
            });
        }
    }
    Ok(stream
        .metadata()
        .get("rotate")
        .and_then(|value| value.parse::<i32>().ok())
        .unwrap_or(0)
        .rem_euclid(360))
}

/// How libswscale converts a frame: the BT.601 or BT.709 coefficients and the range, and
/// whether the BT.709 camera transfer is decoded to sRGB afterwards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ColourDetails {
    bt601: bool,
    full_range: bool,
    pub(super) transfer_709: bool,
}

/// The conversion of `frame`, or why it is refused (wide gamut, HDR, an unknown matrix).
pub(super) fn colour_details(frame: &ffmpeg::frame::Video) -> io::Result<ColourDetails> {
    // SAFETY: the borrowed frame is live for this call.
    let frame = unsafe { &*frame.as_ptr() };
    let primaries = frame.color_primaries as i32;
    let transfer = frame.color_trc as i32;
    if !crate::colour::displayable(primaries, transfer) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Video color space requires unsupported gamut or HDR conversion",
        ));
    }
    let rgb = matches!(frame.format, value if value == ffi::AVPixelFormat::AV_PIX_FMT_RGB24 as i32
        || value == ffi::AVPixelFormat::AV_PIX_FMT_BGR24 as i32 || value == ffi::AVPixelFormat::AV_PIX_FMT_RGBA as i32
        || value == ffi::AVPixelFormat::AV_PIX_FMT_BGRA as i32 || value == ffi::AVPixelFormat::AV_PIX_FMT_ARGB as i32
        || value == ffi::AVPixelFormat::AV_PIX_FMT_ABGR as i32);
    let bt601 = match frame.colorspace as i32 {
        0 if rgb => false,
        1 => false,
        2 => frame.height <= 576,
        5 | 6 => true,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Unsupported video color matrix",
            ));
        }
    };
    Ok(ColourDetails {
        bt601,
        full_range: rgb || frame.color_range as i32 == 2,
        transfer_709: transfer != 13 && !(transfer == 2 && rgb),
    })
}

/// Give `scaling` the coefficients and range of `details`.
fn set_colour_details(scaling: &mut ffi::SwsContext, details: ColourDetails) -> io::Result<()> {
    // SAFETY: scaling is live and exclusively owned. Coefficient pointers are static FFmpeg
    // tables.
    let status = unsafe {
        let coefficients = ffi::sws_getCoefficients(if details.bt601 {
            ffi::SWS_CS_ITU601
        } else {
            ffi::SWS_CS_ITU709
        });
        ffi::sws_setColorspaceDetails(
            scaling,
            coefficients,
            i32::from(details.full_range),
            coefficients,
            1,
            0,
            1 << 16,
            1 << 16,
        )
    };
    if status < 0 {
        return Err(io::Error::other("Video color conversion failed"));
    }
    Ok(())
}
