#[path = "../src/find_worker.rs"]
mod find_worker;

use midnight_core::*;
use midnight_platform::LocalFileSystem;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

fn worker_search(
    service: &dyn FindService,
    request: &FindRequest,
    cancel: &Cancellation,
    emit: &mut dyn FnMut(FindUpdate) -> bool,
) -> FindSummary {
    let location = find_worker::CurrentDirectory::default();
    let summary = find_worker::search_with_location(
        service,
        None,
        request,
        cancel,
        emit,
        &location,
        std::time::SystemTime::now(),
    );
    assert!(
        location
            .get()
            .is_none_or(|path| path.as_os_str().as_encoded_bytes().len() <= 1024 * 1024)
    );
    summary
}

fn execute(request: &FindRequest) -> (FindSummary, Vec<Arc<FindResult>>) {
    let mut results = Vec::new();
    let summary = worker_search(
        &LocalFileSystem::new(None),
        request,
        &Cancellation::default(),
        &mut |update| {
            if let FindUpdate::Batch(batch) = update {
                results.extend(batch.iter().cloned());
            }
            true
        },
    );
    (summary, results)
}
fn request(roots: Vec<PathBuf>) -> FindRequest {
    FindRequest::new(FindSessionId(1), FindGeneration(1), roots)
}
fn names(results: &[Arc<FindResult>]) -> Vec<PathBuf> {
    let mut paths: Vec<_> = results
        .iter()
        .map(|result| result.entry.path.clone())
        .collect();
    paths.sort();
    paths
}

#[test]
fn wildcard_search_accepts_long_attachment_style_roots_without_content_queries() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary
        .path()
        .join("Attachments")
        .join("ooa-f42904ca-f324-4174-9491-2a49c75c6b4c")
        .join("ab71df72c4608dcdcd654370c8ef2f7f543140c45f2c8be1c623a9684fec2404")
        .join("long-native-folder-".repeat(8));
    assert!(root.as_os_str().as_encoded_bytes().len() > 260);
    fs::create_dir_all(root.join("nested")).unwrap();
    let expected = [root.join("top.txt"), root.join("nested/deep.dat")];
    for path in &expected {
        fs::write(path, []).unwrap();
    }
    let query = request(vec![root]);
    assert_eq!(query.masks, "*.*");
    assert!(query.recursive);
    assert!(query.content.is_none());
    let (summary, results) = execute(&query);
    assert_eq!(summary.completion, FindCompletion::Completed, "{summary:?}");
    let files: Vec<_> = results
        .iter()
        .filter(|result| result.entry.kind == EntryKind::File)
        .map(|result| result.entry.path.clone())
        .collect();
    assert_eq!(files.len(), 2);
    for path in expected {
        assert!(files.contains(&path));
    }
}

#[test]
fn regex_and_typed_expression_filter_captured_metadata_without_pruning_traversal() {
    let temporary = tempfile::tempdir().unwrap();
    let directory = temporary.path().join("nonmatching-directory");
    fs::create_dir(&directory).unwrap();
    let deep = directory.join("deep.txt");
    fs::write(&deep, b"large enough").unwrap();
    fs::write(temporary.path().join("small.txt"), b"x").unwrap();
    let mut query = request(vec![temporary.path().to_owned()]);
    query.name_mode = FilterMode::Regex;
    query.masks = r"^deep\.txt$".into();
    let (summary, results) = execute(&query);
    assert_eq!(summary.completion, FindCompletion::Completed);
    assert_eq!(names(&results).as_slice(), std::slice::from_ref(&deep));
    query.name_mode = FilterMode::Expression;
    query.masks = "kind = file and size >= 4B".into();
    let (summary, results) = execute(&query);
    assert_eq!(summary.completion, FindCompletion::Completed, "{summary:?}");
    assert_eq!(names(&results), [deep]);
    query.masks = "size > unknownFunction()".into();
    let (summary, results) = execute(&query);
    assert_eq!(summary.completion, FindCompletion::Failed);
    assert!(results.is_empty());
    assert_eq!(summary.progress.errors, 1);
}

#[test]
fn multiple_native_roots_masks_recursion_and_stable_ids() {
    let temporary = tempfile::tempdir().unwrap();
    let one = temporary.path().join("one");
    let two = temporary.path().join("two");
    fs::create_dir_all(one.join("nested")).unwrap();
    fs::create_dir(&two).unwrap();
    fs::write(one.join("visible 文档.txt"), "one").unwrap();
    fs::write(one.join("nested/deep.txt"), "two").unwrap();
    fs::write(one.join("ignore.tmp"), "three").unwrap();
    fs::write(two.join("other.TXT"), "four").unwrap();
    let mut query = request(vec![one.clone(), two.clone()]);
    query.masks = "*.txt".into();
    let (summary, results) = execute(&query);
    assert_eq!(summary.completion, FindCompletion::Completed);
    assert_eq!(
        names(&results),
        vec![
            one.join("nested/deep.txt"),
            one.join("visible 文档.txt"),
            two.join("other.TXT")
        ]
    );
    for (index, result) in results.iter().enumerate() {
        assert_eq!(result.id, FindResultId(index as u64 + 1));
    }
    query.recursive = false;
    let (summary, results) = execute(&query);
    assert_eq!(summary.completion, FindCompletion::Completed);
    assert_eq!(results.len(), 2);
    query.name_case_sensitive = true;
    assert_eq!(execute(&query).1.len(), 1);
}

