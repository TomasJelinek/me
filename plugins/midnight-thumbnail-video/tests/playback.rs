use midnight_thumbnail_sdk::ReadSeek;
use midnight_thumbnail_video::{
    media::{AudioTrack, MAX_PCM_FRAMES},
    playback::{self, Frame, Metadata, OutputBounds},
    playback_worker::{PlaybackDecoder, Sources},
};
use std::{
    any::Any,
    cell::Cell,
    io::{self, Cursor, Read, Seek, SeekFrom},
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    rc::Rc,
};

#[path = "fixtures/avi.rs"]
mod fixture;
#[path = "fixtures/matroska.rs"]
mod matroska;
#[path = "fixtures/pulls.rs"]
mod pulls;
use pulls::{frame_times, pcm_to_the_end, pcm_within};

/// Run `body`, keeping a panic (a failed assert) in `panic` and failing instead: a panic that
/// unwinds through a session would poison the native decode lock, and every later test of this
/// binary would fail with "Previous native decode panicked".
fn contain<T>(
    panic: &mut Option<Box<dyn Any + Send>>,
    body: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or_else(|payload| {
        *panic = Some(payload);
        Err(io::Error::other("the session panicked"))
    })
}

/// `playback::with_cursor`; a panic in `consume` resumes once the decode lock is released.
fn with_cursor<T>(
    source: &mut dyn ReadSeek,
    length: u64,
    output: OutputBounds,
    consume: impl FnOnce(&mut playback::Cursor<'_>) -> io::Result<T>,
) -> io::Result<T> {
    let mut panic = None;
    let result = playback::with_cursor(source, length, output, |cursor| {
        contain(&mut panic, || consume(cursor))
    });
    if let Some(payload) = panic {
        resume_unwind(payload);
    }
    result
}

/// `playback::open`; a panic in `session` resumes once the decode lock is released.
fn open(
    sources: &dyn Sources,
    output: OutputBounds,
    session: &mut dyn FnMut(&mut dyn PlaybackDecoder) -> io::Result<()>,
) -> io::Result<()> {
    let mut panic = None;
    let result = playback::open(sources, output, &mut |decoder| {
        contain(&mut panic, || session(decoder))
    });
    if let Some(payload) = panic {
        resume_unwind(payload);
    }
    result
}

#[test]
fn a_failed_check_inside_a_session_leaves_the_decoder_to_the_next_session() {
    let bytes = fixture::video();
    let length = bytes.len() as u64;
    let failed = catch_unwind(AssertUnwindSafe(|| {
        with_cursor(
            &mut Cursor::new(&bytes),
            length,
            SMALL,
            |_| -> io::Result<()> { panic!("a failed check") },
        )
    }));
    assert!(failed.is_err());
    // The native decode lock is not poisoned: the next session decodes.
    let first = with_cursor(&mut Cursor::new(&bytes), length, SMALL, |cursor| {
        cursor.next_frame()
    })
    .unwrap();
    assert_eq!(first.map(|frame| frame.presentation_micros), Some(0));
}

const SMALL: OutputBounds = OutputBounds {
    width: 32,
    height: 32,
};

fn check(frame: &Frame, timestamp: i64, color: [u8; 4]) {
    assert_eq!(frame.presentation_micros, timestamp);
    assert_eq!((frame.width, frame.height), (2, 2));
    assert_eq!(frame.rgba.len(), 16);
    assert!(
        frame
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| *pixel == color)
    );
}

#[test]
fn consecutive_frames_keep_real_timestamps_and_do_not_sample_the_duration() {
    // Reopening/sampling instead of retaining the decoder repeats or skips these known pixels.
    let bytes = fixture::sized_video(2, 2, 6, 60);
    with_cursor(
        &mut Cursor::new(&bytes),
        bytes.len() as u64,
        SMALL,
        |cursor| {
            assert_eq!(cursor.metadata().duration_micros, Some(10_000_000));
            for (timestamp, color) in [
                (0, [30, 255, 0, 255]),
                (166_666, [30, 215, 40, 255]),
                (333_333, [30, 175, 80, 255]),
                (500_000, [30, 135, 120, 255]),
                (666_666, [30, 95, 160, 255]),
                (833_333, [30, 55, 200, 255]),
            ] {
                check(
                    &cursor.next_frame()?.expect("fixture frame"),
                    timestamp,
                    color,
                );
            }
            // Declared duration is ten seconds; actual EOF must not repeat the last frame.
            assert!(cursor.next_frame()?.is_none());
            assert!(cursor.next_frame()?.is_none());
            Ok(())
        },
    )
    .unwrap();
}

