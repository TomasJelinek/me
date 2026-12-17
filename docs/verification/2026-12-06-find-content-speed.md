# Find in Files content speed — 6 December 2026

Find with a content query now reads files on several threads and matches literal text
with the standard library's substring search. This record gives the measurements
before and after the change; the design is in [Find](../developer/find.md). It
follows the [Find speed record of 2 December](2026-12-02-find-speed.md), whose content
search was unchanged by that work.

## What changed

- **Content readers** (`crates/midnight-engine/src/find_content_readers.rs`). The
  files whose content a native search reads are opened, read, matched and, when they
  match, revalidated on up to eight scoped threads (one per processor; none on a single
  processor), each with its own compiled query and buffers and at most four queued
  files. The traversal goes on meanwhile, and the outcomes settle on the search thread
  in traversal order, so results, their ids, the result limit, failures and budgets are
  those of one thread reading each file in turn. Reading many small files is dominated
  by opening each one (and by endpoint protection scanning it), which overlaps well.
- **One content budget for all readers** (`ContentBudget` in `find_content.rs`): a
  reader takes a chunk's bytes from the shared counter before reading and gives back
  what the read did not use, so concurrent readers never exceed the total; archive
  members and duplicate comparison charge the same counter.
- **Substring search** (`find_text_matcher.rs`). Without whole words, the text is
  case-folded (ASCII in reused storage) and searched with `str::contains`, which
  compares many bytes at once; the end of each chunk is carried so a match across
  chunks is found. The byte-at-a-time KMP automaton remains for whole words.
- **One copy less in the UTF-8 decoder** (`find_text_decoder.rs`): valid text goes from
  the read buffer straight to the decoded text; only a scalar split by a read is
  completed in a 4-byte buffer.
- **One settle step** (`settle` in `find_worker.rs`) for a file after its content check,
  used by the readers and by the search thread, and one `Work::content_verdict` for
  native files and archive members, where each had its own copy.

## Method

- Machine: Windows 11, 20 logical processors, NTFS on a local SSD, endpoint protection
  active; toolchain 1.99.1, release profile. Nothing else was building or testing.
- End to end: `midnight-engine` `src/hot_path_measure_tests.rs`,
  `find_by_name_and_content` (the production search over the native provider), five
  searches of each kind per process run, `MIDNIGHT_MEASURE_RUNS=5`; command and
  variables in the
  [manual measurements table](../developer/test-execution.md#manual-measurements-probes-and-traces).
  The fixture is that of 2 December: 20,000 files of 1–8 KiB in 200 folders (about
  90 MiB), every hundredth file containing "needle".
- Matcher alone: the integration test `content_matcher_throughput_probe` (ignored),
  three 32 MiB generated texts per case through `PreparedContent::matches`.
- "Before" is `9600d7b3`; "after" is that commit with this change. The two builds ran
  alternately, twice each; the tables give each run's median.

## Results

| Search | Results | Before, medians of 2 runs | After, medians of 2 runs | Change |
| --- | ---: | ---: | ---: | --- |
| Content "needle", case-insensitive | 200 | 5,599 ms, 5,070 ms | 1,211 ms, 1,094 ms | 4.6× faster |
| Name `*.rs` | 4,000 | 264 ms, 319 ms | 236 ms, 186 ms | name path unchanged; within run-to-run spread |
| Name `*.*` | 20,221 | 1,172 ms, 1,094 ms | 1,360 ms, 910 ms | name path unchanged; within run-to-run spread |
| Name `*absent*` | 0 | 29.7 ms, 30.8 ms | 40.5 ms, 25.5 ms | name path unchanged; within run-to-run spread |
| Name `*042*` | 200 | 38.2 ms, 72.6 ms | 51.5 ms, 42.4 ms | name path unchanged; within run-to-run spread |

| Matcher alone (96 MiB) | Before | After | Change |
| --- | ---: | ---: | --- |
| Case-sensitive | 140 ms, 151 ms (about 0.65 GB/s) | 42 ms, 43 ms (about 2.3 GB/s) | 3.4× faster |
| Case-insensitive | 151 ms, 157 ms | 45 ms, 41 ms | 3.6× faster |

- The content search reads the same 200 results and examines the same 20,221 entries
  before and after (`expected` in the harness).
- Before, the content search took 2.7 s on 2 December and 5.1–5.6 s here, on a fuller
  disk with more endpoint-protection activity; after, it takes about a fifth of the
  same day's time. The per-file open and read, not the matching, set its speed: the
  matcher's share of the old 5.3 s was about 0.15 s.
- Name searches do not read content and take the code path of 2 December; the spread
  between runs is that of directory enumeration on this machine.

## Tests

- New: `find_backend::content_readers` (files whose reads finish in reverse order
  publish in traversal order with ids 1…n, failures in traversal order, the content
  byte count; the result limit keeps the first matches; a search cancelled while reads
  are blocked ends at once), `matcher::tests::a_match_split_across_chunks_of_any_size_is_found`
  (every split of a text, with and without case, a fold that grows `ß` to `ss`) and
  `a_reset_forgets_the_previous_file`.
- `find_current_directory::current_directory_tracks_parent_during_blocked_content_read`
  holds: while the search waits for a file, the scanning line shows that file's folder.
- `cargo test -p midnight-engine --lib --test integration -- find`: 22 and 138 passed
  (three runs); the workspace gates are in the
  [full review record](2026-12-06-full-review.md#validation).
