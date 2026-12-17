//! Turns timestamped decoded PCM into the contiguous blocks that `PlaybackDecoder::pcm` returns,
//! for every decoder family: 48 kHz stereo from the last seek target, preroll dropped, gaps and
//! the tail up to the container duration filled with silence. A gap that reaches past the
//! duration, or a forward jump longer than any real gap, ends the audio instead
//! (`media::resumption`). So does a pull that spends its decode budget without finding more
//! audio, and one whose clips all lie before the position (timestamps that ran backwards).
use crate::{
    decode_budget,
    media::{Block, MAX_PCM_FRAMES, Resumption, resumption},
};
use std::io;

pub const RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;
/// Clips one pull may decode, most of them preroll or audio before a backward jump.
const MAX_CLIPS: usize = 4096;
/// How far a clip's timestamp may lie from the end of the clip before it, 5 ms, and still
/// continue it seamlessly. Timestamps are rounded (to 100 ns by Media Foundation, a frame
/// either way at 48 kHz; to a millisecond by Matroska, 24 frames), and a frame of silence or
/// a skipped frame between decoded frames every 21-64 ms made the sound buzz like a robot's.
/// Beyond this the clip is placed by its timestamp: a real gap is silence, a clip further
/// back is preroll or timestamps running backwards, and sound never drifts further than this
/// from its timestamps.
const JITTER_FRAMES: i128 = 240;

/// Interleaved 48 kHz stereo samples that start `start` frames after the container start.
pub struct Clip {
    pub start: i128,
    pub samples: Vec<i16>,
}

impl Clip {
    /// A clip that starts `start_nanos` after the container start.
    #[cfg_attr(
        all(not(feature = "system"), not(test)),
        expect(dead_code, reason = "the bundled decoder counts frames")
    )]
    pub fn at_nanos(start_nanos: i64, samples: Vec<i16>) -> Self {
        Self {
            start: (i128::from(start_nanos) * i128::from(RATE)).div_euclid(1_000_000_000),
            samples,
        }
    }
}

pub struct Timeline {
    duration_micros: Option<u64>,
    /// The container states the duration; a demuxer did not extend it to the audio's
    /// timestamps (GStreamer's Matroska demuxer does).
    trusted: bool,
    target_micros: u64,
    submitted: u64,
    /// The current clip and its first frame, counted from the seek target.
    held: Option<(i128, Vec<i16>)>,
    /// Where the last decoded clip ended, counted from the seek target.
    last_end: Option<i128>,
    ended: bool,
    /// The audio ended at a forward jump: no silent tail follows.
    jumped: bool,
}

impl Timeline {
    pub fn new(duration_micros: Option<u64>, trusted: bool) -> Self {
        Self {
            duration_micros,
            trusted,
            target_micros: 0,
            submitted: 0,
            held: None,
            last_end: None,
            ended: false,
            jumped: false,
        }
    }

    /// Start a new epoch at `target_micros`; the decoder repositions itself.
    pub fn seek(&mut self, target_micros: u64) {
        self.target_micros = target_micros;
        self.submitted = 0;
        self.held = None;
        self.last_end = None;
        self.ended = false;
        self.jumped = false;
    }

    /// The end of the media in frames from the seek target, when its duration is known.
    fn end(&self) -> Option<i128> {
        self.duration_micros
            .map(|duration| micros_frames(duration.saturating_sub(self.target_micros)))
    }

    /// Up to `credit` frames. `decode` returns the next clip, or `None` at the end of the audio.
    pub fn next(
        &mut self,
        credit: u16,
        mut decode: impl FnMut() -> io::Result<Option<Clip>>,
    ) -> io::Result<Option<Block>> {
        if credit == 0 || credit > MAX_PCM_FRAMES {
            return Err(invalid("audio credit exceeds the PCM block limit"));
        }
        let first_frame = self.submitted;
        let mut samples = Vec::with_capacity(usize::from(credit) * CHANNELS);
        self.fill(credit, &mut samples, &mut decode)?;
        if samples.is_empty() && !self.ended {
            // Every clip of the pull lay before the position: the timestamps ran backwards
            // past any preroll. The audio ends; silence fills the rest of the duration.
            (self.held, self.ended) = (None, true);
            self.fill(credit, &mut samples, &mut decode)?;
        }
        Ok((!samples.is_empty()).then_some(Block {
            first_frame,
            samples,
        }))
    }

