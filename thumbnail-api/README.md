# Thumbnail executable API 0.1.3

This workspace is separate from the viewer plugin API/SDK and does not extend
their binary viewer ABI. `midnight-thumbnail-sdk` is at 0.2.4.
`midnight-thumbnail-sdk` and `midnight-worker-sdk` are the only Midnight
dependencies an independent decoder needs; neither references application crates.

Installed providers live only in `thumbnailers/` next to the application executable.
Each has a bounded JSON manifest with the exact fields shown in the independent
image/video projects: protocol `1`, stable provider ID, decoder/cache version,
one executable basename, lowercase extension hints and a video flag. Windows
installation appends `.exe` to the manifest executable. Trust checks cover the
installation ancestry and each manifest/helper. The host does not download plugins,
search PATH, pass media paths, or invoke shells. Extension hints choose a decoder;
the decoder still validates content and may reject it.

The worker host first sends `MWS1` limits. Before reading any media request the SDK
verifies Windows AppContainer/job restrictions or installs Linux seccomp/rlimits,
then replies `MWR1`. `MTH1` length-prefixed messages follow. Requests specify a
source length, maximum dimensions, request identity and frame index 0–5. Helpers
read/seek through bounded read-only broker messages. Each read asks for at most
256 KiB within the captured length, and the SDK fails it unless the reply has
exactly that length, as the image-viewer SDK does; a short reply means the source
changed. SDK 0.2.1 adds this check (0.2.0 accepted a shorter nonempty reply); the
released 0.2.0 package is not replaced. API 0.1.1 keeps every message byte for byte;
`write_message` writes the prefix and fixed fields at once and then a reply's data or
a frame's pixels straight from the message, without copying them. API 0.1.2 reserves
the 34 header bytes a Request takes, so its header no longer grows once per message;
no byte on the wire changes. SDK 0.2.2 only pins API 0.1.2. API 0.1.3 raises the
largest frame (`MAX_EDGE`) from 512 to 1,024 pixels a side (`MAX_FRAME_BYTES` 4 MiB), so a
panel preview of the largest thumbnail size is drawn pixel for pixel at 200 % scaling;
a provider built with API 0.1.2 refuses a request above 512 pixels, so the application's
providers are rebuilt with SDK 0.2.3, which only pins API 0.1.3. SDK 0.2.4 only pins
`midnight-worker-sdk` 0.2.2, whose `enter_allowing_threads` the video playback helper uses;
thumbnail providers keep entering with `enter`. API 0.1.1 and SDK 0.2.1
first declared `license = "GPL-3.0-or-later"`. Responses contain
exact-size straight-alpha RGBA8 sRGB pixels or a failure; no paths, URLs, HTML or
executable content are accepted as results. The parent validates identity, size,
source revision, cancellation and deadlines before accepting a frame.

Frame zero is the ordinary static preview. Frames one through five are additional
video samples, requested only for visible selected/hovered items. Every accepted
frame is persisted before presentation. Unavailable helpers retain ordinary icons;
there is no in-process decoder fallback.

`api/tools/package` binary `worker-packages` emits a separate deterministic package
registry and vendored SDK bundle under an explicit `_build` directory. It always
packages the worker, thumbnail, filesystem and image-viewer APIs/SDKs and fails if
any of them is missing. Existing viewer release archives and checksums remain
unchanged. The image and video thumbnail plugins pin the released SDK versions from
the `midnight` registry that this bundle provides.
