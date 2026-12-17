//! New output bounds for a session's frames: their turn among requests, the epoch, the sound
//! and the queued frames across them, and the paused picture decoded again.
use super::*;

fn bounds(width: u32, height: u32) -> OutputBounds {
    OutputBounds { width, height }
}

fn resized(epoch: u64) -> DecoderReply {
    DecoderReply::Resized(identity(2, epoch))
}

/// A frame of `width` x `height` presented at `millis`.
fn picture(millis: u64, width: u32, height: u32) -> VideoFrame {
    VideoFrame {
        presentation: Duration::from_millis(millis),
        width,
        height,
        rgba: vec![0; width as usize * height as usize * 4].into(),
    }
}

/// A silent video of 64 x 36, `duration` long.
fn silent(duration: Option<Duration>) -> VideoSession {
    VideoSession::new(
        identity(2, 1),
        VideoMetadata {
            duration,
            width: 64,
            height: 36,
            audio: AudioTrack::Absent,
        },
        Arc::default(),
        || panic!("silent media does not open a native device"),
    )
}

/// A silent 4 s video of 64 x 36, paused on its first picture: 32 x 18, at 40 ms.
fn paused_on_first_picture(now: Instant) -> VideoSession {
    let mut session = silent(Some(Duration::from_secs(4)));
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Pull(_))
    ));
    session
        .accept(pull(identity(2, 1), picture(40, 32, 18)), now)
        .unwrap();
    let tick = session.tick(now, &AtomicBool::new(false)).unwrap();
    assert_eq!(tick.frame.unwrap().width, 32);
    session
}

#[test]
fn a_resize_waits_for_the_active_pull_then_larger_frames_follow_the_queued_ones() {
    let start = Instant::now();
    let stopped = AtomicBool::new(false);
    let mut session = paused_on_first_picture(start);
    session.play(start).unwrap();
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Pull(_))
    ));
    session.resize(bounds(48, 27));
    assert!(session.next_request().is_none(), "one request at a time");
    // A later size replaces one not yet sent.
    session.resize(bounds(64, 36));
    session
        .accept(pull(identity(2, 1), picture(80, 32, 18)), start)
        .unwrap();
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Resize(asked)) if asked == bounds(64, 36)
    ));
    assert!(session.next_request().is_none());
    session.accept(resized(1), start).unwrap();
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Pull(_))
    ));
    session
        .accept(pull(identity(2, 1), picture(120, 64, 36)), start)
        .unwrap();
    // The frame decoded before the resize is still shown, in its turn, then the larger one.
    let sizes: Vec<_> = [80, 120]
        .into_iter()
        .map(|millis| {
            let tick = session
                .tick(start + Duration::from_millis(millis), &stopped)
                .unwrap();
            assert_eq!(tick.identity, identity(2, 1), "a resize starts no epoch");
            let frame = tick.frame.unwrap();
            (frame.width, frame.height)
        })
        .collect();
    assert_eq!(sizes, [(32, 18), (64, 36)]);
}

#[test]
fn the_sound_and_the_queued_frames_go_on_across_a_resize() {
    let start = Instant::now();
    let cancelled = AtomicBool::new(false);
    let played = Rc::new(Cell::new(0));
    let mut session = period_session(&played);
    let mut clip = InstantClip::new(60);
    fill_to_the_target(&mut session, &mut clip, start);
    let before = session.player.snapshot();
    let queued = session.queued.len();
    assert!(queued > 0, "frames wait for their time");

    session.resize(bounds(1920, 1080));
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Resize(asked)) if asked == bounds(1920, 1080)
    ));
    session.accept(resized(1), start).unwrap();
    let after = session.tick(start, &cancelled).unwrap().playback;
    assert_eq!(after.epoch, before.epoch);
    assert_eq!(after.state, PlaybackState::Playing);
    assert_eq!(after.position, before.position);
    assert_eq!(after.host_queued_frames, before.host_queued_frames);
    assert_eq!(after.audio, before.audio, "the device keeps its sound");
    assert_eq!(session.queued.len(), queued);

    // The device plays a block; the next pull's PCM continues the sequence, which a
    // restarted one (a seek) would not: the playback refuses a discontinuity.
    const PERIOD: u64 = 4_800;
    played.set(PERIOD);
    session.tick(start, &cancelled).unwrap();
    let decoded = clip.pcm;
    let (_, reply) = clip.answer(session.next_request());
    session.accept(reply, start).unwrap();
    assert_eq!(clip.pcm, decoded + PERIOD);
    let playback = session.tick(start, &cancelled).unwrap().playback;
    assert_eq!(playback.host_queued_frames, PCM_TARGET);
    assert_eq!(playback.epoch, before.epoch);
}

