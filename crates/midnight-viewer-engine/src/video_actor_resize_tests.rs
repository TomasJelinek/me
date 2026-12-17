//! A resized canvas: the helper is asked for frames of its size once the size has settled,
//! only when that changes the frames, and a paused picture is shown again at it.
use super::*;
use midnight_media_host::video_transport::{AudioTrack, SeekEpoch};

const SESSION: u64 = 8;

fn millis(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn bounds(width: u32, height: u32) -> OutputBounds {
    OutputBounds { width, height }
}

fn identity(epoch: u64) -> VideoIdentity {
    VideoIdentity {
        session: SessionGeneration(NonZeroU64::new(SESSION).unwrap()),
        epoch: SeekEpoch(NonZeroU64::new(epoch).unwrap()),
    }
}

/// A silent 4 s video of `width` x `height`.
fn metadata(width: u32, height: u32) -> VideoMetadata {
    VideoMetadata {
        duration: Some(Duration::from_secs(4)),
        width,
        height,
        audio: AudioTrack::Absent,
    }
}

fn picture(at: u64, width: u32, height: u32) -> VideoFrame {
    VideoFrame {
        presentation: millis(at),
        width,
        height,
        rgba: vec![0; width as usize * height as usize * 4].into(),
    }
}

fn pulled(epoch: u64, frame: VideoFrame) -> Reply {
    Reply::Finished(DecoderReply::Pulled(PullResult {
        identity: identity(epoch),
        frames: vec![frame],
        pcm: None,
        end_of_media: false,
    }))
}

fn resized(epoch: u64) -> Reply {
    Reply::Finished(DecoderReply::Resized(identity(epoch)))
}

fn silent_view() -> (VideoView, SyncSender<Reply>, Receiver<DecoderRequest>) {
    VideoView::brokered_for_test(MediaSessionId(SESSION), Arc::default(), || {
        panic!("a video without an audio track opens no device")
    })
}

/// A view of a silent 4 s video of 64 x 36, opened in a 32 x 18 canvas and paused at `now`
/// on its first picture, at 40 ms; with its broker's replies and requests.
fn paused_view(now: Instant) -> (VideoView, SyncSender<Reply>, Receiver<DecoderRequest>) {
    let (mut view, replies, requests) = silent_view();
    let (size, sized) = mpsc::sync_channel(1);
    view.size = Some(size);
    view.show_at(32, 18, now);
    assert_eq!(sized.try_recv(), Ok(bounds(32, 18)));
    replies
        .send(Reply::Opened(identity(1), metadata(64, 36)))
        .unwrap();
    view.poll_at(now).unwrap();
    assert!(matches!(requests.try_recv(), Ok(DecoderRequest::Pull(_))));
    replies.send(pulled(1, picture(40, 32, 18))).unwrap();
    let update = view.poll_at(now).unwrap().unwrap();
    assert_eq!(update.frame.unwrap().width, 32);
    assert_eq!(update.snapshot.phase, MediaPhase::Paused);
    (view, replies, requests)
}

/// For the worker's tests: such a view, whose broker sends nothing more.
pub(crate) fn paused_for_worker(now: Instant) -> (VideoView, Receiver<DecoderRequest>) {
    let (view, _, requests) = paused_view(now);
    (view, requests)
}

#[test]
fn the_first_canvas_opens_the_video_and_a_resize_meanwhile_waits_for_the_session() {
    let start = Instant::now();
    let (mut view, replies, requests) = silent_view();
    let (size, sized) = mpsc::sync_channel(1);
    view.size = Some(size);
    view.show_at(4000, 3000, start);
    assert_eq!(
        sized.try_recv(),
        Ok(bounds(4000, 3000)),
        "the canvas's own pixels"
    );
    // The window shrinks while the helper opens the video.
    view.show_at(640, 360, start);
    assert!(sized.try_recv().is_err(), "only the first size opens");
    assert_eq!(
        view.delay(),
        None,
        "nothing can be asked before the video opens"
    );
    replies
        .send(Reply::Opened(identity(1), metadata(1920, 1080)))
        .unwrap();
    // Settled by the time it opened: asked for before the first picture.
    view.poll_at(start + RESIZE_SETTLE).unwrap();
    assert!(matches!(
        requests.try_recv(),
        Ok(DecoderRequest::Resize(asked)) if asked == bounds(640, 360)
    ));
}

#[test]
fn repeated_resizes_within_the_settling_time_ask_the_helper_once() {
    let start = Instant::now();
    let (mut view, replies, requests) = paused_view(start);
    // A drag: three sizes, 50 ms apart.
    for (at, width, height) in [(0, 40, 22), (50, 52, 29), (100, 64, 36)] {
        view.show_at(width, height, start + millis(at));
    }
    // The worker wakes when the last size will have held for the settling time.
    assert!(view.delay().is_some_and(|delay| delay <= millis(250)));
    for at in [100, 200, 249] {
        view.poll_at(start + millis(at)).unwrap();
        assert!(requests.try_recv().is_err(), "{at} ms");
    }
    view.poll_at(start + millis(250)).unwrap();
    assert!(matches!(
        requests.try_recv(),
        Ok(DecoderRequest::Resize(asked)) if asked == bounds(64, 36)
    ));
    replies.send(resized(1)).unwrap();
    view.poll_at(start + millis(260)).unwrap();
    // The paused picture is decoded again (see below); nothing else is asked for.
    assert!(matches!(requests.try_recv(), Ok(DecoderRequest::Seek(_))));
    view.poll_at(start + millis(600)).unwrap();
    assert!(requests.try_recv().is_err());
    assert_eq!(view.delay(), None);
}

#[test]
fn a_canvas_beyond_the_video_or_back_at_its_size_asks_for_nothing() {
    let start = Instant::now();
    let (mut view, replies, requests) = paused_view(start);
    // Taller at the same width: the video's width limits its frames, which keep their
    // size, so nothing is even due.
    view.show_at(32, 500, start);
    assert_eq!(view.bounds.due, None);
    view.poll_at(start + RESIZE_SETTLE).unwrap();
    assert!(requests.try_recv().is_err());
    // Narrower: smaller frames are asked for once.
    view.show_at(16, 500, start);
    view.poll_at(start + RESIZE_SETTLE).unwrap();
    assert!(matches!(
        requests.try_recv(),
        Ok(DecoderRequest::Resize(asked)) if asked == bounds(16, 36)
    ));
    replies.send(resized(1)).unwrap();
    view.poll_at(start + RESIZE_SETTLE).unwrap();
    assert!(
        requests.try_recv().is_err(),
        "the picture is larger than the new frames: no seek"
    );
    // Taller still: the same frames, so nothing is due.
    view.show_at(16, 2000, start + millis(200));
    assert_eq!(view.bounds.due, None);
    // A size that changes and comes back within the settling time.
    view.show_at(20, 20, start + millis(300));
    view.show_at(16, 900, start + millis(350));
    view.poll_at(start + millis(600)).unwrap();
    assert!(requests.try_recv().is_err());
    assert_eq!(view.delay(), None);

    // Opened in a canvas larger than the video, a larger one still is not even due.
    let (mut view, replies, _requests) = silent_view();
    view.bounds.open(1920, 1080);
    replies
        .send(Reply::Opened(identity(1), metadata(64, 36)))
        .unwrap();
    view.poll_at(start).unwrap();
    assert_eq!(view.bounds.requested, Some(bounds(64, 36)));
    view.show_at(100, 100, start);
    assert_eq!(view.bounds.due, None);
}

#[test]
fn a_paused_video_is_shown_again_at_the_new_size_and_stays_paused_for_its_user() {
    let start = Instant::now();
    let (mut view, replies, requests) = paused_view(start);
    view.show_at(64, 36, start);
    let settled = start + RESIZE_SETTLE;
    view.poll_at(settled).unwrap();
    assert!(matches!(requests.try_recv(), Ok(DecoderRequest::Resize(_))));
    replies.send(resized(1)).unwrap();
    view.poll_at(settled).unwrap();
    assert_eq!(
        view.presentation().phase,
        MediaPhase::Paused,
        "no \"Seeking…\" for a seek the user did not ask for"
    );
    assert!(matches!(
        requests.try_recv(),
        Ok(DecoderRequest::Seek(position)) if position == millis(40)
    ));
    replies
        .send(Reply::Finished(DecoderReply::Sought(identity(2))))
        .unwrap();
    view.poll_at(settled).unwrap();
    assert_eq!(view.presentation().phase, MediaPhase::Paused);
    assert!(matches!(requests.try_recv(), Ok(DecoderRequest::Pull(_))));
    replies.send(pulled(2, picture(40, 64, 36))).unwrap();
    let update = view.poll_at(settled).unwrap().unwrap();
    let frame = update.frame.unwrap();
    assert_eq!((frame.width, frame.height), (64, 36));
    assert_eq!(update.snapshot.phase, MediaPhase::Paused);
    assert_eq!(update.snapshot.position, millis(40));
    assert!(!update.snapshot.playing);
}

#[test]
fn a_resize_acknowledged_in_another_epoch_fails_the_video() {
    let start = Instant::now();
    let (mut view, replies, requests) = paused_view(start);
    view.show_at(64, 36, start);
    view.poll_at(start + RESIZE_SETTLE).unwrap();
    assert!(matches!(requests.try_recv(), Ok(DecoderRequest::Resize(_))));
    replies.send(resized(2)).unwrap();
    assert_eq!(
        view.poll_at(start + RESIZE_SETTLE).err().as_deref(),
        Some("decoder resized in a different seek epoch")
    );
}

#[test]
fn a_canvas_is_asked_for_at_its_own_pixels_up_to_the_largest_frame_the_transport_carries() {
    use midnight_media_host::video_transport::{MAX_VIDEO_EDGE, MAX_VIDEO_PIXELS};
    assert_eq!(MAX_VIDEO_EDGE, midnight_core::VIEWER_MAX_VIEW_EDGE);
    assert_eq!(
        MAX_VIDEO_PIXELS,
        u64::from(midnight_core::VIEWER_MAX_VIEW_PIXELS)
    );
    // A maximized 4K or 5K window, at any scale: its physical canvas, never 1080p stretched.
    for (width, height) in [(3840, 2050), (5120, 2770), (8192, 1200)] {
        assert_eq!(super::within_frame(width, height), bounds(width, height));
    }
    // Beyond the largest frame, the canvas is reduced with its aspect kept.
    let reduced = super::within_frame(7680, 4320);
    assert!(u64::from(reduced.width) * u64::from(reduced.height) <= MAX_VIDEO_PIXELS);
    assert!((f64::from(reduced.width) / f64::from(reduced.height) - 16.0 / 9.0).abs() < 0.01);
    assert_eq!(super::within_frame(20_000, 10).width, MAX_VIDEO_EDGE);
}
