//! One bounded backend worker retains native ownership and services it while idle.
use crate::{
    Outbox, file_targets,
    resident_tasks::ResidentTasks,
    retirement::{RetirementLease, RetirementWaiter},
    task_lifetime::TaskLifetime,
};
use midnight_core::{
    Cancellation, ClipboardService, ClipboardSession, ClipboardWaker, DesktopActionResult,
    DesktopRequestId, Event, FileClipboard, FileClipboardIntent, FsError,
    MAX_NATIVE_TRANSFER_ROOTS, SelectedFiles,
};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio::sync::mpsc;

/// Pump interval of an open session without a waker (a Linux session whose eventfd could
/// not be created, for example). Such a session must keep serving other applications'
/// selection and paste requests between commands.
const PUMP_INTERVAL: Duration = Duration::from_millis(10);
/// Longest idle wait of a session with a waker. A queued request, Controller drop and the
/// session's own owner events (on Windows, WM_DESTROYCLIPBOARD) end the wait, so its expiry
/// is never needed for correctness. It only bounds the effect of a lost wakeup (a platform
/// defect) to the engine's actor shutdown bound of five seconds, at a cost of 0.2 idle
/// wakeups per second instead of up to 100 for the `PUMP_INTERVAL` pump.
const IDLE_WAIT: Duration = Duration::from_secs(5);

/// The open session's waker, shared by the native worker, which installs it, and the
/// controller, which calls it after queueing a request and when it is dropped.
#[derive(Default)]
struct Wake(Mutex<Option<ClipboardWaker>>);
impl Wake {
    fn install(&self, waker: Option<ClipboardWaker>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = waker;
    }
    fn wake(&self) {
        // Called outside the lock: the worker may replace the waker meanwhile, and a waker
        // stays safe to call after its session was closed.
        let waker = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(waker) = waker {
            waker();
        }
    }
}

/// The worker's native session. It never leaves the worker thread; only its waker is
/// shared with the controller.
struct Native {
    session: Option<Box<dyn ClipboardSession>>,
    wake: Arc<Wake>,
    /// The open session has a waker, so its idle waits need no short timer.
    wakes: bool,
}
impl Native {
    fn new(wake: Arc<Wake>) -> Self {
        Self {
            session: None,
            wake,
            wakes: false,
        }
    }
    fn open(&mut self, session: Box<dyn ClipboardSession>) {
        let waker = session.waker();
        self.wakes = waker.is_some();
        // Installed before the worker next checks its inbox (see `next_request`).
        self.wake.install(waker);
        self.session = Some(session);
    }
    fn close(&mut self) {
        self.wake.install(None);
        self.wakes = false;
        self.session = None;
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        // The session drops here, on the worker thread; the controller keeps no waker.
        self.close();
    }
}

