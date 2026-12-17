# Main review on 13 December 2026

This record covers the working copy based on `16cc748d` on main. The application
is 0.8.4, unreleased. The initial review ran on Windows x64 and Ubuntu 24.04
x86-64 under WSL. Its counts combine the initial workspace runs with focused
reruns after fixes, using the last result for each test on each platform.
The follow-up Windows measurements are reported separately below. The screenshots
and performance runs preceded the switch to the public update repository in
`5358feb9`.

## Initial test coverage

| Platform | Rust passed | Rust ignored | Passed in changed files | Script checks passed | Script checks skipped |
| --- | ---: | ---: | ---: | ---: | ---: |
| Windows | 10,844 | 250 | 936 | 110 | 8 |
| Linux | 10,268 | 218 | 850 | 64 | 5 |

The review compared Rust test functions with main and the earlier v0.8.2
baseline using their syntax trees. Relative to main, 32 tests were added and 33 were modified.
All 138 directly added or modified tests in the wider comparison have
timings on at least one platform. Acceptance scenarios are counted separately.

The 112 affected Rust files also contain unchanged tests. There are 985
distinct package and test-name pairs in total, with timings for 984 across
both platforms. The one unchanged test without a timing exercises a shared
copy helper on FAT32 or exFAT. Both available Windows volumes were NTFS.
Cross-volume moves were checked separately. Ignored tests are opt-in checks,
and some apply only on one platform. Every skipped script check above passed
on the other platform.

Three opt-in Linux copy measurements ran in release mode with five repetitions
per workload. Small files took 239.7 s, large files 102.8 s and one large file
80.6 s. These are elapsed times for the complete benchmarks, including
setup and verification. The file counts, data sizes and repetitions were retained.

The Markdown backward-search test reuses its source across the same comparisons.
It took 9.57 s before the change and 5.53 s after it in two local test runs.
The shared alignment checks now register 10 times instead of 100. Their
combined time was 6.52 ms before and 0.50 ms after. For the 63 passing
UI tests common to the two serial runs, the sums were 6.22 s before
and 4.97 s after. The runs had different background loads. The totals are
observations and cannot isolate the effect of the changes.

## Windows and input

19 Windows acceptance scenarios passed on their most recent runs.
The initial software-rendered matrix captured 9,296 screenshots of 56 views
across 166 combinations of theme, density, font size and scale. The matrix
included 48 themes. Follow-up runs covered affected dialogs, Options, job
windows, comparisons, checksums, viewer controls and the thumbnail view.
The full matrix predates the final layout adjustments.

Geometry tests check a 16 px horizontal inset for single-field forms, aligned
right edges, the gap between actions, and clipping at 320 × 200 with desktop
and touch metrics. Separate checks cover keyboard focus after dismissing
errors, field traversal during sign-in, narrow headers, scroll thumbs and
large-font comparisons. The Help test measures the title in the active font. On Windows the
full heading fit even at the smallest size with the default font. The
software renderer cannot establish behavior on every monitor, input device
or native window manager.

The archive run skipped 11 fixture checks that require xz, zstd, zip or
7-Zip on Windows. The image thumbnailer and HTML viewer ran in a private
installation. The bundled Windows video package still needs its pinned
FFmpeg build. Audio buffer tests and viewer layout checks do not qualify
that package.

## Workload measurements

The Windows measurements below use optimized, isolated harnesses and medians
of seven samples after warm-up. The gate has four slots. Listing tests use
100,000 rows. The search harness uses 8,192 ASCII words. Integration tests
also check Unicode and page boundaries. Timings exclude compilation and
describe just the algorithms measured.

| Workload | Main | Updated | Time change |
| --- | ---: | ---: | ---: |
| Acquire and release, 1 thread | 61.590 ns | 29.930 ns | -51.4% |
| Acquire and release, 4 threads | 666.200 ns | 174.710 ns | -73.8% |
| Acquire and release, 8 threads | 1,888.160 ns | 735.910 ns | -61.0% |
| Adopt a new listing | 49.733 ms | 15.235 ms | -69.4% |
| Compare unchanged rows | 16.123 ms | 3.107 ms | -80.7% |
| Compare one metadata change | 14.113 ms | 3.657 ms | -74.1% |
| Remove the last row | 16.996 ms | 3.094 ms | -81.8% |
| Swap two distant rows | 14.640 ms | 5.004 ms | -65.8% |
| Remove a middle row | 21.252 ms | 5.569 ms | -73.8% |
| Insert a middle row | 17.736 ms | 3.761 ms | -78.8% |
| Rotate by nine positions | 19.535 ms | 8.599 ms | -56.0% |
| Reverse the listing and select a reset | 14.831 ms | 10.738 ms | -27.6% |
| Reverse whole word search, dense matches | 29.373 ms | 0.076 ms | -99.7% |
| Reverse whole word search, sparse matches | 0.042 ms | 0.039 ms | -6.1% |
| Refresh 32 moving thumbnail targets | 185.300 ns | 180.200 ns | -2.8% |
| Refresh 256 unchanged thumbnail targets | 9,066.300 ns | 227.200 ns | -97.5% |
| Refresh 256 moving thumbnail targets | 8,814.400 ns | 4,519.800 ns | -48.7% |
| Refill 9,600 stereo frames | 4,025.500 ns | 608.100 ns | -84.9% |

