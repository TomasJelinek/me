# Windows platform adapter review — 2026-11-30

## Scope

This was a time-boxed review of `crates/midnight-platform-windows`, about 45 minutes, done on a Linux host. It looked for:

- unsound FFI calls;
- error mapping mistakes;
- TOCTOU and reparse-point handling;
- locks held across blocking calls;
- resource leaks;
- obsolete code.

The review is partial. What was read is listed below, and nothing beyond it is claimed. The crate is `#![cfg(windows)]`, so none of its tests compile or run on Linux. Every fix was only type-checked and linted for `x86_64-pc-windows-msvc`. No test was run.

## Coverage

These files were read fully with no defect found:

- `file_clipboard.rs`, `clipboard.rs`, `clipboard_text.rs`
- `network.rs`
- `user_command_output.rs`: pipes, handle list, job, suspended start
- `terminal_process.rs`
- the launch and token parts of `terminal_elevated.rs`
- the volume queries of `volume_details.rs`
- the hard-link, compression, time and attribute paths of `mutation_metadata.rs`
- the drive-cwd query of `user_command_environment.rs`
- the `ShellExecuteExW` paths of `open.rs`

The files below were reviewed for the same defect classes and were also clean, except for the findings listed under Findings.

The drag-and-drop, shell-menu, desktop, picker, icon and font group:

- `file_drag_drop*.rs`
- `shell_menu.rs`, `shell_menu_host.rs`
- `desktop.rs`, `desktop_properties.rs`
- `path_picker.rs`, `icon_picker.rs`
- `icons*.rs`, `fonts.rs`, `window_geometry.rs`

What was checked in this group:

- OLE and COM initialization balance, and drop order;
- STGMEDIUM, HGLOBAL, PIDL, icon, menu and GDI ownership;
- buffer counts in characters;
- QueryContextMenu offsets;
- no lock is held across DoDragDrop, TrackPopupMenuEx, InvokeCommand or dialog `Show`.

The transfer, watch and volume group:

- `transfer_recovery.rs`, `transfer_finalize.rs`, `transfer_preservation.rs`
- `transfer_destination_security.rs`, `transfer_descriptor.rs`, `transfer_link_stage.rs`
- `transfer_namespace_parent.rs`, `transfer_metadata.rs`, `transfer_preserve.rs`
- `transfer_native_move.rs`
- `watch.rs`, `watch_service.rs`, `volume_watch.rs`, `volume_information.rs`

What was checked in this group:

- the lifetime of OVERLAPPED structures and buffers, including `CancelIoEx` followed by completion;
- `FILE_NOTIFY_INFORMATION` bounds;
- byte lengths in `FILE_RENAME_INFORMATION`, `UNICODE_STRING` and `REPARSE_DATA_BUFFER`;
- NTSTATUS translation;
- that the NtCreateFile wrappers use `FILE_OPEN_REPARSE_POINT`;
- the private security descriptor pairing;
- the stream-information walk.

## Findings

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Medium | `watch.rs` `CallbackGate::signal` | A consumer callback that panics while the gate's mutex is held poisons the mutex. The service's `deliver` catches the panic and keeps the native reads armed. However, `signal` used `if let Ok(..) = lock()`, so every later change on that subscription was silently dropped. The watch stayed alive and kept costing resources while delivering nothing. This contradicts the service's contract that "a panicking callback counts as delivered and the service keeps watching". `cancel` already recovered the guard from a poisoned lock. | Fixed |
| Medium | `volume_watch.rs` `signal` | The drive-watch callback runs inside the `extern "system"` window procedure. A panic in it cannot unwind out of that function, so it aborts the process. The folder watch service guards the same case with `catch_unwind`. | Fixed |
| Low | `transfer_descriptor.rs` `checked` | The descriptor check bounds the owner, group, SACL and DACL offsets but did not check their alignment. The walk then reads those parts through typed pointers: `(*acl).AclSize`, `AceCount`, `&ACE_HEADER` and `&ACCESS_ALLOWED_ACE`. With an odd offset in a descriptor from a server, those reads are undefined behavior. The SAFETY note of `IsValidSecurityDescriptor` already claimed "aligned storage". | Fixed: an offset that is not a multiple of 4 is refused |
| Low | `file_drag_drop.rs` `Session::open` | When `SetPropW` failed, the error was read after `RevokeDragDrop`, whose own calls can replace the thread's last error. The reported error could then be unrelated, or say "The operation completed successfully". | Fixed: the error is read first |