#[test]
fn strict_utf8_bom_unicode_folding_and_matches_crossing_chunks() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("large.txt");
    let mut bytes = b"\xef\xbb\xbf".to_vec();
    bytes.extend(vec![b'x'; 65_531]);
    bytes.extend("Straße 文档\n".as_bytes());
    fs::write(&path, &bytes).unwrap();
    // BOM-marked UTF-16 is supported; its NUL code point is valid but nonmatching.
    fs::write(temporary.path().join("valid-utf16.txt"), [0xff, 0xfe, 0, 0]).unwrap();
    // Malformed UTF-8 and legacy text are searched, not reported (0.8.1): the search
    // completes.
    fs::write(
        temporary.path().join("legacy.txt"),
        b"Stra\xdfe \x9a\xe8\r\n",
    )
    .unwrap();
    fs::write(
        temporary.path().join("malformed.txt"),
        [0xef, 0xbb, 0xbf, 0xff],
    )
    .unwrap();
    let mut query = request(vec![temporary.path().to_owned()]);
    query.masks = "*.txt".into();
    query.content = Some(FindContentQuery {
        text: "STRASSE 文档".into(),
        case_sensitive: false,
        whole_words: false,
        regex: false,
        legacy_code_page: None,
    });
    let (summary, results) = execute(&query);
    assert_eq!(names(&results), vec![path.clone()]);
    assert_eq!(summary.completion, FindCompletion::Completed);
    assert_eq!(summary.progress.errors, 0);
    assert!(summary.diagnostics.is_empty(), "{:?}", summary.diagnostics);
    // The legacy file is found by its text: ß is 0xDF in every Latin legacy page,
    // whichever the system's is.
    query.content.as_mut().unwrap().text = "STRASSE".into();
    let (summary, results) = execute(&query);
    assert_eq!(
        names(&results),
        vec![path.clone(), temporary.path().join("legacy.txt")]
    );
    assert_eq!(summary.completion, FindCompletion::Completed);
    query.content.as_mut().unwrap().text = "STRASSE 文档".into();
    query.content.as_mut().unwrap().case_sensitive = true;
    assert!(execute(&query).1.is_empty());
}

#[test]
fn result_node_depth_retention_and_content_limits_report_incomplete() {
    let temporary = tempfile::tempdir().unwrap();
    for index in 0..10 {
        fs::write(temporary.path().join(format!("{index}.txt")), "needle").unwrap();
    }
    let mut query = request(vec![temporary.path().to_owned()]);
    query.limits.max_results = 2;
    let (summary, results) = execute(&query);
    assert_eq!(results.len(), 2);
    assert_eq!(summary.completion, FindCompletion::Incomplete);
    assert!(summary.reached_budgets.contains(&FindBudget::Results));
    query.limits = FindLimits::default();
    query.limits.max_nodes = 2;
    let (summary, _) = execute(&query);
    assert!(summary.progress.examined <= 2);
    assert!(summary.reached_budgets.contains(&FindBudget::Nodes));
    query.limits = FindLimits::default();
    query.limits.max_retained_bytes = 1;
    assert!(
        execute(&query)
            .0
            .reached_budgets
            .contains(&FindBudget::RetainedBytes)
    );
    query.limits = FindLimits::default();
    query.limits.max_content_bytes_per_file = 3;
    query.content = Some(FindContentQuery {
        text: "needle".into(),
        case_sensitive: true,
        whole_words: false,
        regex: false,
        legacy_code_page: None,
    });
    let (summary, results) = execute(&query);
    assert!(results.is_empty());
    assert_eq!(summary.progress.limited_files, 10);
    assert_eq!(summary.completion, FindCompletion::Incomplete);
    query.limits = FindLimits::default();
    query.limits.max_content_bytes = 3;
    assert!(
        execute(&query)
            .0
            .reached_budgets
            .contains(&FindBudget::TotalContent)
    );
    query.content = None;
    query.limits = FindLimits::default();
    query.limits.max_depth = 1;
    fs::create_dir(temporary.path().join("nested")).unwrap();
    fs::write(temporary.path().join("nested/hidden.txt"), "deeper").unwrap();
    assert!(
        execute(&query)
            .0
            .reached_budgets
            .contains(&FindBudget::Depth)
    );
}

#[test]
fn cancellation_and_refused_output_stop_without_complete_claims() {
    let temporary = tempfile::tempdir().unwrap();
    fs::write(temporary.path().join("one.txt"), "one").unwrap();
    let query = request(vec![temporary.path().to_owned()]);
    let cancel = Cancellation::default();
    cancel.cancel();
    let summary = worker_search(&LocalFileSystem::new(None), &query, &cancel, &mut |_| {
        panic!("Cancelled search emitted output")
    });
    assert_eq!(summary.completion, FindCompletion::Cancelled);
    let summary = worker_search(
        &LocalFileSystem::new(None),
        &query,
        &Cancellation::default(),
        &mut |_| false,
    );
    assert_eq!(summary.completion, FindCompletion::Cancelled);
    let invalid = request(vec![Path::new("relative").to_owned()]);
    assert_eq!(execute(&invalid).0.completion, FindCompletion::Failed);
}

#[test]
fn result_validation_rejects_changed_or_removed_native_files_and_missing_roots_are_partial() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("captured.txt");
    fs::write(&path, "original").unwrap();
    let mut query = request(vec![temporary.path().to_owned()]);
    let (_, results) = execute(&query);
    let captured = results
        .iter()
        .find(|result| result.entry.path == path)
        .unwrap();
    find_worker::validate_result(
        &LocalFileSystem::new(None),
        &captured.entry,
        &Cancellation::default(),
    )
    .unwrap();
    fs::write(&path, "changed content with a different size").unwrap();
    assert!(
        find_worker::validate_result(
            &LocalFileSystem::new(None),
            &captured.entry,
            &Cancellation::default()
        )
        .is_err()
    );
    fs::remove_file(&path).unwrap();
    assert!(
        find_worker::validate_result(
            &LocalFileSystem::new(None),
            &captured.entry,
            &Cancellation::default()
        )
        .is_err()
    );
    query.roots.push(temporary.path().join("missing directory"));
    let (summary, _) = execute(&query);
    assert_eq!(summary.completion, FindCompletion::Incomplete);
    assert_eq!(summary.progress.errors, 1);
}

