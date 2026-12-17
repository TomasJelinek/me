//! Decoded output waiting for its consumer, bounded in bytes.
//!
//! GStreamer decodes synchronously inside each push, so a single push of highly compressed
//! data (a static screencast, for example) can complete hundreds of frames before it returns.
//! Each waits as RGBA of up to 16 MiB; without a bound one push could exhaust the helper's
//! memory limit.
use super::pipeline::Output;
use std::collections::VecDeque;

/// Bytes the queue holds before it refuses more output: a pull's four frames (the host's
/// `MAX_VIDEO_PULL_FRAMES`) at the window's own pixels on a 4K display. One output is always
/// accepted, so an output larger than this still reaches the consumer.
pub(super) const QUEUE_BYTES: usize = 128 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Queue {
    outputs: VecDeque<Output>,
    bytes: usize,
    /// Outputs offered since the last `take_offered`, queued or refused.
    offered: usize,
}

impl Queue {
    /// Queue `output`, or drop it when the queue already holds `QUEUE_BYTES`. Returns whether
    /// it was queued.
    pub(super) fn offer(&mut self, output: Output) -> bool {
        self.offered += 1;
        let size = bytes_of(&output);
        if !self.outputs.is_empty() && self.bytes.saturating_add(size) > QUEUE_BYTES {
            return false;
        }
        self.bytes += size;
        self.outputs.push_back(output);
        true
    }

    pub(super) fn pop_front(&mut self) -> Option<Output> {
        let output = self.outputs.pop_front()?;
        self.bytes -= bytes_of(&output);
        Some(output)
    }

    pub(super) fn clear(&mut self) {
        self.outputs.clear();
        self.bytes = 0;
    }

    /// Drop queued video output earlier than `nanos` of stream time; audio stays.
    pub(super) fn drop_video_before(&mut self, nanos: u64) {
        let bytes = &mut self.bytes;
        self.outputs.retain(|output| {
            let keep = !matches!(output, Output::Video { nanos: time, .. } if *time < nanos);
            if !keep {
                *bytes -= bytes_of(output);
            }
            keep
        });
    }

    pub(super) fn is_empty(&self) -> bool {
        self.outputs.is_empty()
    }

    /// The time, width and height of each queued video output, in order.
    pub(super) fn video(&self) -> impl Iterator<Item = (u64, u32, u32)> + '_ {
        self.outputs.iter().filter_map(|output| match output {
            Output::Video {
                nanos,
                width,
                height,
                ..
            } => Some((*nanos, *width, *height)),
            Output::Audio { .. } => None,
        })
    }

    /// Outputs offered since the previous call, including those the bound dropped.
    pub(super) fn take_offered(&mut self) -> usize {
        std::mem::take(&mut self.offered)
    }
}

fn bytes_of(output: &Output) -> usize {
    match output {
        Output::Video { rgba, .. } => rgba.len(),
        Output::Audio { samples, .. } => samples.len() * size_of::<i16>(),
    }
}

/// The next push size from the last push: `count` bytes that completed `produced` outputs.
/// Pushes aim at about two outputs, so decoded frames waiting as RGBA stay few.
pub(super) fn next_push(
    current: usize,
    count: usize,
    produced: usize,
    min: usize,
    max: usize,
) -> usize {
    match produced {
        0 => current.saturating_mul(2).clamp(min, max),
        1 | 2 => current.clamp(min, max),
        // Size from the observed bytes per output; never grow from a push that overshot.
        _ => (count.saturating_mul(2) / produced).clamp(min, current.clamp(min, max)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(bytes: usize) -> Output {
        timed_frame(0, bytes)
    }

    fn timed_frame(nanos: u64, bytes: usize) -> Output {
        Output::Video {
            nanos,
            width: 1,
            height: 1,
            rgba: vec![0; bytes],
        }
    }

    #[test]
    fn queue_is_bounded_in_bytes_but_always_takes_one_output() {
        let mut queue = Queue::default();
        let frame_bytes = 16 * 1024 * 1024;
        let mut queued = 0;
        for _ in 0..300 {
            queued += usize::from(queue.offer(frame(frame_bytes)));
        }
        assert_eq!(queued, QUEUE_BYTES / frame_bytes);
        assert_eq!(queue.take_offered(), 300);
        assert_eq!(queue.take_offered(), 0);
        while queue.pop_front().is_some() {}
        assert!(queue.is_empty());
        // Emptied, it accepts again, even an output larger than the bound.
        assert!(queue.offer(frame(QUEUE_BYTES + 1)));
        assert!(!queue.offer(frame(1)));
        queue.clear();
        assert!(queue.offer(frame(QUEUE_BYTES)));
        assert!(!queue.offer(frame(1)));
    }

    #[test]
    fn video_before_a_new_minimum_leaves_the_queue_and_its_bytes() {
        let mut queue = Queue::default();
        for nanos in [300, 100, 500, 200] {
            assert!(queue.offer(timed_frame(nanos, 1024)));
        }
        assert!(queue.offer(Output::Audio {
            nanos: 0,
            samples: vec![0; 8],
        }));
        queue.drop_video_before(300);
        let mut left = Vec::new();
        while let Some(output) = queue.pop_front() {
            left.push(match output {
                Output::Video { nanos, .. } => nanos,
                Output::Audio { .. } => u64::MAX,
            });
        }
        assert_eq!(left, [300, 500, u64::MAX]);
        // Emptied, the queue counts no bytes: it takes its whole bound again.
        assert_eq!(queue.bytes, 0);
    }

    #[test]
    fn audio_counts_its_sample_bytes() {
        let mut queue = Queue::default();
        let samples = QUEUE_BYTES / 2 / size_of::<i16>();
        for _ in 0..2 {
            assert!(queue.offer(Output::Audio {
                nanos: 0,
                samples: vec![0; samples],
            }));
        }
        assert!(!queue.offer(Output::Audio {
            nanos: 0,
            samples: vec![0; 1],
        }));
    }

    #[test]
    fn pushes_shrink_to_the_observed_bytes_per_output() {
        let (min, max) = (512, 64 * 1024);
        // A static screencast: 64 KiB completed 400 frames; the next push aims at two.
        assert_eq!(next_push(max, max, 400, min, max), min);
        assert_eq!(next_push(max, max, 8, min, max), 16 * 1024);
        // Nothing completed: grow up to the maximum.
        assert_eq!(next_push(min, min, 0, min, max), 2 * min);
        assert_eq!(next_push(max, max, 0, min, max), max);
        // One or two outputs: keep the size.
        assert_eq!(next_push(4096, 4096, 2, min, max), 4096);
        // Many outputs never grow the push beyond its current size.
        assert_eq!(next_push(1024, 1024, 3, min, max), 682);
        assert_eq!(next_push(1024, 100, 3, min, max), min);
    }
}
