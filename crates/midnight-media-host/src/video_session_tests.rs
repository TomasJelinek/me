use super::*;
use crate::video_transport::{SeekEpoch, SessionGeneration};
use crate::{AudioPause, DeviceClock, PCM_CHANNELS, PCM_RATE};
use std::{cell::Cell, num::NonZeroU64, rc::Rc, sync::Arc};

fn identity(session: u64, epoch: u64) -> VideoIdentity {
    VideoIdentity {
        session: SessionGeneration(NonZeroU64::new(session).unwrap()),
        epoch: SeekEpoch(NonZeroU64::new(epoch).unwrap()),
    }
}

fn session() -> VideoSession {
    VideoSession::new(
        identity(2, 1),
        VideoMetadata {
            duration: Some(Duration::from_secs(4)),
            width: 2,
            height: 1,
            audio: AudioTrack::Absent,
        },
        Arc::default(),
        || panic!("silent media does not open a native device"),
    )
}

fn frame_at(seconds: u64) -> VideoFrame {
    VideoFrame {
        presentation: Duration::from_secs(seconds),
        width: 2,
        height: 1,
        rgba: vec![0xff; 8].into(),
    }
}

fn pull(identity: VideoIdentity, frame: VideoFrame) -> DecoderReply {
    DecoderReply::Pulled(PullResult {
        identity,
        frames: vec![frame],
        pcm: None,
        end_of_media: false,
    })
}

#[test]
fn later_seek_replaces_the_queued_target_and_discards_in_flight_pixels() {
    let now = Instant::now();
    let stopped = AtomicBool::new(false);
    let mut session = session();
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Pull(_))
    ));
    session.seek(Duration::from_secs(1)).unwrap();
    session.seek(Duration::from_secs(2)).unwrap();
    assert!(session.next_request().is_none());
    session
        .accept(pull(identity(2, 1), frame_at(0)), now)
        .unwrap();
    assert!(session.tick(now, &stopped).unwrap().frame.is_none());
    assert!(
        matches!(session.next_request(), Some(DecoderRequest::Seek(value))
        if value == Duration::from_secs(2))
    );
    session
        .accept(DecoderReply::Sought(identity(2, 2)), now)
        .unwrap();
    session.next_request().unwrap();
    session
        .accept(pull(identity(2, 2), frame_at(2)), now)
        .unwrap();
    let tick = session.tick(now, &stopped).unwrap();
    assert_eq!(tick.identity, identity(2, 2));
    assert_eq!(tick.frame.unwrap().presentation, Duration::from_secs(2));
}

#[test]
fn a_reused_seek_epoch_from_a_closed_session_cannot_supply_a_frame() {
    let now = Instant::now();
    let stopped = AtomicBool::new(false);
    let mut session = session();
    session.next_request().unwrap();
    session
        .accept(pull(identity(1, 1), frame_at(0)), now)
        .unwrap();
    assert!(session.tick(now, &stopped).unwrap().frame.is_none());
    session
        .accept(pull(identity(2, 1), frame_at(0)), now)
        .unwrap();
    assert!(session.tick(now, &stopped).unwrap().frame.is_some());
}

#[test]
fn exhausted_audio_advances_the_clock_before_the_video_queue_reaches_eof() {
    use crate::{AudioPause, DeviceClock};

    struct EmptySink;
    impl AudioSink for EmptySink {
        fn start(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn pause(&mut self) -> io::Result<AudioPause> {
            Ok(AudioPause::Retained(DeviceClock::default()))
        }
        fn reset(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn write(&mut self, _: &[i16]) -> io::Result<usize> {
            Ok(0)
        }
        fn sample_clock(&mut self) -> io::Result<DeviceClock> {
            Ok(DeviceClock::default())
        }
    }

    let start = Instant::now();
    let stopped = AtomicBool::new(false);
    let mut session = VideoSession::new(
        identity(2, 1),
        VideoMetadata {
            duration: None,
            width: 2,
            height: 1,
            audio: AudioTrack::Qualified,
        },
        Arc::default(),
        || Ok(Box::new(EmptySink)),
    );
    session.play(start).unwrap();
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Pull(PullCredit {
            audio: AudioDemand::Frames(_),
            ..
        }))
    ));
    session
        .accept(
            DecoderReply::Pulled(PullResult {
                identity: identity(2, 1),
                frames: vec![frame_at(0), frame_at(2), frame_at(3), frame_at(4)],
                pcm: None,
                end_of_media: false,
            }),
            start,
        )
        .unwrap();
    assert_eq!(
        session
            .tick(start, &stopped)
            .unwrap()
            .frame
            .unwrap()
            .presentation,
        Duration::ZERO
    );
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Pull(PullCredit {
            audio: AudioDemand::Discard,
            ..
        }))
    ));
    let later = session
        .tick(start + Duration::from_secs(2), &stopped)
        .unwrap();
    assert_eq!(later.frame.unwrap().presentation, Duration::from_secs(2));
    assert!(!later.finished);
}

#[test]
fn a_playing_tick_tells_how_far_ahead_the_next_frame_is() {
    let start = Instant::now();
    let cancelled = AtomicBool::new(false);
    let mut session = session();
    session.next_request().unwrap();
    session
        .accept(pull(identity(2, 1), frame_at(0)), start)
        .unwrap();
    let preview = session.tick(start, &cancelled).unwrap();
    assert!(preview.frame.is_some());
    assert_eq!(preview.next_frame, None, "nothing is due while paused");
    session.play(start).unwrap();
    session.next_request().unwrap();
    session
        .accept(pull(identity(2, 1), frame_at(1)), start)
        .unwrap();
    let waiting = session
        .tick(start + Duration::from_millis(250), &cancelled)
        .unwrap();
    assert!(waiting.frame.is_none());
    assert_eq!(waiting.next_frame, Some(Duration::from_millis(750)));
    let shown = session
        .tick(start + Duration::from_secs(1), &cancelled)
        .unwrap();
    assert_eq!(shown.frame.unwrap().presentation, Duration::from_secs(1));
    assert_eq!(shown.next_frame, None, "no frame is queued");
}

