//! Consecutive video decoding over one captured broker stream, independent of playback transport.
//! This cursor owns no clock, audio device, source pathname or process. The eventual host must
//! supervise the worker with cancellation, wall-clock deadlines and bounded source reads.

pub use crate::media::{Frame, Metadata, OutputBounds};
use crate::{
    bundled::{Converter, Video, ffmpeg},
    decode_budget::DecodeBudget,
    media::{AudioTrack, Block, PresentationTimes},
    native, playback_audio,
    playback_audio::PcmCursor,
    playback_worker::{PlaybackDecoder, Sources, playback_threads},
};
use midnight_thumbnail_sdk::ReadSeek;
use std::{
    cell::RefCell,
    io::{self, Read, Seek, SeekFrom},
    rc::Rc,
};

/// Open the bundled profile over `sources` for one playback session. The qualified Opus track
/// decodes through a second cursor, so PCM demand stays independent of the video queue.
/// Sources whose video this profile cannot decode end in `NoDecoder` before `session` runs.
/// An Opus track whose decoder cannot open is an unavailable track: the video still plays.
pub fn open(
    sources: &dyn Sources,
    output: OutputBounds,
    session: &mut dyn FnMut(&mut dyn PlaybackDecoder) -> io::Result<()>,
) -> io::Result<()> {
    let length = sources.length();
    let mut video = sources.cursor();
    with_cursor(&mut *video, length, output, |cursor| {
        let mut track = cursor.audio_track();
        if matches!(track, AudioTrack::Qualified) {
            let mut audio = sources.cursor();
            let duration = cursor.metadata().duration_micros;
            let mut started = false;
            let result = playback_audio::with_pcm(&mut *audio, length, duration, |audio| {
                started = true;
                session(&mut Streams {
                    cursor: &mut *cursor,
                    audio: Some(audio),
                    track,
                })
            });
            if started {
                return result;
            }
            // A failed source read stays latched in the broker and still ends the session.
            track = AudioTrack::Unqualified;
        }
        session(&mut Streams {
            cursor,
            audio: None,
            track,
        })
    })
}

struct Streams<'video_ref, 'video, 'audio_ref, 'audio> {
    cursor: &'video_ref mut Cursor<'video>,
    audio: Option<&'audio_ref mut PcmCursor<'audio>>,
    track: AudioTrack,
}

impl PlaybackDecoder for Streams<'_, '_, '_, '_> {
    fn metadata(&self) -> Metadata {
        self.cursor.metadata()
    }

    fn audio_track(&self) -> AudioTrack {
        self.track
    }

    fn next_frame(&mut self) -> io::Result<Option<Frame>> {
        self.cursor.next_frame()
    }

    fn seek(&mut self, position_micros: u64) -> io::Result<()> {
        self.cursor.seek(position_micros)?;
        if let Some(audio) = &mut self.audio {
            audio.seek(position_micros)?;
        }
        Ok(())
    }

    fn pcm(&mut self, credit: u16) -> io::Result<Option<Block>> {
        match &mut self.audio {
            Some(audio) => audio.next(credit),
            None => Ok(None),
        }
    }

    fn resize(&mut self, bounds: OutputBounds) -> io::Result<()> {
        self.cursor.resize(bounds)
    }
}

/// Open exactly one video stream for the duration of `consume`. The closure keeps the audited
/// AVIO bridge and its borrowed source alive without a self-referential native owner.
///
/// Only the installed VP8/VP9/Theora/FFV1/raw-video profile is accepted. The callback must not
/// reenter this function or `decode`: this single-decoder worker holds the native decode lock.
/// Unknown timestamps, decode errors and exhausted work bounds are terminal; no retry or source
/// reopen happens here. Callers must retain the captured source until their worker has retired.
pub fn with_cursor<T>(
    source: &mut dyn ReadSeek,
    source_length: u64,
    output: OutputBounds,
    consume: impl FnOnce(&mut Cursor<'_>) -> io::Result<T>,
) -> io::Result<T> {
    crate::media::output_length(output.width, output.height)?;
    if source_length > i64::MAX as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Video source length exceeds the native seek range",
        ));
    }
    let read_error = Rc::new(RefCell::new(None));
    let mut source = CheckedSource {
        source,
        error: read_error.clone(),
    };
    let result = crate::bundled::with_decoder(|| {
        native::with_input(&mut source, source_length, |input| {
            let video = crate::bundled::open_video(input, playback_threads())?;
            if video.time_base.numerator() <= 0 || video.time_base.denominator() <= 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Video stream has no usable presentation time base",
                ));
            }
            let start = native::start_time(input);
            let mut cursor = Cursor {
                input,
                video,
                output,
                start,
                minimum_time: 0,
                times: PresentationTimes::default(),
                decoded: ffmpeg::frame::Video::empty(),
                converter: Converter::with_threads(playback_threads()),
                held: ffmpeg::frame::Video::empty(),
                held_time: None,
                shown: false,
                pending: None,
                phase: Phase::Reading,
                eof_sent: false,
                read_error: read_error.clone(),
            };
            cursor.check_source()?;
            consume(&mut cursor)
        })
    });
    // Preserve a source failure even if probing interpreted the failed read as an empty stream.
    let error = read_error.borrow_mut().take();
    error.map_or(result, Err)
}