#[test]
fn permission_failures_are_counted_while_diagnostics_remain_bounded() {
    struct DeniedService;
    struct DeniedDirectory {
        entry: FindEntry,
        remaining: u64,
    }
    impl FindService for DeniedService {
        fn open_find_source(
            &self,
            path: &Path,
            _: &Cancellation,
        ) -> Result<Box<dyn FindSource>, FsError> {
            Ok(Box::new(DeniedDirectory {
                remaining: 100,
                entry: FindEntry {
                    path: path.to_owned(),
                    kind: EntryKind::Directory,
                    metadata: EntryMetadata::default(),
                    identity: TransferIdentity {
                        device: 1,
                        object: [0; 16],
                    },
                    revision: FindRevision([0; 6]),
                },
            }))
        }
    }
    impl FindSource for DeniedDirectory {
        fn entry(&self) -> &FindEntry {
            &self.entry
        }
        fn revalidate(&self, _: &Cancellation) -> Result<(), FsError> {
            Ok(())
        }
        fn next_child(&mut self, _: &Cancellation) -> Result<Option<FindChild>, FsError> {
            if self.remaining == 0 {
                return Ok(None);
            }
            self.remaining -= 1;
            Ok(Some(FindChild::Failed(find_error(
                &self.entry.path.join(format!("denied-{}", self.remaining)),
                std::io::ErrorKind::PermissionDenied,
                "Access denied",
            ))))
        }
        fn read_chunk(&mut self, _: &mut [u8], _: &Cancellation) -> Result<usize, FsError> {
            panic!("A denied directory has no content stream")
        }
    }
    let query = request(vec![std::env::current_dir().unwrap()]);
    let summary = worker_search(
        &DeniedService,
        &query,
        &Cancellation::default(),
        &mut |_| true,
    );
    assert_eq!(summary.completion, FindCompletion::Incomplete);
    assert_eq!(summary.progress.errors, 100);
    assert_eq!(summary.diagnostics.len(), MAX_FIND_DIAGNOSTICS);
    assert!(
        summary
            .diagnostics
            .iter()
            .all(|error| error.kind == std::io::ErrorKind::PermissionDenied)
    );
}

/// A root of matching files whose source logs every `next_child` call, so a
/// test sees which batches were published before traversal continued.
mod logged {
    use midnight_core::*;
    use std::{
        path::{Path, PathBuf},
        sync::{Arc, Mutex},
    };

    pub type Log = Arc<Mutex<Vec<String>>>;
    pub struct Files {
        pub count: usize,
        pub log: Log,
    }
    struct Directory {
        entry: FindEntry,
        next: usize,
        count: usize,
        log: Log,
    }
    struct File(FindEntry);
    fn entry(path: PathBuf, kind: EntryKind, object: u8) -> FindEntry {
        FindEntry {
            path,
            kind,
            metadata: EntryMetadata::default(),
            identity: TransferIdentity {
                device: 1,
                object: [object; 16],
            },
            revision: FindRevision([0; 6]),
        }
    }
    impl FindService for Files {
        fn open_find_source(
            &self,
            path: &Path,
            _: &Cancellation,
        ) -> Result<Box<dyn FindSource>, FsError> {
            Ok(Box::new(Directory {
                entry: entry(path.to_owned(), EntryKind::Directory, 0),
                next: 0,
                count: self.count,
                log: self.log.clone(),
            }))
        }
    }
    impl FindSource for Directory {
        fn entry(&self) -> &FindEntry {
            &self.entry
        }
        fn revalidate(&self, _: &Cancellation) -> Result<(), FsError> {
            Ok(())
        }
        fn next_child(&mut self, _: &Cancellation) -> Result<Option<FindChild>, FsError> {
            self.log
                .lock()
                .unwrap()
                .push(format!("child {}", self.next));
            if self.next == self.count {
                return Ok(None);
            }
            self.next += 1;
            let path = self.entry.path.join(format!("file-{}", self.next));
            let file = entry(path, EntryKind::File, self.next as u8);
            Ok(Some(FindChild::Entry(Box::new(File(file)))))
        }
        fn read_chunk(&mut self, _: &mut [u8], _: &Cancellation) -> Result<usize, FsError> {
            panic!("a directory has no content stream")
        }
    }
    impl FindSource for File {
        fn entry(&self) -> &FindEntry {
            &self.0
        }
        fn revalidate(&self, _: &Cancellation) -> Result<(), FsError> {
            Ok(())
        }
        fn next_child(&mut self, _: &Cancellation) -> Result<Option<FindChild>, FsError> {
            Ok(None)
        }
        fn read_chunk(&mut self, _: &mut [u8], _: &Cancellation) -> Result<usize, FsError> {
            panic!("a name search reads no content")
        }
    }
}

fn logged_search(count: usize, progress_interval: std::time::Duration) -> Vec<String> {
    let log = logged::Log::default();
    let service = logged::Files {
        count,
        log: log.clone(),
    };
    let summary = find_worker::search_with_progress_interval(
        &service,
        None,
        &request(vec![std::env::current_dir().unwrap()]),
        &Cancellation::default(),
        &mut |update| {
            if let FindUpdate::Batch(batch) = update {
                log.lock().unwrap().push(format!("batch {}", batch.len()));
            }
            true
        },
        &find_worker::CurrentDirectory::default(),
        std::time::SystemTime::now(),
        progress_interval,
    );
    assert_eq!(summary.completion, FindCompletion::Completed);
    assert_eq!(summary.progress.results, count as u64);
    log.lock().unwrap().clone()
}

fn batch_sizes(log: &[String]) -> Vec<usize> {
    log.iter()
        .filter_map(|line| line.strip_prefix("batch "))
        .map(|size| size.parse().unwrap())
        .collect()
}

