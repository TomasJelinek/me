# Basic, source and Markdown viewer review — 30 November 2026

A review of the three independent text viewer plugins (`plugins/midnight-viewer-basic`,
`plugins/midnight-viewer-source`, `plugins/midnight-viewer-markdown`) for panics on
untrusted content, unbounded work, protocol misuse, seek/search off-by-one errors and
encoding edge cases. It found and fixed two defects; this record gives each one's failing
scenario, its regression test and the validation that followed.

## Method

- Machine: Linux 7.0 (x86-64); toolchain 1.99.1; the `debug` profile of
  `scripts/validate.sh`.
- Source reading of each plugin's request handling, decoding, paging, search and (source
  viewer) syntax preparation, against its README and the public API's validation rules.
- Randomized probes, not kept in the tree: content built from language, Markdown and
  encoding fragments (CR, CRLF, invalid and truncated UTF-8, unpaired surrogates, C0/C1
  and bidirectional controls, UTF-8 and UTF-16 byte order marks), opened with and without
  a known length and with short reads, then random viewports, Locate, PrepareSource and
  searches. They checked that no request panicked, that pages decode under the API's
  validation with monotonic anchors on character boundaries and spans inside the text,
  that forward and backward paging of the basic viewer cover the same text, and that a
  backward search gives the same match from bounded windows (known length, or viewport
  checkpoints in the Markdown viewer) as from a scan from the start. More than 3,000
  source, 2,000 Markdown and 280 basic documents ran this way.

## Defects fixed

| Plugin | Defect | Fix | Regression test |
| --- | --- | --- | --- |
| Basic and source | A backward search missed a match that ends exactly at its anchor when the match's last unit is decided by the bytes after it: a lone CR, an invalid UTF-8 lead byte or an unpaired UTF-16 high surrogate. Each backward read ended at the anchor (or window end) without EOF, so the decoder held that last unit back, and the next window ended earlier still. For example, `\xE4` searched backwards from offset 3 of `ab\xE4cd` found nothing. | Backward reads take four bytes past the anchor or window end; only matches ending at or before it count. The basic viewer's window is four bytes shorter, so a window and its look-ahead stay one protocol read. | `backward_search_finds_a_match_whose_last_unit_ends_at_the_anchor` (basic `tests/search.rs`), `backward_search_finds_a_match_whose_last_scalar_ends_at_the_anchor` (source `tests/protocol.rs`) |
| Source | After a syntax preparation reached EOF, a second PrepareSource whose target is at that end (a forward target at the source's end with other budgets, or any target of a source holding only a byte order mark) reused the finished cursor and failed with "Syntax target could not be resolved at EOF". | A cursor that reached EOF is not reused; the next preparation starts from the nearest checkpoint. | `a_new_target_at_eof_after_a_preparation_that_reached_eof_is_prepared_again` (source `tests/preparation.rs`) |

Each regression test failed before its fix (no match was found; the second preparation
failed) and passes after it.

## Validation

`bash scripts/validate.sh --only viewer-basic,viewer-source,viewer-markdown` (each
plugin's tests under the packaged SDK and its release package), with `cargo fmt --check`
and `cargo clippy --all-targets -- -D warnings` of each workspace:

| Step | Before the fixes | After the fixes |
| --- | --- | --- |
| viewer-basic | PASS, 46 passed, 2 ignored | PASS, 47 passed, 2 ignored |
| viewer-source | PASS, 200 passed, 3 ignored | PASS, 202 passed, 3 ignored |
| viewer-markdown | PASS, 118 passed, 3 ignored | PASS, 118 passed, 3 ignored |

Formatting and Clippy reported nothing in the three workspaces.

## Not changed

- The Markdown viewer's probes found no failure, panic or search disagreement.
- A PrepareSource target beyond the content of a source of unknown length fails with
  "Syntax target could not be resolved at EOF"; the target lies past the end, so the
  failure stands.
