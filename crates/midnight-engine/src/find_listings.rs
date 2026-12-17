//! Folder read-ahead: the folders a native search is about to walk are listed on a few
//! threads ahead of it. Opening and listing a folder (and, on Windows, checking its
//! path binding) costs far more than matching its names, and a search over many small
//! folders spent most of its time there, one folder after another. The walk itself
//! stays one thread in its own order: each folder hands it the same children, failures
//! and end in the same order as the folder's own listing, so results, their ids,
//! counts, failures and budgets are those of a walk that lists every folder itself.
//!
//! Every folder the walk will enter is a `Listing`. A lister reads a folder's children
//! in batches of at most `BATCH` and hands each one over as soon as it is read, so a
//! listing that stalls (a slow network folder) never holds back the children read
//! before it. The walk has the folder it is in listed by a lister when one is idle, and
//! otherwise reads it itself, one child at a time as before. The subfolders read from a
//! folder are offered to the listers in the order the walk will reach them (the deepest
//! folder's first), at most `MAX_AHEAD` at once. The children read and not yet walked
//! are bounded across the search (`MAX_HELD` children and `MAX_HELD_BYTES` of their
//! paths), which bounds the open handles and memory the read-ahead holds: at that bound
//! a lister ends its batch early.
//!
//! A search without a content query also gives the listers its `Check`: for each file a
//! lister reads, the opening (when the search tests more than names) and the
//! revalidation that the walk would make when it reaches the file. The walk then uses
//! those outcomes instead of making them itself, in its own order, so a name search
//! with many results opens them on the listers too.
//!
//! Every read of a folder takes a slot of the disk gate (`disk_io`): a lister holds one
//! for a batch, the walk for one child it reads itself.
use super::disk_io::{self, DiskIo};
use midnight_core::*;
use std::{
    collections::VecDeque,
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    thread::Scope,
    time::Duration,
};

/// Children a lister reads from one folder before it turns to the next.
const BATCH: usize = 64;
/// Folders offered to the listers and not yet reached by the walk.
const MAX_AHEAD: usize = 32;
/// Children read ahead and not yet walked, across the search.
const MAX_HELD: usize = 512;
/// The path bytes of those children.
const MAX_HELD_BYTES: usize = 8 * 1024 * 1024;
/// How long the walk waits for an idle lister to start the folder it is in before it
/// reads the folder itself.
const START_WAIT: Duration = Duration::from_millis(2);

/// What a lister finds out about a file for the walk, as the walk would: `pinned` when
/// the file must be opened before it is matched, `revalidated` when it then matches.
pub(super) struct Checked {
    pub(super) pinned: Option<Result<(), FsError>>,
    pub(super) revalidated: Option<Result<(), FsError>>,
}

/// The walk's checks of a file, made by a lister.
pub(super) type Check = Arc<dyn Fn(&mut dyn FindSource, &Cancellation) -> Checked + Send + Sync>;

/// One child the walk reaches.
#[allow(
    clippy::large_enum_variant,
    reason = "one value per child, moved once to the walk; boxing would allocate for every child"
)]
pub(super) enum Walked {
    /// A subfolder it enters.
    Folder(Box<Listing>),
    /// Any other child, with a file's checks when a lister made them.
    Child(FindChild, Option<Checked>),
}

/// The listers of one search; they end when this drops.
pub(super) struct Listers {
    shared: Arc<Shared>,
}

impl Listers {
    /// Starts the listers in `scope`: none for a search without subfolders, which
    /// enters no folder but its starting ones, or on a machine with one processor,
    /// where the walk lists every folder itself; else as many as folders can be read
    /// at once under the disk I/O concurrency.
    pub(super) fn start<'scope>(
        scope: &'scope Scope<'scope, '_>,
        recursive: bool,
        max_depth: usize,
        io: Option<DiskIo>,
        cancel: &Cancellation,
        check: Option<Check>,
    ) -> Self {
        let listers = if recursive {
            disk_io::threads(io.as_ref())
        } else {
            0
        };
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue {
                jobs: Vec::new(),
                closed: false,
            }),
            work: Condvar::new(),
            recursive,
            max_depth,
            listers,
            idle: AtomicUsize::new(0),
            ahead: AtomicUsize::new(0),
            held: AtomicUsize::new(0),
            held_bytes: AtomicUsize::new(0),
            sequence: AtomicU64::new(0),
            stop: cancel.child(),
            check,
            io,
        });
        for _ in 0..listers {
            let shared = Arc::clone(&shared);
            scope.spawn(move || shared.serve());
        }
        Self { shared }
    }

    /// A folder of the walk at `depth` (a starting folder is depth 0), as a `Listing`.
    pub(super) fn folder(&self, source: Box<dyn FindSource>, depth: usize) -> Box<Listing> {
        Box::new(Listing::new(source, Arc::clone(&self.shared), depth))
    }
}

