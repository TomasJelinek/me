//! A video's details on the viewer's status line: its size, frame rate and bitrate, such as
//! "1920 × 1080 pixels · 29.97 fps · 8.4 Mbit/s". The size is the helper's (the oriented
//! picture's). The frame rate is measured from the decoded frames' timestamps, so it appears
//! once a few frames have arrived; the bitrate is the file's average over its duration, and
//! is left out when the duration is unknown.
use std::time::Duration;

/// Frame intervals the rate is measured from; it holds once this many have been seen.
const RATE_INTERVALS: usize = 15;
/// Intervals the rate needs before it is shown.
const SHOWN_INTERVALS: usize = 4;
/// An interval longer than this is a gap in the video, not its rate.
const LONGEST_INTERVAL: Duration = Duration::from_secs(1);

pub(crate) struct VideoInfo {
    width: u32,
    height: u32,
    /// Bits a second, over the whole file.
    bitrate: Option<u64>,
    /// The seek epoch and presentation time of the last frame seen.
    last: Option<(u64, Duration)>,
    intervals: Vec<Duration>,
}

impl VideoInfo {
    pub(crate) fn new(width: u32, height: u32, bytes: u64, duration: Option<Duration>) -> Self {
        let bitrate = duration
            .filter(|duration| duration.as_millis() > 0)
            .map(|duration| (u128::from(bytes) * 8_000 / duration.as_millis()) as u64)
            .filter(|bits| *bits > 0);
        Self {
            width,
            height,
            bitrate,
            last: None,
            intervals: Vec::with_capacity(RATE_INTERVALS),
        }
    }

    /// A decoded frame at `presentation` in seek epoch `epoch`. Frames of one epoch arrive in
    /// presentation order; a seek starts a new epoch, whose first frame follows no other.
    pub(crate) fn frame(&mut self, epoch: u64, presentation: Duration) {
        if self.intervals.len() == RATE_INTERVALS {
            return;
        }
        if let Some((last_epoch, last)) = self.last
            && last_epoch == epoch
            && let Some(interval) = presentation.checked_sub(last)
            && !interval.is_zero()
            && interval <= LONGEST_INTERVAL
        {
            self.intervals.push(interval);
        }
        self.last = Some((epoch, presentation));
    }

    /// Frames a second: the median of the intervals seen, so a frame the decoder dropped
    /// does not halve it.
    fn rate(&self) -> Option<f64> {
        if self.intervals.len() < SHOWN_INTERVALS {
            return None;
        }
        let mut intervals = self.intervals.clone();
        intervals.sort_unstable();
        Some(1.0 / intervals[intervals.len() / 2].as_secs_f64())
    }

    pub(crate) fn text(&self) -> String {
        let mut parts = vec![format!("{} × {} pixels", self.width, self.height)];
        if let Some(rate) = self.rate() {
            parts.push(format!("{} fps", rate_text(rate)));
        }
        if let Some(bits) = self.bitrate {
            parts.push(bitrate_text(bits));
        }
        parts.join(" · ")
    }
}

/// A frame rate to two decimals without trailing zeros: 30, 29.97, 12.5.
fn rate_text(rate: f64) -> String {
    let text = format!("{rate:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Bits a second as kbit/s or Mbit/s, with three significant digits at most.
fn bitrate_text(bits: u64) -> String {
    if bits >= 100_000_000 {
        format!("{} Mbit/s", (bits + 500_000) / 1_000_000)
    } else if bits >= 1_000_000 {
        format!("{:.1} Mbit/s", bits as f64 / 1e6)
    } else {
        format!("{} kbit/s", (bits + 500) / 1_000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(info: &mut VideoInfo, epoch: u64, first: u32, count: u32, micros: u64) {
        for index in first..first + count {
            info.frame(epoch, Duration::from_micros(u64::from(index) * micros));
        }
    }

    #[test]
    fn the_size_shows_at_once_and_the_bitrate_is_the_files_average() {
        // 10 MB over 10 s: 8 Mbit/s.
        let info = VideoInfo::new(1920, 1080, 10_000_000, Some(Duration::from_secs(10)));
        assert_eq!(info.text(), "1920 × 1080 pixels · 8.0 Mbit/s");
        let unknown = VideoInfo::new(640, 360, 10_000_000, None);
        assert_eq!(unknown.text(), "640 × 360 pixels");
        let empty = VideoInfo::new(640, 360, 10_000_000, Some(Duration::ZERO));
        assert_eq!(empty.text(), "640 × 360 pixels");
    }

    #[test]
    fn bitrates_read_in_kbit_or_mbit_a_second() {
        assert_eq!(bitrate_text(850_400), "850 kbit/s");
        assert_eq!(bitrate_text(999_499), "999 kbit/s");
        assert_eq!(bitrate_text(1_000_000), "1.0 Mbit/s");
        assert_eq!(bitrate_text(24_960_000), "25.0 Mbit/s");
        assert_eq!(bitrate_text(120_400_000), "120 Mbit/s");
    }

    #[test]
    fn the_frame_rate_comes_from_the_frames_timestamps() {
        let mut info = VideoInfo::new(1280, 720, 0, None);
        frames(&mut info, 1, 0, SHOWN_INTERVALS as u32, 33_333);
        assert_eq!(info.text(), "1280 × 720 pixels", "too few frames yet");
        frames(&mut info, 1, SHOWN_INTERVALS as u32, 1, 33_333);
        assert_eq!(info.text(), "1280 × 720 pixels · 30 fps");
        for (micros, shown) in [(41_708, "23.98"), (33_367, "29.97"), (80_000, "12.5")] {
            let mut info = VideoInfo::new(1, 1, 0, None);
            frames(&mut info, 1, 0, 20, micros);
            assert_eq!(info.text(), format!("1 × 1 pixels · {shown} fps"));
        }
    }

    #[test]
    fn a_seek_or_a_dropped_frame_does_not_change_the_rate() {
        let mut info = VideoInfo::new(1, 1, 0, None);
        // Two frames at 25 fps, a seek far back, three more, a dropped frame, four more.
        frames(&mut info, 1, 100, 2, 40_000);
        frames(&mut info, 2, 0, 3, 40_000);
        frames(&mut info, 2, 4, 4, 40_000);
        assert_eq!(info.text(), "1 × 1 pixels · 25 fps");
        // The same timestamp twice, or a gap of seconds, is no interval either.
        let mut info = VideoInfo::new(1, 1, 0, None);
        for micros in [
            0, 0, 5_000_000, 5_000_000, 5_020_000, 5_040_000, 5_060_000, 5_080_000,
        ] {
            info.frame(1, Duration::from_micros(micros));
        }
        assert_eq!(info.text(), "1 × 1 pixels · 50 fps");
    }
}
