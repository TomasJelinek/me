//! Locked-down video playback worker with the bundled FFmpeg profile. Native source access
//! stays in its host.
#![forbid(unsafe_code)]

use std::io;

fn main() -> io::Result<()> {
    #[cfg(target_os = "linux")]
    midnight_thumbnail_video::playback_worker::limit_malloc_arenas();
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    // The decoder and its scaler run on several threads of this process.
    midnight_worker_sdk::enter_allowing_threads(&mut input, &mut output)?;
    midnight_thumbnail_video::playback_worker::serve(
        input,
        output,
        midnight_thumbnail_video::playback::open,
    )
}
