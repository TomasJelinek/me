# Image decoding speed: JPEG first

Date: 7 December 2026. Windows 11, Intel Core i7-13800H (20 threads), 32 GB, while
other sessions built and tested on the same machine. Code: `plugins/image-decoder`,
`plugins/midnight-viewer-image/src/sampling.rs` and the `vendor/image` JPEG patch
([MIDNIGHT_PATCH.md](../../vendor/image/MIDNIGHT_PATCH.md)).

## How it was measured

- **Fixtures.** `plugins/image-decoder/tests/decode_speed.rs` generates photo-like
  pictures (light and color gradients, structure at two scales, sensor-like grain) and
  encodes them with `tests/support/jpeg.rs`, a small test-only encoder: baseline and
  progressive (libjpeg's standard scan script with successive approximation), 4:2:0
  and 4:4:4, quality 90, optimized Huffman tables. At 2.6 bits per pixel for 4:2:0 they
  are about the size of camera photos (24 MP: 7.9 MiB). 12 MP variants carry an
  embedded sRGB profile, a Display P3 profile or EXIF orientation 6 (rotate 90°);
  12 MP PNG (RGB and RGBA) and lossless WebP come from image-rs's encoders. The test
  `generated_jpegs_decode_to_the_picture_they_encode` checks that the progressive and
  baseline encodings of a picture decode to identical pixels.
- **Paths.** `measure_decoding` calls `midnight_image_decoder::decode` as the image
  viewer does (`None`: the full, oriented, color-managed RGBA original that it retains)
  and as the thumbnailer does (`Some((256, 256))`). Input comes from memory, so broker
  reads are not part of it. The image viewer's own `examples/decode_timing.rs` (its
  shipped release profile, fat LTO) timed `midnight_viewer_image::decode` and the first
  fitted 1920 × 1080 frame from the same files written to disk.
- **Before and after.** The "before" binaries were built from the parent commit's
  `plugins/image-decoder`, `plugins/midnight-viewer-image` and `vendor/image` with the
  same benchmark sources. Load from other sessions moved single runs by 20–50 %, so the
  two binaries ran alternately, three rounds of five runs each (viewer: five rounds of
  one), and each cell is the **minimum** over all runs.

## Where the time went (before)

Stage times of a 24 MP baseline 4:2:0 JPEG (minimum of five, image-rs called directly):
zune-jpeg's decode to RGB 91 ms, image-rs's RGB→RGBA expansion 31 ms, header and
metadata reads under 2 ms. Rotating the RGBA image a quarter turn with image-rs's
`apply_orientation` took 136 ms, longer than decoding it. Progressive JPEGs spend 2.5
to 3 times as long as baseline ones inside zune-jpeg itself. An embedded ICC profile
added 12–16 ms at 12 MP, also when it was sRGB. A thumbnail decodes the whole image
and then reduces it; image-rs's `thumbnail` reads each pixel through a bounds-checked
accessor and took about 30 ms of a 24 MP thumbnail.

zune-jpeg 0.5.15 already uses AVX2 for IDCT, upsampling and color conversion (runtime
detection, the `x86` default feature). It has no scaled (DCT-domain) decoding and no
threads, so a thumbnail still decodes every coefficient.

## Changes

1. **JPEG straight to RGBA.** `vendor/image` gains `JpegDecoder::read_image_rgba8`,
   which asks zune-jpeg for RGBA output: its own SIMD color conversion writes the
   alpha channel. A full decode of a YCbCr, YCCK or CMYK JPEG no longer creates an
   RGB image and expands it, which also lowers its peak memory by 3 bytes per pixel
   (72 MB for 24 MP). Thumbnails keep the RGB decode, which is smaller to reduce.
2. **Expansion and orientation over slices** (`src/pixels.rs`). Other RGB, gray and
   gray-alpha images are expanded to RGBA in one pass; flips and the half turn work in
   place; quarter turns and transpositions copy through 64 × 64 tiles.
3. **Thumbnail filter from column sums.** The same boxes, sums and rounding as
   image-rs's `thumbnail`, computed per output row from column sums over slices.
