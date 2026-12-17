//! Bounded handoff between the viewer's playback/output thread and its decoder broker.
use crate::video_info::VideoInfo;
use midnight_core::{
    MediaAction, MediaControl, MediaControlId, MediaPhase, MediaSessionId, MediaSnapshot,
};
use midnight_media_host::{
    AudioSink, AudioVolume, CpuBudget, PlaybackEpoch, PlaybackSnapshot, PlaybackState,
    ResourcePolicy,
    video_installation::{VideoInstallation, VideoWorker, both_failed, fallback_worker},
    video_process::{CapturedVideoSource, VideoProcess, VideoRetirement},
    video_session::{DecoderReply, DecoderRequest, VideoSession},
    video_transport::{
        OutputBounds, PullResult, SessionGeneration, VideoFrame, VideoIdentity, VideoIo,
        VideoMetadata, VideoTransport,
    },
};
use midnight_media_output::PreciseTimers;
use midnight_plugin_host::CapturedFile;
use std::{
    io,
    num::NonZeroU64,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const STARTUP: Duration = Duration::from_secs(12);
const READ: Duration = Duration::from_secs(8);
/// How long a seek may take: the seek and the pull that decodes its first frames, which reads
/// from the key frame before the target. On a network disk that can take a while.
const SEEK: Duration = Duration::from_secs(30);
const RETIRE: Duration = Duration::from_secs(4);
/// The longest wait while playing: the audio device is refilled and progress published at
/// least this often, even between frames.
const TICK: Duration = Duration::from_millis(12);
/// The shortest wait while playing, so that a frame already due cannot make the worker spin.
const MIN_WAIT: Duration = Duration::from_millis(1);
/// How long the canvas keeps its size before the helper is asked for frames of the new size:
/// a drag resize asks once, after the drag.
const RESIZE_SETTLE: Duration = Duration::from_millis(150);
enum Reply {
    Opened(VideoIdentity, VideoMetadata),
    Finished(DecoderReply),
    Failed(String),
}

pub(crate) struct VideoUpdate {
    /// Premultiplied RGBA, as the window shows it (`premultiplied`).
    pub frame: Option<VideoFrame>,
    pub snapshot: MediaSnapshot,
    /// The status line, when it changed: the latest sound notice, and once the first frame
    /// shows, the video's details (`video_info`).
    pub status: Option<String>,
}

/// The helper's straight-alpha frames converted to the window's premultiplied RGBA on the
/// broker thread, so that the viewer's worker publishes them as they are. An opaque frame is
/// left as it is: decoded video is almost always opaque. Any other is premultiplied in one
/// copy (`Arc::make_mut`), because the transport keeps the frame's buffer to read a later
/// frame into; the copy is the frame's own from then on.
fn premultiplied(mut pulled: PullResult) -> PullResult {
    for frame in &mut pulled.frames {
        if !crate::image_pixels::opaque(&frame.rgba) {
            crate::image_pixels::premultiply(Arc::make_mut(&mut frame.rgba));
        }
    }
    pulled
}

pub(crate) fn opening(session: MediaSessionId) -> MediaSnapshot {
    MediaSnapshot {
        session,
        control: MediaControlId(0),
        revision: 1,
        position: Duration::ZERO,
        duration: None,
        seekable: false,
        playing: false,
        audio: false,
        phase: MediaPhase::Opening,
    }
}

/// The bounds the helper decodes frames within, following the canvas: at most `MAX_FRAME`,
/// and never beyond the video's own size, above which the helper does not enlarge frames. A
/// canvas size that changes the size of its frames is asked for once it has held for
/// `RESIZE_SETTLE`; one that only changes the bounds (a taller canvas for a video its
/// width limits) is not.
#[derive(Default)]
struct FrameBounds {
    /// The latest canvas, within the largest frames (`within_frame`).
    canvas: Option<OutputBounds>,
    /// The video's oriented size, once it has opened.
    natural: Option<OutputBounds>,
    /// The bounds the helper opened with or was last asked for, within `natural`.
    requested: Option<OutputBounds>,
    /// When the canvas will have held its size for `RESIZE_SETTLE`.
    due: Option<Instant>,
}

impl FrameBounds {
    /// The canvas the video opens at: the helper's first bounds.
    fn open(&mut self, width: u32, height: u32) -> OutputBounds {
        let bounds = within_frame(width, height);
        *self = Self {
            canvas: Some(bounds),
            requested: Some(bounds),
            ..Self::default()
        };
        bounds
    }

    /// The helper opened a video of `width` x `height`.
    fn opened(&mut self, width: u32, height: u32) {
        self.natural = Some(OutputBounds { width, height });
        self.requested = self.requested.map(|bounds| self.effective(bounds));
    }

    /// The canvas is now `width` x `height`: when that changes the bounds, they are due
    /// `RESIZE_SETTLE` after `now`.
    fn resize(&mut self, width: u32, height: u32, now: Instant) {
        let canvas = within_frame(width, height);
        let previous = self
            .canvas
            .replace(canvas)
            .map(|bounds| self.fitted(bounds));
        if previous != Some(self.fitted(canvas)) {
            self.due = Some(now + RESIZE_SETTLE);
        }
    }

    /// The bounds to ask the helper for at `now`: those of a canvas that has held its size
    /// long enough, unless the helper already decodes within them.
    fn take_due(&mut self, now: Instant) -> Option<OutputBounds> {
        if self.due.is_none_or(|due| now < due) {
            return None;
        }
        self.due = None;
        let bounds = self.effective(self.canvas?);
        if self
            .requested
            .is_none_or(|requested| self.fitted(requested) == self.fitted(bounds))
        {
            return None;
        }
        self.requested = Some(bounds);
        Some(bounds)
    }

    fn effective(&self, canvas: OutputBounds) -> OutputBounds {
        self.natural.map_or(canvas, |natural| OutputBounds {
            width: canvas.width.min(natural.width),
            height: canvas.height.min(natural.height),
        })
    }

    /// The size of the frames the helper makes within `canvas`: the video's own size,
    /// scaled down by its tighter side to fit, its aspect kept. The helper may round a pixel
    /// differently, which only decides whether to ask. The canvas itself before the video
    /// has opened.
    fn fitted(&self, canvas: OutputBounds) -> OutputBounds {
        let Some(natural) = self.natural else {
            return canvas;
        };
        if natural.width <= canvas.width && natural.height <= canvas.height {
            return natural;
        }
        let scaled = |side: u32, by: u32, of: u32| {
            (u64::from(side) * u64::from(by) / u64::from(of.max(1))).clamp(1, u64::from(u32::MAX))
                as u32
        };
        if u64::from(canvas.width) * u64::from(natural.height)
            <= u64::from(canvas.height) * u64::from(natural.width)
        {
            OutputBounds {
                width: canvas.width,
                height: scaled(natural.height, canvas.width, natural.width),
            }
        } else {
            OutputBounds {
                width: scaled(natural.width, canvas.height, natural.height),
                height: canvas.height,
            }
        }
    }
}

/// The canvas, in physical pixels, within the largest frames the helper may send: the
/// helper is asked for frames as large as the canvas shows them, so that a video is never
/// scaled down to be stretched up again. Only a canvas beyond the largest view is reduced,
/// its aspect kept.
fn within_frame(width: u32, height: u32) -> OutputBounds {
    let view = midnight_core::ViewerGeometry {
        width,
        height,
        scale: 1.0,
    }
    .within_view_bounds([1, 1]);
    OutputBounds {
        width: view.width,
        height: view.height,
    }
}

#[derive(Default)]
struct ControlProgress {
    accepted: MediaControlId,
    pending_seek: Option<(MediaControlId, PlaybackEpoch)>,
    pending_play: Option<MediaControlId>,
}

impl ControlProgress {
    fn admit(&mut self, id: MediaControlId) -> bool {
        if self.accepted.0.checked_add(1) != Some(id.0) {
            return false;
        }
        self.accepted = id;
        true
    }

    fn seek(&mut self, id: MediaControlId, epoch: PlaybackEpoch) {
        self.pending_seek = Some((id, epoch));
        self.pending_play = None;
    }

    fn settle(&mut self, playback: PlaybackSnapshot, snapshot: &mut MediaSnapshot) {
        if playback.state == PlaybackState::Seeking {
            return;
        }
        if let Some((id, epoch)) = self.pending_seek {
            if epoch != playback.epoch {
                return;
            }
            snapshot.control = id;
            self.pending_seek = None;
        }
        // A later play/pause intent settles only after the earlier seek.
        if let Some(id) = self.pending_play.take() {
            snapshot.control = id;
        }
        snapshot.position = snapshot
            .duration
            .map_or(playback.position, |end| playback.position.min(end));
    }

    fn fail(&mut self, snapshot: &mut MediaSnapshot, message: String) {
        self.pending_seek = None;
        self.pending_play = None;
        snapshot.control = self.accepted;
        snapshot.playing = false;
        snapshot.seekable = false;
        snapshot.phase = MediaPhase::Failed(message);
    }
}

/// Opens the native output for a video with a qualified audio track.
pub(crate) type OpenAudio = fn() -> io::Result<Box<dyn AudioSink>>;

pub(crate) struct VideoView {
    cancelled: Arc<AtomicBool>,
    command: Option<SyncSender<DecoderRequest>>,
    /// Gives the broker the canvas size it waits for before opening the video.
    size: Option<SyncSender<OutputBounds>>,
    bounds: FrameBounds,
    replies: Receiver<Reply>,
    broker: Option<JoinHandle<io::Result<()>>>,
    decoder_finished: Arc<AtomicBool>,
    session: Option<VideoSession>,
    /// The window's sound level, shared with the playback of every video it opens.
    volume: Arc<AudioVolume>,
    open_audio: OpenAudio,
    audio: bool,
    duration: Option<Duration>,
    /// A video plays as it opens, and after that as its controls ask.
    wants_play: bool,
    controls: ControlProgress,
    presentation: MediaSnapshot,
    /// A sound notice not yet on the status line.
    notice: Option<String>,
    /// The latest sound notice, which stays on the status line.
    shown_notice: Option<String>,
    /// The file's size, for the video's bitrate.
    source_bytes: u64,
    info: Option<VideoInfo>,
    /// The status line last published.
    status: String,
    retirement_error: Option<io::Error>,
    /// When the next queued frame is due, while playing.
    next_frame_at: Option<Instant>,
    /// Held while playing, so that waits until a frame is due end on time.
    timers: Option<PreciseTimers>,
}

impl VideoView {
    #[cfg(test)]
    pub(crate) fn finished_for_test(session: MediaSessionId) -> Self {
        let (_, replies) = mpsc::sync_channel(2);
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            command: None,
            size: None,
            bounds: FrameBounds::default(),
            replies,
            broker: None,
            decoder_finished: Arc::new(AtomicBool::new(true)),
            session: None,
            volume: Arc::default(),
            open_audio: midnight_media_output::open_default,
            audio: false,
            duration: None,
            wants_play: false,
            controls: ControlProgress::default(),
            presentation: opening(session),
            notice: None,
            shown_notice: None,
            source_bytes: 0,
            info: None,
            status: String::new(),
            retirement_error: None,
            next_frame_at: None,
            timers: None,
        }
    }

    /// A view whose decoder broker is the test: it answers the returned requests
    /// through the returned replies, and `open_audio` stands in for the device.
    #[cfg(test)]
    fn brokered_for_test(
        session: MediaSessionId,
        volume: Arc<AudioVolume>,
        open_audio: OpenAudio,
    ) -> (Self, SyncSender<Reply>, Receiver<DecoderRequest>) {
        let (command, requests) = mpsc::sync_channel(1);
        let (results, replies) = mpsc::sync_channel(2);
        let view = Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            command: Some(command),
            size: None,
            bounds: FrameBounds::default(),
            replies,
            broker: None,
            decoder_finished: Arc::new(AtomicBool::new(false)),
            session: None,
            volume,
            open_audio,
            audio: false,
            duration: None,
            wants_play: false,
            controls: ControlProgress::default(),
            presentation: opening(session),
            notice: None,
            shown_notice: None,
            source_bytes: 0,
            info: None,
            status: String::new(),
            retirement_error: None,
            next_frame_at: None,
            timers: None,
        };
        (view, results, requests)
    }

    /// Start `first` of the installed helpers on `file`. The helper starts at once, while
    /// the viewer still lays out its canvas; it opens the video when [`Self::show`] gives
    /// it the canvas size.
    pub(crate) fn start(
        installation: VideoInstallation,
        file: CapturedFile,
        generation: u64,
        first: VideoWorker,
        wake: Arc<dyn Fn() -> bool + Send + Sync>,
        volume: Arc<AudioVolume>,
    ) -> Result<Self, String> {
        let id = NonZeroU64::new(generation).ok_or("Invalid video session identity")?;
        let source_bytes = file.length();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let decoder_finished = Arc::new(AtomicBool::new(false));
        let finished = decoder_finished.clone();
        let (command, incoming) = mpsc::sync_channel(1);
        let (results, replies) = mpsc::sync_channel(2);
        let (size, sized) = mpsc::sync_channel(1);
        let broker = thread::Builder::new()
            .name("video-decoder-broker".into())
            .spawn(move || {
                let _finished = NotifyFinished {
                    finished,
                    wake: wake.clone(),
                };
                let publish = |reply| {
                    // One request plus one error fit the bounded reply channel.
                    results
                        .try_send(reply)
                        .map_err(|_| io::Error::other("Video viewer closed"))?;
                    wake();
                    Ok::<(), io::Error>(())
                };
                let result = run(
                    Opening {
                        installation,
                        file,
                        first,
                        session: SessionGeneration(id),
                        size: sized,
                    },
                    incoming,
                    &stop,
                    &publish,
                );
                if let Err(error) = &result.playback
                    && !stop.load(Ordering::Acquire)
                {
                    let _ = publish(Reply::Failed(error.to_string()));
                }
                result.retired
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            cancelled,
            command: Some(command),
            size: Some(size),
            bounds: FrameBounds::default(),
            replies,
            broker: Some(broker),
            decoder_finished,
            session: None,
            volume,
            open_audio: midnight_media_output::open_default,
            audio: false,
            duration: None,
            wants_play: true,
            controls: ControlProgress::default(),
            presentation: opening(MediaSessionId(generation)),
            notice: None,
            shown_notice: None,
            source_bytes,
            info: None,
            status: String::new(),
            retirement_error: None,
            next_frame_at: None,
            timers: None,
        })
    }

    /// The canvas is laid out at `width` x `height` physical pixels. The first call opens
    /// the video, whose frames the helper decodes within these bounds; each later one is a
    /// resized canvas, whose bounds the helper is asked for once they have held for
    /// `RESIZE_SETTLE`, and only if they change its frames ([`FrameBounds`]).
    pub(crate) fn show(&mut self, width: u32, height: u32) {
        self.show_at(width, height, Instant::now());
    }

    fn show_at(&mut self, width: u32, height: u32, now: Instant) {
        if let Some(size) = self.size.take() {
            // The broker takes the one size the channel holds; a broker that already
            // stopped reports its own failure.
            let _ = size.try_send(self.bounds.open(width, height));
        } else {
            self.bounds.resize(width, height, now);
        }
    }

    pub(crate) fn presentation(&self) -> MediaSnapshot {
        self.presentation.clone()
    }

    pub(crate) fn session_id(&self) -> MediaSessionId {
        self.presentation.session
    }

    pub(crate) fn fail(&mut self, message: String) -> MediaSnapshot {
        self.cancel();
        self.wants_play = false;
        self.controls.fail(&mut self.presentation, message);
        self.presentation.revision = self.presentation.revision.saturating_add(1);
        self.presentation()
    }

    pub(crate) fn poll(&mut self) -> Result<Option<VideoUpdate>, String> {
        self.poll_at(Instant::now())
    }

    /// [`Self::poll`] at `now`, which tests can choose.
    pub(crate) fn poll_at(&mut self, now: Instant) -> Result<Option<VideoUpdate>, String> {
        if matches!(self.presentation.phase, MediaPhase::Failed(_)) {
            if self.finished()
                && let Err(error) = self.join()
            {
                self.retirement_error.get_or_insert(error);
            }
            if self.presentation.control == self.controls.accepted {
                return Ok(None);
            }
            self.presentation.control = self.controls.accepted;
            self.presentation.revision = self.presentation.revision.saturating_add(1);
            return Ok(Some(VideoUpdate {
                frame: None,
                snapshot: self.presentation(),
                status: None,
            }));
        }
        while let Ok(reply) = self.replies.try_recv() {
            match reply {
                Reply::Opened(identity, metadata) => {
                    self.duration = metadata.duration;
                    self.info = Some(VideoInfo::new(
                        metadata.width,
                        metadata.height,
                        self.source_bytes,
                        metadata.duration,
                    ));
                    self.bounds.opened(metadata.width, metadata.height);
                    let mut session =
                        VideoSession::new(identity, metadata, self.volume.clone(), self.open_audio);
                    self.notice = session.take_audio_notice();
                    self.audio = session.plays_audio();
                    if self.wants_play {
                        session.play(now).map_err(|error| error.to_string())?;
                    }
                    self.session = Some(session);
                }
                Reply::Finished(reply) => {
                    if let DecoderReply::Pulled(pulled) = &reply
                        && let Some(info) = &mut self.info
                    {
                        for frame in &pulled.frames {
                            info.frame(pulled.identity.epoch.get(), frame.presentation);
                        }
                    }
                    self.session
                        .as_mut()
                        .ok_or("Video failed to open")?
                        .accept(reply, now)
                        .map_err(|error| error.to_string())?;
                }
                Reply::Failed(error) => return Err(error),
            }
        }
        if self.finished() && !self.cancelled.load(Ordering::Acquire) {
            // The broker publishes its failure before it finishes, so the reason can
            // arrive after the drain above: it explains the exit better than this text.
            while let Ok(reply) = self.replies.try_recv() {
                if let Reply::Failed(error) = reply {
                    return Err(error);
                }
            }
            return Err("Video decoder exited before the current session closed".into());
        }
        let Some(session) = self.session.as_mut() else {
            return Ok(None);
        };
        let tick = session
            .tick(now, &self.cancelled)
            .map_err(|error| error.to_string())?;
        self.next_frame_at = tick.next_frame.map(|lead| now + lead);
        // A session that lost its audio device continues, perhaps without sound.
        if let Some(notice) = session.take_audio_notice() {
            self.notice = Some(notice);
        }
        self.audio = session.plays_audio();
        let awaiting_first_frame =
            matches!(self.presentation.phase, MediaPhase::Opening) && tick.frame.is_none();
        if tick.finished {
            if awaiting_first_frame {
                return Err("Video contains no decodable frames".into());
            }
            self.wants_play = false;
        }
        if let Some(bounds) = self.bounds.take_due(now) {
            session.resize(bounds);
        }
        if let Some(request) = session.next_request() {
            self.command
                .as_ref()
                .ok_or("Video closed")?
                .try_send(request)
                .map_err(|_| "Video decoder is unavailable".to_string())?;
        }
        let mut snapshot = self.presentation();
        snapshot.playing = self.wants_play;
        snapshot.audio = self.audio;
        snapshot.duration = self.duration;
        snapshot.seekable = self.duration.is_some_and(|end| !end.is_zero());
        snapshot.phase = match tick.playback.state {
            _ if tick.finished => MediaPhase::Ended,
            _ if awaiting_first_frame => MediaPhase::Opening,
            // A paused picture decoded again at a new size is no seek of the user's.
            PlaybackState::Seeking if tick.refreshing => MediaPhase::Paused,
            PlaybackState::Seeking => MediaPhase::Seeking,
            PlaybackState::Paused => MediaPhase::Paused,
            PlaybackState::Playing if tick.buffering => MediaPhase::Buffering,
            PlaybackState::Playing => MediaPhase::Playing,
            PlaybackState::Faulted | PlaybackState::Closed => {
                return Err("Video playback has stopped".into());
            }
        };
        let playing = matches!(snapshot.phase, MediaPhase::Playing | MediaPhase::Buffering);
        if playing != self.timers.is_some() {
            self.timers = playing.then(PreciseTimers::acquire);
        }
        self.controls.settle(tick.playback, &mut snapshot);
        let status = self.status_line(&snapshot.phase);
        if tick.frame.is_none() && snapshot == self.presentation && status.is_none() {
            return Ok(None);
        }
        snapshot.revision = snapshot
            .revision
            .checked_add(1)
            .ok_or("Video presentation revision exhausted")?;
        self.presentation = snapshot.clone();
        Ok(Some(VideoUpdate {
            frame: tick.frame,
            snapshot,
            status,
        }))
    }

    /// The status line, when it changed: the latest sound notice, then once the first frame
    /// shows (`phase` is past Opening), the video's details.
    fn status_line(&mut self, phase: &MediaPhase) -> Option<String> {
        if let Some(notice) = self.notice.take() {
            self.shown_notice = Some(notice);
        }
        let info = self
            .info
            .as_ref()
            .filter(|_| !matches!(phase, MediaPhase::Opening))
            .map(VideoInfo::text);
        let line = self
            .shown_notice
            .iter()
            .cloned()
            .chain(info)
            .collect::<Vec<_>>()
            .join(" · ");
        (line != self.status).then(|| {
            self.status.clone_from(&line);
            line
        })
    }

    pub(crate) fn apply_control(&mut self, control: MediaControl) -> Result<bool, String> {
        if control.session != self.presentation.session || !self.controls.admit(control.id) {
            return Ok(false);
        }
        // A command can be in the viewer queue when the decoder reports a
        // terminal failure. Let poll publish that command's failed settlement.
        if matches!(self.presentation.phase, MediaPhase::Failed(_)) {
            return Ok(true);
        }
        let session = self.session.as_mut().ok_or("Video has not opened")?;
        let now = Instant::now();
        let result = match control.action {
            MediaAction::SetPlaying(playing) => {
                self.wants_play = playing;
                self.controls.pending_play = Some(control.id);
                if playing {
                    session.play(now)
                } else {
                    session.pause(now)
                }
            }
            MediaAction::Seek(position) => {
                if self.duration.is_none_or(|end| end.is_zero()) {
                    return Err("This video is not seekable".into());
                }
                session.seek(position).map(|epoch| {
                    self.controls.seek(control.id, epoch);
                })
            }
        };
        result.map_err(|error| error.to_string())?;
        Ok(true)
    }

    /// While playing, wake when the next frame is due, or after `TICK` without one queued;
    /// in any phase, wake when a resized canvas has held its size long enough to be asked
    /// for. That waits for the video to open: `poll` asks once there is a session.
    pub(crate) fn delay(&self) -> Option<Duration> {
        let now = Instant::now();
        let frame = matches!(
            self.presentation.phase,
            MediaPhase::Playing | MediaPhase::Buffering
        )
        .then(|| {
            self.next_frame_at.map_or(TICK, |due| {
                due.saturating_duration_since(now).clamp(MIN_WAIT, TICK)
            })
        });
        let resize = self
            .bounds
            .due
            .filter(|_| self.session.is_some())
            .map(|due| due.saturating_duration_since(now));
        frame.into_iter().chain(resize).min()
    }

    pub(crate) fn cancel(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        self.timers = None;
        self.next_frame_at = None;
        self.command.take();
        // A broker still waiting for the canvas size stops waiting.
        self.size.take();
        // Detach audible output before waiting for a previous source reader or
        // the restricted process to retire. These calls stay on the same worker.
        if let Some(mut session) = self.session.take() {
            self.retirement_error = session.close().err();
        }
    }

    pub(crate) fn finished(&self) -> bool {
        self.decoder_finished.load(Ordering::Acquire)
    }

    pub(crate) fn finish(mut self) -> Result<(), String> {
        self.cancel();
        let decoder = self.join();
        self.retirement_error
            .take()
            .map_or(decoder, Err)
            .map_err(|error| error.to_string())
    }

    fn join(&mut self) -> io::Result<()> {
        let Some(broker) = self.broker.take() else {
            return Ok(());
        };
        // Protocol and source failures are published before the broker exits.
        // A separate close reports only audio retirement or broker teardown.
        broker.join().map_err(|_| {
            io::Error::other("Video decoder broker stopped without confirming retirement")
        })?
    }
}

