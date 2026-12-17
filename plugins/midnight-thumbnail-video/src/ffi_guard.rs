//! Panic containment for the C callbacks that FFmpeg and GStreamer call.
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Run the body of a callback that C code calls: a panic returns `None` instead of
/// unwinding into C. The panic's payload is dropped under a second guard, and a payload
/// whose destructor panics as well is leaked, so that destructor cannot unwind out of the
/// callback either.
pub(crate) fn contained<T>(work: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(work))
        .map_err(|payload| {
            if let Err(nested) = catch_unwind(AssertUnwindSafe(|| drop(payload))) {
                // The second payload's destructor is unknown too; do not recurse.
                std::mem::forget(nested);
            }
        })
        .ok()
}

#[cfg(test)]
mod tests {
    use super::contained;

    /// A panic payload whose destructor panics as well.
    struct PanickingPayload;
    impl Drop for PanickingPayload {
        fn drop(&mut self) {
            panic!("payload destructor panicked");
        }
    }

    #[test]
    fn a_panic_and_its_panicking_payload_stay_inside_the_callback() {
        assert_eq!(contained(|| 7), Some(7));
        assert_eq!(contained(|| -> i32 { panic!("callback panicked") }), None);
        assert_eq!(
            contained(|| -> i32 { std::panic::panic_any(PanickingPayload) }),
            None
        );
    }
}