    fn fill(
        &mut self,
        credit: u16,
        samples: &mut Vec<i16>,
        decode: &mut impl FnMut() -> io::Result<Option<Clip>>,
    ) -> io::Result<()> {
        for _ in 0..MAX_CLIPS {
            let remaining = usize::from(credit) - samples.len() / CHANNELS;
            if remaining == 0 {
                break;
            }
            if self.held.is_none() && !self.ended {
                match decode() {
                    Ok(Some(clip)) => {
                        let mut placed = self.place(clip)?;
                        let frames = (placed.1.len() / CHANNELS) as i128;
                        if let Some(end) = self.last_end
                            && (placed.0 - end).abs() <= JITTER_FRAMES
                        {
                            placed.0 = end;
                        }
                        self.last_end = Some(placed.0 + frames);
                        let position = i128::from(self.submitted);
                        match resumption(placed.0, frames, position, self.end(), self.trusted) {
                            Resumption::Play => self.held = Some(placed),
                            Resumption::Ended => self.ended = true,
                            Resumption::Jumped => (self.ended, self.jumped) = (true, true),
                        }
                    }
                    Ok(None) => self.ended = true,
                    // The pull read its whole budget without finding more audio: a track that
                    // ends early in a long, high-bitrate video. It ends there; the demuxer
                    // does not read the rest of the file pull after pull.
                    Err(error) if decode_budget::is_exhausted(&error) => self.ended = true,
                    Err(error) => return Err(error),
                }
            }
            let position = i128::from(self.submitted);
            let frames = if let Some((start, clip)) = &self.held {
                if *start > position {
                    let gap = (*start - position).min(remaining as i128) as usize;
                    samples.resize(samples.len() + gap * CHANNELS, 0);
                    gap
                } else {
                    let total = clip.len() / CHANNELS;
                    let offset = (position - *start).min(total as i128) as usize;
                    let frames = remaining.min(total - offset);
                    samples
                        .extend_from_slice(&clip[offset * CHANNELS..(offset + frames) * CHANNELS]);
                    if offset + frames == total {
                        self.held = None;
                    }
                    frames
                }
            } else {
                // The media timeline can extend beyond the audio stream. Explicit silence
                // keeps video aligned through that tail.
                let end = match self.end() {
                    Some(end) if !self.jumped => end,
                    _ => position,
                };
                let frames = (end - position).clamp(0, remaining as i128) as usize;
                samples.resize(samples.len() + frames * CHANNELS, 0);
                if frames == 0 {
                    break;
                }
                frames
            };
            self.submitted = self
                .submitted
                .checked_add(frames as u64)
                .ok_or_else(|| invalid("audio sequence exhausted"))?;
        }
        Ok(())
    }

    fn place(&self, clip: Clip) -> io::Result<(i128, Vec<i16>)> {
        if clip.samples.is_empty() || !clip.samples.len().is_multiple_of(CHANNELS) {
            return Err(invalid("decoded audio is not whole stereo frames"));
        }
        Ok((clip.start - micros_frames(self.target_micros), clip.samples))
    }
}

/// 48 kHz frames in `micros`.
fn micros_frames(micros: u64) -> i128 {
    (i128::from(micros) * i128::from(RATE)).div_euclid(1_000_000)
}

