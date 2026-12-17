# Image plugin review — 2026-11-30

## Scope

A review of the shared image decoder (`plugins/image-decoder`), the image viewer
(`plugins/midnight-viewer-image`) and the image thumbnailer
(`plugins/midnight-thumbnail-image`) for defects on hostile input: panics, unbounded
memory or work, color and orientation handling, threading, protocol use and dead code.

## Method

Source reading of the three workspaces, then measurements with temporary probe tests that
are not part of the repository:

- A mutation run over images that image-rs encoded (PNG gray, gray-alpha, RGBA, 16-bit
  and with an ICC profile; JPEG color and gray; GIF; WebP; BMP; ICO; TIFF 8- and 16-bit),
  the two AVIF fixtures and an SVG with gradients, filters, patterns, markers, clip paths,
  masks, `use` and text: 1 to 6 random byte edits each, decoded in full and as a 5 x 7
  thumbnail, every panic caught and every decode over 1.5 s reported. The non-AVIF images
  ran 31,500 edits each (882,000 decodes); the AVIF fixtures ran until the first abort
  below.
- SVG documents built to stress the reference pass, timed with `decode`.

Linux 7.0.0-44-generic, Intel Core Ultra 9 285K, debug test profile of the decoder
workspace (optimized as that workspace configures it).

## Results

Raster formats other than AVIF: no panic, no slow decode, and every thumbnail fitted its
bound.

The SVG reference pass did unbounded work of its own before conversion:

| Document | Before | After |
| --- | --- | --- |
| 40,000 `<g id="a"/>`, 40,000 `<rect fill="url(#a)"/>` (1.3 MB) | accepted after 5.3 s | refused in 38 ms |
| 40,000 unknown elements with one ID, 40,000 `use` of it (1.2 MB) | accepted after 5.8 s | refused in 44 ms |
| 40,000 `<g id=""/>`, 40,000 `<textPath href="#"/>` (1.2 MB) | accepted after 8.3 s | refused in 59 ms |
| 20 levels of `use` passing `context-fill`/`context-stroke` on (1.7 KB) | 65 ms, doubling per level; 28 levels exhaust memory | 0.3 ms |
| `url(#x)` 20,000 times inherited by 20,000 shapes (280 KB) | 1.1 s | 4 ms |
| 80,000 `foreignObject` children of one `switch` (1.3 MB) | 14.6 s | 5.6 ms |

The times grew with the square of the size (the context levels exponentially), so
documents near the 4 MiB source bound took minutes. The fix charges every examined target,
missing reference and copied reference against the expansion budget, keeps reference lists
free of repeats and decides a `switch` fallback once per `switch`. The regression tests
`repeated_ids_and_long_inherited_reference_lists_are_bounded`,
`context_paint_passed_through_many_levels_stays_one_reference` and
`many_html_children_of_a_switch_are_checked_in_linear_time` (`tests/svg_safety.rs`) failed
against the previous pass (a document accepted after 5.3 s; a 512 MiB allocation failing
under a 3 GB address-space limit; 99.5 s against a 10 s bound) and pass with the fix.

`bash scripts/validate.sh --offline --only viewer-image,thumbnail-image,image-process-ignored`
passed: 6 steps, 229 tests, none failed. `cargo fmt -- --check` and
`cargo clippy --all-targets -- -D warnings` passed for the three workspaces.

## Fixed afterwards: monochrome AVIF

An 8-bit AVIF whose primary item is 4:0:0 (a gray image, or the `draw_points_idat.avif`
fixture with its primary item pointed at its alpha bitstream) aborted the debug decoder:
the patched image-rs (`vendor/image`, `src/codecs/avif/decoder.rs`, 8-bit branch of
`read_image`) built U and V plane slices from the null pointers dav1d leaves for 4:0:0,
so dav1d 0.11.0's `Plane::as_ref` failed the `slice::from_raw_parts` precondition, a
non-unwinding panic; release builds were left with undefined behavior. The 8-bit branch
now passes empty chroma planes for 4:0:0, as the 10/12-bit branch did
(`vendor/image/MIDNIGHT_PATCH.md`). The test
`a_gray_avif_decodes_without_reading_absent_chroma_planes` (`tests/avif.rs`) aborted
with that precondition before the change and passes after it.

## Fixed afterwards: values usvg parses again for every element

