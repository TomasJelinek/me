# Review of the plugins, the public APIs, the audio output and the host crates — 2026-12-04

## Scope

The [3 December review](2026-12-03-review-since-nov-30.md) covered the changes since
30 November. This pass read whole crates that no review record covered before. Each
was read line by line for:

- correctness and error-prone code;
- thread safety and lock order;
- memory ownership, `unsafe` code and bounds on untrusted input;
- data-structure fit and hot paths;
- obsolete code and tests;
- documentation that no longer matches the code.

| Area | Crates |
| --- | --- |
| Filesystem plugins | `plugins/midnight-filesystem-network`, `plugins/midnight-filesystem-native-linux`, `plugins/midnight-filesystem-native-windows`, `plugins/midnight-fs-archive` |
| Audio output | `crates/midnight-media-output` (WASAPI and ALSA) |
| Public APIs and SDKs | `api/`, `filesystem-api/`, `worker-api/`, `thumbnail-api/`, `image-viewer-api/`, `web-viewer-api/` |
| Second pass: host crates no record read in full | `midnight-plugin-host`, `midnight-thumbnail-host`, `midnight-media-host`, `midnight-viewer-render`, `midnight-image-viewer-host`, `midnight-native-filesystem-host`, `midnight-filesystem-host`, `midnight-web-viewer-host`, `midnight-worker-platform` (with `plugins/midnight-filesystem-native-macos`), `midnight-office-preview`, `midnight-ui-bindings`, `midnight-platform-common`, `midnight-ui-input` |