/// Takes every write; the device has played as many frames as the test sets, at most those
/// written.
struct PeriodSink {
    played: Rc<Cell<u64>>,
    written: u64,
}

impl AudioSink for PeriodSink {
    fn start(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn pause(&mut self) -> io::Result<AudioPause> {
        Ok(AudioPause::Retained(self.sample_clock()?))
    }
    fn reset(&mut self) -> io::Result<()> {
        self.written = 0;
        Ok(())
    }
    fn write(&mut self, interleaved: &[i16]) -> io::Result<usize> {
        self.written += (interleaved.len() / PCM_CHANNELS) as u64;
        Ok(interleaved.len() / PCM_CHANNELS)
    }
    fn sample_clock(&mut self) -> io::Result<DeviceClock> {
        let played = self.played.get().min(self.written);
        Ok(DeviceClock {
            played_frames: played,
            queued_frames: (self.written - played) as usize,
        })
    }
}

#[test]
fn frames_between_audio_periods_are_presented_on_time_but_never_far_ahead_of_the_sound() {
    let start = Instant::now();
    let cancelled = AtomicBool::new(false);
    let played = Rc::new(Cell::new(0));
    let mut session = VideoSession::new(
        identity(2, 1),
        metadata(AudioTrack::Qualified),
        Arc::default(),
        {
            let played = played.clone();
            move || {
                Ok(Box::new(PeriodSink {
                    played: played.clone(),
                    written: 0,
                }))
            }
        },
    );
    let at = |millis| VideoFrame {
        presentation: Duration::from_millis(millis),
        ..frame_at(0)
    };
    session.next_request().unwrap();
    session
        .accept(
            DecoderReply::Pulled(PullResult {
                identity: identity(2, 1),
                frames: vec![at(0), at(15), at(32), at(70)],
                pcm: Some(crate::video_transport::PcmBlock {
                    first_frame: 0,
                    samples: vec![0; MAX_PCM_BLOCK_FRAMES * PCM_CHANNELS].into_boxed_slice(),
                }),
                end_of_media: false,
            }),
            start,
        )
        .unwrap();
    assert!(session.tick(start, &cancelled).unwrap().frame.is_some());
    session.play(start).unwrap();
    session.tick(start, &cancelled).unwrap();
    // The device takes 10 ms periods: the clock reads 10 ms from 10 ms to 20 ms.
    let period = u64::from(PCM_RATE) / 100;
    played.set(period);
    let advanced = session
        .tick(start + Duration::from_millis(10), &cancelled)
        .unwrap();
    assert_eq!(advanced.playback.position, Duration::from_millis(10));
    assert!(advanced.frame.is_none());
    assert_eq!(advanced.next_frame, Some(Duration::from_millis(5)));
    let between = session
        .tick(start + Duration::from_millis(16), &cancelled)
        .unwrap();
    assert_eq!(between.playback.position, Duration::from_millis(10));
    assert_eq!(
        between.frame.unwrap().presentation,
        Duration::from_millis(15)
    );
    assert_eq!(between.next_frame, Some(Duration::from_millis(16)));
    // A device that stops taking samples holds the picture one period past the sound.
    let stalled = session
        .tick(start + Duration::from_millis(40), &cancelled)
        .unwrap();
    assert!(stalled.frame.is_none());
    assert_eq!(stalled.next_frame, Some(Duration::from_millis(12)));
    played.set(4 * period);
    let resumed = session
        .tick(start + Duration::from_millis(41), &cancelled)
        .unwrap();
    assert_eq!(
        resumed.frame.unwrap().presentation,
        Duration::from_millis(32)
    );
    // Paused, frames wait for the sound again.
    session.pause(start + Duration::from_millis(42)).unwrap();
    let paused = session
        .tick(start + Duration::from_millis(80), &cancelled)
        .unwrap();
    assert!(paused.frame.is_none());
    assert_eq!(paused.next_frame, None);
}

fn credit(request: Option<DecoderRequest>) -> (u8, u16) {
    match request {
        Some(DecoderRequest::Pull(PullCredit {
            video_frames,
            audio: AudioDemand::Frames(pcm),
        })) => (video_frames, pcm.get()),
        _ => panic!("expected a pull with PCM credit"),
    }
}

/// A pull's reply: `frames` and `count` PCM frames from `first_frame`.
fn pcm_reply(frames: Vec<VideoFrame>, first_frame: u64, count: usize) -> DecoderReply {
    DecoderReply::Pulled(PullResult {
        identity: identity(2, 1),
        frames,
        pcm: Some(crate::video_transport::PcmBlock {
            first_frame,
            samples: vec![0; count * PCM_CHANNELS].into_boxed_slice(),
        }),
        end_of_media: false,
    })
}

#[test]
fn a_playing_session_refills_its_sound_before_it_asks_for_frames() {
    let start = Instant::now();
    let cancelled = AtomicBool::new(false);
    let mut session = VideoSession::new(
        identity(2, 1),
        metadata(AudioTrack::Qualified),
        Arc::default(),
        || {
            Ok(Box::new(PeriodSink {
                played: Rc::default(),
                written: 0,
            }))
        },
    );
    // Each pull asks for the sound there is room for below the target, at most one block.
    let room = |session: &VideoSession| {
        let queued = session.player.snapshot().host_queued_frames;
        (PCM_TARGET - queued).min(MAX_PCM_BLOCK_FRAMES) as u16
    };
    // The decoder answers with less than it was asked for, as at the start of a track, so
    // that the session needs several pulls to buffer half a second.
    const ANSWERED: usize = 4_800;
    // The first picture comes alone, paused or playing.
    assert_eq!(credit(session.next_request()), (1, room(&session)));
    session
        .accept(pcm_reply(vec![frame_at(0)], 0, ANSWERED), start)
        .unwrap();
    session.play(start).unwrap();
    assert!(session.tick(start, &cancelled).unwrap().frame.is_some());
    // With less than half a second of sound buffered, a pull asks for PCM alone: the
    // decoder would send it only after the frames.
    let mut written = ANSWERED as u64;
    while written < SOUND_AHEAD as u64 {
        assert_eq!(credit(session.next_request()), (0, room(&session)));
        session
            .accept(pcm_reply(Vec::new(), written, ANSWERED), start)
            .unwrap();
        written += ANSWERED as u64;
    }
    // Then one frame a pull, so that each arrives as soon as it is decoded, with the PCM
    // there is room for.
    assert_eq!(credit(session.next_request()), (1, room(&session)));
    session
        .accept(pcm_reply(vec![frame_at(1)], written, ANSWERED), start)
        .unwrap();
    let playback = session.tick(start, &cancelled).unwrap().playback;
    let buffered = playback.host_queued_frames + playback.audio.unwrap().queued_frames;
    assert_eq!(buffered, written as usize + ANSWERED);
    assert_eq!(credit(session.next_request()), (1, room(&session)));
}

#[test]
fn one_pull_brings_up_to_half_a_second_of_sound() {
    // On a slow or busy computer a pull's round trip took longer than 100 ms, the most sound a
    // pull brought before, and the sound could never catch up.
    assert_eq!(MAX_PCM_BLOCK_FRAMES, PCM_RATE as usize / 2);
    let mut session = period_session(&Rc::default());
    assert_eq!(
        credit(session.next_request()),
        (1, MAX_PCM_BLOCK_FRAMES as u16)
    );
}

/// A session whose audio output is a `PeriodSink` that has played what `played` holds.
fn period_session(played: &Rc<Cell<u64>>) -> VideoSession {
    let played = played.clone();
    VideoSession::new(
        identity(2, 1),
        metadata(AudioTrack::Qualified),
        Arc::default(),
        move || {
            Ok(Box::new(PeriodSink {
                played: played.clone(),
                written: 0,
            }))
        },
    )
}

/// A helper that answers every pull at once: the next frames of a video at `rate` frames a
/// second, and as much PCM as the pull asks for.
struct InstantClip {
    rate: u64,
    frames: u64,
    pcm: u64,
}

impl InstantClip {
    fn new(rate: u64) -> Self {
        Self {
            rate,
            frames: 0,
            pcm: 0,
        }
    }

