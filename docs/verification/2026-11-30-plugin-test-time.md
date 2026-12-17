# Plugin and SDK test time — 2026-11-30

## Scope

Every Rust test that the Linux validation runs outside the root workspace was timed per
test for the first time: the public API/SDK workspaces and the independent plugin
workspaces under `plugins/`, the scope that the
[28 November pass](2026-11-28-test-speed-pass.md) and the
[30 November survey](2026-11-30-test-time-survey.md) left out. The root workspace's own
tests are covered by those records. The build-script tests, the image decoder's native
helper tests and the acceptance suite were not timed here.

## Method

A full `bash scripts/validate.sh` (all 40 steps passed) built every test executable. Its
log names, per step, each executable that `cargo test` ran (`Running … (path)`). Each was
then run again once, one after another, from its package folder and with the step's own
environment (the bundled FFmpeg's library path for the video thumbnailer, one test
thread and the generated fixtures for the archive plugin, `GIO_USE_VFS=local` for the
network plugin; the archive fixtures test with `--ignored`, as validation runs it), with
libtest's JSON output and `-Z unstable-options --report-time` (`RUSTC_BOOTSTRAP=1` for the
test process only). A test's time is libtest's `exec_time`; an executable's is its wall
time. The script is this record's own, not a repository tool.

Linux 7.0.0-44-generic, Intel Core Ultra 9 285K (24 cores), NVMe; debug test profiles as
validation builds them.

## Results

170 executables, 1,318 tests, none failed. Their wall times add up to 17.2 s:

| Validation step | Executables | Tests | Wall (s) |
| --- | ---: | ---: | ---: |
| sdk-api | 17 | 82 | 0.07 |
| sdk-protocols | 30 | 163 | 0.11 |
| viewer-basic | 5 | 46 | 0.22 |
| viewer-source | 21 | 200 | 0.76 |
| viewer-markdown | 16 | 118 | 2.80 |
| viewer-image (image decoder and image viewer) | 12 | 73 | 10.17 |
| viewer-pdf | 4 | 9 | 0.02 |
| thumbnail-image | 6 | 24 | 0.05 |
| thumbnail-video (bundled and system FFmpeg builds) | 10 | 123 | 0.70 |
| html-viewer | 4 | 73 | 0.01 |
| archive | 16 | 101 | 1.84 |
| filesystem-api | 16 | 116 | 0.07 |
| filesystem-native | 7 | 126 | 0.14 |
| filesystem-network | 6 | 64 | 0.23 |

The slowest tests:

| Test | Time (s) |
| --- | ---: |
| image-decoder `limits::originals_up_to_256_mib_of_rgba_decode_and_larger_ones_are_refused` | 4.18 |
| image-decoder `svg_safety::repeated_attribute_data_is_bounded` | 3.52 |
| image-decoder `svg::references::tests::style_rule_matching_is_bounded_while_walking` | 2.22 |
| image-decoder `svg::tests::large_realistic_documents_stay_far_below_every_bound` | 2.20 |
| markdown `search_scan::find_previous_from_checkpoints_matches_a_scan_from_the_start` | 1.78 |
| archive `many_members::archives_with_more_than_8_mib_of_names_list_completely` | 0.80 |
| archive `many_members::archives_of_more_than_100000_members_list_completely` | 0.67 |

## Change: the image decoder's tests use the image viewer's development profile

The image decoder (`plugins/image-decoder`) is its own workspace without a profile, so
its tests ran the image codecs and the SVG renderer (`image`, `resvg` and their
dependencies) unoptimized: the first four tests above decode an 8000 × 8000 PNG, read a 96 MiB JPEG
and walk large SVG documents to prove the decoder's bounds. The image viewer, which
builds the same decoder, already sets `opt-level = 2` for its own code and 3 for every
dependency in development builds (its `Cargo.toml`), for the same reason. The decoder's
workspace now does the same. Debug assertions and overflow checks stay on, and no test
of the decoder measures time: each checks dimensions, byte limits, error texts or work
counters, so an optimized build proves exactly what an unoptimized one did.

| Image decoder executable | Tests | Before (s) | After (s) |
| --- | ---: | ---: | ---: |
| library | 22 | 2.23 | 0.36 |
| `limits` | 3 | 4.18 | 0.74 |
| `svg_safety` | 17 | 3.54 | 0.37 |
| `svg_features` | 7 | 0.10 | 0.02 |
| `avif` | 3 | 0.03 | 0.00 |
| **Total** | 52 | **10.09** | **1.49** |

(After: the sum of the tests' `exec_time`.) Rebuilding the decoder's tests with the new
profile took 14.6 s once, in validation's target folder. All 52 tests pass.

## Not changed

- The markdown search test (1.78 s) scans a long document from the start to compare
  every checkpointed backward search with it; the archive tests list archives of more
  than 100,000 members and 8 MiB of names. Both are what they prove and take well under
  2 s.
- Everything else takes under 0.6 s per test.