impl Drop for VideoView {
    fn drop(&mut self) {
        self.cancel();
        let _ = self.join();
    }
}

struct NotifyFinished {
    finished: Arc<AtomicBool>,
    wake: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl Drop for NotifyFinished {
    fn drop(&mut self) {
        // The receiver can consume this wake before the OS joins the thread.
        // Publish the completed cleanup transition before waking it.
        self.finished.store(true, Ordering::Release);
        (self.wake)();
    }
}

struct BrokerResult {
    playback: io::Result<()>,
    retired: io::Result<()>,
}

/// How long the helper may take to answer `request`, and whether the next pull still decodes
/// a seek's first frames, given whether this one would (`sought`): a seek and the pull after
/// it get [`SEEK`], every other request [`READ`]. A resize between them keeps the pull's.
fn request_limit(request: &DecoderRequest, sought: bool) -> (Duration, bool) {
    match request {
        DecoderRequest::Seek(_) => (SEEK, true),
        DecoderRequest::Pull(_) if sought => (SEEK, false),
        DecoderRequest::Pull(_) => (READ, false),
        DecoderRequest::Resize(_) => (READ, sought),
    }
}

/// What the broker opens: `file` in the `first` helper, then the other when the first
/// cannot open it, at the canvas size size delivers.
struct Opening {
    installation: VideoInstallation,
    file: CapturedFile,
    first: VideoWorker,
    session: SessionGeneration,
    size: Receiver<OutputBounds>,
}

fn run(
    opening: Opening,
    incoming: Receiver<DecoderRequest>,
    cancel: &Arc<AtomicBool>,
    publish: &impl Fn(Reply) -> io::Result<()>,
) -> BrokerResult {
    let Opening {
        installation,
        file,
        first,
        session,
        size,
    } = opening;
    let mut retirement = None;
    let playback = (|| {
        // The owners and the transports share one consuming capture wrapper.
        let source = CapturedVideoSource::new(file, false);
        let launch = |which, retirement: &mut Option<VideoRetirement>| {
            // Every playing video has its own helper process, bounded by its own memory limit
            // below; the number of video windows is the user's choice.
            let deadline = Instant::now() + STARTUP;
            // The platform helper also maps the system's media frameworks.
            let memory_bytes = match which {
                VideoWorker::Bundled => 512 * 1024 * 1024,
                VideoWorker::Platform => 1024 * 1024 * 1024,
            };
            let process = VideoProcess::launch(
                &installation,
                which,
                ResourcePolicy {
                    memory_bytes,
                    cpu: CpuBudget::NoAdditionalLimit,
                },
                cancel.clone(),
                deadline,
                source.clone(),
            )?;
            *retirement = Some(process.retirement());
            Ok::<_, io::Error>(process)
        };
        // The first helper starts while the viewer lays out its canvas; only opening the
        // video needs the canvas size. A closed viewer drops the sender.
        let process = launch(first, &mut retirement);
        let bounds = size
            .recv()
            .map_err(|_| io::Error::from(io::ErrorKind::Interrupted))?;
        let open = |process: io::Result<VideoProcess>| {
            VideoTransport::open(
                process?,
                source.clone(),
                session,
                bounds,
                VideoIo {
                    deadline: Instant::now() + STARTUP,
                    cancelled: cancel,
                },
            )
        };
        let mut transport = match open(process) {
            Ok(transport) => transport,
            Err(error) => {
                let platform = installation.platform_worker().is_some();
                let Some(second) = fallback_worker(first, &error, platform) else {
                    return Err(error);
                };
                // The first helper retires before the second launches.
                if let Some(finished) = retirement.take() {
                    finished.wait(Instant::now() + STARTUP)?;
                }
                open(launch(second, &mut retirement))
                    .map_err(|later| both_failed(first, error, later))?
            }
        };
        publish(Reply::Opened(transport.identity(), transport.metadata()))?;
        let mut sought = false;
        while let Ok(request) = incoming.recv() {
            if cancel.load(Ordering::Acquire) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let limit;
            (limit, sought) = request_limit(&request, sought);
            let io = VideoIo {
                deadline: Instant::now() + limit,
                cancelled: cancel,
            };
            let reply = match request {
                DecoderRequest::Pull(credit) => {
                    DecoderReply::Pulled(premultiplied(transport.pull(credit, io)?))
                }
                DecoderRequest::Seek(position) => {
                    transport.seek(position, io)?;
                    DecoderReply::Sought(transport.identity())
                }
                DecoderRequest::Resize(bounds) => {
                    transport.resize(bounds, io)?;
                    DecoderReply::Resized(transport.identity())
                }
            };
            publish(Reply::Finished(reply))?;
        }
        if cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        transport.close(VideoIo {
            deadline: Instant::now() + READ,
            cancelled: cancel,
        })
    })();
    // Transport and both pipe ends have been retired before waiting here.
    // The receipt keeps source and capacity owned until the actual OS result.
    let retired = retirement
        .as_ref()
        .map_or(Ok(()), |finished| finished.wait(Instant::now() + RETIRE));
    // A helper that stopped during playback: its confirmed exit status says why.
    let playback = match &retirement {
        Some(finished) => playback.map_err(|error| finished.explain(error)),
        None => playback,
    };
    BrokerResult { playback, retired }
}

#[cfg(test)]
#[path = "video_actor_resize_tests.rs"]
pub(crate) mod resize_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use midnight_media_host::{
        AudioPause, DeviceClock, Playback,
        video_transport::{AudioDemand, AudioTrack, PcmBlock, PullCredit, SeekEpoch},
    };
    use std::cell::{Cell, RefCell};

