# Test time survey — 2026-12-04

## Scope

Every Windows test of the root workspace's 71 test executables was timed once at
`3a488aff`, after the review work since the [30 November survey](2026-11-30-test-time-survey.md)
(199 commits), to find tests that became slow and tests that no longer pass. The
build-script tests, the plugin workspaces and the acceptance suite were not timed;
ignored tests were not run.

## Method

As on 30 November: `cargo test --workspace --locked --no-run` with the CI gates' feature
selection (`scripts/ci-workspace-tests.py`), then each executable alone, one after another,
from its package directory, with libtest's JSON output and
`-Z unstable-options --report-time` (`RUSTC_BOOTSTRAP=1` for the test process only). A
test's time is libtest's `exec_time`; an executable's wall time includes its first start
after the build, which Microsoft Defender scans. Two differences:

- The build had no debug information (`CARGO_PROFILE_DEV_DEBUG=0`,
  `CARGO_PROFILE_TEST_DEBUG=0`), as CI builds its tests, so that it fitted on the drive.
- `HOST_TEST_INSTALL_ROOT` named a [private installation root](../developer/test-execution.md#private-installation-root),
  so `midnight-plugin-host`'s installation tests ran too.

Windows 11, i7-13800H (20 logical CPUs), Defender real-time protection on; a shared
machine. The build took 425 s.

## Results

- 9,887 tests ran (9,614 on 30 November); 9,886 passed.
- The one failure was a stale test:
  - `native_job_windows::outcome_view::notes_are_counted_and_only_copy_details_lists_them`
    expected a Copy that ended with notes and a skip to keep its automatic window.
  - Since `ba99b6ec` (job windows: warnings alone show no summary at the end) that window
    closes, as documented. That commit ran the rule's unit tests, not this integration
    test.
  - The test now opens the window from Jobs, which keeps it, and first checks that the
    same outcome closes a window that opened by itself.
  - After the change all 50 `native_job_windows` tests pass, and so does the whole
    `midnight-ui` integration executable (1,310 tests).
- `midnight-plugin-host`'s library passed all 147 tests.
- The executables' wall times add up to 350.5 s (360 s on 30 November). Inside them the
  tests' own times add up to 903.7 s, because libtest runs them in parallel.
- 197 tests take a second or more.
- `midnight-explorer`'s `windows_batch` took 20.0 s for its one test (20.5 s on
  30 November): the first start of the application executable after the build.
- The slowest tests of 30 November are the same or faster:

| Test | 30 Nov (s) | 4 Dec (s) |
| --- | ---: | ---: |
| viewer-engine `long_rows::rows_of_8000_bytes_fill_the_window_at_rest::source` | 12.03 | 4.99 |
| viewer-engine `long_rows::rows_of_8000_bytes_fill_the_window_at_rest::text` | 12.00 | 5.06 |
| viewer-engine `long_rows::rows_of_8000_bytes_keep_every_gesture_s_travel::source` | 10.55 | 4.07 |
| viewer-engine `long_rows::rows_of_8000_bytes_keep_every_gesture_s_travel::text` | 10.31 | 4.03 |
| engine `root_bound_tests::a_panel_selection_of_more_native_roots_is_refused_before_any_root_is_prepared` | 9.64 | 10.56 |
| ui integration `native_operation_layout_preserves_long_unicode_content_and_action_bounds` | 6.22 | 0.63 |
| engine `checksum::manifest::tests::exports_of_any_size_are_encoded_and_read_back` | 6.71 | 7.37 |
| viewer-engine `document_band_tests::a_fast_drag_publishes_the_cameras_it_passes` | 5.33 | 2.50 |
| engine `streamed::a_streamed_move_across_volumes_removes_each_source_only_after_its_verified_copy` | 5.93 | 2.33 |

The large drops have two possible causes that this run does not separate:

- The code changed: the viewer worker in `c142b81b`, the operation dialog's layout in
  `9f83616f`.
- The build had no debug information.

The two engine tests within 10 % of 30 November stay as the
[28 November pass](2026-11-28-test-speed-pass.md) left them. Their sizes are what they
prove: more roots than a copy takes, and manifests of every size class.

Three tests added since 30 November take a second or more:

| Test | Time (s) |
| --- | ---: |
| engine `providers::archive::tests::a_folder_of_360000_files_probes_and_lists_its_folders_within_the_ledger` | 2.14 |
| compare-ui integration `find::find_keys_search_both_files_center_hits_clear_stale_results_and_close_with_the_cross` | 1.90 |
| compare-engine `capture_tests::identity_lifecycle::a_recovery_waiting_for_io_admission_tells_the_window_and_takes_a_replacement` | 1.02 |

The first needs its 360,000 entries to exceed the ledger it bounds. The other two drive a
real window and an admission wait. None was shortened.

## Obsolete code

Every function, type, constant, static and trait in the non-test sources of `crates/`,
`plugins/` and the API workspaces was checked for a name that appears nowhere else in the
Rust, Slint, Python, PowerShell, shell or TOML sources. The check excluded tests, items
under `#[cfg(test)]` and methods of trait implementations. It found:

- The callbacks of the HTML viewer's CEF handlers, which the browser calls through
  wrapper traits.
- `PROGRESS_SOURCE_SYNTAX` in `midnight-plugin-api`, a published ABI constant.

Both stay. Every example program is named by a document or script. Every `#[ignore]`
gives its reason, and no source holds a `TODO` or `FIXME`. The two `pending` acceptance
helpers, which have no caller now, are the documented PENDING status of the acceptance
reports ([journeys](../developer/acceptance/journeys.md)), so they also stay.
