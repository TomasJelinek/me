# Test time survey — 2026-11-30

## Scope

Every Windows test of the root workspace's 70 test executables was timed once at
`5b570b84` (main after the 0.6.7 release), to see whether the changes since the
[28 November pass](2026-11-28-test-speed-pass.md) made any test slower. No test was
changed. The build-script tests, the plugin workspaces and the acceptance suite were not
timed.

## Method

`cargo test --workspace --no-run` (debug test profile), then each executable alone, one
after another, from its package directory, with libtest's JSON output and
`-Z unstable-options --report-time` (`RUSTC_BOOTSTRAP=1` for the test process only), under
the desktop lease. Unlike 28 November: one round, no listing runs before it (so an
executable's wall time includes the first start of a just-built file, which Microsoft
Defender scans), and no `HOST_TEST_INSTALL_ROOT`. A test's time is libtest's `exec_time`.
The script is this survey's own, not a repository tool.

Windows 11, i7-13800H (20 logical CPUs), Defender real-time protection on; a shared
machine.

## Results

- 9,614 tests ran; every executable passed except `midnight-plugin-host`'s library, whose
  57 installation tests need a private installation root
  ([test execution](../developer/test-execution.md#private-installation-root)). With one,
  all 145 of its tests passed (0.36 s).
- The executables' wall times added up to 360 s. They are not comparable with 28 November's
  97.8 s (median of three rounds after listing runs): here each includes the first start
  of its executable. `midnight-explorer`'s `windows_batch` took 20.5 s for its one test, the
  first start of the application executable after the build (18.2 s on 28 November, then
  0.3 s).
- The slowest tests are the same as on 28 November, and none is slower beyond the
  machine's spread:

| Test | 28 Nov, after (s) | 30 Nov (s) |
| --- | ---: | ---: |
| viewer-engine `long_rows::rows_of_8000_bytes_fill_the_window_at_rest::source` | 14.24 | 12.03 |
| viewer-engine `long_rows::rows_of_8000_bytes_fill_the_window_at_rest::text` | 14.14 | 12.00 |
| viewer-engine `long_rows::rows_of_8000_bytes_keep_every_gesture_s_travel::source` | 12.43 | 10.55 |
| viewer-engine `long_rows::rows_of_8000_bytes_keep_every_gesture_s_travel::text` | 12.23 | 10.31 |
| engine `root_bound_tests::a_panel_selection_of_more_native_roots_is_refused_before_any_root_is_prepared` | 9.36 | 9.64 |
| ui integration `native_operation_layout_preserves_long_unicode_content_and_action_bounds` | 8.93 | 6.22 |
| engine `checksum::manifest::tests::exports_of_any_size_are_encoded_and_read_back` | 5.81 | 6.71 |
| viewer-engine `document_band_tests::a_fast_drag_publishes_the_cameras_it_passes` | 7.24 | 5.33 |
| engine `streamed::a_streamed_move_across_volumes_removes_each_source_only_after_its_verified_copy` | 6.22 | 5.93 |

The long-row viewer tests became about 15 % faster with the viewer worker's hot-path
changes (`72960a71`). The tests added since 28 November (Rename and Delete with root
permission, the Linux launcher entry, the archive copy-out and size snapshot, the updater's
incomplete rollback, Find feed sizes) each take well under a second.