    thread_local! {
        /// The samples the test device accepted on this test's thread.
        static WRITTEN: RefCell<Vec<i16>> = const { RefCell::new(Vec::new()) };
    }

    /// Accepts and keeps every frame queued, recording its samples.
    struct Recording;

    impl AudioSink for Recording {
        fn start(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn pause(&mut self) -> io::Result<AudioPause> {
            Ok(AudioPause::Retained(self.sample_clock()?))
        }
        fn reset(&mut self) -> io::Result<()> {
            WRITTEN.with_borrow_mut(Vec::clear);
            Ok(())
        }
        fn write(&mut self, interleaved: &[i16]) -> io::Result<usize> {
            WRITTEN.with_borrow_mut(|written| written.extend_from_slice(interleaved));
            Ok(interleaved.len() / 2)
        }
        fn sample_clock(&mut self) -> io::Result<DeviceClock> {
            Ok(DeviceClock {
                played_frames: 0,
                queued_frames: WRITTEN.with_borrow(Vec::len) / 2,
            })
        }
    }

    fn recording() -> io::Result<Box<dyn AudioSink>> {
        Ok(Box::new(Recording))
    }

    #[test]
    fn pulled_frames_reach_the_worker_premultiplied_and_opaque_pixels_unchanged() {
        let frame = |rgba: Vec<u8>| VideoFrame {
            presentation: Duration::ZERO,
            width: rgba.len() as u32 / 4,
            height: 1,
            rgba: rgba.into(),
        };
        let opaque: Vec<u8> = (0..=255)
            .flat_map(|value| [value, 255 - value, 7, 255])
            .collect();
        let (translucent, opaque_frame) = (
            frame(vec![255, 0, 128, 128, 9, 9, 9, 0]),
            frame(opaque.clone()),
        );
        // The transport keeps both buffers to read later frames into.
        let kept = [translucent.rgba.clone(), opaque_frame.rgba.clone()];
        let pulled = premultiplied(PullResult {
            identity: VideoIdentity {
                session: SessionGeneration(NonZeroU64::new(1).unwrap()),
                epoch: SeekEpoch(NonZeroU64::new(1).unwrap()),
            },
            frames: vec![translucent, opaque_frame],
            pcm: None,
            end_of_media: false,
        });
        assert_eq!(&*pulled.frames[0].rgba, &[128, 0, 64, 128, 0, 0, 0, 0]);
        assert_eq!(&*pulled.frames[1].rgba, &opaque[..]);
        // The premultiplied frame is a copy; the kept buffer keeps the helper's pixels. The
        // opaque frame still shares its buffer.
        assert_eq!(&*kept[0], &[255, 0, 128, 128, 9, 9, 9, 0]);
        assert!(!Arc::ptr_eq(&kept[0], &pulled.frames[0].rgba));
        assert!(Arc::ptr_eq(&kept[1], &pulled.frames[1].rgba));
    }