usvg reads an inherited value again for each element it applies to (and walks all
ancestors for `font-size` and `text-decoration`), keeps the parsed list for each element
(a `stroke-dasharray`'s numbers, a text run's family names), and copies a style rule's
declarations onto every element the rule matches, also onto definitions that are never
drawn. The expansion estimate counted none of it. It now charges every converted element
the presentation attributes, `style` declarations and matching style-rule declarations of
itself and all its ancestors as data, once per text run of text, with `font-family` and
`font` weighing 8, and counts copied style-rule declarations as data of every element that
gets them (`src/svg/references.rs`). A cap on list lengths alone was not chosen: the
element count, not the list length, makes these documents expensive, so 1,024 dash numbers
inherited by the 230,000 paths that fit in 4 MiB would still keep about 0.9 GiB of lists.

Times and peak resident memory of the whole decode, same machine and profile as above:

| Document | Before | After |
| --- | --- | --- |
| `stroke-dasharray` of 20,000 numbers inherited by 20,000 paths (400 KB) | 8.9 s, 1.5 GiB | refused in 2.3 ms |
| The same from a style rule on their group (400 KB) | 9.3 s, 1.5 GiB | refused in 0.2 s |
| `font-family` of 10,000 names inherited by 10,000 `text` elements (160 KB) | 14.6 s, 5.3 GiB | refused in 1.1 ms |
| 8,000 dash numbers inherited by 8,000 paths, as attribute, `style` or rule (160 KB) | 1.4 to 1.5 s, 259 MiB | refused in 1 to 51 ms |
| 3,000 family names inherited by 3,000 texts, as attribute or `font` rule (48 KB) | 1.4 s, 505 MiB | refused in 0.4 ms |
| A rule copying 8,000 dash numbers onto 8,000 paths (264 KB) | 1.6 s, 382 MiB | refused in 52 ms |
| The same rule onto 8,000 undrawn paths in `defs` (72 KB) | 0.13 s, 131 MiB | refused in 51 ms |

The regression tests `long_values_inherited_by_many_elements_are_refused_before_conversion`
and `style_rule_values_copied_onto_many_elements_count_as_their_data` (`tests/svg_safety.rs`)
failed against the previous pass (each document accepted after 1.4 to 1.6 s) and pass
with the change; `ordinary_inherited_and_style_sheet_values_are_drawn` passed before and
after. The realistic flowchart and map of `large_realistic_documents_stay_far_below_every_bound`
now estimate 2.7 and 4.2 million data bytes (before 0.4 and 2.1 million), 12 and 16 % of
the converted-tree bound.

`bash scripts/validate.sh --offline --only viewer-image,thumbnail-image` passed: 3 steps,
104 tests, none failed. `cargo fmt -- --check` and `cargo clippy --all-targets -- -D
warnings` passed for the decoder workspace.

## Fixed afterwards: many text runs in one `text` element

usvg's text layout took time growing with the square of the runs of one `text` element,
whatever their values: 5,000 runs (40 KB) took 3.5 s and 10,000 runs (80 KB) 13.4 s, as
runs split by comments or as `tspan` children. usvg 0.48.1 lays text out per chunk, a
line that starts at a character with an absolute `x` or `y` (or at a `textPath`), in
`process_chunk` (`text/layout.rs`): every run of the chunk shapes the whole chunk again
with its font, and every glyph of a later run is then found by a linear search of the
chunk's glyphs. Placing the glyphs also counts, for each glyph cluster, the characters
before it (`ByteIndex::code_point_at`). So a chunk costs its runs times its characters
and the square of its characters, also with few runs. A line split by positioned
`tspan` elements costs its bytes, but a `tspan` that usvg skips (`display="none"`, a font
size of zero) does not split it.

The reference pass now charges every drawn `text` element, each `use` of it again, per
chunk: runs times bytes, plus bytes squared over 512, or over 128 once the chunk has two
runs, against a new text layout bound of 2^24 units, about 2 s (one unit, a byte shaped
for one run, measured about 140 ns; a byte pair 0.22 ns in a one-run chunk and 0.8 ns in a
chunk of two runs). Chunks are split only where usvg certainly splits them: at a `tspan`
with a plain number in `x` or `y` whose first child is text with a visible character, that
has no `display`, `transform` or conditional attribute, whose font size is a positive
absolute value or inherited from one (the document default when not reused content), and
when no style rule declares `display`, `transform`, `font` or a font size that may be
zero or relative (`src/svg/text_layout.rs`). A refusal says "This SVG's text needs more
than 16777216 layout steps (text runs times characters of each line), the limit for SVG
images." A cap on runs per element alone was not chosen: one run of 100,000 letters, or
a letter and a `tspan` of 100,000, takes seconds with two runs.