#[test]
fn metadata_reports_real_container_duration_and_original_unscaled_dimensions() {
    let bytes = fixture::sized_video(640, 480, 3, 3);
    with_cursor(
        &mut Cursor::new(&bytes),
        bytes.len() as u64,
        SMALL,
        |cursor| {
            let expected = Metadata {
                duration_micros: Some(500_000),
                width: 640,
                height: 480,
            };
            assert_eq!(cursor.metadata(), expected);
            let frame = cursor.next_frame()?.unwrap();
            assert_eq!((frame.width, frame.height), (32, 24));
            cursor.seek(200_000)?;
            let frame = cursor.next_frame()?.unwrap();
            assert_eq!(frame.presentation_micros, 333_333);
            assert_eq!(cursor.metadata(), expected);
            Ok(())
        },
    )
    .unwrap();
}

#[test]
fn actual_seek_flushes_old_frames_and_skips_every_frame_before_the_target() {
    let bytes = fixture::video();
    with_cursor(
        &mut Cursor::new(&bytes),
        bytes.len() as u64,
        SMALL,
        |cursor| {
            check(&cursor.next_frame()?.unwrap(), 0, [30, 255, 0, 255]);
            cursor.seek(500_000)?;
            check(&cursor.next_frame()?.unwrap(), 500_000, [30, 135, 120, 255]);
            // A non-frame-aligned backwards seek must skip 0 and 1/6, not return a keyframe.
            cursor.seek(200_000)?;
            check(&cursor.next_frame()?.unwrap(), 333_333, [30, 175, 80, 255]);
            check(&cursor.next_frame()?.unwrap(), 500_000, [30, 135, 120, 255]);
            Ok(())
        },
    )
    .unwrap();
}

#[test]
fn a_seek_past_the_last_frame_shows_that_frame_at_the_target_then_ends() {
    // Six frames in a container that declares ten seconds: a seek to its end (or anywhere
    // after the last frame) finds no frame at or after the target.
    let bytes = fixture::sized_video(2, 2, 6, 60);
    with_cursor(
        &mut Cursor::new(&bytes),
        bytes.len() as u64,
        SMALL,
        |cursor| {
            for target in [10_000_000, 900_000] {
                cursor.seek(target)?;
                check(
                    &cursor.next_frame()?.expect("the last frame"),
                    target as i64,
                    [30, 55, 200, 255],
                );
                assert!(cursor.next_frame()?.is_none());
                assert!(cursor.next_frame()?.is_none());
            }
            // An ordinary seek read to the end never shows a skipped frame again.
            cursor.seek(500_000)?;
            check(&cursor.next_frame()?.unwrap(), 500_000, [30, 135, 120, 255]);
            check(&cursor.next_frame()?.unwrap(), 666_666, [30, 95, 160, 255]);
            check(&cursor.next_frame()?.unwrap(), 833_333, [30, 55, 200, 255]);
            assert!(cursor.next_frame()?.is_none());
            Ok(())
        },
    )
    .unwrap();
}

#[test]
fn seeking_after_eof_restarts_the_same_cursor_and_clears_decoder_drain_state() {
    let bytes = fixture::video();
    with_cursor(
        &mut Cursor::new(&bytes),
        bytes.len() as u64,
        SMALL,
        |cursor| {
            for _ in 0..6 {
                assert!(cursor.next_frame()?.is_some());
            }
            assert!(cursor.next_frame()?.is_none());
            cursor.seek(0)?;
            check(&cursor.next_frame()?.unwrap(), 0, [30, 255, 0, 255]);
            check(&cursor.next_frame()?.unwrap(), 166_666, [30, 215, 40, 255]);
            Ok(())
        },
    )
    .unwrap();
}

