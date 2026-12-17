# Image viewer: the fitted view on several threads — 8 December 2026

The owner reported that JPEG photos from a mobile phone still open much more slowly
than in another image viewer, after the decoding changes of
[7 December](2026-12-07-image-decoding-speed.md). This record measures where the image
viewer's time goes on such a photo, through the real sandboxed provider process, and
the change that draws the fitted view on several threads.

## Method

- Machine: Windows 11, Intel Core i7-13800H (20 logical processors), toolchain 1.99.1,
  release builds. Other sessions shared the machine; the processor load was 21 % after
  the comparison.
- Photo: a Google Pixel photo, 3072 × 4080 (12.5 MP), baseline JPEG, 4:2:0, no restart
  markers, an embedded sRGB profile (Google 2016), no EXIF orientation. Generated
  photos: the `tests/decode_speed.rs` fixtures of `plugins/image-decoder` (12 and 24 MP,
  written with `MIDNIGHT_DECODE_SPEED_DIR`).
- `crates/midnight-image-viewer-host/examples/image_fit_timing.rs` (new) opens each image
  in the image viewer of a private test installation (the package built by
  `plugins/midnight-viewer-image/scripts/build.ps1`, in a folder only the user, the
  system and administrators can change) and draws the fitted view of a window as the
  engine asks for a first paint (`image_scene::Scene::next_band`): one strip per row of
  256 × 256 tiles, one request at a time. It then asks for the same strips at 1:1,
  which costs the provider only a copy: the transport. No window is created.
- "Before" is the package built from `32e51751` (`git archive` into `_build/before-src`),
  "after" the change. Three rounds alternated the two builds; each process opens every
  image three times, and the table gives the minimum of the second and third openings.
- `plugins/midnight-viewer-image/examples/decode_timing.rs` (now with `--strips`) and the
  ignored `measure_reduction` test time the provider's code in one process, and a
  scratch program (not committed) timed `zune-jpeg` 0.5.15 alone.

## Where the time went

For the Pixel photo in a 2250 × 1400 window (scale 0.343), before the change:

| Step | Time |
| --- | ---: |
| Starting the sandboxed provider process until its first source read | about 78 ms |
| Reading the 2.4 MB file in ten 256 KiB broker reads (the host reopens and checks the file for each) | about 10 ms |
| Decoding to RGBA (`zune-jpeg` alone: 37.5 ms; luminance alone: 27.4 ms) | 42–48 ms |
| Drawing the fitted view: six strips of 1280 × 256 (the area filter on one thread) | 62–70 ms |
| of which the transport of the strips, measured at 1:1 | 13–20 ms |

The application starts a spare provider process before an image is opened, so the
process start is normally not waited for. The area filter was the largest part, and it
grows with the window: 104–118 ms for nine strips in a 3800 × 2300 window. Entropy
decoding cannot be split without restart markers, which phone photos like this one do
not have; the parts of the decoder that could be (the transform of the color channels,
upsampling and color conversion) take about 10 ms.

Each viewport request also costs about 1.6 ms besides drawing and transport: the host
checks the source twice (reopening the file) and supervises the exchange on a thread of
its own. A first paint makes six to nine requests; a later view of single tiles (zoom
and pan) makes one per tile.

## Change

On Windows the image viewer starts seven threads (at most eight with the request's own,
fewer on machines with fewer processors) before it decodes, and draws each reduced view
that covers more than 131,072 source pixels in bands of output rows, one per thread.
Each output row is computed with the same operations as on one thread, so every frame is
identical; `bands_on_threads_draw_the_same_frame` compares them at fitted and fractional
origins with transparency. The threads read only the retained decoded pixels. Linux
keeps one thread: the viewer enters the sandbox that refuses threads (`enter`), and
allowing them there needs its own security review.

The threads are started before decoding because a process's first threads could take
long to run: in a freshly built `decode_timing` the first band on a new thread started
about 93 ms after it was handed over, every later one at once. The provider in the test
installation did not show this (its slowest first strip took 6–10 ms), but starting the
threads early lets such a delay pass while the image decodes.

