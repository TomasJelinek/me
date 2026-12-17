# PDF and HTML viewer review — 30 November 2026

A review of the PDF raster provider (`plugins/midnight-viewer-pdf`) and the Chromium HTML
provider (`plugins/midnight-viewer-html`) for panics on hostile documents, bounds the
documents claim but the code does not enforce, page-cache and resource bookkeeping,
request interception and offline guarantees, threading, cancellation and teardown. It
found and fixed two defects, and a third, a limit it first recorded as not changed,
was fixed afterwards; this record gives each one's failing scenario, its regression
test and the validation that followed.

## Method

- Machine: Linux 7.0 (x86-64); toolchain 1.99.1; the `debug` profile of
  `scripts/validate.sh`.
- Source reading of both providers against their READMEs, [SECURITY.md](../../SECURITY.md),
  the [web viewer API](../developer/WEB_VIEWER_API.md) and the public image-viewer and
  web-viewer APIs' validation rules; for the PDF provider also Hayro 0.9.0's page
  geometry, page-tree and glyph-cache code.
- A PDF probe, not kept in the tree: pages with content far outside the page (text and
  transforms ten billion points away, huge and tiny fonts, line widths and dash
  patterns), each rendered at scale 1, at 64 and at the smallest scale the API allows,
  at the page's corner and at the most distant origins the API accepts.
- The HTML provider's unit tests compiled with the `native-cef` feature against the
  verified Linux CEF 156.0.26 SDK, which runs the resource, navigation and admission
  tests that `validate.sh` (built without CEF) does not compile.

## Defects fixed

| Plugin | Defect | Fix | Regression test |
| --- | --- | --- | --- |
| PDF | A page whose text lies ten billion points below the page (`BT /F1 12 Tf 0 10000000000 Td (Hello) Tj ET`) overflowed Hayro's integer glyph placement (`glyph_cache.rs:76`, an overflow check the release profile keeps) and panicked at the first render at scale 1. The worker stopped without a failure reason. | A render that Hayro abandons with a panic fails the page with "The page contains content this viewer cannot draw", like other content Hayro cannot draw, and drops that render's caches; the session ends with that reason. | `text_far_off_the_page_fails_the_page_instead_of_stopping_the_worker` (`tests/render.rs`) |
| HTML | Cancelling a browser request whose host request was in flight freed its slot at once, so a waiting request was sent while the host still worked on the cancelled one. A page that drops assets while they load could keep more than the documented 32 host requests in flight, beyond the host's 64, which it refuses ("HTML resource work budget exhausted"). | A cancelled in-flight request keeps its slot until the host's reply arrives; that reply returns any capability it carries and admits the next waiting request. | `a_cancelled_request_keeps_its_in_flight_slot_until_the_host_replies` (`src/native/resources_tests.rs`); the two `canceled_resolution_releases_late_resource_without_releasing_main_authority` tests now also check the slot |
| HTML | With scripts on, a page that keeps changing its cursor or its keyboard-focused link queued one `Cursor` or `LinkHover` event per change, limited only by Chromium's own rate. While the host was not reading, the changes filled the provider's 256-entry control queue and the provider stopped; whatever the host did read went into its 64-event queue one change at a time. | In the provider's control queue (`src/output.rs`) a `Cursor` or `LinkHover` not yet written is replaced by a newer one of the same document as long as no other control was queued after it. A page that only changes these holds at most one of each, the newest value is always written, and no other control is delayed, dropped or moved past them (a `LinkActivated` still follows the hover of its target). | `cursor_and_hover_floods_keep_one_pending_change_of_each_kind`, `coalesced_changes_never_pass_another_control` and `a_change_after_the_pending_one_was_taken_queues_anew` (`src/output_tests.rs`) |

Each regression test failed before its fix (the render panicked with "attempt to add with
overflow"; the waiting request was sent as soon as the first one was cancelled; with the
previous `src/output.rs`, 10,000 cursor and hover changes set the provider's failure flag,
and the other two tests received every intermediate change, such as `b.html`, `c.html`
and `d.html` instead of `d.html` alone) and passes after it.

## Validation

`bash scripts/validate.sh --offline --only viewer-pdf,html-viewer,pdf-process-ignored`:

| Step | Before the fixes | After the fixes |
| --- | --- | --- |
| viewer-pdf | PASS, 9 passed | PASS, 10 passed |
| html-viewer (without CEF) | PASS, 73 passed, 1 ignored | PASS, 73 passed, 1 ignored |
| pdf-process-ignored | PASS, 3 passed | PASS, 3 passed |

The HTML step builds the provider without CEF, so it does not compile the changed
resource code. With `CEF_PATH` set to the verified SDK, `cargo test --all-targets` of the
HTML workspace passed 135 unit tests and 5 `policy_surface` tests (1 unit test and the
5 native browser tests are opt-in and ignored). `python3
plugins/midnight-viewer-html/tests/test_linux_package.py` passed 9 tests.
`cargo fmt -- --check` reported nothing in either workspace, and `cargo clippy
--all-targets -- -D warnings` reported nothing for the PDF workspace and for the HTML
workspace with CEF.

After the cursor and hover fix, `bash scripts/validate.sh --offline --only html-viewer`
passed (html-viewer without CEF: 76 passed, 1 ignored). With `CEF_PATH` set to the
verified SDK and the web SDK packaged by `web-viewer-api/scripts/package.py`, `cargo test
--all-targets` of the HTML workspace passed 138 unit tests and 5 `policy_surface` tests
(the same 1 unit test and 5 native browser tests ignored), `cargo fmt -- --check` and
`cargo clippy --all-targets -- -D warnings` with CEF reported nothing, and `python3
plugins/midnight-viewer-html/tests/test_linux_package.py` passed 9 tests.

## Not changed

- The PDF probe found no other panic: transforms, rectangles, line widths and dash
  patterns far outside the page, and the most distant viewport origins and smallest
  scales, rendered within milliseconds. Hayro's page tree visits each object once, and
  page sizes from infinite or reversed boxes are rejected or normalized before metadata.
- Without CEF (`--no-default-features`), Clippy reports code that only the native
  provider uses (`DocumentPolicy::document_folders`, `Surface`'s view-paint and damage
  patching) as dead. That configuration is only tested, not linted, and is unchanged.
- The host's own 64-event queue (`put` in `crates/midnight-web-viewer-host/src/session.rs`)
  coalesced only `State`, so a host reading faster than its consumer drained queued each
  cursor or hover change it read. Fixed afterwards in the host: within the run of
  `Cursor` and `LinkHover` events at the end of its queue, a newer one replaces the
  queued one of its kind and is queued last, so the queue keeps the browser's order,
  holds at most one of each and never moves a change past another event
  (`cursor_and_hover_floods_keep_the_newest_of_each_in_order` in `session.rs`; the link
  routing test's event list no longer sends two hovers in a row). No event rates were
  measured.
