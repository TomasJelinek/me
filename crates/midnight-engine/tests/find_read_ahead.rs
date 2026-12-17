//! Folder read-ahead (`find_listings.rs`): folders listed on several threads ahead of the
//! walk still hand it their children in their own order, so results, ids and failures
//! are those of a walk that lists every folder itself; the read-ahead holds a bounded
//! number of open sources, and Stop ends it promptly.
#[allow(dead_code, reason = "this copy exercises the native walk only")]
#[path = "../src/find_worker.rs"]
mod find_worker;

use midnight_core::*;
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

/// Subfolders of each folder above the leaves, files of every folder, folder levels
/// below the root.
const FOLDERS: usize = 10;
const FILES: usize = 30;
const LEVELS: usize = 3;
/// The folder whose listing fails after its first `BROKEN_AFTER` children.
const BROKEN: &str = "dir-3";
const BROKEN_AFTER: usize = 7;

/// Sources alive now and at most, as open handles of a native provider.
#[derive(Default)]
struct Alive {
    now: AtomicUsize,
    most: AtomicUsize,
}
impl Alive {
    fn open(self: &Arc<Self>) -> Arc<Self> {
        let now = self.now.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(now, Ordering::SeqCst);
        Arc::clone(self)
    }
}

struct Tree {
    alive: Arc<Alive>,
    /// Each folder listing waits this long first, as a slow disk would.
    delay: Duration,
}

struct Node {
    entry: FindEntry,
    level: usize,
    next: usize,
    alive: Arc<Alive>,
    delay: Duration,
}
impl Drop for Node {
    fn drop(&mut self) {
        self.alive.now.fetch_sub(1, Ordering::SeqCst);
    }
}

fn entry(path: PathBuf, kind: EntryKind, object: u64) -> FindEntry {
    let mut id = [0; 16];
    id[..8].copy_from_slice(&object.to_le_bytes());
    FindEntry {
        path,
        kind,
        metadata: EntryMetadata::default(),
        identity: TransferIdentity {
            device: 1,
            object: id,
        },
        revision: FindRevision([0; 6]),
    }
}

/// A distinct identity for every path, so no folder looks like its own ancestor.
fn object(path: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    hasher.finish()
}

impl Tree {
    fn node(&self, path: PathBuf, kind: EntryKind, level: usize) -> Box<dyn FindSource> {
        Box::new(Node {
            entry: entry(path.clone(), kind, object(&path)),
            level,
            next: 0,
            alive: self.alive.open(),
            delay: self.delay,
        })
    }
}

impl FindService for Tree {
    fn open_find_source(
        &self,
        path: &Path,
        _: &Cancellation,
    ) -> Result<Box<dyn FindSource>, FsError> {
        Ok(self.node(path.to_owned(), EntryKind::Directory, 0))
    }
}

/// The children of a folder at `level`, in listing order: files, then subfolders.
fn children(level: usize) -> Vec<(String, EntryKind)> {
    let mut children: Vec<_> = (0..FILES)
        .map(|index| (format!("file-{index}.txt"), EntryKind::File))
        .collect();
    if level < LEVELS {
        // Subfolders interleave with files, so the walk enters some before others' files.
        for index in 0..FOLDERS {
            children.insert(index * 3, (format!("dir-{index}"), EntryKind::Directory));
        }
    }
    children
}

impl FindSource for Node {
    fn entry(&self) -> &FindEntry {
        &self.entry
    }
    fn revalidate(&self, _: &Cancellation) -> Result<(), FsError> {
        Ok(())
    }
    fn next_child(&mut self, cancel: &Cancellation) -> Result<Option<FindChild>, FsError> {
        if cancel.is_cancelled() {
            return Err(find_error(
                &self.entry.path,
                io::ErrorKind::Interrupted,
                "Find cancelled.",
            ));
        }
        if self.next == 0 && !self.delay.is_zero() {
            std::thread::sleep(self.delay);
        }
        let children = children(self.level);
        let broken = self
            .entry
            .path
            .file_name()
            .is_some_and(|name| name == BROKEN);
        if broken && self.next == BROKEN_AFTER {
            self.next += 1;
            return Err(find_error(
                &self.entry.path,
                io::ErrorKind::PermissionDenied,
                "listing failed",
            ));
        }
        let Some((name, kind)) = children.get(self.next) else {
            return Ok(None);
        };
        self.next += 1;
        let tree = Tree {
            alive: Arc::clone(&self.alive),
            delay: self.delay,
        };
        Ok(Some(FindChild::Entry(tree.node(
            self.entry.path.join(name),
            *kind,
            self.level + 1,
        ))))
    }
    fn read_chunk(&mut self, _: &mut [u8], _: &Cancellation) -> Result<usize, FsError> {
        Ok(0)
    }
}

