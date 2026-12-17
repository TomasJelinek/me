//! What playback learns of the video before it decides where to decode it. A Direct3D device
//! costs its creation and its driver's load at every open, so a picture a processor decodes
//! easily decodes in software, and no device is created for it at all (`decodes_on_gpu`).
//!
//! The probe is the software reader itself: it opens the media source with DXVA disabled and
//! names the first video stream's subtype, picture size and frame rate. Media that decodes in
//! software goes on with that reader; only media that decodes on the GPU opens its source a
//! second time, with the device. (A source resolver could hand one media source to the reader
//! on the device, but its byte-stream method needs a `windows` feature this crate does not
//! enable, and a source reader that opened the source shuts it down when released.)
use super::{failure, remote::Reads, source_reader};
use crate::media::{Codec, NoDecoder, Tried};
use std::io;
use windows::{
    Win32::Media::MediaFoundation::{
        IMFSourceReader, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_SUBTYPE,
        MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    },
    core::GUID,
};

/// Pictures a second that decode in software: 1080p at 30 frames a second. Above it, or for a
/// codec whose software decoder is slow at any size, playback decodes on the GPU.
const SOFTWARE_PIXELS: u128 = 1920 * 1080 * 30;
/// The frame rate assumed for a stream that states none.
const UNKNOWN_RATE: (u64, u64) = (30, 1);

/// Whether playback of `codec` pictures of `width` x `height` at `rate` (frames per second as a
/// numerator and denominator; zero when unknown) decodes on the GPU: above 1080p30 of pictures,
/// and HEVC, VP9 and AV1 at any size.
pub(super) fn decodes_on_gpu(codec: Codec, width: u32, height: u32, rate: (u64, u64)) -> bool {
    if matches!(codec, Codec::Hevc | Codec::Vp9 | Codec::Av1) {
        return true;
    }
    let (frames, seconds) = if rate.0 == 0 || rate.1 == 0 {
        UNKNOWN_RATE
    } else {
        rate
    };
    u128::from(width) * u128::from(height) * u128::from(frames)
        > SOFTWARE_PIXELS * u128::from(seconds)
}

/// The first video stream of the media, and the software reader that found it.
pub(super) struct Probe {
    reader: IMFSourceReader,
    pub(super) subtype: GUID,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) rate: (u64, u64),
}

impl Probe {
    /// Open the media over `reads` in software and describe its first video stream. Data Media
    /// Foundation does not recognize, and media without video, are a missing decoder.
    pub(super) fn open(reads: &Reads) -> io::Result<Self> {
        let reader = source_reader(reads, None)?;
        // SAFETY: the live reader and its media type on this thread.
        unsafe {
            let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            let native = reader.GetNativeMediaType(video, 0).map_err(|_| NoDecoder {
                codec: Codec::Unknown,
                tried: Tried::MEDIA_FOUNDATION,
            })?;
            let subtype = native.GetGUID(&MF_MT_SUBTYPE).map_err(failure)?;
            let size = native.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
            let rate = native.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0);
            Ok(Self {
                reader,
                subtype,
                width: (size >> 32) as u32,
                height: size as u32,
                rate: (rate >> 32, rate & u64::from(u32::MAX)),
            })
        }
    }

    pub(super) fn codec(&self) -> Codec {
        super::video::codec(&self.subtype)
    }

    pub(super) fn decodes_on_gpu(&self) -> bool {
        decodes_on_gpu(self.codec(), self.width, self.height, self.rate)
    }

    /// The software reader, for playback that decodes in software.
    pub(super) fn into_reader(self) -> IMFSourceReader {
        self.reader
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_pictures_and_slow_codecs_decode_on_the_gpu() {
        // Up to 1080p30 of pictures decodes in software, whatever the shape.
        for (width, height, rate) in [
            (1280, 720, (30, 1)),
            (1280, 720, (60, 1)),
            (1920, 1080, (30, 1)),
            (1920, 1080, (30_000, 1001)),
            (3840, 2160, (7, 1)),
        ] {
            assert!(!decodes_on_gpu(Codec::H264, width, height, rate));
        }
        for (width, height, rate) in [
            (1920, 1080, (31, 1)),
            (1920, 1080, (60_000, 1001)),
            (2560, 1440, (30, 1)),
            (3840, 2160, (24, 1)),
        ] {
            assert!(decodes_on_gpu(Codec::H264, width, height, rate));
        }
        // An unknown rate counts as 30 frames a second.
        assert!(!decodes_on_gpu(Codec::Mpeg2, 1920, 1080, (0, 0)));
        assert!(!decodes_on_gpu(Codec::Mpeg2, 1920, 1080, (25, 0)));
        assert!(decodes_on_gpu(Codec::Mpeg2, 1920, 1088, (0, 0)));
        // HEVC, VP9 and AV1 decode on the GPU at any size; VP8 does not.
        for codec in [Codec::Hevc, Codec::Vp9, Codec::Av1] {
            assert!(decodes_on_gpu(codec, 320, 180, (10, 1)));
        }
        assert!(!decodes_on_gpu(Codec::Vp8, 320, 180, (10, 1)));
        // Absurd rates do not overflow.
        assert!(decodes_on_gpu(Codec::H264, 4096, 4096, (u64::MAX, 1)));
        assert!(!decodes_on_gpu(Codec::H264, 2, 2, (1, u64::MAX)));
    }
}
