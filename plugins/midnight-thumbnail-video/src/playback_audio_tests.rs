//! The bundled PCM cursor against a lowered read budget, which only a test build can lower.
use crate::{
    decode_budget,
    media::{AudioTrack, OutputBounds},
    playback,
    playback_worker::{PlaybackDecoder, Sources},
};
use midnight_thumbnail_sdk::ReadSeek;
use std::io::Cursor;

#[path = "../tests/fixtures/matroska.rs"]
mod matroska;
#[path = "../tests/fixtures/pulls.rs"]
mod pulls;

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
fn audio_that_ends_early_ends_where_a_pull_spends_its_read_budget() {
    // One second of Opus, then 49 seconds of video alone: about 500 KiB that the audio demuxer
    // reads to find the end of its track, more than a pull may read here. The audio ends where
    // the budget runs out, and silence fills the rest of the duration.
    let movie = matroska::Movie {
        video_frames: 5_000,
        fps: 100,
        key_frame_interval: 100,
        audio_millis: 1_000,
    };
    let sources = Memory(matroska::movie(&movie));
    let (track, frames) = decode_budget::with_read_limit(16 * 1024, || {
        let mut seen = (AudioTrack::Absent, 0);
        let bounds = OutputBounds {
            width: 32,
            height: 32,
        };
        playback::open(
            &sources,
            bounds,
            &mut |decoder: &mut dyn PlaybackDecoder| {
                seen = (decoder.audio_track(), pulls::pcm_to_the_end(decoder)?);
                Ok(())
            },
        )
        .map(|()| seen)
    })
    .unwrap();
    assert_eq!(track, AudioTrack::Qualified);
    assert_eq!(frames, movie.duration_millis() * 48);
}

#[test]
fn the_read_budget_bounds_each_pull_not_the_session() {
    // Within the audio, each pull reads one 21 KB picture and a few audio packets: a budget of
    // a small part of the file still plays all of it.
    let movie = matroska::Movie {
        video_frames: 50,
        fps: 10,
        key_frame_interval: 10,
        audio_millis: 5_000,
    };
    let crafted = matroska::Crafted {
        size: Some((160, 90)),
        ..matroska::Crafted::default()
    };
    let bytes = matroska::crafted(&movie, &crafted);
    let sources = Memory(bytes.clone());
    let limit = 64 * 1024;
    assert!(bytes.len() > 10 * limit as usize);
    let frames = decode_budget::with_read_limit(limit, || {
        let mut frames = 0;
        let bounds = OutputBounds {
            width: 32,
            height: 32,
        };
        playback::open(
            &sources,
            bounds,
            &mut |decoder: &mut dyn PlaybackDecoder| {
                frames = pulls::pcm_to_the_end(decoder)?;
                Ok(())
            },
        )
        .map(|()| frames)
    })
    .unwrap();
    assert_eq!(frames, 5 * 48_000);
}
