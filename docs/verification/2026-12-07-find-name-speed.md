# Find by name speed — 7 December 2026

Find by name now lists folders on several threads ahead of the search, checks a Windows
folder's path once per batch of entries instead of before and after, and has the listing
threads open and revalidate the files whose names match. This record gives the
measurements before and after the change; the design is in [Find](../developer/find.md).
It follows the [Find speed record of 2 December](2026-12-02-find-speed.md), which made a
name search cost about a folder read plus one open per result, and the
[content speed record](2026-12-06-find-content-speed.md).

## What changed

- **Folder read-ahead** (`crates/midnight-engine/src/find_listings.rs`). Up to eight
  lister threads (one per processor, none on a single processor or without Subfolders)
  read folders' children in batches of at most 64 and hand each child to the search as
  soon as it is read. The search still walks one folder after another, depth first, in
  each folder's own listing order. The folder it is in goes to an idle lister first, and
  when every lister is busy the search reads it itself, one child at a time as before.
  The subfolders it has read are offered to the listers in the order the search will
  reach them (the deepest first), at most 32 at once. At most 512 children (with their
  open handles) and 8 MiB of their paths are held ahead of the search.
- **The listers check files for the search** (`file_check` in `find_worker.rs`). Without a
  content query, a lister also makes the search's own checks of each file it reads: the
  opening that Modified within or a metadata expression needs, then the revalidation of a
  match that is not an archive searched inside. The search uses those outcomes in its
  order and publishes each result when it reaches it, as before. A content search reads
  its matches on the content readers, as before.
- **One path check per batch on Windows** (`crates/midnight-platform-windows/src/find.rs`).
  A folder's path binding was checked before each batch of directory records and once
  more after the last: three full-path opens for a folder of one batch. It is now checked
  after each batch that read entries, before any of them is handed out: once for such a
  folder. The folder was opened relative to its checked parent (or by its path, as a
  starting folder), so an empty folder and the end of a listing need no check of their own.

Unchanged: the results, their ids and order, counts, the Find Log's messages and their
order, the limits and budgets, Stop (results found before it are kept and sorted),
the scanning line, Search inside archives, and the content search.

## Method

- Machine: Windows 11, 20 logical processors, NTFS on a local SSD, endpoint protection
  active; toolchain 1.99.1, release profile. Other agents were building and testing on
  the host throughout, so single runs varied by up to three times; the two builds
  therefore ran **alternately**, one search of each kind per process, seven rounds, and
  the table gives each build's median.
- Harness: `midnight-engine` `src/find_name_speed_measure_tests.rs`, `find_name_speed`: the
  production search over the native provider (`find_worker::search_with_location`, the
  function the engine's Find actor runs), with every result batch collected as the
  session state collects it for the window. Command and variables are in the
  [manual measurements table](../developer/test-execution.md#manual-measurements-probes-and-traces).
- Fixture: generated once under the worktree's `_build/find-name-bench`: 20 × 10 × 100
  folders (20,221 with the root) holding 200,000 empty files, 220,221 examined entries.
  Names have 1 to 12 words from Latin, accented Latin, Cyrillic, Greek and CJK words,
  mixed case and eight extensions; about one name in 40 holds "report" in some case and
  one in 200 "Budget". The generator is deterministic.
- Searches (Masks mode, the default case-insensitive matching): `*report*`, the plain
  word `budget` (searched as `*budget*`), `*absent*` (no match) and `*.pdf`.
- "Before" is `19914ed5` with the harness; "after" is this change.

## Results on Windows

| Search | Results | Before, median (range) | After, median (range) | Change |
| --- | ---: | ---: | ---: | --- |
| `*report*` | 4,981 | 2,272 ms (2,081–7,435) | 952 ms (753–1,274) | 2.4× faster |
| `budget` | 1,017 | 1,889 ms (1,802–2,116) | 767 ms (665–1,000) | 2.5× faster |
| `*absent*` (no match) | 0 | 1,854 ms (1,783–2,244) | 690 ms (648–1,025) | 2.7× faster |
| `*.pdf` | 25,213 | 3,670 ms (3,301–8,215) | 1,576 ms (1,133–1,880) | 2.3× faster |

- Every run of both builds found the same results in the same order with the same ids
  (the harness hashes each result's id and path in arrival order) and examined the same
  220,221 entries.
- Before, a search cost about 80 µs per folder (beside its own open, three full-path
  opens to check its binding, each with two handle snapshots) and about 1.3 µs per file.
  After, a folder costs its open, one such check and its listing, made on the listers
  while the search goes on.
- An earlier build of this change, in which the content readers rather than the listers
  revalidated the matches, measured 889, 769, 739 and 1,274 ms against 4,191, 2,476, 2,047
  and 3,904 ms in a busier hour. It held back the results found before a listing that
  stalls (see Tests) and was not kept.

## Linux (WSL)

Ubuntu 24.04 under WSL 2 on the same machine, ext4, the same harness and fixture, five
alternating rounds:

| Search | Before, median | After, median |
| --- | ---: | ---: |
| `budget` | 958 ms | 972 ms |
| `*absent*` (no match) | 880 ms | 821 ms |
| `*.pdf` | 885 ms | 966 ms |

The results are the same before and after; the time is too. A Linux folder costs little
(the listing is served from the kernel's caches), and the Linux provider opens every
child it lists (two `openat2` and two `fstat` calls, and a `close`, per entry), so the
search there is bound by per-entry descriptor work, much of it on the search thread and
on the process's shared descriptor table, not by folders. Describing a Linux file by its
directory record and opening it only when needed, as Windows does since 2 December, is
what would speed it up; it is not part of this change.

## Tests

- New: `find_read_ahead::folders_read_ahead_hand_the_walk_their_children_in_order` (a
  synthetic tree of 1,111 folders and 26,938 matching files, 94 folders whose listing
  fails part-way: the results and the Find Log's failures in exactly the order of a walk
  that lists each folder itself, ids 1…n, at most 700 sources open at once, every source
  closed at the end; three runs) and `stop_ends_a_walk_with_folders_read_ahead` (Stop
  after 100 results with slow folders: the results before Stop, in order, promptly, every
  source closed).
- Changed: `find_backend::partial_batches_follow_the_progress_cadence_while_traversal_continues`
  now uses 200 files: a due progress sample still publishes the matches found so far
  before the folder's second batch of 64 is read, and without a due sample the results
  arrive as full batches of 64 and the rest after the last child. The provider's calls
  no longer alternate one by one with the samples, since a lister reads ahead.
- `find_sort_after_stop` (a listing that stalls after 63 children until Stop) holds: the
  63 matches are published and sorted after Stop. It failed with a first version that
  read a batch of children before handing over the first, which is why children are now
  handed over one by one as they are read.
- Windows: `cargo test -p midnight-engine --lib find` 22 passed;
  `cargo test -p midnight-engine --test integration find` 149 passed (four runs);
  `cargo test -p midnight-platform-windows --test find` 8 passed. Linux (WSL): 22 and 138
  passed. `cargo fmt --all -- --check` and `cargo clippy -p midnight-engine -p
  midnight-platform-windows --all-targets -- -D warnings` (and `-p midnight-engine` on
  Linux) are clean.
