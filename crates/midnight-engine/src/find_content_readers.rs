//! Content readers: the files whose content a search reads are opened, read and
//! matched on a few threads while the traversal goes on, and their outcomes come back
//! in traversal order, so results, their ids, failures and budgets are the same as
//! one thread reading every file in turn. Reading many small files is dominated by
//! opening each one (and by endpoint protection scanning it), which overlaps well.
use super::CurrentDirectory;
use super::content::{ContentBudget, ContentMatch, PreparedContent};
use super::disk_io::{self, DiskIo};
use midnight_core::*;
use std::{
    collections::VecDeque,
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    thread::Scope,
};

/// Files handed to the readers and not yet settled, per reader: bounds the open
/// handles and the outcomes waiting for an earlier, slower file.
const QUEUED_PER_READER: usize = 4;

/// How many readers a search uses: none for a machine with one processor, where
/// the traversal reads each file itself; else as many as files can be read at once
/// under the disk I/O concurrency.
pub(super) fn count(io: Option<&DiskIo>) -> usize {
    disk_io::threads(io)
}

/// One file's outcome.
pub(super) struct Read {
    pub(super) source: Box<dyn FindSource>,
    pub(super) outcome: ContentMatch,
    /// A matching file's revalidation, made by its reader.
    pub(super) revalidated: Option<Result<(), FsError>>,
}

type Job = (u64, Box<dyn FindSource>);

pub(super) struct Readers {
    jobs: Option<mpsc::SyncSender<Job>>,
    done: mpsc::Receiver<(u64, Read)>,
    /// Sequence number of the next file handed out.
    submitted: u64,
    /// Sequence number of the next outcome to settle; `ready[0]` holds it once read.
    settled: u64,
    ready: VecDeque<Option<Read>>,
    /// The folder of each unsettled file, oldest first: the current folder while the
    /// search waits for that file.
    folders: VecDeque<PathBuf>,
    capacity: usize,
    /// Cancels the readers' current reads when the search ends early.
    stop: Cancellation,
}

impl Readers {
    /// Starts one reader per `contents` entry in `scope`; they end when `self` drops.
    pub(super) fn start<'scope>(
        scope: &'scope Scope<'scope, '_>,
        contents: Vec<PreparedContent>,
        limits: FindLimits,
        budget: &ContentBudget,
        io: Option<&DiskIo>,
        cancel: &Cancellation,
    ) -> Self {
        let capacity = contents.len() * QUEUED_PER_READER;
        let (jobs, queue) = mpsc::sync_channel::<Job>(capacity);
        let queue = Arc::new(Mutex::new(queue));
        let (finished, done) = mpsc::channel();
        let stop = cancel.child();
        for mut content in contents {
            let queue = Arc::clone(&queue);
            let finished = finished.clone();
            let budget = budget.clone();
            let stop = stop.clone();
            let io = io.cloned();
            scope.spawn(move || {
                loop {
                    // The lock is held only while waiting for the next file.
                    let job = queue
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .recv();
                    let Ok((sequence, mut source)) = job else {
                        break;
                    };
                    // One file read under a disk slot, released before the outcome waits
                    // to be settled.
                    let (outcome, revalidated) = disk_io::with_slot(io.as_ref(), &stop, || {
                        read(&mut content, source.as_mut(), limits, &budget, &stop)
                    })
                    .unwrap_or((ContentMatch::Cancelled, None));
                    let read = Read {
                        source,
                        outcome,
                        revalidated,
                    };
                    if finished.send((sequence, read)).is_err() {
                        break;
                    }
                }
            });
        }
        Self {
            jobs: Some(jobs),
            done,
            submitted: 0,
            settled: 0,
            ready: VecDeque::new(),
            folders: VecDeque::with_capacity(capacity),
            capacity,
            stop,
        }
    }

    /// Whether the readers hold their share of unsettled files: settle one first.
    pub(super) fn full(&self) -> bool {
        self.submitted - self.settled >= self.capacity as u64
    }

    pub(super) fn idle(&self) -> bool {
        self.submitted == self.settled
    }

    /// Hands a file to the readers; call only when not `full`.
    pub(super) fn submit(&mut self, source: Box<dyn FindSource>) {
        debug_assert!(!self.full());
        if let Some(jobs) = &self.jobs {
            let folder = source
                .entry()
                .path
                .parent()
                .map(PathBuf::from)
                .unwrap_or_default();
            // Never blocks: the channel holds `capacity` files and fewer are unsettled.
            if jobs.send((self.submitted, source)).is_ok() {
                self.submitted += 1;
                self.folders.push_back(folder);
            }
        }
    }

    /// The next outcome in traversal order: waits for it when `wait`, showing its
    /// folder as `location`'s current one, else returns it only if it is already
    /// read. None when nothing is outstanding.
    pub(super) fn next(&mut self, wait: bool, location: &CurrentDirectory) -> Option<Read> {
        while !self.idle() {
            if let Some(Some(_)) = self.ready.front() {
                self.settled += 1;
                self.folders.pop_front();
                return self.ready.pop_front().flatten();
            }
            let received = if wait {
                if let Some(folder) = self.folders.front() {
                    location.set(folder);
                }
                self.done.recv().ok()
            } else {
                self.done.try_recv().ok()
            };
            // Every reader catches its own panics, so the channel closes only after
            // all of them ended, with nothing more to come.
            let (sequence, read) = received?;
            let slot = (sequence - self.settled) as usize;
            if self.ready.len() <= slot {
                self.ready.resize_with(slot + 1, || None);
            }
            self.ready[slot] = Some(read);
        }
        None
    }
}

impl Drop for Readers {
    /// Ends the readers: queued files are dropped unread and a read in progress is
    /// cancelled, so the scope that started them joins at once.
    fn drop(&mut self) {
        self.stop.cancel();
        self.jobs = None;
    }
}

/// One file's match and, for a match, its revalidation. A panic in the provider or
/// the matcher fails this file alone; the reader's content state is reset per file.
fn read(
    content: &mut PreparedContent,
    source: &mut dyn FindSource,
    limits: FindLimits,
    budget: &ContentBudget,
    stop: &Cancellation,
) -> (ContentMatch, Option<Result<(), FsError>>) {
    if stop.is_cancelled() {
        return (ContentMatch::Cancelled, None);
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        let outcome = content.matches(source, limits, budget, stop);
        // `matches` revalidated a match by its path after reading it.
        let revalidated = matches!(outcome, ContentMatch::Match(true)).then_some(Ok(()));
        (outcome, revalidated)
    }));
    result.unwrap_or_else(|_| {
        (
            ContentMatch::Failed(find_error(
                &source.entry().path,
                io::ErrorKind::Other,
                "Find could not read this file's content.",
            )),
            None,
        )
    })
}
