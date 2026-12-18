# Viewer protocol reference

The baseline schemas describe public plugin API 0.1.0; API/SDK 0.2.0 adds the
optional Source preparation extension. SDK 0.2.1 changes no message or schema; it only
removes the SDK's per-library instance count limit. API 0.2.1 and SDKs 0.2.2 through 0.2.4
change no message or schema either. The C ABI remains 1.0. Source definitions are
[messages.rs](../../api/midnight-plugin-api/src/messages.rs),
[viewer.rs](../../api/midnight-plugin-api/src/viewer.rs) and
[document.rs](../../api/midnight-plugin-api/src/document.rs). See
[ABI and lifecycle](abi-and-lifecycle.md) for ownership and scheduling.

## Envelope and CBOR

An ABI `Request` carries `id`, `session`, `generation`, `kind`, zero `flags`,
borrowed CBOR `payload` and optional host-owned raw `content`. An `Event` echoes
`request_id`, `session`, `generation`, `kind`, zero `flags`, and separately owned
payload/content buffers. Identity is in the envelope, not repeated in every CBOR
model. Source revisions are additional content identities, not generations.

Call `api::codec::{encode, decode}` for typed models. Decoding first validates the
entire wire envelope without allocating model collections, then decodes and
validates the model. Encoding validates the model, writes through a bounded writer
and validates the resulting wire representation too.

Version 1 uses definite CBOR maps with unsigned numeric field tags in strictly
increasing order. Duplicate/unsorted keys, indefinite containers, CBOR tags,
floats, unsupported simple values, malformed UTF-8 and trailing bytes are rejected.
Integers, strings, byte strings, booleans, null and definite arrays/maps are
supported by the bounded wire grammar. Unknown optional fields may be skipped
only after the same complete validation. An unknown field still consumes byte,
item and depth budget. All strings in the schemas are UTF-8; source bytes need
not be UTF-8.

The tables list `tag: field` in wire order. `?u64` denotes `Option<u64>`; use the
shared codec's encoding rather than inventing a different representation for
missing optional values.

## Requests and host services

| ABI kind | Payload | Fields |
| --- | --- | --- |
| `REQUEST_OPEN` (1) | `Open` | `0: reader u64`, `1: length ?u64`, `2: revision u64`, `3: mode u16`, `4: display_name String` |
| `REQUEST_VIEWPORT` (2) | `Viewport` | `0: source_anchor u64`, `1: backwards bool`, `2: max_bytes u32`, `3: max_lines u32` |
| `REQUEST_SEARCH` (3) | `Search` | `0: query String`, `1: source_anchor u64`, `2: backwards bool`, `3: case_sensitive bool` |
| `REQUEST_CLOSE` (4) | No typed close model | Empty payload is allowed; session/generation are in the envelope |
| `REQUEST_SERVICE_REPLY` (5) | `ReadReply` | `0: revision u64`, `1: offset u64`, `2: bytes u32`, `3: eof bool`, `4: status u32` |
| `REQUEST_LOCATE` (6) | `Locate` | Optional source coordinates; `0: source_anchor u64`; may complete without a position |
| `REQUEST_PREPARE_SOURCE` (7) | `PrepareSource` | Optional 0.2: `0: revision u64`, `1: viewport Viewport`, `2: max_scan_bytes u32` |
| `SERVICE_READ_AT` (1001) | `ReadAt` | `0: reader u64`, `1: revision u64`, `2: offset u64`, `3: length u32` |
| `SERVICE_CLOSE_READER` (1002) | `CloseReader` | `0: reader u64` |

Reader IDs are nonzero opaque host handles. An unknown length is distinct from
zero. The current local broker supplies a known length and one reader per
instance; plugins must preserve the general schema's optional length semantics.
`display_name` is display-only and does not authorize OS access.

The host captures the focused file's content identity when the viewer opens.
Space/Backspace navigation to another file of the order uses an identity prefetched
for it only while revalidation shows that file unchanged, and captures the file
otherwise, so each session starts from the file's current content. `Open.revision`
then stays fixed: reads after the source changes fail instead of mixing revisions.
A mode change keeps the displayed file's identity, as does Space/Backspace
in a single-file order. In a viewer opened from Find, navigating to another file
always checks the live search generation and captured revision and opens the file
on demand. This applies to return visits too.

`ReadAt.length` is nonzero and bounded; `offset + length` must not overflow `u64`.
Successful `ReadReply.bytes` must equal the separate raw buffer's length and be
no greater than the requested length. Its revision and offset must match the
request. A short read is not EOF unless `eof` is true. A nonzero status requires
`bytes = 0` and `eof = false`. Handle read errors before decoding bytes.