Same machine and profile as above:

| Document | Before | After |
| --- | --- | --- |
| 5,000 / 10,000 one-letter runs split by comments (40 / 80 KB) | 3.5 / 13.4 s | refused in 0.6 / 1.1 ms |
| 5,000 / 10,000 `<tspan>a</tspan>` (80 / 160 KB) | 3.5 s / not run | refused in 0.4 / 1.1 ms |
| 100 runs of 1,000 letters, 30 of 3,333 (100 KB) | 8.1 s, 7.1 s | refused in 0.15 ms |
| A letter and a `tspan` of 100,000 / 200,000 letters | 6.8 / 32 s | refused in 0.13 / 0.22 ms |
| 100,000 letters in one run (100 KB) | 2.2 s | refused in 0.13 ms |
| 5,000 `<tspan x="1" display="none">a</tspan>b` (190 KB) | 3.2 s | refused in 1 ms |
| 5,000 lines `<tspan x="1">a</tspan>b` (115 KB) | 0.15 s | 0.09 s, drawn |
| 50,000 letters in one run (50 KB) | 0.58 s | 0.56 s, drawn |

The regression test `many_text_runs_or_characters_in_one_line_are_refused_before_layout`
(`tests/svg_safety.rs`) failed against the previous pass (its first document, 6,000 runs,
accepted after 5 s) and passes with the change in 0.2 s; it also covers hidden and
zero-size line starts, 40 elements of 1,000 runs and 20 `use` of one element of 1,500
runs. `multi_line_labels_and_long_paragraphs_are_drawn` (a label of 48 lines with a bold
word each, a line of 60 coloured words, a paragraph of 3,000 positioned lines of 80
characters) passed before and after. Unit tests in `src/svg/text_layout.rs` check the
charge, the certain and uncertain line starts and the style rules. The realistic
flowchart and map of `large_realistic_documents_stay_far_below_every_bound` estimate
20,490 and 7,450 units, 0.1 and 0.04 % of the bound, which that test now also checks.

`bash scripts/validate.sh --offline --only viewer-image,thumbnail-image` passed: 3 steps,
110 tests, none failed. `cargo fmt -- --check` and `cargo clippy --all-targets -- -D
warnings` passed for the decoder workspace.

## Fixed afterwards: `tref` lookups

