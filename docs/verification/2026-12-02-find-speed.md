# Find speed on Windows — 2 December 2026

Find by name on Windows no longer opens every file it examines. A file child is
described from its directory record and opened only when the search needs the object:
a match to revalidate and publish, content to read, a duplicate candidate to hash. This
record gives the measurements before and after the change; the design is in
[Find](../developer/find.md). It follows the Find rows of the
[hot path record of 28 November](2026-11-28-hot-path-performance.md#find-folder-sizes-checksums-and-copy-measured-not-changed),
which found that opening every examined child cost 27 µs per entry against 0.25 µs for
bare enumeration.

## Method

- Machine: Windows 11, 20 logical processors, NTFS on a local SSD, endpoint protection
  active; toolchain 1.99.1, release profile. Other agents shared the host.
- Harness: `midnight-engine` `src/hot_path_measure_tests.rs`, `find_by_name_and_content`
  (the production search over the native provider), with two new name searches: one
  that matches nothing (`*absent*`) and one that matches 200 files (`*042*`). Command
  and variables are in the
  [manual measurements table](../developer/test-execution.md#manual-measurements-probes-and-traces);
  here `MIDNIGHT_MEASURE_RUNS=5`, the fixture under the worktree's `_build`.
- Fixture: 20 folders of 10 subfolders of 100 files (20,000 files, 221 folders, 20,221
  examined entries), five extensions, about 90 MiB; every hundredth file contains
  "needle".
- "Before" is `068830a3`; "after" is that commit with this change. Each ran five times
  in a row; the tables give the median, with the range. The first run of each search
  is the one that reads the fixture's metadata cold.

## Results

| Search | Results | Before, median (range) | After, median (range) | Change |
| --- | ---: | ---: | ---: | --- |
| Name `*absent*` (no match) | 0 | 363 ms (360–367) | 26.8 ms (26.4–35.7) | 13.5× faster |
| Name `*042*` | 200 | 368 ms (362–370) | 33.6 ms (33.0–37.7) | 11× faster |
| Name `*.rs` | 4,000 | 443 ms (439–763) | 175 ms (174–237) | 2.5× faster |
| Name `*.*` (every entry) | 20,221 | 767 ms (755–773) | 799 ms (784–984) | unchanged (within 4%) |
| Content "needle" | 200 | 2,722 ms (2,586–2,800) | 2,784 ms (2,698–3,040) | unchanged |

- A name search now costs about what reading the directories costs, plus one open and
  revalidation per result: 1.3 µs per examined entry with no match, against 18 µs
  before.
- Where every file has to be opened (every entry a result, or content read from every
  file), the time is the per-file open and read as before; endpoint protection scanning
  each opened file is the likely main cost and is outside the application.
- The searches' results and counts are the same before and after (`expected` in the
  harness; 20,221 examined in every run).

## What the change keeps

- A file opened late is opened as before: relative to its pinned parent folder, without
  following a link. Its own facts then replace the record's and must still match the
  query (`find_worker` checks the query again against the opened file), and a file
  replaced by a folder, a link or an object on another volume since the folder was read
  is reported as changed, not published.
- Folders are still opened to be walked, so their identity checks and the link and
  mount-point policy are unchanged.
- Tests run with the change, all passing: `cargo test -p midnight-engine --lib find`
  (20), `cargo test -p midnight-platform-windows --test find` (8; the nested-capture
  test now pins the file before comparing it with an absolute reopen, since an
  unopened record has no identity yet) and `cargo test -p midnight-core --lib find`
  (8).