#[test]
fn partial_batches_follow_the_progress_cadence_while_traversal_continues() {
    // Production publishes at most four progress samples per second.
    assert_eq!(
        find_worker::PROGRESS_INTERVAL,
        std::time::Duration::from_millis(250)
    );
    // A folder's children are read in batches of 64 ahead of the walk, and matches are
    // revalidated on a few threads, so which matches a sample holds depends on timing.
    // A due sample still publishes the matches found so far, below one 64-row batch,
    // while traversal continues: before the folder's second batch of children is read.
    let log = logged_search(200, std::time::Duration::ZERO);
    let first_batch = log.iter().position(|line| line.starts_with("batch "));
    let second_read = log.iter().position(|line| line == "child 64");
    assert!(first_batch.unwrap() < second_read.unwrap(), "{log:?}");
    let sizes = batch_sizes(&log);
    assert_eq!(sizes.iter().sum::<usize>(), 200, "{log:?}");
    assert!(sizes.iter().all(|size| *size <= 64), "{log:?}");
    // Before the interval elapses, partial matches wait for the end: full batches are
    // published as they fill, the rest after the last child.
    let log = logged_search(200, std::time::Duration::from_secs(3600));
    assert_eq!(batch_sizes(&log), [64, 64, 64, 8], "{log:?}");
    assert_eq!(log.last().map(String::as_str), Some("batch 8"));
    assert!(log.iter().any(|line| line == "child 200"), "{log:?}");
}

/// A synthetic native tree: `folders` folders of `files` empty files, every node with its
/// own identity and modification time; the `one_byte` file holds one byte instead. Files
/// reopen by path for duplicate checks. A `provider_locale` formats every node the
/// provider opens (the former Windows provider).
mod synthetic {
    use midnight_core::*;
    use std::{
        path::{Path, PathBuf},
        sync::Arc,
        time::{Duration, SystemTime},
    };

    #[derive(Clone)]
    pub struct Tree {
        pub folders: usize,
        pub files: usize,
        pub one_byte: Option<PathBuf>,
        pub provider_locale: Option<Arc<dyn LocaleService>>,
    }
    #[derive(Clone, Copy)]
    enum Level {
        Root,
        Folder(usize),
        File,
    }
    struct Node {
        tree: Tree,
        entry: FindEntry,
        level: Level,
        next: usize,
    }
    impl Tree {
        fn node(&self, path: PathBuf, level: Level) -> Node {
            let (kind, index) = match level {
                Level::Root => (EntryKind::Directory, 0),
                Level::Folder(folder) => (EntryKind::Directory, 1 + folder),
                Level::File => (EntryKind::File, self.file_index(&path).unwrap()),
            };
            let index = index as u64;
            let mut object = [0; 16];
            object[..8].copy_from_slice(&index.to_le_bytes());
            let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + index * 61);
            let size = (kind == EntryKind::File)
                .then(|| u64::from(self.one_byte.as_ref().is_some_and(|file| *file == path)));
            Node {
                tree: self.clone(),
                entry: FindEntry {
                    path,
                    kind,
                    metadata: EntryMetadata {
                        size,
                        modified: Some(modified),
                        localized_modified: self
                            .provider_locale
                            .as_ref()
                            .and_then(|locale| locale.format_datetime(modified)),
                        ..Default::default()
                    },
                    identity: TransferIdentity { device: 1, object },
                    revision: FindRevision([index; 6]),
                },
                level,
                next: 0,
            }
        }
        /// `.../folder-F/file-I.txt` is node `1 + folders + F * files + I`.
        fn file_index(&self, path: &Path) -> Option<usize> {
            let number = |path: &Path, prefix: &str, suffix: &str| {
                path.file_name()?
                    .to_str()?
                    .strip_prefix(prefix)?
                    .strip_suffix(suffix)?
                    .parse::<usize>()
                    .ok()
            };
            let file = number(path, "file-", ".txt")?;
            let folder = number(path.parent()?, "folder-", "")?;
            Some(1 + self.folders + folder * self.files + file)
        }
    }
    impl FindService for Tree {
        fn open_find_source(
            &self,
            path: &Path,
            _: &Cancellation,
        ) -> Result<Box<dyn FindSource>, FsError> {
            let level = if self.file_index(path).is_some() {
                Level::File
            } else {
                Level::Root
            };
            Ok(Box::new(self.node(path.to_owned(), level)))
        }
    }
    impl FindSource for Node {
        fn entry(&self) -> &FindEntry {
            &self.entry
        }
        fn revalidate(&self, _: &Cancellation) -> Result<(), FsError> {
            Ok(())
        }
        fn next_child(&mut self, _: &Cancellation) -> Result<Option<FindChild>, FsError> {
            let (count, path, level) = match self.level {
                Level::Root => (
                    self.tree.folders,
                    format!("folder-{}", self.next),
                    Level::Folder(self.next),
                ),
                Level::Folder(_) => (
                    self.tree.files,
                    format!("file-{}.txt", self.next),
                    Level::File,
                ),
                Level::File => (0, String::new(), Level::File),
            };
            if self.next == count {
                return Ok(None);
            }
            self.next += 1;
            let child = self.tree.node(self.entry.path.join(path), level);
            Ok(Some(FindChild::Entry(Box::new(child))))
        }
        fn read_chunk(&mut self, _: &mut [u8], _: &Cancellation) -> Result<usize, FsError> {
            panic!("synthetic file contents are never read")
        }
    }
}

