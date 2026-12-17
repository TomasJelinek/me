//! Coalesced signals; callbacks only enqueue work or unpark an owning thread.
use std::sync::{Arc, Mutex};

type Callback = Arc<dyn Fn() -> bool + Send + Sync>;

#[derive(Default)]
pub(crate) struct Wake {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    callback: Option<Callback>,
    pending: bool,
    /// A `notify` found a signal pending and left it to that signal. Should the callback
    /// reject the signal in progress, it fires again instead of losing this one.
    missed: bool,
}

impl Wake {
    pub fn bind(&self, callback: Callback) {
        let pending = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.callback = Some(callback.clone());
            state.pending
        };
        if pending {
            self.fire(callback);
        }
    }
    pub fn notify(&self) {
        let callback = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.pending {
                state.missed = true;
                return;
            }
            state.pending = true;
            state.callback.clone()
        };
        if let Some(callback) = callback {
            self.fire(callback);
        }
    }
    /// The producer's last signal, such as the end of a session. Unlike `notify`, it
    /// fires even while an earlier signal is pending: a consumer waiting for this end
    /// (for example for a closing session's teardown) no longer drains, so it never
    /// resets that earlier signal. Without a bound callback the signal stays pending,
    /// so a later `bind` fires once.
    pub fn notify_final(&self) {
        let callback = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.pending = true;
            state.callback.clone()
        };
        if let Some(callback) = callback {
            self.fire(callback);
        }
    }
    /// Signal through `callback`. A rejected signal is no longer pending, unless another
    /// `notify` arrived meanwhile: that one was coalesced into this signal, so it fires
    /// now rather than being lost with it.
    ///
    /// A callback that panics counts as rejecting the signal: the panic never unwinds into
    /// the producer (the plugin dispatcher, which must still end its session and join its
    /// workers), and a later `notify` signals again.
    fn fire(&self, callback: Callback) {
        let signal = || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback())).unwrap_or(false)
        };
        while !signal() {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !std::mem::take(&mut state.missed) {
                state.pending = false;
                return;
            }
        }
    }
    pub fn reset(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.pending = false;
        state.missed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A consumer callback that panics does not unwind into the notifying thread, and the
    /// signal stays available for the next notification.
    #[test]
    fn a_panicking_callback_rejects_the_signal_without_unwinding_into_the_producer() {
        let wake = Wake::default();
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        wake.bind(Arc::new(move || {
            if counted.fetch_add(1, Ordering::Relaxed) == 0 {
                panic!("consumer callback failed");
            }
            true
        }));
        wake.notify();
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        wake.notify();
        assert_eq!(
            calls.load(Ordering::Relaxed),
            2,
            "the next notification fires again"
        );
    }
    use std::{
        sync::{
            atomic::{AtomicUsize, Ordering},
            mpsc,
        },
        time::Duration,
    };

    #[test]
    fn notification_before_binding_and_bursts_preserve_one_pending_signal() {
        let wake = Wake::default();
        wake.notify();
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        wake.bind(Arc::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
            true
        }));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        for _ in 0..1000 {
            wake.notify();
        }
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        wake.reset();
        wake.notify();
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }

    /// A notification that arrives while the callback rejects the pending signal (here,
    /// from inside the callback, as another producer thread could) fires once more
    /// instead of being coalesced into the rejected signal and lost.
    #[test]
    fn a_notification_during_a_rejected_signal_fires_again() {
        let wake = Arc::new(Wake::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let (counted, other) = (calls.clone(), Arc::downgrade(&wake));
        wake.bind(Arc::new(move || {
            if counted.fetch_add(1, Ordering::Relaxed) == 0 {
                if let Some(wake) = other.upgrade() {
                    wake.notify();
                }
                return false;
            }
            true
        }));
        wake.notify();
        assert_eq!(
            calls.load(Ordering::Relaxed),
            2,
            "the second signal was lost"
        );
        // Accepted now: further notifications coalesce until the consumer resets.
        wake.notify();
        assert_eq!(calls.load(Ordering::Relaxed), 2);
        wake.reset();
        wake.notify();
        assert_eq!(calls.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn publication_wakes_a_parked_owner_without_waiting_for_poll_timeout() {
        let wake = Arc::new(Wake::default());
        let owner = wake.clone();
        let (ready, started) = mpsc::sync_channel(1);
        let (done, finished) = mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || {
            let thread = std::thread::current();
            owner.bind(Arc::new(move || {
                thread.unpark();
                true
            }));
            ready.send(()).unwrap();
            std::thread::park_timeout(Duration::from_secs(2));
            done.send(()).unwrap();
        });
        started.recv().unwrap();
        wake.notify();
        let promptly = finished.recv_timeout(Duration::from_millis(200)).is_ok();
        worker.join().unwrap();
        assert!(
            promptly,
            "ready publication must wake the owner before fallback polling"
        );
    }
}
