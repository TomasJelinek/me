# Engine review: tree, watch and drag and drop — 2026-11-30

## Scope

A time-boxed (about 45 minutes) review of the parts of `crates/midnight-engine` that the
[2026-11-30 engine review](2026-11-30-review-engine.md) did not cover: the tree
controller and its model worker, the watch supervisor and drag and drop. It looked for
stale generations, lost or duplicated updates, leaked watches or work, refresh storms,
lock ordering, locks held across blocking I/O, backpressure and shutdown races. It is a
partial review: what was read is listed below, and nothing beyond it is claimed.

## Coverage

Read fully: `watch.rs` (flat targets, prepared folders, fences, `serve`, `send_hint`,
`probe`), `watch/supervisor.rs`, `watch/tree.rs` (tree scope control, batch
registration, the due-target heap, `step`), `tree_controller/mailbox.rs`,
`tree_controller/worker.rs`, `tree_sizes.rs`, `drag_drop.rs` and `drag_drop_actor.rs`.

Read in part: `tree_actor.rs` (`apply`, `apply_completion`), `tree_refresh.rs`
(`apply_refresh` guards), `tree_recursive.rs` (`apply_recursive` guards) and the UI's
size acknowledgement (`crates/midnight-ui/src/presenter/tree_sizes.rs`).

Checked without a finding:

- Lock ordering. The watch control and the flat listing record are never held
  together; drag and drop nests only state, then pending (in `shutdown`), and targets,
  then snapshots or pending (in `Sink::try_accept`), never the reverse.
- No lock is held across blocking I/O: watch probes, native registrations and
  subscription releases run unlocked; `send_hint` and the tree `step` use `try_send`
  under the control lock.
- Backpressure: every worker-side send is `try_send` with a 10 ms park that rechecks
  stop or supersession; the tree mailbox holds at most 8 commands, coalesces
  viewports and keeps one size-acknowledgement slot.
- Generations: branch, maintenance and recursive completions check the session stamp
  (and the branch version) before they apply, so an old generation's completion
  cannot change a new session; a pane runs one branch job at a time.
- Wakeups: the watch worker's `woken` flag keeps a wake that a native registration's
  park would take; the drag actor takes its signal before each session wait.

## Findings

| Severity | Area | Finding | State |
| --- | --- | --- | --- |
| Low | Tree folder sizes | When a tree session ended (`Worker::end_session`: a failed apply, publication or seeded selection), the pane's folder-size state was kept. A queued scan still started at the next tick, and a running one kept reading, for a session nothing could show; with a map pending, `busy()` stayed true and the model worker woke every 250 ms until the next navigation. | Fixed |
| Low | Tree folder sizes | `Worker::construct` installed a new session without resetting the size cache when an Enable with a relisted root replaced a live session of the same navigation. Row identities are per session, so sizes cached for the old rows were kept for, shown on and used to sort rows of the new one that reuse their identities. | Fixed |

## Fix and evidence

`tree_controller/worker.rs`, `end_session`: the size state is reset with the session
(`State::reset` cancels the running scan, drops queued ones and the cache, and clears
the pending map).

Test `an_ended_session_leaves_no_folder_size_work_behind`
(`tree_controller/worker_refresh_tests.rs`): queues a size scan, fails the session, ticks
once and requires `sizes.busy()` to be false. Linux, `TMPDIR` set to a private folder under `/tmp`:

- Before (the reset removed): `cargo test -p midnight-engine --locked --lib
  an_ended_session` — 1 failed (`worker_refresh_tests.rs:976`, "no scan starts for an
  ended session, and nothing keeps the worker on a timer").
- After: 1 passed.

`tree_controller/worker.rs`, `construct`: the size state is reset before a new session
is installed.

Test `a_replacing_session_starts_without_the_old_rows_folder_sizes` (same file): caches
a size for the old session's row, replaces the session through `construct` with a
relisted root, checks that the new session reuses that row identity, and requires an
empty size map. The outbox is drained by a task and `construct` runs under a 5-second
hang guard: without the fix, construction also emits a size summary, which a one-slot
outbox nobody reads would block forever (an earlier draft of this test hung that way).
`TMPDIR=<worktree>/_build/tmp`:

- Before (the reset removed): 1 failed in 0.01 s (`worker_refresh_tests.rs:1041`, "no
  size cached for the old session's rows reaches the new one").
- After: 1 passed; the test binary reports 0.00 s.

No speed claim is made, so nothing was measured.

## Validation

Linux, `umask 022`:

- `cargo fmt --all -- --check`: clean.
- `cargo clippy -p midnight-engine --all-targets --locked -- -D warnings`: clean.
- `cargo test -p midnight-engine --locked --no-fail-fast` with
  `TMPDIR=<worktree>/_build/tmp` (ext4): library 2,092 passed, 0 failed, 44 ignored;
  integration 439 passed, 0 failed, 12 ignored. This run preceded the `construct`
  fix; after it, `timeout 300 cargo test -p midnight-engine --lib --locked --
  tree_controller tree_sizes`: 21 passed, 0 failed, in 0.06 s.

The same run with `TMPDIR` set to a private folder under `/tmp` failed 113 library and 2 integration tests,
none of them in the reviewed modules. `/tmp` on this machine is tmpfs. 102 of those
failures report "identity-conditional replacement is unsupported" from copy, move and
replacement fixtures, so they come from the environment, not from this change. On
tmpfs, that set of engine tests cannot run.
