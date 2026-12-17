# Review of the changes since the 30 November review — 2026-12-03

## Scope

This review covered the 104 commits from `f363843d` (the last commit of the 30 November
review) to `061f1ae5` (3 December). Those commits changed 460 files: the 0.7.0 to 0.7.3
releases, Find speed, Compare directories, the file comparator's change-time recovery,
text size and syntax colours, the viewer's Exif panel, video playback and the Linux
desktop entry. Reviewers read each change by area, and every finding below was checked
against the code before it was fixed. Each fix was made by the role that owns the files,
and its tests are listed with it.

The review looked for:

- correctness and error-prone code;
- thread safety, lock scope and I/O admission;
- memory ownership and data-structure fit;
- performance on hot paths;
- obsolete code and tests;
- documentation that no longer matches the code;
- test run time.

## Findings

Severity is that of the defect before the fix.

### Engine

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Medium | `entry_sizes.rs` | A folder-size scan marked itself finished and then awaited room in the event queue. Aborted during that wait, the scan was recorded as finished, but its final sizes were never sent. | Fixed: `Outbox::send_marked` reserves queue room first, then marks the scan and queues the event with no await between them. |
| Medium | `find_worker.rs`, `find_predicate.rs` | On Windows a directory record can show a stale size, time or attributes (an open file, a hard link). Find matched on those record values without opening the file. | Fixed: a file is opened (`pin`) before an advanced filter tests its size, time or attributes (`CompiledExpression::reads_file_facts`), and before *Modified within*. |

### File comparison

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Medium | `revalidation.rs` | A change-time recovery ran inside the failed read: under the caller's I/O admission and the source's lock, with a re-read of every witnessed range in one go, so its length had no bound. | Fixed: a read or revalidation never recovers itself; it leaves a recovery pending and returns `Failure::Recovering`. The recovery runs in bounded steps outside the caller's admission and the lock: first revalidation and a fresh capture, then at most 512 KiB of witnessed ranges per step, each step under an admission of its own. The comparison worker runs one step per turn and takes its inputs between steps. After 250 ms the window says why the view waits. A read error on a capture that still validates is reported as it is, without a recapture. |
| Low | `text.rs`, `images.rs` | The text read's final revalidation, and an image session's validations when it opens and around each render, could recover without an I/O admission. | Fixed: each recovery step there takes its own admission. The image session now says where it holds none (`Source::validate_unadmitted`); beside its reads, the read's own admission covers a recovery. |
| Low | `revalidation.rs` | Every read was hashed (SHA-256) while the source's lock was held, including reads of sources that can never recover. | Fixed: the hash is computed before the lock is taken, and a source that cannot recover (a provider source, or one without a native revision layout) records no witness. Measured below. |
| Low | `compare-find-bar.slint`, `comparator.slint`, `lib.rs` | The Find bar's `clear` callback was wired, but nothing raised it. | Removed. |
| Low | `identity_lifecycle_tests.rs` | A test name said verification restarts; it continues. | Renamed `change_time_drift_during_whole_input_io_with_unchanged_text_continues_verification`. |
| Low | `find.rs`, `file-comparison.md` | The documentation said Escape in the Find field closes Find. The code closed Find only while the compared text did not have the keyboard, and otherwise closed the window. | Fixed: Escape closes the Find bar while it shows, whatever has the keyboard, and a second Escape closes the window. The documentation and the user guide say so. |
| Low | `text.rs` `highlight_sources` | The syntax colours copied each side's decoded text. | Fixed: the text is shared (`SharedText`, an `Arc<String>`). |

### Viewers and media

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Medium | `image_motion.rs` `content_target` | On a native window the wheel over the open Exif panel zoomed the photo instead of scrolling the panel. | Fixed: the viewer publishes the panel's rectangle, and a wheel inside it is left to the panel. |
| Low | `gstreamer/mod.rs` `last_before_target` | The seek-to-end fallback kept the latest of at most 4096 frames, so a longer group of pictures ended on a frame from its middle. Output already queued below the target was then returned at the target's time. | Fixed: the frames are bounded by `DecodeBudget`, as in the other decoders, and restoring the minimum drops queued output below the target. Linux only: verified by CI. |
| Low | `playback.rs`, `media_foundation/video.rs`, `ffmpeg/video.rs` | At the end of a stream, the held frame before the seek target was shown even when a frame at or after the target had already been shown. | Fixed: a `shown` flag, cleared on open and seek, as GStreamer already did. |
| Low | `image-decoder/src/lib.rs` | JPEG and WebP Exif data was extracted twice per decode. | Fixed: `orientation_and_exif` reads it once. |
| Low | `midnight-viewer-image/src/exif.rs` | A loop that cleared invalid fields could never run: each field is validated where it is read. | Replaced by a `debug_assert!`. |
| Low | `photo_details.rs` | A zero or tiny negative altitude read "-0 m above sea level". | Fixed: negative zero is normalised. |