/// Records every date/time it formats: through `inner`, or as whole seconds.
#[derive(Default)]
struct RecordingLocale {
    inner: Option<Arc<dyn LocaleService>>,
    formatted: Mutex<Vec<SystemTime>>,
}
impl LocaleService for RecordingLocale {
    fn number_locale(&self) -> Result<NumberLocale, FsError> {
        Ok(NumberLocale::default())
    }
    fn format_datetime(&self, value: SystemTime) -> Option<LocalizedDateTime> {
        self.formatted.lock().unwrap().push(value);
        match &self.inner {
            Some(inner) => inner.format_datetime(value),
            None => Some(seconds(value)),
        }
    }
}
fn seconds(value: SystemTime) -> LocalizedDateTime {
    let seconds = value.duration_since(UNIX_EPOCH).unwrap().as_secs();
    LocalizedDateTime {
        date: format!("day {}", seconds / 86_400),
        time: format!("second {}", seconds % 86_400),
    }
}

fn synthetic_search(
    tree: &synthetic::Tree,
    locale: Option<&dyn LocaleService>,
    query: &FindRequest,
) -> (FindSummary, Vec<Arc<FindResult>>) {
    let mut results = Vec::new();
    let summary = find_worker::search_with_location(
        tree,
        locale,
        query,
        &Cancellation::default(),
        &mut |update| {
            if let FindUpdate::Batch(batch) = update {
                results.extend(batch.iter().cloned());
            }
            true
        },
        &find_worker::CurrentDirectory::default(),
        SystemTime::now(),
    );
    assert_eq!(summary.completion, FindCompletion::Completed, "{summary:?}");
    (summary, results)
}

fn sorted_times<'a>(times: impl IntoIterator<Item = &'a SystemTime>) -> Vec<SystemTime> {
    let mut times: Vec<_> = times.into_iter().copied().collect();
    times.sort();
    times
}

#[test]
fn default_name_search_finds_a_late_match_after_more_than_one_million_entries() {
    let root = std::env::current_dir().unwrap();
    let expected = root.join("folder-0").join("file-1000000.txt");
    let tree = synthetic::Tree {
        folders: 1,
        files: 1_000_001,
        one_byte: None,
        provider_locale: None,
    };
    let mut query = request(vec![root]);
    query.masks = "file-1000000.txt".into();
    let (summary, results) = synthetic_search(&tree, None, &query);
    assert_eq!(summary.progress.examined, 1_000_002);
    assert_eq!(summary.progress.files, 1_000_001);
    assert_eq!(names(&results), [expected]);
    assert!(summary.reached_budgets.is_empty(), "{summary:?}");
}

#[test]
fn the_engine_locale_formats_each_published_result_once_and_no_other_node() {
    let root = std::env::current_dir().unwrap();
    // The three matches are folder-N/file-7.txt; the first one holds one byte.
    let one_byte = root.join("folder-0").join("file-7.txt");
    let tree = synthetic::Tree {
        folders: 3,
        files: 10,
        one_byte: Some(one_byte.clone()),
        provider_locale: None,
    };
    let mut query = request(vec![root]);
    query.masks = "file-7.txt".into();
    let search = |query: &FindRequest| {
        let locale = RecordingLocale::default();
        let (summary, results) = synthetic_search(&tree, Some(&locale), query);
        assert_eq!(summary.progress.examined, 33);
        for result in &results {
            let metadata = &result.entry.metadata;
            assert_eq!(metadata.localized_modified, metadata.modified.map(seconds));
        }
        let formatted = sorted_times(locale.formatted.lock().unwrap().iter());
        (summary, results, formatted)
    };
    let modified_times = |results: &[Arc<FindResult>]| {
        sorted_times(
            results
                .iter()
                .map(|result| result.entry.metadata.modified.as_ref().unwrap()),
        )
    };
    // An ordinary search formats each of its three results once. The three folders and
    // 27 nonmatching files are examined but never formatted.
    let (_, results, formatted) = search(&query);
    assert_eq!(results.len(), 3);
    let matches = modified_times(&results);
    assert_eq!(formatted, matches);
    // A duplicate search formats only the members of the groups it publishes. The
    // one-byte candidate is alone in its size bucket: it is never read, joins no
    // group and is never formatted.
    query.duplicates = true;
    let (summary, results, formatted) = search(&query);
    assert_eq!(summary.progress.duplicate_candidates, 3);
    assert_eq!(summary.progress.duplicate_groups, 1);
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|result| result.entry.path != one_byte));
    assert_eq!(formatted, modified_times(&results));
    // A group that the result limit omits is not formatted either.
    let mut limited = query.clone();
    limited.limits.max_results = 1;
    let locale = RecordingLocale::default();
    let mut published = 0;
    let summary = find_worker::search_with_location(
        &tree,
        Some(&locale),
        &limited,
        &Cancellation::default(),
        &mut |update| {
            if let FindUpdate::Batch(batch) = update {
                published += batch.len();
            }
            true
        },
        &find_worker::CurrentDirectory::default(),
        SystemTime::now(),
    );
    assert_eq!(summary.reached_budgets, vec![FindBudget::Results]);
    assert_eq!(summary.progress.duplicate_candidates, 3);
    assert_eq!(published, 0);
    assert!(locale.formatted.lock().unwrap().is_empty());
    // A time the provider formatted is kept, and without a locale results keep the
    // provider's absent value (the UI shows its labelled UTC fallback).
    query.duplicates = false;
    let provider = Arc::new(RecordingLocale::default());
    let provider_formatted = synthetic::Tree {
        provider_locale: Some(provider.clone()),
        ..tree.clone()
    };
    let engine = RecordingLocale::default();
    let (_, results) = synthetic_search(&provider_formatted, Some(&engine), &query);
    assert!(engine.formatted.lock().unwrap().is_empty());
    assert_eq!(provider.formatted.lock().unwrap().len(), 34);
    assert!(results.iter().all(|result| {
        let metadata = &result.entry.metadata;
        metadata.localized_modified == metadata.modified.map(seconds)
    }));
    let (_, results) = synthetic_search(&tree, None, &query);
    assert_eq!(results.len(), 3);
    assert!(
        results
            .iter()
            .all(|result| result.entry.metadata.localized_modified.is_none())
    );
}

