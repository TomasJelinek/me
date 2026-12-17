# Find under the Disk I/O concurrency limit — 10 December 2026

Find, Compare directories and the folder tree's all-levels expansion now take slots of
the process-wide disk gate, the **Disk I/O concurrency** of Options › General
([user guide](../disk-operations.md), [contract](../developer/disk-operations.md)).
Before, Find started up to eight folder listers and eight content readers whatever the
setting, the comparison three content readers, and the tree's expansion took no slot.
This record gives Find's speed at each limit on a local SSD, measured to decide whether
the Automatic limit (4) should change. It stays 4: the owner kept it after these
measurements.

## Method

- Machine: Windows 11, 20 logical processors, NTFS on a local SSD (classified
  `LocalSsd`, so the searches read `Shared`), endpoint protection active; toolchain
  1.99.1, release profile. Other agents were building and testing on the host
  throughout.
- Harnesses: `midnight-engine` `src/find_content_speed_measure_tests.rs` (Containing text
  over 20,000 mixed text and binary files, about 560 MiB, and a name search `*.rs` over
  them) and `src/find_name_speed_measure_tests.rs` (names only, 200,000 empty files in
  20,221 folders), each with `MIDNIGHT_DISK_IO_LIMITS` setting the shared gate's limit
  before each search. Warm cache: the files were read before.
- With limit *n* on SSD a search starts *n* listers and *n* content readers (at most one
  per processor); on other storage it starts one of each and each read runs alone.

## Results: a sweep, three runs per limit (median)

| Search | 1 | 2 | 4 | 8 | 16 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Content `needle`, ignore case | 4,578 ms | 1,829 ms | 970 ms | 643 ms | 614 ms |
| Content `needle`, match case | 4,292 ms | 2,222 ms | 1,460 ms | 1,047 ms | 1,100 ms |
| Content `absent phrase` (no match) | 4,023 ms | 2,016 ms | 1,430 ms | 1,287 ms | 1,050 ms |
| Content regex `ne+dle` | 4,497 ms | see below | 1,795 ms | 1,287 ms | 1,134 ms |
| Name `*.rs` (content tree) | 776 ms | 753 ms | 644 ms | 610 ms | 643 ms |
| Name `*report*` (name tree) | 3,347 ms | 1,206 ms | 946 ms | 1,008 ms | 1,037 ms |
| Name `budget` | 1,766 ms | 1,076 ms | 858 ms | 927 ms | 896 ms |
| Name `*absent*` (no match) | 1,600 ms | 1,620 ms | 723 ms | 843 ms | 878 ms |
| Name `*.pdf` | 3,716 ms | 1,900 ms | 1,552 ms | 1,859 ms | 1,686 ms |

The regex search at limit 2 had a median of 75 s in the sweep (at least two of its three
runs stalled). Fourteen further runs at limits 1 and 2, in the same order, took 2.2 to
4.8 s, and the stall was not seen again; its cause is not known (the host was busy).

## Results: limits 4 and 8 alternated, three rounds of two runs (median per round)

| Search | Limit 4 | Limit 8 |
| --- | --- | --- |
| Content `needle`, ignore case | 1,237 / 1,034 / 1,023 ms | 752 / 753 / 734 ms |
| Content `absent phrase` | 1,008 / 1,014 / 1,004 ms | 767 / 750 / 760 ms |
| Name `*report*` | 875 / 998 / 1,370 ms | 953 / 1,895 / 1,253 ms |
| Name `*.pdf` | 1,923 / 1,507 / 1,603 ms | 1,792 / 1,750 / 1,743 ms |

- Content searches: 8 was 1.3 to 1.4 times faster than 4 in every round; 16 added little.
  Before this change a search used eight readers on this machine whatever the setting,
  so at the default limit a content search on a local SSD is now that much slower; a
  higher Manual limit restores it.
- Name searches: 4 and 8 differ by no more than the host's noise.
- Every run of a search found the same results in the same order (the harness hashes
  each result's id and path in arrival order).

## Tests

- `midnight-engine` `tests/find_backend.rs`
  `a_search_on_storage_that_reads_alone_waits_for_other_disk_work`, `comparison`
  `deep_tests.rs` `subfolders_and_contents_wait_for_other_disk_work_on_storage_that_reads_alone`
  and `providers` `native_tests.rs`
  `native_mounts_classify_their_storage_once_for_the_disk_gate`; with the Find, tree and
  comparison suites (engine library filters `comparison::`, `providers::`, `find`,
  `tree`: 256 and 410 passed; integration `find`: 151, `tree`/`compar`: 67;
  `midnight-platform-windows` `find`: 9), all passing on Windows.
