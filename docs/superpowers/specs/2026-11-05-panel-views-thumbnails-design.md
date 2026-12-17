# Panel views and media thumbnails

Each panel independently chooses Detailed, Brief or Thumbnails in its top action
toolbar. Detailed retains Name/Size/Modified columns; Brief shows compact columns
of icons and names; Thumbnails shows a grid with larger host icons and filenames.
Changing layout preserves the raw path, cursor, multiselection, search and sort.
Only visible cells plus a bounded margin are instantiated. The layout translates
keyboard movement and viewport indices to the same immutable entry model; pointer
events retain generation/identity checks. Panel mode is saved with preferences.

Without an installed thumbnail provider the grid displays host icons, with normal
file opening on Enter/double-click. Installed independent image/video providers
decode bounded previews on backend workers; unsupported or failed previews retain
the host icon. Options → Previews controls enablement, network opt-in and cache clearing.

## Decoder choice and plugin boundary

Use **image-rs (`image`)** for raster images and resizing, with explicitly enabled
formats and limits. It provides native Rust decoders and image transformations;
dimension limits can be strict, while allocation limits are not uniformly strict.
Do not treat decoder limits as a complete sandbox. See the primary
[crate documentation](https://docs.rs/image/latest/image/) and
[limit contract](https://docs.rs/image/latest/image/struct.Limits.html).

The same decoder is selected for a future independent image-viewer plugin:
decode/orient/resize in the backend helper, present bounded pixels through the
host, and keep zoom/pan/window controls in the host UI. `image` is
MIT OR Apache-2.0. Version 0.25.10 backs the independent image thumbnail provider;
the full image-viewer plugin remains future work.
The current public viewer API models text/binary/documents, not raster frames;
image/tile messages require a separately versioned, host-owned API extension.

Use **FFmpeg libavformat/libavcodec/libswscale through `ffmpeg-next`** for video
frame extraction. The optional video provider uses ffmpeg-next 9.0.0 with a minimal
shared FFmpeg 9.0.2 build on Windows and Linux; later macOS requires its own native
adapter and deployment validation. The wrapper exposes format, codec, frame and software
conversion modules ([primary API](https://docs.rs/ffmpeg-next/latest/ffmpeg_next/)).
The wrapper's [license](https://raw.githubusercontent.com/zmwangx/rust-ffmpeg/master/LICENSE)
is WTFPL; it does not replace native FFmpeg's terms. The baseline native build
should use LGPL-2.1-or-later components and avoid optional GPL/nonfree components;
FFmpeg's [license description](https://raw.githubusercontent.com/FFmpeg/FFmpeg/master/LICENSE.md)
explains how build options change distribution terms. Codec selection must also
satisfy the [free-of-charge dependency policy](../../dependency-policy.md).
Do not promise every proprietary/patent-encumbered format is royalty-free merely
because a decoder is open source. Keep the concrete wrapper/native versions,
enabled formats and corresponding source pinned together.
An ordinary video displays one representative frame. Hover or selection enables
up to five additional samples. Every visible selected video progresses through
the samples in a fair rotation; hover receives additional priority without
starving selected videos. There is no audio playback or full-video decode.

Thumbnail providers are separate executable helpers under the installation's
`thumbnailers/` directory. This is a new process protocol, separate from released
viewer C ABI/SDK 0.1.0; released viewer packages retain their bytes and checksums.
The independent `worker-api/` and `thumbnail-api/` workspaces define startup,
bounded seek/read brokerage and bounded RGBA responses. The host owns discovery,
cache, scheduling and presentation. Providers share only a versioned API and
fixtures/contracts, following the existing viewer/filesystem plugin rules. Their
tests live with their implementations; they cannot modify main application sources.
The host brokers read-only provider data and receives bounded RGBA output, dimensions,
source version and an opaque request ID. Provider APIs must support archive and
remote identities without turning them into guessed local filenames.

Run untrusted media parsing in a restricted helper process with OS-specific
implementations, a memory/CPU budget and killable timeout. A dynamically loaded
plugin alone provides no isolation. No shell command construction, external URL
fetches, playlists, embedded scripts or network protocols are enabled. Give the
helper a brokered read-only stream/handle rather than arbitrary filesystem authority;
seek requests are range checked. Apply EXIF orientation, aspect-preserving resize
and explicit color-space handling. GPU decode is optional only after measurement;
CPU decoding with bounded concurrency is the baseline.

## Scheduling and cache

The backend schedules bounded jobs; blocking decoding stays in helpers/workers. Prioritize
the visible viewport, then a small prefetch band. Cancel on navigation or large
scroll jumps and reject stale results by pane generation, provider identity and
source version. Use a shared memory budget (initially 64 MiB), at most two decoder
jobs, serial source reads on HDD/network/unknown storage, and explicit opt-in for
network thumbnails. Unknown or not-yet-classified storage is also withheld until
the network opt-in is enabled; it must not bypass that setting during directory
loading. Repeated failures
receive a short negative-cache TTL, invalidated when the source changes. A local disk
of unknown media type and the handling of failed tiles changed on 22 November (see
"Storage policy, notices and failed tiles" below).

Persist every successfully generated static thumbnail and animation frame;
temporary offscreen state does not discard already generated valid frames. Keep
the disk cache per user, outside executable/plugin directories and `_build`:

| Platform | Private application cache |
| --- | --- |
| Windows | `%LOCALAPPDATA%\Midnight Explorer\cache\thumbnails\v1` |
| Linux | `$XDG_CACHE_HOME/midnight-explorer/thumbnails/v1`, default `~/.cache/midnight-explorer/thumbnails/v1` |
| macOS later | `~/Library/Caches/<application-id>/thumbnails/v1` |

New records are partitioned as `v1/ab/<hash>.mtc`, with lazy two-hex-character
buckets and backward-compatible reads of flat records. Options → Previews now
offers 48–256 logical pixels (default 96, updated 11 November). Resolution upgrades preserve cached
fallbacks, reuse sufficient larger frames and do not clear the whole cache.
The [size and cache contract](2026-11-09-thumbnail-size-and-cache.md) specifies
shared budgets, retained-image behavior and safe bucket access.

The Linux root follows the [XDG cache definition](https://specifications.freedesktop.org/basedir/latest/).
This is an application-private cache, not an implementation of the shared
[freedesktop thumbnail format](https://specifications.freedesktop.org/thumbnail/latest/directory.html).
Optional interoperability can be added by a separate adapter; never assume another
application's cache validates our provider identities or security limits.

Cache keys hash a versioned encoding of provider ID, raw object identity, source
version/size/mtime, requested physical pixel dimensions, decoder/version and color
policy. Use BLAKE3 to keep filenames bounded; metadata verifies the complete key
so a hash alone is not authority. Source revalidation is mandatory before accepting
a cached preview. Use atomic replacement of owned temp files, private permissions,
no symlink traversal and background LRU eviction (initial 512 MiB disk budget).
Cached content is disposable and errors must not stop browsing. Cache clearing and
disable controls belong in Options. Cache write failures are explicit preview
failures; generation must not silently fall back to memory-only retention.
Remote thumbnails remain disabled unless explicitly opted in.
Do not persist credentials, authenticated URLs or cleartext remote secrets in keys.

### Archive content integration (10 November 2026)

Visible targets carry typed native locators or archive mount/member snapshots.
The presenter never opens a member or constructs a native filename from an archive
caption. The application supplies a deferred backend capture to the same image and
video thumbnail service used for native files. Container storage policy comes from
the validated mount's native locator, not the previous panel's drive or a displayed
archive address. Network/unknown backing storage requires the existing opt-in;
archive reads conservatively occupy the non-SSD source budget.

An archive worker may advertise `stable_entry_ids = true`. This promises that an
identical source, format and provider implementation version produce the same
opaque member IDs, including distinct IDs for duplicate filenames. The mount
grants persistent cache authority only after checking the exact captured revision.
The key includes provider/version, raw container locator, source revision, format,
member ID and length; the thumbnail source hashes it before cache metadata storage.
Transient mount IDs do not prevent reuse after reopening. Older manifests remain
valid for browsing but do not grant persistent thumbnail authority. Provider authors
must change their implementation version if their ID assignment changes.

Archive targets keep the existing visible-target limit, retained-image budgets,
resolution-aware lookup and fair selected-video animation. Changing the network
permission replaces pinned source tokens and immediately hides retained archive
pixels from the previous policy. Returning to an offscreen cached row also requires
admission under the current policy before its pixels can reappear. Native command
icons and ordinary unchanged scrolling retain their existing behavior.

The archive broker may stage and verify a complete compressed member or solid block
before its first bounded read returns. A viewport cancellation stops new decoder
requests and rejects stale results, but does not kill the shared browsing mount.
An admitted read drains under its progress watchdog while retaining the actual
worker and I/O permits. A continuing large extraction can therefore outlive the
thumbnail decoder timeout; the 20-second archive watchdog is an inactivity limit,
not a fixed operation duration. Per-operation cooperative stream cancellation is
separate future work. No public extraction path or new source-size limit is added.

See the [implementation plan](../plans/2026-11-10-archive-thumbnails.md) and
[verification record](../../verification/2026-11-10-archive-thumbnails.md) for the
current source, native qualification and remaining cross-platform gates. Generic
remote providers still need their own readable content leases; network-discovery
nodes intentionally do not expose file content.

### Storage policy, notices and failed tiles (22 November 2026)

THUMB-UNKNOWN-STORAGE and WIN-11 changed three rules; the implementation is
`midnight-ui/src/thumbnail_availability.rs`, `midnight-thumbnail-host/src/scheduler.rs`
and `service.rs`, and `midnight-explorer/src/native_content.rs`.

- **A local disk of unknown media type is local.** The native filesystem plugins
  report `StorageKind::Local` (filesystem ABI minor 4) for a disk attached to the
  machine whose media they cannot prove: a virtual or cloud machine's disk (WSL 2's
  Hyper-V disk, VMware, QEMU, VirtualBox, Amazon EBS), a USB, SD, SCSI, SAS or RAID
  disk. Previews read it without the network permission, with exclusive I/O, and
  archives on it too. Network storage, storage the platform cannot show to be local
  (FUSE, overlay, Btrfs, a mounted VHD, Storage Spaces, iSCSI) and a classification
  that has not arrived keep the earlier rule: nothing is read without the permission,
  and nothing is read before the classification arrives.
- **The view says why.** A pane in Thumbnails view whose previews a setting withholds
  names the reason and the setting in its status row (network storage or storage not
  known to be local: Options › Previews › Allow previews on network locations;
  archive members: Allow previews inside archives). A pending classification and
  previews the user switched off say nothing. The preview service's notices (a cache
  that cannot be read or written, a thumbnailer that cannot start, discovery failure)
  are shown in the same row of Thumbnails-view panes, never as a notice that takes the
  keyboard; clearing the thumbnail cache clears them. A source that failed its
  revision check while the cache looked it up or stored its frame is the job's own
  failure, not a cache failure, and is not reported.
- **Failed tiles are retried, boundedly.** Thumbnails capture under
  `RevisionPolicy::AcceptChangeTimeOnly` (`service::NATIVE_REVISIONS`), as viewers do: a change time that moved
  alone (Defender's data loss prevention tagging a new file) keeps the capture valid
  and its cached frame a hit; a new write time, length or identity still invalidates
  them. A failure that may pass (the file changed after its capture, which also
  replaces the tile's pinned capture, a busy file, a decoder that timed out or
  crashed, a cache write that failed) is retried after 2 s and once more after 8 s, and
  a success of the tile restores both retries; a failure that cannot pass (content no
  decoder accepts, a thumbnailer that cannot start, a job that panicked, a source its
  provider reports missing, refused or invalid) and a tile whose retries are spent are
  not tried again while the tile stays in view. Such a tile shows its file's type
  icon. A native file's capture keeps the kind of the filesystem plugin's failure, so a
  missing or refused native file is not retried either. A new view generation or
  the tile's return to view tries it again. This
  replaces the earlier fixed 30 s backoff, which retried every failure forever with
  the same pinned capture.

## Acceptance before real previews ship

Test format fixtures, malformed/truncated/bomb inputs, huge dimensions, decoder
timeouts/crashes, orientation/color, cache invalidation and atomic write failures.
Test Unicode/raw native identities, archive/remote sources, cancellation and stale
completion after rapid navigation. Measure memory and frame time with large folders
on all supported platforms. Each provider owns its decoder tests; the host tests
only API contracts, scheduling, resource bounds and presentation.

### Resource scheduling details

CPU slots and source I/O admission are separate budgets. A CPU job is a bounded
backend worker supervising one killable helper, never a Slint callback. A queued
request keeps a pane/view generation, opaque source identity and captured source
version. Worker completion releases its actual CPU slot even after cancellation;
navigation cannot falsely free a still-running worker. The visible queue is bounded
to 256 entries including its small margin. Offscreen or deselected videos stop
animation requests immediately. Already completed valid frames remain persisted
until ordinary LRU eviction.

Local SSD hints allow a bounded source batch. HDD, network and unknown storage
allow one source at a time. The source gate must be shared with directory scans and
copy operations; introducing a second independent semaphore is not proof of a
shared device budget. Warm animation presentation reads cached frames on backend
workers and rotates a bounded set per tick. GPU use remains limited to Slint's
normal texture presentation until measurements justify additional decode work.

### Native deployment baseline

The implementation targets FFmpeg 9.0.2 and ffmpeg-next 9.0.0 after checking current
upstream release/security information on 6 November 2026. The minimal LGPL shared
build enables VP8, VP9, Theora, FFV1 and raw video, with Matroska/WebM, AVI, Ogg and
MOV/MP4 demuxers, and the Opus decoder for the video viewer's sound (thumbnails decode
no audio). It disables GPL, nonfree, version3, network, protocols, hardware
decoders and unnecessary libraries. This is an explicit initial format set, not a
claim that every video codec has fee-free distribution terms. Build options and
matching source/notices accompany distributed shared libraries.

Windows workers start suspended in a capability-free AppContainer, inherit only
broker pipes, join a memory/CPU/process-limited Job, then resume detached from any
console. The public SDK verifies containment before reading media. Linux workers
preload trusted runtime code, set resource limits, close unrelated descriptors and
install a deny-by-default seccomp policy before acknowledging startup. Neither
platform falls back to decoding untrusted input in the application process.

## Thumbnailer catalog in Options (11 November 2026)

Options → Plugins contains separate Viewers, Filesystems and Thumbnailers tabs.
The thumbnailer list shows validated installed image/video helpers with readable
names, decoder versions, supported extensions, preview capabilities, helper paths
and installation status. Refresh updates all three catalogs asynchronously;
missing installations show an empty state and discovery/trust failures show an
explicit error instead of leaving stale rows marked as available.

Catalog discovery reuses the thumbnail service's existing manifest and path-trust
validation. It never starts a decoder, reads media or touches the thumbnail cache.
`Installed` describes validated package metadata/artifacts, not a running worker.
Selection is retained by provider ID when catalog ordering changes. Thumbnailer
and filesystem entries are read-only: the Previews page continues to control
image/video previews globally, network access, longest-side size and cache cleanup.
No individual-thumbnailer enable/disable or extension-routing preference is implied.
## Direct view shortcuts (11 November 2026)

The existing configurable view actions have defaults Ctrl+Shift+B for Brief,
Ctrl+Shift+L for Detailed list, and Ctrl+Shift+T for Thumbnails. They target the
focused file pane, including filename-search mode, and leave the other pane
unchanged. Text editors, command input and viewer windows retain their own input
handling. F10 reads the current effective bindings. Existing explicit assignments
take precedence over these newly added defaults; remapping and removing them
uses the ordinary Options → Keyboard editor. The existing per-tab view-mode
persistence remains authoritative.