/// Manual measurement: a name search of 400 synthetic folders of 625 files with the
/// native locale. `provider formats` formats every node the provider opens, as the
/// Windows provider formerly did; otherwise the engine formats the 400 results only.
#[test]
#[ignore = "manual performance measurement over 250,400 synthetic nodes"]
fn synthetic_name_search_localization_measurement() {
    let native: Arc<dyn LocaleService> = Arc::new(LocalFileSystem::new(None));
    let mut query = request(vec![std::env::current_dir().unwrap()]);
    query.masks = "file-7.txt".into();
    let mut samples = [Vec::new(), Vec::new()];
    for round in 0..7 {
        for provider_formats in [round % 2 == 0, round % 2 != 0] {
            let provider = Arc::new(RecordingLocale {
                inner: Some(native.clone()),
                ..Default::default()
            });
            let engine = RecordingLocale {
                inner: Some(native.clone()),
                ..Default::default()
            };
            let tree = synthetic::Tree {
                folders: 400,
                files: 625,
                one_byte: None,
                provider_locale: provider_formats
                    .then(|| provider.clone() as Arc<dyn LocaleService>),
            };
            let started = Instant::now();
            let (summary, results) = synthetic_search(&tree, Some(&engine), &query);
            let elapsed = started.elapsed();
            assert!(
                results
                    .iter()
                    .all(|result| result.entry.metadata.localized_modified.is_some())
            );
            eprintln!(
                "{}: {elapsed:?}, {} nodes, {} results, {} provider formats, {} engine formats",
                if provider_formats {
                    "provider formats"
                } else {
                    "results only"
                },
                summary.progress.examined,
                results.len(),
                provider.formatted.lock().unwrap().len(),
                engine.formatted.lock().unwrap().len(),
            );
            samples[usize::from(provider_formats)].push(elapsed);
        }
    }
    for (label, mut times) in ["results only", "provider formats"]
        .into_iter()
        .zip(samples)
    {
        times.sort();
        eprintln!(
            "{label}: min {:?}, median {:?}",
            times[0],
            times[times.len() / 2]
        );
    }
}

#[test]
fn regular_expression_content_matches_within_lines_and_explains_an_invalid_pattern() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    fs::write(root.join("todo.rs"), "fn main() {\n    // TODO: tidy\n}\n").unwrap();
    fs::write(root.join("fixme.txt"), "line one\r\nFIXME later\r\n").unwrap();
    fs::write(root.join("split.txt"), "TO\nDO and FIX\nME").unwrap();
    fs::write(root.join("plural.txt"), "TODOS are plural").unwrap();
    let mut wide = vec![0xff, 0xfe];
    for unit in "x\r\nTODO\r\n".encode_utf16() {
        wide.extend(unit.to_le_bytes());
    }
    fs::write(root.join("wide.txt"), wide).unwrap();
    let mut query = request(vec![root.to_owned()]);
    let pattern = |text: &str, case_sensitive, whole_words| FindContentQuery {
        text: text.into(),
        case_sensitive,
        whole_words,
        regex: true,
        legacy_code_page: None,
    };
    query.content = Some(pattern(r"^\s*(//\s*)?(TODO|FIXME)\b", true, false));
    let (summary, results) = execute(&query);
    assert_eq!(summary.completion, FindCompletion::Completed);
    assert_eq!(
        names(&results),
        [
            root.join("fixme.txt"),
            root.join("todo.rs"),
            root.join("wide.txt")
        ],
        "a match never spans lines; CRLF and UTF-16 lines match"
    );
    query.content = Some(pattern("todo|fixme", false, true));
    assert_eq!(
        names(&execute(&query).1),
        [
            root.join("fixme.txt"),
            root.join("todo.rs"),
            root.join("wide.txt")
        ],
        "whole words exclude TODOS; case folding includes TODO"
    );
    query.content = Some(FindContentQuery {
        regex: false,
        legacy_code_page: None,
        ..pattern("todo|fixme", false, false)
    });
    assert!(
        execute(&query).1.is_empty(),
        "the same text without Regular expression is literal"
    );
    query.content = Some(pattern("(unclosed", false, false));
    let (summary, results) = execute(&query);
    assert!(results.is_empty());
    assert_eq!(summary.completion, FindCompletion::Failed);
    assert!(
        summary.diagnostics[0]
            .message
            .contains("Invalid content regular expression"),
        "{:?}",
        summary.diagnostics
    );
}

/// Content readers: files read in parallel settle in traversal order, so results,
/// their ids, the result limit and failures are those of one reader taking each file
/// in turn; a cancelled search ends while reads are blocked.
mod content_readers {
    use super::find_worker;
    use midnight_core::*;
    use std::{
        io,
        path::{Path, PathBuf},
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
        time::{Duration, Instant, SystemTime},
    };

    const FILES: usize = 40;
    /// A traversal failure between the files, after this many of them.
    const FAILED_CHILD_AFTER: usize = 25;

    fn entry(path: PathBuf, kind: EntryKind, size: Option<u64>, object: u8) -> FindEntry {
        FindEntry {
            path,
            kind,
            metadata: EntryMetadata {
                size,
                ..EntryMetadata::default()
            },
            identity: TransferIdentity {
                device: 1,
                object: [object; 16],
            },
            revision: FindRevision([0; 6]),
        }
    }

    fn holds_needle(index: usize) -> bool {
        index.is_multiple_of(3)
    }
    fn fails(index: usize) -> bool {
        index == 7 || index == 31
    }

    struct Service {
        /// Reads block until this is set (or the search is cancelled), when present.
        gate: Option<Arc<AtomicBool>>,
        calls: Arc<Calls>,
    }

