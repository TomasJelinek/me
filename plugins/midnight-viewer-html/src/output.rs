//! Bounded browser output: controls retain FIFO ordering, paints and browser state
//! retain only their latest value, and resource releases wait in their own lane. Cursor
//! and link-hover changes keep their place among the controls, but a newer value replaces
//! a pending one that no other control has followed yet.
use midnight_web_viewer_api as api;
use std::collections::VecDeque;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

/// FIFO control capacity. Host resource requests are separately limited to
/// `MAX_IN_FLIGHT` (32), so they alone can never fill it, and a page's cursor and
/// link-hover changes coalesce, so a script cannot fill it with them either.
pub(crate) const CONTROL_CAPACITY: usize = 256;
/// Pending `ResourceRelease` events. Every one returns a distinct live host
/// capability (the host keeps at most 2048), so a conforming host cannot fill it.
pub(crate) const RELEASE_CAPACITY: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ViewPaint {
    pub session: u64,
    pub document: u64,
    pub viewport_revision: u64,
    pub width: u32,
    pub height: u32,
    pub serial: u64,
}

pub(crate) struct PendingFrame {
    event: api::Event,
    view: Option<ViewPaint>,
}

pub(crate) struct Output {
    controls: Mutex<VecDeque<api::Event>>,
    wake: mpsc::SyncSender<()>,
    pub(crate) frame: Mutex<Option<PendingFrame>>,
    state: Mutex<Option<api::Event>>,
    releases: Mutex<VecDeque<api::Event>>,
    pub(crate) failed: AtomicBool,
    finished: AtomicBool,
}
pub(crate) struct Receiver {
    wake: mpsc::Receiver<()>,
    consecutive_controls: usize,
}
pub(crate) fn channel() -> (Arc<Output>, Receiver) {
    let (wake, wakeups) = mpsc::sync_channel(1);
    (
        Arc::new(Output {
            controls: Mutex::new(VecDeque::new()),
            wake,
            frame: Mutex::new(None),
            state: Mutex::new(None),
            releases: Mutex::new(VecDeque::new()),
            failed: AtomicBool::new(false),
            finished: AtomicBool::new(false),
        }),
        Receiver {
            wake: wakeups,
            consecutive_controls: 0,
        },
    )
}
fn take(slot: &Mutex<Option<api::Event>>) -> Option<api::Event> {
    slot.lock().ok().and_then(|mut value| value.take())
}
/// Page state that only matters at its newest value: the cursor and the hovered link.
fn coalesces(kind: &api::EventKind) -> bool {
    matches!(
        kind,
        api::EventKind::Cursor(_) | api::EventKind::LinkHover { .. }
    )
}
/// Queues a control. A cursor or link-hover change replaces the pending one of its kind
/// when only other such changes follow it, so the host still sees every other control
/// after the same cursor and hover as the page had then (a `LinkActivated` after its
/// `LinkHover`), and the newest value is always written. A page that keeps changing
/// both holds at most one of each after its newest other control. False when full.
fn queue_control(controls: &mut VecDeque<api::Event>, event: api::Event) -> bool {
    if coalesces(&event.kind)
        && let Some(pending) = controls
            .iter_mut()
            .rev()
            .take_while(|pending| coalesces(&pending.kind))
            .find(|pending| {
                std::mem::discriminant(&pending.kind) == std::mem::discriminant(&event.kind)
                    && pending.header.session == event.header.session
                    && pending.header.document == event.header.document
            })
    {
        *pending = event;
        return true;
    }
    controls.len() < CONTROL_CAPACITY && {
        controls.push_back(event);
        true
    }
}
fn take_frame(slot: &Mutex<Option<PendingFrame>>) -> Option<api::Event> {
    slot.lock()
        .ok()
        .and_then(|mut value| value.take())
        .map(|pending| pending.event)
}
impl Output {
    pub(crate) fn emit(&self, header: api::Header, kind: api::EventKind) {
        self.emit_inner(header, kind, None);
    }
    pub(crate) fn emit_view_frame(&self, header: api::Header, frame: api::Frame, serial: u64) {
        let view = ViewPaint {
            session: header.session,
            document: header.document,
            viewport_revision: frame.viewport_revision,
            width: frame.width,
            height: frame.height,
            serial,
        };
        self.emit_inner(header, api::EventKind::Frame(frame), Some(view));
    }
    /// Reclaims only the still-pending, uncomposited view paint with this identity.
    /// The patch must leave the bytes unchanged when it returns `false`.
    pub(crate) fn take_view_pixels(
        &self,
        previous: ViewPaint,
        patch: impl FnOnce(&mut [u8]) -> bool,
    ) -> Option<Vec<u8>> {
        let mut slot = self.frame.lock().ok()?;
        let pending = slot.as_mut()?;
        if pending.view != Some(previous) {
            return None;
        }
        let api::EventKind::Frame(frame) = &mut pending.event.kind else {
            return None;
        };
        if !patch(&mut frame.rgba) {
            return None;
        }
        let api::EventKind::Frame(frame) = slot.take()?.event.kind else {
            return None;
        };
        Some(frame.rgba)
    }
    fn emit_inner(&self, header: api::Header, kind: api::EventKind, view: Option<ViewPaint>) {
        // Provider events are validated before queueing (without copying frame pixels),
        // so the writer can only fail on a broken pipe. An out-of-budget event becomes a
        // bounded error instead of terminating the transport.
        let message = api::Message::Event(api::Event { header, kind });
        let valid = message.validate().is_ok();
        let api::Message::Event(mut event) = message else {
            return;
        };
        if !valid {
            event.kind = api::EventKind::Error {
                code: api::ErrorCode::Runtime,
                message: "Browser event exceeded protocol limits".into(),
            };
        }
        match event.kind {
            api::EventKind::Frame(_) => {
                if let Ok(mut frame) = self.frame.lock() {
                    #[cfg(feature = "diagnostic-timing")]
                    crate::trace::record(
                        crate::trace::Event::FrameQueued,
                        event.header.document,
                        0,
                    );
                    *frame = Some(PendingFrame { event, view });
                }
            }
            // Only the newest title/loading/zoom state matters; a title-changing script
            // cannot flood the bounded control queue.
            api::EventKind::State(_) => {
                if let Ok(mut state) = self.state.lock() {
                    *state = Some(event);
                }
            }
            api::EventKind::ResourceRelease { .. } => {
                let queued = self.releases.lock().is_ok_and(|mut releases| {
                    releases.len() < RELEASE_CAPACITY && {
                        releases.push_back(event);
                        true
                    }
                });
                if !queued {
                    self.failed.store(true, Ordering::Release);
                }
            }
            _ => {
                let queued = self
                    .controls
                    .lock()
                    .is_ok_and(|mut controls| queue_control(&mut controls, event));
                if !queued {
                    self.failed.store(true, Ordering::Release);
                }
            }
        }
        // A single retained wake is enough: the reader always rechecks every queue.
        // Full means a wake is already pending; no frame/control storage is added.
        let _ = self.wake.try_send(());
    }
    /// Drops the presentation of a retired document (its paint and state).
    pub(crate) fn discard_presentation(&self) {
        if let Ok(mut value) = self.frame.lock() {
            *value = None;
        }
        if let Ok(mut value) = self.state.lock() {
            *value = None;
        }
    }
    /// Tests: the oldest queued control, without the frame, state and release lanes.
    #[cfg(all(test, feature = "native-cef"))]
    pub(crate) fn take_control(&self) -> Option<api::Event> {
        self.controls.lock().ok()?.pop_front()
    }
    /// Lets the reader return `None` once everything queued has been written. The
    /// reader's own `Output` keeps the wake sender alive, so disconnection never ends it.
    pub(crate) fn finish(&self) {
        self.finished.store(true, Ordering::Release);
        let _ = self.wake.try_send(());
    }
}
impl Receiver {
    pub(crate) fn next(&mut self, output: &Output) -> Option<api::Event> {
        loop {
            // Read before the queues: every event emitted before `finish()` is then
            // visible to this pass. Reading it after the empty checks could end the
            // writer before an event (such as Closed) queued just before `finish()`.
            let finished = output.finished.load(Ordering::Acquire);
            // Resource/state traffic must not starve an already painted viewport.
            if self.consecutive_controls >= 8 {
                self.consecutive_controls = 0;
                if let Some(frame) = take_frame(&output.frame) {
                    return Some(frame);
                }
            }
            // A taken control is no longer pending: a later cursor or hover queues anew.
            let control = output.controls.lock().ok()?.pop_front();
            if let Some(event) = control {
                self.consecutive_controls += 1;
                return Some(event);
            }
            // Releases follow every earlier FIFO control, including reads of the same
            // resource, and are written before newer frames once controls are idle.
            let release = output
                .releases
                .lock()
                .ok()
                .and_then(|mut releases| releases.pop_front());
            if let Some(event) = release.or_else(|| take(&output.state)) {
                self.consecutive_controls += 1;
                return Some(event);
            }
            if let Some(frame) = take_frame(&output.frame) {
                self.consecutive_controls = 0;
                return Some(frame);
            }
            #[cfg(test)]
            tests::pass_found_queues_empty();
            if finished {
                return None;
            }
            // Sleeping has no polling latency. An event or `finish()` arriving between
            // the reads above and this receive leaves a token, so no notification is lost.
            self.wake.recv().ok()?;
        }
    }
}

#[cfg(test)]
#[path = "output_tests.rs"]
mod tests;