4. **No conversion for sRGB profiles.** A profile whose conversion leaves every probed
   color unchanged is not applied. moxcms 0.8.1 maps all 16,777,216 colors through its
   own sRGB profile to themselves (checked exhaustively, also after encoding and
   parsing the profile); the probe takes every level of each primary, secondary and
   gray, an 18-level lattice and four alpha values (every level for gray profiles).
   Display P3 changes 16,762,302 colors and is still converted.
5. **Viewer: a reduced row is reused.** The fit filter keeps the horizontal reduction
   of a source row that two output rows share. Frames are bit-identical.

Output: `tests/raster_equivalence.rs` compares full decodes and thumbnails (64 × 64 and
150 × 40) of 4:4:4 and 4:2:0, baseline and progressive JPEGs in all eight EXIF
orientations with image-rs's generic pipeline (`thumbnail`, `apply_orientation`,
`into_rgba8`): identical. Unit tests compare the orientation, expansion and thumbnail
code with image-rs's for 8-bit gray, gray-alpha, RGB and RGBA images of sizes around
the tile edge. Images with an sRGB-equivalent profile are the one case whose pixels
can differ from before, and only where the profile's conversion would have moved a
color that the probe does not contain.

## Results

Shared decoder, `measure_decoding`, milliseconds (minimum of 15 runs each, the two
builds alternating; processor load 47 % when the run started, 9 % when it ended):

| Case | File MiB | Full before | Full after | 256 thumbnail before | 256 thumbnail after |
| --- | ---: | ---: | ---: | ---: | ---: |
| jpeg-4K-baseline-420 | 2.7 | 47 | 35 | 46 | 37 |
| jpeg-4K-progressive-420 | 2.6 | 112 | 99 | 110 | 102 |
| jpeg-4K-baseline-444 | 5.1 | 72 | 58 | 70 | 62 |
| jpeg-4K-progressive-444 | 4.8 | 173 | 160 | 173 | 163 |
| jpeg-12MP-baseline-420 | 4.0 | 68 | 50 | 66 | 53 |
| jpeg-12MP-progressive-420 | 3.7 | 162 | 143 | 158 | 148 |
| jpeg-12MP-baseline-444 | 7.3 | 101 | 85 | 98 | 86 |
| jpeg-12MP-progressive-444 | 6.9 | 253 | 233 | 250 | 236 |
| jpeg-12MP-baseline-420-srgb-icc | 4.0 | 80 | 51 | 65 | 53 |
| jpeg-12MP-baseline-420-p3-icc | 4.0 | 80 | 64 | 65 | 54 |
| jpeg-12MP-baseline-420-rotated | 4.0 | 121 | 75 | 65 | 53 |
| png-rgb-12MP | 30.2 | 86 | 85 | 84 | 76 |
| webp-lossless-rgb-12MP | 27.0 | 136 | 132 | 135 | 124 |
| png-rgba-12MP | 33.0 | 75 | 74 | 100 | 96 |
| jpeg-24MP-baseline-420 | 7.9 | 129 | 98 | 125 | 104 |
| jpeg-24MP-progressive-420 | 7.4 | 320 | 289 | 307 | 294 |
| jpeg-24MP-baseline-444 | 14.7 | 204 | 167 | 195 | 172 |
| jpeg-24MP-progressive-444 | 13.7 | 497 | 471 | 498 | 472 |

- Full JPEG decodes: 16–26 % less time for baseline files (24 MP 4:2:0: 129 → 98 ms),
  5–12 % for progressive ones, whose time is mostly zune-jpeg's.
- An embedded sRGB profile now costs nothing (12 MP: 80 → 51 ms, the same as without
  a profile); Display P3 is still converted (80 → 64 ms).
- EXIF orientation 6 (rotate 90°): 121 → 75 ms at 12 MP.
- Thumbnails: 11–20 % less time for baseline JPEG, 4–7 % for progressive JPEG and 4–10 %
  for PNG and WebP, all from the thumbnail filter (a thumbnail's decode is unchanged).
- PNG and WebP full decodes: within noise (the expansion they gained was 4–8 ms).

Image viewer, `examples/decode_timing.rs --viewport 1920x1080`, release build with the
plugin's own profile, milliseconds (minimum of five alternating runs; this run was taken
before the final run above, with all decoder changes and the reused row):

