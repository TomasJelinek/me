# Engine review — 2026-11-30

## Scope

A time-boxed (about 45 minutes) review of `crates/midnight-engine` after the
[2026-11-24 review](2026-11-24-review-engine.md) and the three review waves of
`c142b81b`, looking for what they missed. It is a partial review: what was read is
listed below, and nothing beyond it is claimed.

## Coverage

Read fully, without a finding: `operation_delete.rs` (decision routing, root-permission
path, final state and messages), `operation_rename.rs`, `move_retry.rs`,
`operation_throughput.rs` (sampler, averages, peak history compaction),
`streaming_selection.rs`, `mask_selection.rs`, `feed_projection.rs`,
`folder_size_totals.rs`, `copy_fence.rs` (the `Notify` wait: a `Notified` created before
`notify_waiters` is woken even if not yet polled), `scan_cache.rs`, `reclaim.rs`,
`find_text_lines.rs`, `free_space.rs` (pane read scheduling, abort and follow-up
timing), `checksum_verify.rs`, `rectangle_summary.rs`, the `run` loop of
`selection.rs`, the report log of `size_warnings.rs`, and the documented field drop
orders of `operation_worker.rs`, `copy_worker.rs`, `copy_link_worker.rs`,
`tree_metadata.rs`, `report_arena.rs`, `private_spool.rs` and
`comparator_policy_lifetime.rs`.

Read in part: `tree_copy.rs` (capture and Copy preparation), `copy_input.rs`
(`validate`, `resolve`), `file_targets.rs`, `operation_worker.rs` (preparation, Trash
check), `user_command_prepare.rs` (pins), `archive_sizes/cache.rs`,
`size_warning_requests.rs` and `clipboard.rs` (`next_request`).

## Findings

| Severity | Area | Finding | State |
| --- | --- | --- | --- |
| Low (tests) | Move of write-protected folders | `a_special_file_stays_alone_in_its_write_protected_folder_and_the_rest_moves` bound its socket by the fixture's full path. Below a deep checkout's `TMPDIR` (a worktree's `_build/tmp`, 74 bytes) that path exceeds the 108-byte socket address, so the test failed with `path must be shorter than SUN_LEN` before it tested anything. | Fixed |

No defect was found in the engine sources read. The open follow-up of the 2026-11-24
review (a panel selection is resolved before more than 1,000,000 roots are refused)
stays open: refusing from `SelectionSnapshot::len` first could refuse a selection whose
captured view now holds fewer of its entries.

## Fix and evidence

`move_protected_folder_tests.rs`: the socket is bound through the folder's descriptor
(`/proc/self/fd/N/socket`), a short address whatever the fixture's path, and the test
checks that the entry is a socket. Linux, `TMPDIR=<worktree>/_build/tmp`:

- Before: `cargo test -p midnight-engine --locked --no-fail-fast` — library 2,090 passed,
  1 failed (this test, `move_protected_folder_tests.rs:135`, `SUN_LEN`), 44 ignored.
- After: library 2,091 passed, 0 failed, 44 ignored; integration 439 passed, 12 ignored.

## Validation

`cargo fmt --all -- --check` clean; `cargo clippy -p midnight-engine --all-targets
--locked -- -D warnings` clean; the engine tests as above. No behavior that
`midnight-ui` consumes changed, so its tests were not run.