enum Action {
    Text(String),
    Image(midnight_core::ClipboardPixels),
    Generated(Arc<dyn midnight_core::GeneratedTextSource>, Cancellation),
    ReadText,
    ReadImage,
    Files(SelectedFiles, FileClipboardIntent),
    Captured(Arc<dyn midnight_core::CapturedClipboardFiles>, Cancellation),
    Read(PathBuf),
    ReadCaptured(Arc<dyn midnight_core::CapturedClipboardFiles>, Cancellation),
}
struct Request {
    id: DesktopRequestId,
    action: Action,
}
impl Request {
    fn failure(&self, error: FsError) -> Event {
        match &self.action {
            Action::ReadText => Event::PathClipboardTextRead {
                request: self.id,
                result: Err(error),
            },
            Action::ReadImage => Event::ClipboardImageRead {
                request: self.id,
                result: Err(error),
            },
            Action::ReadCaptured(_, _) => Event::ClipboardFilesRead {
                request: self.id,
                destination: PathBuf::new(),
                result: Err(error),
            },
            Action::Read(destination) => Event::ClipboardFilesRead {
                request: self.id,
                destination: destination.clone(),
                result: Err(error),
            },
            _ => Event::DesktopActionFinished {
                request: self.id,
                result: Err(error),
            },
        }
    }
}
// One private inbox plus one serialized rejected request; existing queue bound stays 16.
pub(crate) const RETIREMENT_CAPACITY: usize = 2;
pub(crate) struct Retirement {
    pub(crate) worker: RetirementLease,
    pub(crate) rejected: RetirementWaiter,
}
struct NativeWorker {
    receiver: mpsc::Receiver<Request>,
    service: Option<Arc<dyn ClipboardService>>,
    _scope: TaskLifetime,
}
struct Rejected {
    request: Request,
    _scope: TaskLifetime,
}
pub(crate) struct Controller {
    resident: midnight_work_budget::resident::Spawner,
    sender: Option<mpsc::Sender<Request>>,
    wake: Arc<Wake>,
    service: Option<Arc<dyn ClipboardService>>,
    cancel: Cancellation,
    outbox: Outbox,
    worker: Option<RetirementLease>,
    rejected: RetirementWaiter,
    scope: TaskLifetime,
}
impl Controller {
    pub(crate) async fn copy_captured(
        &mut self,
        id: DesktopRequestId,
        source: Arc<dyn midnight_core::CapturedClipboardFiles>,
        cancel: Cancellation,
        tasks: &mut ResidentTasks,
    ) {
        self.submit(
            Request {
                id,
                action: Action::Captured(source, cancel),
            },
            tasks,
        )
        .await;
    }
    pub(crate) async fn read_captured_files(
        &mut self,
        id: DesktopRequestId,
        source: Arc<dyn midnight_core::CapturedClipboardFiles>,
        cancel: Cancellation,
        tasks: &mut ResidentTasks,
    ) {
        self.submit(
            Request {
                id,
                action: Action::ReadCaptured(source, cancel),
            },
            tasks,
        )
        .await;
    }
    pub(crate) async fn copy_generated(
        &mut self,
        id: DesktopRequestId,
        content: Arc<dyn midnight_core::GeneratedTextSource>,
        cancel: Cancellation,
        tasks: &mut ResidentTasks,
    ) {
        self.submit(
            Request {
                id,
                action: Action::Generated(content, cancel),
            },
            tasks,
        )
        .await;
    }
    pub(crate) fn new(
        resident: midnight_work_budget::resident::Spawner,
        retirement: Retirement,
        scope: TaskLifetime,
        service: Option<Arc<dyn ClipboardService>>,
        outbox: Outbox,
    ) -> Self {
        Self {
            resident,
            sender: None,
            wake: Arc::default(),
            service,
            cancel: Cancellation::default(),
            outbox,
            worker: Some(retirement.worker),
            rejected: retirement.rejected,
            scope,
        }
    }
    #[cfg(test)]
    fn testing(
        service: Option<Arc<dyn ClipboardService>>,
        outbox: Outbox,
    ) -> (midnight_work_budget::resident::Owner, Self) {
        let (owner, resident) =
            midnight_work_budget::resident::Owner::start("clipboard-test", 1).unwrap();
        let domain =
            crate::retirement::RetirementDomain::try_start(RETIREMENT_CAPACITY, 1).unwrap();
        let retirement = Retirement {
            worker: domain.try_reserve().unwrap(),
            rejected: domain.new_waiter().unwrap(),
        };
        let scope = TaskLifetime::testing(service.clone());
        (
            owner,
            Self::new(resident, retirement, scope, service, outbox),
        )
    }
    /// The resident ticket tracks the thread-affine session through shutdown.
    /// Closing the inbox and waking the native pump lets it finish any handoff.
    fn start_worker(&mut self, tasks: &mut ResidentTasks) -> Option<mpsc::Sender<Request>> {
        let lease = self.worker.take()?;
        let (sender, receiver) = mpsc::channel::<Request>(16);
        let mut worker = lease.own(NativeWorker {
            receiver,
            service: self.service.take(),
            _scope: self.scope.clone(),
        });
        let cancel = self.cancel.clone();
        let outbox = self.outbox.clone();
        let wake = self.wake.clone();
        // The worker lives for the rest of the session: keep it off the bounded
        // blocking pool that listings and scans need. Controller drop ends it through
        // cancellation, the closed inbox and the session waker.
        let work = self.scope.blocking(move || {
            let mut native = Native::new(wake);
            while let Some(mut request) =
                next_request(&mut worker.receiver, &mut native, &cancel, &outbox)
            {
                // Any other content this app puts on the clipboard ends a cut's marks.
                let mut replaces_cut = false;
                let event = match prepare(&mut request.action, &cancel) {
                    Err(error) => request.failure(error),
                    Ok(action) => {
                        replaces_cut = match &action {
                            Prepared::Text(_) | Prepared::Image { .. } | Prepared::Captured(..) => {
                                true
                            }
                            Prepared::Files(files) => files.intent != FileClipboardIntent::Move,
                            _ => false,
                        };
                        let opened = if native.session.is_none() {
                            worker
                                .service
                                .as_ref()
                                .ok_or_else(|| {
                                    error(
                                        io::ErrorKind::Unsupported,
                                        "Clipboard integration is unavailable.",
                                    )
                                })
                                .and_then(|service| service.open())
                                .map(|opened| native.open(opened))
                        } else {
                            Ok(())
                        };
                        match opened {
                            Err(error) => request.failure(error),
                            // Opening the native session may block. A modeless
                            // window can close during that call, after preparation.
                            Ok(()) => match check_cancellation(&request.action, &cancel) {
                                Err(error) => request.failure(error),
                                Ok(()) => execute(
                                    request.id,
                                    action,
                                    native.session.as_mut().unwrap().as_mut(),
                                ),
                            },
                        }
                    }
                };
                drop(request);
                let replaced = replaces_cut
                    && matches!(&event, Event::DesktopActionFinished { result: Ok(_), .. });
                if !send_event(&outbox, event, &cancel, &mut native) {
                    break;
                }
                if replaced
                    && !send_event(&outbox, Event::FileClipboardReleased, &cancel, &mut native)
                {
                    break;
                }
            }
            // Session never enters the transferable guard: create, pump and Drop stay here.
            // The guarded inbox also covers cancellation before this work starts.
        });
        let ticket = crate::spawn_resident(&self.resident, "clipboard", Box::new(work))?;
        tasks.insert(ticket);
        Some(sender)
    }
    async fn submit(&mut self, request: Request, tasks: &mut ResidentTasks) {
        if self.sender.is_none() {
            self.sender = self.start_worker(tasks);
        }
        let queued = match &self.sender {
            Some(sender) => sender.try_send(request),
            None => Err(mpsc::error::TrySendError::Closed(request)),
        };
        if queued.is_ok() {
            // Ends an idle native wait; next_request explains why no wake is lost.
            self.wake.wake();
        }
        if let Err(failed) = queued {
            let busy = match &failed {
                mpsc::error::TrySendError::Full(_) => error(
                    io::ErrorKind::WouldBlock,
                    "Clipboard queue is busy; try again.",
                ),
                mpsc::error::TrySendError::Closed(_) => error(
                    io::ErrorKind::BrokenPipe,
                    "The clipboard service has stopped; restart the application to use the clipboard.",
                ),
            };
            let request = failed.into_inner();
            let id = request.id;
            // EngineRun retains raw dispatch ownership while this private, serial intake waits.
            // Once adopted, cleanup survives cancellation of this acknowledgement or its runtime.
            let lease = self.rejected.reserve().await;
            let rejected = lease.own(Rejected {
                request,
                _scope: self.scope.clone(),
            });
            let mut event = rejected.request.failure(busy);
            if let Err(failure) = rejected.retire().await {
                event = Event::DesktopActionFinished {
                    request: id,
                    result: Err(error(
                        io::ErrorKind::Other,
                        &format!("Clipboard retirement failed: {failure}"),
                    )),
                };
            }
            // Backpressure applies to rejected requests too; never spawn unbounded reply tasks.
            self.outbox.send(event).await;
        }
    }
    pub(crate) async fn copy(
        &mut self,
        id: DesktopRequestId,
        text: String,
        tasks: &mut ResidentTasks,
    ) {
        self.submit(
            Request {
                id,
                action: Action::Text(text),
            },
            tasks,
        )
        .await;
    }
    pub(crate) async fn copy_image(
        &mut self,
        id: DesktopRequestId,
        image: midnight_core::ClipboardPixels,
        tasks: &mut ResidentTasks,
    ) {
        self.submit(
            Request {
                id,
                action: Action::Image(image),
            },
            tasks,
        )
        .await;
    }
    pub(crate) async fn read_text(&mut self, id: DesktopRequestId, tasks: &mut ResidentTasks) {
        self.submit(
            Request {
                id,
                action: Action::ReadText,
            },
            tasks,
        )
        .await;
    }
    pub(crate) async fn read_image(&mut self, id: DesktopRequestId, tasks: &mut ResidentTasks) {
        self.submit(
            Request {
                id,
                action: Action::ReadImage,
            },
            tasks,
        )
        .await;
    }
    pub(crate) async fn copy_files(
        &mut self,
        id: DesktopRequestId,
        files: SelectedFiles,
        tasks: &mut ResidentTasks,
    ) {
        self.submit(
            Request {
                id,
                action: Action::Files(files, FileClipboardIntent::Copy),
            },
            tasks,
        )
        .await;
    }
    pub(crate) async fn read_files(
        &mut self,
        id: DesktopRequestId,
        destination: PathBuf,
        tasks: &mut ResidentTasks,
    ) {
        self.submit(
            Request {
                id,
                action: Action::Read(destination),
            },
            tasks,
        )
        .await;
    }
    pub(crate) async fn cut_files(
        &mut self,
        id: DesktopRequestId,
        files: SelectedFiles,
        tasks: &mut ResidentTasks,
    ) {
        self.submit(
            Request {
                id,
                action: Action::Files(files, FileClipboardIntent::Move),
            },
            tasks,
        )
        .await;
    }
    /// Stops the worker without waiting: it closes its native session on its own
    /// thread, and the engine's resident-task drain waits for that thread (`start_worker`).
    pub(crate) fn shutdown(self) {
        drop(self);
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        // A started worker thread cannot be aborted through its waiter: cancel it,
        // close its inbox, then end an idle native wait so that it observes both.
        self.cancel.cancel();
        self.sender = None;
        self.wake.wake();
    }
}
/// The next queued request, or None when the controller closed the queue or was
/// cancelled. Without a native session nothing needs servicing, so the worker blocks
/// on the queue (Controller drop cancels, then closes it). An open session is serviced
/// between application commands while it owns clipboard content that other applications
/// may request; once idle and no longer owning, it is closed and the worker blocks on the
/// queue again. A session with a waker then waits for its own owner events, the
/// controller's wake (a queued request or Controller drop) or `IDLE_WAIT`; one without a
/// waker is pumped every `PUMP_INTERVAL`.
///
/// No wake is lost: `Native::open` installs the waker before this function next checks
/// the queue, and the controller wakes after each queued request. A request queued
/// before the installation is found by that check; one queued after the check reported
/// an empty queue is followed by a wake that ends the next `wait_pending` even if it
/// fired before the wait started (a `ClipboardSession::wait_pending` contract).
fn next_request(
    receiver: &mut mpsc::Receiver<Request>,
    native: &mut Native,
    cancel: &Cancellation,
    outbox: &Outbox,
) -> Option<Request> {
    loop {
        if cancel.is_cancelled() {
            return None;
        }
        let Some(open) = native.session.as_mut() else {
            return receiver.blocking_recv();
        };
        if open.service_pending().is_err() {
            native.close();
            continue;
        }
        match receiver.try_recv() {
            Ok(request) => return Some(request),
            Err(mpsc::error::TryRecvError::Disconnected) => return None,
            Err(mpsc::error::TryRecvError::Empty) => {}
        }
        if !open.owns_clipboard() {
            native.close();
            // Another owner took the clipboard, and with it any files this app cut.
            if !send_event(outbox, Event::FileClipboardReleased, cancel, native) {
                return None;
            }
            continue;
        }
        let timeout = if native.wakes {
            IDLE_WAIT
        } else {
            PUMP_INTERVAL
        };
        if open.wait_pending(timeout).is_err() {
            native.close();
        }
    }
}

