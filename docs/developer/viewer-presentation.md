# Source and Markdown presentation

The viewer window exposes source line numbers (on by default), mode-specific font
family and logical-pixel size controls, and Markdown presentation presets. Source
and Markdown keep the controls visible above the content. Plain text exposes its
font controls through **Aa**. Image/PDF and binary views do not offer text fonts.
The typography controls occupy one row, including Markdown's presentation preset and
its **Full width** check box.
The font chooser lists installed family names alongside the `sans-serif`, `serif`
and `monospace` fallback choices. The viewer backend discovers and caches the
catalog through the renderer's font database; UI callbacks only present it.
The chooser, size and Markdown preset share one row down to 320×200 windows.
Font sizes are 8–48 logical pixels (`viewer_preferences.rs`). Keyboard and pointer
selections reach the ViewerPreferences listener immediately, including a selection followed
by Escape before another frame arrives. Each mode restores its own family and
size. An unavailable saved family remains selected until explicitly replaced;
the renderer uses its usual glyph fallback. Programmatic restoration does not
save a new edit.

**Find** ends this row (or the HTML viewer's row of Back, Forward, Reload, Online,
JavaScript and zoom); Text and Hex, which have no such row, show it in a row of its own
that the open Find bar takes over. The Find bar (`FindBar` in
`crates/midnight-ui/ui/find-bar.slint`, shared with the file comparison and the command
output window) sits just above the text, below these rows, and is always one row: the
field, Aa, Whole words, Previous, Next and the **×** that closes it. Below
`font size × 26 + 230 px` Previous and Next become ↑ and ↓, Whole words *Words* and the
field's placeholder *Find*. Where even that row would leave the field less than
`max(80 px, font size × 3)`, a large font in a small window, Previous and Next give way
to Return, Shift+Return, F3 and Shift+F3. The check boxes and buttons take the row's
height, so they stay centred on the field at every font size, and the field rests with
`input-border` (it lies on the window background).

An open Find bar keeps its place in a short window. When the window cannot hold the
Find bar, the row above it, the status and footer rows and one control height of text,
the row gives way; the bar's **×** closes Find and brings the row back, and in plain
text **Aa** does the same. Ctrl+F opens Find again in its place, and the HTML zoom keys
work throughout. The decision uses the window size that the viewer applies with its
compact layout, so the footer, the Find bar and the status line stay inside the
window at the 320×200 minimum with touch density and in short wider windows with
32-pixel interface fonts. The Lines box and the other source controls fit 480×320 and
320×200 windows; acceptance probes that skip transparent layers do not see its native
check box, an opacity-0 layer over the drawn box, at any window size.

Markdown always wraps to its reading width. GitHub is the default with 1.5 font
size line spacing, 32-pixel side padding (16 pixels below 768 logical pixels of
window width) and a maximum 980-pixel reading width.
Compact uses 1.25 spacing and 8-pixel padding. Comfortable uses 1.8 spacing,
28-pixel padding and a 760-pixel maximum reading width (`text_margin` and `line_height`
in the viewer engine's `worker_text.rs`). Dimensions are logical pixels and scale with
display DPI.

**Full width**, the check box beside the preset, drops the preset's maximum reading
width: the page then fills the window between the preset's side padding, and the
preset keeps its spacing, padding, fonts and decorations. Compact has no maximum, so it
looks the same either way. It is one choice for every preset, off by default, saved at
once (`markdown_full_width`, [viewer settings](viewer-preferences.md)). The check box is
shown in Markdown views from 680 logical pixels of window width, but it changes the
page only in a window wider than the preset's reading column and its side padding:
wider than 816 logical pixels (760 + 2 × 28) with Comfortable and 1044 (980 + 2 × 32)
with GitHub.

Preset, Full width and font changes reflow the
bounded semantic page on the viewer worker; they do not reread or reparse the
file. Heading and emphasis sizes scale with the selected font size. The source
anchors, decoded text, search and clipboard content remain independent of these
presentation choices.

GitHub-style pipe tables use shared column positions, bold header cells, borders,
and left/center/right alignment. Each cell has its own bounded text layout, so
proportional fonts and wrapped Unicode text do not break the columns. A GitHub
column is as wide as its longest word, then shares the room left. When the longest
words of all columns together are wider than the page, the widest columns break
theirs (cells wrap anywhere) so the table fits, as long as no column becomes narrower
than four ems besides its padding (`fitting_cap` in `midnight-viewer-render`'s
`tables.rs`): a 15-column table at Full width breaks words such as "Bezdrátové" or
"multitasking" inside them rather than scroll sideways. Windows narrower than that keep
every word whole and expose horizontal scrolling.

The Markdown plugin keeps a table, list or paragraph whole in one page, and its pages
end where the next unit would pass the protocol's wire budgets (one source anchor per
character). A page that ends that way before its request's line budget, with more of
the document past its edge, is joined on the viewer worker to the page read from that
edge (forward, or backward from its start) before it is laid out
(`worker_document_chain.rs`): the prose before a large table and the table share one
layout, so the first screen is filled and scrolling crosses the seam without a page
step. A joined page stays within one layout (512 blocks, 4096 table cells and color
spans, 128 KiB of text) and eight reads.
The composite layout retains the ordinary viewer source-anchor, selection,
clipboard and hit-testing contracts. Code spans/blocks use a monospace family
independently of the selected prose font. Read-only tasks use portable `[x]` / `[ ]`
markers instead of font-dependent emoji or ballot glyphs;
strikethrough is painted as a decoration rather than leaving `~~` markers visible.