The SDK intercepts service replies; they do not reach `Viewer::handle` as user
requests. `Context::read` is the public Rust read helper. `CloseReader` and its ABI
service kind exist, but the SDK currently exposes no `Context::close_reader`
method. Normal viewer plugins leave reader closure to host session teardown.
The raw host service closes its one reader and replies using `ReadReply`; it is
not a filesystem-provider API.

Viewport anchors are source-byte positions. `backwards` requests content before
the anchor; a decoder must choose valid decoding boundaries, not arbitrary UTF-8
indexes. Respect byte/line bounds and retain only bounded checkpoints. Search
semantics belong to the plugin, so document case matching, encoding and backward
search behavior; do not claim full Unicode case folding from a lowercase-only
implementation. Read and search progress must remain cancellable.

Text/code viewport work is demand-driven. The basic, source and Markdown plugins
read only bounded visible windows plus decoding/parser context; first view and
random seeks do not authorize scanning an unindexed prefix or allocating a
whole-file buffer/map. Explicit search can traverse the source in cancellable
bounded chunks, and so can an explicit whole-file Copy: the host reads the document from
its start in forward Viewport requests of the largest size (256 KiB, 4096 lines), one at
a time and cancellable, and joins their text at exact anchors
([whole-file selection](viewer-presentation.md#whole-file-selection-and-copy)).
Optional [Locate](../../api/source-position.md) may complete without
a coordinate when its bounded work budget is exhausted; hosts retain this absence
for the current page rather than repeatedly requesting it or permanently disabling
coordinates for later pages. Evidence: [large text viewers record](../verification/2026-11-10-large-text-viewers.md).

## Events

| ABI kind | Payload | Fields / interpretation |
| --- | --- | --- |
| `EVENT_OPENED` (1) | `Opened` | `0: mode u16`, `1: length ?u64`, `2: initial_anchor u64`, `3: estimated_lines ?u64` |
| `EVENT_TEXT_PAGE` (2) | `TextPage` | Text or Source mode; schema below |
| `EVENT_BINARY_PAGE` (3) | `BinaryPage` | Binary mode; raw bytes in `Event.content` |
| `EVENT_DOCUMENT_PAGE` (4) | `DocumentPage` | Document mode; semantic blocks |
| `EVENT_SEARCH_MATCH` (5) | `SearchMatch` | `0: source SourceRange`, `1: preview String`; source length is nonzero |
| `EVENT_PROGRESS` (6) | `Progress` | `0: completed u64`, `1: total ?u64`, `2: phase u16`; completed cannot exceed known total |
| `EVENT_TEXT_POSITION` (7) | `TextPosition` | Optional exact source coordinates; see [source positions](../../api/source-position.md) |
| `EVENT_SOURCE_PREPARED` (8) | `SourcePrepared` | Optional 0.2: `0: revision u64`, `1: frontier u64`, `2: ready bool` |
| `EVENT_COMPLETED` (100) | Empty | Successful terminal for this request |
| `EVENT_CANCELLED` (101) | Empty | Cancelled terminal for this request |
| `EVENT_FAILED` (102) | `Failure` | `0: code u32`, `1: message String`; failed terminal |
| `EVENT_QUIESCENT` (103) | Reserved lifecycle notification | Current SDK/host use `destroy`/`NOT_QUIESCENT`, not this notification |

`Opened.mode` must equal the requested mode; its known length must agree with the
captured content and initial anchor must fit a known length. A page revision must
equal the opened revision and every source range must fit the captured file.
Only Binary pages carry nonempty raw content. Opened, pages, search matches and
progress are nonterminal; each accepted request also needs a terminal. Current
host dispatch ignores unknown event kinds after safely releasing their buffers;
that does not negotiate support for a new output model.

## Optional Source preparation (0.2 source contract)

Source preparation is part of the viewer API/SDK 0.2. The bundle preserves the original
bytes of the 0.1 packages, API 0.2.0 and SDKs 0.2.0 through 0.2.3. The Basic,
Markdown and Source plugins and the conformance fixture pin SDK `=0.2.4` (with API
0.2.1). The C and Rust layouts of ABI 1.0 (sizes, alignments and offsets)
agree.

Prepare uses the request/session/generation identity, zero flags and
empty raw content after Open in Source mode. It binds the captured revision and
**full** ordinary Viewport. Its model validates that Viewport and requires
`max_scan_bytes` from 1 through 262144 inclusive. The session owner checks revision,
anchor/frontier against a known captured length, preserving unknown-length semantics.

A successful accepted request emits exactly one SourcePrepared then Completed.
The result is provisional until matching Completed; failure/cancellation cannot
authorize refresh even if a result arrived. Missing/duplicate/misidentified results,
pages or raw content are protocol violations. `ready=true` promises exact
lexer/decoder state for the matching next ordinary Viewport within its foreground
bounds; frontier is decoded walk progress, not retained coverage or readiness.
`PROGRESS_SOURCE_SYNTAX = 2` is advisory and never authorizes refresh.

The host and plugin reserve the exact target resume until it is consumed, superseded
or closed, and keep preparation separate from bounded foreground reads. Only
UNSUPPORTED disables optional preparation; QueueFull remains retryable. Older hosts drop
unknown events, which does not negotiate support for the transaction.

## Modes and semantic models

| Mode | Numeric value | Manifest mode | Required model |
| --- | --- | --- | --- |
| Text | 1 | `text` | `text-page.v1` |
| Source | 2 | `source` | `text-page.v1` |
| Binary | 3 | `binary` | `binary-page.v1` |
| Document | 4 | `document` | `document-blocks.v1` |

The host supplies theme colors/fonts, layout, wrapping, glyph rendering, focus,
selection and clipboard behavior. Plugins supply plain text plus semantic styles
or document blocks. There are no plugin-provided pixels, shell commands, scripts,
web views, network-loaded fonts or executable markup in these models. Copy uses
displayed decoded text; Binary copy is handled as binary presentation by the host.

### Text and Source

`TextPage` fields are `0: revision u64`, `1: source SourceRange`, `2: text String`,
`3: spans Vec<Span>`, `4: anchors Vec<Anchor>`, `5: has_before bool`,
`6: has_after bool`, `7: partial_line bool`.

`SourceRange` is `0: offset u64`, `1: length u64`; its exclusive end is computed
with checked addition. `Span` is `0: start u32`, `1: end u32`, `2: role u16`,
`3: flags u8`. Spans are nonempty, ordered, disjoint and inside valid UTF-8
boundaries in `text`. Flags are bit 0 bold, bit 1 italic, bit 2 underline; all
other bits are invalid for this model version. `partial_line` records that a
large logical line continues outside the fragment. Before/after flags describe
whether more content exists outside this page, not an array of loaded pages.

Published style roles are:

| Value | Constant | Meaning |
| --- | --- | --- |
| 0 | `STYLE_PLAIN` | Plain text |
| 1 | `STYLE_KEYWORD` | Language keyword |
| 2 | `STYLE_STRING` | String literal |
| 3 | `STYLE_COMMENT` | Comment |
| 4 | `STYLE_NUMBER` | Number |
| 5 | `STYLE_TYPE` | Type |
| 6 | `STYLE_FUNCTION` | Function |
| 7 | `STYLE_OPERATOR` | Operator |
| 8 | `STYLE_HEADING` | Heading |
| 9 | `STYLE_LINK` | Link text |
| 10 | `STYLE_CODE` | Code |
| 11 | `STYLE_INVALID` | Visible invalid source representation |

Role numbers are semantic labels, not palette indexes. The validator does not
reject unknown role numbers, but that is not a guarantee of a distinct renderer
style. Use the published roles for portable output and let the host choose its
theme. Source viewers must also provide accurate text when styling is omitted
or exhausted by a budget.

### Source mappings

`Anchor` is `0: text_offset u32`, `1: source_offset u64`. Every text page has first
and last anchors mapping text offset 0 to `source.offset`, and `text.len()` to
the source range's exclusive end. Empty text/range uses a single endpoint anchor.
Text offsets strictly increase and are UTF-8 character boundaries; source offsets
are nondecreasing and remain within the source range.

Only listed anchors are exact. Never interpolate an unlisted boundary, even when
source and text lengths happen to agree. UTF-16 decoding, malformed byte escapes,
newline normalization, removed Markdown markers and entity expansion can all
change offsets. For example, a UTF-16 character may consume two source bytes and
three UTF-8 bytes; `text_offset + source.offset` is then incorrect. Emit an anchor
at every exact boundary you need, within the aggregate item/anchor limits.
Where a transformation cannot establish an interior mapping, retain real
endpoints and do not invent precision. Search results use exact source ranges;
screen coordinates and selection rendering stay in the host.

### Binary

`BinaryPage` fields are `0: revision u64`, `1: source SourceRange`,
`2: has_before bool`, `3: has_after bool`. Its raw content length must equal
`source.length`, at most 256 KiB. The host formats addresses/hex/character display;
the plugin sends raw bytes separately from CBOR. All source offsets remain `u64`,
including positions beyond 4 GiB.

### Document

`DocumentPage` fields are `0: revision u64`, `1: source SourceRange`,
`2: blocks Vec<Block>`, `3: has_before bool`, `4: has_after bool`.
Each `Block` has `0: kind u16`, `1: depth u8`, `2: heading_level u8`,
`3: text TextPage`, `4: links Vec<Link>`, `5: table ?TableRow`,
`6: strikethrough ?Vec<TextRange>`.

Block kinds are paragraph (1), heading (2), code (3), quote (4), rule (5), and
list item (6), exported as `BLOCK_*` constants. Depth is at most 16. Headings have
level 1 through 6; other blocks require heading level 0. Block text revisions must
equal the document revision. Their ordered source ranges cannot overlap and must
fit inside the document range; gaps for syntax markers are allowed. Every block's
text still obeys all TextPage span/anchor rules.

Table rows retain paragraph kind (1) and add optional `TableRow` metadata:
`0: cells Vec<TableCell>`, `1: header bool`. Each `TableCell` has
`0: start u32`, `1: end u32`, `2: alignment u8`. Alignment values are left (0),
center (1), and right (2), exported as `TABLE_ALIGN_*`. Cell ranges use decoded
UTF-8 byte offsets in their containing block's `TextPage.text`; they are ordered,
nonoverlapping and may be empty. Plain-text separators, normally tabs between
cells, remain outside the cell ranges. Only paragraph blocks may carry table
metadata. A row has 1 through 64 cells, and a document page has at most 4096 cells
in total. Adjacent rows with a consistent column count form a table; a header
starts a new table. The host shares column positions, wraps cell text, applies
alignment and draws borders. Narrow viewports keep readable column widths and
allow horizontal scrolling.

`TextRange` has `0: start u32`, `1: end u32`. Strikethrough ranges are nonempty,
ordered, disjoint UTF-8 boundaries in their block text, with at most 4096 ranges
per block and across the page. They may overlap ordinary style spans, so bold,
italic and code styling remain available on struck text. Strikethrough does not
use another `Span.flags` bit; bits outside the existing three remain invalid.

Both optional block fields extend `document-blocks.v1` without changing the C
ABI. Hosts that predate them skip the fields after bounded wire validation and
display the paragraph's readable text, without table geometry or strikethrough.
Plugins must therefore retain complete text and exact source anchors independently
of the optional metadata. Paging or cropping adjusts cell and decoration offsets
at valid UTF-8/source boundaries and preserves column slots, including empty
cells. A table can span bounded pages; no whole-document load is required.

Host queue accounting charges decoded vector/string capacity, including table
cell vectors and strikethrough vectors, in addition to block storage, text,
anchors, spans, links and link targets. Compact CBOR size does not replace these
retained-allocation charges. The page, wire and transport limits all apply too.

`Link` has `0: start u32`, `1: end u32`, `2: target String`. Link ranges are ordered,
nonempty, disjoint UTF-8 boundaries in their block text. Targets are bounded and
may not contain control characters. The public schema does not itself whitelist
URL schemes; plugins and any explicit host action must apply appropriate intent
and scheme policy. A link target is inert metadata and is never an automatic
launch, fetch or shell action: the host follows a link only on an explicit user
activation, through its one link policy ([links](viewer-preferences.md#links)). The
Markdown plugin limits no scheme: it passes on every target the schema can carry and
leaves what a target may do to that policy. It maps an allowlist of HTML tags onto
inert blocks and styles, keeps other HTML as literal text and shows images as
alternative text. Those are plugin behaviors, not HTML/browser facilities in the
public API.

## Limits

All byte limits are UTF-8 or raw byte counts, not character counts. The constants are
in `midnight-plugin-api` (`wire.rs`, `viewer.rs`, `document.rs`). Per-field
limits and aggregate CBOR limits apply together; a model at every individual
maximum can exceed the overall item/byte budget and fail encoding.

| Item | Limit / validation |
| --- | --- |
| CBOR payload | 1 MiB; 65,536 total values/map keys; nesting depth 16 |
| Text page | 256 KiB decoded text, 4096 spans, 16,384 anchors |
| Raw Binary page | 256 KiB, exactly its source range length |
| Read request/reply | 256 KiB; request length at least 1; checked `u64` range |
| Viewport request | `max_bytes` 1 through 256 KiB; `max_lines` 1 through 4096 |
| Search query | 1 through 4096 bytes |
| Search preview / Failure message | At most 4096 bytes each |
| Open display name | At most 256 KiB; display-only |
| Document page | At most 512 blocks |
| Document block depth / heading level | Depth at most 16; heading 1 through 6 |
| Document totals across blocks | 256 KiB text, 4096 spans, 16,384 anchors, 4096 links, 64 KiB target bytes |
| Table cells | 1 through 64 per annotated paragraph; at most 4096 across the page |
| Strikethrough ranges | At most 4096 per block and across the page; ordered, nonempty, disjoint UTF-8 ranges |
| Links per block | At most 4096, also subject to page totals |
| Individual link target | 1 through 8192 bytes; no control characters |

Wire item accounting includes array/map containers and map keys; anchors alone
can consume several items each. Use `Output` constructors or `codec::encode` to
check the combined representation and reduce page size/optional metadata when
necessary. Do not spin retrying an intrinsically oversized model as if it were
temporary queue pressure. See [transport budgets](abi-and-lifecycle.md#limits-are-separate-layers)
for SDK and host queue/lease limits, which are additional to this table.