Every finding below was checked against the code before it was fixed. The host copies
of shared Linux code (`crates/midnight-platform-linux`) and the five host sites of one
Windows pattern were fixed with their plugin counterparts. The public API and SDK
findings waited for the owner, who approved them; they were released as patch versions
(see [Public APIs and SDKs](#public-apis-and-sdks)).

## What was sound

- **Audio output:** COM initialisation is balanced, `S_FALSE` included, and interfaces
  are released in order. The sinks are `!Send`, and render-packet sizes stay within the
  padding and `MAX_DEVICE_FRAMES`. The ALSA signatures match the C ABI. Every native
  allocation has one owner and is freed on every failure path. The playout counters
  cannot underflow.
- **Filesystem plugins:** the `unsafe` blocks, descriptor and handle ownership, rename
  protocols, listing and read paths, variable-length rename buffers and directory-record
  parsing. The network plugin's GIO and MPR buffers and its lock order are sound. In
  the archive worker, the decoding window, TAR walk, 7z header and dictionary limits,
  ZIP duplicates, names, timestamps and cancellation are sound.
- **Public APIs:**
  - The C headers match the Rust structs, which hold no `bool` or enum.
  - Every FFI entry is under `catch_unwind`, and lease and buffer charges are released
    exactly once.
  - Every wire length is checked before allocation, in the MWS1/MWS2, MIV1, MWV1 and
    thumbnail codecs.
  - On Windows the worker sandbox checks its AppContainer and job limits; on Linux the
    seccomp filter checks the architecture first.
  - No use-after-free, double free or unbounded allocation was found.

## Findings

Severity is that of the defect before the fix.

### Archive worker

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Medium | `sevenzip.rs` `probe` | 7-Zip AES has no password verifier, and the unlock check accepted any password whose decoded first bytes came out. A wrong password unlocked an AES block stored without compression (`7z -mx0 -p`) every time, and LZMA blocks sometimes. Reads then failed their CRC after staging had begun, as a damaged archive, without asking again. | Fixed (`1aec4542`): unlock decodes up to 1 MiB of the first member of each checked block and needs its CRC-32 when the member fits. Encrypted data that fails its checks later says that the password is wrong or the archive is damaged. |
| Medium | `sevenzip.rs` `retention` | The retention window was refilled with members the host had already received. Reading a solid block from its end decoded the whole block for almost every member. | Fixed (`1aec4542`): delivered members are passed over. |
| Low | `streams.rs` | A `.gz` or `.tar.gz` with zero bytes after its last member (a tape's or a blocked device write's padding) did not open. `flate2`'s `MultiGzDecoder` took the zeros for another member's header. | Fixed (`16cf7459`): members are read one at a time. Zeros after the last one end the stream; any other trailing byte is corrupt. |
| Low | `tree.rs` `compression` | Unreadable members' method names were found by a linear scan per member, and a name past the `u16` index was still kept. | Fixed (`16cf7459`): a map finds them, and names past the index are not kept. |
| Low | `SECURITY.md`, `filesystem-api.md` | The documents said the 7z decoder keeps one unwiped copy of the password for the mount. It gets one per unlock check and block decode, and `sevenz-rust2` caches the last derived AES key until the worker exits. | Fixed (`16cf7459`): both documents say so. |

### Network Neighborhood plugin

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Medium | `wsd.rs` `post` | The metadata request set a timeout per read, so a responder that sent a byte just inside each timeout held a discovery thread for hours. That held one of the two discovery permits, and two such listings made Network listing and activation busy. | Fixed (`22199dd5`): one deadline covers the whole reply. |
| Low-medium | `windows.rs` | Windows reports error 6118 only after its provider has waited about ten seconds, the request's whole budget. The WS-Discovery fallback then failed at once as timed out. | Fixed (`22199dd5`): the fallback renews the deadline by 5 seconds (`Context::renew`, which never shortens one). |
| Low | `wsd.rs` | Answers are not authenticated. One host could name all 64 computers a discovery reads, and could point metadata requests at any address, this computer's loopback included. | Fixed (`421dbcf7`): answers from one address name at most 4 computers, and only the answering address is asked for its metadata. |
| Low | `catalog/listing.rs` | A live listing that reported a target twice failed as a whole with SourceChanged. | Fixed (`421dbcf7`): the repeat is passed over. Only 4096 repeats in a row still fail. |

### Native filesystem plugins and the host

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Medium | `volume_information.rs` (plugin and host) | Volume Information matched the mount line by mount ID and device. A Btrfs or bcachefs subvolume's objects report the subvolume's anonymous device, not the superblock's, so Fedora's and openSUSE's default root showed no mount, filesystem or source. | Fixed (`8191bbcd`): the held descriptor pins the mount, whose ID is not reused while it is held, so the ID alone identifies it. |
| Low (soundness) | `rename_native.rs` (plugin); five host sites | `FileStandardInfo` was read into windows-sys's `FILE_STANDARD_INFO`, whose BOOLEAN members are Rust `bool`. A driver or SMB server byte other than 0 or 1 there would be undefined behaviour. | Fixed (`5f78732f`): a layout with byte members, checked against the SDK struct by const asserts (host: `file_standard.rs`). |
| Low-medium | native Windows plugin | Stat, list, open, read and rename could raise the system's modal "no disk" dialog on a worker thread, for example for an empty card reader. Only volume details and the storage kind suppressed it. | Fixed (`5f78732f`): each call suppresses it on its own thread (`quiet_media`). The process error mode stays the default, because programs the application starts inherit it. |
| Low | `rename_native.rs` `local_fixed_ntfs` | A recoverable replace took the drive type of the drive letter, so a removable volume mounted at a folder of `C:` counted as fixed. | Fixed (`5f78732f`): the drive type of the volume holding the folder (`GetVolumePathNameW`). |
| Low (perf) | `system.rs` `open_path` (Linux plugin) | Every validation, run around each read, walked the path one `openat` per component. | Fixed (`ea740691`): a path shorter than `PATH_MAX` opens in one call, which the kernel resolves the same way; longer paths are still walked. |
| Low (perf) | `drive_names.rs` (plugin and host) | Drives that share a name took one more folder per round, down to the whole path, each round renaming every crowded drive. | Fixed (`ea740691`): after 8 folders a still-shared name shows the whole path. |

### Audio output

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Behaviour gap | `midnight-media-output`, `playback.rs` | When a video's audio device goes away, playback ends with the device's error. On Windows a new default output does not move the sound. Neither was documented. | Documented (`5f78732f`), then fixed with the owner's approval (`5f4eb87e`): the session opens the default output again and continues from the last position the lost device confirmed; if no output opens, or reopened outputs are lost three times without playing, the video continues without sound and the status line says why. ALSA's `ENODEV` counts as device loss. |

### Public APIs and SDKs

Fixed after the owner's approval, as patch releases whose wire formats are unchanged:
worker SDK 0.2.1, thumbnail API 0.1.1 and SDK 0.2.1, image viewer API 0.5.1 and SDK
0.6.1, web viewer API and SDK 0.4.1 (`b6ba29e3`); archive worker API 0.5.1 and the
native filesystem plugin API and SDK, still 0.2.0 path crates (`039ed0fd`); viewer
plugin API 0.2.1 and SDK 0.2.2 (`642503ce`). The texts these releases left behind
followed in `40b08fa9`.

| Severity | ID, where | Finding | State |
| --- | --- | --- | --- |
| Medium (perf) | W4, native filesystem SDK `content.rs` | The SDK validated a native reader before and after every 256 KiB chunk. On Windows each validation reopens the file by name: two path opens and four metadata queries per chunk. | Fixed (`039ed0fd`): one validation, after the read, against the snapshot taken at open. |
| Medium (latent) | AP1, viewer SDK | A viewer that kept a `Content` or `Context` in itself never became destroyable: `Viewer` had no shutdown hook, and the host retried every 10 ms. No shipped viewer did this. | Fixed (`642503ce`): `Viewer::shutdown`, a default no-op that `begin_shutdown` calls once, outside the gate. |
| Low (Linux) | WK1, worker SDK | The sandbox set hard resource limits to its own values. In a session whose inherited hard limit is lower, every worker failed to start. | Fixed (`b6ba29e3`): each limit is `min(value, inherited hard limit)`, soft and hard. |
| Low | FS2, filesystem plugin SDK `reply.rs` | Dropping an unpublished reply ignored a failed rollback, though a failed rollback must stop admission. | Fixed (`039ed0fd`): the instance is poisoned and admits no further work. |
| Low | FS3, `ffi.rs` | A caught panic payload was dropped outside the guard; a payload whose `Drop` panics would unwind across the C boundary. | Fixed (`039ed0fd`): the payload is forgotten. |
| Low | FS4, archive worker API `wire.rs` | An Unlock frame read under protocols 1–3 was not secret, so refused password bytes were freed unwiped. | Fixed (`039ed0fd`): an Unlock frame is secret by its tag byte alone. |
| Low | FS5, plugin API | An unknown value inside a known message decoded as Unsupported, like a missing service. | Fixed (`039ed0fd`): it is Malformed; only an unknown operation or response tag is Unsupported. |
| Low | FS6, FS7, plugin API | No compile-time layout checks; two `unsafe` blocks without SAFETY comments. | Fixed (`039ed0fd`): const asserts on sizes, alignments and offsets; SAFETY comments. |
| Low | FS8, FS10, archive worker API | An unused `VERSION` constant; `zeroize` not pinned. | Fixed (`039ed0fd`): removed; pinned `=1.9.1`. |
| Low (perf) | FS9, archive worker codec | A frame was written without reserving its buffer and with two writes. | Fixed (`039ed0fd`): one write into a buffer reserved up front. The read path keeps its zero-filled frame, for secret hygiene. |
| Low | plugin API `rename.rs` | Reserved Windows device names with trailing spaces before the extension (`CON .txt`) and `COM0`/`LPT0` were accepted. | Fixed (`039ed0fd`). |
| Low | `filesystem-api/PROTOCOL.md` | The unlock text omitted the 7z block check. | Fixed (`039ed0fd`), with the pending REL-01 texts. |
| Low | AP2, AP5, viewer SDK reply path | A reply's buffer was retained before the read was found pending, so a late reply under a full lease budget was retried; a reply that failed to decode left the read pending while the host took it as consumed. | Fixed (`642503ce`): a reply is matched first. One naming another session or generation is `INVALID` and leaves the read pending, as the released-SDK conformance test requires; any other bad reply consumes the read and fails its request. |
| Low | AP3, viewer SDK | `drain` took an event before `pump`; a panicking plugin destructor in `pump` lost it. | Fixed (`642503ce`): `drain` and `release` run `pump` under `contain()`. |
| Low (perf) | AP4, viewer SDK outbox | `emit` validated again a payload that encoding had validated. | Fixed (`642503ce`). |
| Nit | viewer plugin API `Header::validate` | Another ABI major was reported `INVALID` when its size was too small. | Fixed (`642503ce`): `INCOMPATIBLE` first. |
| Nit | WK2, worker SDK | A positive seccomp TSYNC return was reported as a stale OS error. | Fixed (`b6ba29e3`). |
| Low (perf) | TH1, WV1/IV1 | `write_message` copied a frame's pixels into a payload buffer (thumbnail), or made 4 to 7 writes per message (image and web viewer). | Fixed (`b6ba29e3`): one write per message, a second for raw bytes. |

### Tests

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Low | `options_support.rs` | The acceptance settings store kept a delay that no test set. | Removed (`0fe929ab`). |
| Low | `tests/streams.rs` (archive) | The stream tests covered XZ, BZIP2 and Zstandard but not GZIP. | Fixed (`16cf7459`): GZIP is in each of them, with the padding test. |

## Second pass: host crates

Nine read-only reviewers read the host crates in the scope table that no record had
read in full; each finding was checked against the code before it was fixed.

| Severity | ID, where | Finding | State |
| --- | --- | --- | --- |
| High | T1, thumbnail host `FrozenSource` | The pinned capture forwarded every source method but `persistable`, so thumbnails of files read through an authorized (elevated) source reached the persistent disk cache. | Fixed (`a06f9ec7`); the test runs its source through the production pin and fails without the fix. |
| Medium | PH1, plugin host | A destroy answered with anything but `NOT_QUIESCENT` was retried every 10 ms for ever. | Fixed (`a06f9ec7`): fatal. |
| Medium | NF1, native filesystem host | Viewing a Find result refused it when only its change time had moved (endpoint protection tags a file within a second of a read). | Fixed (`10319660`): as every other Find revalidation, a change time that alone moved is accepted. |
| Medium | WP1, worker platform (Linux) | Browser teardown had no shared bound: a broker in uninterruptible sleep held the viewer's worker for ever. | Fixed (`524d21a7`): every wait after the cgroup's first termination shares one 2 s bound, as on Windows. |
| Medium | UI1, `midnight-ui` Find window | The window placement replaced the dialog's native scroll filter (Slint keeps one per window), so Find windows lost touchpad momentum and wheel smoothing. | Fixed (`1e0e7c82`): the one filter shows events to observers first. |
| Medium (perf) | VR1, viewer render row groups | Each row added to a group recounted its spans and styles: rows × spans. | Fixed (`b38af92c`): two binary searches; 166 → 49–54 ms and 383 → 38–43 ms on the measured pages. |
| Medium | OF1–OF3, office preview | A sheet page parsed its whole worksheet; the namespace budget counted declarations out of scope; a text-heavy window refused the page. | Fixed (`a233135c`), with OF4–OF9 (tab stop definitions, ODP notes, damaged members, interrupted tokens, dead checks). |
| Low–medium (perf) | T2, VR4, thumbnail and image viewer hosts | A pinned read validated by path before and after a read that validates its handle itself: three opens per read. | Fixed (`a06f9ec7`, `895c3c03`): the read alone, then a comparison with the pinned revision. |
| Low | PH2–PH4, PH6, PH9, plugin host | A panic in a content read ended the dispatch thread; rejected requests lost their status; the idle poll ran every 250 ms for ever; dead code. | Fixed (`a06f9ec7`); the idle poll backs off to 4 s. PH7, SAFETY comments: `af29334e`. |
| Low | NF3–NF6, native filesystem host | A panicked plugin was reported as invalid data; the first Network page was not held to one entry; a test slept 50 ms. | Fixed (`10319660`). |
| Low | WV-F1, WV-F2, web viewer host | An invalid command stopped the whole session; a session closed during validation still launched Chromium. | Fixed (`ac8a3bed`). |
| Low | FH-F3, F7, F8, filesystem hosts | A staging reply was written to the worker's pipe under the staging lock; manifests accepted `.` and `..` as ids; `measure_navigation` with no run panicked. | Fixed (`76d35837`). Docs F5, F6: `097b9d09`. |
| Low | WP6, WP7, WP9–WP11, worker platform | The private cache root accepted an ancestor another account could change (the browser opens its profile by path); a missing cgroup control was not named; a new browser temporary folder whose metadata could not be read stayed; `unsafe` blocks without SAFETY comments; the macOS plugin's notice named an old API. | Fixed (`524d21a7`); the AppContainer profile retry test records its back-off instead of sleeping 1.2 s. |
| Low | T3–T5, T7–T11, thumbnail host | A cleared cache refilled the view in hash order; a panicked job never completed; retries never reset after a success; a failed recency touch failed a memory hit; frames were cloned. | Fixed (`febe2787`); two slow tests went from 0.71 s and 0.11 s to 0.01 s. Docs: `5bb2c5e0`, `c3d9b17a`. |
| Low (perf) | M1'–M3', media host | The supervisor woke every 100 ms while idle and on every pipe call; a failed pin release replaced the launch error. | Fixed (`f5fa670a`): idle back-off from 100 ms to 1.6 s. |
| Low | VR2, VR3, VR5, VR7, viewer render | Reused row groups were copied on every refill; an underline at a fractional row was 2 px thick; per-run style walks. | Fixed (`b6fb9a98`): a group that stays in place is shared (a restyle 16–19 → 2–4 ms); decorations snap to whole rows. Docs VR8, VR9: `614d5575`, `895c3c03`. |
| Low | PC1–PC5, PC7, PC8, platform common | A settings save did not flush its folder on Linux; icon snapshots were scaled in straight alpha (dark fringes); temporary files of interrupted saves stayed; tab maps accepted duplicate keys. | Fixed (`98dc2356`); a folder that cannot be listed still takes a save (`f622d541`). |
| Low | UI2–UI6, N1, N2, `midnight-ui-input` | Unnamed function keys were captured as shortcuts; the touchpad observer walked the item tree per finger report; a huge glide scale panicked. | Fixed (`246e4da1`); docs `31e903ad`. |
| Nit | OF10, `midnight-ui-bindings` | The build reran when `SLINT_STYLE` changed, though the style is fixed. | Fixed (`9984895e`). |

Rejected: VR6 (a scoped thread per image exchange is needed to stop it on a deadline or
cancellation; it costs 215 µs per exchange) and PC6 (colour promotion on every load is
by design and documented).

## Open items

- **API releases:** SDK-03 (the viewer SDK's host test fixture still unwraps inside its
  `extern "C"` schedule callback) and SDK-02 (not in web viewer 0.4.1) stay in the
  [backlog](../implementation-backlog.md); PROC-01 is overdue, since worker SDK 0.2.1
  shipped without its decision.
- **Row groups that move** (VR2, SCROLL-02) are still copied and broken into lines at
  their new place: parley keeps shaping and lines in one layout. Sharing them needs a
  viewer engine API change.
- **parley 0.11** (SCROLL-02): its glyph run iterator is quadratic in the colour spans of
  a run (190–240 ms for 9,000 characters in 3,000 spans). Upstream, not changed here.
- **Plugin host, not changed:** PH5, one lock of the cookie registry per callback. It is
  uncontended, and the integer cookies keep native pointers out of the callback ABI.
- **Btrfs labels.** A Btrfs subvolume's device has no udev record, so Volume
  Information and the drive bar show no label for it.
- **Snap licence:** `packaging/linux/snap.yaml` says `GPL-3.0-only` by the owner's
  decision: the binaries are conveyed under GPL v3 (Slint's GPL-3.0-only branch), while
  the project's source is GPL-3.0-or-later ([dependency policy](../dependency-policy.md)).

## Fixed after this record

Findings that this record first left open, each fixed with a test that covers it:

- **T6, thumbnail host** (MEDIA-05, `4c228986`): a native file that is missing or
  refused was retried twice, because the capture wrapper dropped the error kind. The
  kind now reaches the thumbnail host, which does not retry it.
- **NF2** (VFS-01, `a63f19d9`): a prepared rename whose plugin call failed with a plain
  status kept its mount, as if the failure might have published something. It now
  closes what it opened; a failure status that carries output is reported as invalid.
- **WP8** (WORKER-02, `8d3610ce`): private folders granted Owner Rights and SYSTEM only.
  They are now owned by and granted to the user by name, and SYSTEM; folders that an
  earlier version made still open. The elevated case itself was not reproduced, since
  this review runs nothing elevated, and a folder an earlier version made in an
  elevated run stays as it was.
- **WP4 and WP5** (WORKER-01, `27d47c01`): the first browser a process starts ends and
  removes the browser cgroups and temporary folders that crashed processes left, and
  the Linux broker no longer inherits descriptors without close-on-exec. Verified in
  WSL: worker platform lib 72 passed, 3 ignored; clippy clean.
- **PH10, plugin host** (`f639ef23`): a load and every trusted executable capture walked
  the installation's folders up to three times. The package walk covers the separate
  library, package and executable checks, so they were dropped: one walk costs about
  0.2 ms on Windows at depth 12, a single object's check 15 µs. Windows: plugin host
  lib 147 passed, 8 ignored; real plugin loads 7 passed; native filesystem host 164
  passed. WSL: plugin host lib 91 passed, 6 ignored.
- **WP2 and WP3, macOS native plugin** (PLAT-01, `8c3a913c`): a link to a folder took
  its parent's `statfs` for storage kind, capacity and volume information, and the
  traversal opened the folders above a path read-only. The last component is now
  followed, and the folders above it are opened with `O_SEARCH` (search permission
  only, on macOS 13 and later). Two Darwin-only tests cover them; fmt and strict Clippy
  pass for the host and both Darwin targets, and the portable tests pass (6). The
  Darwin tests have not run on macOS, which no machine here offers.
- **VR3 pixels** (VIEW-13): compared on Windows in `viewers_selection` with the fill from
  before VR3 (runs `20261204-130532` before and `20261204-125851` after): 124 of 127
  screenshots are identical; in the three with struck text each strikethrough over the
  selection covers one pixel row instead of two
  ([viewer acceptance](../developer/acceptance/viewers.md#selection-and-copy), S7).

## Validation

Windows commands ran from the worktree root, with `TEMP` and `TMP` under `_build\tmp`.
Linux commands ran in WSL (Ubuntu 24.04) on a clone of the same tree.

| Suite | Result |
| --- | --- |
| Archive worker, all tests | 32 unit and 70 integration tests passed, 7 ignored |
| Network Neighborhood plugin, all tests (Windows) | 51 unit, 18 paging and 6 other tests passed, 3 ignored |
| Native Windows plugin, all tests | 51 passed, 4 ignored |
| `midnight-platform-windows --lib -- file_standard finalization_removes hardlink_alias classic_disposition actual_hard_link_aliases` | 7 passed |
| Linux: `midnight-platform-linux --lib -- volume_information drive_names` | 15 passed |
| Linux: native Linux plugin, all tests | 127 passed, 1 ignored |
| Linux: Network Neighborhood plugin, all tests | 77 passed, 2 ignored |

Clippy with `-D warnings` was clean for each changed crate and plugin workspace on its
platform, and formatting was clean.

**Fails without the fix:** the GZIP padding test was run against the old code and
failed. The other new tests were not run against the old code; what they assert shows
what the old code did differently.

**Test run time:** the new tests are fast. The slowest is the byte-at-a-time metadata
reply test, which ends at its 150 ms deadline. Each changed suite ran in under 1.1 s
of test time, excluding the build. The 37 new tests of the 3 December record whose
binaries were not built here were read instead: none sleeps for a fixed time, the
longest deliberate wait is 40 ms, and their clocks are virtual or simulated.

### After the API releases and the second pass

These ran after the API releases (`642503ce`) and the second-pass fixes, on Windows
unless they name WSL. The plugin steps used `scripts/validate.ps1 --only` with the
steps named below, which packages fresh SDK bundles from the tree and removes them
afterwards; the image steps ran online, to fetch the pinned dav1d sources and tools.

| Suite | Result |
| --- | --- |
| Validation: image viewer with its decoder (`viewer-image`) | 100 passed |
| Validation: image thumbnailer (`thumbnail-image`) | 24 passed |
| Validation: source viewer (`viewer-source`) | 202 passed, 3 ignored |
| Validation: PDF viewer (`viewer-pdf`) | 10 passed |
| Validation: HTML viewer (`html-viewer`) | 76 passed, 1 ignored |
| Validation: archive worker (`archive`) | 105 passed, 7 ignored |
| Basic and Markdown viewers, against a bundle of plugin SDK 0.2.2 as released | 47 and 118 passed |
| Plugin conformance, Windows and WSL | Passed |
| WSL: worker, thumbnail, image viewer, web viewer, filesystem and plugin API workspaces, tests and Clippy; worker Linux limits; native Linux plugin | Passed |
| Native Windows plugin; Network Neighborhood plugin | 69 and 75 passed; Clippy clean |
| `midnight-native-filesystem-host`, `midnight-filesystem-host`, `midnight-image-viewer-host`, `midnight-web-viewer-host`, `midnight-worker-platform` | 162, 140, 46, 93 and 69 passed |
| `midnight-plugin-host`, with a private install root for its installed-plugin tests | 148 passed, 8 ignored, 12 s |
| `midnight-thumbnail-host` | 83 passed, 16 ignored, 8 s |
| WSL: `midnight-media-output` and `midnight-media-host` (M1) | 6 passed, 2 ignored; 29 passed |
| `--smoke-test` and `--ui-smoke-test --software` of a debug build | Both exit 0 |

Clippy with `-D warnings` over the application workspace (with the acceptance feature),
formatting and the source-size check were clean.

**Not run:** the video thumbnailer, since no FFmpeg build is installed here; the
acceptance suite, so no viewer screenshot was compared against VR3 at the time (VIEW-13;
compared afterwards, above); full validation of either platform.