// The existing native bridge deliberately returns errno across FFI. Retain the actual read
// error on this side as well: a demuxer may translate an I/O failure into a packet EOF.
struct CheckedSource<'a> {
    source: &'a mut dyn ReadSeek,
    error: Rc<RefCell<Option<io::Error>>>,
}

impl Read for CheckedSource<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        match self.source.read(bytes) {
            Ok(count) => Ok(count),
            Err(error) => {
                let kind = error.kind();
                let _ = self.error.borrow_mut().get_or_insert(error);
                Err(io::Error::new(kind, "Captured video read failed"))
            }
        }
    }
}

impl Seek for CheckedSource<'_> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.source.seek(from)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Reading,
    Draining,
    Ended,
    Failed,
}

/// Single-owner, single-open decoder. Returned frames own their bounded pixels; no output queue
/// is retained. Each call is bounded by a `DecodeBudget` (demuxed bytes, frames dropped before a
/// seek target and loop steps), including skipped preroll.
pub struct Cursor<'a> {
    input: &'a mut ffmpeg::format::context::Input,
    video: Video,
    output: OutputBounds,
    start: i64,
    minimum_time: i64,
    times: PresentationTimes,
    decoded: ffmpeg::frame::Video,
    /// The scaler every output frame goes through, made again only when the frame size,
    /// format, colour or output bounds change.
    converter: Converter,
    /// The latest frame skipped before the seek target, kept by swapping buffers rather
    /// than copying, with its time: shown at the target when the video ends before it.
    held: ffmpeg::frame::Video,
    held_time: Option<i64>,
    /// A frame was returned since the last seek. Frames before the target that follow it
    /// (timestamps that run backwards) are dropped, not held: the end of the video must
    /// not show one of them after the frames already played.
    shown: bool,
    pending: Option<ffmpeg::Packet>,
    phase: Phase,
    eof_sent: bool,
    read_error: Rc<RefCell<Option<io::Error>>>,
}

