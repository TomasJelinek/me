# Review of the changes since the 4 December review — 2026-12-05

## Scope

The 68 commits after `31e903ad`, up to `8d08ee9a`: the changes made after the
[4 December reviews](2026-12-04-review-plugins-and-apis.md): the video player and its
helpers, Office and Markdown previews, the viewer's and comparison's Find bar and
scrolling, the Explorer UI, presenter and engine, the updater, the installer, the public
APIs and SDKs and the platform fixes. Each area was read line by line for:

- correctness and error-prone code;
- thread safety, lock order and cancellation;
- data-structure fit and hot paths;
- duplicate, obsolete and dead code and tests;
- documentation that no longer matches the code.

The tests were timed in a separate [test time survey](2026-12-05-test-time-survey.md).

It then read again the fixes of earlier commits that no review had cited
([coverage of the branch](#coverage-of-the-branch)), and made the changes the owner
asked for after the first findings: MEDIA-06 and MEDIA-07 ([video](#video)) and REL-01
([APIs](#apis-sdks-and-platform-fixes)).

| Area | Code read |
| --- | --- |
| Video host | `midnight-media-host` (video session, transport), the viewer engine's video actor, the viewer UI's media bar |
| Video helpers | `plugins/midnight-thumbnail-video` (Media Foundation, FFmpeg and GStreamer helpers, playback session) |
| Office and Markdown previews | `midnight-office-preview` (DOCX, XLSX, PPTX, number formats), `plugins/midnight-viewer-markdown` |
| Viewer and comparison UI | `midnight-viewer-ui`, `midnight-compare-ui`, `midnight-compare-engine`, `midnight-ui-input`, their Slint files |
| Explorer UI, presenter, engine, update | `midnight-ui` (presenter, command line, toolbar), `midnight-engine`, `midnight-explorer` (start, updates), the MSI |
| APIs, SDKs and platform fixes | `api/`, `filesystem-api/`, `thumbnail-api/`, `image-viewer-api/`, `midnight-plugin-host`, `midnight-worker-platform`, `midnight-platform-windows`, `plugins/midnight-filesystem-native-macos` |
| Scripts | `scripts/tests` |
| Re-read fixes | The commits named under [coverage of the branch](#coverage-of-the-branch), in the engine's comparison and Find, the compare engine, the presenter, the Linux platform, the Source viewer, the web viewer API, the video helpers and `plugins/image-decoder` (SVG) |

Every finding below was checked against the code before it was fixed. Severity is that
of the defect before the fix.

## Coverage of the branch

The branch had 1,995 commits before this review's own. They were read as follows.

| Commits | Count | Read by |
| --- | --- | --- |
| Up to `c142b81b` (4–30 November) | 1,735 | The earlier reviews, ending with the three review waves of `c142b81b` ([engine](2026-11-30-review-engine.md), [Explorer](2026-11-30-review-explorer.md), [UI presenter](2026-11-30-review-ui-presenter.md), [Windows](2026-11-30-review-platform-windows.md) and [Linux](2026-11-30-review-platform-linux.md) platforms, and the plugin reviews of 30 November). They read whole crates as they stood, not commit by commit, and kept no per-file ledger, so this record cannot list which file each read. |
| `c142b81b..f363843d` | 30 | No record cited 24 of them. Eleven were read again now (`fe362583`, `2660b308`, `5421508d`, `111ab862`, `175b9186`, `474623b3`, `1203b27f`, `14e5ac58`, `3935fd53`, `d1191422`, `aec88046`), and the two video commits (`667118f8`, `3de758eb`) with the video helpers; `3c003058`, `c0418012` and `77dcf889` lie in crates read whole on 4 December; the other eight change only documents, versions or tests. |
| `f363843d..061f1ae5` | 104 | The [3 December review](2026-12-03-review-since-nov-30.md). |
| `061f1ae5..31e903ad` | 38 | The [4 December reviews](2026-12-04-review-plugins-and-apis.md) and the [MSI and update review](2026-12-04-review-msi-updates.md). Six fixes of the 3 December review that no record cited (`48c30941`, `75858d30`, `40b28ed3`, `322ab91c`, `53ac547b`, `3b42d57f`) were read again now. |
| `31e903ad..8d08ee9a` | 68 | This review ([findings](#findings)). |
| After `8d08ee9a` | — | This review's fixes, listed with their findings. |

## Findings

### Explorer UI, presenter, engine and update

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| High | `midnight-ui` `command_line.rs` | Ctrl+Enter on Linux inserted a name that begins with `~`, `#` or `=` without `./`, so the shell expanded it: a file named `~` after `rm -rf ` became `rm -rf ~`. A file inserted after `sudo`, `xargs`, `time`, `then` and other words that run the next word was inserted bare, so a program of the search path ran instead of the folder's file. | Fixed (`edf632a7`). |
| Medium | `midnight-ui` `archives.rs` `refresh_all` | Refresh re-read the other panel even where that lost what it showed: an archive (its size scan and the marks waiting for it), rows the authorization helper read, and Find results still being prepared. | Fixed (`8e2b2805`): Refresh in that panel still reads it again. |
| Low | `copy_dialog_destination.rs` | A single file's new name was checked only after its missing folder had been made, so Copy made a folder for a name that the transfer then refused. Three copies of the Windows name check disagreed on `COM0`/`LPT0`, streams and spaces before the dot. | Fixed (`133f1dec`): `midnight_core::is_windows_file_name` and `is_windows_device_name` replace the three; the dialog checks the name first. |
| Low | `engine_commands.rs` | A malformed `EnqueueTransferAs` that wrapped a command other than a Copy reached the router's `unreachable!`. | Fixed (`b6628917`): refused intact at the sender. |
| Low | `copy_dialog.rs` | The create-folder question survived another note shown in its place, so OK made the folder without the question on screen. | Fixed (`b6628917`): another note withdraws it. |
| Nit | `main.rs` | A start that an update in progress turned away exited with status 0. | Fixed (`b6628917`): 75 (`EX_TEMPFAIL`). |
| Nit | `shared-toolbar.slint` | A press on the toolbar's right end could show the last page's first button cut. | Fixed (`b6628917`), with a test through three sizes and both densities. |
| Nit | `docs/developer/acceptance.md` | The `panels_paths` scenario listed a toolbar Parent button that no longer exists. | Fixed (`b6628917`). |

### Viewer and comparison UI

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Medium | `midnight-compare-ui` `text.rs` | Find and the difference jump revealed a column on a line that tabs make wider than the longest line in bytes, but the sideways scroll's end was not widened first, so the match stayed off screen. | Fixed (`875c62eb`). |
| Medium | `scroll_parity_tests.rs` | The horizontal bar's scroll test waited on the vertical position only and could fail as `8d08ee9a`'s did. | Fixed (`875c62eb`): it waits for the painted share. |
| Low | `midnight-compare-ui` `lib.rs` | Space or Backspace before the first comparison was shown claimed that stepping was unavailable. | Fixed (`875c62eb`). |
| Low | comparison steps | Preparing the steps of a 100,000-file folder took 26.1 ms on every opened comparison. | Fixed (`875c62eb`): 11.5 ms. |
| Low | comparison stepping | A step to an unreadable file shows the chooser, and a step to an externally compared pair closes the window; neither was documented. | Documented in the user guide (`875c62eb`). |
| Nit | `comparator.slint` | `shown-horizontal` was read only by tests. | Removed (`875c62eb`). |
| Nit | docs, `viewer-media-controls.slint` | The full-screen Escape order omitted Find and the copy stop; the full-screen button's tooltip named Alt+Enter though the key can be changed. | Fixed (`b6628917`). |
| Low | `comparator.slint` | The horizontal bar's row came and went with the bar, so the bar appearing resized the text, sent new geometry and ended a drag of the vertical bar. | Fixed (`f5fcceb4`): text and byte views keep the row, as the viewer does; a pair that fits gives up 18 pixels. |
| Low | Find bar | The viewer did not search again when Aa or Whole words changed; a step to the next pair in the comparison cleared the query and closed the bar, because steps reuse the new-comparison input. | Fixed (`f5fcceb4`): the comparison's step forgets only the match. The viewer keeping its match when the bar closes, which the comparison and the output window clear, is by design: the match is the viewer's selection. It is now documented. |
| Nit | four Find crates, `midnight-viewer-ui`, `midnight-compare-ui` | Four copies of whole-word Find's word characters and two of the touchpad momentum position. | Fixed (`f5fcceb4`): `midnight_core::word_character` and `midnight_ui_input::momentum_position`; the viewer engine no longer depends on `unicode-segmentation`. The canvas phase formula stays in both Slint files: Slint cannot convert logical to physical lengths in a global. |
| Test gap | comparison Find | No window-level test typed Space or Backspace into the Find field, which the comparison otherwise takes for stepping through files. | Fixed (`f5fcceb4`): the Find test types both. A step to a file that vanished meanwhile remains untested at window level. |

### Video

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Medium | `video_session.rs` `next_request` | PCM credit filled the host's sound queue to capacity, after which a frame was asked for only once per device period: about 40 frames a second with 25 ms periods (ALSA), so 50 and 60 fps videos dropped frames on Linux. | Fixed (`6d523d4a`): sound fills to 750 ms (`PCM_TARGET`), and with the queue there a frame is asked for without sound. |
| Medium | `video_actor.rs` `VideoView::show` | Frames are decoded within the canvas size the video opened with, so full screen shows them scaled up. | Fixed (`a16a792c`): the host sends MMV2 Resize (kind 6) once a new canvas size has held for 150 ms and changes the frames' fitted size; every helper family sends later frames at the new size, and a paused picture is decoded again. The runtime profile is `ffmpeg-9.0.2-playback-r5`, so a helper without Resize is refused. |
| Low | `video_session.rs` | A stalled audio clock woke the worker every millisecond. | Fixed (`6d523d4a`): after 80 ms it stops setting the wake-up time. |
| Low | Media Foundation `video.rs` | DXVA makes its decoder at the first read, so a GPU failure there ended playback that software could do. | Fixed (`6d523d4a`): the reader reopens once in software at the same position. |
| Low | Media Foundation `mod.rs` | Thumbnails got playback's decoder-thread limit (2 threads for 2160p30). | Fixed (`6d523d4a`): only playback limits them. |
| Low | Media Foundation | No test showed that GPU decoding works under the signed-images-only policy. | Fixed (`6d523d4a`). |
| Low | Media Foundation `mod.rs` | Playback opens a Direct3D 11 device before it knows that the video needs one: about 175 ms for a cold device against about 8 ms for a software open, on one Intel machine. | Fixed (`a16a792c`), decided with the owner: playback opens the media in software first and reads the codec, picture size and frame rate. A codec without a decoder is reported before any device exists, and only HEVC, VP9, AV1 or more than 1080p at 30 frames a second of pictures decode on the GPU. A 720p30 H.264 clip reaches its first frame in 92–114 ms instead of 183–192 ms; 2160p30 is unchanged ([measurements](#measurements)). |
| Low | `video_transport.rs` `FrameBuffers` | A new frame buffer was filled as a vector and copied once into its shared allocation. | Fixed (`34927d32`): allocated once at its final size and filled in place, 1.5 ms against 3.0 ms a 1080p frame ([measurements](#measurements)); the media host builds at level 1 in the development profile, as the viewer engine does. |
| Low | docs | `viewer-presentation.md` said that a frame is never shown before its sound and is drawn without a copy; the video README said that every decoder family turns pictures in `orient.rs`, which the Media Foundation converter does itself. | Fixed (`6d523d4a`). |
| Nit | `video.rs`, `video_transport.rs`, tests | `IsSupported`'s `S_FALSE` counted as supported; premultiplying copied twice; an unreachable "still in use" error; the GPU/software comparison passed with no GPU frame; the recycle wiring and the precise-timer balance were untested. | Fixed (`6d523d4a`). |
| Nit | Media Foundation `convert.rs` | The shrink path allocated scratch rows and rebuilt its tables for every frame. | Fixed (`34927d32`): the reader keeps them in a `Converter`. The fastest frame did not change measurably ([measurements](#measurements)); the decoder thread no longer allocates about 150 KB a 4K frame. |

### Office and Markdown previews

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Medium | `docx.rs`, `word_styles.rs`, `numfmt.rs`, `sheet.rs`, `pptx.rs` | Damaged optional parts (relationships, styles, numbering, number formats, cell styles, notes) failed the whole document or page. | Fixed (`f252a205`): such parts are left out; cancellation, source failures and the work limit still end the document. |
| Medium | `numfmt.rs` | Scaling commas after the last decimal were printed instead of scaling: `#,##0.0,,"M"` showed `1,234,567.0,,M`. | Fixed (`f252a205`). |
| Medium | `numfmt.rs`, `sheet.rs` | A number format was parsed again for every cell, with quadratic steps: 4,096 cells of 1 KiB codes took about 30 s in a debug build. | Fixed (`f252a205`): parsed once per page; 0.1–1 s. |
| Low | `pptx.rs`, `word_styles.rs`, `docx.rs` | A slide's second title was dropped; lists linked to a numbering style became bullets; each paragraph resolved its style chain again. | Fixed (`f252a205`). |
| Nit | docs, `docx.rs`, `pptx.rs` | Limits stated in characters that are bytes, General's width, the last date of the 1904 system, and two duplicated helpers. | Fixed (`f252a205`). |
| Medium | Markdown viewer | Block markup between a table row's cells failed the request; an `&` before accented text panicked; links ending in many `)`, domain runs with `_`, pages of many autolinks and long `<pre>` blocks took seconds. | Fixed (`e747ece1`): linear time, one character-reference decoder. |

### Installer

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Medium | MSI | **For all users** chosen in the dialogs installed beside an older all-users copy: `FindRelatedProducts` ran in the UI sequence in the per-user scope, and Windows Installer then skipped it. | Fixed on main. `db1edb94` ran it and `MigrateFeatureStates` in the execute sequence only, as main's `947e6d20` did; CI then found that Windows Installer skips that search whenever the dialogs ran, which lost the per-user upgrade. Main's `7565fc50` searches in the UI sequence again, per machine where the only copy is an all-users one (`SetMachineContext`), and the merge with main took it; its CI run passed the installation tests in both scopes, beside the published MSIs and through the dialogs. |

### APIs, SDKs and platform fixes

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Low | `midnight-platform-windows` `mutation.rs`, engine `checksum_format.rs` | Renames and creations accepted `CON .txt`, `COM0` and `LPT0`. | Fixed (`133f1dec`), with the shared check above. |
| Low | `browser_cgroup_linux.rs`, `browser_temporary_linux.rs` | The stale-cgroup sweep and the temporary-folder sweep ran under separate flags, so a browser's folder could go while its cgroup was still being ended; a cgroup the sweep could not end was not counted as a survivor. | Fixed (`932e6843`), verified on Linux (WSL): 50 browser tests. |
| Low | viewer SDK `runtime.rs`, host `dispatch.rs` | A panic while drain or release resumed waiting outputs was discarded; a panicking `Viewer::shutdown` left `destroy` answering `NOT_QUIESCENT`, which the host retried for ever. | Fixed (`377a51ca`): SDK 0.2.3 poisons the instance, and the host ends a session whose `begin_shutdown` fails. SDK 0.2.2 is kept byte for byte. |
| Low | `store_windows.rs` `check_private` | Inherit-only entries were not checked, so an inheritable grant to Everyone passed. | Fixed (`b6628917`). |
| Low | native macOS plugin `system.rs` | A trailing-slash stat opened read-only instead of search-only, and the search-only test had no OS-version guard. | Fixed (`b6628917`); compile-checked only. |
| Nit | filesystem plugin API `Header::validate` | A table of another major version or kind with a short size was INVALID instead of INCOMPATIBLE. | Fixed (`377a51ca`), in the viewer API's order. |
| Nit | thumbnail video, HTML viewer, filesystem SDK | A panic payload was leaked, or dropped where its destructor could unwind into C. | Fixed (`377a51ca`): dropped under a second guard. |
| Nit | `api/tools/package/releases/README.md` | Said the tiny viewer pins SDK 0.1.0. | Fixed (`377a51ca`). |
| Nit | thumbnail and image viewer APIs `write_message` | Header capacities 33 and 49 where 34 and 53 are needed: one reallocation per message. | Fixed (`a2f52dbb`), at the owner's request: thumbnail API 0.1.2 (SDK 0.2.2) and image viewer API 0.5.2 (SDK 0.6.2) reserve 34 and 53 bytes, and a debug check fails the wire tests if a header outgrows its reservation. No byte on the wire changes. |
| Nit | `native_content.rs` | A failed authorized read was told from a denial by comparing message text. | Fixed (`12b4dd3e`): `elevated_content::Unread`. |

### Scripts

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Low | `test_fresh_rename_retry` | Failed with "hold was not exercised" on a loaded machine: the 150 ms hold could end before the rename's first attempt. | Fixed (`cd708ad2`). |

### Fixes that no later review had read

The commits listed under [coverage of the branch](#coverage-of-the-branch) as read by no
later review were read again as they stand now, against the defects they fixed and their
direct interactions.

| Severity | Where | Finding | State |
| --- | --- | --- | --- |
| Medium | `midnight-engine` `comparison.rs` (`d1191422`) | A finished comparison kept its request, and with it both panels' listings and the compared trees, until the next comparison: a panel change no longer dropped it once it was answered. | Fixed (`c32c3d8e`): a panel change drops a request the comparison task has taken; one it has not begun stays and is answered. |
| Medium | `find_predicate.rs` (`3b42d57f`) | With an advanced filter, Find opened every file: with Modified within, also when the expression tests only names and kinds, and always when it tests a size, time or attributes, even for files its name test already rejects (one round trip each on a share). A file that refuses opens (a page file) became a Find Log error though it could never match. | Fixed (`c32c3d8e`): a file is opened only when its name and kind leave it a possible match (`CompiledExpression::may_match`, three-valued with the facts unknown). |
| Medium | `image-decoder` `svg/tref.rs` (`3935fd53`) | The `tref` bound charged each lookup the document's nodes, but usvg's search for the target reads every attribute on the way: 15,000 `tref` elements naming a missing ID beside 1,000 elements of 400 attributes (3.4 MB) took 31.4 s. | Fixed (`82a8a640`): every build is charged the nodes and attributes; refused in 0.14–0.32 s. |
| Medium | `image-decoder` SVG `use` builds | Every build of a `use` walks its target's whole subtree, but comments, character data outside text, unknown elements and empty attributes charged no bound: 50,000 `use` elements copying a group of 200,000 empty comments (2.2 MB) would take about 90 s. | Fixed (`82a8a640`): `svg/use_scan.rs` charges each build the nodes and attributes below its target, at most 2^24 steps. |
| Medium | `svg/references.rs` (`111ab862`) | The reference walk stepped over comments and unknown elements for free: a clip path of 200,000 comments that 500 shapes name kept it busy for 1.8 s, and 60,000 shapes would take minutes. | Fixed (`82a8a640`): 4 data bytes for every attribute and child node it steps over; refused in 0.16–0.34 s. |
| Medium | `svg/document.rs` | The XML parser compares each attribute with every earlier one of its element and searches the namespaces in scope for every prefixed name: one element of 80,000 attributes took 4.6 s to parse, and 100,000 elements under 24,000 prefixes 5.8 s. | Fixed (`82a8a640`): one scan before parsing refuses more than 1,024 attributes on an element or 64 prefixes, in under 7 and 2 ms. |
| Medium | usvg's reference repairs | After building its tree, usvg looks for references back into every pattern, clip path, mask and filter it built, unused ones and copies included, and rescans the whole tree for each one it replaces with `none`. No bound charged that: an unused clip path of 20,000 rectangles that each name a clip path of 20,000 (680 KB) took 2.4 s, an unused pattern of 30,000 rectangles that paint with it (660 KB) 5.3 s. | Fixed (`82a8a640`): `svg/repairs.rs` refuses such references as cycles and bounds the five passes' scan at 2^24 steps; 8–31 ms. |
| Medium | `svg/builds.rs` | The copies that `use` chains in never-drawn definitions nest, up to usvg's 1,024 levels, were not held to the depth limit, and usvg walks up the ancestors of each copy for every `inherit` value: 100 copies of a hidden chain of 330 `use` elements (469 KB) took 2.9 s. | Fixed (`82a8a640`): such builds are refused beyond depth 64, in 3 ms. |
| Medium | `svg/references.rs`, `svg/builds.rs` | Every lookup of an inherited value compares each attribute of the ancestors it passes, which no bound charged: 50,000 rectangles in 60 nested groups of 60 empty attributes took 0.75 s instead of 0.18 s, and 160 copies of a never-drawn chain with 20 `inherit` values (494 KB) 8.1 s. | Fixed (`82a8a640`): every converted element is charged its ancestors' attributes (three times per text run), and every build those above it for each `inherit` value, summed in one pass; refused in 0.8–57 ms. |
| Medium | `svg/references.rs` | Presentation attributes in the XLink and XML namespaces, which usvg reads like their plain names, were skipped by the reference walk: four levels of `xml:marker-mid` (under 1 KB) took 41 s, and the time grows with each level. | Fixed (`82a8a640`): the walk, the cycle check and the repairs read them (`document::kept_by_usvg`); refused in 0.1 ms. |
| Medium | video helpers' sound pulls (`667118f8`) | A PCM pull that spent its 256 MiB read budget looking for audio failed the session: a 4K HEVC phone video of about 50 Mbit/s whose sound ends a minute before the picture stopped playing there, where the old 4,096-packet bound had read on to the end. | Fixed (`a16a792c`): the sound ends there and the silent tail reaches the duration. |
| Low–Medium | `midnight-ui` presenter `comparison.rs` (`40b28ed3`) | Select differences that waited for a re-read replaced a selection the user made meanwhile (Select all, Insert, a mask) once the re-read ended. | Fixed (`c32c3d8e`): a newer selection request in that panel drops the waiting one. |
| Low | `svg/builds.rs` | A `use` was counted as copying every element that repeats its ID, where usvg copies the first: 30,000 `use` elements of an ID that 30,000 elements repeat took the count 1.6 s, growing with the square, and were charged 900 million builds where usvg makes 30,000. | Fixed (`82a8a640`): one target, as usvg's `id_map` finds it. |
| Low | `midnight-compare-engine` `revalidation.rs` (`53ac547b`) | A second change-time move while a fresh capture's ranges were checked failed the comparison instead of recovering again. | Fixed (`83bcde3b`): the recovery starts over from another capture, counted against the four recoveries. |
| Low | `revalidation.rs` (`53ac547b`) | A recovery step bounded bytes, not reads: small scattered ranges (visible byte rows) meant hundreds of opens of the file under one I/O admission, and overlapping ranges were read once each. | Fixed (`83bcde3b`): ranges that overlap or touch are read once, up to 256 KiB a read; a step makes at most four reads. |
| Low | `revalidation.rs` (`53ac547b`) | Reads were still hashed after the source could no longer recover. | Fixed (`83bcde3b`). |
| Low | `images.rs` (`48c30941`) | `StorageSource::validate`, never called, claimed the read's I/O admission (`with_recovery(true, …)`), which no caller of `validate` holds. | Fixed (`83bcde3b`): `Source` has one validation, `validate`, always called without an admission; `validate_unadmitted` is gone. |
| Low | `midnight-engine` comparison walk (`d1191422`) | On Linux a folder symlink inside compared folders was grouped as a file: opposite a folder it was two one-sided names, and Ignore folders left it in. | Fixed (`c32c3d8e`): `TransferService::link_to_directory` reads the target's type as the panels do; tested on Linux. |
| Low | `midnight-platform-linux` `desktop_entry.rs` (`75858d30`) | Where `RENAME_NOREPLACE` is refused (NFS, eCryptfs, FUSE), moving the per-user entry aside checked and unlinked in two steps, so it could delete an entry an installer renamed onto the public name in between. | Fixed (`c32c3d8e`): the move to the process's private name is a plain rename there; the way back still never replaces. |
| Low | `media::resumption` (`3de758eb`) | A gap of more than 10 minutes in the sound ended it for the rest of the video even where a trusted duration already bounds the silence; and sound one rounding clip past the stated duration ended it while the picture played on. | Fixed (`a16a792c`): with a trusted duration (bundled, Media Foundation, Linux FFmpeg) sound ends more than max(one clip, 100 ms) past it; the 10-minute rule applies only without one (GStreamer's estimate). |
| Low | PCM timeline | Sound timestamps that ran back by more than 4,096 clips (recordings joined without offsetting their times) failed the session after 82 s of Opus. | Fixed (`a16a792c`): the sound ends instead. |
| Low | `playback_audio.rs`, `system/pcm.rs` | The PCM timeline was duplicated line for line, and `3de758eb` patched both copies; so were the pull test helpers. | Fixed (`a16a792c`): `src/pcm.rs` and `tests/fixtures/pulls.rs`. |
| Low | Media Foundation `video.rs` | The seek budget and the presentation times had no test: no seek more than 4,096 frames past a key frame. | Fixed (`a16a792c`): a long-GOP seek test. |
| Low | `find-help.slint` (`aec88046`) | An example that had the keyboard and was scrolled out of view by the wheel or the bar took no key (Slint 1.18.1): Escape and F1 did nothing until a click. | Fixed (`c32c3d8e`): the help takes the keyboard back when the example leaves the view; tested with the wheel. |
| Low | `docs/developer/find.md` | Said that files that do not match are never opened. | Fixed (`c32c3d8e`). |
| Nit | `tests/playback.rs` | Assertions inside a bundled session poisoned the decode lock, so one failure failed every later bundled test. | Fixed (`a16a792c`). |
| Nit | `decode_budget.rs`, `playback.rs`, `pipeline.rs`, README | A PCM pull's budget error said "Video"; a budget comment still named 4,096 steps; the GStreamer preroll was said to be clipped by the decoder, which the sink drops. | Fixed (`a16a792c`). |
| Nit | `placement_wayland.rs` (`fe362583`) | A viewer closed before its window existed left the link task waiting for ever (Slint drops the wake without waking), holding the adapter's allocation. | Fixed (`c32c3d8e`): the wait ends after `LINK_LIMIT`; Slint's wake still links before the first frame. |
| Nit | `placement_tests.rs` (`fe362583`) | `only_a_native_wayland_parent_is_captured_for_placement_over_it` checked only a size-only placement. | Renamed (`c32c3d8e`) to what it checks. |
| Nit | `WEB_VIEWER_API.md` (`474623b3`) | Said the provider coalesces as the host does; it replaces in place, so a cursor and a hover may reach the host reordered (harmless: only the newest of each counts). | Fixed (`c32c3d8e`). |
| Nit | Source viewer `preparation.rs` (`5421508d`) | A repeated Prepare of a target already prepared at the end of the file reports the checkpoint as its frontier instead of the end. | No change: the host ignores the frontier of a ready result. |

## Public API and SDK changes

The owner approved `midnight-plugin-sdk` 0.2.3 on 5 December, for release with
0.7.6. The Basic, Source and Markdown viewers, the conformance fixture and the tiny
viewer still pin SDK 0.2.2; the host's handling of a failed `begin_shutdown` covers
them.

The owner approved the filesystem plugin API's header check (`377a51ca`) on 5 December.
That API is an unpublished path package that changes under one version number
([PLUGIN-01](../implementation-backlog.md)), so it takes no new version.

REL-01 shipped as patch versions at the owner's request (`a2f52dbb`):
`midnight-thumbnail-api` 0.1.2 with `midnight-thumbnail-sdk` 0.2.2, and
`midnight-image-viewer-api` 0.5.2 with `midnight-image-viewer-sdk` 0.6.2, each SDK only
pinning its API. The thumbnail image and video, image viewer and PDF viewer plugins pin
them with the checksums of the regenerated bundle, in which worker SDK 0.2.1 and
filesystem API 0.5.1 reproduce theirs. MMV2 Resize (`a16a792c`) belongs to the private
protocol between the host and its video helpers, not to a public API.

## Measurements

The first two were measured on the Windows machine of the validation, with two builds
running beside them. Each pair of figures came from one process, so both saw the same
load; the conversion's alternated frame by frame.

**A new 1080p frame buffer** (8,294,400 bytes, the fastest of 20, `midnight-media-host`):

| Build of the crate | Vector filled by `grow`, then copied into the shared slice | Shared slice allocated once and zeroed in place (`repeat_n`) |
| --- | --- | --- |
| Development, unoptimized | 2.9 ms | 31.2 ms (the zeros written one by one) |
| Development, level 1 (now) | 3.8 ms | 1.7 ms |
| Release | 3.0 ms | 1.5 ms |

At level 1, `Vec::resize` still took 10.7 ms for the same length, so `grow`'s block
copies stay for the transport's other reads (1.7 ms).

**Media Foundation conversion** (`measure_conversion`, release, NV12, 180 frames each,
a kept `Converter` against a new one per frame): the fastest frame took 2.430 and
2.432 ms for 1080p at its own size, 6.434 and 6.484 ms shrunk to 1600 × 900, 4.236 and
4.233 ms to 1280 × 720, 11.292 and 11.330 ms for 2160p to 1080p, and 7.871 and 7.833 ms to
720p. The tables and scratch rows cost no measurable time; keeping them saves the
decoder thread about 150 KB of allocation a 4K frame. Thread CPU time per frame, counted
in 15.6 ms scheduler ticks, varied by up to 30% between runs under that load and is not
used.

**Media Foundation playback, open to first frame** (MEDIA-07, release, seven runs of each
clip, fastest and median in ms, on a laptop with an Intel Core i7-13800H and a discrete
GPU, under varying load; two clips of each size):

| H.264 clip | Device first (before `a16a792c`) | Software first (after) |
| --- | --- | --- |
| 720p30 | 192 / 211 and 183 / 198 | 92 / 111 and 114 / 135 |
| 2160p30, on the GPU either way | 261 / 280 and 257 / 291 | 252 / 303 and 272 / 292 |

The 2160p30 clips open the media twice after the change (once in software to read the
stream, then with the device); under that load the difference is within the spread.

## Validation

Windows commands ran from the worktree root after the last fix (`f5fcceb4`), with
`TEMP` and `TMP` under `_build\tmp`; Linux commands ran in WSL (Ubuntu 24.04) on a
clone of the tree.

| Suite | Result |
| --- | --- |
| Application workspace, every test as CI runs it (`scripts/ci-workspace-tests.py --no-fail-fast`, with a [private installation root](../developer/test-execution.md#private-installation-root)) | 9,979 passed, 247 ignored, none failed; its 10 gates took 1,016 s with the build |
| `midnight-compare-ui`, all tests | 57 unit and 24 integration tests passed, 2 ignored |
| `midnight-viewer-ui`, all tests | 284 unit and 37 integration tests passed |
| `midnight-ui-input`, all tests | 84 unit and 9 integration tests passed, 1 ignored |
| `midnight-compare-engine --lib` | 212 passed, 6 ignored |
| `midnight-engine find`; `midnight-viewer-engine --lib find`; `midnight-ui command_output` | 20 and 121; 33; 8 and 15 passed |
| `midnight-explorer --bin midnight-explorer -- elevated native_content` | 8 passed |
| Viewer API workspace (`api/`), all tests | all passed: SDK 47, package compatibility 6 |
| Filesystem API workspace (`filesystem-api/`), all tests | all passed: SDK 60, layout 9; 1 ignored |
| `midnight-plugin-host --lib dispatch` | 14 passed |
| Video thumbnailer, `--features system,playback-worker` | 62 passed, 4 ignored |
| Markdown viewer, all tests | 168 passed, 3 ignored |
| Linux (WSL): `midnight-worker-platform` browser tests (`932e6843`) | 50 passed |
| HTML viewer with `native-cef` (the default), against the CEF 156 SDK that `scripts/prepare-html-cef.py` verified from the cached archive (`0a2044a3`) | clippy clean for all targets; 148 tests passed, 6 ignored (the CEF runtime qualifications); the library built; its Python tests 6 passed, 3 skipped on Windows |
| Linux (WSL), clone of `0a2044a3`: formatting and `cargo clippy --workspace --all-targets --features midnight-acceptance/acceptance -- -D warnings` | clean, the UI crates included |
| Linux (WSL), clone of `0a2044a3`: the changed crates' tests | `midnight-core` 211 and 172; `midnight-ui-input` 87 and 9; `midnight-compare-engine` 212; `midnight-compare-ui` 57 and 24; `midnight-viewer-ui` 284 and 37; `midnight-engine find` 20 and 112; `midnight-viewer-engine --lib find` 33; `midnight-ui command_output` 8 and 15; `midnight-plugin-host --lib dispatch` 14: all passed |
| Linux (WSL), the tree of `34927d32`: `midnight-media-host` | clippy clean; 74 passed |
| Linux (WSL), the tree of `34927d32`: video thumbnailer with the bundled FFmpeg 9.0.2, built from the signature-verified source by `scripts/prepare-thumbnail-ffmpeg.py`, as `scripts/validate.sh` runs it | clippy clean for the bundled and the platform builds; bundled 65 passed; platform families, one test at a time, 87 passed |
| Video thumbnailer on Windows after `34927d32`, `--features system,playback-worker` | clippy clean; 62 passed, 4 ignored |
| `midnight-media-host` on Windows after `34927d32` | clippy clean; 71 passed |

Formatting was clean, and clippy with `-D warnings` was clean for every changed crate
of the application workspace on Windows and for the whole workspace on Linux. The HTML
viewer's `RunWinMain` and the video thumbnailer's bundled FFmpeg bridge (`native.rs`,
`ffi_guard.rs`) compiled and passed clippy with their real inputs: the CEF SDK on
Windows, and on Linux the FFmpeg that the build makes (the Windows build has no
automatic FFmpeg preparation). The macOS filesystem plugin was only compile-checked.
Source sizes were checked (3,699 files, none over 100,000 bytes).

The first Linux run of the video thumbnailer's tests passed every test but one
(`both_families_decode_inside_the_worker_sandbox`), because it ran the platform tests in
parallel; `scripts/validate.sh` runs them one at a time, since each enters the real worker
sandbox, and so they all passed. The HTML viewer's
`test_relative_sdk_is_canonicalized_before_cargo` runs the Linux build script with a
folder whose name holds a newline, which Windows file names cannot; CI runs it on Linux
only, and it is now skipped on Windows (`34927d32`).

**Fails without the fix:** the comparison's kept bar row was checked against the old
conditional row, which failed all three new tests (geometry sent twice, the drag
ended, the content height changed). The other new tests were not run against the old
code; what they assert shows what the old code did differently.

**Test run time:** the new tests are fast: the comparison's 24 integration tests, the
new window tests among them, ran in 2.1 s, and its 57 unit tests in 4.6 s.

### The re-read fixes and the owner's requests

The commits after `f5fcceb4` (`83bcde3b`, `c32c3d8e`, `a2f52dbb`, `a16a792c` and
`82a8a640`) were checked with targeted tests of what they change and its direct
integration boundaries; the whole workspace then ran again at the branch head
([below](#the-branch-head)). Linux commands ran in WSL (Ubuntu 24.04) on clones of
snapshots of the tree, removed afterwards.

| Suite | Result |
| --- | --- |
| Windows: `midnight-engine --lib comparison`; the Find help window tests of `midnight-ui` | 54 passed, 2 ignored; 2 passed; clippy clean |
| Linux (WSL), the tree of `83bcde3b` and `c32c3d8e`: formatting and `cargo clippy --workspace --all-targets --features midnight-acceptance/acceptance -- -D warnings` | clean |
| Linux (WSL), the same tree: `midnight-platform-linux --lib desktop_entry`; `midnight-engine --lib comparison::` and `find`; `midnight-ui-input --lib placement`; `midnight-compare-engine --lib`; `midnight-image-viewer-host --lib`; `midnight-platform-common --test integration filter_expression` | 11; 55 and 20; passed; 214; 46; 18: all passed |
| Thumbnail and image viewer API workspaces (`a2f52dbb`) | all passed, with the debug checks of the header reservations |
| `midnight-thumbnail-host --lib`; `midnight-image-viewer-host --lib` | 59; 46 passed |
| PDF viewer with SDK 0.6.2 | 10 passed |
| Thumbnail image worker; image viewer, with the new pins and `82a8a640` | 24; 28 passed; clippy clean |
| `midnight-image-decoder` (`82a8a640`), release: lib; `svg_safety`; `svg_features` | 38; 36; 7 passed; formatting and clippy clean |
| `midnight-media-host`; `midnight-viewer-engine --lib video` (`a16a792c`) | 81; 22 passed; formatting and clippy clean |
| Video thumbnailer on Windows, Media Foundation: lib; `media_foundation` | 64 passed, 3 ignored; 12 passed, 2 ignored; clippy clean |
| The packaging scripts' Python tests; `scripts/test-private-deployment.ps1` with the r5 runtime profile | 44 run, 7 skipped, OK; passed |
| Linux (WSL), the tree of `a16a792c`: video thumbnailer with the bundled FFmpeg 9.0.2, built from the signature-verified source: lib; `decode`; `playback` | 58; 4; 19 passed; clippy clean |
| Linux (WSL), the same tree: the platform families (distribution FFmpeg and GStreamer): lib; `system_linux` | 89; 8 passed; clippy clean |
| Linux (WSL), the tree of `a16a792c` and `a2f52dbb`: workspace clippy as above; `midnight-media-host --lib`; `midnight-viewer-engine --lib video` and `worker`; `midnight-thumbnail-host --lib`; `midnight-image-viewer-host --lib` | clean; 84; 22 and 384; 60; 46 passed |

Formatting on that last Linux tree flagged the two new debug checks of `a2f52dbb`, which
were formatted before the commit; that changed the API packages' checksums, so the
bundle was regenerated and the four plugins' lockfiles took the new ones. The image
decoder's tests ran on Linux at the branch head (below).

**Fails without the fix:**

- Compare recovery, the comparison's request and the Find help's keyboard: each new test
  failed against the code without its fix, which was then restored.
- REL-01: with the old reservations, the debug checks fail the wire tests of a Request
  and a `PageViewport`.
- MEDIA-06: 14 of the host's resize tests fail without the host change, and every
  helper family's resize test without its own.
- Video helpers: the tests of the sound that ends early (M1), the trusted duration, the
  sound running back, the decode lock, the long-GOP seek and software-first playback
  each fail without their fix.
- SVG: the new `svg_safety.rs` run against the decoder of `a16a792c` failed the eight new
  refusal tests, each because the old decoder drew the document instead; the `tref` one
  took 14 s. `icons_used_many_times_are_drawn`, which guards ordinary documents, passed on
  both.

**Test run time:** the new tests stay fast. `svg_safety.rs` ran its 36 tests in 0.66 s
and the decoder's 38 unit tests in 0.22 s (release). `midnight-media-host` ran its 81
tests in 0.02 s, and the viewer engine's 22 video tests in 0.03 s. On Linux the bundled
helper's `playback` tests ran in 0.15 s, the platform families' 89 unit tests in 4.6 s
and `system_linux` in 1.7 s.

### The branch head

At `674e7f38`, after every fix above, the whole application workspace ran again on both
systems, and the image decoder's tests on Linux. The Windows runs and the Linux
workspace run used a [private installation
root](../developer/test-execution.md#private-installation-root); the Linux runs used a
clone of the tree in WSL (Ubuntu 24.04), removed afterwards. The Windows runs are those
of the [test time survey](2026-12-05-test-time-survey.md#rerun-at-the-branch-head).

| Suite | Result |
| --- | --- |
| Linux (WSL): the image decoder with dav1d built by its native scripts, all targets, as `scripts/validate.sh` runs them | lib 38, `avif` 4, `limits` 3, `svg_features` 7 and `svg_safety` 36 passed |
| Linux (WSL): the application workspace as CI runs it (`scripts/ci-workspace-tests.py --no-fail-fast`) | its 10 gates passed: 9,927 tests passed, 201 ignored, none failed, in 736 s with the build |
| Windows, while the Linux runs loaded the machine: every test executable of the workspace, one after another | 9,999 tests; 9,998 passed, 1 failed (below) |
| Windows, `midnight-engine --lib`: the two tests fixed by `c67396e1`, alone and beside three whole engine-library runs | 5 and 12 runs passed; the three library runs passed their 2,116 tests each |
| Windows, with nothing else running, at `393bb21e`: every test executable, as above | all 9,999 passed |
| Windows: the build and test scripts' Python tests (`scripts/tests`) | 637 run, 177 skipped; 2 failed, fixed by `2b711418` (below) |
| Windows, after `2b711418` and `393bb21e`: the native and network filesystem build tests, with `CARGO_TARGET_DIR` naming an empty folder and without it; the user command probe tests of `midnight-ui` and `midnight-platform-windows` | 22 run, the 8 Linux ones skipped, all passed both ways, and the folder stayed empty; 10, 4 and 18 passed |
| Windows: formatting, and clippy with `-D warnings` for all targets of `midnight-engine`, `midnight-ui` and `midnight-platform-windows` | clean |

**Found by these runs:**

- `same_named_item_waits_alone_while_the_rest_of_the_copy_proceeds` failed once in the
  loaded Windows run, which kept only its name. It passed 10 runs alone, 12 runs of the
  whole engine library and 30 runs while other engine-library runs loaded the machine, and
  no cause was found. Its assertions now print the job's progress (`393bb21e`), and it is
  watched as [TEST-07](../implementation-backlog.md#platforms-ci-builds-and-tests).
- Running the engine library three at a time to reproduce it,
  `readback_retry_starts_a_fresh_pass_without_replaying_the_verified_prefix` failed in one
  of nine runs; `a_cancelled_selection_reaches_a_waiting_ui_after_a_few_events` had failed
  once in this review's earlier test-time work (46 events against a bound of 42). Both
  assumed that the throughput sampler's 125 ms cadence could not matter: the chart gains a
  point only once a cadence has passed, and a job publishes its progress every cadence
  until it ends. `c67396e1` waits for the chart's point and allows one event for each
  cadence until the end.
- The Windows filesystem build tests'
  `test_relative_paths_follow_the_powershell_location_not_the_process_directory` (native
  and network) failed when the calling shell set `CARGO_TARGET_DIR`, after publishing
  their fixture packages into that real build output, where they would replace an
  installed plugin. `2b711418` removes the variable from the scripts' environment, as
  the Linux tests already did.
- Without `rustc` on `PATH`, the user command probe tests failed with only "program not
  found"; they now name the compiler they tried (`393bb21e`).

**Test run time:** with nothing else running, the Windows executables' wall times add up
to 297.0 s (386.1 s in the survey's first run) and the script tests took 267.3 s (658.5
s, while builds shared the machine). Tests that took longer inside their executable than
in the first run were no slower alone; the
[survey](2026-12-05-test-time-survey.md#rerun-at-the-branch-head) lists them.