    fn answer(&mut self, request: Option<DecoderRequest>) -> (u8, DecoderReply) {
        let Some(DecoderRequest::Pull(credit)) = request else {
            panic!("expected a pull");
        };
        let frames = (0..credit.video_frames)
            .map(|_| {
                let presentation = Duration::from_micros(self.frames * 1_000_000 / self.rate);
                self.frames += 1;
                VideoFrame {
                    presentation,
                    ..frame_at(0)
                }
            })
            .collect();
        let pcm = match credit.audio {
            AudioDemand::Frames(count) => {
                let first_frame = self.pcm;
                self.pcm += u64::from(count.get());
                Some(crate::video_transport::PcmBlock {
                    first_frame,
                    samples: vec![0; usize::from(count.get()) * PCM_CHANNELS].into_boxed_slice(),
                })
            }
            AudioDemand::Discard => None,
        };
        let reply = DecoderReply::Pulled(PullResult {
            identity: identity(2, 1),
            frames,
            pcm,
            end_of_media: false,
        });
        (credit.video_frames, reply)
    }
}

/// Play `session` from its first frame until the host's sound reaches `PCM_TARGET`, with every
/// pull answered by `clip` at `now`; the device takes no more than it holds.
fn fill_to_the_target(session: &mut VideoSession, clip: &mut InstantClip, now: Instant) {
    let cancelled = AtomicBool::new(false);
    let (_, preview) = clip.answer(session.next_request());
    session.accept(preview, now).unwrap();
    assert!(session.tick(now, &cancelled).unwrap().frame.is_some());
    session.play(now).unwrap();
    session.tick(now, &cancelled).unwrap();
    while session.player.snapshot().host_queued_frames < PCM_TARGET {
        let (_, reply) = clip.answer(session.next_request());
        session.accept(reply, now).unwrap();
        session.tick(now, &cancelled).unwrap();
    }
    assert_eq!(session.player.snapshot().host_queued_frames, PCM_TARGET);
}

#[test]
fn with_its_sound_at_the_target_a_session_asks_for_frames_without_pcm() {
    let start = Instant::now();
    // The device takes nothing, so the host queue only fills.
    let mut session = period_session(&Rc::default());
    let mut clip = InstantClip::new(60);
    fill_to_the_target(&mut session, &mut clip, start);
    // The frames asked for meanwhile were shown: the video queue is empty, the sound full.
    session.queued.clear();
    for _ in 0..VIDEO_QUEUE {
        let request = session.next_request();
        assert!(
            matches!(
                request,
                Some(DecoderRequest::Pull(PullCredit {
                    video_frames: 1,
                    audio: AudioDemand::Discard,
                }))
            ),
            "a frame without PCM"
        );
        let (_, reply) = clip.answer(request);
        session.accept(reply, start).unwrap();
    }
    // With both queues full, nothing is asked for.
    assert_eq!(session.queued.len(), VIDEO_QUEUE);
    assert!(session.next_request().is_none());
}

/// Every device period of 10 ms (WASAPI), 21 ms (PipeWire) and 25 ms (ALSA): a 60 fps video
/// gets its 60 frames a second and every one is shown. When PCM filled the host queue, a
/// frame could be asked for only after the device took a period from it: 40 a second at 25 ms.
#[test]
fn a_60_fps_video_is_pulled_at_its_rate_whatever_the_device_period() {
    for period_millis in [10u64, 21, 25] {
        let start = Instant::now();
        let cancelled = AtomicBool::new(false);
        let played = Rc::new(Cell::new(0));
        let mut session = period_session(&played);
        let mut clip = InstantClip::new(60);
        let (_, preview) = clip.answer(session.next_request());
        session.accept(preview, start).unwrap();
        assert!(session.tick(start, &cancelled).unwrap().frame.is_some());
        session.play(start).unwrap();
        let period_frames = u64::from(PCM_RATE) * period_millis / 1000;
        let (mut asked, mut shown) = (0usize, 0usize);
        for millis in 0..=2000u64 {
            let now = start + Duration::from_millis(millis);
            // The device takes a period of samples as each period ends.
            played.set(millis / period_millis * period_frames);
            shown += usize::from(session.tick(now, &cancelled).unwrap().frame.is_some());
            // A reply wakes the worker, which asks again at once.
            while let Some(request) = session.next_request() {
                let (frames, reply) = clip.answer(Some(request));
                asked += usize::from(frames);
                session.accept(reply, now).unwrap();
                shown += usize::from(session.tick(now, &cancelled).unwrap().frame.is_some());
            }
        }
        // Frames 1 to 120 are due in these two seconds (frame 0 was the preview).
        assert!(
            asked >= 120,
            "{period_millis} ms periods: {asked} frames asked for"
        );
        assert_eq!(
            shown, 120,
            "{period_millis} ms periods: {shown} frames shown"
        );
    }
}

#[test]
fn the_end_of_the_video_lets_its_sound_play_on() {
    let start = Instant::now();
    let cancelled = AtomicBool::new(false);
    let played = Rc::new(Cell::new(0));
    let mut session = period_session(&played);
    let mut clip = InstantClip::new(60);
    fill_to_the_target(&mut session, &mut clip, start);
    session.queued.clear();
    // A pull without PCM credit that ends the media ends only its video.
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Pull(PullCredit {
            video_frames: 1,
            audio: AudioDemand::Discard,
        }))
    ));
    session.accept(eof_reply(), start).unwrap();
    assert!(session.video_ended && !session.eof);
    assert!(
        session.next_request().is_none(),
        "no frame after the end, and the sound is at its target"
    );
    // Once the device has played some, PCM alone is asked for, until the audio ends too.
    played.set(MAX_PCM_BLOCK_FRAMES as u64);
    session
        .tick(start + Duration::from_millis(100), &cancelled)
        .unwrap();
    assert_eq!(credit(session.next_request()).0, 0);
    session.accept(eof_reply(), start).unwrap();
    assert!(session.eof && session.audio_ended);
    assert!(session.next_request().is_none());
    // A seek starts the video again.
    session.seek(Duration::ZERO).unwrap();
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Seek(_))
    ));
    session
        .accept(DecoderReply::Sought(identity(2, 2)), start)
        .unwrap();
    assert!(!session.video_ended && !session.eof);
}