    #[test]
    fn a_playing_view_waits_for_its_next_frame_from_one_to_twelve_milliseconds() {
        let mut view = VideoView::finished_for_test(MediaSessionId(6));
        assert_eq!(view.delay(), None, "an opening video waits for nothing");
        for phase in [MediaPhase::Playing, MediaPhase::Buffering] {
            view.presentation.phase = phase;
            view.next_frame_at = None;
            assert_eq!(view.delay(), Some(TICK), "without a frame queued");
            view.next_frame_at = Some(Instant::now() - Duration::from_millis(5));
            assert_eq!(view.delay(), Some(MIN_WAIT), "a frame already due");
            view.next_frame_at = Some(Instant::now() + Duration::from_secs(1));
            assert_eq!(view.delay(), Some(TICK), "a frame far ahead");
            let due = Duration::from_millis(6);
            view.next_frame_at = Some(Instant::now() + due);
            let delay = view.delay().unwrap();
            assert!((MIN_WAIT..=due).contains(&delay), "{delay:?}");
        }
        view.presentation.phase = MediaPhase::Paused;
        assert_eq!(view.delay(), None);
    }

    #[test]
    fn the_view_holds_precise_timers_exactly_while_the_video_plays() {
        let (mut view, replies, requests) =
            VideoView::brokered_for_test(MediaSessionId(7), Arc::default(), || {
                panic!("a video without an audio track opens no device")
            });
        let identity = VideoIdentity {
            session: SessionGeneration(NonZeroU64::new(7).unwrap()),
            epoch: SeekEpoch(NonZeroU64::new(1).unwrap()),
        };
        let metadata = VideoMetadata {
            duration: Some(Duration::from_secs(4)),
            width: 2,
            height: 1,
            audio: AudioTrack::Absent,
        };
        replies.send(Reply::Opened(identity, metadata)).unwrap();
        view.poll().unwrap();
        assert!(view.timers.is_none(), "opening");
        assert!(matches!(requests.try_recv(), Ok(DecoderRequest::Pull(_))));
        let frame = VideoFrame {
            presentation: Duration::ZERO,
            width: 2,
            height: 1,
            rgba: vec![0; 8].into(),
        };
        replies
            .send(Reply::Finished(DecoderReply::Pulled(PullResult {
                identity,
                frames: vec![frame],
                pcm: None,
                end_of_media: false,
            })))
            .unwrap();
        view.poll().unwrap();
        assert!(view.timers.is_none(), "paused on the first frame");
        for (id, playing) in [(1, true), (2, false), (3, true)] {
            let control = MediaControl {
                session: MediaSessionId(7),
                id: MediaControlId(id),
                action: MediaAction::SetPlaying(playing),
            };
            assert!(view.apply_control(control).unwrap());
            view.poll().unwrap();
            let _ = requests.try_recv();
            assert_eq!(view.timers.is_some(), playing, "control {id}");
        }
        view.cancel();
        assert!(view.timers.is_none(), "a closed video releases them");
    }