/// An outbox whose events nobody reads, for tests of the worker's own loop.
#[cfg(test)]
fn idle_outbox() -> Outbox {
    let (sender, events) = mpsc::channel(64);
    std::mem::forget(events);
    Outbox {
        sender,
        wakeup: Arc::new(|| {}),
    }
}

fn send_event(
    outbox: &Outbox,
    mut event: Event,
    cancel: &Cancellation,
    native: &mut Native,
) -> bool {
    while !cancel.is_cancelled() {
        match outbox.sender.try_send(event) {
            Ok(()) => {
                (outbox.wakeup)();
                return true;
            }
            Err(mpsc::error::TrySendError::Closed(_)) => return false,
            Err(mpsc::error::TrySendError::Full(pending)) => event = pending,
        }
        // A busy UI result queue must not prevent other applications reading our clipboard.
        if native
            .session
            .as_mut()
            .is_some_and(|s| s.service_pending().is_err())
        {
            native.close();
        }
        // The UI result queue has no wakeup for its free space: poll it.
        std::thread::park_timeout(PUMP_INTERVAL);
    }
    false
}
enum Prepared {
    Text(String),
    Image {
        pixels: midnight_core::ClipboardPixels,
        png: Vec<u8>,
    },
    ReadText,
    ReadImage,
    Files(FileClipboard),
    Captured(
        Arc<dyn midnight_core::CapturedClipboardFiles>,
        Cancellation,
        Cancellation,
    ),
    Read(PathBuf),
    ReadCaptured(
        Arc<dyn midnight_core::CapturedClipboardFiles>,
        Cancellation,
        Cancellation,
    ),
}
/// Room for `additional` more items, or `Err` when memory is short: a copy of any size is
/// tried, and one that does not fit fails with an error instead of ending the process.
fn reserve<T>(buffer: &mut Vec<T>, additional: usize) -> Result<(), FsError> {
    #[cfg(test)]
    if tests_allocation::REFUSED.with(std::cell::Cell::get) {
        return Err(short_of_memory());
    }
    buffer
        .try_reserve_exact(additional)
        .map_err(|_| short_of_memory())
}
fn short_of_memory() -> FsError {
    error(
        io::ErrorKind::OutOfMemory,
        "There is not enough memory to copy this text.",
    )
}
/// Text for the clipboard: any length, but no NUL.
fn clipboard_text(text: String) -> Result<Prepared, FsError> {
    if text.contains('\0') {
        return Err(error(
            io::ErrorKind::InvalidInput,
            "Clipboard text cannot contain NUL.",
        ));
    }
    Ok(Prepared::Text(text))
}
/// Tests refuse this worker thread's allocations of clipboard text.
#[cfg(test)]
pub(crate) mod tests_allocation {
    thread_local! {
        pub(crate) static REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
}
fn prepare(action: &mut Action, cancel: &Cancellation) -> Result<Prepared, FsError> {
    check_cancellation(action, cancel)?;
    // Moved, not copied: a failure reports only which action failed.
    if let Action::Text(text) = action {
        return clipboard_text(std::mem::take(text));
    }
    let action = &*action;
    match action {
        Action::Generated(source, request) => {
            // A source that makes its text (a checksum copy) makes it here, on this worker.
            source
                .prepare(request)
                .map_err(|e| error(e.kind(), &e.to_string()))?;
            check_cancellation(action, cancel)?;
            if let Some(text) = source.take_text() {
                return clipboard_text(text);
            }
            let length = source.length();
            let size = usize::try_from(length).map_err(|_| short_of_memory())?;
            let mut bytes = Vec::new();
            reserve(&mut bytes, size)?;
            bytes.resize(size, 0);
            let mut offset = 0;
            while offset < bytes.len() {
                check_cancellation(action, cancel)?;
                let end = (offset + 256 * 1024).min(bytes.len());
                let count = source
                    .read_at(offset as u64, &mut bytes[offset..end])
                    .map_err(|e| error(e.kind(), &e.to_string()))?;
                if count == 0 || count > end - offset {
                    return Err(error(
                        io::ErrorKind::UnexpectedEof,
                        "Generated text ended before its recorded length.",
                    ));
                }
                offset += count;
            }
            check_cancellation(action, cancel)?;
            if source.length() != length {
                return Err(error(
                    io::ErrorKind::InvalidData,
                    "Generated text changed its recorded length.",
                ));
            }
            let text = String::from_utf8(bytes)
                .map_err(|_| error(io::ErrorKind::InvalidData, "Generated text is not UTF-8."))?;
            clipboard_text(text)
        }
        Action::Image(pixels) => {
            let png = crate::clipboard_image::encode_png(pixels)?;
            check_cancellation(action, cancel)?;
            Ok(Prepared::Image {
                pixels: pixels.clone(),
                png,
            })
        }
        Action::ReadText => Ok(Prepared::ReadText),
        Action::ReadImage => Ok(Prepared::ReadImage),
        Action::Text(_) => unreachable!("literal text is moved out above"),
        Action::Captured(source, request) => Ok(Prepared::Captured(
            source.clone(),
            request.clone(),
            cancel.clone(),
        )),
        Action::Files(files, intent) => {
            // The native file list holds any number of paths within its bytes.
            let paths = file_targets::resolve_payload(
                &files.selection,
                &files.view,
                files.fallback.as_deref(),
                cancel,
            )?;
            let files = FileClipboard {
                paths,
                intent: *intent,
            };
            files.validate()?;
            Ok(Prepared::Files(files))
        }
        Action::ReadCaptured(source, request) => Ok(Prepared::ReadCaptured(
            source.clone(),
            request.clone(),
            cancel.clone(),
        )),
        Action::Read(destination) => {
            if !destination.is_absolute() || destination.as_os_str().as_encoded_bytes().contains(&0)
            {
                return Err(error(
                    io::ErrorKind::InvalidInput,
                    "Paste requires an absolute destination.",
                ));
            }
            Ok(Prepared::Read(destination.clone()))
        }
    }
}
fn check_cancellation(action: &Action, global: &Cancellation) -> Result<(), FsError> {
    if global.is_cancelled()
        || matches!(action, Action::Generated(_, request) | Action::Captured(_, request) | Action::ReadCaptured(_, request) if request.is_cancelled())
    {
        Err(error(
            io::ErrorKind::Interrupted,
            "Clipboard copy was cancelled.",
        ))
    } else {
        Ok(())
    }
}
fn execute(id: DesktopRequestId, action: Prepared, session: &mut dyn ClipboardSession) -> Event {
    let result = match action {
        Prepared::ReadText => {
            return Event::PathClipboardTextRead {
                request: id,
                result: session.read_text().and_then(|text| {
                    crate::clipboard_text::prepare_pasted_path(text)
                        .map_err(|message| error(io::ErrorKind::InvalidData, message))
                }),
            };
        }
        Prepared::ReadImage => {
            return Event::ClipboardImageRead {
                request: id,
                result: session
                    .read_image()
                    .and_then(crate::clipboard_image::prepare),
            };
        }
        Prepared::Text(text) => session.copy_text(&text),
        Prepared::Image { pixels, png } => session.copy_image(&midnight_core::ClipboardImageCopy {
            width: pixels.width,
            height: pixels.height,
            rgba: &pixels.rgba,
            png: &png,
        }),
        Prepared::Files(files) => session.copy_files(&files),
        Prepared::Captured(source, request, global) => {
            publish_captured(source.as_ref(), &request, &global, session)
        }
        Prepared::ReadCaptured(source, request, global) => {
            let result = read_captured(source.as_ref(), &request, &global, session);
            let (destination, result) = match result {
                Ok((destination, clipboard)) => (destination, Ok(clipboard)),
                Err(error) => (PathBuf::new(), Err(error)),
            };
            return Event::ClipboardFilesRead {
                request: id,
                destination,
                result,
            };
        }
        Prepared::Read(destination) => {
            let result = session
                .read_files()
                .and_then(|files| pasteable(files, &destination));
            return Event::ClipboardFilesRead {
                request: id,
                destination,
                result,
            };
        }
    };
    Event::DesktopActionFinished {
        request: id,
        result: result.map(|()| DesktopActionResult::ClipboardCopied),
    }
}

fn read_captured(
    source: &dyn midnight_core::CapturedClipboardFiles,
    request: &Cancellation,
    global: &Cancellation,
    session: &mut dyn ClipboardSession,
) -> Result<(PathBuf, FileClipboard), FsError> {
    let check = || {
        if request.is_cancelled() || global.is_cancelled() {
            Err(error(
                io::ErrorKind::Interrupted,
                "Clipboard paste was cancelled.",
            ))
        } else {
            Ok(())
        }
    };
    check()?;
    // Resolve after native clipboard opening, which can block long enough for
    // navigation or provider revocation to invalidate the destination.
    let target = source.resolve(global)?;
    target.validate()?;
    let destination = match <[PathBuf; 1]>::try_from(target.paths) {
        Ok([destination]) if target.intent == source.intent() => destination,
        _ => {
            return Err(error(
                io::ErrorKind::InvalidData,
                "Paste requires one captured native folder.",
            ));
        }
    };
    check()?;
    let files = pasteable(session.read_files()?, &destination)?;
    check()?;
    let current = source.resolve(global)?;
    current.validate()?;
    if current.intent != target.intent
        || current.paths.as_slice() != std::slice::from_ref(&destination)
    {
        return Err(error(
            io::ErrorKind::InvalidData,
            "The captured paste destination changed.",
        ));
    }
    check()?;
    Ok((destination, files))
}

fn publish_captured(
    source: &dyn midnight_core::CapturedClipboardFiles,
    request: &Cancellation,
    global: &Cancellation,
    session: &mut dyn ClipboardSession,
) -> Result<(), FsError> {
    let check = || {
        if request.is_cancelled() || global.is_cancelled() {
            Err(error(
                io::ErrorKind::Interrupted,
                "Clipboard copy was cancelled.",
            ))
        } else {
            Ok(())
        }
    };
    check()?;
    let intent = source.intent();
    let files = source.resolve(global)?;
    files.validate()?;
    if files.intent != intent {
        return Err(error(
            io::ErrorKind::InvalidData,
            "Captured clipboard intent changed.",
        ));
    }
    check()?;
    session.copy_files(&files)
}
fn error(kind: io::ErrorKind, message: &str) -> FsError {
    FsError::from_io("clipboard", Path::new(""), io::Error::new(kind, message))
}

/// A file list read for Paste. The clipboard holds any number of paths within its bytes,
/// and Paste copies or moves at most `MAX_NATIVE_TRANSFER_ROOTS` of them, refused here
/// before any confirmation. Pasting an item back into its own folder is also refused.
fn pasteable(files: FileClipboard, destination: &Path) -> Result<FileClipboard, FsError> {
    // The count first: a longer list is refused without checking each of its paths.
    if files.paths.len() > MAX_NATIVE_TRANSFER_ROOTS {
        return Err(error(
            io::ErrorKind::InvalidInput,
            &format!(
                "Paste copies or moves at most {} items at once; the clipboard holds {}.",
                midnight_core::MAX_NATIVE_TRANSFER_ROOTS_TEXT,
                files.paths.len()
            ),
        ));
    }
    files.validate()?;
    if files
        .paths
        .iter()
        .any(|path| path.parent() == Some(destination))
    {
        return Err(error(
            io::ErrorKind::InvalidInput,
            "A clipboard item is already in this folder. Choose a different destination.",
        ));
    }
    Ok(files)
}

#[cfg(test)]
#[path = "clipboard_retirement_tests.rs"]
mod retirement_tests;

#[cfg(test)]
#[path = "clipboard_capture_tests.rs"]
mod capture_tests;
#[cfg(test)]
#[path = "clipboard_generated_tests.rs"]
mod generated_tests;
#[cfg(test)]
#[path = "clipboard_paste_capture_tests.rs"]
mod paste_capture_tests;
#[cfg(test)]
#[path = "clipboard_wake_tests.rs"]
mod wake_tests;
#[cfg(all(test, windows))]
#[path = "clipboard_wake_windows_tests.rs"]
mod wake_windows_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Pump(Arc<AtomicUsize>);
    struct TextReader(&'static str);
    struct FileReader(FileClipboard);

    impl ClipboardSession for FileReader {
        fn copy_text(&mut self, _: &str) -> Result<(), FsError> {
            panic!("Paste must only read");
        }

        fn read_files(&mut self) -> Result<FileClipboard, FsError> {
            Ok(self.0.clone())
        }
    }

    #[test]
    fn file_paste_refuses_items_already_in_the_destination_folder() {
        let source = std::env::temp_dir().join("source");
        let other = source.with_file_name("other");
        let clipboard = FileClipboard {
            paths: vec![other.join("other.txt"), source.join("copied 文档.txt")],
            intent: FileClipboardIntent::Copy,
        };
        let mut reader = FileReader(clipboard);
        for folder in [&source, &source.join(".")] {
            let event = execute(
                DesktopRequestId(1),
                Prepared::Read(folder.clone()),
                &mut reader,
            );
            assert!(matches!(
                event,
                Event::ClipboardFilesRead { result: Err(error), .. }
                    if error.message.contains("already in this folder")
            ));
        }
        let event = execute(
            DesktopRequestId(2),
            Prepared::Read(source.join("subfolder")),
            &mut reader,
        );
        assert!(matches!(
            event,
            Event::ClipboardFilesRead { result: Ok(files), .. } if files.paths.len() == 2
        ));
    }

    impl ClipboardSession for TextReader {
        fn copy_text(&mut self, _: &str) -> Result<(), FsError> {
            panic!("reading must not write the clipboard");
        }
        fn read_text(&mut self) -> Result<String, FsError> {
            Ok(self.0.into())
        }
    }
    #[test]
    fn explicit_text_read_keeps_the_literal_text_and_reports_invalid_input() {
        let id = DesktopRequestId(17);
        match execute(id, Prepared::ReadText, &mut TextReader("资料 ")) {
            Event::PathClipboardTextRead {
                request,
                result: Ok(text),
            } => {
                assert_eq!(request, id);
                assert_eq!(&*text, "资料 ");
            }
            other => panic!("unexpected {other:?}"),
        }
        // A full path is pasted as copied, with or without a final separator.
        for path in [
            r"C:\Users\me\Documents",
            r"C:\Users\me\Documents\",
            "C:/Users/me/Documents/",
            r"\\server\share\folder",
            r"\\server\share\folder\",
            "/home/me/docs",
            "/home/me/docs/",
        ] {
            match execute(id, Prepared::ReadText, &mut TextReader(path)) {
                Event::PathClipboardTextRead {
                    result: Ok(text), ..
                } => assert_eq!(&*text, path),
                other => panic!("unexpected {other:?}"),
            }
        }
        assert!(matches!(
            execute(id, Prepared::ReadText, &mut TextReader("bad\npath")),
            Event::PathClipboardTextRead { result: Err(_), .. }
        ));
    }

    #[test]
    fn native_cut_and_copy_keep_captured_raw_paths_and_distinct_intents() {
        let path = std::env::temp_dir().join("clipboard 文档 $(literal) ' 🦀.txt");
        let view = Arc::new(midnight_core::DirectoryIndex::from_entries(&[
            midnight_core::Entry::new(
                midnight_core::EntryId(1),
                path.clone(),
                midnight_core::EntryKind::File,
            ),
        ]));
        let files = SelectedFiles {
            selection: Arc::default(),
            view,
            fallback: Some(path.clone()),
        };
        for intent in [FileClipboardIntent::Copy, FileClipboardIntent::Move] {
            let Prepared::Files(actual) = prepare(
                &mut Action::Files(files.clone(), intent),
                &Cancellation::default(),
            )
            .unwrap() else {
                panic!("native file clipboard");
            };
            assert_eq!(actual.paths, vec![path.clone()]);
            assert_eq!(actual.intent, intent);
        }
    }

    #[tokio::test]
    async fn saturated_command_and_result_queues_do_not_spawn_rejection_tasks() {
        let (native, _native_receiver) = mpsc::channel(1);
        let (sender, mut events) = mpsc::channel(1);
        sender
            .try_send(Event::LocaleLoaded(Ok(Default::default())))
            .unwrap();
        let (_owner, mut controller) = Controller::testing(
            None,
            Outbox {
                sender,
                wakeup: Arc::new(|| {}),
            },
        );
        controller.sender = Some(native);
        let mut tasks = ResidentTasks::default();
        controller
            .copy(DesktopRequestId(1), "first".into(), &mut tasks)
            .await;
        for id in 2..6 {
            assert!(
                tokio::time::timeout(
                    Duration::from_millis(20),
                    controller.copy(DesktopRequestId(id), "rejected".into(), &mut tasks)
                )
                .await
                .is_err()
            );
            assert!(
                tasks.is_empty(),
                "a rejected request cannot create a pending output task"
            );
        }
        events.recv().await.unwrap();
        controller
            .copy(DesktopRequestId(6), "rejected".into(), &mut tasks)
            .await;
        assert!(
            matches!(events.recv().await, Some(Event::DesktopActionFinished {
            request: DesktopRequestId(6), result: Err(error),
        }) if error.kind == io::ErrorKind::WouldBlock)
        );
        controller.shutdown();
    }
    impl ClipboardSession for Pump {
        fn copy_text(&mut self, _: &str) -> Result<(), FsError> {
            Ok(())
        }
        fn service_pending(&mut self) -> Result<(), FsError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
    }

    #[tokio::test]
    async fn stopped_native_worker_is_reported_as_stopped_not_busy() {
        let (native, native_receiver) = mpsc::channel(1);
        drop(native_receiver); // The single native worker has exited.
        let (sender, mut events) = mpsc::channel(1);
        let (_owner, mut controller) = Controller::testing(
            None,
            Outbox {
                sender,
                wakeup: Arc::new(|| {}),
            },
        );
        controller.sender = Some(native);
        let mut tasks = ResidentTasks::default();
        controller
            .copy(DesktopRequestId(1), "text".into(), &mut tasks)
            .await;
        assert!(matches!(
            events.recv().await,
            Some(Event::DesktopActionFinished {
                request: DesktopRequestId(1),
                result: Err(error),
            }) if error.kind == io::ErrorKind::BrokenPipe
        ));
        controller.shutdown();
    }

    #[test]
    fn worker_without_a_native_session_blocks_until_a_request_or_close() {
        let (sender, mut receiver) = mpsc::channel(1);
        let mut native = Native::new(Arc::default());
        let cancel = Cancellation::default();
        let requester = std::thread::spawn(move || {
            sender
                .blocking_send(Request {
                    id: DesktopRequestId(1),
                    action: Action::ReadText,
                })
                .unwrap_or_else(|_| panic!("worker queue closed"));
        });
        // No session needs pumping: the worker waits on the queue itself.
        let request =
            next_request(&mut receiver, &mut native, &cancel, &idle_outbox()).expect("request");
        assert_eq!(request.id, DesktopRequestId(1));
        requester.join().unwrap();
        assert!(
            next_request(&mut receiver, &mut native, &cancel, &idle_outbox()).is_none(),
            "a closed queue (Controller drop) ends the worker"
        );
    }

    #[test]
    fn open_native_session_is_pumped_until_cancelled() {
        let calls = Arc::new(AtomicUsize::new(0));
        let (_sender, mut receiver) = mpsc::channel::<Request>(1);
        let mut native = Native::new(Arc::default());
        native.open(Box::new(Pump(calls.clone())));
        let cancel = Cancellation::default();
        let observed = calls.clone();
        let canceller = cancel.clone();
        let watcher = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while observed.load(Ordering::Relaxed) < 2 && std::time::Instant::now() < deadline {
                std::thread::yield_now();
            }
            canceller.cancel();
        });
        assert!(next_request(&mut receiver, &mut native, &cancel, &idle_outbox()).is_none());
        watcher.join().unwrap();
        assert!(
            calls.load(Ordering::Relaxed) >= 2,
            "owner messages kept flowing"
        );
        assert!(native.session.is_some());
    }
    #[test]
    fn result_backpressure_keeps_serving_native_clipboard_requests() {
        let (sender, mut receiver) = mpsc::channel(1);
        sender
            .try_send(Event::LocaleLoaded(Ok(Default::default())))
            .unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let consumer = std::thread::spawn(move || {
            let start = std::time::Instant::now();
            while observed.load(Ordering::Relaxed) < 2 && start.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(5));
            }
            let pumped = observed.load(Ordering::Relaxed);
            receiver.blocking_recv().unwrap();
            assert!(matches!(
                receiver.blocking_recv(),
                Some(Event::DesktopActionFinished { .. })
            ));
            assert!(
                pumped >= 2,
                "output backpressure must not starve the native owner"
            );
        });
        let mut native = Native::new(Arc::default());
        native.open(Box::new(Pump(calls)));
        assert!(send_event(
            &Outbox {
                sender,
                wakeup: Arc::new(|| {})
            },
            Event::DesktopActionFinished {
                request: DesktopRequestId(1),
                result: Ok(DesktopActionResult::ClipboardCopied),
            },
            &Cancellation::default(),
            &mut native
        ));
        consumer.join().unwrap();
    }

    struct ImageReader(midnight_core::ClipboardImage);
    impl ClipboardSession for ImageReader {
        fn copy_text(&mut self, _: &str) -> Result<(), FsError> {
            panic!("reading must not write the clipboard");
        }
        fn read_image(&mut self) -> Result<midnight_core::ClipboardImage, FsError> {
            Ok(self.0.clone())
        }
    }
    #[test]
    fn image_read_hands_the_checked_image_to_the_viewer_and_reports_failures() {
        let id = DesktopRequestId(23);
        let mut dib = vec![0; 40];
        dib[0] = 40;
        dib[4] = 1;
        dib[8] = 1;
        dib[12] = 1;
        dib[14] = 24;
        dib.extend_from_slice(&[1, 2, 3, 0]);
        let mut reader = ImageReader(midnight_core::ClipboardImage::Dib(dib));
        match execute(id, Prepared::ReadImage, &mut reader) {
            Event::ClipboardImageRead {
                request,
                result: Ok(view),
            } => {
                assert_eq!(request, id);
                assert_eq!(
                    (view.name, view.width, view.height),
                    ("Clipboard image.bmp", 1, 1)
                );
                assert_eq!(view.content.length(), 14 + 44);
            }
            other => panic!("unexpected {other:?}"),
        }
        // A session without images, and a refused image, end the request with an error.
        let mut reader = ImageReader(midnight_core::ClipboardImage::Png(b"not a PNG".to_vec()));
        assert!(matches!(
            execute(id, Prepared::ReadImage, &mut reader),
            Event::ClipboardImageRead { request, result: Err(_) } if request == id
        ));
        assert!(matches!(
            execute(id, Prepared::ReadImage, &mut TextReader("")),
            Event::ClipboardImageRead { result: Err(error), .. }
                if error.kind == io::ErrorKind::Unsupported
        ));
        let request = Request {
            id,
            action: Action::ReadImage,
        };
        assert!(matches!(
            request.failure(error(io::ErrorKind::WouldBlock, "busy")),
            Event::ClipboardImageRead { result: Err(_), .. }
        ));
    }
}
