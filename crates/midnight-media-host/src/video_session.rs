//! Pace a worker-owned video stream against the native audio or monotonic clock.
use crate::{
    AudioSink, AudioVolume, MAX_HOST_FRAMES, MAX_PCM_BLOCK_FRAMES, PCM_RATE, PcmAdmission,
    Playback, PlaybackEpoch, PlaybackSnapshot, PlaybackState, SeekRequest,
    video_transport::{
        AudioDemand, AudioTrack, OutputBounds, PullCredit, PullResult, VideoFrame, VideoIdentity,
        VideoMetadata,
    },
};
use std::{
    collections::VecDeque,
    io,
    num::NonZeroU16,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const VIDEO_QUEUE: usize = 4;
/// Sound buffered (in the host and on the device) below which a playing session asks the
/// decoder for PCM alone: 500 ms. The helper sends a pull's PCM after its video frames, so
/// a pull for frames that take longer to decode than the sound buffered would leave the
/// device without sound. A PCM-only pull takes the helper's audio decoder a few
/// milliseconds and brings up to half a second (`MAX_PCM_BLOCK_FRAMES`), so sound is refilled
/// first and frames are asked for with this much ahead.
const SOUND_AHEAD: usize = PCM_RATE as usize / 2;
/// Sound the host queue is filled to: three quarters of a second, below its capacity
/// (`MAX_HOST_FRAMES`). Once the queue holds it, frames are asked for without PCM credit. A
/// queue filled to capacity left room for a pull only when the device took a period of
/// samples from it, so frames came one per period: 40 a second with Linux's 25 ms periods.
const PCM_TARGET: usize = PCM_RATE as usize * 3 / 4;
// Filled to the target, the sound buffered is enough for frames to be asked for.
const _: () = assert!(SOUND_AHEAD <= PCM_TARGET && PCM_TARGET <= MAX_HOST_FRAMES);
/// The furthest frames are presented ahead of the audio clock.
const MAX_LEAD: Duration = Duration::from_millis(40);
/// An audio clock that has not advanced for this long is stalled: frames that wait for it
/// stop setting the worker's wake-up time.
const STALLED: Duration = Duration::from_millis(80);
/// Times the default output is opened again after losing it without playing a frame
/// on the reopened one in between; then the video continues without sound.
const AUDIO_REOPENS: u8 = 3;

/// Opens the native output for a qualified audio track, on the playback thread.
pub type OpenAudio = Box<dyn FnMut() -> io::Result<Box<dyn AudioSink>>>;

pub enum DecoderRequest {
    Pull(PullCredit),
    Seek(Duration),
    /// Decode the frames of later pulls within these bounds, in the same epoch.
    Resize(OutputBounds),
}

pub enum DecoderReply {
    Pulled(PullResult),
    Sought(VideoIdentity),
    /// The decoder acknowledged a Resize in its current epoch.
    Resized(VideoIdentity),
}

pub struct VideoTick {
    pub identity: VideoIdentity,
    pub epoch: PlaybackEpoch,
    pub playback: PlaybackSnapshot,
    pub frame: Option<VideoFrame>,
    /// While playing, how long until the next queued frame can be due: the worker can sleep
    /// until then instead of polling. `None` also while a stalled audio clock holds it back.
    pub next_frame: Option<Duration>,
    pub buffering: bool,
    pub finished: bool,
    /// The seek in progress only decodes the paused picture again at a new size
    /// ([`VideoSession::resize`]): for its user the video stays paused.
    pub refreshing: bool,
}

/// The time and size of a decoded frame.
#[derive(Clone, Copy)]
struct Picture {
    presentation: Duration,
    width: u32,
    height: u32,
}

impl Picture {
    fn of(frame: &VideoFrame) -> Self {
        Self {
            presentation: frame.presentation,
            width: frame.width,
            height: frame.height,
        }
    }
}

/// The clock frames are presented by. The audio clock advances only when the device takes a
/// period of samples (10 ms for shared Windows output), so a frame due between two advances
/// would wait up to a period for the next one, and frames of a 60 fps video would come
/// unevenly. While playing, this clock runs on monotonic time from its previous reading, never
/// behind the audio clock and never further ahead of it than the audio clock's last advance
/// (at most `MAX_LEAD`): a stalled device holds the picture within one period of the sound.
#[derive(Default)]
struct PresentationClock {
    /// The previous reading and when it was taken.
    reading: Option<(Duration, Instant)>,
    /// The audio clock as last seen, how far its last advance moved it, and when that advance
    /// (or the start of playing) was seen.
    audio: Duration,
    advance: Duration,
    advanced_at: Option<Instant>,
}

impl PresentationClock {
    fn read(&mut self, playback: &PlaybackSnapshot, now: Instant) -> Duration {
        let position = playback.position;
        if playback.state != PlaybackState::Playing {
            *self = Self::default();
            return position;
        }
        let Some((reading, at)) = self.reading else {
            *self = Self {
                reading: Some((position, now)),
                audio: position,
                advance: Duration::ZERO,
                advanced_at: Some(now),
            };
            return position;
        };
        if position != self.audio {
            self.advance = position.saturating_sub(self.audio).min(MAX_LEAD);
            self.audio = position;
            self.advanced_at = Some(now);
        }
        let presented = reading
            .saturating_add(now.saturating_duration_since(at))
            .clamp(position, position.saturating_add(self.advance));
        self.reading = Some((presented, now));
        presented
    }

    /// How long after `now`, when the last reading was taken, a frame due at `due` can be
    /// presented. Within the reach of the audio clock's last advance, that is the time the
    /// reading takes to get there. Beyond it, the frame also waits for the audio clock to
    /// advance again, expected one advance after the last. An audio clock `STALLED` gives no
    /// time: the reading cannot move, so the caller waits its longest tick instead of
    /// polling every millisecond.
    fn wait(&self, due: Duration, now: Instant) -> Option<Duration> {
        let (presented, _) = self.reading?;
        let lead = due.saturating_sub(presented);
        if due <= self.audio.saturating_add(self.advance) {
            return Some(lead);
        }
        let since = now.saturating_duration_since(self.advanced_at?);
        (since < STALLED).then(|| lead.max(self.advance.saturating_sub(since)))
    }
}

enum Active {
    Pull {
        epoch: PlaybackEpoch,
        /// The frames asked for.
        video_frames: u8,
        /// The pull carried PCM credit.
        expected_pcm: bool,
        /// The audio track was still playing: a pull without PCM credit that ends the
        /// media ends only its video.
        audio_open: bool,
    },
    Seek(SeekRequest),
    Resize(OutputBounds),
}

pub struct VideoSession {
    identity: VideoIdentity,
    metadata: VideoMetadata,
    player: Playback,
    open_audio: OpenAudio,
    /// Reopens since the last one that played.
    reopens: u8,
    audio_notice: Option<String>,
    pending_seek: Option<SeekRequest>,
    /// Bounds to send the decoder before its next pull.
    pending_resize: Option<OutputBounds>,
    active: Option<Active>,
    queued: VecDeque<VideoFrame>,
    /// The frame presented last.
    shown: Option<Picture>,
    /// The epoch of a seek that decodes the paused picture again after a resize.
    refresh: Option<PlaybackEpoch>,
    clock: PresentationClock,
    preview: bool,
    ever_presented_frame: bool,
    eof: bool,
    /// The decoder has no more frames until the next seek, while its audio plays on.
    video_ended: bool,
    audio_ended: bool,
    finished: bool,
}

impl VideoSession {
    /// Open audio output for a qualified track, played at the level `volume` holds.
    /// `open_audio` opens it again if the device goes away during playback.
    pub fn new(
        identity: VideoIdentity,
        metadata: VideoMetadata,
        volume: Arc<AudioVolume>,
        open_audio: impl FnMut() -> io::Result<Box<dyn AudioSink>> + 'static,
    ) -> Self {
        let mut open_audio: OpenAudio = Box::new(open_audio);
        let (player, audio_notice) = match metadata.audio {
            AudioTrack::Qualified => {
                match open_audio()
                    .and_then(|sink| Playback::with_audio_volume(Duration::ZERO, sink, volume))
                {
                    Ok(player) => (player, None),
                    Err(error) => (
                        Playback::video_only(Duration::ZERO),
                        Some(format!("Audio output unavailable: {error}")),
                    ),
                }
            }
            AudioTrack::Unqualified => (
                Playback::video_only(Duration::ZERO),
                Some("This video’s audio codec is unavailable.".into()),
            ),
            AudioTrack::Absent => (Playback::video_only(Duration::ZERO), None),
        };
        Self {
            identity,
            metadata,
            player,
            open_audio,
            reopens: 0,
            audio_notice,
            pending_seek: None,
            pending_resize: None,
            active: None,
            queued: VecDeque::with_capacity(VIDEO_QUEUE),
            shown: None,
            refresh: None,
            clock: PresentationClock::default(),
            preview: true,
            ever_presented_frame: false,
            eof: false,
            video_ended: false,
            audio_ended: false,
            finished: false,
        }
    }

    /// Why the video plays without sound, once: when it opened, or since the session
    /// lost its output.
    pub fn take_audio_notice(&mut self) -> Option<String> {
        self.audio_notice.take()
    }

    /// Whether the session has an audio output, so a volume change can be heard.
    pub fn plays_audio(&self) -> bool {
        self.player.snapshot().audio.is_some()
    }

    pub fn play(&mut self, now: Instant) -> io::Result<()> {
        if self.finished {
            self.seek(Duration::ZERO)?;
        }
        if let Err(error) = self.player.play(now) {
            self.recover(error)?;
            // The replacement is seeking: play once its seek is acknowledged.
            self.player.play(now)?;
        }
        Ok(())
    }

    pub fn pause(&mut self, now: Instant) -> io::Result<()> {
        let seek = match self.player.pause(now) {
            Ok(seek) => seek,
            Err(error) => {
                self.recover(error)?;
                self.player.pause(now)?
            }
        };
        if let Some(seek) = seek {
            self.queue_seek(seek);
        }
        Ok(())
    }

    pub fn seek(&mut self, position: Duration) -> io::Result<PlaybackEpoch> {
        let position = self
            .metadata
            .duration
            .map_or(position, |end| position.min(end));
        let seek = match self.player.seek(position) {
            Ok(seek) => seek,
            Err(error) => {
                self.recover(error)?;
                self.player.seek(position)?
            }
        };
        self.queue_seek(seek);
        Ok(seek.epoch)
    }

    /// Keep the video going when its audio device goes away (unplugged headphones, a
    /// removed USB headset): open the default output again and continue from the last
    /// confirmed position, or continue without sound if none opens or the output was
    /// lost [`AUDIO_REOPENS`] times without playing in between. Any other failure, and
    /// any failure of video-only playback, is returned.
    fn recover(&mut self, error: io::Error) -> io::Result<()> {
        let playback = self.player.snapshot();
        if error.kind() != io::ErrorKind::NotConnected
            || playback.state != PlaybackState::Faulted
            || playback.audio.is_none()
        {
            return Err(error);
        }
        let reopened = if self.reopens < AUDIO_REOPENS {
            self.reopens += 1;
            (self.open_audio)().and_then(|sink| self.player.replace_output(Some(sink)))
        } else {
            Err(error)
        };
        let seek = match reopened {
            Ok(seek) => seek,
            Err(failure) => {
                let seek = self.player.replace_output(None)?;
                self.audio_notice = Some(format!("Audio output unavailable: {failure}"));
                seek
            }
        };
        self.queue_seek(seek);
        Ok(())
    }

    /// Ask the decoder for frames within `bounds` from its next pull on: the request goes
    /// before the next pull, after a pending seek, and replaces one not yet sent. It keeps
    /// the epoch, the queued frames and the sound; frames decoded at the earlier size are
    /// presented as they are. A paused picture is decoded again at the new size once the
    /// decoder has acknowledged it (`redraw_paused`).
    pub fn resize(&mut self, bounds: OutputBounds) {
        self.pending_resize = Some(bounds);
    }

    /// After a Resize to `bounds`, decode the paused picture again: the decoder has already
    /// decoded past it, so the session seeks to the picture's own time, which shows the same
    /// frame. Only a paused picture that could be larger is redrawn, and only in a seekable
    /// video whose frames have not ended. Playing frames come at the new size by
    /// themselves, and so does the picture of a pending seek or a first picture not yet
    /// pulled.
    fn redraw_paused(&mut self, bounds: OutputBounds) -> io::Result<()> {
        let picture = if self.preview {
            self.queued.front().map(Picture::of)
        } else {
            self.shown
        };
        let Some(picture) = picture else {
            return Ok(());
        };
        let larger = picture.width < bounds.width.min(self.metadata.width)
            && picture.height < bounds.height.min(self.metadata.height);
        let seekable = self.metadata.duration.is_some_and(|end| !end.is_zero());
        // A pending seek leaves the playback seeking, not paused.
        if !larger
            || !seekable
            || self.player.snapshot().state != PlaybackState::Paused
            || self.eof
            || self.video_ended
            || self.finished
        {
            return Ok(());
        }
        self.refresh = Some(self.seek(picture.presentation)?);
        Ok(())
    }

    fn queue_seek(&mut self, seek: SeekRequest) {
        self.pending_seek = Some(seek);
        self.queued.clear();
        self.preview = true;
        self.eof = false;
        self.video_ended = false;
        self.audio_ended = false;
        self.finished = false;
    }

    /// The transport owner services the one active request, including all source
    /// reads, before sending the next. Rapid seeks replace the queued intent; a resize
    /// goes after a pending seek and before the next pull. The first
    /// picture since opening or a seek is asked for alone; after it, a playing session
    /// asks for frames only with `SOUND_AHEAD` of sound buffered, and for PCM alone below.
    /// A pull asks for one frame: the helper answers only after all of a pull's frames, so
    /// the first frames of a larger pull came late on a busy machine and were skipped.
    /// PCM credit fills the host queue to `PCM_TARGET`; with the queue there, a frame is
    /// asked for without PCM, as soon as the video queue has room. Every decoder reads its
    /// audio through its own demuxer, so a pull without PCM credit skips no sound.
    pub fn next_request(&mut self) -> Option<DecoderRequest> {
        if self.active.is_some() {
            return None;
        }
        if let Some(seek) = self.pending_seek.take() {
            self.active = Some(Active::Seek(seek));
            return Some(DecoderRequest::Seek(seek.position));
        }
        if let Some(bounds) = self.pending_resize.take() {
            self.active = Some(Active::Resize(bounds));
            return Some(DecoderRequest::Resize(bounds));
        }
        let state = self.player.snapshot();
        if self.eof || state.state == PlaybackState::Seeking {
            return None;
        }
        let playing = state.state == PlaybackState::Playing;
        if !(playing || self.preview && self.queued.is_empty()) {
            return None;
        }
        let audio_open = state.audio.is_some() && !self.audio_ended;
        let pcm = if audio_open {
            PCM_TARGET
                .saturating_sub(state.host_queued_frames)
                .min(MAX_PCM_BLOCK_FRAMES)
        } else {
            0
        };
        let buffered =
            state.host_queued_frames + state.audio.map_or(0, |device| device.queued_frames);
        let video_frames = if self.video_ended {
            0
        } else if self.preview {
            u8::from(self.queued.is_empty())
        } else if audio_open && buffered < SOUND_AHEAD {
            0
        } else {
            u8::from(self.queued.len() < VIDEO_QUEUE)
        };
        if video_frames == 0 && pcm == 0 {
            return None;
        }
        // `pcm` is at most one block (24,000 frames), so it fits.
        let audio = NonZeroU16::new(pcm as u16).map_or(AudioDemand::Discard, AudioDemand::Frames);
        self.active = Some(Active::Pull {
            epoch: state.epoch,
            video_frames,
            expected_pcm: pcm != 0,
            audio_open,
        });
        Some(DecoderRequest::Pull(PullCredit {
            video_frames,
            audio,
        }))
    }

    pub fn accept(&mut self, reply: DecoderReply, now: Instant) -> io::Result<()> {
        let session = match &reply {
            DecoderReply::Pulled(result) => result.identity.session,
            DecoderReply::Sought(identity) | DecoderReply::Resized(identity) => identity.session,
        };
        if session != self.identity.session {
            return Ok(());
        }
        match (self.active.take(), reply) {
            (Some(Active::Seek(seek)), DecoderReply::Sought(identity)) => {
                if identity.epoch == self.identity.epoch {
                    return Err(invalid("decoder did not advance its seek epoch"));
                }
                self.identity = identity;
                if let Err(error) = self.player.acknowledge_seek(seek.epoch, now) {
                    self.recover(error)?;
                }
            }
            (Some(Active::Resize(bounds)), DecoderReply::Resized(identity)) => {
                if identity != self.identity {
                    return Err(invalid("decoder resized in a different seek epoch"));
                }
                self.redraw_paused(bounds)?;
            }
            (
                Some(Active::Pull {
                    epoch,
                    video_frames,
                    expected_pcm,
                    audio_open,
                }),
                DecoderReply::Pulled(result),
            ) => {
                if result.identity != self.identity {
                    return Err(invalid("decoder replied to a different seek epoch"));
                }
                if self.player.snapshot().epoch != epoch {
                    return Ok(());
                }
                if self.queued.len() + result.frames.len() > VIDEO_QUEUE {
                    return Err(invalid("decoder exceeded the reserved video queue"));
                }
                if let Some(pcm) = result.pcm {
                    match self
                        .player
                        .enqueue_pcm(epoch, pcm.first_frame, pcm.samples)?
                    {
                        PcmAdmission::Queued => {}
                        _ => return Err(invalid("decoder exceeded the reserved PCM queue")),
                    }
                } else if expected_pcm {
                    // An accepted positive credit returns one complete block
                    // until this epoch's audio track reaches EOF.
                    self.audio_ended = true;
                }
                // The helper answers a pull with fewer frames than it asked for only at the
                // end of the video. Without PCM credit, the end of the media it reports while
                // the audio plays on is the end of the video alone.
                if result.frames.len() < usize::from(video_frames)
                    || result.end_of_media && audio_open && !expected_pcm
                {
                    self.video_ended = true;
                }
                self.queued.extend(result.frames);
                if !(audio_open && !expected_pcm) {
                    self.eof = result.end_of_media;
                }
            }
            _ => return Err(invalid("unexpected decoder reply")),
        }
        Ok(())
    }

    pub fn tick(&mut self, now: Instant, cancelled: &AtomicBool) -> io::Result<VideoTick> {
        match self.step(now, cancelled) {
            // A cancelled session closes its output, which can fail the same way.
            Err(error) if !cancelled.load(Ordering::Acquire) => {
                self.recover(error)?;
                self.step(now, cancelled)
            }
            result => result,
        }
    }

    fn step(&mut self, now: Instant, cancelled: &AtomicBool) -> io::Result<VideoTick> {
        let mut playback = self.player.pump(now, cancelled)?;
        if self.reopens != 0 && playback.audio.is_some_and(|clock| clock.played_frames != 0) {
            self.reopens = 0;
        }
        let presented = self.clock.read(&playback, now);
        let mut frame = None;
        if playback.state != PlaybackState::Seeking && !self.finished {
            if self.preview {
                frame = self.queued.pop_front();
                self.preview = frame.is_none();
            }
            while self
                .queued
                .front()
                .is_some_and(|front| front.presentation <= presented)
            {
                frame = self.queued.pop_front();
            }
            if let Some(frame) = &frame {
                self.shown = Some(Picture::of(frame));
                self.ever_presented_frame = true;
            }
            if self.eof && self.preview {
                if !self.ever_presented_frame {
                    return Err(invalid("Video contains no decodable frames"));
                }
                // An empty seek preview has no frame interval to retain. Stop
                // and discard final PCM even while paused; replay still seeks
                // through the decoder before admitting another generation.
                self.player.finish_at_eof()?;
                playback = self.player.snapshot();
                self.finished = true;
            } else {
                let audio_drained = playback.host_queued_frames == 0
                    && playback.audio.is_none_or(|audio| audio.queued_frames == 0);
                // EOF may accompany the final PCM block. Drain it, then let the
                // monotonic clock retain the last video frame for its full interval.
                if (self.audio_ended || self.eof) && audio_drained {
                    self.player.begin_video_tail(now)?;
                }
                if self.eof
                    && self.queued.is_empty()
                    && audio_drained
                    && playback.state == PlaybackState::Playing
                    && self
                        .metadata
                        .duration
                        .is_none_or(|end| playback.position >= end)
                {
                    self.pause(now)?;
                    playback = self.player.snapshot();
                    self.finished = playback.state == PlaybackState::Paused;
                }
            }
        }
        let next_frame = self
            .queued
            .front()
            .filter(|_| playback.state == PlaybackState::Playing && !self.finished)
            .and_then(|front| self.clock.wait(front.presentation, now));
        Ok(VideoTick {
            identity: self.identity,
            epoch: playback.epoch,
            playback,
            frame,
            next_frame,
            buffering: !self.finished && self.preview && playback.state == PlaybackState::Playing,
            finished: self.finished,
            refreshing: playback.state == PlaybackState::Seeking
                && self.refresh == Some(playback.epoch),
        })
    }

    pub fn close(&mut self) -> io::Result<()> {
        self.queued.clear();
        self.player.close()
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
#[path = "video_session_tests.rs"]
mod tests;
