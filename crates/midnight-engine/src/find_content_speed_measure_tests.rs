//! Measurement, not a check: Find with Containing text over a large native tree of
//! mixed files, end to end through the engine's search worker (walk, opening, reading,
//! decoding, matching, revalidation and the result batches). Run in a release build,
//! serially, on an otherwise idle machine: `cargo test --release -p midnight-engine
//! --lib find_content_speed -- --ignored --nocapture --test-threads 1`.
//!
//! The tree is generated once below `MIDNIGHT_FIND_BENCH_ROOT` (else the workspace's
//! `_build/find-content-bench`): 20 × 10 folders of 100 files (20,000 files, about
//! 560 MiB). Each file is drawn by a deterministic generator: 5 % empty, 45 % small
//! ASCII text (0.5–8 KiB), 20 % medium ASCII text (16–64 KiB), 0.25 % large ASCII text
//! (2–6 MiB), 10 % UTF-8 text with accented and Cyrillic words (1–32 KiB), 4.75 %
//! UTF-16 LE text with a BOM (1–16 KiB) and 15 % binary data (4–128 KiB). About one text
//! file in 50 holds "needle" in some case at its start, middle or end. Every run and
//! every machine searches the same bytes. `MIDNIGHT_MEASURE_RUNS` (default 5) searches
//! of each kind run one after another; each prints its time, then the median.
//! `MIDNIGHT_FIND_BENCH_ONLY` limits the run to the searches whose label contains it;
//! `MIDNIGHT_FIND_BENCH_TREE` searches that existing folder instead of the generated tree.
//! `MIDNIGHT_DISK_IO_LIMITS` (for example `1,2,4,8,16`) repeats every search with each
//! Disk I/O concurrency in turn; without it the searches run at the default.
use crate::find_worker::{CurrentDirectory, search_with_location};
use midnight_core::*;
use midnight_platform::LocalFileSystem;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Instant, SystemTime},
};

const TOP: usize = 20;
const MIDDLE: usize = 10;
const FILES: usize = 100;
const WORDS: [&str; 16] = [
    "alpha", "beta", "gamma", "delta", "return", "value", "struct", "impl", "let", "match",
    "error", "warning", "info", "request", "response", "handler",
];
const ACCENTED: [&str; 8] = [
    "příliš",
    "žluťoučký",
    "kůň",
    "úpěl",
    "ďábelské",
    "ódy",
    "отчёт",
    "Übersicht",
];
const NEEDLES: [&str; 3] = ["needle", "Needle", "NEEDLE"];

fn root() -> PathBuf {
    std::env::var_os("MIDNIGHT_FIND_BENCH_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(2)
                .unwrap_or(Path::new("."))
                .join("_build")
                .join("find-content-bench")
        })
}

fn runs() -> usize {
    std::env::var("MIDNIGHT_MEASURE_RUNS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(5)
}

/// A small deterministic generator (SplitMix64).
struct Generator(u64);
impl Generator {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }
    fn between(&mut self, low: usize, high: usize) -> usize {
        low + self.below(high - low + 1)
    }
    /// Lines of words until `length` bytes, with "needle" in about one file in 50.
    fn text(&mut self, length: usize, accented: bool) -> String {
        let mut text = String::with_capacity(length + 64);
        while text.len() < length {
            let word = if accented && self.below(3) == 0 {
                ACCENTED[self.below(ACCENTED.len())]
            } else {
                WORDS[self.below(WORDS.len())]
            };
            text.push_str(word);
            text.push_str(if self.below(8) == 0 { "\r\n" } else { " " });
        }
        if self.below(50) == 0 {
            let needle = NEEDLES[self.below(NEEDLES.len())];
            let at = match self.below(3) {
                0 => 0,
                1 => text.len() / 2,
                _ => text.len(),
            };
            let mut at = at;
            while !text.is_char_boundary(at) {
                at += 1;
            }
            text.insert_str(at, &format!(" {needle} "));
        }
        text
    }
    fn contents(&mut self) -> (&'static str, Vec<u8>) {
        let kind = self.below(2000);
        match kind {
            0..100 => ("txt", Vec::new()),
            100..1000 => {
                let length = self.between(512, 8 * 1024);
                ("rs", self.text(length, false).into_bytes())
            }
            1000..1400 => {
                let length = self.between(16 * 1024, 64 * 1024);
                ("log", self.text(length, false).into_bytes())
            }
            1400..1405 => {
                let length = self.between(2 * 1024 * 1024, 6 * 1024 * 1024);
                ("log", self.text(length, false).into_bytes())
            }
            1405..1605 => {
                let length = self.between(1024, 32 * 1024);
                ("md", self.text(length, true).into_bytes())
            }
            1605..1700 => {
                let length = self.between(1024, 16 * 1024);
                let text = self.text(length, true);
                let mut bytes = vec![0xff, 0xfe];
                bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
                ("txt", bytes)
            }
            _ => {
                let length = self.between(4 * 1024, 128 * 1024);
                let mut bytes = Vec::with_capacity(length + 8);
                while bytes.len() < length {
                    bytes.extend_from_slice(&self.next().to_le_bytes());
                }
                ("bin", bytes)
            }
        }
    }
}