### Main window

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Medium | `hot-paths-dialog.slint`, `hot_path_windows.rs` | With 13 or more Hot Paths, Alt+Down on the last visible row moved the path out of view and destroyed the focused row. No key reached the dialog until a click. A refused move left a pending focus request that took the keyboard later. | Fixed: a move returns the path's new row; the dialog scrolls it into view and holds the keyboard in its key router until the row is built. A refused move clears the request. |
| Medium-low | `find_log.rs`, `dialog_host.rs` | On Windows the Find Log opened without the keyboard: it is owned by the main window, which is not active when Find opens the log. | Fixed: `DialogHost::create_tool_from` activates the log while its Find window has the keyboard. No other dialog changed. |
| Low-medium | `presenter/find.rs` | Focus on a Find Log message about an archive member opened a folder that does not exist. | Fixed: when the search opened archives, Focus shows the archive in its folder. |
| Low-medium | `presenter/comparison.rs` | A stale Compare directories result kept both panels' compared views alive for the rest of the session. Every re-read compared all rows before checking that the result described that listing. | Fixed: a result that no panel can show again is dropped, and the listing is checked before the rows. |
| Low | `find_windows.rs` | The Find Log of an idle search did not follow theme, density or font changes. | Fixed. |
| Low | `presenter/comparison.rs` | A re-read that changed only a row the panel filter hid ended the comparison result. | Fixed: only the rows the comparison covered are compared. |
| Low | `presenter/comparison.rs` | Select differences during a background re-read showed a "try again" notice. | Fixed: it waits for the re-read, as Ctrl+F2 does. |
| Low | `user-guide.md`, `presenter/bookmarks.rs`, `desktop.rs` | The guide said Ctrl+Shift+0 assigns number 0 to a new path; it takes the tenth place. Moving a saved path to a new number said "Already in Hot Paths". A comment gave the toast's place and duration wrongly. | Fixed: the guide is corrected, the toast says "Moved to Hot Path N", and the comment is corrected. |
| Low | `midnight-core/src/compare.rs` | `CompareSide.selection_revision` was computed for every comparison and never read. | Removed, with its helper and the engine tests' initializers. |