#[test]
fn invalid_seek_range_does_not_discard_the_next_consecutive_frame() {
    let bytes = fixture::video();
    with_cursor(
        &mut Cursor::new(&bytes),
        bytes.len() as u64,
        SMALL,
        |cursor| {
            check(&cursor.next_frame()?.unwrap(), 0, [30, 255, 0, 255]);
            assert_eq!(
                cursor.seek(u64::MAX).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
            check(&cursor.next_frame()?.unwrap(), 166_666, [30, 215, 40, 255]);
            Ok(())
        },
    )
    .unwrap();
}

struct Untouched;
impl Read for Untouched {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        panic!("invalid playback request read its source")
    }
}
impl Seek for Untouched {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
        panic!("invalid playback request sought its source")
    }
}

#[test]
fn invalid_output_allocations_and_source_length_are_rejected_before_open() {
    for bounds in [
        OutputBounds {
            width: 0,
            height: 1,
        },
        OutputBounds {
            width: 8193,
            height: 1,
        },
        OutputBounds {
            width: 8192,
            height: 2049,
        },
    ] {
        let result = with_cursor(&mut Untouched, 1, bounds, |_| Ok(()));
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidInput);
    }
    let result = with_cursor(&mut Untouched, u64::MAX, SMALL, |_| Ok(()));
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidInput);
}

struct Source {
    bytes: Cursor<Vec<u8>>,
    largest_read: usize,
    fail: Rc<Cell<bool>>,
    reads: Rc<Cell<usize>>,
}

impl Read for Source {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.reads.set(self.reads.get() + 1);
        self.largest_read = self.largest_read.max(bytes.len());
        if self.fail.get() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "owned playback source failed",
            ));
        }
        self.bytes.read(bytes)
    }
}
impl Seek for Source {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.bytes.seek(from)
    }
}

fn source(bytes: Vec<u8>) -> Source {
    Source {
        bytes: Cursor::new(bytes),
        largest_read: 0,
        fail: Rc::new(Cell::new(false)),
        reads: Rc::new(Cell::new(0)),
    }
}

#[test]
fn large_frames_use_bounded_broker_reads_and_aspect_preserving_output() {
    let mut source = source(fixture::sized_video(640, 480, 3, 3));
    let length = source.bytes.get_ref().len() as u64;
    let bounds = OutputBounds {
        width: 320,
        height: 200,
    };
    with_cursor(&mut source, length, bounds, |cursor| {
        let frame = cursor.next_frame()?.unwrap();
        assert_eq!(frame.presentation_micros, 0);
        assert_eq!((frame.width, frame.height), (267, 200));
        assert_eq!(frame.rgba.len(), 267 * 200 * 4);
        assert!(
            frame
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| *pixel == [30, 255, 0, 255])
        );
        Ok(())
    })
    .unwrap();
    assert!(source.largest_read > 0 && source.largest_read <= 256 * 1024);
}

#[test]
fn an_open_read_failure_cannot_reach_the_metadata_consumer() {
    let mut source = source(fixture::video());
    let length = source.bytes.get_ref().len() as u64;
    source.fail.set(true);
    let result: io::Result<()> = with_cursor(&mut source, length, SMALL, |_| {
        panic!("failed source reached the metadata consumer")
    });
    let error = result.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(error.to_string(), "owned playback source failed");
}