impl Drop for Listers {
    /// Ends the listers: queued folders are left unlisted and a listing in progress is
    /// cancelled, so the scope that started them joins at once.
    fn drop(&mut self) {
        self.shared.stop.cancel();
        lock(&self.shared.queue).closed = true;
        self.shared.work.notify_all();
    }
}

struct Queue {
    /// Folders handed to the listers and not yet started, in no particular order.
    jobs: Vec<Arc<Job>>,
    closed: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    work: Condvar,
    recursive: bool,
    max_depth: usize,
    listers: usize,
    /// Listers waiting for a folder.
    idle: AtomicUsize,
    /// Folders handed to the listers and not yet taken back by the walk.
    ahead: AtomicUsize,
    /// Children read and not yet walked, and their path bytes.
    held: AtomicUsize,
    held_bytes: AtomicUsize,
    sequence: AtomicU64,
    /// The listers' cancellation: the search's, and the end of the walk.
    stop: Cancellation,
    check: Option<Check>,
    /// The search's share of the disk gate; None for a provider of no disk objects.
    io: Option<DiskIo>,
}

impl Shared {
    /// Whether the walk enters the subfolders of a folder at `depth`: it pushes a
    /// subfolder while it holds fewer than `max_depth` folders.
    fn walks_into(&self, depth: usize) -> bool {
        self.recursive && depth + 1 < self.max_depth
    }

    fn full(&self) -> bool {
        self.held.load(Ordering::Relaxed) >= MAX_HELD
            || self.held_bytes.load(Ordering::Relaxed) >= MAX_HELD_BYTES
    }

    fn hold(&self, next: &Next) {
        self.held.fetch_add(1, Ordering::Relaxed);
        self.held_bytes.fetch_add(next.bytes(), Ordering::Relaxed);
    }

    fn release(&self, next: &Next) {
        self.held.fetch_sub(1, Ordering::Relaxed);
        self.held_bytes.fetch_sub(next.bytes(), Ordering::Relaxed);
    }

    /// Reads `source`'s next child, wrapping a subfolder the walk will enter; a lister
    /// (`check`) also checks a file. A panic in the check leaves it to the walk.
    fn read_one(
        self: &Arc<Self>,
        source: &mut dyn FindSource,
        depth: usize,
        cancel: &Cancellation,
        check: bool,
    ) -> Next {
        match source.next_child(cancel) {
            Ok(Some(FindChild::Entry(child)))
                if self.walks_into(depth) && child.entry().kind == EntryKind::Directory =>
            {
                Next::Folder(Box::new(Listing::new(child, Arc::clone(self), depth + 1)))
            }
            Ok(Some(FindChild::Entry(mut child)))
                if check && child.entry().kind == EntryKind::File =>
            {
                let checked = self.check.as_ref().and_then(|check| {
                    catch_unwind(AssertUnwindSafe(|| check(child.as_mut(), cancel))).ok()
                });
                Next::Child(FindChild::Entry(child), checked)
            }
            Ok(Some(child)) => Next::Child(child, None),
            Ok(None) => Next::End,
            Err(error) => Next::Failed(error),
        }
    }