#[test]
fn a_frame_short_pull_ends_the_video_and_the_sound_ends_the_media() {
    let start = Instant::now();
    let mut session = period_session(&Rc::default());
    // The first pull finds no frame but sound: the video has ended, the audio has not.
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Pull(PullCredit {
            video_frames: 1,
            audio: AudioDemand::Frames(_),
        }))
    ));
    session
        .accept(pcm_reply(Vec::new(), 0, MAX_PCM_BLOCK_FRAMES), start)
        .unwrap();
    assert!(session.video_ended && !session.eof);
    // Only PCM is asked for, and the reply without any ends the media.
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Pull(PullCredit {
            video_frames: 0,
            audio: AudioDemand::Frames(_),
        }))
    ));
    session.accept(eof_reply(), start).unwrap();
    assert!(session.eof && session.audio_ended);
    assert!(session.next_request().is_none());
}

/// A device that stops taking samples stops the presentation clock one period past the sound.
/// A frame that waits for it then gets no wake-up time once the clock has not moved for
/// `STALLED`, so the worker waits its longest tick instead of every millisecond.
#[test]
fn a_stalled_audio_clock_stops_setting_the_wake_up_time() {
    let start = Instant::now();
    let cancelled = AtomicBool::new(false);
    let played = Rc::new(Cell::new(0));
    let mut session = period_session(&played);
    let at = |millis| VideoFrame {
        presentation: Duration::from_millis(millis),
        ..frame_at(0)
    };
    session.next_request().unwrap();
    session
        .accept(
            DecoderReply::Pulled(PullResult {
                identity: identity(2, 1),
                frames: vec![at(0), at(21)],
                pcm: Some(crate::video_transport::PcmBlock {
                    first_frame: 0,
                    samples: vec![0; MAX_PCM_BLOCK_FRAMES * PCM_CHANNELS].into_boxed_slice(),
                }),
                end_of_media: false,
            }),
            start,
        )
        .unwrap();
    assert!(session.tick(start, &cancelled).unwrap().frame.is_some());
    session.play(start).unwrap();
    session.tick(start, &cancelled).unwrap();
    let tick = |session: &mut VideoSession, millis| {
        session
            .tick(start + Duration::from_millis(millis), &cancelled)
            .unwrap()
    };
    // 10 ms periods: at 10 ms the clock can run on to 20 ms, and the next period is expected
    // by then; the frame at 21 ms is 11 ms away.
    let period = u64::from(PCM_RATE) / 100;
    played.set(period);
    assert_eq!(
        tick(&mut session, 10).next_frame,
        Some(Duration::from_millis(11))
    );
    // The device is late: the frame is 1 ms past the clock, which waits for the sound.
    assert_eq!(
        tick(&mut session, 20).next_frame,
        Some(Duration::from_millis(1))
    );
    assert_eq!(
        tick(&mut session, 89).next_frame,
        Some(Duration::from_millis(1))
    );
    // 80 ms without an advance: stalled.
    let stalled = tick(&mut session, 90);
    assert!(stalled.frame.is_none());
    assert_eq!(stalled.next_frame, None);
    assert_eq!(tick(&mut session, 500).next_frame, None);
    // The device takes samples again, and the frame is shown.
    played.set(3 * period);
    assert_eq!(
        tick(&mut session, 501).frame.unwrap().presentation,
        Duration::from_millis(21)
    );
}

