# Midnight Markdown viewer 0.1.0

Independent `cdylib` package `midnight.viewer.markdown`, routing `.md`,
`.markdown`, `.mdown` and `.mkd` before ordinary source/text viewers. It emits
public `document-blocks.v1` models; the host supplies all window, theme,
selection and font rendering. Explicit Text mode returns raw decoded text.

## Supported Markdown

The viewer follows CommonMark 0.31 and GitHub Flavored Markdown (GFM), parsed by
pulldown-cmark, and shows every construct of both without its markers:

| Construct | How it is shown |
| --- | --- |
| Paragraphs, soft and hard line breaks | A source line ending is a space; a hard break (two trailing spaces or `\`) is a new line. |
| ATX (`#` to `######`) and setext (`===`, `---`) headings | Six heading levels. |
| Emphasis, strong emphasis, strikethrough (`~` or `~~`) | Italic, bold and struck text, with CommonMark's delimiter rules: an underscore inside a word (`run_started`) never starts emphasis, and the rule of three applies. |
| Code spans | Code style (monospace), backticks removed; `` `run_started` `` shows `run_started`. |
| Fenced (backtick or tilde) and indented code | A code block. The info string (`rust title="x"`) is not shown. |
| Block quotes, nested, with lazy continuation lines | Quotes at their nesting depth. |
| GitHub alerts (`> [!NOTE]`, `TIP`, `IMPORTANT`, `WARNING`, `CAUTION`) | A quote that opens with its kind in bold. |
| Bullet and ordered lists, nested, loose or tight | Unordered items carry the host's bullet. Ordered items show their number and the author's delimiter (`7.`, `8)`), counted from the list's start, as text mapped to the source marker, so numbers survive search and copy. Further paragraphs of an item have no second marker; an item that opens with a code block, heading, table, quote or nested list shows its number on a line of its own and an unordered one no bullet. Depth is shown up to 16 levels; deeper blocks keep their formatting at depth 16. |
| Task list items | Read-only `[x]` / `[ ]` text, readable in any font (no emoji or ballot glyphs). |
| Tables | Per-cell left, center or right alignment, header metadata, inline styles and source anchors; the host lays out columns and borders. Empty cells and escaped pipes (`\|`) are supported; a short row gets empty cells and an excess cell is dropped, as on GitHub. A table of more than 64 columns, more than table metadata carries, shows each row as tab-separated text with the header row bold. |
| Links: inline, reference (full, collapsed, shortcut), angle-bracket autolinks | Link text with link metadata. A link reference definition displays nothing. |
| GFM extended autolinks: `www.`, `http://`, `https://`, `mailto:` and bare email addresses | Links, with GFM's trailing punctuation, parenthesis and entity rules; `www.` gets `http://`, an address `mailto:`. Code and existing links are not linked again. |
| Images | The alternative text, as a link to the image's source; an image without text shows its file name. An image inside a link (a badge) is that link's text. No image is loaded. |
| Footnotes (`[^1]` and `[^1]: …`) | The label in brackets where referenced (`[1]`) and before its definition, which is shown where it is written. |
| Backslash escapes, entity and numeric character references | The escaped or referenced character. |
| Thematic breaks | A rule. |
| HTML blocks | Inert, with the inline HTML rules below and block structure: `<p>`, `<div>`, `<details>`, `<summary>` and other block tags separate paragraphs; `<h1>` to `<h6>` become headings, `<ul>`, `<ol start>` and `<li>` list items, `<blockquote>` a quote, `<pre>` a code block and `<hr>` a rule; `<table>`, `<tr>`, `<th>` and `<td align>` become table rows whose first row sets the columns (extra cells join the last cell, a short row gets empty cells, `<th>` makes the first row the header and is bold elsewhere); block markup between a row's cells is ignored, as in a browser, and a row without cells sets no columns. Whitespace collapses outside `<pre>`, character references decode, and comments, declarations and processing instructions are hidden. As CommonMark specifies, no Markdown is parsed inside one, and a list, quote or table it opens ends with it. `<script>`, `<style>` and `<textarea>` blocks show their source text in a code block. |
| Inline HTML | Inert. `<b>`/`<strong>`, `<i>`/`<em>`/`<cite>`/`<dfn>`/`<var>`, `<s>`/`<del>`/`<strike>`, `<u>`/`<ins>` and `<code>`/`<kbd>`/`<samp>`/`<tt>` style their text; `<br>` breaks the line; `<a href>` and `<img src alt>` become links like their Markdown forms, with the character references of those attributes decoded as in text; layout tags (`<span>`, `<div>`, `<p>`, `<sup>`, `<sub>`, `<details>`, `<summary>` and similar) and comments are hidden while their text shows; every other tag (`<script>`, `<iframe>`, unknown ones) stays literal text. A style or `<a>` left open ends with its block. |

No browser engine, JavaScript, network request, image/font/style fetch or
automatic link launch exists: HTML is only mapped onto the same inert blocks,
styles and links as Markdown, reading no attribute but `href`, `src`, `alt`,
`start` and `align`. Link metadata carries every target of 1 to 8192
bytes without control characters, in its source range; an email autolink
(`<someone@example.com>`) gets a `mailto:` target. The host's single link policy
decides on an explicit user action what a target does, and names what it refuses
([viewer links](../../docs/developer/viewer-preferences.md#links)).

Reference link and footnote definitions resolve within the bounded parse window
(a 64 KiB read from a proven boundary): a reference whose only definition lies
outside it stays literal text, as an undefined one does. Mathematics (`$…$`),
diagrams, front matter, heading attributes and definition lists are not GFM and
are shown as ordinary Markdown text.

## Correctness and limits

UTF-8 and BOM UTF-16 LE/BE decode with exact source-byte anchors, including
malformed units and CR/LF/CRLF normalization. Unsafe controls become visible
characters, whether they occur in the source or come from numeric character
references such as `&#27;`: C0 controls other than tab/newline become control
pictures (`␛`, `␍`), DEL `␡`, and C1 controls and the explicit bidirectional
embedding/override/isolate controls (U+202A–U+202E, U+2066–U+2069) U+FFFD, so
neither terminal escapes nor reordered ("Trojan Source") text reach displayed
or copied text. Implicit direction marks (LRM, RLM, ALM) remain for RTL prose.
Offsets are checked u64 values. Removed Markdown markers mean a
displayed boundary can have more than one source interpretation; the model
retains one actual boundary, never an interpolated offset. Entity
normalization exposes exact event endpoints where interior boundaries cannot
be established; a code span maps each displayed scalar exactly, including line
endings it displays as spaces. Copy uses displayed text, not source bytes
including markers. Uncached seeks look behind by four bytes after UTF-16 word
alignment, then select actual decoded boundaries. Semantic pages retain
complete paragraphs and tables around the requested anchor when they fit the
byte/block budgets and the public anchor/span/link/item wire budgets; a page
stops before a unit that would exceed them, so ordinary prose keeps its styles,
links and table geometry. The host places the requested source position within
that stable layout. A unit the read edge cuts is never presented as complete:
anchors inside it get a bounded fragment, and a later read parses it whole.
Oversized blocks use bounded scalar-safe fragments. Text-mode search preserves
visible Markdown markers, just as the Text-mode viewport does.

Viewport reconstruction starts at a proven complete top-level block boundary
(a checkpoint) and rescans at most 32 KiB before its anchor. Checkpoints come
from the rendering parser traversal, at least 1 KiB apart per read, so the
same context is not parsed a second time just to collect them. A session keeps
at most 256: when full it drops the checkpoint whose removal leaves the
smallest gap, weighted by distance from the latest viewport anchor, and always
keeps the beginning and the furthest one. Coverage stays dense where the user
reads and replayable behind them: after a 10 MiB forward read every gap within
the last MiB stays below the 32 KiB replay distance, and documents up to a few
hundred KiB stay replayable throughout. A search changes these checkpoints
only when it finds a match in a parsed read: that read's proven boundaries are
kept, so the page the host moves to the match shows Markdown. A read keeps the
checkpoint decision made when it was planned.
Each session retains an LRU of up to 16 cropped semantic pages, with a 1 MiB
retained-allocation budget. Revisiting a cached source anchor, direction and
viewport budget needs no content read, decode or Markdown parse. Cache identity
is the opened session/revision; close/reopen drops it, and cancellation still
suppresses cached replies. A further single parsed context, bounded to 1 MiB,
reuses already-read data for nearby anchors with different directions/budgets.
Replacing that context evicts it; there is no whole-file preload or file-size
limit. Ordinary Markdown source line endings become spaces; explicit hard
breaks remain displayed newlines. Known fence/quote context therefore survives
nearby random or sequential viewports.

A viewport more than 32 KiB past every retained checkpoint, after a jump with
Find, Ctrl+End or the scrollbar, first catches up: when the latest checkpoint
before it is at most 4 MiB away, it reads forward from that checkpoint one
64 KiB read at a time, parsing each read once and keeping its proven boundaries
as sequential scrolling would, until a checkpoint lies within 32 KiB of the
anchor, and then renders Markdown as usual. A jump across a 1.3 MB document
reads it about once; a superseded jump keeps the checkpoints it proved for the
next one. Pages further than 4 MiB from every checkpoint, and pages whose
catch-up meets a region without a provable boundary (below), use a plain
paragraph fallback that shows the source text with its markers; a checkpoint
whose catch-up proved nothing is not read from again in that session.
A parse proves a top-level boundary only when the line after the unit is
complete too, so a read that ends inside the next line's indentation proves
none there. A top-level fenced block, GFM table or HTML block of CommonMark
types 6 and 7 that is longer than one read cannot prove its end inside a
parse. Plain reads that continue contiguously from where the parse stopped
find that end (the closing fence, or the first blank line after the table or
HTML block) and prove the checkpoint after it, so sequential scrolling and
search continue semantically after long fenced logs, generated tables and HTML
dumps, and a catch-up crosses them the same way. A table line before that blank
line that could start another block (a heading, quote, list item, fence, rule or
HTML, after any indentation) ends the search without a checkpoint. A later
item of a top-level list proves a boundary at the start of its line, so a list
longer than a read keeps checkpoints inside it; an ordered item does only when
its source number is the number it is shown with, so a lazily numbered list
(`1.` on every item) is never renumbered from a later item. Any other single
top-level block longer than a 64 KiB read (a long block quote, list item or
lazily numbered list, an HTML block of types 1-5, or a table interrupted that
way) ends checkpoint discovery: pages more than 32 KiB past
the last checkpoint before that block show source text with literal markers
for the rest of the session. A block directly followed by a line longer than
the rest of its read, such as a 40 KiB paragraph followed by a 30 KiB
single-line list item, can end checkpoint discovery the same way, because a
read that ends inside that line does not prove the boundary between the two.
If invalid/control text expands beyond the decoded context budget, viewport
and search reuse a nearby fragment of the same bounded read and discard the
unproven parser context rather than skipping the requested content.

At most 64 KiB is read/decoded per read step. Emitted displayed text is at most
the caller's budget, capped at 64 KiB, and the public block/anchor/wire budgets.
Scalar and plain fallback pages retain an 8 KiB text cap. Requested lines bound demand around
the source anchor; completing an enclosing paragraph/table may add context.
Paragraphs, headings, list items, rules and table rows each count as a displayed
line even when their text has no literal newline.
No unit has a parser-event or nesting budget of its own: a long list, deeply
nested quotes and lists, and a wide table keep their formatting, and a unit is
always built whole, in time linear in its parser events and decoded text. A
parse starts no further unit after 262,144 events, four per byte of a full
read. Text makes at most about two events a byte (a table row of empty cells),
but GFM pads each table row shorter than its header with empty cells, so
one-cell rows under a 64-column header make about 65 events a byte. The parser
pads at most 262,144 cells a table, so a parse builds fewer than a million
events. The units after the cap are shown as one literal block while their
complete boundaries are still recorded, so later reads from those boundaries
render them semantically.
Complete tables that fit the bounded parsed context keep every row
for stable column widths. Tables exceeding the caller/read or exact-anchor/wire budgets use bounded
wrapped row text without partial table geometry. The same readable fallback applies to
distant uncached seeks. Older hosts ignore the optional table/strikethrough metadata and
show the row text without rich decoration.
Adjacent text with one style shares one span, which keeps dense code within
the span budget. Only a single unit too dense for the public wire budgets first
discards optional styles and link metadata, preserving displayed text and exact
anchors so its visible content and search remain consistent; if it still does
not fit, it becomes the 8 KiB fragment, cropped from the decorated unit so the
fragment keeps the decoration that fits.
Only bounded input is handed to the upstream parser, whose individual parser
step has no cancellation API. Constructing the parser runs pulldown-cmark's
complete block pass over the bounded window, which cannot be cancelled.
Cancellation is otherwise polled every 256 parser events, every 1,024 decoded
scalars, every 4,096 searched scalars and between SDK asynchronous reads; each
poll may call the host. Budgets are per plugin instance, and the host creates
one instance per viewer: at most four requests decode, parse or match at once
(a request waiting for a content read holds no work slot, except a search,
which holds one slot from its start to its end so that it never fails between
reads; at most three searches run at once, leaving one slot to viewports; a
cancelled request's slot is reclaimed when new work needs it; the SDK bounds
pending reads), and at most 16 sessions. Each session's page LRU and parsed
context retain at most 1 MiB each, in addition to one request's 64 KiB read,
its per-scalar decoded anchors (16 bytes each), parser/event scratch and the
SDK's bounded queues. Open reads only the first four bytes, to detect a BOM.

Search parses each 64 KiB read once and matches the displayed text of every
top-level unit proven complete in it, then continues at the last proven
boundary, so each source byte is read and parsed about once (1.01× of a 3.8 MB
file measured). It keeps those boundaries privately and changes the
viewport's checkpoints only with the read of a match it finds. Without a proven boundary within 32 KiB it matches
decoded source text, as the plain viewport fallback displays it. Blocks are
joined by a line break, also across reads, so a match never joins the end of
one paragraph to the start of the next. Streaming KMP retains only a
query-sized window; matches can cross reads. Insensitive search compares
Unicode lowercase expansions (not locale collation or full case folding).
Backward search scans windows forward from viewport checkpoints, nearest first:
each window starts at the latest checkpoint at least 48 KiB before its end and
ends where the previous one began plus the query's length in displayed scalars,
and the first window whose latest match before the anchor lies wholly after its
start ends the search. A repeated "find previous" in a region the viewport has
visited therefore costs about one read; without a checkpoint before the anchor
the window starts at the beginning, and latency is proportional to the preceding
content. Backward search adds no checkpoints. It is cancellable and has no
whole-file size cap. Progress is at most four times a second. Close drops plugin state; the host owns closing the content lease.
Requests and Close of another envelope generation of a session ID are stale:
they are rejected, and a stale Close leaves the live session open.

## Independent build, CI and installation

This directory is its own Cargo workspace and lockfile. Export it without
application sources, install Rust 1.99.0 or newer, and supply the public
SDK 0.2.4 bundle’s `.cargo/config.toml` plus its local registry directory.
`prepare-sdk` writes a dependency config under BuildRoot, retaining the SDK
registry and using the normal Cargo cache for plugin-specific dependencies.
Populate that cache with `cargo fetch --locked --config GENERATED_CONFIG`
before the offline commands when necessary.

Windows PowerShell:

```powershell
./scripts/ci.ps1 -SdkConfig <sdk>/.cargo/config.toml -BuildRoot <folder>/_build
./scripts/build.ps1 -SdkConfig <sdk>/.cargo/config.toml -BuildRoot <folder>/_build -OutputDirectory <install>/viewers/markdown
```

Linux (Python 3.11+ is used only to read the public SDK config):

```sh
bash scripts/ci.sh <sdk>/.cargo/config.toml <folder>/_build
bash scripts/build.sh <sdk>/.cargo/config.toml <folder>/_build <install>/viewers/markdown
```

CI runs formatting, all tests, strict Clippy and native release packaging.
Build scripts write the actual native target and library filename. Installation
touches only this package directory; deleting it removes Markdown routing at
host startup. Tests include the public ABI, delayed/cancelled and short reads,
huge offsets, malformed encodings, hostile content, exact Unicode/entity maps,
cross-page search and Markdown fence context. Scroll regressions cover mixed
headings, fenced code, lists and tables in both directions, identical revisited
slices, no source rereads on cache hits, LRU eviction, changed viewport budgets,
cancellation and new revisions after close/reopen. Further regressions cover
the host's production page budget, paging Text mode to EOF, scrolling back
through a read document, searches that leave viewport context intact, bytes
read and host cancellation polls per byte searched, long tables and long
fenced logs between ordinary sections, units past a parse's event cap, ordered lists, controls from character
references, stale generations, superseded requests waiting for reads, jumps
far into a document (catch-up, a found match, a dead end), lists longer than a
read (bullet, numbered and lazily numbered), units of many parser events, deep
nesting, wide tables, HTML blocks (malformed tables, indentation and character
references included), autolinks and HTML lines in linear time, and every
CommonMark and GFM construct with spec examples.
Heap-metered test binaries serialize their tests through the meter's lock.

## Dependencies and license

`pulldown-cmark = 0.13.6` is pinned, with all default features disabled: no HTML
output feature or CLI dependency is linked. The reviewed upstream README and
`Parser::into_offset_iter` source describe its pull event/source-range model.
Only those events are transformed into the public semantic API; no parser or
renderer implementation is imported from the host or another plugin.

The plugin's own code is under its GPL-3.0-or-later [LICENSE](LICENSE). Third-party versions and
license copies are in [THIRD-PARTY.md](THIRD-PARTY.md) and `notices/`.