impl Cursor<'_> {
    pub fn audio_track(&self) -> AudioTrack {
        playback_audio::track(self.input)
    }

    /// Return container timing and the selected decoder's current original dimensions,
    /// independent of the bounded/scaled output. Quarter-turn orientation swaps the axes.
    pub fn metadata(&self) -> Metadata {
        let (width, height) = if matches!(self.video.rotation, 90 | 270) {
            (self.video.decoder.height(), self.video.decoder.width())
        } else {
            (self.video.decoder.width(), self.video.decoder.height())
        };
        Metadata {
            duration_micros: u64::try_from(self.input.duration()).ok(),
            width,
            height,
        }
    }

    /// Decode the next presentation frame. EOF is sticky until a successful seek. Native read,
    /// timestamp, color, allocation-bound or decode failures poison this cursor permanently.
    /// Times stay nondecreasing until the next seek: a frame whose timestamp runs backwards
    /// keeps the previous frame's time.
    pub fn next_frame(&mut self) -> io::Result<Option<Frame>> {
        match self.phase {
            Phase::Failed => return Err(ended()),
            Phase::Ended => return Ok(None),
            Phase::Reading | Phase::Draining => {}
        }
        self.check_source()?;
        let result = self.next_inner();
        let result = self.check_source().and(result);
        if result.is_err() {
            self.phase = Phase::Failed;
            self.pending = None;
        }
        result
    }

    /// Fit the frames from the next one on within `bounds`: each frame is scaled as it is
    /// output, so no decoded frame is repeated or skipped. Invalid bounds leave the cursor
    /// as it was.
    pub fn resize(&mut self, bounds: OutputBounds) -> io::Result<()> {
        crate::media::output_length(bounds.width, bounds.height)?;
        self.output = bounds;
        Ok(())
    }

    /// Seek in container-relative microseconds, flush the decoder, then suppress all frames
    /// before the target. A non-frame-aligned target returns the first frame at/after it; a
    /// target past the last frame returns the last frame before it, at the target's time.
    /// Invalid caller ranges leave the cursor intact; a native seek failure is terminal.
    pub fn seek(&mut self, target_micros: u64) -> io::Result<()> {
        if self.phase == Phase::Failed {
            return Err(ended());
        }
        self.check_source()?;
        let target = i64::try_from(target_micros)
            .ok()
            .and_then(|target| {
                self.start
                    .checked_add(target)
                    .map(|absolute| (target, absolute))
            })
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Video seek exceeds timestamp range",
                )
            })?;
        let result = native::seek_video(self.input, self.video.index, target.1);
        if let Err(error) = self.check_source().and(result) {
            // Native seek errors are terminal. Checked conversion/range refusals happen before
            // touching the demuxer and leave the next consecutive frame available.
            if error.kind() != io::ErrorKind::InvalidInput {
                self.phase = Phase::Failed;
                self.pending = None;
            }
            return Err(error);
        }
        self.video.decoder.flush();
        self.pending = None;
        self.decoded = ffmpeg::frame::Video::empty();
        self.release_held();
        self.shown = false;
        self.minimum_time = target.0;
        self.times.seek();
        self.phase = Phase::Reading;
        self.eof_sent = false;
        Ok(())
    }

    fn next_inner(&mut self) -> io::Result<Option<Frame>> {
        // Bytes and frames, not steps: a seek far into a long group of pictures decodes
        // every frame from the key frame before the target within one pull.
        let mut budget = DecodeBudget::video();
        loop {
            budget.step()?;
            match self.video.decoder.receive_frame(&mut self.decoded) {
                Ok(()) => {
                    let time = self.presentation_time()?;
                    if time < self.minimum_time {
                        budget.skip()?;
                        if !self.shown {
                            std::mem::swap(&mut self.decoded, &mut self.held);
                            self.held_time = Some(time);
                        }
                        continue;
                    }
                    self.release_held();
                    self.shown = true;
                    return self.frame(false, time).map(Some);
                }
                Err(ffmpeg::Error::Eof) => {
                    self.phase = Phase::Ended;
                    // A seek past the last frame shows that frame, at the seek target.
                    return match self.held_time {
                        Some(_) => {
                            let frame = self.frame(true, self.minimum_time);
                            self.release_held();
                            frame.map(Some)
                        }
                        None => Ok(None),
                    };
                }
                Err(error) if again(error) => {}
                Err(error) => return Err(io::Error::other(error)),
            }

            if let Some(packet) = &self.pending {
                match self.video.decoder.send_packet(packet) {
                    Ok(()) => self.pending = None,
                    // Keep the unsent packet: receiving a frame must never lose its successor.
                    Err(error) if again(error) => {}
                    Err(error) => return Err(io::Error::other(error)),
                }
                continue;
            }
            if self.phase == Phase::Draining {
                if self.eof_sent {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Video decoder stopped making progress after EOF",
                    ));
                }
                match self.video.decoder.send_eof() {
                    Ok(()) => self.eof_sent = true,
                    Err(error) if again(error) => {}
                    Err(error) => return Err(io::Error::other(error)),
                }
                continue;
            }
            let mut packet = ffmpeg::Packet::empty();
            match packet.read(self.input) {
                Ok(()) => {
                    budget.read(packet.size() as u64)?;
                    if packet.stream() == self.video.index {
                        self.pending = Some(packet);
                    }
                }
                Err(ffmpeg::Error::Eof) => self.phase = Phase::Draining,
                Err(error) => return Err(io::Error::other(error)),
            }
        }
    }

    /// The decoded (or `held`) frame as output at `time`.
    fn frame(&mut self, held: bool, time: i64) -> io::Result<Frame> {
        let pixels = self.converter.pixels(
            if held { &self.held } else { &self.decoded },
            self.output.width,
            self.output.height,
            self.video.rotation,
        )?;
        Ok(Frame {
            presentation_micros: self.times.next(time),
            width: pixels.width,
            height: pixels.height,
            rgba: pixels.rgba,
        })
    }

    /// Forget the held frame and release its picture.
    fn release_held(&mut self) {
        if self.held_time.take().is_some() {
            self.held = ffmpeg::frame::Video::empty();
        }
    }

    fn presentation_time(&self) -> io::Result<i64> {
        let timestamp = self.decoded.timestamp().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Video frame has no presentation timestamp",
            )
        })?;
        let time =
            (i128::from(timestamp) * i128::from(self.video.time_base.numerator()) * 1_000_000)
                .div_euclid(i128::from(self.video.time_base.denominator()))
                - i128::from(self.start);
        i64::try_from(time).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Video presentation timestamp overflow",
            )
        })
    }

    fn check_source(&mut self) -> io::Result<()> {
        let error = self.read_error.borrow_mut().take();
        if let Some(error) = error {
            self.phase = Phase::Failed;
            self.pending = None;
            return Err(error);
        }
        Ok(())
    }
}

fn again(error: ffmpeg::Error) -> bool {
    matches!(error, ffmpeg::Error::Other { errno } if errno == ffmpeg::error::EAGAIN)
}

fn ended() -> io::Error {
    io::Error::other("Playback cursor ended after a failure")
}