fn one_second_preview(now: Instant) -> VideoSession {
    let mut session = session();
    session.metadata.duration = Some(Duration::from_secs(1));
    session.next_request().unwrap();
    session
        .accept(pull(identity(2, 1), frame_at(0)), now)
        .unwrap();
    assert!(
        session
            .tick(now, &AtomicBool::new(false))
            .unwrap()
            .frame
            .is_some()
    );
    session
}

fn eof_reply() -> DecoderReply {
    DecoderReply::Pulled(PullResult {
        identity: identity(2, 1),
        frames: Vec::new(),
        pcm: None,
        end_of_media: true,
    })
}

#[test]
fn eof_keeps_the_last_frame_playing_until_the_known_duration() {
    let start = Instant::now();
    let cancelled = AtomicBool::new(false);
    let mut session = one_second_preview(start);
    session.play(start).unwrap();
    session.next_request().unwrap();
    let early = start + Duration::from_millis(20);
    session.accept(eof_reply(), early).unwrap();
    let tick = session.tick(early, &cancelled).unwrap();
    assert!(
        !tick.finished,
        "decoder EOF must not truncate the displayed final frame"
    );
    assert_eq!(tick.playback.state, PlaybackState::Playing);
    assert!(
        !session
            .tick(start + Duration::from_millis(999), &cancelled)
            .unwrap()
            .finished
    );
    let end = session
        .tick(start + Duration::from_secs(1), &cancelled)
        .unwrap();
    assert!(end.finished);
    assert_eq!(end.playback.position, Duration::from_secs(1));
    assert_eq!(end.playback.state, PlaybackState::Paused);
}

#[test]
fn eof_while_paused_keeps_the_preview_and_resumes_the_remaining_interval() {
    let start = Instant::now();
    let cancelled = AtomicBool::new(false);
    let mut session = one_second_preview(start);
    session.play(start).unwrap();
    session.next_request().unwrap();
    let paused_at = start + Duration::from_millis(20);
    session.pause(paused_at).unwrap();
    session.accept(eof_reply(), paused_at).unwrap();
    let resume_at = start + Duration::from_secs(5);
    let paused = session.tick(resume_at, &cancelled).unwrap();
    assert!(
        !paused.finished,
        "a late EOF reply must not end a paused preview"
    );
    assert_eq!(paused.playback.state, PlaybackState::Paused);
    assert_eq!(paused.playback.position, Duration::from_millis(20));
    session.play(resume_at).unwrap();
    let end = session
        .tick(resume_at + Duration::from_millis(980), &cancelled)
        .unwrap();
    assert!(end.finished);
    assert_eq!(end.playback.position, Duration::from_secs(1));
}

#[test]
fn eof_without_a_duration_finishes_only_after_playback_resumes() {
    let start = Instant::now();
    let cancelled = AtomicBool::new(false);
    let mut session = one_second_preview(start);
    session.metadata.duration = None;
    session.play(start).unwrap();
    session.next_request().unwrap();
    session.pause(start).unwrap();
    session.accept(eof_reply(), start).unwrap();
    assert!(!session.tick(start, &cancelled).unwrap().finished);
    session.play(start).unwrap();
    assert!(session.tick(start, &cancelled).unwrap().finished);
}