    #[test]
    fn a_video_plays_as_it_opens_and_its_details_follow_its_first_frame() {
        let (mut view, replies, requests) =
            VideoView::brokered_for_test(MediaSessionId(9), Arc::default(), || {
                panic!("a video without an audio track opens no device")
            });
        // As `start` makes every view; 6 MB over 4 s.
        view.wants_play = true;
        view.source_bytes = 6_000_000;
        let identity = VideoIdentity {
            session: SessionGeneration(NonZeroU64::new(9).unwrap()),
            epoch: SeekEpoch(NonZeroU64::new(1).unwrap()),
        };
        let metadata = VideoMetadata {
            duration: Some(Duration::from_secs(4)),
            width: 1280,
            height: 720,
            audio: AudioTrack::Absent,
        };
        replies.send(Reply::Opened(identity, metadata)).unwrap();
        let opened = view.poll().unwrap().unwrap();
        assert!(opened.snapshot.playing, "Play/Pause shows Pause at once");
        assert_eq!(opened.status, None, "the status line still says Opening…");
        // Frames 40 ms apart, as many as each pull asks for, until five (the queue) arrived.
        let mut sent = 0;
        let mut first = None;
        while sent < 5 {
            let Ok(DecoderRequest::Pull(credit)) = requests.try_recv() else {
                panic!("a pull after {sent} frames");
            };
            let count = u64::from(credit.video_frames).min(5 - sent);
            let frames = (sent..sent + count)
                .map(|index| VideoFrame {
                    presentation: Duration::from_micros(index * 40_000),
                    width: 2,
                    height: 1,
                    rgba: vec![0; 8].into(),
                })
                .collect();
            replies
                .send(Reply::Finished(DecoderReply::Pulled(PullResult {
                    identity,
                    frames,
                    pcm: None,
                    end_of_media: false,
                })))
                .unwrap();
            sent += count;
            let update = view.poll().unwrap().unwrap();
            first.get_or_insert(update);
        }
        let first = first.unwrap();
        assert!(first.frame.is_some());
        assert!(matches!(
            first.snapshot.phase,
            MediaPhase::Playing | MediaPhase::Buffering
        ));
        assert!(view.timers.is_some(), "it plays without a click on Play");
        // The size and bitrate with the first frame; the rate once four intervals are seen.
        let status = first.status.expect("the details replace Opening…");
        assert!(status.starts_with("1280 × 720 pixels · "), "{status}");
        assert!(status.ends_with("12.0 Mbit/s"), "{status}");
        assert_eq!(view.status, "1280 × 720 pixels · 25 fps · 12.0 Mbit/s");
    }