fn tree() -> PathBuf {
    if let Some(tree) = std::env::var_os("MIDNIGHT_FIND_BENCH_TREE") {
        return tree.into();
    }
    let tree = root().join("tree");
    let marker = tree.join("complete");
    if marker.exists() {
        return tree;
    }
    let started = Instant::now();
    let mut generator = Generator(0x4649_4E44_5445_5854);
    let mut folders = Vec::new();
    let mut bytes = 0usize;
    for top in 0..TOP {
        for middle in 0..MIDDLE {
            let directory = tree
                .join(format!("area {top:02}"))
                .join(format!("module {middle:02}"));
            let files: Vec<(String, Vec<u8>)> = (0..FILES)
                .map(|index| {
                    let (extension, contents) = generator.contents();
                    bytes += contents.len();
                    (format!("file {index:03}.{extension}"), contents)
                })
                .collect();
            folders.push((directory, files));
        }
    }
    let folders = Arc::new(folders);
    let threads = 8;
    std::thread::scope(|scope| {
        for thread in 0..threads {
            let folders = Arc::clone(&folders);
            scope.spawn(move || {
                for (directory, files) in folders.iter().skip(thread).step_by(threads) {
                    fs::create_dir_all(directory).unwrap();
                    for (name, contents) in files {
                        fs::write(directory.join(name), contents).unwrap();
                    }
                }
            });
        }
    });
    fs::write(&marker, b"").unwrap();
    eprintln!(
        "find content bench: created {} files, {:.0} MiB, in {:.1} s",
        TOP * MIDDLE * FILES,
        bytes as f64 / (1024.0 * 1024.0),
        started.elapsed().as_secs_f64()
    );
    tree
}

/// One search as the engine runs it: the results arrive in batches and are retained
/// as the session state retains them for the UI.
fn search(
    tree: &Path,
    query: Option<FindContentQuery>,
) -> (f64, Vec<Arc<FindResult>>, FindProgress) {
    let service = LocalFileSystem::new(None);
    let mut request = FindRequest::new(FindSessionId(1), FindGeneration(1), vec![tree.into()]);
    // A name search matches the Rust files by name alone.
    if query.is_some() { "*" } else { "*.rs" }.clone_into(&mut request.masks);
    request.content = query;
    let mut results = Vec::new();
    let started = Instant::now();
    let summary = search_with_location(
        &service,
        Some(&service),
        &request,
        &Cancellation::default(),
        &mut |update| {
            if let FindUpdate::Batch(batch) = update {
                results.extend(batch.iter().cloned());
            }
            true
        },
        &CurrentDirectory::default(),
        SystemTime::now(),
    );
    let seconds = started.elapsed().as_secs_f64();
    // Binary files are searched in the legacy code page (0.8.1): no budget is reached.
    assert!(
        matches!(
            summary.completion,
            FindCompletion::Completed | FindCompletion::Incomplete
        ) && summary.reached_budgets.is_empty(),
        "{:?} {:?} {:?}",
        summary.completion,
        summary.reached_budgets,
        summary.diagnostics.first()
    );
    (seconds, results, summary.progress)
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// The results' paths in the order found, hashed.
fn fingerprint(results: &[Arc<FindResult>]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for result in results {
        result.id.0.hash(&mut hasher);
        result.entry.path.hash(&mut hasher);
    }
    hasher.finish()
}

#[test]
#[ignore = "measurement; run explicitly in a release build"]
fn find_content_speed() {
    let tree = tree();
    let only = std::env::var("MIDNIGHT_FIND_BENCH_ONLY").unwrap_or_default();
    let query = |text: &str, case_sensitive: bool, regex: bool| {
        Some(FindContentQuery {
            text: text.into(),
            case_sensitive,
            whole_words: false,
            regex,
            legacy_code_page: None,
        })
    };
    let limits: Vec<u8> = std::env::var("MIDNIGHT_DISK_IO_LIMITS")
        .map(|limits| {
            limits
                .split(',')
                .map(|limit| limit.trim().parse().expect("a limit from 1 to 32"))
                .collect()
        })
        .unwrap_or_else(|_| vec![midnight_work_budget::DEFAULT_IO_LIMIT]);
    eprintln!(
        "find bench: storage {:?}, {} processors",
        LocalFileSystem::new(None).storage_kind(&tree),
        std::thread::available_parallelism().map_or(1, usize::from)
    );
    for (label, limit, query) in [
        ("needle, ignore case", query("needle", false, false)),
        ("needle, match case", query("needle", true, false)),
        ("absent, ignore case", query("absent phrase", false, false)),
        ("regex ne+dle, ignore case", query("ne+dle", false, true)),
        ("name *.rs", None),
    ]
    .into_iter()
    .flat_map(|(label, query)| {
        limits
            .iter()
            .map(move |&limit| (label, limit, query.clone()))
    }) {
        if !label.contains(only.as_str()) {
            continue;
        }
        midnight_work_budget::shared_io()
            .set_limit(limit)
            .expect("a limit from 1 to 32");
        let label = format!("{label}, limit {limit}");
        let mut times = Vec::new();
        let mut first = None;
        for run in 0..runs() {
            let (seconds, results, progress) = search(&tree, query.clone());
            let print = fingerprint(&results);
            assert_eq!(*first.get_or_insert(print), print, "{label}: same results");
            eprintln!(
                "find {label} run {}: {:.1} ms, {} results ({print:016x}), {} files, {} errors, {:.0} MiB read",
                run + 1,
                seconds * 1000.0,
                results.len(),
                progress.files,
                progress.errors,
                progress.content_bytes as f64 / (1024.0 * 1024.0),
            );
            times.push(seconds);
        }
        eprintln!("find {label} median: {:.1} ms", median(times) * 1000.0);
    }
}