struct DiscardingSink {
    submitted: u64,
    pauses: Rc<Cell<usize>>,
}
impl AudioSink for DiscardingSink {
    fn start(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn pause(&mut self) -> io::Result<AudioPause> {
        self.pauses.set(self.pauses.get() + 1);
        Ok(AudioPause::Discarded(DeviceClock {
            played_frames: self.submitted,
            queued_frames: 0,
        }))
    }
    fn reset(&mut self) -> io::Result<()> {
        self.submitted = 0;
        Ok(())
    }
    fn write(&mut self, samples: &[i16]) -> io::Result<usize> {
        let frames = samples.len() / PCM_CHANNELS;
        self.submitted += frames as u64;
        Ok(frames)
    }
    fn sample_clock(&mut self) -> io::Result<DeviceClock> {
        Ok(DeviceClock {
            played_frames: self.submitted,
            queued_frames: 0,
        })
    }
}
#[test]
fn final_pcm_with_eof_hands_the_drained_audio_clock_to_the_video_tail() {
    let start = Instant::now();
    let cancelled = AtomicBool::new(false);
    let pauses = Rc::new(Cell::new(0));
    let mut session = VideoSession::new(
        identity(2, 1),
        VideoMetadata {
            duration: Some(Duration::from_secs(1)),
            width: 2,
            height: 1,
            audio: AudioTrack::Qualified,
        },
        Arc::default(),
        {
            let pauses = pauses.clone();
            move || {
                Ok(Box::new(DiscardingSink {
                    submitted: 0,
                    pauses: pauses.clone(),
                }))
            }
        },
    );
    session.play(start).unwrap();
    session.next_request().unwrap();
    session
        .accept(
            DecoderReply::Pulled(PullResult {
                identity: identity(2, 1),
                frames: vec![frame_at(0)],
                pcm: Some(crate::video_transport::PcmBlock {
                    first_frame: 0,
                    samples: vec![0; PCM_RATE as usize / 10 * PCM_CHANNELS].into_boxed_slice(),
                }),
                end_of_media: true,
            }),
            start,
        )
        .unwrap();
    assert!(!session.tick(start, &cancelled).unwrap().finished);
    let drained = session
        .tick(start + Duration::from_millis(100), &cancelled)
        .unwrap();
    assert!(
        !drained.finished,
        "audio EOF must leave time for the final video interval"
    );
    assert_eq!(drained.playback.position, Duration::from_millis(100));
    let end = session
        .tick(start + Duration::from_secs(1), &cancelled)
        .unwrap();
    assert!(end.finished);
    assert_eq!(end.playback.position, Duration::from_secs(1));
    assert_eq!(end.playback.state, PlaybackState::Paused);
    assert_eq!(session.player.snapshot().state, PlaybackState::Paused);
    assert_eq!(
        pauses.get(),
        0,
        "completion must retire drained audio before pausing its clock"
    );
}

#[test]
fn initial_eof_without_a_video_frame_reports_a_terminal_error() {
    let start = Instant::now();
    let mut session = session();
    session.next_request().unwrap();
    session.accept(eof_reply(), start).unwrap();
    let result = session.tick(start, &AtomicBool::new(false));
    let error = match result {
        Err(error) => error,
        Ok(_) => panic!("empty video must not remain in its opening preview"),
    };
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("no decodable frames"));
    assert!(session.next_request().is_none());
}

#[test]
fn a_paused_seek_to_the_end_finishes_without_requiring_another_frame() {
    let start = Instant::now();
    let mut session = one_second_preview(start);
    session.seek(Duration::from_secs(1)).unwrap();
    assert!(
        matches!(session.next_request(), Some(DecoderRequest::Seek(position))
        if position == Duration::from_secs(1))
    );
    session
        .accept(DecoderReply::Sought(identity(2, 2)), start)
        .unwrap();
    session.next_request().unwrap();
    session
        .accept(
            DecoderReply::Pulled(PullResult {
                identity: identity(2, 2),
                frames: Vec::new(),
                pcm: None,
                end_of_media: true,
            }),
            start,
        )
        .unwrap();
    let end = session.tick(start, &AtomicBool::new(false)).unwrap();
    assert!(
        end.finished,
        "seek-to-end must settle without waiting for nonexistent pixels"
    );
    assert_eq!(end.playback.state, PlaybackState::Paused);
    assert_eq!(end.playback.position, Duration::from_secs(1));
    assert!(end.frame.is_none());
}

#[test]
fn an_empty_seek_preview_discards_final_pcm_and_can_restart_through_a_real_seek() {
    let start = Instant::now();
    let pauses = Rc::new(Cell::new(0));
    let mut session = VideoSession::new(
        identity(2, 1),
        VideoMetadata {
            duration: Some(Duration::from_secs(1)),
            width: 2,
            height: 1,
            audio: AudioTrack::Qualified,
        },
        Arc::default(),
        {
            let pauses = pauses.clone();
            move || {
                Ok(Box::new(DiscardingSink {
                    submitted: 0,
                    pauses: pauses.clone(),
                }))
            }
        },
    );
    session.next_request().unwrap();
    session
        .accept(pull(identity(2, 1), frame_at(0)), start)
        .unwrap();
    assert!(
        session
            .tick(start, &AtomicBool::new(false))
            .unwrap()
            .frame
            .is_some()
    );
    session.seek(Duration::from_secs(1)).unwrap();
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Seek(_))
    ));
    session
        .accept(DecoderReply::Sought(identity(2, 2)), start)
        .unwrap();
    session.next_request().unwrap();
    session
        .accept(
            DecoderReply::Pulled(PullResult {
                identity: identity(2, 2),
                frames: Vec::new(),
                pcm: Some(crate::video_transport::PcmBlock {
                    first_frame: 0,
                    samples: vec![0; PCM_CHANNELS * 100].into_boxed_slice(),
                }),
                end_of_media: true,
            }),
            start,
        )
        .unwrap();
    let end = session.tick(start, &AtomicBool::new(false)).unwrap();
    assert!(
        end.finished,
        "a paused empty seek must not wait for PCM that cannot play"
    );
    assert_eq!(end.playback.state, PlaybackState::Paused);
    assert_eq!(end.playback.position, Duration::from_secs(1));
    assert_eq!(end.playback.host_queued_frames, 0);
    assert_eq!(end.playback.audio.unwrap().queued_frames, 0);
    assert_eq!(
        pauses.get(),
        0,
        "discard through reset must not create an unacknowledged seek"
    );
    session.play(start).unwrap();
    assert!(
        matches!(session.next_request(), Some(DecoderRequest::Seek(position)) if position.is_zero())
    );
    session
        .accept(DecoderReply::Sought(identity(2, 3)), start)
        .unwrap();
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Pull(PullCredit {
            audio: AudioDemand::Frames(_),
            ..
        }))
    ));
}

