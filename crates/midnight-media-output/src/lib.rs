//! Native audio output owned on the backend playback thread.
#![deny(unsafe_code, unsafe_op_in_unsafe_fn)]

use midnight_media_host::AudioSink;
use std::io;

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
mod linux;

/// Open the default output on a feeding thread of its own
/// ([`midnight_media_host::feed`]), which refills it from a second of queued sound. Keep the
/// returned sink on this thread for playback, cancellation and destruction.
///
/// On Windows the feeding thread runs at the highest priority of its class
/// (`windows::raise_feed_priority`). An unprivileged Linux process may not raise a thread's
/// priority; there the feeding thread, which does nothing else, wakes on time unless the
/// processors are saturated, and the queue covers the playback worker's late wake-ups.
pub fn open_default() -> io::Result<Box<dyn AudioSink>> {
    midnight_media_host::feed(|| {
        #[cfg(windows)]
        {
            windows::raise_feed_priority();
            windows::open_default()
        }

        #[cfg(target_os = "linux")]
        return linux::open_default();

        #[cfg(not(any(windows, target_os = "linux")))]
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "native audio output is unavailable on this platform",
        ))
    })
}

/// Millisecond timers for this process while held. A playing video's worker sleeps until its
/// next frame is due, but Windows rounds each wait up to the system timer's period, 15.6 ms
/// unless a process asks for less, so a 60 fps video (a frame every 16.7 ms) showed some
/// frames late and skipped others. Elsewhere this does nothing: Linux waits are already
/// precise.
pub struct PreciseTimers {
    #[cfg(windows)]
    raised: bool,
}

impl PreciseTimers {
    pub fn acquire() -> Self {
        Self {
            #[cfg(windows)]
            raised: windows::raise_timer_resolution(),
        }
    }
}

impl Drop for PreciseTimers {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.raised {
            windows::restore_timer_resolution();
        }
    }
}