In GitHub, list items and quotes are indented by their nesting depth, and a paragraph,
heading, code block or rule nested in them starts where the items of its depth do, two
ems a level: an ordered item's numbered paragraph lines up with the bullets beside it,
and an item's further paragraphs and code blocks stay inside the item. A nested quote
draws its bar at its own level, one em before its text (`place_document_block` in
`midnight-viewer-render`'s `document.rs`). Compact and Comfortable lay out the same
blocks as plain lines, without indentation.

The independently built Markdown plugin supplies optional semantic table and
strike metadata through the public API. Older hosts can display the same row
text without those decorations. Limits and bounded-context/plain-text fallbacks
are documented in the [plugin README](../../plugins/midnight-viewer-markdown/README.md),
with the [Markdown it supports](../../plugins/midnight-viewer-markdown/README.md#supported-markdown):
every CommonMark and GitHub Flavored Markdown construct, footnotes and GitHub alerts.
An image shows its alternative text as a link to its source and is never loaded; a
fixed set of HTML tags styles text and, in HTML blocks, makes paragraphs, headings,
lists, quotes, code blocks, rules and tables; other tags stay literal text, and
`<script>`, `<style>` and `<textarea>` blocks show their source. HTML execution,
mathematics and diagrams are not implemented.

Selected text, decided per glyph cluster, is painted in the theme's selection text
color (`ViewerAppearance::selection_text`, the Theme's `selection-text`), syntax and
link colors included, together with its underline and strikethrough lines; they
return when the selection ends. A color that would show at less than 4.5:1 contrast
(WCAG) against the selection, as painted over the viewport background, is lightened
or darkened only as far as needed, keeping its hue (black or white when no lightness
of that hue reaches 4.5:1). A fully transparent selection text color keeps each
glyph's own color under the same rule. Unselected text keeps its colors; the text
comparator's find highlight follows the same rule, and the HTML and image viewers
are unaffected. While a viewer or comparator window is inactive, its selection uses
the theme's dimmer inactive pair: the view is painted again, without a new layout
(a palette that changes only the selection pair skips the recoloring layout). The colors
and their rules are in the [theme record](../theme-provenance.md#text-selection).

Source gutters are separate prepared annotations, outside the text selection and
clipboard content. Their width remains stable while scrolling because the source
byte length bounds its possible line count. Soft wrapping does not create new
logical line numbers. The current status uses the active selection endpoint;
without a selection it reports the first visible logical row. Columns start at
one and count decoded Unicode scalar values: a tab, combining mark, supplementary
character and malformed-sequence replacement each count as one. CRLF and CR
normalize to LF; LF, U+2028 and U+2029 start logical lines. This matches the source
decoder, including its visible substitutions for other controls.

Exact positions outside the first fragment use the optional public
[source-coordinate request](../../api/source-position.md). Content and scrollbar
acknowledgements never wait for a position lookup. While a bounded lookup is
pending the status says **Line/column indexing…** and the gutter has no invented
numbers. The source plugin reads at most 256 KiB per coordinate request, including
lookahead and decoder overlap. A distant or over-budget lookup can complete
without coordinates; the host reports **Line/column unavailable** for that page
and can recover exact positions when returning near a checkpoint. An older viewer
plugin can decline the optional feature for the session. Obsolete
requests are cancelled, and replies must match the active request and page range.
No complete-file line table is built or retained by the host.

## Whole-file selection and Copy

Ctrl+A (`viewer.select-page`) in a Text, Source or Markdown view selects the whole file
(`crates/midnight-viewer-engine/src/worker_whole.rs`). Every page the view shows is painted
selected while the selection lasts, through scrolling, resizing, wrapping and font changes, and
the status line ends with **Whole file selected** and the file's size. A click, a drag, a
Find match, another file or mode, or Ctrl+A again replaces it. The hex view's Ctrl+A
selects the rows the window shows; the HTML viewer passes Ctrl+A to Chromium, which
selects all in the page; image and PDF views have no text selection. Painting is
unchanged: the renderer gets the rows a raster shows, as for a selection of those rows,
and nothing is computed per frame without a selection.

Copy (Ctrl+C) of the whole file reads it on the viewer's backend worker, never on the
UI thread. The worker asks the shown plugin session for forward Viewport pages of the
protocol's largest size (256 KiB, 4096 lines) from the start of the file, one at a time,
and joins each page once its request completed (`whole_copy.rs`):

- **Text and Source pages** join end to end. The text is the decoded text the view
  shows: the file's encoding decoded (UTF-8, UTF-16 with its byte-order mark), CR, LF
  and CRLF as LF, controls and malformed bytes in the decoders' visible forms. Wrapping
  is layout alone and adds no line break; a long line arrives as partial fragments of
  one line and stays one line. A page that starts before the copied end continues at
  its exact anchor for that end; one that starts after it ends the copy.
- **Markdown pages** join block by block as a page shows them: a blank line between
  blocks and the list, quote and rule marks. A block the previous page already holds is
  skipped (pages keep whole table rows around their anchor), and the rest of a block a
  page cut at its end continues that block without a break.

The clipboard gets the text once, whole, after the last page, as `ViewerOutput::CopyText`,
with LF line endings on every platform, as the selection Copy gives them; the window
moves it on to the clipboard service without copying it again. A copy that does not end
copies nothing and leaves the clipboard as it was. It ends with:

- **Esc** while the copy runs (`ViewerInput::CancelCopy`; the window knows from
  `ViewerOutput::Copying`, and the next Esc closes the window), another selection,
  another file or mode, or closing the window;
- **the limit:** at most 64 MiB of UTF-8 text (`whole_copy::LIMIT`). Windows keeps
  clipboard text as UTF-16 in one movable global allocation (at most twice the UTF-8
  size), and X11 serves a long text in incremental transfers, so both hold it, but every
  paste copies all of it again into the receiving program. Text and Source decoders
  give at least one text byte for four source bytes, so a file over 256 MiB is refused
  at once; otherwise the read stops when the text passes the limit. The notice suggests
  copying the file itself (F5);
- **a changed file:** the session reads the revision captured when the file opened. A
  read after the file changed on disk fails, and so does a page of another revision;
  the copy then says that nothing was copied.

A copy taking longer than 300 ms shows its progress ("Copying the whole file… 42%") and
how much text it holds. An empty file copies empty text.

## Opening a viewer window

`ViewerWindows` keeps at most one viewer component built ahead of the next opening, and
none while Slint skips its adapter check (below). The application builds none in a Wayland
session either: there winit creates the component's xdg_toplevel at the next event-loop
pass, shown or not, and the desktop lists that never-shown window (GNOME's dock showed
two windows for one).
- It is built on the UI thread only after `prepare_spare_window` (the application calls
  it when it installs its viewers, except in a Wayland session) and then again after each
  opening takes it, once the application is idle. Without that call an opening builds
  none either (until 30 November 2026 it did, so the first viewer opened under Wayland
  left an unmapped spare window behind):
  - no input to any of its windows for 1.5 s (`note_user_input_event`, called by the
    application's window-event observer and by each viewer's native event hook);
  - no viewer opening, gliding or scrolling;
  - the gate set with `set_spare_window_gate` open; the application's gate requires its
    main window to be shown and not minimized.

  It retries at least every 0.5 s, 40 times at most, then waits for the next opening.
- It owns no surface, engine session or helper process until an opening shows it (and,
  outside Wayland, no mapped native window). `release_spare_window` drops it and stops refilling; the application calls
  it on exit.
- Why: creating a component creates its window renderer. Slint's winit backend then
  enumerates every graphics adapter to check for a GPU, even with the application's
  shared device, which took 150–180 ms on Windows. Since 0.6.5 the application skips
  that check on Windows while it shares a device (`SLINT_WGPU_CPU`; see the
  [job window opening record](../verification/2026-11-28-job-window-opening.md)). A
  component is then built in about 0.1 ms (1.6 ms the first time), so no spare is built
  while that variable is set, which on Windows is whenever the application shares a
  device. On Linux the check remains and so does the spare, outside Wayland.
- Cost: an idle spare held 36–39 MB of private memory in the opening probe.
- Measurements and the remaining window-creation cost are in the
  [viewer startup record](../verification/2026-11-26-viewer-startup.md).
- `open_latency --features open-trace` with `MIDNIGHT_VIEWER_OPEN_TRACE=1` prints the
  engine's opening phases (`midnight-viewer-engine/src/open_trace.rs`) and the window's
  opening trace from an optimized build.

## First display and raster geometry

A viewer opened from the application captures its parent's physical bounds and
exact display scale. `WindowPlacement` applies that scale before sizing the child,
so the first logical layout and backend font metrics do not depend on when the
native child is created by the event loop. Subsequent native DPI events remain
authoritative. A placement supplied only as a logical size has no captured scale
and does not guess one. Where absolute origins exist (Windows, X11) the shown
viewer's client origin is checked against the parent's and a decoration-sized error
is corrected once. On Wayland, which lets no client position a window,
`WindowPlacement::shown` makes the viewer the main window's transient through
xdg-foreign from its creation until the compositor has placed it, so Mutter centers it
over the main window (KWin is expected to; not measured), and then drops that link so
the windows stack independently. The link is made only when the main window is neither
maximized nor fullscreen, and dropped once the viewer has had keyboard focus for 250 ms,
is hidden, or after 3 s (`MAXIMIZE_GRACE` and `LINK_LIMIT` in
`crates/midnight-ui-input/src/placement_wayland.rs`); a viewer the compositor maximized
on its own because it covers most of the screen is restored to that placement first.
The file comparator's window is placed the same way
([window geometry](../verification/window-geometry.md#viewer-placement-over-the-main-window)).
The check ends without moving or resizing the viewer once it keeps moving after the
window manager placed it (a drag) or gets a size other than the mapped or requested
one (a resize), so a user's drag is not snapped back or learned as an offset
(`Track::step` in `crates/midnight-ui-input/src/placement.rs`).

Each displayed raster retains the logical viewport against which its effective
pixel dimensions were mapped. Showing the source or Markdown controls can shrink
the live canvas; it clips the existing frame instead of compressing its glyphs.
Body, gutter, camera offsets and selection use that same frame extent. Metadata
updates retain it for the same surface, and initial viewport-only pixels pass it
to retained presentation when the generation and effective viewport match. A new
layout surface uses the replacement viewport. This mapping preserves the backend's
effective raster scale when its pixel budget reduces resolution below native DPI.
At native resolution one texel maps to one physical pixel. The canvas size sent
to the backend is rounded to whole physical pixels, and a canvas that is not a
whole number of physical pixels (fractional DPI, or 22.5 pixels of chrome at
125%) clips the remaining fraction instead of resampling every glyph. A canvas
origin between physical pixels (the 6-pixel padding is 7.5 pixels at 125%) does
not resample either: the window offsets the retained body, gutter and
viewport-only images by the origin's sub-pixel phase, so their texels start on
whole physical pixels. FemtoVG in Slint 1.18 also aligns an image's draw origin
itself; the software renderer only rounds the image rectangle, and floating-point
noise at a half-pixel origin could grow a raster by one row and repeat a row of
texels. Software-rendered tests check one-pixel checkerboards at 110%, 125% and
175% with several guard sizes. The `texel_alignment` example checks a native
window with either renderer, including a control drawn with a stretched mapping,
for example after `$env:SLINT_SCALE_FACTOR = '1.25'`:
`cargo run -p midnight-viewer-ui --example texel_alignment -- --femtovg`.

The UI crate's bounded pixel-preparation worker converts immutable backend RGBA
of text and legacy surfaces into safe shared Slint pixel buffers off the event
loop. Slint images and window state remain on the UI thread; the engine and
independent plugins do not acquire a Slint dependency. The worker reuses converted
buffers for metadata-only updates. Image and PDF tiles are the exception: the UI
texture cache copies each new 256×256 tile (256 KiB) into a Slint buffer on the
event loop when it first arrives and reuses it by tile identity afterwards. Like the
backend tile cache, it keeps at most 128 tiles and 32 MiB for an image
(`VIEWER_TILE_CACHE_ENTRIES`, `VIEWER_TILE_CACHE_BYTES`) and a budget that depends on the
view for a document ([Viewer scrolling](viewer-scrolling.md#documents-pdf)). Panning therefore copies only newly exposed
tiles. Delivery bounds, retirement and stale-frame rules are described in
[Viewer scrolling](viewer-scrolling.md#retained-text-pixels-and-delivery).

Window controls whose widgets assign their own state (mode chooser, Online and
JavaScript, wrap, case, line numbers, font and Markdown choosers, size) are bound
two-way to window properties; a one-way binding would be dropped by the first
click, selection or model reset. Rust re-sets these properties from the state in
force with every presented frame. The mode chooser and the Online/JavaScript boxes
also follow document changes and backend state replies immediately, and restore
the state in force when a request cannot be delivered, so they never show a mode
or web permission that is not applied.

All three text plugins prepare bounded windows rather than loading complete files.
The basic plugin gathers at most 8 KiB per viewport; source and Markdown gather at
most 64 KiB of source context, with bounded output and checkpoint/cache state.
See [large-file evidence and scope](../verification/2026-11-10-large-text-viewers.md)
for byte/heap measurements, native versus archive preparation, and timing limits.

### Refill reads and the retained frontier

A page holds the [prepared text window](scrolling.md#prepared-text-window) (the window,
one screen against the direction of travel and two or three along it) and two more
screens along the travel, so a refill comes about every two screens of travel. An
unwrapped Text or Source page is laid out in [row groups](scrolling.md#row-groups): a
request still reads at most 16 ranges and 120 KiB, but the page keeps the shown page's
rows and grows past 120 KiB, up to 1 MiB, and a refill shapes only the rows it adds.

The basic and Source plugins answer a Text or Source viewport with at most about 8 KiB.
One anchor per character and the wire item budget limit a reply to about 13,000
characters, so larger plugin pages are not possible within the current API. The engine
joins byte-capped replies up to the request's line budget, in at most 16 reads and one
text layout: 120 KiB laid out (`viewport::PAGE_BYTES`), a tab counted at its widest (four
bytes), and 4,096 styled spans (`worker_chain.rs`). A retained refill asks for the rows
around the camera, and the shown page already holds most of them: the page moves a little
each time the camera nears its edge. Such a request reads only the rows past the shown
page's edge (before its start, backwards) and joins its reply to the rows the page holds.
The joined page is the one a whole read gives: both end at the line budget or, with
longer rows, where one layout is full (to within a character, as each read stops before a
character that does not fit). A reply that does not continue those rows makes the engine
read the request whole. Scrollbar positions keep whole reads. The deterministic
co-simulation (with the opt-in measurement
`measure_page_reads_by_row_width`) runs the real worker against a simulated plugin and a
model of the window's retained camera.

**Rows longer than a page holds.** A joined page stays within one layout
(`worker_chain::fit`): a chained read asks only for the room left, and a reply is cut at an
anchor to fit. A page whose rows are too long for it to hold the window and a guard on
each side (its bytes or styled spans over those pixels would exceed a page's 120 KiB or
4,096) keeps the retained camera and lets it move at least a guard (256 logical pixels),
as far as its last row's top and past its first row, while the window shows blank space
below the page's rows; a refill keeps the rest of the page below the camera
(`viewport::camera_span`). A page that ends the file keeps its end at the window's bottom
unless it is shorter than the window. A refill that would read no new row is not sent, and
a camera outside its page asks for a page holding it without a guard when a guarded one
cannot advance. Pages that fill the window and a guard below it, and pages of shorter
rows, keep their range: a small fragment of short rows still takes the viewport path when
its camera cannot pass a row. An unwrapped page of such rows also grows while no camera
request asks for anything (after an opening or a scrollbar position), by one request's
bytes per refill (row groups, above), until its rows fill the window below the camera, as
far as a page of row groups holds (1 MiB; `Worker::rows_end_in_window`): one request reads
fifteen rows of 8000 bytes, 261 of a 720-pixel window, and three or four refills fill it. Until then the page's scroll
map continues its rows a window below its last row's start, at the density of its whole
rows (from its second row's start, as its first row may be cut, to its last's;
`scroll_map::build`): the thumb shows the window as the rows the file goes on with fill it,
and with rows of one width it does not move while the page grows.

The worker tests cover rows of 1200, 2400 and 8000 bytes and a mixed file in
Text and Source, wrapped and unwrapped. Each gesture must move the full
distance. Rows of 2400 and 8000 bytes must fill the window at rest. After
PageDown over 8000-byte rows, the thumb must stay in place as the page grows.

A scrollbar position's first read estimates the target from the shown page's density,
and one correction read is allowed (`refine_position`); Source places its camera on a
whole row (`viewport::source_minimum_origin`). A position over long rows can therefore
land slightly away from the released thumb. Over rows so long that the window holds more
of them than one read (120 KiB), the read starts a quarter of its bytes ahead of the named
row, and the camera lands on its page, shorter than the window, within the camera's span
there (`landing_maximum`), where the page's continued scroll map shows the released thumb.
A piece of a row longer than one layout, without a row break, keeps the viewport path:
such a row shows as pieces, one per line.

**Layouts longer than one shaping run.** The renderer bounds the shaping runs of every
layout itself (`midnight-viewer-render`, `runs.rs`), so every layout it accepts, up to
256 KiB with tabs expanded (`MAX_TEXT_BYTES`), has the right caret, hit test, selection
and line range: parley 0.11 keeps a glyph cluster's offset inside its shaping run in 16
bits (`ClusterData::text_offset`). Markdown and document blocks, whose text adds
separators, tab-expanded text and every other caller are included. Parley starts a run
where the font features change, and a shaper drops a feature whose value is zero before
it looks the feature up (harfrust's `ot_map`, as in HarfBuzz), so every other piece of a
layout longer than 64 KiB gets the disabled feature `"MRUN" off` besides its own, and its
glyphs and advances stay those of one run. A piece ends at the last line start within
64 KiB, where shaping never joins glyphs. Only a line longer than 64 KiB is cut inside,
after its last whitespace that fits, else at its last grapheme-cluster boundary, where a
kerning pair or ligature across the cut can be lost. One grapheme cluster longer than
64 KiB is cut between two of its characters: its carets stay right, and parley, which
counts a cluster's glyphs in 8 bits (`ClusterData::glyph_len`), draws such a cluster wrong
anyway. Layouts up to 64 KiB are laid out as one run. Checks compare the caret,
hit testing and selection past byte 65,536 with the same row laid out alone,
with and without wrapping and tabs. Other checks split layouts at every line
start in six scripts and three typographies and compare the result with a
single run, glyph for glyph and pixel for pixel.

A page's layout time grows with its size, on the viewer worker. A page's anchors take up
to 1.9 MiB (16 bytes per character of 120 KiB), and a chain holds one page besides the
shown one. Source pages of
densely highlighted long rows can still end at the 4,096-span budget before their bytes
do.

A frame of the shown surface whose pixels do not reach the camera the window shows is
refused. This happens when the engine pages or restyles for the camera a request asked
for, which runs the request's lookahead (up to 128 px) ahead of the shown camera: a page
restyled for highlighting starts at that camera's row. The camera then asks again for the
shown camera itself, without lookahead (`raster_camera::Camera::receive`), so every
gesture keeps its whole travel. Tests:
`a_burst_over_a_page_restyled_for_its_lookahead_keeps_its_whole_travel` in the
co-simulation and `raster_frontier_tests::a_page_restyled_around_the_lookahead_does_not_stop_a_burst`
in the window; `raster_frontier_tests::keys_and_wheel_keep_their_travel_*` guard
continuing and corrected refills.

The settings codec and persistence contract are described in
[Viewer preferences](viewer-preferences.md). UI callbacks perform only small input
and presentation updates. Source reads/indexing remain in the independent plugin;
text shaping, rasterization and annotation preparation remain on backend workers.

## Video canvas and playback

Video uses an author-pixel canvas, closer to image presentation than text reflow.
The active media surface fits the current frame to the live canvas with aspect
ratio preserved and unused space around the centered frame. App palette changes
style the chrome and canvas background; they neither recolor video pixels nor
make their delivery wait for a text-palette acknowledgement.

Playback has dedicated, session-bound Play/Pause controls, a seek timeline,
position/duration text, a mute toggle and a volume slider in a one-row media bar. Pending feedback ("Starting playback…",
"Pausing…", "Seeking…", "Buffering…") and errors lead the viewer's status line below
it (errors in the error colour), so a press never adds or removes a row and the video
above keeps its size. The decoder broker gives each request to the helper 8 seconds
(`READ`), and a seek and the pull after it, which decodes from the key frame before the
target, 30 (`SEEK`, `request_limit`), so a seek in a video on a network disk can finish.
The viewer reports a failed video both as the media error and as
its own status; the status line shows that sentence once, and a playback status with no
other status shows alone, with no separator after it. A video plays as it opens
(`VideoView` starts with the intent to play, which `MediaSnapshot::playing` reports from
the first snapshot, so Play/Pause reads Pause at once). Once its first frame shows, the
viewer's own status is the video's details (`video_info`): the helper's oriented size, the
frame rate as the median of the first 15 intervals between decoded frames of one seek epoch
(shown from four), and the file's size over its duration as the bitrate, after the latest
sound notice when there is one. The active media layout hides
text Find, typography and scrollbars. Timeline seeks use media controls rather
than text scroll positions; seek and replay frames retain their media-session and
applied-control fences.

Resizing the canvas preserves the existing `MediaSessionId` and its generation. An admitted video
resize cancels the text scroll-position gate; it must not wait for a newer text
generation before accepting advancing video frames. Layout and media-control
checks still apply. Text and Source resize keep their distinct newer-generation
requirement. Image zoom/camera and retained image tiles keep their own presentation
paths. Later video frames are decoded for the new size
([frame size and resizing](#frame-size-and-resizing)).

Failures are shown at the front of the status line with the backend's sentence,
never a raw I/O text: "The video helper could not load its libraries (access denied):
<path>. The file does not let the helpers' sandbox read it, …" when the sandboxed helper
cannot open an FFmpeg library (one not granted to the workers' AppContainer, which the
host grants in a private installation, see the [worker SDK](worker-sdk.md)) or
"…: <path> is missing",
"The video helper stopped: <reason>" for a helper that ended, "This video could not be
read: <reason>" for a failed read of the file, "Reading or decoding the video took too
long" at the deadline, and "Media format or codec is unsupported" for content that no
decoder recognises. The bundled FFmpeg profile decodes VP8, VP9, Theora, FFV1, raw video
and Opus in Matroska/WebM, AVI, Ogg and MP4/MOV. When its helper reports that it has no
decoder for a video (MMV2 failure cause 5, with the codec's number and the decoders it
tried), the viewer starts the platform helper on the same capture: on Windows the
Media Foundation helper, which decodes H.264, HEVC, AV1, MPEG-2/4, VC-1/WMV and Motion
JPEG with AAC, MP3 or Windows Media Audio, the usual content of `.mp4` and `.wmv`
files, on the GPU through DXVA when the video needs it (above 1080p at 30 frames a
second, or HEVC, VP9 or AV1 at any size) and the machine has a Direct3D 11 video device,
and in software otherwise, without opening a device at all; on Linux the helper that
loads the distribution's FFmpeg, else GStreamer, which also read `.wmv` and `.asf` (ASF)
files. On Windows, a file named `.mp4`, `.m4v`, `.mov`, `.3gp`, `.asf`, `.wmv` or `.avi`
(by its suffix; the host does not parse the video) starts with the Media Foundation
helper instead, and the bundled helper follows when that one cannot open it for any
reason but cancellation. The first helper starts
while the viewer window lays out its canvas, as an image provider does, and opens the
video once the canvas size is known. A
codec that neither has is named with what provides it, for example "This video uses
HEVC; Windows has no decoder for it installed (HEVC Video Extensions)", on Windows N
"... (Media Feature Pack)", or on Linux the distribution's packages ("This video uses
HEVC; install your distribution's FFmpeg libraries (package ffmpeg) or GStreamer's
gst-libav plugin (package gstreamer1.0-libav) to view it."); the host words these
sentences from the codec number (`midnight-media-host` `system_decoders`), helpers send
no text. No helper shows a system dialog: each starts with critical-error and crash
dialogs off.

### Frame size and resizing

The helper decodes frames within output bounds: the canvas size in physical pixels, so
that a frame is shown pixel for pixel and never scaled down to be stretched up again,
with the aspect ratio kept and never above the video's own oriented size (the `Opened`
width and height). Only a canvas beyond the largest view (16 megapixels and 8,192
pixels a side, `ViewerGeometry::within_view_bounds`) is reduced, its aspect kept
(`within_frame` in `video_actor.rs`). The video opens with the canvas size the window
has laid out (`VideoView::show`). Every later canvas resize, full screen included, passes
the new size to the video too (`video_input` in `worker_loop.rs`), and the window worker
asks the helper for new bounds (`FrameBounds` in `video_actor.rs`):

- The bounds are the canvas within the largest view, each side also within the video's own
  size: any canvas larger than the video gives the video's size, so growing it further
  asks for nothing.
- A request goes out only when the new bounds change the size of the frames: the
  video's own size scaled down by its tighter side to fit them (`FrameBounds::fitted`).
  A taller canvas for a video its width limits changes the bounds but not the frames, and
  asks for nothing.
- It goes out only once the canvas has kept such a size for 150 ms (`RESIZE_SETTLE`), so
  a drag resize sends one request, after the drag; a size that comes back to the frames
  last requested within that time sends none.
  The worker sleeps until then (`VideoView::delay`), with no timer thread or polling;
  a resize before the helper has opened the video is asked for once it has.
- `VideoSession::resize` sends the bounds as the next decoder request, after a pending
  seek and before the next pull, in the same seek epoch: the queued frames, the PCM
  queue, the device's sound and the position stay as they are. Frames already decoded at
  the earlier size are presented in their turn and scaled to the canvas; the frames of
  every pull after the helper's acknowledgement fit the new bounds.
- A paused picture has already been decoded past, so when the acknowledgement arrives
  while the video is paused and its picture could be larger (smaller on both sides than
  the new bounds within the video's own size), the session seeks to that picture's own
  time, which decodes the same frame again at the new size. The media bar keeps showing Paused, not "Seeking…"
  (`VideoTick::refreshing`), and the position becomes the picture's time. A video
  without a known duration, one whose frames have ended and one that has finished keep
  their picture at the earlier size; a pending seek brings its own picture at the new
  size.

The MMV2 message is Resize, host-to-helper kind 6, with a 24-byte payload: the request
id (`u64`, non-zero), the current seek epoch (`u64`), then width and height (`u32`
each), all little endian. The bounds are checked as Open's are (non-zero, at most 8,192
on a side and 16 Mi pixels: `MAX_VIDEO_EDGE`, `MAX_VIDEO_PIXELS` in `video_transport.rs`,
the largest view, and the helper's `media::output_length`), and a request with
other bounds is refused before anything is sent. Resize starts no epoch and leaves the
audio alone. The helper answers it as a completed Seek: `Completed` with status 0,
tagged with the request id and the epoch. `VideoTransport::resize` waits for that
answer like a seek and only then checks the frames of later pulls against the new
bounds; a `Failed` answer, a `Completed` of another request or epoch or with another
status, or any other reply retires the helper, and the video fails with that error, as
for every other protocol error.

Tests use fake helpers: `video_transport_tests` (the Resize bytes, larger frames
accepted only after the acknowledgement, PCM continuing, refused bounds, stale, refused
and failed acknowledgements), `video_session_resize_tests` (the request's turn, the
epoch, queued frames and sound across a resize, the paused picture decoded again and
when it is not), `video_actor_resize_tests` (the open size, one request for a drag, no
request beyond the video's size, the paused picture shown again as Paused) and
`worker_loop_tests` (a canvas resize reaches the video and wakes the worker).

### Audio clock and underruns

A video with audio takes its position from the audio output (`midnight-media-output`):
the frames the device has played, never frames that are only queued. Pictures are
presented on their own clock between that position's advances, at most 40 ms ahead of
it ([frame pacing](#frame-pacing-and-delivery)). On Linux the output is ALSA's default
device, opened directly, and the clock is the submitted frames minus the delay the
running device reports.

When the decoder falls behind, for example with a slow first decode of a large H.264
movie, the device runs out of sound and stops (an ALSA underrun). Playback continues:
the output prepares the device again at once and takes the next block. What was still
in the device when it stopped either plays or never does. PipeWire's ALSA plugin, for
one, stops with up to one graph quantum (1024 frames, about 21 ms) left in its ring,
which never plays, and keeps reporting a stale delay until it is prepared again.
Neither kind counts as played: the clock keeps its last position until the running
device's delay shows the next block playing, and passes the lost frames only then. Only
a device whose status proves its ring and the path after it empty counts its last frames
as played at once. The end of the audio is such an underrun too, so a
movie whose audio has drained finishes its last frames on the monotonic clock. A failure
that remains, such as a device that cannot be prepared again, ends playback with
ALSA's sentence.

### Frame pacing and delivery

A playing video's frames reach the window on time, with one copy after the pipe: the
window's own ([measurements](../verification/2026-12-04-video-playback-speed.md)):

- The host reads each frame into one of up to eight pooled buffers of the frame's size
  (`VideoTransport`) and reuses a buffer only once nothing else holds it; a new buffer is
  allocated once at its final size and filled in place. That shared
  buffer becomes the published frame's pixels, and the window copies them into its own
  image when it shows the frame (`pixel_preparation.rs`). The broker premultiplies only
  a frame with a pixel that is not opaque, and then in one copy.
- The window's worker sleeps until the next queued frame is due
  (`VideoTick::next_frame`): at least 1 ms, so a frame already due cannot make it spin,
  and at most 12 ms, so the audio device is refilled between frames. A frame due beyond
  the audio clock's reach waits for its next advance, expected one advance after the
  last; once the audio clock has not moved for 80 ms (a stalled device), the worker
  waits its longest tick instead of waking every millisecond.
- While a video plays or buffers, the worker holds `PreciseTimers`
  (`midnight-media-output`). On Windows that is 1 ms timer resolution for the process
  (`timeBeginPeriod`). Without it every wait rounds up to the
  15.6 ms timer period, and a 60 fps video showed some frames late and skipped others.
  Linux waits are already precise.
- The audio clock advances only when the device takes a period of samples (10 ms for
  shared WASAPI output), so frames due between two advances would wait for the next one:
  a 60 fps video's frames came 7 to 29 ms apart instead of every 16.7 ms. Frames are
  therefore presented on their own clock (`PresentationClock` in `video_session.rs`). It
  runs on monotonic time from its previous reading, never behind the audio clock and never
  further ahead of it than the audio clock's last advance (at most 40 ms). A device that
  stops taking samples holds the picture within one period of the sound. The media bar's
  position stays the audio clock's.
- Sound comes before pictures (`VideoSession::next_request`). The helper answers one
  pull at a time and sends a pull's PCM after its video frames, so a pull for four
  frames that took longer to decode than the sound buffered left the device without
  sound. Sound broke up at 2160p, and at 1080p when other programs kept every
  processor busy. After the first picture since opening or a seek, which is asked for
  alone, a playing session asks for frames only with at least 500 ms of sound buffered
  in the host and on the device (`SOUND_AHEAD`; the output's feeding queue counts). Below that it asks for PCM alone, which
  the helper's audio decoder answers in a few milliseconds. One pull brings up to half a
  second of sound (`MAX_PCM_BLOCK_FRAMES`; 100 ms before 0.7.9): only one request is
  outstanding at a time, and on a slow or busy computer a round trip took longer than the
  100 ms a pull brought, so the sound could not catch up. PCM credit fills the host
  queue to 750 ms (`PCM_TARGET`), below its capacity of one second
  (`MAX_HOST_FRAMES`), and the output takes up to 1.2 s more, so the sound plays on
  through a slow pull. With the queue at the
  target, a frame is asked for without PCM as soon as the video queue has room. A queue
  filled to capacity had room for a pull only when the device took a period of samples,
  so frames came one per period: 40 a second with 25 ms periods, and a 60 fps video
  skipped every third frame. Every helper reads audio through its own demuxer, so a pull
  without PCM skips no sound; the end of the media such a pull reports is the end of the
  video, and the sound plays on. A pull asks
  for one frame (the queue holds four): the helper answers only after all of a pull's
  frames, so on a busy machine the first frames of a four-frame pull came after their
  time and were skipped, and 1080p60 showed 10–13 frames a second instead of 26–64
  ([record](../verification/2026-12-04-video-sound.md)).
- The audio device is refilled by a thread of its own (`midnight_media_host::feed`,
  after 0.7.9). Until then the window worker refilled it at least every 12 ms (`TICK`) as
  one of its jobs, beside pacing and publishing frames and handling the window's input,
  and on a slow or busy computer it could wake later than the device's sound lasted. The
  feeding thread waits for commands before playback starts, while paused and after a
  reset. During playback it moves sound every 5 ms (`FEED_PERIOD`) from a one-second
  queue (`FEED_FRAMES`) to the device, which holds 200 ms (`MAX_OUTPUT_FRAMES`).
  This matches the shared WASAPI stream's buffer (`BUFFER_DURATION_HNS`, 50 ms before
  0.7.9) and ALSA's latency (`LATENCY_MICROS`, 100 ms before). The worker writes into the queue and reads
  the clock through the `AudioSink` that `feed` returns, so it can be up to a second late.
  On Windows the feeding thread runs at the highest priority of its class
  (`THREAD_PRIORITY_TIME_CRITICAL`), above the helper's decoding threads; an unprivileged
  Linux process may not raise a thread's priority. The device is opened, used and dropped
  only on that thread. The feeding thread applies the volume as sound enters the device
  (`AudioSink::adopt_volume`), so a change is still heard within its 200 ms. When the
  decoder itself gets too little processor time, the sound still breaks up: no buffer
  makes up for a decoder slower than real time
  ([record](../verification/2026-12-07-high-dpi-large-windows.md#sound-on-a-busy-computer)).
  On Windows the Media Foundation helper's sound was such a decoder when other programs
  kept every processor busy, until it registered its work queues with the Multimedia
  Class Scheduler Service (after 0.7.9; the
  [video plugin's README](../../plugins/midnight-thumbnail-video/README.md)).
- The helpers' side, frame memory that is reused, GPU decoding and the Media Foundation
  decoder's worker threads, is described in the
  [video plugin's README](../../plugins/midnight-thumbnail-video/README.md).

### Losing the audio device

A video's output device is chosen once, when the video opens: on Windows the default
multimedia output (`GetDefaultAudioEndpoint`), on Linux ALSA's `default` device. On
Windows a later change of the default output leaves the sound on the endpoint the video
opened with; on Linux, ALSA's `default` is usually a sound server's device (PipeWire's or
PulseAudio's), which routes the stream itself.

When the device goes away, for example unplugged headphones or a USB headset, WASAPI
reports `AUDCLNT_E_DEVICE_INVALIDATED` (also after a restarted audio service) or a
missing endpoint, and ALSA a disconnected PCM or `ENODEV`; the output fails with
`NotConnected` and the playback faults (`Playback::fault`), recording whether it was
playing. The video session (`VideoSession::recover`) then keeps the video going:

- It opens the default output again, which is by then the remaining device, and
  `Playback::replace_output` continues from the last position the lost device confirmed
  playing. A decoder seek in a new epoch restarts sound and pictures there, so no reply
  of the old epoch reaches the new output, and playback resumes once the seek is
  acknowledged if it was playing.
- If no output opens, or the outputs opened were lost three times without playing a
  frame in between, the video continues without sound from the same position: the
  status line says "Audio output unavailable" with the reason, and the volume controls
  are disabled.

The session recovers in its tick, in play, pause and seek, and when a seek's
acknowledgement starts the output. Only `NotConnected` is device loss: any other device
failure, a failure of video-only playback and an output that fails while its cancelled
session closes still end the video with the error.

### Volume and mute

The media bar ends with a mute toggle (a glyph-only button named "Mute" or "Unmute",
with a tooltip naming M) and a volume slider ("Volume", accessible value 0–100), after
Play/Pause, the timeline and the time, in that Tab order. Both are disabled until the
current video's `MediaSnapshot::audio` says it plays sound: a qualified audio track
whose output device opened (`VideoSession::plays_audio`). A video without a track, with
an unqualified codec or without a device keeps them disabled; the latter two already
show their audio notice in the status line. A failed video disables them too.

The level is window state, not a viewer preference: `MediaControls` keeps it
(`percent`, `muted`) across media sessions of one window, and a new window starts at
100%, unmuted. Persisting it needs a settings schema change and is the backlog's
MEDIA-04. The slider commits while it is dragged (a seek commits on release); moving it
unmutes; mute keeps the level and unmute restores it. `viewer.mute` (default M,
viewer content only) toggles it from the keyboard.

Where the sound goes: the restricted helper (`midnight-video-playback*`, MMV2) only
decodes. It sends interleaved stereo i16 PCM at 48 kHz in `Pcm` replies to the window
worker's `VideoView`, whose `VideoSession` queues it in `Playback` (at most
`MAX_HOST_FRAMES`, one second). On each tick (when the next frame is due, and at least
every 12 ms), `Playback::pump` submits one block of at most `MAX_PCM_BLOCK_FRAMES` from
that queue to the output's `AudioSink` (`midnight-media-output`), whose feeding thread
queues up to a second and moves it to the native device (WASAPI on Windows, ALSA on
Linux), which keeps at most `MAX_OUTPUT_FRAMES` (200 ms) queued. The level is applied on
the feeding thread, in the host, just before the native `AudioSink::write`, not in the
helper: the helper has no device and its pipe carries
decoder requests one at a time, so a control message would wait behind a pull, and a
level applied at decode time, or when playback queues PCM for the feeding thread, would
also reach the seconds of PCM already decoded and queued. No MMV2 message or native backend changed.

`WindowSession::set_media_volume(percent, muted)` stores the level in the window's
`midnight_media_host::AudioVolume`, one `AtomicU32` (percent in the low byte, the mute
flag in bit 8), shared by the worker with every `VideoView`, `VideoSession` and
`Playback` the window opens. A percent above 100 is refused with the current level kept.
The UI thread stores with `Relaxed` ordering and the feeding thread (or `pump`, for an
output that does not adopt the level) loads it once per block with `Relaxed`, without a lock or a message through the bounded input queue: the word
publishes no other memory, and percent and mute change together in one word. At 100%
the block is written unchanged; otherwise it is copied into a buffer reserved once and
scaled by a Q15 gain of `(percent / 100)³` (the cubic curve of PulseAudio's and
PipeWire's volume controls: 50% is −18 dB), rounded to nearest and saturated to the i16
range. Muted output writes silence of the same length, so the device clock that paces
the video keeps running. Frames already on the device keep their level, so a change is
heard within one device buffer, with no seek or restart.

Tests: `volume_tests` (curve, 0/50/100%, saturation, mute, refusal), `playback_tests`
(a change applies to the next block, mute writes silence and keeps the clock, unmute
restores the level), `feeder_tests` (the feeding thread scales an adopted level as sound
enters the device and playback writes it unscaled; the device stays full for a second
while playback writes nothing; pause, reset, a lost device and an output that does not
open; the device opened, used and dropped only on the feeding thread), `video_session_tests` and `video_actor` tests (the window's level
reaches the samples written for its video; a video without sound reports none),
`media_controls_tests` (disabled without sound, slider and mute state, the level kept
across videos, M through `dispatch_key` into `WindowSession`) and `viewer_shortcuts`
(M resolves to `viewer.mute` in viewer content only). No test hears the output.

Evidence: [media record](../verification/2026-11-19-media-follow-up.md) (a silent
synthetic AVI: Play/Pause, paused resize, seek, end of file and replay) and
[Linux audio underruns](../verification/2026-11-26-linux-audio-underrun.md) (PipeWire's
ALSA plugin: the output, a playback session and the viewer). Full codec coverage and
performance are not verified.

## Full screen

Every viewer mode can take the whole screen (`crates/midnight-viewer-ui/src/fullscreen.rs`):
images, PDF and other paged documents, videos, text, source, Markdown, hex and HTML. The
window stays in full screen when it shows another mode, the next file or a followed
link, and in full screen the footer, the Find bar and the status line stay where they
are; text reflows to the new width as on any resize.

- **Toggle:** the `FullscreenButton` (`viewer-media-controls.slint`) is the last button
  of the footer in every mode: after the zoom's + in the image footer (images and
  document pages, also in the stacked compact footer), after the mode chooser in the
  text, source, Markdown, hex and HTML footer, and after the volume slider in the media
  bar. It is glyph-only, named "Full screen" or "Exit full screen" for accessibility,
  with the matching tooltip and glyph (`FallbackIcons.fullscreen`, `fullscreen-exit`),
  and binds Slint's own `Window.full-screen`, which the winit backend keeps in step with
  the native window on each resize. Its press and `viewer.fullscreen` call
  `fullscreen::toggle`, which calls `slint::Window::set_fullscreen`; Slint 1.18.1 asks
  winit for `Fullscreen::Borderless(None)` (the window's current monitor). The footer's
  button gives the keyboard back to the content, as its neighbours do. So that the
  media bar keeps every control inside the 320 px minimum window, a compact window
  (narrower than 500 px) shows Play/Pause as its glyph alone, named and with a tooltip
  as before, and spaces the bar's controls 4 px apart instead of 6 px.
- **Double click:** the content's `TouchArea` (`viewer.slint`) calls the same
  `toggle-fullscreen` on Slint's `double-clicked` while it shows an image, a document
  page or a video, so one double click enters full screen and the next leaves it. Slint
  counts a click as the next of a series within the platform's click interval and 10
  logical pixels of the last press, and raises `double-clicked` on the release of every
  second click, so a fourth quick click toggles again and a third does not. The
  presses of a double click start no pan, since an image pans only on a move with the
  button down. In text, source, Markdown and hex a press places the text selection, and
  HTML gets its pointer through `web_input.rs`, so a double click there does not toggle.
- **Key:** `viewer.fullscreen`, default Alt+Enter, has the `ViewerAny` scope like
  `viewer.wrap`: it also resolves while a viewer control has the focus
  (`ViewerSearch`), where Alt+Enter would otherwise reach the focused button, whose
  Return press ignores modifiers (a focused Play would toggle playback). The comparison
  window ignores the action. It was free in viewer contexts (Alt+Enter is Properties
  only in the file panels), and as a default added later it yields to an Alt+Enter that
  saved shortcuts already assign in a viewer context. In a video, `MediaControls::shortcut`
  passes it on to the viewer like closing and changing files. On Windows, wgpu's DX12
  surface turns off DXGI's own Alt+Enter handling (`DXGI_MWA_NO_ALT_ENTER`), so it never
  competes with the viewer's.
- **Escape:** `fullscreen::escape`, on both the native and the Slint key path, ends the
  innermost state first: the typed zoom field, then an open Exif panel, then an open Find
  bar (`find-shown`; the HTML page's Escape takes the same path), then a
  whole-file Copy in progress (`OpenWindow::copying`, which sends
  `ViewerInput::CancelCopy` as `viewer.close` does), then full screen, and only then
  closes the viewer. Escape therefore never closes a window in full screen, whoever put
  it there: a viewer opened in full screen because the main window was
  (`WindowPlacement` copies that state) leaves full screen on the first Escape too. A
  configured `viewer.close` key other than Escape stops a copy first and otherwise
  closes at once, in full screen too.
- **Bounds:** the viewer stores no bounds of its own. Leaving full screen relies on winit
  and the window manager: on Windows winit restores the `WINDOWPLACEMENT` it saved on
  entering (size, position and a maximized state), on X11 winit restores the position
  and the window manager the size, and on Wayland the compositor chooses the size
  again, winit keeping the window's last size for a configure without one. A viewer
  opened in full screen was first given the main window's current position and size,
  which in full screen are the screen's (`WindowPlacement::apply` sets them before
  `set_fullscreen`), so by this reading of winit it leaves full screen about as large
  as the screen. The viewer saves no window geometry and full screen is not a viewer
  preference, so nothing from full screen is saved; a later viewer opens over the main
  window (`WindowPlacement::capture` reads only the main window). The post-show
  alignment of a new viewer (`Alignment` in `midnight-ui-input/src/placement.rs`) stops
  without moving or resizing it once its size differs from the mapped and requested
  one, which entering full screen always causes.
- **Content:** entering or leaving sends the viewer worker nothing. The new canvas size
  reaches it through `pump_geometry` as any resize does, so an image keeps its Fit or
  zoom as on a resize, text and documents lay out again for the new width, and a video
  keeps its media session and playback, its later frames decoded for the new size (see
  [Video canvas and playback](#video-canvas-and-playback) and
  [frame size and resizing](#frame-size-and-resizing)).

Full-screen checks on Slint's software platform cover the following behavior.

- The footer button has the right name in each state. Alt+Enter works with
  the content or a control focused. Escape follows the normal priority order
  during a whole-file copy and exits a viewer's initial full-screen mode.
- The button and shortcut work for PDF, text, hex, source, Markdown and HTML.
  Switching between them preserves full screen.
- Double-clicking an image, PDF page or playing video toggles full screen.
  Video playback continues. A double-click in text, hex, source, Markdown
  and HTML leaves the state unchanged. The toggle sends no input to the
  worker and changes no preference.
- Footer controls stay separate and inside the smallest supported window.
  The media bar is checked at 320 × 200.
- Alt+Enter resolves to `viewer.fullscreen` in the viewer and its controls.
  It opens Properties in panels and respects a saved shortcut override.

Slint's software platform records full screen
without resizing anything, so no test sees the native window change: entering and
leaving on a real screen, the restored bounds, and the behaviour under X11 and Wayland
compositors are not verified.

## Find

The **Find** button opens the Find bar through the same action as **Ctrl+F**.
**F3** finds the next match and **Shift+F3** the previous match; these are the default
shortcuts and can be remapped. The search text is kept, and selected, when Find is
opened again. The **×** at the bar's end and Escape close it; the query and the match
found stay. The match is the viewer's text selection, which Ctrl+C copies, F3 continues
from and the status line reports; in the file comparison and a command's output window
the match belongs to the bar, and closing it clears the match. Changing Aa or Whole
words searches the query again from the view (`find::bind`).

Every search with a query becomes the application session's last search
(`ViewerWindows::query`, kept in memory only and never saved), and every window opened
after it starts with that query and its Whole words, so F3 in a new viewer searches for
it at once. A viewer of a Find result starts instead with the Find window's containing
text (`ViewerWindows::seed_query`), which then becomes the last search; its "Case
sensitive" applies in that window in place of the saved Aa choice until the user changes
Aa (`OpenWindow::case_override`, which `preferences::present` keeps). The button is offered for
text, binary, Source, Markdown and HTML views;
image and PDF document views hide it. The bar, its labels and its keys are the file
comparison's ([file comparison](file-comparison.md)); the viewer reports its matches on
the status line, the comparison after the field. Known limit: Office HTML search covers the generated bounded
page, not the complete workbook or document.

## Source highlighting and dense pages

The independent Source plugin has 25 lexical profiles, including actual Lua, YAML,
CSS and Makefile styles; see its [catalogue](../../plugins/midnight-viewer-source/README.md).
`Makefile` and `GNUmakefile` reach it through whole-name association entries
(`makefile`, `gnumakefile`); see [viewer file types](../viewer-associations.md).
Lua keeps matched long-bracket strings/comments and short-string escape state.
YAML distinguishes mapping keys, quoted/plain/block scalars and flow punctuation;
C++ retains custom raw-string delimiters. These are lexical profiles, not semantic
analysis, language execution or complete-document validation.

The host colors each role (`midnight_viewer_engine::role_color`): keywords and
headings take the theme accent, strings, comments, numbers, types, functions and
links, and errors take fixed tints, and other roles the body text. Each color moves
toward black or white only as far as it must to reach `midnight_core::content_minimum`
against the page: 5:1, a margin over WCAG AA's 4.5:1, and 7:1 where the theme's body
text reaches 15:1 (the Contrast and High Contrast themes). Markdown quotes keep the
same contrast or take the body color.
Contrast checks cover every role in every theme.

When styles and anchors exceed the wire budget, the page is cropped at exact
character/source boundaries while retaining styles: the beginning for forward
requests and the end for backward requests, with continuation flags for the rest.
The plugin does not clear all colours to fit a larger page. Distributed/recent
complete-line checkpoints stay within 256 slots; foreground replay remains
bounded. Cold distant positions may still show plain text.

The engine asks for preparation only at rest and only for what the shown page needs
(`worker_syntax.rs`). A file of at most 256 KiB, one preparation's walk, is prepared whole
once per revision unless its page already holds all of it in colour: every page read from
it then comes coloured, and a small file, whose page holds it whole and coloured as read,
is never prepared. In a larger file only the rows the page holds plain are prepared,
nearest the view first, and coloured in place: the page keeps its rows, selection and
prepared screens. Scrolling within the page prepares nothing, and "Preparing source
highlighting…" appears only when the visible rows stay plain at rest for 300 ms; rows show
plain until their colours arrive. See [Source highlighting](scrolling.md#source-highlighting)
and its [record](../verification/2026-11-22-source-highlighting.md).

## Live appearance

Open viewer and comparator windows follow the application's theme, density and interface
font size (`ViewerWindows::apply_appearance` in `midnight-viewer-ui`, `apply_appearance`
in `midnight-compare-ui`). Chrome and the document palette (foreground, background,
selection and accent; `restore_palette` in the backends) change without reopening or
reading the file again, and an inactive window uses the theme's inactive selection pair.
Document fonts, zoom and layout stay as they are. Office documents, author HTML CSS and
image or PDF pixels keep their own colors.