usvg 0.48.1 resolves a `tref` while it builds its own tree from the XML
(`resolve_tref_text` in `parser/svgtree/text.rs`): `xml.descendants().find(|n|
n.attribute("id") == Some(id))` searches the whole document for the first node with the
ID, then the found element's descendants are walked for their character data. It does so
every time it builds the `tref`: where it stands, and again for each `use` that copies it
or an ancestor (`parse_svg_use_element` builds the target's subtree again), also inside
definitions that are never drawn. So the work is `tref` builds times document nodes. The
copied text of an empty element adds no runs, so the text layout bound did not see it.

A new pass (`src/svg/tref.rs`, called from the reference pass) counts how often usvg can
build each `tref` with an `href`: every element is built once for each build of its parent
and of every `use` that refers to its ID, counted in topological order, so nested `use`
elements multiply the count; a `tref` that a `use` cycle reaches counts without limit.
Each build is charged the document's XML nodes, which bounds both of usvg's walks, against
a new bound of 2^28 steps. A refusal says "This SVG's tref elements need more than
268435456 lookup steps (copies times document nodes), the limit for SVG images." A cap
on `tref` elements alone was not chosen: `use` multiplies them, and the cost also grows
with the document.

Same machine and profile as above:

| Document | Before | After |
| --- | --- | --- |
| 50,000 `tref` to an empty element at the end (850 KB) | accepted after 5.8 s | refused in 8 ms |
| A `text` of 300 `tref` used 300 times in unused definitions, 20,000 `g` (90 KB) | accepted after 1.4 s | refused in 1.1 ms |
| A `text` of 200 `tref` (`xlink:href`) drawn by 200 `use`, 20,000 `g` (88 KB) | accepted after 0.6 s | refused in 1.1 ms |
| 16,000 `tref` to an empty element at the end (272 KB), just under the bound | not run | 0.3 s, drawn |
| 1,000 `tref` and 250,000 `g` (1 MB), just under the bound | not run | 0.53 s, drawn |
| 100 `tref` and 2,000 `g` (10 KB) | 3.1 ms | 3.7 ms, drawn |

One step took 0.7 to 2.3 ns, so the bound allows at most about 0.6 s.

The regression test `many_tref_lookups_are_refused_before_conversion` (`tests/svg_safety.rs`)
failed with the pass disabled (its first document accepted after 6.7 s, as did the `tref`
case added to `every_reason_fits_a_status_line`) and passes with it in 0.01 s.
`a_small_tref_is_drawn` (a `tref` copying "Hello" draws pixels; 100 `tref` in a document of
2,000 nodes is accepted) passed before and after. Unit tests in `src/svg/tref.rs` check the
count through nested and repeated `use`, saturation and cycles.

`bash scripts/validate.sh --offline --only viewer-image,thumbnail-image` passed: 3 steps,
114 tests, none failed. `cargo fmt -- --check` and `cargo clippy --all-targets -- -D
warnings` passed for the decoder workspace.

## Fixed afterwards: `use` copies inside unused definitions

usvg 0.48.1 builds its own tree from every known SVG element of the XML, also the content
of definitions that are never drawn, and builds the target of every `use` again under that
`use` wherever the `use` stands (`parse_svg_use_element` in `parser/svgtree/parse.rs`).
The reference walk stops at a definition where it stands, so a `use` inside an unused
`defs` was never counted. Its only limit was usvg's own: a million nodes, whatever each
copy keeps. Measured before the change, with a 5 KB chain of groups in an unused `defs`,
each group using the one below twice:

| Document | Before | After |
| --- | --- | --- |
| A `text` of 4,000 letters, 14 levels (16,384 copies, 4.8 KB) | accepted after 94 ms, 76 MB peak | refused in 0.2 ms |
| The same, 16 levels | accepted after 0.32 s, 284 MB peak | refused |
| The same, 17 levels (131,072 copies, 4.9 KB) | accepted after 0.92 s, 560 MB peak | refused in 0.08 ms |
| A `rect`, 16 levels (0.9 KB) | accepted after 46 ms, 24 MB peak | refused in 0.02 ms |
| A `rect`, 18 to 22 levels | refused by usvg ("exceeds the renderer's structure limits") after 75 ms, 58 MB peak | refused in 0.02 ms (18 levels) |
| A `rect`, 8 levels | accepted | accepted in 0.2 ms |

Peak is the test process's resident high-water mark. The 17-level document goes past the
workers' 512 MiB, and the memory doubles per level until usvg's node limit, so a longer
text gets further.

The build count of the `tref` bound moved to `src/svg/builds.rs` and now also says which
builds the walk does not reach: those below a definition where it stands, and the copies
a `use` among them makes, multiplied through nested `use` elements. After the walk, the
reference pass charges each such build as an element with its attribute and text bytes
and copied style-rule declarations, at the converted-tree estimate's rates (1 KiB and 4
bytes a byte). That is generous for usvg's own tree (a 16-level `rect` chain, 327,000
estimated elements, peaked at 24 MB), but it is the same rate as drawn copies, and the
content of real definitions counts only once. A `use` cycle, which no longer counts as
unlimited, is refused like a drawn one, also inside unused definitions ("This SVG is
invalid: the reference on line N leads back to itself."). usvg skipped the shortest of
those and failed on the others at its nesting limit. The realistic flowchart and map of
`large_realistic_documents_stay_far_below_every_bound` still estimate 20,423 and 23,265
elements and 2.7 and 4.2 million data bytes.

The regression test `use_copies_inside_unused_definitions_count_against_the_tree_bound`
(`tests/svg_safety.rs`) failed against the previous commit's sources (its first document,
17 levels of a 4,000-letter text, accepted after 0.9 s) and passes with the change; it
also checks a `use` cycle in an unused `defs` and that 200 unused symbols using one path
are drawn. Unit tests in `src/svg/builds.rs` check the build and hidden counts through
`defs`, `symbol`, nested `use`, unknown elements, saturation and cycles.

`bash scripts/validate.sh --offline --only viewer-image,thumbnail-image` passed: 3 steps,
116 tests, none failed. `cargo fmt -- --check` and `cargo clippy --all-targets -- -D
warnings` passed for the decoder workspace.