    /// The files' checks: opened for content, revalidated by path, checked after reading.
    #[derive(Default)]
    struct Calls {
        pinned_for_content: AtomicUsize,
        revalidated: Mutex<Vec<usize>>,
        verified: Mutex<Vec<usize>>,
    }
    impl FindService for Service {
        fn open_find_source(
            &self,
            path: &Path,
            _: &Cancellation,
        ) -> Result<Box<dyn FindSource>, FsError> {
            Ok(Box::new(Folder {
                entry: entry(path.to_owned(), EntryKind::Directory, None, 0),
                next: 0,
                gate: self.gate.clone(),
                calls: self.calls.clone(),
            }))
        }
    }

    struct Folder {
        entry: FindEntry,
        next: usize,
        gate: Option<Arc<AtomicBool>>,
        calls: Arc<Calls>,
    }
    impl FindSource for Folder {
        fn entry(&self) -> &FindEntry {
            &self.entry
        }
        fn revalidate(&self, _: &Cancellation) -> Result<(), FsError> {
            Ok(())
        }
        fn next_child(&mut self, _: &Cancellation) -> Result<Option<FindChild>, FsError> {
            let position = self.next;
            self.next += 1;
            if position == FAILED_CHILD_AFTER {
                return Ok(Some(FindChild::Failed(find_error(
                    &self.entry.path.join("unlisted"),
                    io::ErrorKind::PermissionDenied,
                    "traversal failure",
                ))));
            }
            let index = if position > FAILED_CHILD_AFTER {
                position - 1
            } else {
                position
            };
            if index == FILES {
                return Ok(None);
            }
            let text = if holds_needle(index) {
                "hay needle hay"
            } else {
                "hay hay hay"
            };
            Ok(Some(FindChild::Entry(Box::new(File {
                entry: entry(
                    self.entry.path.join(format!("file {index:02}.txt")),
                    EntryKind::File,
                    Some(text.len() as u64),
                    index as u8 + 1,
                ),
                index,
                text,
                done: false,
                gate: self.gate.clone(),
                calls: self.calls.clone(),
            }))))
        }
        fn read_chunk(&mut self, _: &mut [u8], _: &Cancellation) -> Result<usize, FsError> {
            Ok(0)
        }
    }

