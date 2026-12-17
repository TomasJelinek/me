//! The work one playback pull may do before it stops: demuxed bytes and decoded frames, as
//! the GStreamer graph budgets pushed bytes, not loop steps. A seek far into a long group of
//! pictures decodes every frame from the key frame before the target, so a step count would
//! fail a valid seek; bytes and frames bound the work by what it costs instead. A video pull
//! that exhausts its budget fails. PCM pulls use the bytes and steps alike: after an audio
//! track ends, or across a stretch without audio, the audio demuxer reads past every packet of
//! the other streams, and a PCM pull whose budget runs out ends the audio instead of failing
//! (`pcm::Timeline`). Media Foundation demuxes on its own threads, so its pulls count reads and
//! dropped frames, not bytes.
#[cfg(test)]
use std::cell::Cell;
use std::{fmt, io};

/// Source bytes one pull may demux, including skipped preroll (the GStreamer graph's
/// push budget).
#[cfg_attr(
    all(windows, not(feature = "bundled"), not(test)),
    expect(dead_code, reason = "Media Foundation counts no bytes")
)]
pub(crate) const READ_BYTES: u64 = 256 * 1024 * 1024;
/// Frames before the seek target one pull may decode and drop: 18 minutes at 60 frames per
/// second, a group of pictures longer than any encoder's default.
pub(crate) const SKIPPED_FRAMES: u32 = 64 * 1024;
/// Loop steps (packet reads, sends and receives) one pull may take: a last guard against a
/// demuxer or decoder that makes no progress, well above what the two budgets above allow.
pub(crate) const STEPS: u32 = 1024 * 1024;

/// What a budget bounds, which its error names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Work {
    Video,
    Audio,
}

pub(crate) struct DecodeBudget {
    work: Work,
    #[cfg_attr(
        all(windows, not(feature = "bundled"), not(test)),
        expect(dead_code, reason = "Media Foundation counts no bytes")
    )]
    bytes: u64,
    skipped: u32,
    steps: u32,
}

impl DecodeBudget {
    /// The budget of one video pull.
    pub(crate) fn video() -> Self {
        Self::new(Work::Video)
    }

    /// The budget of one PCM pull.
    #[cfg_attr(
        all(windows, not(feature = "bundled"), not(test)),
        expect(
            dead_code,
            reason = "Media Foundation's audio reader counts its own reads"
        )
    )]
    pub(crate) fn audio() -> Self {
        Self::new(Work::Audio)
    }

    fn new(work: Work) -> Self {
        Self {
            work,
            bytes: 0,
            skipped: 0,
            steps: 0,
        }
    }

    /// Count one loop step.
    pub(crate) fn step(&mut self) -> io::Result<()> {
        self.steps += 1;
        self.check(self.steps > STEPS)
    }

    /// Count `bytes` of demuxed source.
    #[cfg_attr(
        all(windows, not(feature = "bundled"), not(test)),
        expect(dead_code, reason = "Media Foundation counts no bytes")
    )]
    pub(crate) fn read(&mut self, bytes: u64) -> io::Result<()> {
        self.bytes = self.bytes.saturating_add(bytes);
        self.check(self.bytes > read_limit())
    }

    /// Count one decoded frame dropped before the seek target.
    pub(crate) fn skip(&mut self) -> io::Result<()> {
        self.skipped += 1;
        self.check(self.skipped > SKIPPED_FRAMES)
    }

    fn check(&self, spent: bool) -> io::Result<()> {
        if spent {
            Err(exhausted(self.work))
        } else {
            Ok(())
        }
    }
}

/// A pull spent its work budget.
#[derive(Debug)]
struct Exhausted(Work);

impl fmt::Display for Exhausted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            Work::Video => "Video decode work budget exhausted",
            Work::Audio => "Audio decode work budget exhausted",
        })
    }
}

impl std::error::Error for Exhausted {}

/// The error of a pull that spent its `work` budget.
pub(crate) fn exhausted(work: Work) -> io::Error {
    io::Error::other(Exhausted(work))
}

/// Whether `error` is a spent budget (`exhausted`).
pub(crate) fn is_exhausted(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|inner| inner.is::<Exhausted>())
}

#[cfg(test)]
thread_local! {
    static READ_LIMIT: Cell<u64> = const { Cell::new(READ_BYTES) };
}

/// Source bytes one pull may demux: `READ_BYTES`, or less in a test that lowers it.
#[cfg_attr(
    all(windows, not(feature = "bundled"), not(test)),
    expect(dead_code, reason = "Media Foundation counts no bytes")
)]
pub(crate) fn read_limit() -> u64 {
    #[cfg(test)]
    return READ_LIMIT.with(Cell::get);
    #[cfg(not(test))]
    READ_BYTES
}

/// Run `body` with pulls on this thread limited to `limit` source bytes.
#[cfg(test)]
pub(crate) fn with_read_limit<T>(limit: u64, body: impl FnOnce() -> T) -> T {
    struct Restore(u64);
    impl Drop for Restore {
        fn drop(&mut self) {
            READ_LIMIT.with(|cell| cell.set(self.0));
        }
    }
    let _restore = Restore(READ_LIMIT.with(|cell| cell.replace(limit)));
    body()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_group_of_pictures_fits_where_4096_steps_did_not() {
        // A seek ten minutes into a 30 fps stream with one key frame: 18,000 frames, each
        // a read, a send and a receive, with an audio packet between them.
        let mut budget = DecodeBudget::video();
        for _ in 0..18_000 {
            for _ in 0..4 {
                budget.step().unwrap();
            }
            budget.read(2_000).unwrap();
            budget.skip().unwrap();
        }
    }

    #[test]
    fn each_budget_ends_the_pull_and_names_its_work() {
        let mut budget = DecodeBudget::video();
        budget.read(READ_BYTES).unwrap();
        let error = budget.read(1).unwrap_err();
        assert!(is_exhausted(&error));
        assert_eq!(error.to_string(), "Video decode work budget exhausted");

        let mut budget = DecodeBudget::video();
        for _ in 0..SKIPPED_FRAMES {
            budget.skip().unwrap();
        }
        assert!(budget.skip().is_err());

        let mut budget = DecodeBudget::audio();
        for _ in 0..STEPS {
            budget.step().unwrap();
        }
        let error = budget.step().unwrap_err();
        assert!(is_exhausted(&error));
        assert_eq!(error.to_string(), "Audio decode work budget exhausted");
        assert!(!is_exhausted(&io::Error::other("other")));
    }

    #[test]
    fn a_test_may_lower_the_read_budget_for_its_thread() {
        let mut budget = DecodeBudget::audio();
        with_read_limit(10, || {
            budget.read(10).unwrap();
            assert!(budget.read(1).is_err());
        });
        assert_eq!(read_limit(), READ_BYTES);
    }
}