/// The results and failures of a walk that lists every folder itself, depth first.
fn expected(folder: &Path, level: usize, results: &mut Vec<PathBuf>, failures: &mut Vec<PathBuf>) {
    let broken = folder.file_name().is_some_and(|name| name == BROKEN);
    for (index, (name, kind)) in children(level).into_iter().enumerate() {
        if broken && index == BROKEN_AFTER {
            failures.push(folder.to_owned());
            return;
        }
        let path = folder.join(name);
        match kind {
            EntryKind::Directory => expected(&path, level + 1, results, failures),
            _ => results.push(path),
        }
    }
}

fn root() -> PathBuf {
    std::env::temp_dir().join("midnight-find-read-ahead")
}

fn search(
    tree: &Tree,
    cancel: &Cancellation,
    stop_after: Option<usize>,
) -> (FindSummary, Vec<PathBuf>) {
    let mut request = FindRequest::new(FindSessionId(1), FindGeneration(1), vec![root()]);
    request.masks = "*.txt".into();
    let mut results = Vec::new();
    let summary = find_worker::search_with_location(
        tree,
        None,
        &request,
        cancel,
        &mut |update| {
            if let FindUpdate::Batch(batch) = update {
                for result in batch.iter() {
                    assert_eq!(result.id.0, results.len() as u64 + 1);
                    results.push(result.entry.path.clone());
                }
                if stop_after.is_some_and(|count| results.len() >= count) {
                    cancel.cancel();
                }
            }
            true
        },
        &find_worker::CurrentDirectory::default(),
        SystemTime::now(),
    );
    (summary, results)
}

#[test]
fn folders_read_ahead_hand_the_walk_their_children_in_order() {
    let (mut results, mut failures) = (Vec::new(), Vec::new());
    expected(&root(), 0, &mut results, &mut failures);
    // 26,938 files found and 94 folders that fail part-way, all of them sampled.
    assert_eq!((results.len(), failures.len()), (26_938, 94));
    for _ in 0..3 {
        let tree = Tree {
            alive: Arc::default(),
            delay: Duration::ZERO,
        };
        let (summary, found) = search(&tree, &Cancellation::default(), None);
        assert_eq!(found.len(), results.len());
        assert!(
            found == results,
            "results in the order of a walk listing each folder"
        );
        let reported: Vec<_> = summary
            .diagnostics
            .iter()
            .map(|error| error.path.clone())
            .collect();
        assert_eq!(summary.progress.errors, failures.len() as u64);
        assert!(reported == failures, "failures in the order of the walk");
        assert_eq!(summary.completion, FindCompletion::Incomplete);
        // Read-ahead children (at most 512) and folders ahead of the walk (at most 32),
        // beside the walk's own folders and the files being revalidated.
        let most = tree.alive.most.load(Ordering::SeqCst);
        assert!(most < 700, "{most} sources open at once");
        assert_eq!(
            tree.alive.now.load(Ordering::SeqCst),
            0,
            "every source closed"
        );
    }
}

#[test]
fn stop_ends_a_walk_with_folders_read_ahead() {
    let tree = Tree {
        alive: Arc::default(),
        delay: Duration::from_millis(2),
    };
    let cancel = Cancellation::default();
    let started = Instant::now();
    let (summary, found) = search(&tree, &cancel, Some(100));
    assert_eq!(summary.completion, FindCompletion::Cancelled);
    assert!(found.len() >= 100);
    let (mut results, mut failures) = (Vec::new(), Vec::new());
    expected(&root(), 0, &mut results, &mut failures);
    assert!(
        found[..] == results[..found.len()],
        "the results before Stop, in order"
    );
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(
        tree.alive.now.load(Ordering::SeqCst),
        0,
        "every source closed"
    );
}
