# Test time survey — 2026-12-05

## Scope

Every Windows test of the root workspace's 71 test executables, and every test of the
build and test scripts (`scripts/tests`), was timed once at `8d08ee9a`, after the 68
commits since the [4 December survey](2026-12-04-test-time-survey.md), to find tests
that became slow or no longer pass, and to make the slow ones faster without losing
coverage. Both were timed again at the end of the review
([below](#rerun-at-the-branch-head)). The plugin workspaces and the acceptance suite were
not timed; ignored tests were not run.

## Method

- **Rust:** as on 4 December: `cargo test --workspace --locked --no-run` with the CI
  gates' feature selection (`scripts/ci-workspace-tests.py`), without debug information,
  then each executable alone, one after another, from its package directory, with
  libtest's JSON output and `--report-time`. A test's time is libtest's `exec_time`; an
  executable's wall time includes its first start after the build, which Microsoft
  Defender scans. Unlike 4 December, `HOST_TEST_INSTALL_ROOT` was not set.
- **Scripts:** `python -B -m unittest discover -s scripts/tests` from the checkout's root,
  as CI runs it, with each test's time recorded by a result class around the same
  loader.

Windows 11, i7-13800H (20 logical CPUs), Defender real-time protection on. The machine
was shared: other builds of this review ran during both surveys, so the times are upper
bounds and differences under about a third are noise.

## Results: Rust tests

- 9,945 tests ran in 71 executables (9,887 on 4 December); 9,888 passed.
- The 57 failures were all in `midnight-plugin-host`'s library: its installation, trust
  and trusted-executable tests need a
  [private installation root](../developer/test-execution.md#private-installation-root),
  and this checkout lies on a secondary drive whose folders other accounts may change.
  With `HOST_TEST_INSTALL_ROOT` naming such a folder in the user profile, the whole
  library passed afterwards: 148 tests, 8 ignored. No test failed for another reason.
- The executables' wall times add up to 386.1 s (350.5 s on 4 December); inside them the
  tests' own times add up to 1,183 s, because libtest runs them in parallel. 259 tests
  take a second or more (197 on 4 December): 86 in the `midnight-ui` integration
  executable, 72 in the engine library and 24 in the viewer engine's.
- The slowest executables: `midnight-ui` integration 40.7 s (1,311 tests), the engine
  library 30.2 s (2,114), `midnight-explorer`'s `windows_batch` 21.5 s (one test: the
  first start of the application executable after the build), the Windows platform
  library 10.0 s (492).
- The slowest tests are those of earlier surveys, each kept for what its size proves:

| Test | 4 Dec (s) | 5 Dec (s) |
| --- | ---: | ---: |
| explorer `windows_batch::captured_batch_inherits_cwd_reports_both_streams_and_preserves_exit_code` | 20.0 | 20.3 |
| engine `root_bound_tests::a_panel_selection_of_more_native_roots_is_refused_before_any_root_is_prepared` | 10.56 | 11.65 |
| engine `checksum::manifest::tests::exports_of_any_size_are_encoded_and_read_back` | 7.37 | 11.40 |
| viewer-engine `long_rows::rows_of_8000_bytes_fill_the_window_at_rest::source` | 4.99 | 5.26 |
| viewer-engine `long_rows::rows_of_8000_bytes_fill_the_window_at_rest::text` | 5.06 | 5.17 |

  The engine tests need more roots than a copy takes and manifests of every size class
  ([28 November pass](2026-11-28-test-speed-pass.md)); the batch test's time is the
  executable's first scan. None was shortened.

## Results: script tests

- 616 tests ran in 658.5 s; 177 were skipped by their own conditions (tests of the Linux
  scripts, or of a tool this machine lacks), none failed. One loader error was an
  artifact of the timing runner (its import path lacked the checkout's root, so
  `test_validation_payload` did not import); the CI-style run imports it and passes.
- The slowest tests:

| Test | Time (s) |
| --- | ---: |
| `test_validate` `test_invalid_arguments_stop_before_any_build_tool` (Windows) | 40.6 |
| `test_html_viewer_build` `test_short_target_builds_from_the_verified_sdk_and_unchanged_inputs_keep_the_package` | 23.7 |
| `test_validate` `test_results_skips_strictness_and_the_private_installation` | 21.9 |
| `test_build_hooks` `test_arguments_from_another_directory_still_build_the_repository` | 19.4 |
| `test_build_hooks` `test_validation_runs_after_every_build_step_and_before_deployment` | 16.8 |
| `test_html_viewer_build` `test_packaged_cef_files_must_match_the_sdk_receipt` | 13.9 |
| `test_runtime_packages` `test_each_required_module_is_rejected_before_normal_deployment` | 12.8 |

  Each starts PowerShell or bash once per case, and the build tests run the real build
  scripts against fixture checkouts.

## Rerun at the branch head

The review's later fixes, up to `674e7f38`, added 54 tests. Every Windows test executable
ran twice more the same way, now with `HOST_TEST_INSTALL_ROOT` naming a private
installation root:

- **At `674e7f38`, while a Linux build and test run in WSL loaded the machine:** 9,999
  tests ran; 9,998 passed, the 57 plugin-host tests that failed above among them. The
  executables' wall times added up to 327.3 s and the tests' own times to 1,400 s.
  `copy_operations::tests::scheduler::immediate_start::same_named_item_waits_alone_while_the_rest_of_the_copy_proceeds`
  (engine library) failed once, and the runner kept only its name. It then passed 10
  runs alone, 12 runs of the whole engine library and 30 runs while other engine-library
  runs loaded the machine, so it is watched as
  [TEST-07](../implementation-backlog.md#platforms-ci-builds-and-tests): its assertions
  now print the job's progress (`393bb21e`), and the runner keeps a failing test's
  output.
- **At `393bb21e`, with nothing else running:** all 9,999 tests passed. The executables'
  wall times add up to 297.0 s (386.1 s above) and the tests' own times to 1,419 s
  (1,183 s); 305 tests take a second or more (259).

A test's time inside its executable depends on what runs beside it. In the quiet run, 66
tests took at least half as long again, and 0.5 s more, than above; the six that grew
most were timed alone, three runs each, and none is slower than before:

| Test | Above (s) | Head, in its executable (s) | Head, alone (s) |
| --- | ---: | ---: | ---: |
| UI integration `caption_glyphs::every_shown_character_has_a_glyph_in_the_application_font` | 1.55 | 10.53 | 0.70–1.14 |
| engine `checksum::format::tests::a_manifest_of_any_size_parses` | 7.15 | 11.91 | 2.99–5.14 |
| UI integration `busy_folder_native::a_folder_that_keeps_changing_is_relisted_at_a_bounded_rate_and_converges` | 4.79 | 7.56 | 4.10–4.35 |
| compare UI `wake_tests::worker_outputs_wake_the_window_and_an_idle_comparator_arms_no_timer` | 0.33 | 3.44 | 0.39–0.61 |
| engine `installation_notice::tests::copying_to_the_profile_asks_before_replacing_and_restarts_only_a_private_copy` | 0.15 | 2.12 | 0.08–0.11 |
| engine `installation_notice::tests::a_shared_installation_is_reported_until_its_notice_is_dismissed` | 0.09 | 1.96 | 0.04–0.06 |

Likewise the `midnight-ui` integration executable took 52.5 s in the quiet run (40.7 s
above) and 27 to 29 s run alone twice. The slowest tests are still those of the first
table: the engine's root bound 15.2 s and manifest exports 13.7 s, and the batch test
13.4 s.

Running the engine library three at a time, to reproduce the failure, showed two other
tests that a loaded machine could fail; `c67396e1` fixed both ([Changes](#changes)).

### Script tests at the branch head

637 tests ran in 267.3 s with nothing else running (658.5 s above, while builds shared
the machine); 177 were skipped, as above. They include the 22 tests of
`test_validation_payload` that the timing runner did not import above. `test_validate`'s
`test_invalid_arguments_stop_before_any_build_tool` took 1.3 s (40.6 s above, before
`51150f9b`). The slowest were `test_build_hooks`'
`test_validation_runs_after_every_build_step_and_before_deployment` (11.8 s),
`test_acceptance_windows`' `test_a_run_that_requires_a_lease_runs_only_under_it` (8.3 s)
and `test_build_hooks`' `test_arguments_from_another_directory_still_build_the_repository`
(7.9 s).

Two tests failed, because the shell that ran them set `CARGO_TARGET_DIR`: the Windows
native and network filesystem build tests'
`test_relative_paths_follow_the_powershell_location_not_the_process_directory`
(`2b711418`, [Changes](#changes)).

## Changes

- **Argument-error tests start their cases together** (`51150f9b`). The validation and
  acceptance scripts' argument tests ran one process per case, one after another. Each
  case still runs alone in its own process and keeps every check, but the cases start
  at once through `scripts/tests/concurrent_runs.py` (`run_all`, at most one worker per
  CPU), and the checks that no build tool ran and no run folder was made follow all of
  them. `test_validate` took 37 s instead of 99 s, and the acceptance argument test 2 s
  instead of 8 s, measured in one process against the previous code.
- **A flaky retry test is no longer timing-sensitive** (`cd708ad2`).
  `test_fresh_rename_retry`'s PowerShell case failed with "hold was not exercised" while
  the survey's build loaded the machine: its 150 ms hold of a fresh file could end
  before the rename's first attempt, which then needed no retry. The holds that a test
  counts retries against now start their clocks at the first failed attempt.

- **Two copy tests allow for the throughput sampler's cadence** (`c67396e1`). The
  sampler adds a chart point once a `CADENCE` (125 ms) has passed, and a running job
  publishes its progress every `CADENCE` until it ends.
  `readback_retry_starts_a_fresh_pass_without_replaying_the_verified_prefix` failed in
  one of nine engine-library runs started three at a time, because the event it read
  came before the chart's point; it now waits, up to 4 s and with the next read still
  held, for the event that shows the verified block's rate.
  `a_cancelled_selection_reaches_a_waiting_ui_after_a_few_events` failed once with 46
  events against its bound of 42, because a loaded machine took longer to end the job;
  its bound now adds one event for each `CADENCE` since the cancel. Both passed 5 runs
  alone and 12 runs beside three whole engine-library runs, which passed their 2,116
  tests each.
- **The Windows filesystem build tests ignore the caller's `CARGO_TARGET_DIR`**
  (`2b711418`). Their relative-path test runs the build scripts without `-AppDirectory`,
  so with `CARGO_TARGET_DIR` set they published their fixture packages (a 7-byte DLL and
  notices) into the caller's real build output, where they would replace an installed
  plugin, and then failed. Their setup now removes the variable, as the Linux tests'
  already did; with it naming an empty folder, the 22 tests run (the 8 Linux ones
  skipped) and pass, and the folder stays empty.
- **Two failures say what they saw** (`393bb21e`): the same-named wait test prints the
  job's progress, and the user command probe tests name the compiler they could not start
  (`RUSTC`, or `rustc` on `PATH`).

No test was removed. The cancelled-selection test's bound grows only by the progress the
job publishes while it ends, and still refuses one notice per copied root; no other check
was loosened.
