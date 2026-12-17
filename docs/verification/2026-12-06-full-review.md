# Full review of every code and Slint file — 2026-12-06

## Scope

Every non-test Rust and Slint file of the repository at `9600d7b3` (the 0.7.6 release
candidate): the application workspace (`crates/`), the public API and SDK workspaces and
the shipped plugins, without `vendor/`, test files and the acceptance harness. That is
1,629 files and 510,430 lines, 143 of them Slint files (28,710 lines). Earlier reviews
read whole crates but kept no per-file list
([5 December review](2026-12-05-code-review.md#coverage-of-the-branch)); this one records
each file it read in the [ledger](2026-12-06-full-review-ledger.md).

## Method

The files were split into 28 chunks of at most about 21,000 lines, each within one area
or a few small ones. One reader per chunk read every file in full and was asked, in this
order, for correctness and error-prone code; thread safety (lock order, blocking under
locks, atomics, cancellation, UI-thread work, `Send`/`Sync` in unsafe code); data
structures and hot paths, with a size estimate; duplicate, dead and obsolete code; Slint
binding loops, focus and accessibility; and stale documentation. Readers did not edit or
build. Each reported, per file, whether it had read the whole file: all 1,629 had.

A separate verifier per chunk re-read the cited code and tried to refute each finding,
keeping it only if the defect survived. Of 89 findings, 24 were refuted and 65 confirmed:
none high, 10 medium and 55 low. By kind: 23 duplication, 14 correctness, 9 error
handling, 9 performance, 5 documentation, 4 obsolete code and 1 Slint accessibility.
Every finding below was fixed; three were fixed in a narrower form than proposed, as
their rows say.

## Findings

Severity is that of the defect before the fix. Lines are those of `9600d7b3`.

| # | Severity | Kind | Where | Finding | Fix |
| --- | --- | --- | --- | --- | --- |
| 1 | medium | correctness | `crates/midnight-engine/src/directory_listing.rs:213` | On Windows, a denied folder is always reported as a link to its own canonical path, because the check compares the verbatim canonicalize result with the plain pane path. | `link_target` compares the plain spelling of the canonical path (case-insensitively on Windows) and shows it; the denied-link test now also runs on Windows with a real junction. |
| 2 | medium | correctness | `crates/midnight-platform-linux/src/transfer_source.rs:801` | A Move enumerates the moved folder lazily while it creates its own private `.midnight-move-*` stages in that folder. | A Move source lists all of a folder's names before the first child moves (`Names::Listed`); a Copy still streams. Test `a_move_folder_enumerates_only_the_names_it_held_before_its_first_child_moved` fails on the old code. |
| 3 | medium | correctness | `crates/midnight-platform-windows/src/mutation_metadata.rs:358` | The Compressed change reopens its target with ReOpenFile, which cannot reopen directories, so changing compression on a folder always fails. | `native::reopen` (handle-relative, works for folders) replaces `ReOpenFile`. Test `compression_round_trip_on_a_directory`. |
| 4 | medium | error-handling | `crates/midnight-platform-windows/src/volume_information.rs:20` | Volume information fails outright on volumes that have no DOS final path (RAM disks, encrypted containers, some redirectors), although the label and free-space queries in volume_details.rs fall back to a lexical root for exactly that case. | `query_resolved` uses `volume_details::final_path`; only NotFound stays fatal. Test `a_volume_without_a_final_dos_path_still_reports_its_information`. |
| 5 | medium | correctness | `crates/midnight-ui-input/src/scroll_press.rs:41` | PressState keeps a phased touchpad gesture held forever when the gesture's Ended goes to another window (the pointer left mid-gesture); only focus loss clears it, so wheel notches stop gliding and the file panel's scroll interaction stays active. | `PressState::observe` clears the touchpad set on `CursorLeft`. Test `touchpad_gesture_that_leaves_the_window_stops_holding_scroll_interaction`. |
| 6 | medium | performance | `crates/midnight-ui/src/presenter/command_outputs.rs:166` | Copy all builds the whole command output (up to 8 MiB / 50,000 lines) and counts its lines on the UI thread, contrary to its doc comment saying the work happens on the clipboard worker. | Copy all sends `Command::CopyGeneratedText`; the clipboard worker builds and counts the text, and the status follows its answer. A second Copy all cancels the first. |
| 7 | medium | performance | `crates/midnight-viewer-ui/src/lib.rs:795` | Each open viewer runs a 16 ms repeating timer for its whole lifetime, waking the UI thread about 62 times a second even when it is idle, hidden or minimized. | The tick (`tick.rs`) runs only while work is pending and stops when idle; window events, delivered output, sent input and canvas changes start it. It keeps running until an event-loop wake has succeeded once, so a window without an event-loop proxy still receives output. Test `the_tick_stops_when_idle_and_input_or_output_starts_it_again`. |
| 8 | medium | correctness | `crates/midnight-viewer-ui/src/web_input.rs:904` | Synthetic winit key presses reach the HTML viewer's key routing, and a synthetic Escape press runs fullscreen::escape, which can close the viewer. | `observe_native` ignores synthetic key presses (`is_synthetic_press`); synthetic releases still pass. |
| 9 | medium | performance | `plugins/midnight-fs-archive/src/sevenzip.rs:591` | The 7z retention logic depends on `delivered(node)`, which is always false in the production worker. | `sevenzip::Content` records the staged members; members not yet staged get the retention budget first. Test `reading_a_block_backward_through_prepare_decodes_it_once_per_window`. |
| 10 | medium | performance | `plugins/midnight-thumbnail-video/src/bundled.rs:281` | Bundled playback builds a new libswscale context and sets its colour details again for every frame it plays | `bundled::Converter` keeps the scaler and output frame, keyed by source format, sizes, colour coefficients and range. |
| 11 | low | documentation | `crates/midnight-core/src/preferences.rs:621` | A typo in the doc comment of copy_checksum_verification runs two words together ("three64 KiB"). | Typo fixed. |
| 12 | low | documentation | `crates/midnight-core/src/transfer_verification.rs:11` | The doc comment is missing two spaces: "last64 KiB" and "up to192 KiB". | Typos fixed. |
| 13 | low | duplication | `crates/midnight-core/src/viewer_links.rs:446` | check_name reimplements the Windows device-name check instead of calling the shared crate::is_windows_device_name. | `check_name` calls `crate::is_windows_device_name`. |
| 14 | low | performance | `crates/midnight-engine/src/clipboard.rs:607` | Action::Text in prepare copies an already valid String into a new Vec and checks it for UTF-8 again before putting it on the clipboard. | `prepare` takes the text out of `Action::Text` (`std::mem::take`): no copy and no second UTF-8 check. |
| 15 | low | duplication | `crates/midnight-engine/src/drag_drop_retirement_fixture.rs:93` | The test fixture helpers wait_sync and wait_async are copied between two fixtures. | One `test_wait` module holds `wait_sync` and `wait_async`. |
| 16 | low | duplication | `crates/midnight-engine/src/filename_colors.rs:121` | The coalescing worker loop in filename_colors::run repeats filters::run almost line for line. | `Outbox::send_if_latest` holds the coalescing send for both worker loops; `filename_colors` no longer wakes under the borrow. |
| 17 | low | error-handling | `crates/midnight-engine/src/installation_notice.rs:154` | A panic or cancellation of any installation worker is reported as SecureFailed, even for the CopyToProfile and RestartFromCopy requests. | `Controller::spawn` takes the failure event of its request; a failed startup check logs and reports `Checked(None)`. Test `a_failed_worker_reports_the_failure_of_its_own_request`. |
| 18 | low | error-handling | `crates/midnight-engine/src/preferences_file.rs:301` | A worker failure while saving command output is reported as an 'export settings' failure. | `worker_failure` names its caller's operation. |
| 19 | low | performance | `crates/midnight-explorer/src/elevated_content.rs:117` | AuthorizedFile::read_checked reads the file metadata six times per chunk and allocates the version Vec twice: validate(), length() and version() each call revision(), and the check runs before and after the read. | `read_checked` reads the revision once per check (2 metadata calls per chunk instead of 6). |
| 20 | low | duplication | `crates/midnight-explorer/src/production_pool_maximum_state.rs:676` | `check_readers` duplicates the exclusive-reopen retry loop of `Fixtures::check_readers_released` in production_pool_repro.rs: the same share_mode(0) open, the same retry on Windows errors 32 and 33, and the same deadline handling. | One `check_readers` function serves both fixtures. |
| 21 | low | performance | `crates/midnight-explorer/src/thumbnails.rs:525` | The active-state diff walks previous and current rows chained together, so a row present in both lists whose active state changed is pushed into `changed` twice. | `active_changes` uses first-match maps and a seen-set: one pass, each identity once. Test `an_active_state_change_names_each_identity_once`. |
| 22 | low | duplication | `crates/midnight-explorer/src/window_backend_windows.rs:18` | The parsing of the MIDNIGHT_SHARED_WGPU opt-out is duplicated: Linux has a tested helper (`shared_device_enabled`), and Windows repeats the expression inline without a test. | `shared_device_enabled` and its parser live in `window_backend.rs` for both platforms. |
| 23 | low | duplication | `crates/midnight-native-filesystem-host/src/capture_cache.rs:462` | The poison-tolerant mutex `lock` helper is defined three times in one crate. | One poison-tolerant `lock` in `lib.rs`. |
| 24 | low | duplication | `crates/midnight-native-filesystem-host/src/installed.rs:260` | listing_metadata_complete is implemented twice with the same body. | `services::listing_metadata_complete` serves both providers. |
| 25 | low | duplication | `crates/midnight-office-preview/src/document.rs:231` | Collector::push re-implements html.rs's per-character escape cost inline. | `document.rs` uses `html::escaped_character_len`. |
| 26 | low | correctness | `crates/midnight-office-preview/src/ods.rs:568` | In ODS, "Next populated region" never points at populated cells to the left of the anchor column inside the window's 128-row band. | ODS `next_region` also offers a populated range left of the anchor in a later row of the band, as XLSX does; new ODS test. |
| 27 | low | duplication | `crates/midnight-office-preview/src/sheet.rs:62` | sheet::Text and document::Text are two copies of the same bounded, char-boundary-safe text accumulator with a " [truncated]" label. | One `Text` accumulator and `TRUNCATED` label; `Text::labelled` keeps the label for sheet cells and shared strings. |
| 28 | low | correctness | `crates/midnight-platform-linux/src/desktop.rs:666` | A user-dirs entry of the form "$HOME//x" resolves outside home, because Path::join with an absolute body replaces the base. | `$HOME//x` joins `x` below home; `$HOME//` is refused. |
| 29 | low | duplication | `crates/midnight-platform-linux/src/transfer_link_stage.rs:444` | LinkStage::remove_unused_recovery is a line-for-line copy of Stage::remove_unused_recovery in transfer_recovery.rs. | One `Directory::remove_unused_recovery` serves both stages. |
| 30 | low | duplication | `crates/midnight-platform-linux/src/transfer_link_stage.rs:700` | open_link duplicates open_target in transfer_recovery.rs exactly. | `transfer_link_stage` uses `transfer_recovery::open_target`. |
| 31 | low | duplication | `crates/midnight-platform-linux/src/transfer_metadata.rs:87` | The SystemTime to futimens Timespec conversion is written twice: `timestamp` here and `timespec` in transfer_preserve.rs. | One `preserve::native_time` conversion (with `checked_neg` before the epoch). |
| 32 | low | correctness | `crates/midnight-platform-linux/src/transfer_native_location.rs:42` | The F2FS durability check parses all of /proc/self/mountinfo with `str::from_utf8`. | `/proc/self/mountinfo` is parsed as bytes; only the matching line's options become text. The F2FS test adds non-UTF-8 mounts. |
| 33 | low | error-handling | `crates/midnight-platform-linux/src/transfer_recovery.rs:670` | When the linked recovery item has disappeared before the exchange (NotFound), replace_in returns RecoveryRequired with an empty receipt list. | A vanished recovery item now removes the empty recovery folder (reported as residue if that fails). Test `vanished_recovery_item_removes_its_empty_recovery_directory`. |
| 34 | low | duplication | `crates/midnight-platform-linux/src/transfer_recovery.rs:36` | statfs magic numbers for the same filesystems are redefined in four modules, with different names and lists. | The filesystem magic numbers are defined once in `transfer.rs`; `move_source_supported` uses `native_location::local_filesystem`. |
| 35 | low | correctness | `crates/midnight-platform-windows/src/mutation_trash_support.rs:74` | The Recycle Bin support answer is cached for 2 s per volume, keyed by (prefix, serial), but on a drive without its own Recycle Bin (Drive::WithoutBin) the answer depends on whether the folder lies inside a redirected known folder. | Answers for a drive without a Recycle Bin are not cached. Test `an_answer_on_a_drive_without_a_recycle_bin_is_not_reused`. |
| 36 | low | duplication | `crates/midnight-platform-windows/src/transfer_source.rs:684` | The bodies of next_move_child and next_move_child_with_links duplicate check_move_children and prepare_move_entry, which were added for next_move_child_or_failure and prepare_move_child. | `next_move_child` and `next_move_child_with_links` go through `check_move_children` and `prepare_move_entry` (`prepare_ordinary_move_child` shared). |
| 37 | low | duplication | `crates/midnight-ui/src/checksum_windows.rs:474` | create() calls window.set_draft(draft(s)) twice. | One `set_draft` call and one `output_index` helper. |
| 38 | low | error-handling | `crates/midnight-ui/src/find_log.rs:200` | When the Find log window is created but cannot be shown, only the local record is dropped. | A failed `show()` schedules the same deferred close as a failed create (`close_after_refresh`). |
| 39 | low | error-handling | `crates/midnight-ui/src/presenter/command_outputs.rs:171` | Copy all reports "Copied N lines." even when the clipboard queue refused the text, because copy_viewer_text discards queue_clipboard_text's result. | Fixed with 6: a refused queue leaves the status unchanged. |
| 40 | low | correctness | `crates/midnight-ui/src/presenter/tree_editor.rs:86` | flush_tree_editor drops a pending editor launch on any tree republication, even after the desktop launch was already sent | A launch already sent to the desktop survives a same-session republication (narrower than the corrected fix: a capture still in flight is rejected, as an existing test requires). Test `tree_editor_launch_already_sent_survives_a_reprojection_and_reports_its_answer`. |
| 41 | low | obsolete | `crates/midnight-ui/ui/file-pane.slint:26` | FilePane declares about 27 properties and callbacks that it never reads or invokes, yet main.slint wires every one of them for both panes. | The 27 unused properties and callbacks and their bindings for both panes are removed. |
| 42 | low | obsolete | `crates/midnight-ui/ui/find-advanced.slint:9` | FindAdvanced.content-enabled is declared and bound by FindWindow but never used. | `content-enabled` removed. |
| 43 | low | performance | `crates/midnight-ui/ui/find-feed.slint:50` | Each visible cell of a Feed to panel row builds a new four-string array literal every time its text is read, the pattern find-results.slint deliberately avoids. | The cell text picks its column without building an array. |
| 44 | low | obsolete | `crates/midnight-ui/ui/operation-controls.slint:501` | The name field's `accepted` handler cannot run: the enclosing FocusScope's capture-key-pressed consumes every Return key event, held or new, while the name field has focus. | The unreachable `accepted` handler is removed; the FocusScope owns Enter. |
| 45 | low | documentation | `crates/midnight-update/src/trust.rs:137` | open_checked has two overlapping first doc lines: a stale one-line summary was left above the newer description. | Stale first doc line removed. |
| 46 | low | correctness | `crates/midnight-update/src/trust.rs:242` | decode_hex uses u8::from_str_radix, which accepts a leading '+' sign, so some digest strings that are not hex still decode. | `decode_hex` accepts only ASCII hex digits; a `+f` case added to `malformed_checksum_lists_are_refused`. |
| 47 | low | documentation | `crates/midnight-viewer-engine/src/content_resources.rs:180` | The doc comment that describes the final release (Arc::into_inner closing the pinned directory) is attached to ancestor_levels instead of release_on_worker. | The doc comment moved to `release_on_worker`. |
| 48 | low | duplication | `crates/midnight-viewer-engine/src/viewport.rs:165` | source_minimum_origin repeats the first-row-end scan (char_indices with logical_break and CRLF handling) that first_row_end already implements at lines 145-152. | `source_minimum_origin` calls `first_row_end`. |
| 49 | low | duplication | `crates/midnight-viewer-engine/src/worker_links.rs:936` | The forward viewport request with its #[cfg(test)] `unsent` shim exists twice: in the heading scan (request_scan) and in the whole-file copy (worker_whole.rs request_copy_page). | One `Worker::background_viewport` helper. |
| 50 | low | duplication | `crates/midnight-viewer-engine/src/worker_raster.rs:533` | raster_page_loaded repeats, inline, the selection remapping that worker_raster_rebase.rs has as restore_rebase_selection: retained source range to current page text offsets. | `raster_page_loaded` calls `restore_rebase_selection`. |
| 51 | low | error-handling | `crates/midnight-viewer-ui/src/fullscreen.rs:70` | The 'copying' flag is cleared before the CancelCopy input is known to be accepted, so a refused cancel is lost and the next Escape closes the viewer instead. | `cancel_copy` clears `copying` only when CancelCopy is accepted; new test for a refused cancel. |
| 52 | low | duplication | `crates/midnight-viewer-ui/src/raster_presentation.rs:293` | `receive` and `receive_strips` repeat the same viewport-inheritance, camera-receive and size-setting logic, and `pixel_bytes` exists twice with different zero-size behaviour. | `admit_viewport` and `show_extent` shared by `receive` and `receive_strips`. |
| 53 | low | slint | `crates/midnight-viewer-ui/ui/viewer-position-bar.slint:1` | The interactive scrollbars (PositionBar, used for the vertical and horizontal document position) have no accessible role, label or value. | `PositionBar` has the slider role (Slint 1.18 has no scroll-bar role), a label, orientation, a 0–100 value and set/increment/decrement actions; new integration test. |
| 54 | low | duplication | `crates/midnight-worker-platform/src/spool_windows.rs:132` | The extended-length (verbatim) path conversion and the LocalFree guard type are each implemented twice in the Windows store and spool backends. | `store_windows.rs` exports `verbatim` and the `Descriptor` guard for every Windows backend. |
| 55 | low | error-handling | `crates/midnight-worker-platform/src/store.rs:111` | If file.metadata() fails after try_lock succeeds, the early `?` drops the locked file without the explicit unlock that Transaction::drop exists to perform. | `transaction_within` builds the `Transaction` right after `try_lock`, so every error unlocks. |
| 56 | low | duplication | `filesystem-api/midnight-filesystem-plugin-api/src/wire/decode.rs:168` | decode_response tag 11 decodes a Failure inline, repeating the same ErrorCode match, os_code and message decoding that Reader::failure already does. | One `Reader::failure_code` helper; tag 11 keeps its error kinds (narrower than proposed). |
| 57 | low | duplication | `filesystem-api/midnight-filesystem-plugin-api/src/wire/encode.rs:187` | write_response for Response::Failed encodes the code, os_code and message inline, repeating what Writer::failure already does. | The encoder writes `out.failure(failure)`; same bytes. |
| 58 | low | obsolete | `plugins/midnight-filesystem-network/src/catalog/listing.rs:271` | seen is cleared and then tested for emptiness, so that test always passes | The always-true check is removed. |
| 59 | low | error-handling | `plugins/midnight-thumbnail-image/src/pdf.rs:107` | The thumbnail PDF path does not catch Hayro panics, although the PDF viewer does. | `render_into` runs under `catch_unwind`; a panic becomes Unsupported, as in the viewer. |
| 60 | low | documentation | `plugins/midnight-thumbnail-image/src/pdf.rs:24` | PAGE_EDGES is documented as "like the viewer's page bound", but it differs from the viewer's actual bound. | Page 1 follows the viewer's bound (finite, at most 32768 pt per edge, at most 256 MiB of pixels). Test `page_bounds_match_the_pdf_viewer` and two integration cases. |
| 61 | low | duplication | `plugins/midnight-thumbnail-video/src/native.rs:288` | Colour, display-matrix, seek-tick and fit rules are copied between the bundled profile and the Linux platform families | Shared `colour::displayable`, `media::fit`, `media::floor_ticks` and `orient::display_rotation`; a refused bundled display transform is now Unsupported, as on Linux. |
| 62 | low | correctness | `plugins/midnight-thumbnail-video/src/system/linux/ffmpeg/video.rs:204` | The cached swscale context's key leaves out the colour range, so a later frame with a different range is converted with the first frame's range | The colour range is part of the scaler key; forked-child test against the distribution FFmpeg. |
| 63 | low | performance | `plugins/midnight-thumbnail-video/src/system/linux/ffmpeg/video.rs:264` | Linux platform playback allocates and fills two full-frame buffers per frame and never reuses the sent frame's allocation | FFmpeg reuses its padded scaler output and `orient_into` writes into a reused buffer; `recycle` implemented. GStreamer still copies the mapped buffer per frame (left: it needs routing through the pipeline callback). |
| 64 | low | correctness | `plugins/midnight-viewer-source/src/preparation.rs:331` | An interrupted continuation of a ready index leaves it with ready=true but no target or cursor, so later Prepare calls for the same key fail until the key changes. | A repeated Prepare of a ready target answers from the stored frontier without taking the reservation; test cancels at polls 1–8. |
| 65 | low | correctness | `plugins/midnight-viewer-source/src/syntax.rs:205` | detect() treats the whole name of a file with no dot as its extension, so dot-less files named like an extension get the wrong syntax colouring. | A name without a dot has no extension; only `Makefile` and `GNUmakefile` match whole names. |

## Found while verifying

- **Idle viewer tick without an event-loop proxy.** The fix of finding 7 stopped the tick
  of an idle viewer, but a window whose prepared output cannot wake the event loop (the
  acceptance harness) receives output only through that tick. The tick now stops only
  after an event-loop wake has succeeded once (`Preparation::wakes`), and its test covers
  both cases. [Viewer scrolling](../developer/viewer-scrolling.md) describes it.
- **GStreamer sandbox test (Linux video plugin).** `both_families_decode_inside_the_worker_sandbox`
  failed in every run at default test parallelism, at `9600d7b3` as well: its forked
  child inherited the threaded test process's reserved address space (1.5–1.6 GB), more
  than the sandbox's 1 GiB `RLIMIT_AS`, so GStreamer's first new mapping after the
  lockdown failed with signal 11. Reserving 1.4 GB in a single-threaded run reproduced it.
  `in_child` now runs each child as a fresh process of the test binary (the test name and
  call index in the environment, the report on descriptor 3), so a child starts at
  265–411 MB. The fork lock is gone, and the suite takes about 1.6 s instead of 6.5 s;
  five runs at default parallelism passed 96 of 96.
- **Archive inside archive test (installed archive worker).**
  `real_workers_open_archives_inside_archives_and_give_every_level_up` failed in the full
  validation and in two of three reruns, at `9600d7b3`'s code as well: it captured its
  new `outer.zip` with `RevisionPolicy::Exact`, and endpoint protection moved the file's
  change time alone within a second of its first read, so the open reported "source
  changed". The application captures archives with `AcceptChangeTimeOnly`
  (`ARCHIVE_REVISIONS` in the installed native provider); the test now does too and
  passed six runs of six.

## Requested change

The listing-error mark beside a folder that cannot be read (`PanelWarning` in the
details and brief views) is drawn at about 60% of the row's icon box (10–14 px, 12 px at
the default size) instead of 16 px, so it no longer pulls the eye; its 16 × 18 px slot
stays the pointer and focus target.

## Validation

Windows 11 x64 (20 logical processors), toolchain 1.99.1, the fixes on `9600d7b3`;
the Find change of the [content speed record](2026-12-06-find-content-speed.md) was
added before the rerun below.

- **Full validation (`scripts\validate.ps1`, every CI test of the platform):** 36 of 42
  steps passed and 3 were skipped as Linux only (Trash qualification, X11 drag and drop
  and clipboard). Three failed, none from a fix:
  - `workspace-tests` did not compile: with the disk nearly full the paging file could
    not grow ("The paging file is too small", os error 1455) while rustc mapped
    `midnight_ui`. It was rerun below.
  - `native-fs-ignored`: `dynamic_provider_browses_reads_and_rejects_changed_source_without_fallback`
    saw "File changed while capturing its version" while endpoint protection scanned
    its new file; it passed three reruns of three with the same installation.
  - `archive-nested-ignored`: the test's own capture policy, fixed as described under
    [Found while verifying](#found-while-verifying); six reruns of six passed.
- **Rerun with the Find change:** `cargo fmt --all -- --check` and the source-size
  check passed; the workspace tests as CI runs them
  (`ci-workspace-tests.py --retire-successful-test-artifacts --no-fail-fast`, with the
  private test installation) passed 10,035 tests in 96 test binaries, none failed
  (247 ignored); the CI lint (`cargo clippy --workspace --all-targets --locked
  --features midnight-acceptance/acceptance -- -D warnings`) passed; both installed
  qualification steps above passed.
- **Earlier on this machine** (before the Find change): every changed plugin workspace's
  tests and lint (archive, Source viewer, network filesystem, the filesystem API, the
  video plugin's Media Foundation build). The watch-tree test
  `fatal_session_retirement_suppresses_callbacks_and_delayed_flat_ack` failed once in a
  heavily loaded workspace run and passed 15 runs alone; it is watched under TEST-07 in
  the [backlog](../implementation-backlog.md).

Ubuntu 24.04 in WSL 2, toolchain 1.99.1:

- `cargo fmt --all -- --check` and the CI lint passed.
- **Full validation (`scripts/validate.sh`):** 11,915 tests passed. One failed, for its
  environment: `desktop::terminal_shell_tests::default_interactive_prompt_shows_user_host_and_updates_directory_without_path_evaluation`
  read bash's "no job control in background" notice from the validation's background
  shell; it passed three runs of three on its own. The video plugin's bundled build was
  skipped (no pinned FFmpeg prefix in this environment).
- **Video plugin with the distribution's FFmpeg and GStreamer:** five runs of its
  library tests at default parallelism, no hang; after the GStreamer sandbox fix, five
  runs passed 96 of 96.
- **Find change:** `cargo test -p midnight-engine --lib --test integration -- find`
  passed 22 and 127 tests in three runs (the Windows-only Find tests do not build
  here), and the lint of the engine and the filesystem host passed.

## Remaining risks

- **Move enumeration (finding 2).** A Linux Move now holds the names of the folder it
  enumerates, tens of MB for about a million entries; names added to that folder by
  others during the Move are no longer picked up (plain `readdir` never guaranteed it).
- **Idle tick (finding 7).** A state change that none of the wake sources covers would
  wait for the next window event; the known sources (layout, positions, document
  layout, image camera, delivery) are covered. Idle wakeups were not measured with a
  real window.
- **GStreamer frames (finding 63).** Each frame is still copied from the mapped buffer.
- **Denied folders (finding 1).** The plain-path comparison approximates NTFS case
  folding with Unicode lowercase, and a pane path written with 8.3 short names still
  differs from its canonical form.
