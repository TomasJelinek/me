# Video thumbnail and playback workers

The normal package installs two pairs of restricted helpers built from this crate.
Both use the public worker SDK and a host-owned read-only capture. F3 opens the Video
viewer using the configured filename associations.

- `midnight-thumbnail-video` (MTH1) and `midnight-video-playback` (MMV2) decode with
  the bundled FFmpeg profile (feature `bundled`, the default).
- `midnight-thumbnail-video-system` and `midnight-video-playback-system` decode with
  the platform's own decoders (feature `system`) and link no FFmpeg: Media Foundation
  on Windows; on Linux the distribution's FFmpeg, then GStreamer, loaded at run time.

The host tries the bundled helper first. When it reports that it has no decoder for
the video (MMV2 failure cause 5, `NoDecoder`, naming the codec as a number from
`media::Codec` and the decoders it tried), the viewer starts the platform helper on
the same pinned capture; after an MTH1 `Failed` from the bundled video provider, the
thumbnail host asks the platform helper, under the bundled provider's identity and
cache. The host words the final message, for example "This video uses HEVC; Windows
has no decoder for it installed (HEVC Video Extensions)"; helpers never send text.

Every MMV2 helper accepts Resize (host-to-helper kind 6; 24 bytes: request id and seek
generation `u64`, width and height `u32`, little endian, bounds checked as Open's) at any
time after `Opened`: before the first pull, between pulls and after the end of the video.
For the current generation it answers `Completed` with status 0 and starts no generation;
for any other it answers as for a stale pull. Every frame sent after that answer fits the
new bounds, even one decoded before it: the bundled profile and the distribution's FFmpeg
scale each frame as it is sent, Media Foundation's reader holds unconverted pictures that
the converter fits at the new size, and the GStreamer graph renegotiates its scaler and
decodes again what it queued at the earlier size. The audio is not touched, so PCM blocks
continue without a restart. A paused redraw seeks to the shown frame's own microsecond time
and gets that frame again in every family. The host side is described in
[viewer presentation](../../docs/developer/viewer-presentation.md).

## Bundled FFmpeg profile

The shared runtime enables **VP8, VP9, Theora, FFV1 and raw video** in
Matroska/WebM, AVI, Ogg and MOV/MP4 containers. Playback also supports Opus audio.
Container labels indicate which files can be tried. Playback still requires
an eligible video stream. Contained files with an unavailable audio codec, or an Opus
track whose decoder cannot open, play with a visible audio notice. Content no bundled
demuxer recognises, and video in a
codec outside the profile, ends in `NoDecoder`.

Native target: **FFmpeg 9.0.2**, dynamically linked under LGPL-2.1-or-later.
Rust wrapper target: **ffmpeg-next 9.0.0**, WTFPL, default features disabled;
it enables `codec`, `format`, `software-scaling` and `software-resampling`. Do not substitute a
generic full FFmpeg distribution or enable GPL/nonfree features. The libraries are built
with the platform's threads (POSIX threads on Linux, Win32 threads with MSVC) and without
assembly (`--disable-x86asm`). The playback helper decodes and scales on up to eight
threads; thumbnails and audio ask for one, which starts none.

Build the verified source with `scripts/build-media-ffmpeg.sh`. It deliberately
does not download a compiler, execute a downloaded installer or silently fetch
another FFmpeg version. Acquisition must record the official release archive's
SHA-256 and verify its upstream signature before compiling. All compiler caches
belong under `.tools/`; object files, installed build outputs and test fixtures
belong under `_build/`. Windows needs an MSVC-compatible import library and
libclang for ffmpeg-sys bindgen (or a verified MinGW cross build with converted
import libraries). The native artifacts must be tested on Windows and Linux.

Set `FFMPEG_DIR` to the resulting native prefix and `LIBCLANG_PATH` to the pinned
toolchain's libclang directory when building the Rust provider. Package the
required shared libraries adjacent to the helper, with corresponding source,
build options, LGPL license and notices. Users must remain able to replace these
LGPL libraries. Do not package source files merely containing download URLs as a
substitute for the applicable source-distribution obligations.

Static thumbnail requests use one representative frame. Hovered or selected
visible videos request up to five additional samples. The host queues all visible
selected videos fairly, gives hover priority, cancels offscreen work and persists
each successfully generated frame in its ordinary bounded disk cache.

Samples sit at 10%, 25%, 40%, 55%, 70% and 85% of the container duration, counted
from the container start time; the panel shows them in that order, each for 0.8 s
([video cycles](../../docs/developer/native-icons.md#video-cycles)). A seek lands on
the key frame at or before the target and decoding continues forward from there, so
key-frame spacing never moves a sample: the bundled profile takes the frame displayed
at the target, the Media Foundation helper the first frame at or after it. When no
frame at or after a sample target decodes (a header overstating
a partial download, or sparse keyframes exhausting the 4096-packet budget), the
latest decoded frame is used instead. Playback pulls are bounded by their work rather
than by a small step count, so a seek far into a long group of pictures decodes from its
key frame: one pull may demux 256 MiB and drop 65,536 frames before the target (as the
GStreamer graph bounds its pushes) before it fails, with 1,048,576 loop steps as a last
guard against a demuxer or decoder that makes no progress (`src/decode_budget.rs`). PCM
pulls have the same byte and step bounds: audio that ends long before the video, or a long
stretch without audio, is read past to the next audio or the end within them and played as
silence up to the container duration. A PCM pull that spends its budget first ends the
audio there instead of failing the session, and the silent tail still reaches the duration;
so does a pull whose 4,096 decoded clips all run back before the audio already played. The
timeline (`src/pcm.rs`) is shared by every family. A clip whose timestamp lies within 5 ms
of the end of the clip before it continues that clip seamlessly: decoders and containers
round their timestamps (Media Foundation to 100 ns, a frame either way at 48 kHz; Matroska to
a millisecond), and a frame of silence or a skipped frame at almost every seam between
decoded AAC frames made the sound buzz like a robot's. A clip further off is placed by its
timestamp, so sound never drifts more than 5 ms from its timestamps. Its silence is bounded
(`media::resumption`): audio that resumes more than 100 ms (or one clip, when longer) past
the container's own duration ends the track there, with the silent tail to the duration.
Where the duration is unknown, or a demuxer's estimate (GStreamer's, which may grow to the
time of a block it read), a forward jump of more than 10 minutes, which only a damaged or
crafted file writes, also ends the track, without a tail, so the session ends with the
video instead of playing silence for years. A playback seek past the last frame (to the end of the video, as the
viewer's End key and +10 s near the end do) presents the last frame before the target, at
the target's time, and then the end, in every family: the bundled profile, Media
Foundation and the distribution's FFmpeg keep the latest frame they skip (a reference, not
a copy) and use it only when the video ends first. Frame times stay nondecreasing
until a seek in every family: a frame whose timestamp runs backwards is shown in its place
with the previous frame's time (`media::PresentationTimes`). Packets larger than one 256 KiB brokered read
(uncompressed and FFV1 frames, large VP8/VP9 keyframes) are read in several reads.
BT.709, unspecified and SD (BT.470BG, SMPTE 170M) primaries are shown without gamut
mapping. BT.470M/BG transfer tags, which PAL and NTSC-M SD streams carry for the
BT.601 camera curve, are decoded like that curve; wide-gamut and HDR streams are
rejected.

## Media Foundation (Windows platform helpers)

The Windows platform helpers decode with the Media Foundation components that
Windows itself includes or that the user installed from the Microsoft Store:
H.264, MPEG-4 Part 2, VC-1 and Windows Media Video, Motion JPEG and H.263 video;
AAC, MP3 and Windows Media Audio; and with the Store extensions HEVC (HEVC Video
Extensions, which may be a paid Store item or come with the PC), AV1 (AV1 Video
Extension), VP9 and MPEG-2. Containers are those
Media Foundation reads: MP4/M4V/MOV/3GP, ASF/WMV, AVI, Matroska and others. Nothing
here encodes, and no codec is bundled; Microsoft licenses these decoders with Windows
or the extension.

- Source: Media Foundation reads only an `IMFByteStream` over the host-brokered
  capture: read-only, seekable, with no URL or path, so no source can reopen the file,
  follow a reference or use the network. Each read is a positioned broker request,
  served by the helper's pipe thread while Media Foundation decodes on its own thread
  (`system/media_foundation/remote.rs`).
- Decoding: thumbnails in software only (no Direct3D device or manager, no hardware
  transforms, DXVA disabled, so no content reaches a GPU driver). Playback first opens
  the media in software and reads the video's subtype, picture size and frame rate
  (`system/media_foundation/probe.rs`); a codec Media Foundation has no decoder for is
  reported then, with no device made. Up to 1080p30 of pictures (width x height x frame
  rate, 30 frames a second when the stream states none) decodes in software on that
  reader, with no Direct3D device at all; larger pictures, and HEVC, VP9 and AV1 at any
  size, decode on the GPU, which opens the media a second time with the device. On one
  laptop a 720p30 H.264 clip then opened to its first frame in a median 110 to 135 ms
  instead of 200 to 210 ms, and a 2160p30 one, still on the GPU, in about 290 ms either
  way (seven runs each, under varying load). On the GPU, playback decodes
  through DXVA when the default adapter offers a Direct3D 11 video device
  (`system/media_foundation/gpu.rs`): Media Foundation's own decoder gets the device's
  DXGI manager, hardware transforms stay off, and each decoded picture is read back and
  converted where its copy is mapped. Without such a device, or when opening with it
  fails, playback decodes in software. DXVA makes its decoder at the first read, so a
  stream the device cannot decode fails only there: until the first frame, a failure
  reopens the reader once in software at the same position. The display driver loads
  only if it passes the Microsoft-signed policy (WHQL-signed drivers do); where a device
  decodes, a test checks that it still does under the policy
  (`playback_decodes_on_the_gpu_with_only_signed_images`). GPU and software decoding gave
  the same pictures byte for byte (`compare_gpu_with_software`, which fails when no frame
  came from the GPU). One reader decodes the first
  video stream, a second one the first audio stream, so PCM demand stays independent of
  the video. A video pull is bounded like the
  other families' (`src/decode_budget.rs`): it may drop 65,536 frames before a seek target
  and make 1,048,576 sample reads, so a seek far into a long group of pictures decodes from
  its key frame. Media Foundation demuxes on its own threads, so bytes are not counted.
  For playback the decoder gets one worker thread per 1080p60 of pictures (from the
  stream's size and frame rate, 60 frames a second when it states none), at least two and
  at most the logical processors (`CODECAPI_AVDecNumWorkerThreads`, set only when the
  decoder answers that it supports the setting). Left to choose for itself, the decoder
  ran about twelve threads more and cost 1.4 to 2.1 times the processor time per frame of
  two threads
  ([measurements](../../docs/verification/2026-12-04-video-playback-speed.md)). A
  thumbnail decodes one picture against a deadline, so its decoder keeps its own choice.
- Pictures: the decoder's NV12, P010, YUY2, I420 or YV12 output is converted here with
  its stated BT.601 or BT.709 matrix and range, each output pixel averaging its whole
  box of source samples, then turned upright from the track's rotation; BT.709 and
  BT.601 transfers are re-encoded as sRGB as in the bundled profile, and HDR or
  BT.2020 video is refused like there. The conversion runs row by row in fixed point. A
  frame shown at its own size takes each pair of pixels' chroma terms from per-value
  tables and writes upright rows in place; a shrunk frame totals each box from prefix
  sums of its rows, so a wider box costs no more. Playback converts into the allocation
  of a frame already sent, which the playback loop hands back
  (`PlaybackDecoder::recycle`), and the reader keeps its colour tables and scratch rows
  (`convert::Converter`), so a playing video allocates no frame memory. In a release
  build a synthetic 1080p frame took about 2.3 ms at its own size (7% of a core at 30
  frames a second) and 4.4 ms shrunk to 720p; frames straight from the decoder took 2.7 to
  5 ms at their own size
  ([measurements](../../docs/verification/2026-12-04-video-playback-speed.md)). This
  converter turns the picture upright and applies the transfer as it writes each row,
  in the same pass; it shares only the transfer tables (`src/colour.rs`) with the other
  families, which share `src/orient.rs` for that last step. The development profile
  optimizes the helpers too, since an unoptimized conversion cannot keep up with
  playback.
- Audio: Media Foundation converts to 48 kHz stereo 16-bit PCM; the shared timeline
  (`src/pcm.rs`) drops the preroll before a seek target, joins decoded frames whose
  rounded timestamps are a frame apart and fills gaps and the tail with silence
  (`tests/media_foundation.rs` decodes a 440 Hz tone at 48 and 44.1 kHz without a break).
- Scheduling: the playback helper registers Media Foundation's work queues with the
  Multimedia Class Scheduler Service as `Playback` (`MFRegisterPlatformWithMMCSS`, and
  `MFUnregisterPlatformFromMMCSS` before Media Foundation stops). The source readers hand
  every sample between those queues' threads, so with every processor busy each hand-off
  waited for a time slice: half a second of AAC sound, some twenty compressed frames,
  took about 600 ms to decode instead of 2 ms, and the sound broke up. Registered, the
  queues run ahead of programs at normal priority (the service keeps its share of the
  processor for the rest); the video decoder's own threads stay at normal priority. A
  computer without the service plays unregistered. Thumbnails do not register
  ([measurements](../../docs/verification/2026-12-07-high-dpi-large-windows.md#sound-from-media-foundation-on-a-busy-computer)).
- Images: before reading any content the helpers switch on Windows' binary signature
  policy for Microsoft-signed images only (`SetProcessMitigationPolicy`), so a codec
  pack's decoder or byte-stream handler registered system-wide cannot load into
  them. Store codec extensions are signed by Microsoft and still load.
- A codec without a Windows decoder ends in `NoDecoder` with that codec; content that
  Media Foundation does not recognise ends in `NoDecoder` without one.

Build the Windows platform helpers without FFmpeg:

    cargo build --config <worker SDK registry.toml> --no-default-features --features system,playback-worker

Tests generate their H.264 + AAC (and, where a GPU encoder exists, HEVC) MP4 fixtures
at test time with Media Foundation's own encoders (`tests/fixtures/mf_writer.rs`); no
encoded fixture is committed. Run them with the default features plus
`--features system,playback-worker`.

## Distribution FFmpeg and GStreamer (Linux platform helpers)

The Linux platform helpers decode with libraries the user's distribution installed.
Nothing is bundled, and the helpers link neither family: both are loaded at run time
(`src/system/linux/`), before the helper enters the worker sandbox.

- First the distribution's FFmpeg: libavformat, libavcodec, libavutil, libswscale and
  libswresample of one series, libavcodec 58 to 63 (FFmpeg 4 to 9), found by soname,
  newest series first. The first library loads with its dependencies or not at all;
  after that the series is committed, the other four must match it, and every
  library's reported version must have the soname's major and be no older than the
  oldest release of that series. A process never maps two series: loading refuses
  when any FFmpeg is already mapped.
- Struct layouts differ between series. `src/system/linux/ffmpeg/layouts.rs` holds the
  field offsets per series, generated by `scripts/generate-ffmpeg-system-layouts.py`
  from the public headers of the first and last release of each series (4.0 and 4.4.8,
  5.0 and 5.1.10, 6.0 and 6.1.6, 7.0 and 7.1.5, 8.0 and 8.1.3, 9.0 and 9.1); a field is
  used only when every probed release of the series declares it at the same offset.
  The generated file also records each called function's declaration per series.
  Channel layouts (a 64-bit mask before FFmpeg 5.1, `AVChannelLayout` after) and the
  display matrix (stream side data before FFmpeg 7, codec parameters after) use the API
  generation the series has. `scripts/tests/test_ffmpeg_system_layouts.py` checks the
  tables against the headers again.
- FFmpeg reads only through a custom AVIO context over the brokered capture, with an
  empty protocol whitelist, a refusing `io_open`, the container whitelist of the
  registered extensions (MP4/MOV, Matroska/WebM, AVI, Ogg and ASF for `.wmv`/`.asf`)
  and the bundled profile's pixel bound. Thumbnails decode and scale on one thread. The
  playback helper (from 0.7.9) decodes with frame and slice threads and scales in slices,
  one thread per logical processor up to eight, after entering the sandbox with
  `enter_allowing_threads` ([SECURITY.md](../../SECURITY.md#playback-helper-threads)).
  The bundled helper does the same with the bundled FFmpeg, built with POSIX threads on
  Linux and Win32 threads on Windows. On Linux both playback helpers allow glibc two
  allocator arenas (`playback_worker::limit_malloc_arenas`), so their threads stay
  within the address-space limit (512 MiB for the bundled helper, 1 GiB for the platform
  helper).
- Then GStreamer 1.x, declared by hand against its stable 1.x C ABI. A fixed list of
  plugins is loaded from the folder beside libgstreamer: base (typefind, converters,
  Theora, Vorbis, Opus), good (MP4/MOV, Matroska/WebM, AVI, audio parsers, VP8/VP9,
  FLAC, mpg123), bad (video parsers, OpenH264, libde265, dav1d, AOM AV1, faad, fdk-aac,
  DTS), ugly (a52dec, and the ASF demuxer `asf` for `.wmv`/`.asf`), and gst-libav only
  when no distribution FFmpeg was loaded; Windows Media Video (WMV 1/2/3, VC-1) and
  Windows Media Audio have no GStreamer decoder but gst-libav's. The `asf` plugin also
  registers an RTSP extension and an RTP depayloader, which no graph here selects (they
  take no demuxed caps, and no network source is loaded). The Ogg demuxer is not
  loaded: fed in push mode it starts a thread of its own, which the sandbox refuses and
  on which GLib aborts the helper, so Ogg (`.ogg`, `.ogv`) reaches only FFmpeg and
  GStreamer reports it as a missing decoder. A test checks that every other extension in
  `thumbnailer.json` has its container in both lists. Device,
  hardware-decoder, network, display and capture plugins are never loaded, and neither
  are the user's plugin folders: there is no plugin registry at all.
- The GStreamer graph runs on the helper's one thread with no pipeline, bus, queue,
  decodebin or appsrc (each starts threads). The helper owns a source pad and pushes
  the brokered bytes into the demuxer; demuxing, parsing, decoding and conversion run
  inside each push and the output reaches the helper's sink pad before the push
  returns. Elements are chosen like decodebin chooses them: typefind, the best-ranked
  demuxer, a parser when one exists, the best-ranked decoder, each with one thread.
  Seeking uses the demuxers' push-mode seek: a demuxer turns a time seek into a byte
  seek on the helper's pad, which flushes and restarts the pushes there (this is also
  how an MP4 whose index follows the media is read). The video graph seeks to the key
  frame before the target; the audio graph seeks to 80 ms before the target without
  snapping to a key frame, so its segment does not move back with the video's key frame.
  Audio before that segment start is clipped by the decoder or dropped at the helper's
  sink pad, and the PCM timeline drops the rest of the preroll, up to the target. Push sizes follow the observed
  bytes per decoded frame, so one push completes about two frames. Frames before a
  playback seek target are dropped before they are copied; when the video ends before
  the target, the graph seeks to it once more without dropping and keeps the last frame
  before it. Decoded output waiting
  for its consumer is bounded to 64 MiB (always at least one frame): output beyond it
  is dropped, so highly compressed video (a static screencast) cannot exhaust the
  helper's memory within one push.
- Pictures are converted by libswscale or by videoconvert and videoscale with the
  stream's matrix and range; the size bound, rotation (display matrix, or
  `image-orientation` tags), the BT.709-to-sRGB transfer and the HDR/BT.2020 refusal
  follow the bundled profile. Audio is mixed down and resampled to 48 kHz stereo 16-bit
  by libswresample or audioconvert and audioresample; the shared timeline (`src/pcm.rs`)
  assembles blocks.
- A video codec that neither family decodes ends in `NoDecoder` naming the codec (from
  FFmpeg's demuxer, which names codecs it cannot decode, or GStreamer's caps) and what
  was tried (`Tried` bits 2 and 4); a container no family recognises is invalid data,
  and one without video is unsupported. Audio no family decodes plays as an
  unavailable track, as in the bundled profile.

Build the Linux platform helpers without FFmpeg and without an rpath, so no library
beside them can be found by soname (the packaging script unsets `RUSTFLAGS`):

    cargo build --config <worker SDK registry.toml> --no-default-features --features system,playback-worker

Test them the same way, with `--test-threads=1`. The tests encode their fixtures at
test time with the distribution's `ffmpeg` command (H.264 + AAC MP4, also with the
index after the media, HEVC + AAC Matroska, MPEG-4 Part 2 + MP3 AVI, Windows Media
Video 8 + Windows Media Audio 2 in `.wmv` and version 7 + 1 in `.asf`, a rotated MP4, a
4K H.264 MP4); none is committed. FFmpeg encodes no WMV 9 or VC-1, so those decoders
are not exercised. The audio timeline tests need no encoder: they author Matroska with
raw video and silent Opus frames (`tests/fixtures/matroska.rs`, also used by the bundled
profile's tests) and play it through GStreamer, the distribution's FFmpeg and each
private build. Each test that loads a family runs in a forked
child, because a process maps one FFmpeg series; some children enter the real worker
sandbox first. `tests/system_linux.rs` runs the built helpers as the host does and
checks their dynamic section. Optional coverage: `MIDNIGHT_TEST_FFMPEG_DIRS` (folders
of private FFmpeg builds of other series, each with the H.264 and AAC decoders),
`MIDNIGHT_TEST_FFMPEG_NO_HEVC` (a private build without the HEVC and MPEG-4 Part 2
decoders, like a distribution build without them) and `MIDNIGHT_FFMPEG_HEADERS`
(extracted release headers, for the layout check). Tests whose library, plugin or
encoder is missing report it and skip that part.

Primary sources checked 6 November 2026:

- [FFmpeg release versions](https://www.ffmpeg.org/download.html)
- [FFmpeg security fixes](https://www.ffmpeg.org/security.html)
- [FFmpeg license terms](https://github.com/FFmpeg/FFmpeg/blob/n9.0.2/LICENSE.md)
- [ffmpeg-next 9.0.0 manifest and features](https://github.com/zmwangx/rust-ffmpeg/blob/v9.0.0/Cargo.toml)

After a change to the bundled profile, check an eligible VP9 and Opus MP4 on Windows
and Linux through both installed bundled helpers: its thumbnail, then playback, pause,
seek, source revocation, end of file and closing through F3. On Windows an MP4 is
played by the Media Foundation helper first, so check playback where the VP9 Video
Extensions are not installed, or the bundled playback helper is not the one tested.

[FFmpeg license and configuration guidance](https://ffmpeg.org/legal.html)