    #[test]
    fn a_seek_and_the_pull_after_it_may_take_thirty_seconds() {
        let pull = DecoderRequest::Pull(PullCredit {
            video_frames: 1,
            audio: AudioDemand::Discard,
        });
        let seek = DecoderRequest::Seek(Duration::from_secs(60));
        let resize = DecoderRequest::Resize(OutputBounds {
            width: 2,
            height: 1,
        });
        assert_eq!(request_limit(&pull, false), (READ, false));
        assert_eq!(request_limit(&seek, false), (SEEK, true));
        assert_eq!(request_limit(&resize, true), (READ, true));
        assert_eq!(request_limit(&pull, true), (SEEK, false));
        assert_eq!(SEEK, Duration::from_secs(30));
    }

    fn pulled(identity: VideoIdentity, first_frame: u64, frames: Vec<VideoFrame>) -> Reply {
        Reply::Finished(DecoderReply::Pulled(PullResult {
            identity,
            frames,
            pcm: Some(PcmBlock {
                first_frame,
                samples: vec![8000; 8].into_boxed_slice(),
            }),
            end_of_media: false,
        }))
    }

    #[test]
    fn the_window_volume_reaches_the_audio_written_for_its_video() {
        let volume = Arc::new(AudioVolume::default());
        let (mut view, replies, requests) =
            VideoView::brokered_for_test(MediaSessionId(1), volume.clone(), recording);
        let identity = VideoIdentity {
            session: SessionGeneration(NonZeroU64::new(1).unwrap()),
            epoch: SeekEpoch(NonZeroU64::new(1).unwrap()),
        };
        let metadata = VideoMetadata {
            duration: Some(Duration::from_secs(4)),
            width: 2,
            height: 1,
            audio: AudioTrack::Qualified,
        };
        replies.send(Reply::Opened(identity, metadata)).unwrap();
        let opened = view.poll().unwrap().unwrap();
        assert!(
            opened.snapshot.audio,
            "the controls learn that it has sound"
        );
        assert!(matches!(requests.try_recv(), Ok(DecoderRequest::Pull(_))));
        let frame = VideoFrame {
            presentation: Duration::ZERO,
            width: 2,
            height: 1,
            rgba: vec![0; 8].into(),
        };
        replies.send(pulled(identity, 0, vec![frame])).unwrap();

        // The window's level, set while the first block waits, scales it.
        volume.set(50, false).unwrap();
        let play = MediaControl {
            session: MediaSessionId(1),
            id: MediaControlId(1),
            action: MediaAction::SetPlaying(true),
        };
        assert!(view.apply_control(play).unwrap());
        view.poll().unwrap();
        assert_eq!(WRITTEN.with_borrow(Vec::clone), [1000; 8]);

        // Muting during playback silences the next block at once.
        assert!(matches!(requests.try_recv(), Ok(DecoderRequest::Pull(_))));
        replies.send(pulled(identity, 4, Vec::new())).unwrap();
        volume.set(50, true).unwrap();
        view.poll().unwrap();
        assert_eq!(WRITTEN.with_borrow(|written| written[8..].to_vec()), [0; 8]);
    }

