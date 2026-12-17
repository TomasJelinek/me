# Viewer worker hot paths — 29 November 2026

A review of the viewer engine's worker (`crates/midnight-viewer-engine/src/worker*.rs`)
found four costs paid per input, per paint or per published page that grow with the page.
Each was measured, removed without changing what the worker shows, and measured again.

## Method

- Machine: Windows 11, Intel Core i7-13800H (20 logical processors); toolchain 1.99.1;
  the `release` profile. Other sessions shared the host; no compiler ran during the
  measured runs.
- Harness: `measure_worker_hot_paths` in `src/worker_hot_path_tests.rs` (new, ignored;
  listed in the [manual measurements table](../developer/test-execution.md#manual-measurements-probes-and-traces)):

  ```sh
  cargo test -p midnight-viewer-engine --release --lib hot_paths -- --ignored --nocapture
  ```

  It builds a 2 MiB file of rows of 60,000, 16,000, 2,400 or 120 bytes (words of 3 to 8
  letters) and shows, from a quarter into it, the largest page the worker joins: for
  unwrapped rows 1 MiB in row groups with a colour span every 6 bytes (65,536 spans,
  `MAX_ROWS_BYTES` and `MAX_ROWS_SPANS`); for wrapped rows one layout of 120 KiB with
  4,096 spans. Like the Source viewer's pages, it has an anchor at every scalar. The
  worker paints the window and its prepared strips, then the harness times, as the mean of
  up to 20 or 200 calls after one warm-up call:
  - **Strip revalidation**: every prepared strip's hash checked against the shown page,
    which a drag-selection move, a retained refill or a raw scroll step does.
  - **Status line**: `Ln, Col` of a selection that ends on the page's last row, counted from
    the page's first byte, which every Source paint does.
  - **Kept link focus**: `link_page_shown` with a link every 64 bytes and the last one
    focused, which every published page does while a link has keyboard focus.
  - **Video frame**: `publish_video` of an opaque 1920 x 1080 frame.
- "Before" is `20fdfc97` with only the harness and its two test-only hooks added; "after"
  is the change. One run each; the wrapped 60,000-byte case, which two baseline runs
  measured, differed between them by under 2%.

## Results

Times per call, in ms; "< 0.001" is under a microsecond.

| Page | Strip revalidation (strips) | Status line | Kept link focus (links) |
| --- | ---: | ---: | ---: |
| 60,000-byte rows, wrapped, 117 KiB | 0.110 → 0.042 (9) | 0.098 → 0.002 | 52.3 → < 0.001 (1,875) |
| 16,000-byte rows, unwrapped, 1,015 KiB | 3.820 → 2.948 (5) | 1.564 → 0.001 | 7,971 → < 0.001 (16,244) |
| 2,400-byte rows, unwrapped, 1,021 KiB | 1.558 → 1.016 (9) | 1.097 → < 0.001 | 7,330 → < 0.001 (16,348) |
| 120-byte rows, unwrapped, 1,023 KiB | 0.874 → 0.078 (9) | 1.058 → < 0.001 | 13,863 → < 0.001 (16,383) |

| Video frame, 1920 x 1080, opaque | Before | After |
| --- | ---: | ---: |
| `publish_video` on the worker | 2.241 | 1.471 |
| Premultiplying it (`image_pixels::premultiply`), now on the decoder broker thread | — | 0.245 |

## What changed

1. **Strip hashes** (`worker_bands.rs`). A pass over the strips reads the page's visual rows
   (`scroll_anchors`), its available height and its line breaks once, not once per strip.
   A strip's logical line start comes from the page's line index instead of a backward
   search through the text. Colour spans and their roles are found with a binary search:
   the renderer checks that colours are sorted without overlaps, and they are the roles'
   palette colours one for one. Gutter lines, ordered by y, are found the same way. Styles
   and document blocks, which no check orders, are still read in full; Source and Text
   pages have none. What remains for long unwrapped rows is hashing what the strip's rows
   hold: their text (a strip of 16,000-byte rows holds about 400 KB of it) and their
   colour spans (on this page one every 6 bytes, tens of thousands per strip).
2. **Line and column** (`worker_text.rs`). The presentation keeps a per-page index of the
   page text's line breaks (`LineIndex`, rebuilt when the page's text changes): the status
   line counts breaks by binary search and counts scalars only from the last line start.
   Its anchor lookups use binary search, on text offsets (strictly increasing) and on
   source offsets (never decreasing, so the first anchor at an offset is found, as
   before). The gutter's line starts come from the same index.
3. **Links** (`worker_links.rs`). `link_source` and `link_page_shown` look anchors up by
   binary search; the focused link is found from the anchors at its source offset and a
   binary search of the links, which are in text order without overlaps.
4. **Video** (`video_actor.rs`, `worker_loop.rs`). The decoder broker thread premultiplies
   each pulled frame with `image_pixels::premultiply`, which skips four opaque pixels at
   a time; the worker publishes frames as they are. What the worker still spends is moving
   the frame into its shared buffer.

## Tests

- New: `line_index_tests` in `worker_text.rs` compares the indexed line and column with
  the previous character walk for every byte of a page of `\n`, `\r`, CRLF, U+2028,
  U+2029 and multi-byte scalars with repeated source offsets, from coordinates at many
  anchors, with and without a column, one whose line is too small and one no anchor holds; the
  strip line start with the previous backward search; and the gutter's line starts.
  `pulled_frames_reach_the_worker_premultiplied_and_opaque_pixels_unchanged` in
  `video_actor.rs` checks the broker's conversion.
- `video_controls_and_frames_share_capture_generation` now gives `publish_video` a
  premultiplied frame and checks that it is published unchanged.
- `cargo test -p midnight-viewer-engine --locked` (debug): 679 passed, 21 ignored, none
  failed. `cargo clippy --workspace --all-targets --locked --features
  midnight-acceptance/acceptance -- -D warnings` and `cargo fmt --all -- --check`: clean.

## Follow-up, 30 November 2026

A strip now keeps the digest of its own text with the page text it came from
(`TextDigest` in `worker_bands.rs`); revalidating against the same page, as a
drag-selection or raw scroll step does, reuses it instead of hashing the text again. A
kept strip's digest then refers to the shown page. The same harness, release profile,
one run, on the same machine:

| Page | Strip revalidation before → after, ms (strips) |
| --- | ---: |
| 60,000-byte rows, wrapped | 0.042 → 0.038 (9) |
| 16,000-byte rows, unwrapped | 2.948 → 2.564 (5) |
| 2,400-byte rows, unwrapped | 1.016 → 0.915 (9) |
| 120-byte rows, unwrapped | 0.078 → 0.069 (9) |

The text was the smaller part: the rest is hashing the colour spans, which a restyle can
change on the same text and which pages hold by value, so no identity tells that they are
unchanged. Hashing them by absolute position would keep a strip from surviving a refill
that moves the page's start. They stay hashed per strip.
