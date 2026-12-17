# Markdown: a wide table and the pages around it — 9 December 2026

A user's Markdown document, a comparison of twenty phones, did not render at the window's
full width when it opened or while it scrolled. The document is 23,362 bytes: 2.7 KiB of
prose, a 15-column table of 20 rows (14.3 KiB) and notes after it. This record covers the
two defects behind that report, their fixes and the evidence.

## Method

- Machine: Windows 11, a 3840 × 2400 panel at 225 % scaling; toolchain 1.99.1.
- The user's settings: GitHub preset, **Full width** on, Markdown font 15; the main
  window's saved size, 3403 × 2061 physical pixels (1512 × 916 logical), which the
  viewer opens at. Also 1700 × 1000 (maximized) and 1000 × 700 logical.
- The viewer packages of the installed 0.7.11 (the Markdown plugin is unchanged); the
  probes were built from `eed55c9d` before the fix and from this branch after it, beside
  a copy of those packages under `_build/`. The document was copied under `_build/`
  and only read.
- `crates/midnight-viewer-ui/examples/markdown_window.rs` (new) opens one file in a
  native viewer window of `MIDNIGHT_ACCEPTANCE_SIZE` (opened inactive, on the GPU
  renderer, with input sent only to its own window). It snapshots the window when it
  first paints and after each PageDown, and prints how the prepared strips (or the
  single frame) cover the canvas, their texels per screen pixel and the horizontal
  extent (1 is no horizontal scrolling). `MIDNIGHT_MARKDOWN_FULL_WIDTH=1` and
  `MIDNIGHT_MARKDOWN_FONT_SIZE` set the preferences.
- `crates/midnight-viewer-ui/examples/markdown_scroll.rs` scrolls the production worker
  down and up twice and compares the overlapping pixels after every step. It now also
  takes `MIDNIGHT_MARKDOWN_SCALE`, `MIDNIGHT_MARKDOWN_FULL_WIDTH` and
  `MIDNIGHT_MARKDOWN_FONT_SIZE`.

## Before

Every strip and frame covered the whole canvas at 1.0000 texels per pixel; the high-DPI
path was not at fault. What was wrong:

1. **The first screen stopped before the table.** The plugin keeps a table whole, and a
   page ends where the next unit would pass the protocol's wire budget: one anchor per
   character, 65,536 items per message. Prose and table together are about 14,400
   anchors, 72,000 items, so the first page held only bytes 0–2781. The window showed the
   prose with the lower 30–40 % blank. Its camera could not move over a page shorter than
   the window: two PageDowns did nothing ("The displayed text position was not
   completed. Try scrolling again." in a small window), and the third jumped to the
   table page (2483–17109) at row 9 or 10, skipping rows 1–9. The last screen likewise
   showed the document's end with the lower 60 % blank. `markdown_scroll` at 3762 × 2000
   and 225 % failed on its first step: 11.6 % of pixels changed, as the page did not move.
2. **The table was wider than the window.** A GitHub column is as wide as its longest
   word. Those of the 15 columns, bold headers such as "Bezpečnostní" included, needed
   3476 pixels; the user's canvas is 3339 (3195 between the side padding). The last
   column was cut at the window's edge and the whole page scrolled sideways: horizontal
   extent 0.959. At 1700 logical pixels the table fitted (1.0), at 1000 it was 0.585.

## Fixes

1. **Pages cut by the wire budget are joined** on the viewer worker
   (`crates/midnight-viewer-engine/src/worker_document_chain.rs`). A document reply with
   fewer lines than its request asked for and more of the document past its edge is
   held back, and the page from that edge is read (forward, or backward from its start).
   Blocks that the second page repeats are dropped, and the joined page reaches the
   worker as the one reply to the original request, as byte-capped text replies
   already were (`worker_chain.rs`). A join stops at the line budget, eight reads, a
   gap, a changed revision or one layout's limits (512 blocks, 4096 cells and color
   spans, 128 KiB of text).
2. **A table a little too wide breaks its longest words**
   (`fitting_cap` in `crates/midnight-viewer-render/src/tables.rs`). When the columns'
   longest words together are wider than the page, the widest columns are capped at one
   width that fills the page exactly; their cells already wrap anywhere, so only the
   longest words break. The cap never goes below four ems besides the cell padding (about
   eight characters): a table that would need narrower columns keeps every word whole
   and scrolls sideways, as before.

**The visible change for users:** in such a table, long words break inside the word at a
column's edge ("Bezdrátov|é nabíjení", "multitaskin|g", "Jednoduch|é") instead of the
table running past the window. This applies to every GitHub table whose whole words do
not fit the page but whose columns can, none narrower than four ems besides its
padding, with or without Full width. In the 980-pixel reading column without Full
width, a table of 15 columns needs more than that and still scrolls.

## After

`markdown_window`, user's settings and window (1512 × 916 at 225 %):

| Snapshot | Position | Page | Strips | Texels per pixel | Horizontal extent |
| --- | --- | --- | --- | --- | --- |
| First paint | 0.0000 | bytes 0–23362 | 22 × 3339 px on a 3339 px canvas | 1.0000 | 1.0000 |
| PageDown 1–7 | 0.1391, 0.2782, … 0.9735 | 0–23362 | 29–57 × 3339 px | 1.0000 | 1.0000 |
| PageDown 8 | 1.0000 | 0–23362 | 38 × 3339 px | 1.0000 | 1.0000 |

The first screen runs from the heading into the table's header row; the first PageDown
shows rows 1–4, with nothing skipped. At 1700 × 1000 the strips were 3763 pixels on a
3762-pixel canvas, 1.0000 texels per pixel and extent 1.0000 in six steps of 0.2299; at
1000 × 700 the extent stayed 0.6132 (the table would need columns under four ems) and
every step moved 0.1079.

`markdown_scroll` with the user's settings on a 3339 × 1818 canvas at 225 %:

- 162-pixel steps: 372 scrolls, no pixel changed between overlapping frames, p50
  10.33 ms, p95 13.48 ms.
- 37-pixel steps: 1620 scrolls, no pixel changed, p50 10.16 ms, p95 12.54 ms.

## Tests

Each new test failed with its fix disabled and passes with it:

- `worker::tests::document_chain` in `midnight-viewer-engine`
  (`worker_document_chain_tests.rs`): a page cut before a table is joined to it
  (forward), a page cut after a table is joined to the prose (backward), a page that
  fills its request is shown at once, and pages join only when contiguous and of one
  revision. With the join disabled, the forward and backward tests failed ("the cut page
  waits for the table instead of showing blank space below it"; no read of the page
  beyond).
- `github_table_metrics::a_table_slightly_wider_than_the_window_breaks_its_longest_words_to_fit`
  and `…_far_wider_than_the_window_keeps_its_words_and_scrolls` in
  `midnight-viewer-render`. With the cap disabled the first failed: 2988.5 pixels in a
  2839.1-pixel page.

The affected crates' suites passed on Windows:
`cargo test --locked -p midnight-viewer-render -p midnight-viewer-engine` (engine library
707 passed, 21 ignored; renderer library 50; renderer integration 64 passed, 3 ignored),
`cargo clippy --locked -p midnight-viewer-render -p midnight-viewer-engine
-p midnight-viewer-ui --all-targets -- -D warnings` and `cargo fmt --all -- --check`.
The full validation and the Linux build were not run for this change.
