# Test time survey — 2026-12-06

## Scope

Every Windows test of the root workspace's 71 test executables was timed once at
`7e78bfc3` (main after the 0.7.6 release and the 0.7.7 version), after the
[6 December full review](2026-12-06-full-review.md) and the
[faster Find in Files](2026-12-06-find-content-speed.md), which came after the
[5 December survey](2026-12-05-test-time-survey.md). The plugin and API workspaces were
read from the same day's full validation (their code has not changed since). Ignored
tests and the acceptance suite were not run; the script tests were not timed again.

## Method

- **Rust:** as on 5 December: `cargo test --workspace --locked --no-run` with the CI
  gates' feature selection (`scripts/ci-workspace-tests.py`), without debug information,
  then each executable alone, one after another, from its package directory, with
  libtest's JSON output and `--report-time`, and with `HOST_TEST_INSTALL_ROOT` naming a
  private installation root made from validation's packages. A test's time is libtest's
  `exec_time`; inside an executable, tests run in parallel and slow each other down.
- **Plugin and API workspaces:** the per-executable times of the full validation of
  6 December (`scripts/validate.ps1`), whose logs give each test executable's
  `finished in` time.
- Tests that stood out were then run alone, with the executable warm.

Windows 11, 20 logical processors, Defender real-time protection on, nothing else
building or testing.

## Results

- 10,281 tests in 71 executables: 10,032 passed, 247 ignored, 2 failed (below). The
  executables' wall times add up to 388.8 s (297.0 s in the quiet run of 5 December,
  386.1 s in its first run); inside them the tests' own times add up to 1,188 s (1,419 s);
  250 tests take a second or more (305).
- The slowest executables: the engine library 35.2 s (2,161 tests), the `midnight-ui`
  integration executable 34.9 s (1,324), `midnight-explorer`'s `windows_batch` 22.9 s
  (one test: the first start of the application executable after the build, which
  Defender scans), the `midnight-explorer` binary's tests 22.1 s (179) and the engine's
  integration executable 18.1 s (503).
- Plugin and API workspaces: no test executable takes 6 s. The slowest are the video
  thumbnailer's `media_foundation` (5.9 s, 12 tests that decode real media), the
  Markdown viewer's `search_scan` (3.3 s), the video thumbnailer's library (2.5 s) and the
  archive worker's `many_members` (2.3 s).

The slowest tests run alone:

| Test | In its executable (s) | Alone (s) |
| --- | ---: | ---: |
| engine `root_bound_tests::a_panel_selection_of_more_native_roots_is_refused_before_any_root_is_prepared` | 5.99 | 4.94, then 2.17–2.23 ([Changes](#changes)) |
| engine `streamed::a_streamed_selection_keeps_about_a_hundred_bytes_per_item_beside_its_paths` | 9.98 | 1.78 |
| engine `streamed::a_streamed_move_across_volumes_removes_each_source_only_after_its_verified_copy` | 7.46 | 1.24 |
| engine `tree_move::tree_move_root_feedback_waits_for_native_rename_and_skip_retains_later_root` | 8.70 | 0.19 |
| UI integration `busy_folder_native::a_folder_that_keeps_changing_is_relisted_at_a_bounded_rate_and_converges` | 6.35 | 3.96 |
| UI integration `filename_colors::default_palette_renders_every_category_with_contrast_in_every_theme_and_selection_state` | 5.09 | 2.41 |
| UI integration `themes::all_themes_are_selectable_and_keep_text_readable` | 4.26 | 2.29 |
| UI integration `mouse::actual_mouse_selection_and_activation_preserve_entry_identity` | 4.28 | 1.74 |
| UI integration `dialog_layout::dialogs_keep_actions_visible_in_all_themes_and_densities` | 3.77 | 1.61 |

Most of a long time inside an executable is waiting for the processor beside other tests.
Of those slow alone, the busy-folder test watches three seconds of changes to show that
a changing folder is relisted at most once a second, and the theme and colour tests
render every theme; each takes the time its check needs. The viewer engine's long-row
co-simulations (3–5 s each in their executable, six of them) were split per view and
given lower windows by earlier passes; shorter files would no longer hold the rows that
the faults needed. They were left as they are.

## Failures

- **`copy_operations::tests::scheduler::immediate_start::same_named_item_waits_alone_while_the_rest_of_the_copy_proceeds`**
  (engine library; TEST-07). The waiting copy's status, 0.8 s after it first showed
  "waiting for the same folders", had no wait reason, and its current item was the file
  it waited to write. Cause: a namespace change refused by granted peers waits for them
  and is revalidated at least once a second; the step loop cleared the wait reason before
  repeating the step, and set it again only when the repeat was refused, so for the
  repeat's disk-slot wait and probe the job read as running. Its "waiting for the same
  folders" could therefore go missing from a progress update about once a second, and a
  status read in that gap (more likely on a loaded machine) failed the test. A 2.5 s wait instead of 0.8 s
  passed 4 of 4 runs, so no repeat had gone ahead. Fixed ([Changes](#changes)).
- **`office_preview::tests::office_prepares_a_workbook_whose_change_time_alone_moved_after_capture`**
  (viewer engine library). Its last step rewrites the captured workbook with as many
  bytes and expects the preview to refuse it as changed; this time the preview read the
  new bytes and refused them as a damaged workbook. Under the viewers' revision policy
  (VIEW-05) a file whose length and LastWriteTime are unchanged counts as unchanged. The
  endpoint protection of this machine tags fresh files a second or two after they are
  written and restores their LastWriteTime afterwards (which is why only their change
  time moves); if it read the time just before the rewrite, the rewritten file keeps the
  old LastWriteTime. It did not recur in 200 runs alone and 300 runs beside three
  whole-library runs, so this is the likely cause, not an observed one. The test now
  tries the rewrite again only when the file's LastWriteTime was restored, and still
  fails at once when a rewrite with a new LastWriteTime is not refused.

## Changes

- **A refused namespace change keeps its wait reason while it repeats**
  (`copy_operations.rs`). The reason is cleared once a repeat goes through, not before
  each repeat; a disk-slot wait during a repeat that lasts long enough to be shown
  shows "waiting for disk capacity" and then the namespace reason again, which
  `ready_for_io` already restored. The engine library
  passed (2,119 tests), and the same-named test passed 40 runs, two at a time, beside two
  whole engine-library runs.
- **A panel selection of more items than one Copy takes is refused before its paths are
  built** (`copy_input.rs`). When the selection belongs to the captured view, each
  selected entry becomes exactly one path, so its count decides the
  `MAX_NATIVE_TRANSFER_ROOTS` refusal before a million paths are built, sorted and
  counted; the check after building the paths remains for any other selection. The
  root-bound test took 2.2 s alone instead of 4.9 s.
- **The Office rewrite check tells a restored LastWriteTime from a missed change**
  (`office_preview_tests.rs`), as described above; the viewer engine library passed
  (695 tests).

No test was removed and no check was loosened.