### Platform

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Low | `midnight-elevation/src/windows.rs` `read_denied` | The access check used the plain path, which fails beyond `MAX_PATH`. | Fixed: it uses the verbatim (`\\?\`) spelling when there is one. |
| Low | `midnight-platform-linux/src/desktop_entry.rs` | Removing a stale per-user entry needed `renameat2(RENAME_NOREPLACE)`, which NFS, eCryptfs and FUSE refuse, so the entry kept hiding the system-wide launcher. A per-user entry that could not be read failed the registration even when a system-wide entry exists. | Fixed: a refused rename falls back to a hard link, which never replaces a name and removes the old name only while it still holds the same file. An unreadable entry beside a system-wide one is skipped. |
| Low | native filesystem plugin tests | The fixture folder fell back to `%USERPROFILE%\MidnightNativeFixtures`, which was not documented and whose base was never removed. | Fixed: it falls back to `midnight-native-fixtures` in the temporary folder, and the test guide says so. |
| Low | `content-reads.md` | A heading said *(Linux)* for a section that covers both systems. | Fixed. |

### Tests

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Low | `photo_panel_tests.rs` | The Escape check called the handler directly instead of sending a key. | Fixed: it sends a real Escape. |
| Low | `comparison_text_tests.rs` | The older-schema loop did not cover `comparison_line_endings`. | Fixed. |
| Low | `minimum_dialogs.rs`, `comparison_tests.rs`, `hot_path_window_tests.rs`, `native_filter_hotpath.rs` | Some assertions were weaker than their names: a path check that could not fail, a "selection changed" that changed nothing, stale-token moves that did not check the order, and a toast that was not checked. | Fixed. |
| Low | `tests/tooltips.rs` | The tooltip test placed a path under `temp_dir()` in the path bar. A longer TEMP (as `_build\tmp` in a deep worktree) made the tip taller and failed the test. | Fixed: a fixed path of the length CI used. |
| Low | `test-execution.md` | The TEMP fallback was described wrongly. | Fixed. |

## Open items

- **Snap licence.** `packaging/linux/snap.yaml` says `license: GPL-3.0-only`. Cargo, the RPM spec and the AppStream metadata say `GPL-3.0-or-later`. This is left for the owner to decide.
- **Image recovery inside a read.** A change-time recovery that starts beside an image session's read re-reads the witnessed ranges under that one read's admission, as the session cannot release it. This is bounded by what was read of the two image files.
- **Frames during a recovery.** While a source recovers, frames wait. A long exclusive I/O holder, such as a large copy, delays the comparison's repaint. The window says why after 250 ms and still takes Close and a new pair.

## Measurements

### Witness hashing

Dev test profile on Windows, two 256 MiB files that differ in one byte per 4 KiB,
`byte_scan_timing --ignored --nocapture`:

| Source | Best of six runs | Throughput |
| --- | --- | --- |
| Before: every read witnessed, hashed under the lock | 638 ms | 401 MiB/s |
| After: witnessed (a native capture that can recover) | 634 ms | 404 MiB/s |
| After: not witnessed (cannot recover) | 392 ms | 652 MiB/s |

The scan is single-threaded, so the hash costs the same wherever it runs. The lock is
now held only to insert the digest, instead of about 0.12 ms per 256 KiB block. Peak
memory was not measured on Windows.

### Test run time

The per-binary test times of the CI `check` jobs were compared:

| Run | Commit | Windows | Linux |
| --- | --- | --- | --- |
| 30 November | `781fab9d` | 260.2 s, 70 binaries | 152.6 s, 70 binaries |
| 0.7.3 release | `22d71726` | 209.4 s, 71 binaries | 152.6 s, 71 binaries |
| Last reviewed | `061f1ae5` | 260.0 s, 71 binaries | 223.0 s, 71 binaries |

Between `22d71726` and `061f1ae5` only the three comparator commits landed, and they
added tests to two small binaries. Yet the large binaries, whose tests did not change,
took 20–60 % longer on both systems. That is runner speed, not a test change. No binary
grew out of line with the others. The largest cost is still the `midnight-ui`
integration binary: 78–97 s on Windows CI, profiled in the 28 November pass.

## Validation

All commands ran on Windows from the worktree root, with `TEMP` and `TMP` under
`_build\tmp`.

- **Formatting:** `cargo fmt --all -- --check` is clean.
- **Lint:** `cargo clippy --workspace --all-targets --locked --features midnight-acceptance/acceptance -- -D warnings`
  is clean. The image and video plugins were linted in their own workspaces.
- **Source size:** `pwsh -NoProfile -File scripts/check-source-size.ps1` checked 3659
  files, all at most 100,000 bytes.
- **Targeted tests,** each crate's tests of the changed modules:

  | Crate and filter | Result |
  | --- | --- |
  | `midnight-core --lib` | 207 passed |
  | `midnight-engine --lib -- comparison outbox entry_sizes` | 71 passed, 2 ignored |
  | `midnight-engine --test integration -- find_ folder_sizes selected_folder_sizes` | 147 passed |
  | `midnight-platform-common --test integration -- filter_expression` | 17 passed |
  | `midnight-platform-common --lib -- comparison_text` | 4 passed |
  | `midnight-compare-engine --lib` | 209 passed, 5 ignored |
  | `midnight-image-viewer-host --lib` | 44 passed, 4 ignored |
  | `midnight-compare-ui --test integration` | 20 passed |
  | `midnight-viewer-ui --lib -- photo_panel` | 3 passed |
  | `midnight-viewer-engine --lib`, the photo-details tests | 5 passed |
  | `midnight-elevation --lib -- read_denied verbatim` | 3 passed |
  | `midnight-ui --lib -- hot_path comparison find_log find_window find_tests find_feed bookmark dialog_host tree_comparison selection` | 307 passed, 4 ignored |
  | `midnight-ui --test integration -- tooltips hotpath minimum_dialogs` | 31 passed |
  | Image decoder and image viewer plugins | 30 and 6 passed |
  | Video plugin: unit, `playback`, `media_foundation` | 58, 16 and 10 passed, 1 ignored |
  | Windows native filesystem plugin, all tests | passed |

  The `midnight-ui` integration binary also ran once in full: 1309 passed. The only
  failure was the tooltip test fixed above, which then passed.
- **Fails without the fix:** checked by reverting the fix, for the Exif panel's wheel,
  the long-path access check, the image session's admitted recovery and the
  main-window behaviour fixes (Hot Paths keyboard, Find Log keyboard, Focus and
  restyling, and the three Compare directories fixes).
  The other new tests were not run against the old code. What they assert shows what
  the old code did differently.
- **Linux:** in WSL, `cargo test --locked -p midnight-platform-linux --lib -- desktop_entry`
  passed 10 tests, and that crate's clippy was clean. The video plugin's GStreamer and
  FFmpeg changes need their development libraries, which are not installed there, so CI
  checks them. Nothing else ran on Linux before CI.
- **Not run:** the acceptance suite and full workspace test runs.
