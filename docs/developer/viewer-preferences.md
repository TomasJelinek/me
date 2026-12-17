# Viewer preferences

Viewer choices are application-owned settings. They do not change the independent
plugin API, grant plugins settings-file access or store document contents. The
host captures `Arc<ViewerPreferences>` in `ViewerLaunch` before opening a source.

## Plugin catalogs in Options

Options → Plugins has Viewers, Filesystems, Archives and Thumbnailers tabs. The Filesystems and Archives tabs are read-only catalogs (Archives also opens Archive associations); the Thumbnailers tab edits each thumbnailer's extensions.
Viewer enablement, extension overrides and priority keep stable plugin IDs and
their restart and application-settings semantics. Short names and functional
descriptions are presentation metadata; they do not redirect routing or migrate
saved IDs. The source viewer's description identifies its supported lexical
profiles rather than placing resource-limit wording in its title.

The Extensions editor is a single-line field. Long lists scroll horizontally
with the caret, so Home/End and arrow keys reach either end without clipped
wrapped lines. Spaces, commas and semicolons remain supported separators;
multiline clipboard input becomes space-separated text. Validation, Reset,
preview, OK and Cancel keep their transaction semantics. Options starts at 840×660
logical pixels, grows with larger fonts (at least 28 by 23 font sizes) and stays within the
window, 12 pixels from each edge (`main.slint`); users can still resize it. Evidence:
[layout record](../verification/2026-11-11-options-extension-layout.md).

The internal `Command::ListViewerPlugins` requests all three catalogs
through one bounded backend worker. It publishes independent
`Event::ViewerPluginsListed`, `Event::FilesystemPluginsListed` and
`Event::ThumbnailerPluginsListed` results. These are application catalog events,
not new plugin ABI messages or filesystem capabilities. One catalog's error does
not discard another catalog's successful rows; Refresh stays pending until all
three replies, including errors. Repeated Refresh is coalesced while pending.

`FilesystemPluginsListed` contains metadata discovered by the native/network and
archive filesystem hosts. Installed means a trusted compatible manifest and
regular artifact presence were checked. The catalog never loads a library,
creates a provider, launches a worker, activates a share or infers a running state.
Its overview has no filesystem enable/disable, priority, extension-edit or runtime
reload control. Archive decoder settings are on the Archives page.
Filesystem selection displays details without saving viewer preferences or
granting any operation authority from the displayed ID or location.

`ThumbnailerPluginsListed` carries provider ID, readable name, decoder version,
supported extensions, video capability, helper path and installation status. It
reuses thumbnail service discovery and its path-trust rules, without decoding
media, launching helpers or touching the cache. An absent directory is empty;
a malformed or untrusted installation reports an error and clears stale rows.
Selection survives reordering by provider ID. Global preview enablement, network
access, thumbnail size and cache controls remain on Previews. Per-provider
checkboxes, extension overrides and runtime reload are not exposed by this catalog.

## Viewer window choices