fn invalid(detail: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{decode_budget::Work, media::MAX_AUDIO_GAP_FRAMES};

    fn clip(start_millis: i64, frames: usize, value: i16) -> Clip {
        Clip::at_nanos(start_millis * 1_000_000, vec![value; frames * CHANNELS])
    }

    #[test]
    fn preroll_is_dropped_gaps_are_silent_and_the_tail_reaches_the_duration() {
        let mut timeline = Timeline::new(Some(100_000), true);
        timeline.seek(10_000);
        // 5 ms of preroll before the 10 ms target, then a clip 50 ms after the target.
        let mut clips = vec![clip(60, 48, 7), clip(5, 240, 3)];
        let block = timeline.next(4_800, || Ok(clips.pop())).unwrap().unwrap();
        assert_eq!(block.first_frame, 0);
        // 2400 silent frames (the 50 ms gap), 48 frames of 7, then silence to 100 ms.
        let frames = block.samples.len() / CHANNELS;
        assert_eq!(frames, 90 * 48);
        assert!(
            block.samples[..2_400 * CHANNELS]
                .iter()
                .all(|sample| *sample == 0)
        );
        assert!(
            block.samples[2_400 * CHANNELS..2_448 * CHANNELS]
                .iter()
                .all(|sample| *sample == 7)
        );
        assert!(
            block.samples[2_448 * CHANNELS..]
                .iter()
                .all(|sample| *sample == 0)
        );
        assert!(timeline.next(4_800, || Ok(None)).unwrap().is_none());
    }

    /// A clip of `frames` frames of `value` that starts `start` 48 kHz frames in.
    fn clip_at(start: i128, frames: usize, value: i16) -> Clip {
        Clip {
            start,
            samples: vec![value; frames * CHANNELS],
        }
    }

    #[test]
    fn clips_a_little_off_their_predecessor_continue_it_without_a_break() {
        // Each clip starts up to 5 ms after or before the end of the one before it (rounded
        // timestamps): the sound goes on without silence or a skip between them.
        let mut timeline = Timeline::new(None, true);
        let mut clips = vec![
            clip_at(1_920 - 240, 480, 8),
            clip_at(1_440 + 240, 480, 7),
            clip_at(960 - 1, 480, 6),
            clip_at(480 + 24, 480, 5),
            clip_at(0, 480, 4),
        ];
        let block = timeline.next(4_800, || Ok(clips.pop())).unwrap().unwrap();
        let expected: Vec<i16> = [4, 5, 6, 7, 8]
            .into_iter()
            .flat_map(|value| [value; 480 * CHANNELS])
            .collect();
        assert_eq!(block.samples, expected);
        // A seek starts anew: its first clip lies where its timestamp says.
        timeline.seek(0);
        let mut clips = vec![clip_at(24, 480, 4)];
        let block = timeline.next(4_800, || Ok(clips.pop())).unwrap().unwrap();
        assert!(block.samples[..24 * CHANNELS].iter().all(|s| *s == 0));
        assert!(block.samples[24 * CHANNELS..].iter().all(|s| *s == 4));
    }

    #[test]
    fn a_gap_longer_than_the_jitter_is_silence_and_sound_returns_to_its_timestamps() {
        // 10 ms, a clip 5 ms later still continuing it, then one 6 ms after that clip.
        let mut timeline = Timeline::new(None, true);
        let mut clips = vec![
            clip_at(960 + 240 + 288, 480, 6),
            clip_at(480 + 240, 480, 5),
            clip_at(0, 480, 4),
        ];
        let block = timeline.next(9_600, || Ok(clips.pop())).unwrap().unwrap();
        let frames = |value| block.samples.iter().filter(|s| **s == value).count() / CHANNELS;
        assert_eq!((frames(4), frames(5), frames(6)), (480, 480, 480));
        // The 5s continued the 4s; the 6s start at their own timestamp.
        assert_eq!(block.samples[480 * CHANNELS], 5);
        let sixes = block.samples.iter().position(|s| *s == 6).unwrap() / CHANNELS;
        assert_eq!(sixes, 960 + 240 + 288);
    }

    #[test]
    fn blocks_are_contiguous_within_their_credit() {
        let mut timeline = Timeline::new(None, true);
        let mut clips = vec![clip(0, 100, 1)];
        let first = timeline.next(60, || Ok(clips.pop())).unwrap().unwrap();
        let second = timeline.next(60, || Ok(clips.pop())).unwrap().unwrap();
        assert_eq!((first.first_frame, first.samples.len()), (0, 120));
        assert_eq!((second.first_frame, second.samples.len()), (60, 80));
        assert!(timeline.next(60, || Ok(None)).unwrap().is_none());
    }

    #[test]
    fn invalid_credit_and_partial_frames_are_rejected() {
        let mut timeline = Timeline::new(None, true);
        assert!(timeline.next(0, || Ok(None)).is_err());
        assert!(timeline.next(MAX_PCM_FRAMES + 1, || Ok(None)).is_err());
        let odd = Clip {
            start: 0,
            samples: vec![1; 3],
        };
        let mut clips = vec![odd];
        assert!(timeline.next(10, || Ok(clips.pop())).is_err());
    }

    /// The frames until the end, at most `limit`, and whether any came from a clip of 9s.
    fn to_the_end(timeline: &mut Timeline, mut clips: Vec<Clip>, limit: usize) -> (usize, bool) {
        let (mut frames, mut nines) = (0, false);
        while let Some(block) = timeline.next(4_800, || Ok(clips.pop())).unwrap() {
            frames += block.samples.len() / CHANNELS;
            nines |= block.samples.contains(&9);
            assert!(frames <= limit, "PCM ran past {limit} frames");
        }
        (frames, nines)
    }

    #[test]
    fn audio_that_jumps_past_the_duration_ends_and_the_tail_stops_at_the_duration() {
        // 10 ms of audio, then a clip 10^12 ms (31 years) later.
        let jump = || vec![clip(1_000_000_000_000, 480, 9), clip(0, 480, 5)];
        let mut timeline = Timeline::new(Some(100_000), true);
        assert_eq!(to_the_end(&mut timeline, jump(), 48_000), (4_800, false));
        // Without a duration, or with an untrusted one the jump itself extended, the audio
        // ends where the jump starts.
        let mut timeline = Timeline::new(None, true);
        assert_eq!(to_the_end(&mut timeline, jump(), 48_000), (480, false));
        let mut timeline = Timeline::new(Some(1_000_000_000_010_000), false);
        assert_eq!(to_the_end(&mut timeline, jump(), 48_000), (480, false));
        // A gap within the duration, or a plausible one without a duration, is still silence.
        let gap = || vec![clip(60, 480, 9), clip(0, 480, 5)];
        let mut timeline = Timeline::new(Some(120_000), true);
        assert_eq!(
            to_the_end(&mut timeline, gap(), 2 * 48_000),
            (120 * 48, true)
        );
        let mut timeline = Timeline::new(None, true);
        assert_eq!(
            to_the_end(&mut timeline, gap(), 2 * 48_000),
            (70 * 48, true)
        );
    }

    #[test]
    fn a_trusted_duration_keeps_a_long_gap_and_a_clip_just_past_it() {
        // 10 ms of audio, a gap of 11 minutes, 10 ms more: a stated 12-minute duration keeps
        // the gap as silence; an untrusted one ends the audio at the gap.
        let minutes = |count: i64| count * 60_000;
        let gap = || vec![clip(minutes(11), 480, 9), clip(0, 480, 5)];
        let duration = Some(minutes(12) as u64 * 1_000);
        let whole = minutes(12) as usize * 48;
        let mut timeline = Timeline::new(duration, true);
        assert_eq!(to_the_end(&mut timeline, gap(), whole), (whole, true));
        let mut timeline = Timeline::new(duration, false);
        assert_eq!(to_the_end(&mut timeline, gap(), whole), (480, false));
        // A last clip that starts a few milliseconds past a duration rounded down still
        // plays; one beyond a clip and 100 ms ends the audio.
        let late = |millis| vec![clip(millis, 480, 9), clip(0, 480, 5)];
        let mut timeline = Timeline::new(Some(100_000), true);
        assert_eq!(
            to_the_end(&mut timeline, late(103), 48_000),
            (113 * 48, true)
        );
        let mut timeline = Timeline::new(Some(100_000), true);
        assert_eq!(to_the_end(&mut timeline, late(201), 48_000), (4_800, false));
        assert!(MAX_AUDIO_GAP_FRAMES < minutes(11) as i128 * 48);
    }

    #[test]
    fn a_spent_budget_ends_the_audio_with_its_silent_tail() {
        let mut timeline = Timeline::new(Some(100_000), true);
        let mut pulls = vec![
            Err(decode_budget::exhausted(Work::Audio)),
            Ok(Some(clip(0, 480, 5))),
        ];
        let block = timeline
            .next(4_800, || pulls.pop().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(block.samples.len() / CHANNELS, 4_800);
        assert!(block.samples[..480 * CHANNELS].iter().all(|s| *s == 5));
        assert!(block.samples[480 * CHANNELS..].iter().all(|s| *s == 0));
        assert!(timeline.next(4_800, || unreachable!()).unwrap().is_none());
        // Any other failure is the decoder's and fails the pull.
        let mut timeline = Timeline::new(Some(100_000), true);
        assert!(
            timeline
                .next(4_800, || Err(io::Error::other("broken")))
                .is_err()
        );
    }

    #[test]
    fn timestamps_that_run_back_past_every_clip_of_a_pull_end_the_audio() {
        // 10 ms of audio, then clip after clip that claims to start at 0 again.
        let mut timeline = Timeline::new(Some(100_000), true);
        let mut first = Some(clip(0, 480, 5));
        let block = timeline
            .next(480, || {
                Ok(Some(first.take().unwrap_or_else(|| clip(0, 480, 9))))
            })
            .unwrap()
            .unwrap();
        assert_eq!(block.samples.len() / CHANNELS, 480);
        let mut frames = 0;
        while let Some(block) = timeline.next(4_800, || Ok(Some(clip(0, 480, 9)))).unwrap() {
            assert!(!block.samples.contains(&9));
            frames += block.samples.len() / CHANNELS;
        }
        assert_eq!(frames, 4_800 - 480);
    }
}
