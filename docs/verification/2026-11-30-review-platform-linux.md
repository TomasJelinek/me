# Linux platform adapter review — 30 November 2026

Scope: `crates/midnight-platform-linux`, against `c8cb1b6a`, leaving out what earlier
reviews today covered (`transfer_*`, `ownership.rs`, `desktop_entry.rs`,
`terminal_request.rs`). Priorities: rename, delete, Trash and metadata (`mutation/`),
folder and mount watches, the remaining `unsafe` code, child processes, and the X11 and
Wayland clipboard and drag-and-drop adapters. Real defects only; no refactors.

## Coverage

| Area | How it was read |
| --- | --- |
| `mutation.rs`, `mutation/{create,discovery,metadata,trash,tree}.rs` | Read in full; tests read where a finding needed them. |
| `watch.rs`, `volume_watch.rs`, `mounts.rs` | Read in full. |
| `locale.rs`, `sort_keys.rs`, `user_command_output.rs`, `open_files.rs` | Read in full, every `unsafe` block checked against its SAFETY note. |
| `lib.rs`, `user_commands.rs` (`argument_limits`), `transfer_namespace.rs` (XFS ioctl) | `unsafe` sites only. |
| `open.rs`, `desktop.rs`, `editor.rs`, `user_commands.rs` | Every `spawn` site, to check that each child is reaped. |
| `clipboard*.rs`, `file_clipboard*.rs`, `file_drag_drop*.rs` | Read in full. |

## Findings and fixes

| # | Severity | Finding | Status |
| --- | --- | --- | --- |
| 1 | Low–medium | `mutation.rs` `rename`: a rename of a write-protected folder that completed but could not give the folder its mode back (a filesystem that turned read-only) returned an error built from the destination alone. The completion's `residue`, the staging directory that could not be removed, was dropped, so the leftover `.midnight-mutation-…` folder was never named, contrary to SECURITY.md. The metadata rename (`metadata.rs` `rename_selected`) already appended it. | Fixed: the error names the residue as the metadata rename does. |
| 2 | Medium | `mutation/metadata.rs` `apply_fields`: on kernels before 6.6 (no `fchmodat2`, ENOSYS) the permission change fell back to a descriptor opened `O_RDONLY`. An owned file or folder without read permission (`chmod 000`, a file at 0200) could not be given a readable mode back: Properties failed with "Permission denied" where `chmod` succeeds. This affects Ubuntu 22.04, Debian 12 and RHEL 9 kernels. | Fixed: the fallback changes the mode through the pinned descriptor's `/proc/self/fd` entry (the same inode, no read permission needed; only regular files and folders have permission capabilities); without `/proc` it uses the old read descriptor. |
| 3 | Obsolete code | `Staged::abandon` set `kind = Other` under `if failure.is_trash_unavailable()` and then unconditionally on the next line. | Removed the dead condition; no behavior change. |
| 4 | Low | `file_drag_drop_selection.rs` `start_transfer` selects `PROPERTY_CHANGE | STRUCTURE_NOTIFY` on an INCR requestor window and never selects `NO_EVENT` again, unlike the clipboard owner's `release_requestor`. After one drag of more than 64 KiB of URIs, that window's property changes wake the drag session's wait. In drag and drop the requestor can be the session's own proxy window (internal panel copy), so the clipboard's reset cannot be copied as it is. | Fixed (follow-up below): the session's own mask on the requestor is restored. |
| 5 | Low | `file_drag_drop_wayland.rs`: dropping the application's own outgoing native drag back onto its window parks the offer in `state.dropped`; `run_source` never calls `receive` for it, so the drop times out (`TRANSFER_TIMEOUT`) and is then read from a destroyed source and refused as a malformed list. Opt-in (`MIDNIGHT_WAYLAND_DND=1`). Found by reading `run_source` and the `Drop` handler; not reproduced on a compositor. | Fixed (follow-up below): a self-drop takes the drag's list directly. |
| 6 | Design note | `mutation/trash.rs` `support` follows links above `…/Trash/files`, while `Trash::open` refuses every link on the path. With `~/.local/share` a link, the Trash is offered and every move then fails "Not a directory". The module states that a link there is for the move to report, so this was left as it is. | Open: product decision (refuse up front, or accept the user's own ancestor links). |

Read and found sound (no change): the locale and collation objects (owned `newlocale`
and `freelocale`, `nl_langinfo_l` borrows, `strftime_l` and `iconv` output bounds,
`wcsxfrm_l` sizing and the order-preserving weight code for signed and unsigned
`wchar_t`); `setrlimit` in `pre_exec` (async-signal-safe); the process-group signal of a
captured program (only while not reaped); `fchmodat2` arguments; the XFS geometry ioctl;
the shared inotify hub's lock order (native, then registry; the event thread takes only
the registry and calls back without it), its error rollback and aliasing rule, and
panics contained on dead watchers; the mount-table watch (eventfd stop, joined thread,
`POLLPRI` acknowledgement); mountinfo octal decoding and field indexes; every spawned
child is returned to the engine to reap or waited for; rename, delete and Trash pinning
(`openat2` with `BENEATH | NO_SYMLINKS | NO_XDEV`), staging lifecycle and residue
reporting elsewhere, tree deletion's mode restoration, and the Trash reservation; the
URI-list decoding, X11 INCR chunking, `Wake` eventfd and XDND message fields.

