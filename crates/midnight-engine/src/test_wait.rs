//! Polling waits of the tests that observe worker threads: true once `condition` holds,
//! false when `timeout` passes first.
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(2);

pub(crate) fn wait_sync(timeout: Duration, condition: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while !condition() {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(POLL);
    }
    true
}

pub(crate) async fn wait_async(timeout: Duration, condition: impl Fn() -> bool) -> bool {
    tokio::time::timeout(timeout, async {
        while !condition() {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .is_ok()
}
