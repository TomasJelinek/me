//! Measurement, not a check: Find by name only over a large native tree, end to end
//! through the engine's search worker (walk, match, revalidation and result batches
//! collected as the session state collects them for the UI). Run in a release build,
//! serially: `cargo test --release -p midnight-engine --lib find_name_speed -- --ignored
//! --nocapture --test-threads 1`.
//!
//! The tree is generated once below `MIDNIGHT_FIND_BENCH_ROOT` (else the workspace's
//! `_build/find-name-bench`): 20 × 10 × 100 folders (20,220 folders) holding 200,000
//! empty files whose names mix lengths (1 to 12 words), scripts (Latin, accented
//! Latin, Cyrillic, Greek, CJK) and case; about one name in 40 holds "report" in some
//! case, one in 200 "budget". The generator is deterministic, so every run and every
//! machine searches the same names. `MIDNIGHT_MEASURE_RUNS` (default 5) searches of each
//! kind run one after another; each prints its time, then the median.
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
const LEAVES: usize = 100;
const FILES: usize = 10;
const WORDS: [&str; 24] = [
    "alpha",
    "draft",
    "notes",
    "Résumé",
    "zpráva",
    "отчёт",
    "Πρόχειρο",
    "会議",
    "資料",
    "final",
    "v2",
    "copy",
    "scan",
    "Übersicht",
    "naïve",
    "summary",
    "archive",
    "2026-11",
    "photo",
    "data",
    "invoice",
    "ñandú",
    "minutes",
    "backup",
];
const REPORTS: [&str; 4] = ["report", "Report", "REPORT", "quarterly-report"];
const EXTENSIONS: [&str; 8] = ["pdf", "docx", "txt", "jpg", "xlsx", "md", "rs", "log"];

fn root() -> PathBuf {
    std::env::var_os("MIDNIGHT_FIND_BENCH_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            // The workspace root is two levels above this crate's manifest.
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(2)
                .unwrap_or(Path::new("."))
                .join("_build")
                .join("find-name-bench")
        })
}

fn runs() -> usize {
    std::env::var("MIDNIGHT_MEASURE_RUNS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(5)
}

/// A small deterministic generator (SplitMix64), so the tree never depends on a seed
/// source or a crate.
struct Names(u64);
impl Names {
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
    fn name(&mut self, index: usize) -> String {
        let words = 1 + self.below(12);
        let mut name = String::new();
        for word in 0..words {
            if word > 0 {
                name.push(if self.below(3) == 0 { '_' } else { ' ' });
            }
            name.push_str(WORDS[self.below(WORDS.len())]);
        }
        if self.below(40) == 0 {
            let at = self.below(3);
            let report = REPORTS[self.below(REPORTS.len())];
            name = match at {
                0 => format!("{report} {name}"),
                1 => format!("{name}-{report}"),
                _ => format!("{name}{report}"),
            };
        }
        if self.below(200) == 0 {
            name.push_str(" Budget");
        }
        // Distinct names within a folder.
        format!(
            "{name} {index:03}.{}",
            EXTENSIONS[self.below(EXTENSIONS.len())]
        )
    }
}

fn tree() -> PathBuf {
    let tree = root().join("tree");
    let marker = tree.join("complete");
    if marker.exists() {
        return tree;
    }
    let started = Instant::now();
    // Generate the plan on one thread (deterministic), create it on several.
    let mut names = Names(0x4D49_444E_4947_4854);
    let mut folders = Vec::new();
    for top in 0..TOP {
        let top_name = format!("area {top:02} {}", WORDS[top % WORDS.len()]);
        for middle in 0..MIDDLE {
            let middle_name = format!("module {middle:02} {}", WORDS[(top + middle) % WORDS.len()]);
            for leaf in 0..LEAVES {
                let directory = tree.join(&top_name).join(&middle_name).join(format!(
                    "{leaf:03} {}",
                    WORDS[(top * 7 + middle * 3 + leaf) % WORDS.len()]
                ));
                let files: Vec<String> = (0..FILES).map(|index| names.name(index)).collect();
                folders.push((directory, files));
            }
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
                    for file in files {
                        fs::File::create(directory.join(file)).unwrap();
                    }
                }
            });
        }
    });
    fs::write(&marker, b"").unwrap();
    eprintln!(
        "find name bench: created {} folders of {FILES} files in {:.1} s",
        folders.len(),
        started.elapsed().as_secs_f64()
    );
    tree
}

/// One search as the engine runs it: the results arrive in batches and are retained
/// as the session state retains them for the UI.
fn search(tree: &Path, masks: &str) -> (f64, Vec<Arc<FindResult>>, FindProgress) {
    let service = LocalFileSystem::new(None);
    let mut request = FindRequest::new(FindSessionId(1), FindGeneration(1), vec![tree.into()]);
    masks.clone_into(&mut request.masks);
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
    assert!(
        matches!(summary.completion, FindCompletion::Completed),
        "{:?} {:?}",
        summary.completion,
        summary.diagnostics.first()
    );
    (seconds, results, summary.progress)
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// The results' paths in the order found, hashed: equal before and after a change of
/// the walk when the order rules hold.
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
fn find_name_speed() {
    let tree = tree();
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
    for (label, limit, masks) in [
        ("mask *report*", "*report*"),
        ("plain word budget", "budget"),
        ("no match *absent*", "*absent*"),
        ("extension *.pdf", "*.pdf"),
    ]
    .into_iter()
    .flat_map(|(label, masks)| limits.iter().map(move |&limit| (label, limit, masks)))
    {
        midnight_work_budget::shared_io()
            .set_limit(limit)
            .expect("a limit from 1 to 32");
        let label = format!("{label}, limit {limit}");
        let mut times = Vec::new();
        let mut first = None;
        for run in 0..runs() {
            let (seconds, results, progress) = search(&tree, masks);
            let print = fingerprint(&results);
            assert_eq!(*first.get_or_insert(print), print, "{label}: same results");
            eprintln!(
                "find {label} run {}: {:.1} ms, {} results ({print:016x}), {} examined, {} folders",
                run + 1,
                seconds * 1000.0,
                results.len(),
                progress.examined,
                progress.directories,
            );
            times.push(seconds);
        }
        eprintln!("find {label} median: {:.1} ms", median(times) * 1000.0);
    }
}