## Test evidence

Environment: the project's sysroot environment, `umask 022`, `TMPDIR` on ext4 under
`_build/tmp`, `CARGO_BUILD_JOBS=8`.

- Red, with each fix reverted and the new tests kept:
  `mutation::residue_tests::a_renamed_folder_that_keeps_owner_write_still_names_its_staging_residue`
  failed (the message named the mode failure but no `remains at` staging folder), and
  `mutation::tests::permissions_change_on_an_unreadable_entry_without_fchmodat2` failed
  ("Permission denied (os error 13)"; the test forces the ENOSYS answer of kernels before
  6.6 through a test-only switch). Green after: both pass in under 0.01 s.
- `timeout 1200 cargo test -p midnight-platform-linux --locked`: lib 535 passed, 36
  ignored (3.2 s); integration 43 passed.
- `cargo fmt -p midnight-platform-linux -- --check`: clean.
- `cargo clippy -p midnight-platform-linux --all-targets --locked -- -D warnings`: passed.
- `bash scripts/check-source-size.sh`: 3,620 files, all within the limit.

## Follow-up fixes: findings 4 and 5

**Finding 4, fixed.** X11 event masks are per client, so the mask to give back is this
session's own mask on the requestor, not `NO_EVENT`: `start_transfer` reads it
(`your_event_mask` of GetWindowAttributes) before selecting
`PROPERTY_CHANGE | STRUCTURE_NOTIFY` in addition, and keeps it with the transfer
(a second transfer to the same requestor reuses the saved mask). When a requestor's
last transfer ends (sent, failed, timed out, or cut short by the drag's end in
`clear_source`), `end_transfers` restores it: another client's window goes back to
no events, while the session's proxy, the requestor of an internal panel copy, keeps
the `PROPERTY_CHANGE` its drop reads need. A requestor whose window was destroyed is
dropped without a restore, as before.

**Finding 5, fixed.** An offer that enters while the application's own drag runs is
marked as that drag's (a seat runs one drag at a time). `run_source` now serves a
parked drop in its loop: for its own drag it hands the outgoing list to the drop
directly (`receive_own`) instead of reading the offer, because the source's `send` is
dispatched on the same thread that would wait on the pipe. The drop then goes through
the same destination check, decoding, admission and fixed refusal reports as any
drop; `finish` is still sent only when the compositor chose Copy. The drag ends at
once with that outcome (`Outgoing::own_drop`): Copied when admitted, Cancelled when
refused, and ReleasedTooSoon when the release came before the earliest drop time, in
which case the list is withheld and nothing is copied or reported, as for an outside
target. An own offer whose drag already ended is released unread. A drop parked
before a drag starts is read as an outside one first.

Not covered end to end: the self-drop path runs only on a live `wl_display` with a
compositor that creates the data device, the offer and the drag (`WaylandSession`
lends winit's display through `Backend::from_foreign_display`, and offers are objects
the server creates). The repository has no compositor or Wayland server in its tests,
and faking one would mean a wire-level server for `wl_compositor`, `wl_seat`, the data
device and its offers. The compositor-free unit tests cover the new decisions: the
outcome of an own drop for version 3 and legacy devices
(`a_drop_on_the_own_window_ends_the_drag_without_the_compositors_report`) and the
withholding rule now shared by `send` and the own drop
(`a_list_is_withheld_from_a_drop_before_the_earliest_drop_time`). Not run on a
compositor.

### Follow-up test evidence

Same environment as above.

- Red, finding 4, with the new Xvfb test
  `file_drag_drop::tests::x11_incremental_send_gives_each_requestor_its_event_mask_back`
  (a 326 KB list sent in INCR chunks to another client's window, then to the session's
  proxy, then cut short by `clear_source`): with the restore disabled (the old
  behavior) it failed at the first window, mask `STRUCTURE_NOTIFY | PROPERTY_CHANGE`
  where `0` was expected; with a plain reset to `NO_EVENT` (the clipboard's reset) it
  failed at the proxy, mask `0` where `PROPERTY_CHANGE` was expected. Green after:
  passes in 0.01 s.
- Finding 5: the two new unit tests exercise functions the fix adds; there is no
  red run (see above).
- `timeout 1200 cargo test -p midnight-platform-linux --locked`: lib 537 passed,
  37 ignored (3.2 s); integration 43 passed.
- `bash scripts/validate.sh --offline --only x11-dnd`: passed, 18 tests passed,
  0 failed (3 min 00 s with its build; the tests themselves 0.18 s).
- `cargo fmt -p midnight-platform-linux -- --check`: clean.
- `cargo clippy -p midnight-platform-linux --all-targets --locked -- -D warnings`: passed.
- `bash scripts/check-source-size.sh`: 3,621 files, all within the limit.
