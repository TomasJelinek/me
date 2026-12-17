# Engine review: copy, archives and comparison — 2026-11-30

## Scope

A time-boxed (about 45 minutes) review of the parts of `crates/midnight-engine` that the
[engine review of the same day](2026-11-30-review-engine.md) did not cover: the copy and
move workers, the engine's archive handling and directory comparison. It is a partial
review: what was read is listed below, and nothing beyond it is claimed.

## Coverage

Read and checked by the reviewer, with the findings below: `comparison.rs` (the
controller and its answers), `comparison/walk.rs` (grouping and comparing the children
of compared folders, the listers), the scan's cache updates in
`archive_sizes/worker.rs` and the traversal of `archive_sizes/scan.rs`.

Read by two read-only review assistants, whose candidate findings were then checked
against the sources and, where kept, proved by a failing test; without a finding:
`comparison/compute.rs`, `comparison/rules.rs`,
`comparison/contents.rs` (the reader pool: its lock is held only around a bounded
receive, never across I/O), `archives.rs` and `archives/{native,navigation,ownership,
timestamps,unlock}.rs` (a nested archive holds its parent mount; reservations and
native slots are released on every error path), `archive_sizes/{cache,published}.rs`,
`archive_selection.rs`, `archive_shared.rs` and `archive_transfer.rs` (discovery counts
files only; each member is checked for identity and staleness).

Read in part, without a finding: `copy_worker.rs` (the job's fields and drop order,
`steps`, `step`, `store_progress` and its lock order, `advance`, decisions, folder
completion and root completion).

Not read: `move_worker.rs`, `tree_copy.rs`, `copy_input.rs`, `file_targets.rs`,
`operation_worker.rs` and the copy helpers beyond those named above.

## Findings

| Severity | Area | Finding | State |
| --- | --- | --- | --- |
| High | Compare directories | A panel refresh or navigation that came before the comparison task took a request (`Controller::invalidate` took the request from the intent) left that request without an answer: the task found no request and waited for the next one. The UI waited for ever, with "Comparing subfolders…" shown and refreshes blocked — the 0.5.1 hang, through a window the earlier fix did not close. | Fixed |
| Medium | Compare directories, Include subfolders | Inside compared folders a folder link or a mounted volume was grouped as a file: opposite a folder of its name it gave two "only in this panel" marks instead of differing by kind, and Ignore folders did not leave it out, so a masked name still selected its folder. The panels' own folder links were already grouped as folders. | Fixed |
| Low | Archive folder sizes | Sizing an archive folder replaced the exact, finished size of a subfolder sized before with a provisional zero while the scan passed through it, and a cancel there left the subfolder unfinished, although the mount had not changed. | Fixed |

Seen and not changed:

- `archive_selection.rs`: a Toggle, Range or Mask edit of an archive selection clones
  the selected set and recounts its totals over every entry; `remove` is already
  incremental. Not measured, so not changed.
- `archive_transfer.rs`: a folder more than 256 levels deep ends the count of an
  archive copy (the totals become approximate) where the copy refuses only that member.
- `comparison/walk.rs`: through the transfer lister, a child that vanishes between the
  folder's enumeration and its metadata read makes the whole folder pair unverified,
  not only that child's counterpart. The result is honest (**?** with an error), so it
  was left for a separate change.

## Fixes and evidence

- `comparison.rs`: `invalidate` keeps the request and marks it invalidated; the task
  answers an invalidated request with the "Compare again" explanation without
  comparing, and remembers the newest request it ended so that later panel changes do
  not answer it twice. Test `comparison::tests::a_request_invalidated_before_it_starts_is_answered_once`.
- `comparison/walk.rs`: `Child::Link` says whether the link is a folder (a folder link,
  or a mount boundary from either lister); such a link is grouped and ignored as a
  folder. Test `comparison::deep_tests::a_mount_point_opposite_a_folder_inside_differs_by_kind_and_is_an_ignored_folder`
  (the in-memory search service gained a mount-boundary node).
- `archive_sizes/worker.rs`: an unfinished size does not replace a finished, error-free
  one in the cache; a finished size always does. Test
  `archive_sizes::tests::sizing_a_parent_keeps_the_exact_size_of_a_finished_subfolder`
  (the fixture mount can hold the listing of one folder).

Each test was run against the sources without its fix (Linux, `TMPDIR` on disk):

- `comparison::tests::a_request_invalidated_before_it_starts_is_answered_once` failed:
  `the invalidated request is answered: Elapsed(())`.
- `comparison::deep_tests::a_mount_point_opposite_a_folder_inside_differs_by_kind_and_is_an_ignored_folder`
  failed at its first mark assertion.
- `archive_sizes::tests::sizing_a_parent_keeps_the_exact_size_of_a_finished_subfolder`
  failed: folder 6 was `bytes: 0, finished: false` instead of `bytes: 11, finished: true`.

With the fixes, all three pass.

## Validation

Linux, `TMPDIR` a short path on disk, `umask 022`:

- `cargo fmt --all -- --check`: clean.
- `cargo clippy -p midnight-engine --all-targets --locked -- -D warnings`: clean.
- `cargo test -p midnight-engine --locked --no-fail-fast`: library 2,094 passed, 0
  failed, 44 ignored; integration 439 passed, 0 failed, 12 ignored.

No event or type that `midnight-ui` consumes changed, so its tests were not run.