    #[test]
    fn a_video_whose_only_output_goes_away_plays_on_silently_and_says_why() {
        thread_local! {
            static OPENED: Cell<u32> = const { Cell::new(0) };
            static REMOVED: Cell<bool> = const { Cell::new(false) };
        }
        /// Plays nothing and fails as a removed device does once `REMOVED` is set.
        struct Removable;
        impl AudioSink for Removable {
            fn start(&mut self) -> io::Result<()> {
                Ok(())
            }
            fn pause(&mut self) -> io::Result<AudioPause> {
                Ok(AudioPause::Retained(self.sample_clock()?))
            }
            fn reset(&mut self) -> io::Result<()> {
                Ok(())
            }
            fn write(&mut self, interleaved: &[i16]) -> io::Result<usize> {
                Ok(interleaved.len() / 2)
            }
            fn sample_clock(&mut self) -> io::Result<DeviceClock> {
                if REMOVED.get() {
                    return Err(io::Error::new(
                        io::ErrorKind::NotConnected,
                        "audio device removed",
                    ));
                }
                Ok(DeviceClock::default())
            }
        }
        /// The computer's only output: once it is gone, none opens.
        fn only_output() -> io::Result<Box<dyn AudioSink>> {
            OPENED.set(OPENED.get() + 1);
            if OPENED.get() > 1 {
                return Err(io::Error::new(
                    io::ErrorKind::NotConnected,
                    "no audio output device",
                ));
            }
            Ok(Box::new(Removable))
        }

        let (mut view, replies, requests) =
            VideoView::brokered_for_test(MediaSessionId(3), Arc::default(), only_output);
        let identity = VideoIdentity {
            session: SessionGeneration(NonZeroU64::new(3).unwrap()),
            epoch: SeekEpoch(NonZeroU64::new(1).unwrap()),
        };
        let metadata = VideoMetadata {
            duration: Some(Duration::from_secs(4)),
            width: 2,
            height: 1,
            audio: AudioTrack::Qualified,
        };
        replies.send(Reply::Opened(identity, metadata)).unwrap();
        assert!(view.poll().unwrap().unwrap().snapshot.audio);
        assert!(matches!(requests.try_recv(), Ok(DecoderRequest::Pull(_))));
        let frame = VideoFrame {
            presentation: Duration::ZERO,
            width: 2,
            height: 1,
            rgba: vec![0; 8].into(),
        };
        replies.send(pulled(identity, 0, vec![frame])).unwrap();
        let play = MediaControl {
            session: MediaSessionId(3),
            id: MediaControlId(1),
            action: MediaAction::SetPlaying(true),
        };
        assert!(view.apply_control(play).unwrap());
        view.poll().unwrap();
        assert!(matches!(requests.try_recv(), Ok(DecoderRequest::Pull(_))));
        replies.send(pulled(identity, 4, Vec::new())).unwrap();

        REMOVED.set(true);
        let update = view.poll().unwrap().unwrap();
        assert!(!update.snapshot.audio, "the volume controls are disabled");
        assert_eq!(
            update.status.as_deref(),
            Some("Audio output unavailable: no audio output device · 2 × 1 pixels")
        );
        assert!(matches!(update.snapshot.phase, MediaPhase::Seeking));
        assert!(update.snapshot.playing);
        assert!(matches!(requests.try_recv(), Ok(DecoderRequest::Seek(_))));
        assert_eq!(OPENED.get(), 2);
    }