A counting allocator recorded 400,033 allocation or reallocation requests
and 21,230,604 requested bytes while adopting the 100,000 rows on main.
The revised algorithm made 33 requests for 7,471,056 bytes. Comparing an
unchanged listing went from two requests for 8,650,784 bytes to zero.
Swapping two distant rows went from four requests for 8,650,996 bytes
to one for 96 bytes. A small edit can use direct scans. For larger changes
the algorithm indexes the remaining rows by ID and checks paths before
matching a move. A full reversal went from 8,676,508 to 4,456,576 requested
bytes. These cumulative amounts measure allocator traffic. Peak memory
and process size were outside this measurement.

In separate one-second samples the paused audio feeder went from 66 timer
expirations to zero. During playback both versions recorded 67 expirations.

A separate Windows test changed a directory of 5,800 files for eight seconds.
The writer completed 1,653 steps during a background build. Across 433 frames
the panel showed no loading indicator and kept its cursor row. Eight listings
ran during the write period. The file names converged 517 ms after the writer
stopped. This single debug run exercises the local filesystem only.

## Windows follow-up

The follow-up recorded individual times for 59 added and 50 modified Rust
tests relative to main. All 182 tests added or changed across the comparisons
with main and 0.8.2 have a timing on at least one platform. Unchanged results
from the initial pass are included. The focused Windows workspace rerun
passed 314 tests with six opt-in cases ignored. The seven affected plugins
passed 299 tests with 13 ignored. Separate release runs passed 37 engine
checks and 39 viewer capture checks. The sets overlap.

The full screenshot sweep again covered 9,296 images. The final targeted
run covered 482 dialog and panel captures, 46 job and decision captures,
20 viewer and comparison captures and 14 sign-in captures. The built-in
Properties dialog keeps the path in the scrolling text. Compact copy
errors leave the action buttons visible below the reason. The private
installation passed filesystem startup and software-rendered UI startup.

The comparison below starts from the working copy after the initial review.
Both builds used the same optimization level, 16 code generation units and
no link-time optimization. Values are medians of three runs per build. The
middle pair reversed the order. The results describe these workloads on
one Windows x64 machine.

| Workload | Before | After |
| --- | ---: | ---: |
| Match `*.txt` against 600,000 names | 24.765 ms | 11.862 ms |
| Whole-word search in 32 MiB of UTF-8 logs | 170.0 ms | 73.2 ms |
| Decode and clip an 8 KiB ASCII text page | 166.7 µs | 43.6 µs |
| Decode a 65,180-byte Markdown document | 478 µs | 198 µs |
| Extract 4,000 deflated ZIP members of 512 bytes each | 18.81 ms | 5.10 ms |

Filename matches had the same counts before and after the changes. The
content search scanned a buffer without a match. The extraction check
compared every output byte. It used memory for input and output and
excluded opening the archive, worker communication and disk writes.

With the default SHA-256 verification and metadata preservation enabled,
the median time for 5,000 small files went from 14.845 to 14.549 s.
One 1 GiB file went from 10.718 to 10.355 s. The first baseline run for the
small files took 57.584 s during other activity on the machine. All three
pairs are included in each median. These differences are small relative to
the variation across runs.

Seven paired runs measured navigation setup separately from file I/O.
For 65,536 ordered files the native median went from 7.33 to 6.19 ms and
the archive median from 9.36 to 6.50 ms. With only one in sixteen entries
visible, the archive case took 0.88 ms before and 1.01 ms after. Reading
and verifying aligned 256 KiB ranges went from 46.3 to 33.7 µs. A 4 KiB
read at a 511-byte offset went from 8.9 to 10.1 µs.

A fixed debug host with the software renderer loaded each build of the
optimized viewer plugins. Two processes per build measured the first accepted
content frame for each file type. The median fell from 132.6 to 124.2 ms
for text, from 102.2 to 97.8 ms for source and from 93.5 to 85.7 ms for
Markdown. Across six repeated openings per type, text went from 72.3 to
75.6 ms, source from 79.5 to 78.9 ms and Markdown from 62.3 to 68.2 ms.
The small samples include host scheduling. They measure content acceptance,
before the frame is presented on the display.

A separate pixel comparison used nine paired runs. Rotating a 24-megapixel
image clockwise by 90 degrees took 53.29 ms before and 41.47 ms after, with
identical output. The Windows video check measured five new Media Foundation
processes per resolution. Median time to the first H.264 frame fell from
186.5 to 177.7 ms at 2160p and rose from 42.1 to 44.1 ms at 720p. Small
differences in these runs may reflect measurement noise.

## Other checks and limits

After integrating `5358feb9`, the Windows build passed 97 updater tests and
seven update-dialog tests. Four packaging test modules passed 97 tests, with
six symbolic-link cases and one Unix filename case skipped. The MSI tests ran
with normal Windows Installer access. Both startup checks passed again.

Both platforms passed the filesystem and software-rendered startup checks.
The Windows workspace passed Clippy with warnings denied. Formatting, source
size, documentation links and the public package versions were checked.
The viewer SDK candidate is 0.2.4. The older 0.2.3 archive remains available
for pinned clients. The viewer ABI remains 1.0.

This review did not publish packages, run every opt-in hardware and network
test, or repeat all CI packaging jobs. It does not certify every possible
thread interleaving or guarantee a release without defects.