| File | Decode before | Decode after | Fit before | Fit after |
| --- | ---: | ---: | ---: | ---: |
| jpeg-12MP-baseline-420-p3-icc | 135.6 | 113 | 90.4 | 51.9 |
| jpeg-12MP-baseline-420-rotated | 121.8 | 74.7 | 33.4 | 31.6 |
| jpeg-12MP-baseline-420-srgb-icc | 81.8 | 50.8 | 45.2 | 41.6 |
| jpeg-12MP-baseline-420 | 69.4 | 53.4 | 45.4 | 39.7 |
| jpeg-12MP-baseline-444 | 106 | 84.2 | 46.2 | 39.5 |
| jpeg-12MP-progressive-420 | 182.5 | 154.2 | 47.3 | 40.4 |
| jpeg-12MP-progressive-444 | 261.8 | 252.1 | 42.6 | 40.6 |
| jpeg-24MP-baseline-420 | 127.2 | 101.8 | 67.1 | 65.7 |
| jpeg-24MP-baseline-444 | 202.9 | 170.9 | 69.1 | 68.1 |
| jpeg-24MP-progressive-420 | 341.3 | 314.2 | 67.6 | 64.6 |
| jpeg-24MP-progressive-444 | 538 | 505.1 | 67.4 | 66 |
| jpeg-4K-baseline-420 | 46.1 | 39.7 | 29.5 | 32.3 |
| jpeg-4K-baseline-444 | 71.5 | 60.7 | 30.1 | 33.1 |
| jpeg-4K-progressive-420 | 121.9 | 107.5 | 29.9 | 31.8 |
| jpeg-4K-progressive-444 | 188.1 | 166.5 | 31.2 | 31.8 |
| png-rgb-12MP | 100.9 | 96.8 | 42.4 | 41.6 |
| png-rgba-12MP | 89.1 | 89.2 | 43.8 | 40.5 |
| webp-lossless-rgb-12MP | 163.7 | 163.3 | 41.7 | 38.6 |

The fitted frames before and after are the same pixels; their times differ by noise
except for about 5 %: `measure_reduction` in `src/sampling.rs`, run alternately on the
parent commit's filter and this one, gave 48.5–48.8 against 45.6–46.7 ms for 12 MP to
1440 × 1080 and 77.5–78.5 against 73.2–74.0 ms for 24 MP to 1620 × 1080. The Display P3
row's "before" was a disturbed run (the shared decoder's own measurement above shows
80 → 64 ms).

Tests, all passing on Windows: `cargo test --release` and `cargo clippy --all-targets --
-D warnings` in `plugins/image-decoder`; `cargo test --release --all-targets` and clippy
in `plugins/midnight-viewer-image` and `plugins/midnight-thumbnail-image` (with the worker
SDK bundle from `worker-packages`); `cargo fmt --check` in all three;
`scripts/check-source-size.sh`. Linux was not run.

## Tried and not kept

- **Single-precision fit filter for opaque images:** 1.3–1.4 times as fast (24 MP to
  1620 × 1080: 44 instead of 62 ms), but 296 of 135,340 samples of a noise image came
  out one level apart from the double-precision filter. Not worth a changed frame.
- **Adding source rows before columns in the fit filter:** slower (74 instead of 62 ms)
  and it flipped 17 exact .5 ties.

## Remaining

- **Progressive JPEG** stays 2.5–3 times as slow as baseline inside zune-jpeg; 24 MP
  progressive 4:4:4 still takes about half a second. Faster progressive decoding needs
  changes inside zune-jpeg (or another decoder), which is a dependency decision.
- **Thumbnails of large JPEGs** still decode every pixel: zune-jpeg cannot decode at
  1/2, 1/4 or 1/8 scale. A DC-only or scaled-IDCT path would make a 24 MP thumbnail
  several times faster, and a progressive one could stop after its DC scans.
- **Threads** would help both, but the Linux worker sandbox refuses new threads
  (`worker-api/midnight-worker-sdk/src/linux.rs`); not changed here.
- **The viewer's fitted first frame** (about 45 ms for 12 MP and 75 ms for 24 MP at
  1920 × 1080) is now about 40 % of opening a large photo. Exact double-precision
  arithmetic left little room; a faster filter would change frames slightly.
- PNG and WebP decoding is bound by their decoders (png, image-webp); they gained only
  the faster RGB→RGBA expansion.