#[test]
fn a_resize_acknowledged_in_another_epoch_or_out_of_turn_ends_the_stream() {
    let now = Instant::now();
    let mut session = paused_on_first_picture(now);
    session.resize(bounds(64, 36));
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Resize(_))
    ));
    assert!(session.accept(resized(2), now).is_err());

    // Acknowledged as a seek.
    let mut session = paused_on_first_picture(now);
    session.resize(bounds(64, 36));
    session.next_request().unwrap();
    assert!(
        session
            .accept(DecoderReply::Sought(identity(2, 2)), now)
            .is_err()
    );

    // Without one asked for.
    let mut session = paused_on_first_picture(now);
    assert!(session.accept(resized(1), now).is_err());
}

#[test]
fn a_paused_picture_is_decoded_again_at_its_own_time_and_the_video_stays_paused() {
    let now = Instant::now();
    let stopped = AtomicBool::new(false);
    let mut session = paused_on_first_picture(now);
    session.resize(bounds(64, 36));
    session.next_request().unwrap();
    session.accept(resized(1), now).unwrap();
    // The decoder has decoded past the picture: a seek to its own time shows it again.
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Seek(position)) if position == Duration::from_millis(40)
    ));
    let tick = session.tick(now, &stopped).unwrap();
    assert_eq!(tick.playback.state, PlaybackState::Seeking);
    assert!(tick.refreshing && tick.frame.is_none());
    session
        .accept(DecoderReply::Sought(identity(2, 2)), now)
        .unwrap();
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Pull(PullCredit {
            video_frames: 1,
            ..
        }))
    ));
    session
        .accept(pull(identity(2, 2), picture(40, 64, 36)), now)
        .unwrap();
    let tick = session.tick(now, &stopped).unwrap();
    assert!(!tick.refreshing);
    assert_eq!(tick.playback.state, PlaybackState::Paused);
    assert_eq!(tick.playback.position, Duration::from_millis(40));
    let frame = tick.frame.unwrap();
    assert_eq!(
        (frame.presentation, frame.width, frame.height),
        (Duration::from_millis(40), 64, 36)
    );
    assert!(session.next_request().is_none(), "paused, nothing more");
}

#[test]
fn only_a_paused_picture_that_could_be_larger_is_decoded_again() {
    let now = Instant::now();
    let stopped = AtomicBool::new(false);
    // Smaller bounds, or larger ones the picture already fills in one dimension.
    for asked in [bounds(16, 9), bounds(32, 36), bounds(64, 18)] {
        let mut session = paused_on_first_picture(now);
        session.resize(asked);
        session.next_request().unwrap();
        session.accept(resized(1), now).unwrap();
        assert!(session.next_request().is_none(), "{asked:?}");
    }

    // A playing video's next frames come at the new size by themselves.
    let mut session = paused_on_first_picture(now);
    session.play(now).unwrap();
    session.resize(bounds(64, 36));
    session.next_request().unwrap();
    session.accept(resized(1), now).unwrap();
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Pull(_))
    ));

    // The user's seek, asked for meanwhile, brings its own picture.
    let mut session = paused_on_first_picture(now);
    session.resize(bounds(64, 36));
    session.next_request().unwrap();
    session.seek(Duration::from_secs(2)).unwrap();
    session.accept(resized(1), now).unwrap();
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Seek(position)) if position == Duration::from_secs(2)
    ));
    assert!(!session.tick(now, &stopped).unwrap().refreshing);

    // A video that cannot seek keeps its picture.
    let mut session = silent(None);
    session.next_request().unwrap();
    session
        .accept(pull(identity(2, 1), picture(40, 32, 18)), now)
        .unwrap();
    assert!(session.tick(now, &stopped).unwrap().frame.is_some());
    session.resize(bounds(64, 36));
    session.next_request().unwrap();
    session.accept(resized(1), now).unwrap();
    assert!(session.next_request().is_none());
}

#[test]
fn a_first_picture_not_yet_pulled_comes_at_the_new_size_without_a_seek() {
    let now = Instant::now();
    let mut session = silent(Some(Duration::from_secs(4)));
    session.resize(bounds(64, 36));
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Resize(_))
    ));
    session.accept(resized(1), now).unwrap();
    assert!(matches!(
        session.next_request(),
        Some(DecoderRequest::Pull(PullCredit {
            video_frames: 1,
            ..
        }))
    ));
}