    struct File {
        entry: FindEntry,
        index: usize,
        text: &'static str,
        done: bool,
        gate: Option<Arc<AtomicBool>>,
        calls: Arc<Calls>,
    }
    impl FindSource for File {
        fn entry(&self) -> &FindEntry {
            &self.entry
        }
        fn pin_for_content(&mut self, _: &Cancellation) -> Result<(), FsError> {
            self.calls.pinned_for_content.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn revalidate(&self, _: &Cancellation) -> Result<(), FsError> {
            self.calls.revalidated.lock().unwrap().push(self.index);
            Ok(())
        }
        fn verify_read(&self, _: &Cancellation) -> Result<(), FsError> {
            self.calls.verified.lock().unwrap().push(self.index);
            Ok(())
        }
        fn next_child(&mut self, _: &Cancellation) -> Result<Option<FindChild>, FsError> {
            Ok(None)
        }
        fn read_chunk(
            &mut self,
            buffer: &mut [u8],
            cancel: &Cancellation,
        ) -> Result<usize, FsError> {
            if let Some(gate) = &self.gate {
                while !gate.load(Ordering::SeqCst) {
                    if cancel.is_cancelled() {
                        return Err(find_error(
                            &self.entry.path,
                            io::ErrorKind::Interrupted,
                            "cancelled",
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            } else {
                // Earlier files take longer, so later ones finish first.
                std::thread::sleep(Duration::from_micros(((FILES - self.index) * 150) as u64));
            }
            if fails(self.index) {
                return Err(find_error(
                    &self.entry.path,
                    io::ErrorKind::InvalidData,
                    "read failure",
                ));
            }
            if self.done {
                return Ok(0);
            }
            self.done = true;
            buffer[..self.text.len()].copy_from_slice(self.text.as_bytes());
            Ok(self.text.len())
        }
    }

    fn request(max_results: usize) -> FindRequest {
        let mut request = FindRequest::new(
            FindSessionId(1),
            FindGeneration(1),
            vec![std::env::temp_dir().join("find-content-readers")],
        );
        "*.txt".clone_into(&mut request.masks);
        request.limits.max_results = max_results;
        request.content = Some(FindContentQuery {
            text: "needle".into(),
            case_sensitive: true,
            whole_words: false,
            regex: false,
            legacy_code_page: None,
        });
        request
    }

    fn search(
        service: &Service,
        request: &FindRequest,
        cancel: &Cancellation,
    ) -> (FindSummary, Vec<Arc<FindResult>>) {
        let mut results = Vec::new();
        let summary = find_worker::search_with_location(
            service,
            None,
            request,
            cancel,
            &mut |update| {
                if let FindUpdate::Batch(batch) = update {
                    results.extend(batch.iter().cloned());
                }
                true
            },
            &find_worker::CurrentDirectory::default(),
            SystemTime::now(),
        );
        (summary, results)
    }

    fn name(result: &FindResult) -> String {
        result
            .entry
            .path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn files_read_out_of_order_settle_in_traversal_order() {
        let service = Service {
            gate: None,
            calls: Arc::default(),
        };
        let (summary, results) = search(&service, &request(1000), &Cancellation::default());
        let expected: Vec<String> = (0..FILES)
            .filter(|&index| holds_needle(index) && !fails(index))
            .map(|index| format!("file {index:02}.txt"))
            .collect();
        assert_eq!(
            results.iter().map(|r| name(r)).collect::<Vec<_>>(),
            expected
        );
        let ids: Vec<u64> = results.iter().map(|result| result.id.0).collect();
        assert_eq!(ids, (1..=expected.len() as u64).collect::<Vec<_>>());
        let failures: Vec<String> = summary
            .diagnostics
            .iter()
            .map(|error| {
                error
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(
            failures,
            ["file 07.txt", "unlisted", "file 31.txt"],
            "failures in traversal order"
        );
        assert_eq!(summary.progress.files, FILES as u64);
        let read: u64 = (0..FILES)
            .filter(|&index| !fails(index))
            .map(|index| if holds_needle(index) { 14 } else { 11 })
            .sum();
        assert_eq!(summary.progress.content_bytes, read);
        assert_eq!(summary.completion, FindCompletion::Incomplete);
    }

    #[test]
    fn the_result_limit_keeps_the_first_matches_in_traversal_order() {
        let service = Service {
            gate: None,
            calls: Arc::default(),
        };
        let (summary, results) = search(&service, &request(4), &Cancellation::default());
        assert_eq!(
            results.iter().map(|r| name(r)).collect::<Vec<_>>(),
            ["file 00.txt", "file 03.txt", "file 06.txt", "file 09.txt"]
        );
        assert!(summary.reached_budgets.contains(&FindBudget::Results));
        assert_eq!(
            summary.diagnostics.len(),
            1,
            "only the failure before the limit: {:?}",
            summary.diagnostics
        );
    }

    #[test]
    fn a_cancelled_search_ends_while_reads_are_blocked() {
        let gate = Arc::new(AtomicBool::new(false));
        let service = Service {
            gate: Some(gate.clone()),
            calls: Arc::default(),
        };
        let cancel = Cancellation::default();
        let canceller = {
            let cancel = cancel.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                cancel.cancel();
            })
        };
        let started = Instant::now();
        let (summary, results) = search(&service, &request(1000), &cancel);
        canceller.join().unwrap();
        assert_eq!(summary.completion, FindCompletion::Cancelled);
        assert!(results.is_empty());
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "ended after {:?}",
            started.elapsed()
        );
        assert!(!gate.load(Ordering::SeqCst));
    }

    #[test]
    fn each_file_is_opened_for_content_once_and_only_a_match_is_revalidated_by_path() {
        let service = Service {
            gate: None,
            calls: Arc::default(),
        };
        let (_, results) = search(&service, &request(1000), &Cancellation::default());
        let read = |matching: bool| {
            (0..FILES)
                .filter(|&index| holds_needle(index) == matching && !fails(index))
                .collect::<Vec<_>>()
        };
        assert_eq!(results.len(), read(true).len());
        assert_eq!(
            service.calls.pinned_for_content.load(Ordering::SeqCst),
            FILES
        );
        let sorted = |calls: &Mutex<Vec<usize>>| {
            let mut calls = calls.lock().unwrap().clone();
            calls.sort_unstable();
            calls
        };
        assert_eq!(
            sorted(&service.calls.revalidated),
            read(true),
            "each match once, by its path"
        );
        assert_eq!(
            sorted(&service.calls.verified),
            read(false),
            "each other file read in full, through its handle"
        );
    }
}

/// Find on storage that reads alone (a rotational disk here) takes its share of the
/// process-wide disk gate (Options › General › Disk I/O concurrency): it waits while other
/// disk work holds a slot, finishes once that work leaves, and a search cancelled while
/// it waits ends at once.
#[test]
fn a_search_on_storage_that_reads_alone_waits_for_other_disk_work() {
    use midnight_work_budget::Admission;
    use std::{sync::mpsc, time::Duration};
    struct Rotational(LocalFileSystem);
    impl FindService for Rotational {
        fn open_find_source(
            &self,
            path: &Path,
            cancel: &Cancellation,
        ) -> Result<Box<dyn FindSource>, FsError> {
            self.0.open_find_source(path, cancel)
        }
        fn storage(&self, _: &Path) -> Option<StorageKind> {
            Some(StorageKind::Rotational)
        }
    }
    let temporary = tempfile::tempdir().unwrap();
    let folder = temporary.path().join("folder");
    fs::create_dir(&folder).unwrap();
    for index in 0..20 {
        let text = if index % 2 == 0 { "a needle" } else { "hay" };
        fs::write(folder.join(format!("{index:02}.txt")), text).unwrap();
    }
    let mut query = request(vec![temporary.path().to_owned()]);
    query.content = Some(FindContentQuery {
        text: "needle".into(),
        case_sensitive: false,
        whole_words: false,
        regex: false,
        legacy_code_page: None,
    });
    let query = Arc::new(query);
    let gate = midnight_work_budget::shared_io();
    let start = |cancel: Cancellation| {
        let query = Arc::clone(&query);
        let (done, finished) = mpsc::channel();
        std::thread::spawn(move || {
            let mut results = Vec::new();
            let summary = worker_search(
                &Rotational(LocalFileSystem::new(None)),
                &query,
                &cancel,
                &mut |update| {
                    if let FindUpdate::Batch(batch) = update {
                        results.extend(batch.iter().cloned());
                    }
                    true
                },
            );
            done.send((summary, results)).unwrap();
        });
        finished
    };

    // Other disk work holds a slot: the search reads nothing until it leaves.
    let other = gate.acquire(Admission::Shared, || false).unwrap();
    let finished = start(Cancellation::default());
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        finished.try_recv().is_err(),
        "the search waited for the slot"
    );
    drop(other);
    let (summary, results) = finished.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(summary.completion, FindCompletion::Completed);
    assert_eq!(results.len(), 10);

    // Cancelled while it waits: it ends without waiting for the slot.
    let other = gate.acquire(Admission::Shared, || false).unwrap();
    let cancel = Cancellation::default();
    let finished = start(cancel.clone());
    std::thread::sleep(Duration::from_millis(100));
    cancel.cancel();
    let (summary, _) = finished.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(summary.completion, FindCompletion::Cancelled);
    drop(other);
}