#[test]
fn a_source_failure_is_terminal_and_cannot_reopen_or_resume_the_cursor() {
    let mut source = source(fixture::sized_video(640, 480, 48, 48));
    let length = source.bytes.get_ref().len() as u64;
    let fail = source.fail.clone();
    let reads = source.reads.clone();
    with_cursor(&mut source, length, SMALL, |cursor| {
        fail.set(true);
        // Stream probing can retain some complete packets, but cannot retain this whole movie.
        let mut failed = false;
        for _ in 0..49 {
            match cursor.next_frame() {
                Ok(Some(_)) => {}
                Ok(None) => panic!("source failure became a successful EOF"),
                Err(error) => {
                    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
                    assert_eq!(error.to_string(), "owned playback source failed");
                    failed = true;
                    break;
                }
            }
        }
        assert!(failed, "playback did not report the source read failure");
        fail.set(false);
        let before = reads.get();
        assert!(cursor.next_frame().is_err());
        assert!(cursor.seek(0).is_err());
        assert_eq!(
            reads.get(),
            before,
            "failed cursor touched the source again"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn malformed_and_playlist_sources_are_rejected_without_a_playback_cursor() {
    for bytes in [
        b"not a video".as_slice(),
        b"#EXTM3U\nhttp://127.0.0.1/private\n".as_slice(),
    ] {
        let result: io::Result<()> =
            with_cursor(&mut Cursor::new(bytes), bytes.len() as u64, SMALL, |_| {
                panic!("invalid source reached playback")
            });
        assert!(result.is_err());
    }
}

struct Memory(Vec<u8>);

impl Sources for Memory {
    fn length(&self) -> u64 {
        self.0.len() as u64
    }

    fn cursor(&self) -> Box<dyn ReadSeek + '_> {
        Box::new(Cursor::new(&self.0[..]))
    }
}

#[test]
fn audio_that_ends_long_before_the_video_continues_as_silence_to_the_duration() {
    // One second of Opus, then 49 seconds and 4,900 packets of video alone: the audio cursor
    // reads past all of them to find the end of its track.
    let movie = matroska::Movie {
        video_frames: 5_000,
        fps: 100,
        key_frame_interval: 100,
        audio_millis: 1_000,
    };
    let sources = Memory(matroska::movie(&movie));
    let mut opened = false;
    open(&sources, SMALL, &mut |decoder| {
        opened = true;
        assert_eq!(decoder.audio_track(), AudioTrack::Qualified);
        let duration = decoder.metadata().duration_micros;
        assert_eq!(duration, Some(movie.duration_millis() * 1000));
        assert_eq!(pcm_to_the_end(decoder)?, movie.duration_millis() * 48);
        // A seek past the end of the audio starts silence at the target.
        decoder.seek(30_000_000)?;
        assert_eq!(pcm_to_the_end(decoder)?, 20 * 48_000);
        let frame = decoder.next_frame()?.expect("video after the seek");
        assert_eq!(frame.presentation_micros, 30_000_000);
        Ok(())
    })
    .unwrap();
    assert!(opened);
}

#[test]
fn video_timestamps_that_run_backwards_keep_the_previous_frame_time() {
    // Frame 5 (500 ms) claims 250 ms and frame 13 (1,300 ms) claims 800 ms; each is shown in
    // its place in the file with the time of the frame before it.
    let movie = matroska::Movie {
        video_frames: 20,
        fps: 10,
        key_frame_interval: 10,
        audio_millis: 0,
    };
    let crafted = matroska::Crafted {
        video_back: vec![(5, 250), (13, 500)],
        ..matroska::Crafted::default()
    };
    let sources = Memory(matroska::crafted(&movie, &crafted));
    let (mut times, mut after_seek) = (Vec::new(), Vec::new());
    open(&sources, SMALL, &mut |decoder| {
        times = frame_times(decoder)?;
        decoder.seek(1_000_000)?;
        after_seek = frame_times(decoder)?;
        Ok(())
    })
    .unwrap();
    let expected: Vec<i64> = (0..20)
        .map(|frame| match frame {
            5 => 400_000,
            13 => 1_200_000,
            _ => frame * 100_000,
        })
        .collect();
    assert_eq!(times, expected);
    // After a seek the times start at the target and stay nondecreasing; frame 13 now claims
    // a time before the target, so it is preroll.
    assert_eq!(after_seek.first(), Some(&1_000_000));
    assert!(
        after_seek.is_sorted(),
        "times after the seek: {after_seek:?}"
    );
}

#[test]
fn a_last_frame_that_runs_back_before_the_seek_target_is_not_shown_at_the_end() {
    // The last frame (1,900 ms) claims 900 ms. After a seek to 1 s, frames 10 to 18 play;
    // the last is preroll, and the end must not show it after them as if the seek had
    // passed the last frame.
    let movie = matroska::Movie {
        video_frames: 20,
        fps: 10,
        key_frame_interval: 10,
        audio_millis: 0,
    };
    let crafted = matroska::Crafted {
        video_back: vec![(19, 1_000)],
        ..matroska::Crafted::default()
    };
    let sources = Memory(matroska::crafted(&movie, &crafted));
    let mut after_seek = Vec::new();
    open(&sources, SMALL, &mut |decoder| {
        decoder.seek(1_000_000)?;
        after_seek = frame_times(decoder)?;
        Ok(())
    })
    .unwrap();
    let expected: Vec<i64> = (10..19).map(|frame| frame * 100_000).collect();
    assert_eq!(after_seek, expected);
}

#[test]
fn an_audio_cluster_far_past_the_duration_ends_the_audio_and_the_session() {
    // One second of audio, then one more second in a cluster at 10^12 ms (31 years): the
    // audio ends where the jump starts, the silent tail reaches the 2 s duration and the
    // video still plays to its end.
    let movie = matroska::Movie {
        video_frames: 20,
        fps: 10,
        key_frame_interval: 10,
        audio_millis: 1_000,
    };
    let crafted = matroska::Crafted {
        audio_cluster_at: Some(1_000_000_000_000),
        ..matroska::Crafted::default()
    };
    // (audio track, duration, PCM frames, video frames, PCM frames after a seek)
    let play = |bytes: Vec<u8>| {
        let sources = Memory(bytes);
        let mut seen = (AudioTrack::Absent, None, 0, 0, 0);
        open(&sources, SMALL, &mut |decoder| {
            seen.0 = decoder.audio_track();
            seen.1 = decoder.metadata().duration_micros;
            seen.2 = pcm_within(decoder, 10 * 48_000)?;
            seen.3 = frame_times(decoder)?.len();
            // From a seek into the gap, only silence up to the duration remains.
            decoder.seek(1_500_000)?;
            seen.4 = pcm_within(decoder, 10 * 48_000)?;
            Ok(())
        })
        .unwrap();
        seen
    };
    let seen = play(matroska::crafted(&movie, &crafted));
    assert_eq!(
        seen,
        (
            AudioTrack::Qualified,
            Some(2_000_000),
            2 * 48_000,
            20,
            24_000
        )
    );
    // Without a duration, the jump ends the audio where it starts.
    let crafted = matroska::Crafted {
        no_duration: true,
        ..crafted
    };
    let seen = play(matroska::crafted(&movie, &crafted));
    assert_eq!(seen, (AudioTrack::Qualified, None, 48_000, 20, 0));
}

#[test]
fn an_opus_track_whose_decoder_cannot_open_plays_the_video_without_audio() {
    let movie = matroska::Movie {
        video_frames: 20,
        fps: 10,
        key_frame_interval: 10,
        audio_millis: 2_000,
    };
    let mut bytes = matroska::movie(&movie);
    // Channel mapping family 1 without its mapping table: the Opus decoder refuses the header.
    let head = bytes
        .windows(8)
        .position(|window| window == b"OpusHead")
        .expect("Opus header");
    bytes[head + 18] = 1;
    let sources = Memory(bytes);
    let mut frames = 0;
    open(&sources, SMALL, &mut |decoder| {
        assert_eq!(decoder.audio_track(), AudioTrack::Unqualified);
        assert!(decoder.pcm(MAX_PCM_FRAMES)?.is_none());
        while decoder.next_frame()?.is_some() {
            frames += 1;
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(frames, movie.video_frames);
}

#[test]
fn a_resize_fits_the_next_frames_and_leaves_the_frames_and_the_audio_in_order() {
    let movie = matroska::Movie {
        video_frames: 20,
        fps: 10,
        key_frame_interval: 10,
        audio_millis: 2_000,
    };
    let crafted = matroska::Crafted {
        size: Some((160, 90)),
        ..matroska::Crafted::default()
    };
    let sources = Memory(matroska::crafted(&movie, &crafted));
    let mut seen = String::new();
    open(&sources, SMALL, &mut |decoder| {
        assert_eq!(decoder.audio_track(), AudioTrack::Qualified);
        seen = pulls::resize_through(decoder, (160, 90), 100_000, 20)?;
        Ok(())
    })
    .unwrap();
    println!("{seen}");
}

#[test]
fn a_seek_to_a_shown_frames_own_time_shows_that_frame_again() {
    // Six frames a second: frame times are not whole microseconds.
    let sources = Memory(fixture::sized_video(2, 2, 6, 6));
    let mut seen = String::new();
    open(&sources, SMALL, &mut |decoder| {
        seen = pulls::redraw_each(decoder, &[0, 1, 3, 5])?;
        Ok(())
    })
    .unwrap();
    println!("{seen}");
}