    #[test]
    fn a_video_without_sound_reports_none() {
        let (mut view, replies, _requests) =
            VideoView::brokered_for_test(MediaSessionId(2), Arc::default(), || {
                panic!("a video without an audio track opens no device")
            });
        let identity = VideoIdentity {
            session: SessionGeneration(NonZeroU64::new(2).unwrap()),
            epoch: SeekEpoch(NonZeroU64::new(1).unwrap()),
        };
        let metadata = VideoMetadata {
            duration: Some(Duration::from_secs(4)),
            width: 2,
            height: 1,
            audio: AudioTrack::Absent,
        };
        replies.send(Reply::Opened(identity, metadata)).unwrap();
        view.poll().unwrap();
        assert!(!view.presentation().audio);
    }

    #[test]
    fn a_newer_play_intent_cannot_acknowledge_an_unsettled_seek() {
        let mut playback = Playback::video_only(Duration::ZERO);
        let mut progress = ControlProgress::default();
        let seek = playback.seek(Duration::from_secs(1)).unwrap();
        progress.admit(MediaControlId(1));
        progress.seek(MediaControlId(1), seek.epoch);
        progress.admit(MediaControlId(2));
        progress.pending_play = Some(MediaControlId(2));

        let mut snapshot = opening(MediaSessionId(4));
        progress.settle(playback.snapshot(), &mut snapshot);
        assert_eq!(snapshot.control, MediaControlId(0));

        assert!(
            playback
                .acknowledge_seek(seek.epoch, Instant::now())
                .unwrap()
        );
        progress.settle(playback.snapshot(), &mut snapshot);
        assert_eq!(snapshot.control, MediaControlId(2));
    }

    #[test]
    fn replacement_seek_only_settles_after_its_own_epoch() {
        let mut playback = Playback::video_only(Duration::ZERO);
        let mut progress = ControlProgress::default();
        progress.admit(MediaControlId(1));
        let first = playback.seek(Duration::from_secs(1)).unwrap();
        progress.seek(MediaControlId(1), first.epoch);
        progress.admit(MediaControlId(2));
        let last = playback.seek(Duration::from_secs(2)).unwrap();
        progress.seek(MediaControlId(2), last.epoch);
        let mut snapshot = opening(MediaSessionId(5));

        assert!(
            !playback
                .acknowledge_seek(first.epoch, Instant::now())
                .unwrap()
        );
        progress.settle(playback.snapshot(), &mut snapshot);
        assert_eq!(snapshot.control, MediaControlId(0));
        assert!(
            playback
                .acknowledge_seek(last.epoch, Instant::now())
                .unwrap()
        );
        progress.settle(playback.snapshot(), &mut snapshot);
        assert_eq!(snapshot.control, MediaControlId(2));
        assert_eq!(snapshot.position, Duration::from_secs(2));

        progress.admit(MediaControlId(3));
        let failed = playback.seek(Duration::from_secs(3)).unwrap();
        progress.seek(MediaControlId(3), failed.epoch);
        progress.fail(&mut snapshot, "source unavailable".into());
        assert_eq!(snapshot.control, MediaControlId(3));
        assert_eq!(snapshot.position, Duration::from_secs(2));
        assert_eq!(
            snapshot.phase,
            MediaPhase::Failed("source unavailable".into())
        );
    }
}