Open items, not changed:

- **`shell_menu.rs` verbatim paths.** Fixed in the second pass, below.
- **Job-wide or per-capture mutexes held across file-system calls.**
  - `transfer_link_stage.rs` `LinkFacts::volume` holds the job's volume cache across `storage_kind::network` and `volume_facts`.
  - `transfer_finalize.rs` `prepare` and `transfer_native_move.rs` hold a capture's state lock across qualification, probes and namespace turns.

  These look like deliberate serialization within one job, not defects.
- **`icon_picker.rs` and `path_picker.rs`.** Their worker-thread dialogs are owned by the UI thread's window. That ownership attaches input queues, which `shell_menu_host.rs` deliberately avoids. It is reported as a design question.

## Tests added

None of these tests was run, because this host cannot run Windows tests.

- `watch.rs`, `a_panicking_callback_does_not_silence_later_changes`:
  - the first callback panics, under `catch_unwind` as in `deliver`;
  - the second signal must still reach the callback;
  - after `cancel`, nothing more is delivered.
  - Before the fix, the second signal was dropped.
- `volume_watch_tests.rs`, `a_panicking_callback_does_not_unwind_into_the_window_procedure`:
  - installs a panicking callback in the thread's watch state;
  - calls `signal` twice.
  - Before the fix, the panic escaped `signal` and failed the test. In the window procedure it would have aborted the process.
- `transfer_descriptor.rs`, `a_misaligned_part_is_refused_before_it_is_walked`:
  - moves the DACL of a real file's descriptor one byte later, together with every part after it, and moves their offsets too;
  - the descriptor stays in bounds and well formed, and only its parts are misaligned.
  - Whether `IsValidSecurityDescriptor` already refused this before the fix is not known.

The `SetPropW` error order has no test, because the failure cannot be provoked from a test.

## Validation

All commands ran on Linux.

- **Type check and lint:** `source .tools/sysroot/env.sh; cargo clippy -p midnight-platform-windows --target x86_64-pc-windows-msvc --all-targets --locked -- -D warnings` is clean, before and after the changes. The Rust standard library for `x86_64-pc-windows-msvc` is installed under `~/.rustup`. The build script only adds linker arguments for MSVC test executables, and nothing is linked during a check, so it did not block.
- **Formatting:** `cargo fmt --all -- --check` is clean.
- **Tests:** not run. The crate's tests need a Windows host.

## Second pass

A second time-boxed pass, about 45 minutes on the same Linux host, covered the modules the first pass did not reach and fixed the open `shell_menu.rs` item. As before, nothing was run: every change was only type-checked and linted for `x86_64-pc-windows-msvc`.

### Coverage

These files were read fully:

- `mutation_native.rs`, `directory_records.rs`, `reparse.rs`, `storage_kind.rs`, `find.rs`
- `user_commands.rs`, `locale.rs`, `settings.rs`, `onedrive_locations.rs`
- `transfer_source.rs`, `transfer_source_root.rs`, `transfer_source_links.rs`, `transfer_source_link_target.rs`
- `transfer_namespace.rs`, `transfer_destination.rs`, `transfer_destination_staging.rs`

What was checked, with no defect found except those listed under Findings:

- `UNICODE_STRING` lengths in bytes and the 32,767-unit limit in `create_relative`, and `FILE_OPEN_REPARSE_POINT` on every `open_relative`;
- the `FILE_RENAME_INFORMATION` buffer, its alignment and `FileNameLength` without the NUL;
- the directory-record walk: header bounds, even name lengths, eight-byte `NextEntryOffset` and the reuse of the per-thread buffer;
- the `REPARSE_DATA_BUFFER` parse against the returned byte count;
- `GetVolumePathNameW`, `GetVolumeNameForVolumeMountPointW`, `QueryDosDeviceW`, `GetFinalPathNameByHandleW`, `RegEnumKeyExW` and `RegGetValueW` buffer counts in UTF-16 units;
- the storage descriptor parse: version and size bounds, and bytes read instead of a transmuted `BOOLEAN`;
- the NLS calls: NUL-terminated locale and pattern strings, and the insufficient-buffer retry;
- the error mapping of `NtCreateFile` and `NtSetInformationFile`, and that each error is read before any other call;
- the fallbacks to the legacy identity and to the classic disposition, including putting Read-only back;
- the Find path rules and its TOCTOU checks: identity and revision before and after each reopen;
- the settings reparse-point refusal and the exclusive create;
- the thread error mode guard;
- the namespace lock order: bindings, then index, owners and removed directories, with no file I/O under them;
- that stage cleanup works through the handle.

