# Engine review: copy and move workers — 2026-11-30

## Scope

A time-boxed (about 45 minutes) review of the copy and move workers of
`crates/midnight-engine` that the [copy, archive and comparison review of the same
day](2026-11-30-review-engine-copy-archive-compare.md) left unread. It looked for real
defects only: correctness (conflicts, Replace, Skip, Retry and Cancel leaving partial
state, verification, recovery stages, progress totals, links, metadata, error mapping),
threading safety, data structures unsuited to their access pattern and obsolete code. It
is a partial review: what was read is listed below, and nothing beyond it is claimed.

## Coverage

Read, without a finding unless one is listed below:

- `move_worker.rs`: preparation (`prepare_*`, `admit_root`, `validate_link_source`,
  `reject_nested_roots`), the `Captures` map, `MoveWork` admission of roots, children and
  directory links, the proof phases (`advance`, `validate`, `capture`, `finalize`),
  `remove_directory`, `remove_materialized_link`, `cleanup` and its drop order,
  `PendingRemoval` and the deferred rename confirmations.
- `move_retry.rs` (Retry only of a pre-removal failure with its proof complete; Skip
  restores the source before the next file), `move_native.rs` (every native outcome
  consumes the attempt; the authority is released before a committed failure is asked
  about).
- `tree_copy.rs`: capture, `prepare_with_links`, Move preparation, archive overlap, and
  every leased wrapper (`LeasedSource`, `LeasedMoveCapture`, `LeasedDirectoryLinkCapture`,
  `LeasedFinalizer`, `LeasedConfirmation`, `LeasedCleanup`). Each forwards every method of
  its trait, so no provider behavior falls back to a trait default.
- `copy_input.rs` (admission, root bounds, de-duplication, the captured intent and
  prepared-authority checks; the link and preserve options reach every job kind through
  `copy_preparation.rs`), `file_targets.rs`, `operation_worker.rs` (preparation, the
  create jobs, terminal states, the field drop order).
- `copy_work_budget.rs`, `copy_discovery.rs`, `copy_metadata_worker.rs`,
  `copy_preserve_worker.rs`, and in `copy_streamed_roots.rs` the identity pass, `scan`,
  `take_streamed_root` and `reject_pending_ancestors`.

Not read: `copy_link_worker.rs`, `copy_failures.rs`, `copy_job_construction.rs`, the rest
of `copy_streamed_roots.rs`, and the copy helpers named in the earlier record.

## Findings

| Severity | Area | Finding | State |
| --- | --- | --- | --- |
| Medium | Tree Move, links | F6 from the folder tree with **Copy the files links point to** (`FollowLinks`) failed before anything was moved, with "Following links is available only for Copy". The dialog offers that choice for Move and makes it the default for a removable drive, a network location or a destination that cannot store links, and a Move from a panel with it works: it copies what a link points to and removes only the link. `Sources::prepare_with_links` (`tree_copy.rs`) still refused it, a check from before Move supported `FollowLinks`. | Fixed |

Seen and not changed:

- `midnight-core/src/tree_copy.rs`: the doc comment of
  `CapturedTransferSources::prepare_with_links` still says "FollowLinks is available only
  for Copy". It is outside this review's files and should be updated by its owner.
- `move_worker.rs` `capture`: a `RecoveryRequired` outcome with several retained objects
  keeps only the last as the active recovery, so the residual report at cleanup names
  that one. Whether a provider returns more than one was not checked; not changed
  without a case.

## Fix and evidence

- `tree_copy.rs`: `prepare_with_links` no longer refuses `FollowLinks` for a Move; a Move
  with any explicit link policy prepares `MoveWithDirectoryLinks` entries, as with
  `Preserve`. Test
  `copy_operations::tests::tree_copy::linux::a_tree_move_that_follows_links_copies_the_target_and_removes_only_the_link`
  (new `tree_copy_linux_tests.rs`): a tree Move of a file link and a file with
  `FollowLinks` completes, the destination holds the link target's bytes as a regular
  file, the link and the file leave the source, and what the link pointed to stays.

Run against the sources without the fix (Linux, `TMPDIR` on disk), the test failed:
state `Failed` instead of `Completed`, with the error "tree transfer: Following links is
available only for Copy." With the fix it passes, in well under a second.

## Validation

Linux, `TMPDIR` on disk, `umask 022`:

- `cargo fmt --all -- --check`: clean.
- `cargo clippy -p midnight-engine --all-targets --locked -- -D warnings`: clean.
- `cargo test -p midnight-engine --locked --no-fail-fast`: library 2,097 passed, 0
  failed, 44 ignored; integration 439 passed, 0 failed, 12 ignored.

No event or type that `midnight-ui` consumes changed, so its tests were not run.

## Follow-up: remaining copy helpers and the capture recovery question

A second time-boxed pass (about 45 minutes) over what the review above left unread, with
the same aim: real defects only (link handling, failure classification and reporting,
job construction options, streamed roots, threading, locks and drop order, obsolete
code). No source changed.

### Coverage

Read, without a finding:

- `copy_link_worker.rs`: `validate_options`, `admit_roots`/`admit_root`, the `LinkCopy`
  phases (stage, sync, independent readback, stage revalidation, publication with and
  without a consented replacement), `validate_publication` (a replacement nobody chose,
  a published link that fails its check), `link_step` (conflict before staging, a
  changed replacement target asks again, every publication outcome counted once, notes
  only for a published link, stage cleanup after publication), `link_notes`,
  `relative_target_leaves`, `retain_link_recovery`, the bounded `Diagnostics` (omitted
  failures and recovery paths still counted) and the drop order (`LinkCopy` cleans its
  stage before its source; `EntryWork` drops `link` before `destination`; the job's
  `link_retirement` is its last field and the I/O permit is attached once, in
  `copy_ownership.rs`).
- `copy_failures.rs`: every `Context` (stage, Retry and Skip offered, the destination
  reported), Skip all scopes, a committed failure or warning recorded once and never
  retried, Cancel and version overflow, Retry of a failed child by the same route as its
  enumeration (prepared for Move in an ordinary Move folder, opened otherwise).
- `copy_job_construction.rs`: every constructor. The link policy, required modified time
  (`source_link_policy` turns links off with it) and verification reach each job kind;
  preserved times and attributes travel as `CopyInput::preserve` and are set for every
  kind in `copy_preparation.rs`; captured roots are checked for kind, duplicate originals
  and nesting before the job exists.
- `copy_streamed_roots.rs` beyond the earlier part: `Seen`, `open` with the ID-less pin,
  `identify`/`protect`, `identify_until`, `protects_all`, `start_streamed_discovery`,
  `scan_streamed`, `take_streamed_copy` (an item unreadable at first is protected once
  taken), `take_streamed_move`, `skip_streamed_root`, `identities_ready`.

### A capture that needs recovery names one retained object

The question left open above: `MoveWork::capture` (`move_worker.rs`) keeps only the last
retained object of a `TransferMoveCaptureOutcome::RecoveryRequired` as the active
recovery. No provider returns more than one, so nothing is lost and nothing changed:

- One capture stages exactly one object, the selected root's held handle, into one
  private stage, so it has one receipt to report.
- Linux (`midnight-platform-linux/src/transfer_move.rs`): the only `RecoveryRequired` a
  capture builds is `recovery: vec![receipt]`, when putting the source back fails;
  `transfer_move_writable.rs` (`captured_with_restore_failure`) turns a `Captured`
  outcome into `vec![recovery]` and passes an existing `RecoveryRequired` on unchanged.
- Windows (`midnight-platform-windows/src/transfer_move.rs`): likewise `vec![receipt]`
  only.
- The link captures (`transfer_link_move.rs` on Linux, `transfer_move_link.rs` on
  Windows) refuse `capture` with an error: a link is moved or recreated, never captured.
- The engine's wrappers (`tree_copy.rs`, `copy_planned_source.rs`) forward the provider's
  outcome unchanged.
- Filesystem plugins provide no transfer service and no Move capture: only the Linux and
  Windows platform crates implement `TransferService` outside tests, and the public plugin
  APIs have no capture type.

Directory link removal (`remove_materialized_link`) and link publication
(`link_step`) already record every retained object they are given.

### Seen and not changed

- `copy_worker.rs` (outside this review's files): a Move that keeps a link as a link
  does not ask `TransferDirectory::creates_no_links` as Copy does (`prepare_link`); across
  volumes the provider's link recreation refuses it per link with a question. Whether a
  Move should leave such links out without a question, as the Copy/Move dialog's promise
  reads, was not checked; it belongs to the owner of `copy_worker.rs`.

### Validation

No source changed, so no build or test was run for this pass.