| Choice | Default | Storage |
| --- | --- | --- |
| Text wrapping | Off | Boolean |
| Source line numbers | On | Boolean |
| Search case sensitivity | Off | Boolean; query text is not stored (the session's last search lives in memory only, [viewer presentation](viewer-presentation.md#find)) |
| Text/source font | Monospace, 14 logical pixels | Separate family and size per mode |
| Text comparator font | Consolas if installed; otherwise system monospace | Independent installed fixed-pitch family |
| Markdown font | Sans-serif, 16 logical pixels | Family and size |
| Markdown presentation | GitHub | GitHub, Compact or Comfortable |
| Markdown full width | Off (the preset's reading column) | Boolean, one choice for every preset; written only when on (settings schema 48) |
| Image and PDF zoom | Fit on each new source | Existing profiles can contain separate image and PDF zoom values. Each file opens fitted to its window. |

Manual scale uses integer basis points: 10,000 means 100%, with 0.01% stored
precision. Font sizes are 8–48 logical pixels; family names are nonempty Unicode
strings, at most 256 UTF-8 bytes and without control characters. These are settings
resource bounds, not native filename/path limits. Invalid values fail atomically.

Opening or cycling to an image or PDF starts it in Fit. The settings schema
continues to accept saved zoom values from earlier sessions. Zoom commands apply
to the current file and the first zoom step starts from its displayed scale.

PDF Fit enlarges small pages and shrinks large pages to the viewport, with a
maximum scale of 64× and a bounded raster size. Raster-image Fit keeps
its no-upscale policy. The document Fit policy survives page changes and resizing.

Changing PDF pages retains the current manual zoom or actual-pixels mode in both
directions, including pages with different dimensions. The backend preserves the
runtime scale directly, without rounding it through the persisted basis points.
Fit remains a mode and recomputes its scale for the new page. Page navigation
starts at the new page's top; dimensions smaller than the viewport are centered.
It does not change the saved zoom preference. This policy belongs to the viewer
backend; the independent PDF plugin renders the supplied page and viewport.

## Failure notices

A viewer failure that carries diagnostic details shows a notice in the page's place,
laid out like the HTML viewer's sandbox notice: the message and one Copy details button
with the notice dialog's caption, copy icon and hint ("Copy the complete message and
diagnostic report to the clipboard."), and no shortcut. Copy details copies the
message, a blank line and the details, unchanged, through the viewer's copy, which
sends the engine's clipboard command. The status line keeps showing the message, and a
failure without details stays on the status line only. The details never quote file
content or name a path the message does not show. Office refusals are the only
failures with details so far (`ViewerSandboxNotice::details`, see
[refusals](#office-packages-what-opens-and-what-is-refused)); other viewers leave them
empty.

The notice never takes the focus, so the viewer's keys keep working while the content
has it: Tab from the content reaches Copy details, and Return or Space activates it.
Copy details keeps its row at the bottom of the notice; a message too long for the
space above it scrolls, and the insets shrink first, so the button stays whole at the
viewer's minimum size and with the largest UI font. Another document removes the
notice.

## Links

Markdown and HTML documents follow their links; one host policy decides what every
link does (`midnight_core::classify_link`, `viewer_links.rs`), and nothing navigates
by itself.

- **Activation is explicit.** A press and release on the same link without a drag
  follows it; a drag still selects text. While the pointer is on a link the cursor is
  a pointer and the status line says where it really leads ("Link to" and the target's
  full path, "Link to https://example.com/", or why it is not followed).
  In Markdown, Tab and Shift+Tab move a focus ring through the shown page's links
  (from the first one in view), Enter follows the focused one, and from the last link
  Tab moves on to the window's controls. HTML pages keep Tab and Enter: Chromium moves
  its own focus, and a followed link is handed to the same policy.
- **`#fragment`** scrolls to the heading with that GitHub slug (lowercase, punctuation
  removed, spaces as hyphens, repeats numbered `-1`, `-2` in document order); `#` is the
  top. A heading beyond the loaded page is found by reading the document's pages from
  the start, at most 256 pages, cancelled by any other action, with its progress on the
  status line after about 300 ms (`SCAN_PAGES`, `SCAN_PROGRESS` in the viewer engine's
  `worker_links.rs`). In HTML, fragments stay inside Chromium.
- **A relative path or a `file:` URL without a host** resolves against the document's
  folder and is percent-decoded. A file a viewer shows (by its plugin or provider, or
  as text when no viewer claims its name and its first 4 KiB hold no NUL, `SNIFF_BYTES`)
  opens in the
  same window. A folder opens, and any other file (a program, for example) is shown
  with the cursor on it, in the active panel; nothing is ever opened by its program.
  The worker looks at targets on one thread per window, one after another: a link
  followed while a look runs (on a share that does not answer, say) waits for it,
  replacing any follow that waited before, and only the newest answer is followed.
- **`http`, `https` and `mailto`** open with the system's default handler through the
  desktop service, and the status line says "Opened in your browser: …" or why not.
  The address is handed over as plain ASCII, percent-encoded, and a mail link's
  `attach…` fields are removed. The viewer stays offline.
- **Anything else is refused**, naming the scheme ("Links to javascript: addresses
  are not followed."), and so are file URLs with a host, network shares, device names
  and file streams.
- **Back and Forward** (Alt+Shift+Left and Alt+Shift+Right, or the mouse's Back and
  Forward buttons) go through the documents opened from links in this window, up to 64
  each way (`HISTORY`), at the place each was left; with nothing in that direction they
  do nothing. The HTML row also has Back and Forward buttons, and over an HTML page
  Alt+Left and Alt+Right go Back and Forward while there is a document in that
  direction ([small browser](WEB_VIEWER_API.md#the-small-browser-application)). Known
  limit: an HTML document opened this way starts at its top; neither its place nor a
  link's `#fragment` is applied to it. Otherwise Alt+Left and Alt+Right (and Space and
  Backspace) keep cycling files; a document opened from a link is the only file they
  cycle until Back returns to the previous order.
- **Inside an archive**, fragments and external links work, and a file a viewer shows
  in the document's folder or below opens in the same window. Links above the
  document's folder, to folders, or to files no viewer shows only say so on the status
  line; following them needs the archive's address in the viewer launch (VIEW-07 in the
  [backlog](../implementation-backlog.md)).

## PDF layouts

Use **Paged** to view one PDF page at a time, with the previous/next page buttons
or **Ctrl+PageUp / Ctrl+PageDown**. Use **Continuous** to scroll through a sequence
of pages. **Fit**, **1:1** and the zoom controls remain beside the layout buttons.
The backend renders retained tiles at the exact zoom and the view scrolls over them
([viewer scrolling](viewer-scrolling.md#documents-pdf)).

The layout chosen last is a viewer preference, application-wide
(`ViewerPreferences::document_layout`, `ViewerPreferenceChange::DocumentLayout`). A
click on Paged or Continuous saves it at once, like every viewer preference, before
the shown document has switched; the next PDF opens in it, in Fit at the top of its
first page, also after a restart. Settings files store it from schema 36 (written only
for Continuous; see [settings files](../settings-files.md)), and settings export and
import carry it. A settings change does not re-lay out the shown document: the
layout buttons own it. The Options dialog has no viewer presentation page (fonts,
Markdown preset, zoom and layout are all chosen in the viewer), so the layout is not
shown there either.

The zoom percentage is also a field for a typed value: see
[keyboard shortcuts](../keyboard-shortcuts.md) (Ctrl+Y). A typed zoom is one zoom
command anchored at the view's centre and saved like the zoom buttons' commands. The
user's decimal separator comes from the application's number format
(`ViewerWindows::set_number_locale`), for the typed value and for the shown percentage
alike: the footer and the HTML row show the number the field opens with
(`zoom_entry::format`, one decimal for images and documents, none for HTML), set together
with the zoom (`show_zoom`), never Slint's own float formatting
(`zoom_entry_ui_tests::the_shown_zoom_uses_the_users_decimal_separator`). The number
format is read when the zoom changes; the application loads it once at startup.

## Preference updates

`ViewerPreferenceChange` describes one changed field. The viewer service accepts
and validates the small configuration update independently of rendering and file
I/O. The window invokes the application's preference listener immediately after
acceptance, so an immediate Escape does not depend on another rendered frame to
save that change. Programmatic restoration does not invoke this listener.
Wrapping changes only through `ViewerPreferenceChange::Wrap`, so the displayed
state cannot diverge from the saved choice; `ViewerInput` has no wrap input.
Accepted changes wake the viewer's backend worker, which reflows the displayed
page without rereading the file.

The presenter merges each patch into the latest application settings, preserving
unrelated changes from other viewer windows. During the initial settings read,
at most one patch per field is retained; those patches merge into the loaded
configuration rather than replacing unedited values with defaults. Persistence
uses the backend settings command, coalescing and atomic file publication. Queue
rejection keeps the latest unsaved values for the save retry and shutdown flush. A failed initial read never authorizes overwriting the old file.

Startup reveals the main window after 10 seconds without a settings answer
(`startup::DEADLINE` in `midnight-explorer`), so a
viewer can be opened before the read arrives; it starts with the defaults plus its
own edits. When the read arrives, the explorer restores the loaded choices, merged
with those edits, into every open viewer window, so conflicting edits made in
different windows before the read converge to the last one. Each open image and PDF
retains its own live zoom during restoration. Restoration saves nothing and reports
no edit. Open comparators likewise adopt the loaded comparison font; one still
waiting for its font catalog applies it when the catalog arrives, and a family the
catalog does not offer leaves its font unchanged.

The strict application codec writes schema 21 when viewer settings differ from
defaults, or schema 22 when the comparator font is customized. A customized panel
split independently requires schema 23, retaining viewer choices and allowing
an omitted default comparator font. Earlier schemas
load the Consolas comparator default. Its toolbar offers installed fixed-pitch
families and System monospace, using the backend renderer's cached font catalog. Unknown or proportional families cannot be selected. If a stored family
is absent, rendering uses Consolas when available, then generic monospace, without
rewriting the user's saved choice. Family changes retain the diff and viewport.
See the [comparator font contract](../superpowers/specs/2026-11-08-comparator-font.md).

Earlier schemas load default viewer choices. A viewer field in an older
schema, a missing schema-21 viewer field, unknown fields, invalid font values and
invalid zoom modes are rejected. Defaults continue using the minimum schema needed
for other selected application features. Disabled or absent plugins do not erase
their viewer preferences.

Settings live in the same [native application preferences file](../user-guide.md)
as other options. Search text, opened file contents, per-file reading offsets and
viewer window geometry are not serialized here. New viewer windows still use the
main application's placement.

The [source/Markdown presentation controls](viewer-presentation.md) expose these
choices. Evidence: [viewer controls record](../verification/2026-11-08-viewer-controls.md).

## Office contents preview

The built-in Office preview opens readable text, tables or sheet contents at once, with
navigation to further bounded content pages, for DOCX, XLSX, PPTX, ODT, ODS and ODP and
the variants below. It shows readable contents, not faithful Office page layout.
Generated preview pages use bounded inert HTML. The preview does not require external
Office, run macros, evaluate formulas or refresh external data. A sheet may show a
stored formula result or inert formula text. Find searches only the currently generated
page, not the complete workbook or document. See [Viewer protocol](viewer-protocol.md).

### Office packages: what opens and what is refused

The preview opens packages saved by Microsoft Office, which pads the local headers of
its first parts with a 0xA220 "growth hint" extra field (520 bytes on
`[Content_Types].xml` and `_rels/.rels`, 264 on some others).

**Container.** `midnight-office-preview` checks the ZIP container itself before
`zip` indexes it ([preflight.rs](../../crates/midnight-office-preview/src/preflight.rs)):

- The end record is the last one whose comment reaches the end of the file. An
  archive comment is skipped, unless it contains ZIP record signatures that could
  pass for a second directory.
- Every central record and its local header must agree on name, flags, compression
  method, CRC and sizes (or the data descriptor's values). Members lie before the
  central directory and never overlap. Each member's range is checked before its
  name and extra field are read, so all names and extra fields read together are
  at most the file's size; beyond them a member costs its 30-byte header and at most
  24 bytes of data descriptor.
- An extra field must be an exact sequence of (ID, size, data) records: a cut
  record header, a record longer than its field or a trailing byte is a damaged
  file. Records the preview does not use are skipped: 0xA220 growth hints, 0x5455
  and 0x000A times, 0x7875 Unix IDs, 0xCAFE, 0xD935 and 0xA11E alignment, and every
  unknown ID. 0x0001 ZIP64 supplies each 0xFFFFFFFF size or offset and a 0xFFFF disk
  number, in APPNOTE order; a local ZIP64 record holds both sizes and makes the
  data descriptor's sizes eight bytes. A repeated ZIP64 record or a missing value is
  a damaged file. A current 0x7075 Unicode path record that names a different part
  is refused; a stale one (CRC of another name) is skipped. Entry comments are
  skipped.
- `zip` indexes a canonical copy of the central directory: resolved 32-bit sizes
  and offsets, the validated name, no extra fields and no comments. Its own
  extra-field reading, which rejects NTFS records of another length, fails stale
  Unicode path records and renames a member after a current one, never applies, and
  it retains no extra field or comment for the index memory reservation.
- Limits: a 256 MiB file, 10,000 parts, an 8 MiB central directory
  (extra fields and comments count), 4,096-byte names and 1 MiB of names, a
  16 MiB index reservation and 256 MiB of reads and unpacked data per page. A part
  whose ZIP64 size exceeds 4 GiB is refused. The preflight reads at most the last
  65,557 bytes for the end record, the central directory, and each member's header,
  name, extra field and data descriptor.

**Library decision.** `zip` 9.9.0 keeps member lookup and
Deflate decoding; no other ZIP library is in `Cargo.lock`. It cannot replace the
preflight under the same limits: it allocates its index from the end record's
counts, searches for another end record after a central-directory error, never
compares local and central headers or detects overlapping or duplicate members, and
its extra-field parser is crate-private and differs from the rules above (see the
canonical copy). Local extra fields it only skips.

**Contents.** Only the parts and elements that carry text and stored values are
read; other writers' markup is skipped whole and never shown as document text.

- XLSX reads `workbook/sheets/sheet` and the workbook's `date1904` setting,
  worksheet `sheetData` cells, shared strings, and from the style sheet the number
  formats (`numFmts`) and each cell style's format (`cellXfs`). Views, names,
  calculation settings, compatibility (`mc:`) and revision markup, extension lists,
  other formatting, filters, tables and print settings are skipped. Charts,
  pictures, comments, form controls and OLE objects are skipped and the sheet page
  says "Some charts, pictures, comments or other contents of this sheet are not
  shown." The notice also comes from the worksheet's relationships, of which only
  the types are read: drawing, VML drawing, image, OLE object, embedded package,
  control and comment relationships give it, hyperlinks do not. A relationships part
  that cannot be read gives it too, since it could name any of them. Chart, dialog,
  macro and external sheets keep their place in the catalog; their page says what
  they are, for example "This sheet is a chart, which the preview does not show."
- A number shows in its cell's format and aligns right
  ([numfmt.rs](../../crates/midnight-office-preview/src/numfmt.rs)): decimals,
  thousands separators and scaling (commas after the last digit, also after
  decimals: `#,##0.0,,"M"` shows 1234567 as `1.2M`), percentages, currency symbols
  and literal text, scientific notation, sections for negative numbers, zero and
  conditions, dates and times in the 1900 or 1904 date system (with Excel's
  29 February 1900, up to 31 December 9999 in either system), elapsed hours and
  AM/PM. A General number shows as a standard-width Excel column shows it: at most
  11 characters besides the sign, rounded, and in scientific notation (`1.23457E-05`)
  for numbers of 12 or more integer digits and for numbers below 0.0001 whose digits
  do not fit. Formats whose look depends on the computer's regional settings
  (built-in dates 14 and 22, and the built-in currency formats, which store no
  symbol) show ISO dates such as `2024-01-31 13:30` and no symbol; separators are
  always `,` and `.`. Colours, fraction formats (shown as General), fill characters
  and column widths are not applied. A style sheet's first 65,536 cell styles and
  4,096 custom formats of up to 1,024 bytes are read. Cells of further ones, of
  formats without a numeric ID or a code, with a cell format index that is not a
  number, or of a style sheet that cannot be read show as General. A cell whose
  stored value is not a number shows that text, aligned left.
- A sheet page (XLSX or ODS) is a window of 128 rows by 32 columns. Cells are
  stored in row order, so a page reads the sheet only down to the first filled cell
  below its window: a long sheet costs each page only the rows above that cell, and
  the unread rest of the sheet is not checked. The window's text is at most 512 KiB,
  counted as the page shows it (with HTML escapes); after that, each further cell
  keeps the text that still fits, possibly none, marked " [truncated]". A
  text-heavy window thus opens instead of failing, and its page stays under 1 MiB.
- DOCX reads the document's style sheet and numbering definitions
  ([word_styles.rs](../../crates/midnight-office-preview/src/word_styles.rs)). A
  paragraph is a heading by its style's name (`heading 1` to `heading 9`, `Title`),
  whatever the style ID in the document's language, or by its outline level, also
  through `basedOn` chains. Numbered and bulleted paragraphs show their number or
  bullet as Word counts it: per list level, restarting deeper levels, continuing
  lists that share a definition, with level start overrides, also for lists defined
  through a numbering style (`numStyleLink`, followed one step); symbol-font bullets
  show as the matching Unicode shape, and levels indent. Merged and skipped grid
  columns keep later cells under their columns; hidden text, deleted and moved-away
  text and change-tracking properties are left out without an "omitted" notice. At
  most 8,192 styles, 4,096 list definitions and 16,384 lists are read; a `basedOn`
  chain stops after 16 styles. Paragraphs of further styles show as plain text, and
  paragraphs of further lists, or of lists without a usable definition, show a plain
  bullet. The style sheet and numbering part are found from the document's
  relationships by type only, so any number of hyperlinks or pictures is fine; a
  style sheet or numbering part that cannot be read is left out in the same way.
  Text boxes, footnotes, headers and footers are not shown.
- A PPTX slide page reads as PowerPoint's outline does: the first title placeholder
  first as a heading, then the other shapes in shape-tree order (further title
  placeholders among them), then the slide's speaker notes under a "Speaker notes"
  heading. A notes page that cannot be read, or a notes relationship that names
  something else, leaves the slide without notes. Paragraph levels indent; a
  paragraph's own bullet character or automatic number (arabic, letters or roman,
  with its punctuation and start) shows, and content placeholders show the default
  bullet. Bullets that a layout or master changes are not read. The slide number
  placeholder and the notes page's slide image and number are left out.
- DOCX, PPTX, ODT and ODP pages with only pictures or objects say "This slide
  contains only pictures, charts or other objects that the preview does not show."
  (or "This part of the document …") instead of failing. Extension lists (creation
  IDs), slide backgrounds, transitions, timing and ODP animations, and LibreOffice's
  form, field and change-tracking declarations do not claim omitted objects. An ODP
  slide's speaker notes are not slide text and are skipped; a PPTX slide's notes
  part follows the slide under its own heading.
- ODS skips scripts, forms, conditional formats and other sheet-level markup;
  shapes, charts, pictures and comments are skipped with the sheet notice. The open
  reads all sheets and notes which ones hold such objects, so every page of such a
  sheet has the notice, also one that stops before them. A cell value type the
  preview does not know shows the cell's paragraphs.
- Template, macro-enabled and (for presentations) show main parts open in their
  family; the main part's content type may also come from the Default for its
  extension. VBA projects and ODF `Basic/` and `Scripts/` libraries are never read
  or run, and a document that embeds a macro-enabled workbook is not refused. The
  viewer chooses the family by suffix (`docm`, `dotx`, `dotm`; `pptm`, `ppsx`,
  `ppsm`, `potx`, `potm`; `ott`, `ots`, `otp`), for files a user associates with the
  preview; the default associations still list only `docx`, `xlsx`, `pptx`, `odt`,
  `ods` and `odp`.

**Refusals.** The status line shows `OfficeError::message(format)`, which names the
kind of document and a reason in plain words. `OfficeError::details()`, the internal
reason, becomes the failure's details, so a document that fails to open also shows its
message in the page's place with Copy details ([failure notices](#failure-notices)),
for example "Encrypted Office package" or "Malformed Office package: central record
bounds" after the message. A cancelled preview has no details. A page that fails while
the user navigates within an open preview stays on the status line.

| Case | Status line (for a presentation) |
| --- | --- |
| ZIP or ODF encryption | This presentation is password-protected, so the preview cannot open it. |
| OLE compound file | … is password-protected or saved in the older binary Office format (.doc, .xls or .ppt), which the preview cannot open. |
| Compression other than stored or Deflate | … uses a compression method other than Deflate, which the preview cannot read. |
| Unknown ZIP general-purpose flags | … uses ZIP storage options that the preview does not support. |
| Split archive | … is part of a ZIP archive split into several files, which the preview cannot open. |
| ZIP64 end records | … is stored in the ZIP64 format for very large archives, which the preview cannot open. |
| Comment with ZIP record signatures | … hides a second archive directory in its ZIP comment, so the preview does not open it. |
| Non-UTF-8 or unflagged non-ASCII part names | … names its parts in a legacy character encoding instead of UTF-8, which the preview does not support. |
| Binary workbook main part | This workbook is a binary Excel workbook (.xlsb), which the preview cannot open. |
| XML in UTF-16 or binary form; another declared encoding | … contains XML in UTF-16 or binary form … / … declares an XML text encoding other than UTF-8 … |
| DTD; processing instruction | … contains an XML document type definition (DTD), which the preview refuses for safety. / … contains XML processing instructions … |
| Damaged or wrong-format package (malformed extra field, header mismatch, overlap, a part whose data fails its checksum or Deflate decoding, another family's main part) | This presentation is damaged or is not a valid PowerPoint (.pptx) file, so the preview cannot show it. |
| A limit | for example: This presentation is larger than 256 MiB, more than the preview opens. |