    /// The queued folder the walk needs first: the one it is in, then the deepest, in
    /// the order the walk reaches them. None when the search ended.
    fn next_job(&self) -> Option<Arc<Job>> {
        let mut queue = lock(&self.queue);
        self.idle.fetch_add(1, Ordering::SeqCst);
        let job = loop {
            if queue.closed {
                break None;
            }
            let first = queue
                .jobs
                .iter()
                .enumerate()
                .max_by_key(|(_, job)| (job.urgent, job.depth, std::cmp::Reverse(job.sequence)))
                .map(|(index, _)| index);
            if let Some(index) = first {
                break Some(queue.jobs.swap_remove(index));
            }
            queue = self
                .work
                .wait(queue)
                .unwrap_or_else(|error| error.into_inner());
        };
        self.idle.fetch_sub(1, Ordering::SeqCst);
        job
    }

    /// A lister: reads one batch of each folder it takes, handing over each child as
    /// soon as it is read.
    fn serve(self: Arc<Self>) {
        while let Some(job) = self.next_job() {
            // A disk slot for the batch, taken before the folder: while the lister waits
            // for it, the folder stays queued and the walk can take it back. None when
            // the search ended.
            let _permit = match &self.io {
                Some(io) => match io.admit(&self.stop) {
                    Some(permit) => Some(permit),
                    None => continue,
                },
                None => None,
            };
            let mut source = {
                let mut state = lock(&job.state);
                if state.phase != Phase::Queued {
                    continue;
                }
                let Some(source) = state.source.take() else {
                    continue;
                };
                state.phase = Phase::Listing;
                source
            };
            let mut abandoned = false;
            for read in 0..BATCH {
                if read > 0 && self.full() {
                    break;
                }
                let next = catch_unwind(AssertUnwindSafe(|| {
                    self.read_one(source.as_mut(), job.depth, &self.stop, true)
                }))
                .unwrap_or_else(|_| {
                    Next::Failed(find_error(
                        &job.path,
                        io::ErrorKind::Other,
                        "Find could not list this folder.",
                    ))
                });
                let ended = matches!(next, Next::End | Next::Failed(_));
                self.hold(&next);
                let mut state = lock(&job.state);
                if state.phase == Phase::Abandoned {
                    self.release(&next);
                    abandoned = true;
                    break;
                }
                state.children.push_back(next);
                state.ended = ended;
                job.changed.notify_all();
                if ended {
                    break;
                }
            }
            if !abandoned {
                let mut state = lock(&job.state);
                if state.phase != Phase::Abandoned {
                    state.source = Some(source);
                    state.phase = Phase::Paused;
                    job.changed.notify_all();
                }
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

/// One child of a folder, read and not yet walked.
enum Next {
    /// A subfolder the walk will enter.
    Folder(Box<Listing>),
    Child(FindChild, Option<Checked>),
    /// Reading the folder failed; its listing ends here.
    Failed(FsError),
    End,
}

impl Next {
    fn bytes(&self) -> usize {
        let path = match self {
            Self::Folder(folder) => &folder.entry.path,
            Self::Child(FindChild::Entry(child), _) => &child.entry().path,
            Self::Child(FindChild::Skipped { path, .. }, _) => path,
            Self::Child(FindChild::Failed(error), _) | Self::Failed(error) => &error.path,
            Self::End => return 0,
        };
        path.as_os_str().len()
    }
}

/// A folder handed to the listers.
struct Job {
    /// The folder the walk is in, as opposed to one offered ahead of it.
    urgent: bool,
    depth: usize,
    sequence: u64,
    path: std::path::PathBuf,
    state: Mutex<JobState>,
    /// A child was handed over, or the lister ended its batch.
    changed: Condvar,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Not started; the source is in the state.
    Queued,
    /// A lister holds the source and hands over children.
    Listing,
    /// The lister ended its batch; the source is in the state.
    Paused,
    /// The walk took the folder back, or ended or left the folder's parent first.
    Abandoned,
}

struct JobState {
    phase: Phase,
    source: Option<Box<dyn FindSource>>,
    /// Children handed over and not yet taken by the walk.
    children: VecDeque<Next>,
    /// The listing's end or failure is among the children handed over.
    ended: bool,
}

enum Place {
    /// The walk holds the folder.
    Here(Box<dyn FindSource>),
    /// Handed to the listers.
    Away(Arc<Job>),
}

/// A folder the walk enters, with the children read and not yet walked.
pub(super) struct Listing {
    /// The folder's facts, fixed when it was opened.
    entry: FindEntry,
    shared: Arc<Shared>,
    depth: usize,
    place: Place,
    children: VecDeque<Next>,
    /// The listing's end or failure has been read (it is the last of `children`, or
    /// was handed to the walk).
    ended: bool,
    /// How many of `children`, from the front, were already considered for offering.
    offered: usize,
}

impl Listing {
    fn new(source: Box<dyn FindSource>, shared: Arc<Shared>, depth: usize) -> Self {
        Self {
            entry: source.entry().clone(),
            shared,
            depth,
            place: Place::Here(source),
            children: VecDeque::new(),
            ended: false,
            offered: 0,
        }
    }

    /// Hands this folder to the listers: `urgent` when the walk is in it.
    fn send_away(&mut self, urgent: bool) {
        if !matches!(self.place, Place::Here(_)) || self.ended {
            return;
        }
        let job = Arc::new(Job {
            urgent,
            depth: self.depth,
            sequence: self.shared.sequence.fetch_add(1, Ordering::Relaxed),
            path: self.entry.path.clone(),
            state: Mutex::new(JobState {
                phase: Phase::Queued,
                source: None,
                children: VecDeque::new(),
                ended: false,
            }),
            changed: Condvar::new(),
        });
        let Place::Here(source) = std::mem::replace(&mut self.place, Place::Away(Arc::clone(&job)))
        else {
            unreachable!("checked above")
        };
        lock(&job.state).source = Some(source);
        self.shared.ahead.fetch_add(1, Ordering::Relaxed);
        lock(&self.shared.queue).jobs.push(job);
        self.shared.work.notify_one();
    }

    /// Offers the subfolders read and not yet offered, in the order the walk will reach
    /// them, while fewer than `MAX_AHEAD` folders are ahead of the walk.
    fn offer(&mut self) {
        if self.shared.listers == 0 {
            return;
        }
        while self.offered < self.children.len() {
            if self.shared.ahead.load(Ordering::Relaxed) >= MAX_AHEAD {
                return;
            }
            if let Some(Next::Folder(folder)) = self.children.get_mut(self.offered) {
                folder.send_away(false);
            }
            self.offered += 1;
        }
    }

    /// Takes the children handed over so far. Without any, waits for one while a lister
    /// lists the folder (when `wait`), and takes the folder back when no lister holds it:
    /// after its batch, or when no idle lister started it soon. Returns whether the
    /// folder was taken back.
    fn take(&mut self, wait: bool) -> bool {
        let Place::Away(job) = &self.place else {
            return true;
        };
        let job = Arc::clone(job);
        let mut state = lock(&job.state);
        let mut waited = false;
        loop {
            if !state.children.is_empty() {
                self.children.append(&mut state.children);
                self.ended = state.ended;
                return false;
            }
            match state.phase {
                Phase::Listing if wait => {
                    state = job
                        .changed
                        .wait(state)
                        .unwrap_or_else(|error| error.into_inner());
                }
                Phase::Listing => return false,
                Phase::Queued if wait && !waited && self.shared.idle.load(Ordering::SeqCst) > 0 => {
                    // An idle lister takes the folder the walk is in first.
                    waited = true;
                    state = job
                        .changed
                        .wait_timeout(state, START_WAIT)
                        .unwrap_or_else(|error| error.into_inner())
                        .0;
                }
                Phase::Queued | Phase::Paused => {
                    if state.phase == Phase::Queued {
                        lock(&self.shared.queue)
                            .jobs
                            .retain(|queued| !Arc::ptr_eq(queued, &job));
                    }
                    let Some(source) = state.source.take() else {
                        unreachable!("a queued or paused folder holds its source")
                    };
                    self.ended = state.ended;
                    state.phase = Phase::Abandoned;
                    drop(state);
                    self.place = Place::Here(source);
                    self.shared.ahead.fetch_sub(1, Ordering::Relaxed);
                    return true;
                }
                Phase::Abandoned => unreachable!("only the walk abandons its folders"),
            }
        }
    }

    /// The folder's source, taken back from the listers with the children they read.
    fn source(&mut self) -> &mut dyn FindSource {
        while matches!(self.place, Place::Away(_)) {
            self.take(true);
        }
        match &mut self.place {
            Place::Here(source) => source.as_mut(),
            Place::Away(_) => unreachable!("taken back above"),
        }
    }
}

impl FindSource for Listing {
    fn entry(&self) -> &FindEntry {
        &self.entry
    }

    fn pin(&mut self, cancel: &Cancellation) -> Result<(), FsError> {
        self.source().pin(cancel)
    }

    fn pin_for_content(&mut self, cancel: &Cancellation) -> Result<(), FsError> {
        self.source().pin_for_content(cancel)
    }

    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        match &self.place {
            Place::Here(source) => source.revalidate(cancel),
            Place::Away(job) => {
                let mut state = lock(&job.state);
                while state.phase == Phase::Listing {
                    state = job
                        .changed
                        .wait(state)
                        .unwrap_or_else(|error| error.into_inner());
                }
                match &state.source {
                    Some(source) => source.revalidate(cancel),
                    None => unreachable!("a queued or paused folder holds its source"),
                }
            }
        }
    }

    fn next_child(&mut self, cancel: &Cancellation) -> Result<Option<FindChild>, FsError> {
        Ok(self.next(cancel)?.map(|walked| match walked {
            Walked::Folder(folder) => FindChild::Entry(folder),
            Walked::Child(child, _) => child,
        }))
    }

    fn read_chunk(&mut self, buffer: &mut [u8], cancel: &Cancellation) -> Result<usize, FsError> {
        self.source().read_chunk(buffer, cancel)
    }
}

impl Listing {
    /// The next child of the folder in its listing's order: `next_child` with a
    /// subfolder as a `Listing` and a file's checks.
    pub(super) fn next(&mut self, cancel: &Cancellation) -> Result<Option<Walked>, FsError> {
        loop {
            if let Some(next) = self.children.pop_front() {
                self.shared.release(&next);
                self.offered = self.offered.saturating_sub(1);
                self.offer();
                return match next {
                    Next::Folder(folder) => Ok(Some(Walked::Folder(folder))),
                    Next::Child(child, checked) => Ok(Some(Walked::Child(child, checked))),
                    Next::Failed(error) => Err(error),
                    Next::End => Ok(None),
                };
            }
            if self.ended {
                return Ok(None);
            }
            if matches!(self.place, Place::Away(_)) {
                self.take(true);
                continue;
            }
            if self.shared.listers > 0 && self.shared.idle.load(Ordering::SeqCst) > 0 {
                self.send_away(true);
                if self.take(true) {
                    // No lister started it: read the next child here.
                } else {
                    continue;
                }
            }
            // Every lister is busy: read the next child here, as the walk always did.
            let Place::Here(source) = &mut self.place else {
                continue;
            };
            let shared = Arc::clone(&self.shared);
            let next = disk_io::with_slot(shared.io.as_ref(), cancel, || {
                shared.read_one(source.as_mut(), self.depth, cancel, false)
            })
            .unwrap_or_else(|| {
                Next::Failed(find_error(
                    &self.entry.path,
                    io::ErrorKind::Interrupted,
                    "Find was cancelled.",
                ))
            });
            self.ended = matches!(next, Next::End | Next::Failed(_));
            shared.hold(&next);
            self.children.push_back(next);
        }
    }
}

impl Drop for Listing {
    fn drop(&mut self) {
        for next in &self.children {
            self.shared.release(next);
        }
        if let Place::Away(job) = &self.place {
            let mut state = lock(&job.state);
            for next in &state.children {
                self.shared.release(next);
            }
            if state.phase == Phase::Queued {
                lock(&self.shared.queue)
                    .jobs
                    .retain(|queued| !Arc::ptr_eq(queued, job));
            }
            state.phase = Phase::Abandoned;
            let children = std::mem::take(&mut state.children);
            let source = state.source.take();
            drop(state);
            drop(children);
            drop(source);
            self.shared.ahead.fetch_sub(1, Ordering::Relaxed);
        }
    }
}