### Findings

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Medium | `shell_menu.rs` `wide_path` (`OwnedPidl::parse`, `invoke_command`) | The system menu passed a verbatim path (`\\?\C:\…`, `\\?\UNC\…`) to `SHParseDisplayName` unchanged. The Shell does not parse such paths, as `desktop_properties.rs` already records, so the menu failed where Properties worked. The same spelling went to `lpDirectoryW` of `InvokeCommand`. | Fixed: `wide_path` spells the path through the `shell_spelling` helper of `desktop_properties.rs`, now shared through `desktop`. A verbatim path whose plain spelling would name another item (a trailing dot or space, a device name, `.` or `..`) is still refused, now with an error that says the Shell cannot parse it. Not checked on Windows. |
| Low | `transfer_source.rs` `Source::follow` | Under FollowLinks, the cycle check compared the link's target with `parent.identity`, which is still `None` for a selected link. So a selected junction to the folder that holds it was followed: the folder was copied below the link's name, and the inner link was kept only one level down. The same link inside a followed folder, and FollowDirectoryContents, already treated it as a cycle. | Reverted on 1 December 2026: following the selected link once is the intended behavior on Linux and Windows alike (T-L02 in [transfers](../developer/acceptance/transfers.md)). With the change, the 0.7.0 release build failed `files_links` on Windows, which copied that junction as a link. The test below now asserts that the link is followed. |

Open items, not changed:

- **`transfer_destination_staging.rs` `stage_with`.** It holds the destination folder's staging mutex across `Folder::create` (a namespace turn) and across each `folder.stage`: a security descriptor read, `NtCreateFile` and a cleanup turn if that fails. Parallel workers that stage into the same folder therefore create their stages one at a time. Taking the stage outside the lock would let `finish` remove the folder while a stage is created in it. That is a design change, not a minimal fix, so it is reported only.
- **`onedrive_locations.rs` `value`.** It requests `RRF_RT_REG_EXPAND_SZ` without `RRF_NOEXPAND`, so a `REG_EXPAND_SZ` value is expanded. The current documentation of `RegGetValueW` neither forbids this combination nor says whether the size it reports for an expanded string is exact. If that size is larger, the strict check (one final NUL, no inner NUL) drops the account. This is unverified, and it is not a defect as far as the code alone shows.
- `storage_kind::removable` canonicalizes the path without the error-mode guard that `detect` uses. It is reached only for paths that a transfer already opened, so no media dialog is expected.

### Tests added

None of these tests was run, because this host cannot run Windows tests.

- `shell_menu_tests.rs`, `shell_menu_paths_lose_the_verbatim_prefix_the_shell_does_not_parse`. This is pure logic:
  - verbatim drive, root and UNC paths are spelled plain, and a plain path is kept;
  - a trailing dot, a device name and a relative path are refused.
  - Before the fix, `wide_path` returned the verbatim units unchanged.
- `transfer_source_child_tests.rs`, `a_selected_link_to_the_folder_that_holds_it_is_kept_under_follow_links`:
  - selects `folder\back`, a junction to `folder`, under FollowLinks;
  - expects the source to be the link kept as a link, with the cycle as its reason.
  - Before the fix, the link was followed and `link_not_followed` returned `None`.
  - On 1 December 2026 the fix was reverted, and the test was renamed
    `a_selected_link_to_the_folder_that_holds_it_is_followed_once_under_follow_links`.
    It now expects the link to be followed (`link_not_followed` returns `None`).

### Validation

- **Type check and lint:** `source .tools/sysroot/env.sh; cargo clippy -p midnight-platform-windows --target x86_64-pc-windows-msvc --all-targets --locked -- -D warnings` is clean after the changes.
- **Formatting:** `cargo fmt --all -- --check` is clean.
- **Tests:** not run. The crate's tests need a Windows host.