A larger pipe buffer between the host and the provider (1 MiB instead of 64 KiB) was
tried for the transport and not kept: the strips at 1:1 took 24–29 ms with it and
21–25 ms without.

## Results

Minimum times in ms. "Open" is the provider's start, the source reads and the decoding;
"fit" the fitted view's strips, including their transport (the "transport" column is the
same strips at 1:1, after the change).

| Window | Image | Open, before / after | Fit, before → after | Transport | Open + fit, before → after |
| --- | --- | ---: | ---: | ---: | ---: |
| 2250 × 1400 | Pixel photo, 12.5 MP | 129 / 136 | 66 → 29 | 14 | 195 → 166 |
| 2250 × 1400 | 12 MP baseline 4:2:0 | 144 / 149 | 74 → 36 | 17 | 218 → 185 |
| 2250 × 1400 | 12 MP, EXIF orientation 6 | 168 / 177 | 61 → 30 | 13 | 230 → 206 |
| 2250 × 1400 | 12 MP, Display P3 profile | 156 / 155 | 74 → 36 | 18 | 230 → 192 |
| 2250 × 1400 | 12 MP progressive 4:2:0 | 254 / 253 | 76 → 35 | 17 | 330 → 288 |
| 2250 × 1400 | 24 MP baseline 4:2:0 | 209 / 199 | 102 → 41 | 16 | 311 → 240 |
| 2250 × 1400 | 12 MP PNG, RGB | 280 / 265 | 73 → 34 | 15 | 353 → 298 |
| 3800 × 2300 | Pixel photo, 12.5 MP | 122 / 126 | 104 → 47 | 22 | 226 → 172 |
| 3800 × 2300 | 12 MP baseline 4:2:0 | 142 / 141 | 140 → 60 | 31 | 281 → 201 |
| 3800 × 2300 | 12 MP, EXIF orientation 6 | 166 / 165 | 97 → 46 | 22 | 263 → 210 |
| 3800 × 2300 | 12 MP, Display P3 profile | 156 / 156 | 136 → 64 | 29 | 292 → 219 |
| 3800 × 2300 | 12 MP progressive 4:2:0 | 247 / 255 | 134 → 62 | 31 | 381 → 316 |
| 3800 × 2300 | 24 MP baseline 4:2:0 | 202 / 206 | 175 → 74 | 34 | 377 → 281 |
| 3800 × 2300 | 12 MP PNG, RGB | 269 / 276 | 134 → 62 | 29 | 403 → 338 |

The fitted view takes 55–60 % less time for every image and both windows. Without the
process start, which the spare provider hides, the Pixel photo's first view in the
smaller window went from about 117 ms to about 87 ms. On one thread in one process, a
fitted frame of a 4000 × 3000 image at 0.36 took 41.1 ms and 8.7 ms with the threads,
and of a 6000 × 4000 image at 0.27 66.1 ms and 12.8 ms (`measure_reduction`).

Not measured: the engine's and the window's own work after a strip arrives (premultiplying,
splitting into tiles, uploading and drawing), which needs the application's window.

## Remaining

- Decoding (42–48 ms for the Pixel photo) is now the largest part. Decoding a JPEG at a
  half, quarter or eighth of its size in the DCT domain would cut the transform, the
  color conversion and the fitted view's filter for a view at those scales, but
  `zune-jpeg` cannot; it needs a patched decoder or another one, and a full decode
  when the view is zoomed in.
- The host's two source checks and supervision thread per request (about 1.6 ms), which
  a zoom or pan of a large window pays for every tile.
- Opening the next file of the folder in advance, so that moving to it shows a view
  that is already drawn.
- Threads on Linux, which need the image viewer to enter with `enter_allowing_threads`
  and a security review.

## Tests

- `cargo test --locked` in `plugins/midnight-viewer-image` (debug, Windows): 29 passed,
  one ignored, none failed; `cargo clippy --all-targets --locked -- -D warnings` and
  `cargo fmt --all -- --check` there: clean.
- `cargo clippy -p midnight-image-viewer-host --all-targets --locked -- -D warnings` and
  `cargo fmt --all -- --check` in the application workspace: clean.
- Linux: not run.