/// Accepts every write and keeps it queued; records the samples.
struct RecordingSink(Rc<std::cell::RefCell<Vec<i16>>>);

impl AudioSink for RecordingSink {
    fn start(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn pause(&mut self) -> io::Result<AudioPause> {
        Ok(AudioPause::Retained(self.sample_clock()?))
    }
    fn reset(&mut self) -> io::Result<()> {
        self.0.borrow_mut().clear();
        Ok(())
    }
    fn write(&mut self, interleaved: &[i16]) -> io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(interleaved);
        Ok(interleaved.len() / PCM_CHANNELS)
    }
    fn sample_clock(&mut self) -> io::Result<DeviceClock> {
        Ok(DeviceClock {
            played_frames: 0,
            queued_frames: self.0.borrow().len() / PCM_CHANNELS,
        })
    }
}

fn metadata(audio: AudioTrack) -> VideoMetadata {
    VideoMetadata {
        duration: Some(Duration::from_secs(4)),
        width: 2,
        height: 1,
        audio,
    }
}

#[test]
fn only_a_session_with_an_opened_output_plays_audio() {
    let written = Rc::default();
    let sound = VideoSession::new(
        identity(2, 1),
        metadata(AudioTrack::Qualified),
        Arc::default(),
        move || Ok(Box::new(RecordingSink(Rc::clone(&written)))),
    );
    assert!(sound.plays_audio());
    for (audio, opened) in [
        (AudioTrack::Absent, false),
        (AudioTrack::Unqualified, false),
        (AudioTrack::Qualified, true),
    ] {
        let session =
            VideoSession::new(identity(2, 1), metadata(audio), Arc::default(), move || {
                assert!(opened, "only a qualified track opens a device");
                Err(io::Error::other("no audio device"))
            });
        assert!(!session.plays_audio());
    }
}

#[test]
fn the_shared_volume_scales_the_session_pcm_while_it_plays() {
    let now = Instant::now();
    let stopped = AtomicBool::new(false);
    let written: Rc<std::cell::RefCell<Vec<i16>>> = Rc::default();
    let volume = Arc::new(AudioVolume::default());
    volume.set(50, false).unwrap();
    let mut session = VideoSession::new(
        identity(2, 1),
        metadata(AudioTrack::Qualified),
        volume.clone(),
        {
            let written = written.clone();
            move || Ok(Box::new(RecordingSink(written.clone())))
        },
    );
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Pull(PullCredit {
            audio: crate::video_transport::AudioDemand::Frames(_),
            ..
        }))
    ));
    session
        .accept(
            DecoderReply::Pulled(PullResult {
                identity: identity(2, 1),
                frames: vec![frame_at(0)],
                pcm: Some(crate::video_transport::PcmBlock {
                    first_frame: 0,
                    samples: vec![-8000; 8].into_boxed_slice(),
                }),
                end_of_media: false,
            }),
            now,
        )
        .unwrap();
    session.play(now).unwrap();
    session.tick(now, &stopped).unwrap();
    assert_eq!(*written.borrow(), [-1000; 8]);
}

/// Plays every frame it accepts at once until its device is removed: then each call
/// but `reset` fails as a removed device does. Sinks are numbered in opening order,
/// and every sink numbered below `removed` is removed.
struct RemovableSink {
    id: u32,
    removed: Rc<Cell<u32>>,
    played: u64,
}

impl RemovableSink {
    fn present(&self) -> io::Result<()> {
        if self.id < self.removed.get() {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "audio device removed",
            ));
        }
        Ok(())
    }
}

impl AudioSink for RemovableSink {
    fn start(&mut self) -> io::Result<()> {
        self.present()
    }
    fn pause(&mut self) -> io::Result<AudioPause> {
        Ok(AudioPause::Retained(self.sample_clock()?))
    }
    fn reset(&mut self) -> io::Result<()> {
        self.played = 0;
        Ok(())
    }
    fn write(&mut self, interleaved: &[i16]) -> io::Result<usize> {
        self.present()?;
        self.played += (interleaved.len() / PCM_CHANNELS) as u64;
        Ok(interleaved.len() / PCM_CHANNELS)
    }
    fn sample_clock(&mut self) -> io::Result<DeviceClock> {
        self.present()?;
        Ok(DeviceClock {
            played_frames: self.played,
            queued_frames: 0,
        })
    }
}

/// A session whose outputs are `RemovableSink`s; the first `outputs` open.
fn removable(outputs: u32) -> (VideoSession, Rc<Cell<u32>>, Rc<Cell<u32>>) {
    let opened = Rc::new(Cell::new(0));
    let removed = Rc::new(Cell::new(0));
    let session = VideoSession::new(
        identity(2, 1),
        metadata(AudioTrack::Qualified),
        Arc::default(),
        {
            let (opened, removed) = (opened.clone(), removed.clone());
            move || {
                let id = opened.get();
                opened.set(id + 1);
                if id >= outputs {
                    return Err(io::Error::new(
                        io::ErrorKind::NotConnected,
                        "no audio output device",
                    ));
                }
                Ok(Box::new(RemovableSink {
                    id,
                    removed: removed.clone(),
                    played: 0,
                }))
            }
        },
    );
    (session, opened, removed)
}

/// Play the first tenth of a second of sound and confirm it played.
fn play_a_tenth(session: &mut VideoSession, now: Instant, stopped: &AtomicBool) {
    session.play(now).unwrap();
    session.next_request().unwrap();
    session
        .accept(
            DecoderReply::Pulled(PullResult {
                identity: identity(2, 1),
                frames: vec![frame_at(0)],
                pcm: Some(crate::video_transport::PcmBlock {
                    first_frame: 0,
                    samples: vec![0; PCM_RATE as usize / 10 * PCM_CHANNELS].into_boxed_slice(),
                }),
                end_of_media: false,
            }),
            now,
        )
        .unwrap();
    session.tick(now, stopped).unwrap();
    let tick = session.tick(now, stopped).unwrap();
    assert_eq!(tick.playback.position, Duration::from_millis(100));
}

#[test]
fn a_removed_audio_device_moves_the_sound_to_the_default_output_at_the_played_position() {
    let now = Instant::now();
    let stopped = AtomicBool::new(false);
    let (mut session, opened, removed) = removable(2);
    play_a_tenth(&mut session, now, &stopped);

    removed.set(1);
    let tick = session.tick(now, &stopped).unwrap();
    assert_eq!(tick.playback.state, PlaybackState::Seeking);
    assert_eq!(opened.get(), 2);
    assert!(session.plays_audio());
    assert!(session.take_audio_notice().is_none());
    assert!(matches!(session.next_request(),
        Some(DecoderRequest::Seek(position)) if position == Duration::from_millis(100)));
    session
        .accept(DecoderReply::Sought(identity(2, 2)), now)
        .unwrap();
    let tick = session.tick(now, &stopped).unwrap();
    assert_eq!(tick.playback.state, PlaybackState::Playing);
    assert_eq!(tick.playback.position, Duration::from_millis(100));
}

#[test]
fn without_another_output_the_video_continues_silently_and_says_why() {
    let now = Instant::now();
    let stopped = AtomicBool::new(false);
    let (mut session, opened, removed) = removable(1);
    play_a_tenth(&mut session, now, &stopped);

    removed.set(1);
    session.tick(now, &stopped).unwrap();
    assert_eq!(opened.get(), 2);
    assert!(!session.plays_audio());
    assert_eq!(
        session.take_audio_notice().as_deref(),
        Some("Audio output unavailable: no audio output device")
    );
    assert!(matches!(session.next_request(),
        Some(DecoderRequest::Seek(position)) if position == Duration::from_millis(100)));
    session
        .accept(DecoderReply::Sought(identity(2, 2)), now)
        .unwrap();
    let later = now + Duration::from_millis(50);
    let tick = session.tick(later, &stopped).unwrap();
    assert_eq!(tick.playback.state, PlaybackState::Playing);
    assert_eq!(tick.playback.position, Duration::from_millis(150));
}

#[test]
fn outputs_lost_before_they_play_are_reopened_three_times_then_the_sound_is_dropped() {
    let now = Instant::now();
    let stopped = AtomicBool::new(false);
    let (mut session, opened, removed) = removable(u32::MAX);
    play_a_tenth(&mut session, now, &stopped);

    // Every output, the reopened ones too, is gone before it plays a frame.
    removed.set(u32::MAX);
    session.tick(now, &stopped).unwrap();
    for epoch in 2..=4 {
        assert!(session.plays_audio());
        assert!(matches!(
            session.next_request(),
            Some(DecoderRequest::Seek(_))
        ));
        session
            .accept(DecoderReply::Sought(identity(2, epoch)), now)
            .unwrap();
    }
    assert_eq!(opened.get(), 4);
    assert!(!session.plays_audio());
    assert_eq!(
        session.take_audio_notice().as_deref(),
        Some("Audio output unavailable: audio device removed")
    );
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Seek(_))
    ));
    session
        .accept(DecoderReply::Sought(identity(2, 5)), now)
        .unwrap();
    let tick = session.tick(now, &stopped).unwrap();
    assert_eq!(tick.playback.state, PlaybackState::Playing);
}

#[test]
fn a_cancelled_session_whose_device_is_gone_is_not_reopened() {
    /// Its device goes away once it is open: only the first reset succeeds.
    struct GoneSink(bool);
    impl AudioSink for GoneSink {
        fn start(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn pause(&mut self) -> io::Result<AudioPause> {
            Ok(AudioPause::Retained(DeviceClock::default()))
        }
        fn reset(&mut self) -> io::Result<()> {
            if std::mem::replace(&mut self.0, true) {
                return Err(io::Error::new(
                    io::ErrorKind::NotConnected,
                    "audio device removed",
                ));
            }
            Ok(())
        }
        fn write(&mut self, _: &[i16]) -> io::Result<usize> {
            Ok(0)
        }
        fn sample_clock(&mut self) -> io::Result<DeviceClock> {
            Ok(DeviceClock::default())
        }
    }

    let now = Instant::now();
    let opened = Rc::new(Cell::new(0));
    let mut session = VideoSession::new(
        identity(2, 1),
        metadata(AudioTrack::Qualified),
        Arc::default(),
        {
            let opened = opened.clone();
            move || {
                opened.set(opened.get() + 1);
                Ok(Box::new(GoneSink(false)))
            }
        },
    );
    session.play(now).unwrap();
    // Closing the cancelled session's output fails as device loss does.
    let error = session.tick(now, &AtomicBool::new(true)).err().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::NotConnected);
    assert_eq!(opened.get(), 1);
}

#[path = "video_session_resize_tests.rs"]
mod resize;
