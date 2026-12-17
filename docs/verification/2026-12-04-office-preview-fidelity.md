# Office preview fidelity — 4 December 2026

The owner reported that the Office preview is "mostly not correct". This record compares
the preview's pages with what Word, Excel and PowerPoint show for the same contents,
classifies each difference, records the three changes made and the tests that hold them,
and lists proposals for the rest. The preview still shows readable contents, not page
layout, and every bound in [Office packages](../developer/viewer-preferences.md#office-packages-what-opens-and-what-is-refused)
and [limits](../limits.md) stays in place.

In short, most of "not correct" came from three gaps. Sheet cells showed raw stored
values: dates as serial numbers, percentages as fractions and floating-point noise.
Word lists and headings lost their numbers and styles. Slides lost their title order,
bullets, levels and speaker notes. All three are fixed.

## Method

- **Documents.** Scratch Python scripts wrote the test documents with `zipfile` and
  hand-written XML, modelled on the markup that Office 2016 and later and LibreOffice
  save. They are not kept in the tree. No user files were opened and nothing was
  downloaded.
  - **Word**, saved twice: once with English style IDs and once with the Czech IDs
    that a Czech Word writes (`Nadpis1`, `Nzev`). Both contain:
    - a title and a table of contents field with tab stops and `PAGEREF` fields;
    - headings linked to an outline-numbered list;
    - a bold run, a hyperlink and a footnote;
    - a two-level numbered list, a restarted list, and a bulleted list with a Symbol
      bullet and a Courier New "o" second level;
    - `PAGE` and date fields;
    - tracked insertions, deletions and property changes;
    - a table with `gridSpan`, `vMerge`, `gridBefore` and `gridAfter`;
    - a text box (DrawingML with a VML fallback), an inline picture and a caption
      with a `SEQ` field;
    - no-break and soft hyphens, hidden text, a section break, and header and footer
      parts.
  - **Excel**, saved twice: in the 1900 and in the 1904 date system. It contains:
    - dates and times as serials; currency, percentage, thousands, scaling,
      scientific and elapsed-time formats; built-in format IDs;
    - shared formulas with cached values, a formula without one, an error, a
      boolean and a string formula result;
    - a merged title row, a hidden row and a hidden column;
    - a second sheet, and a third of 20,000 × 12 cells.
  - **PowerPoint**, with its slide order different from its file names:
    - title and content placeholders with levels and `buNone`;
    - automatic numbering (`buAutoNum`) with a lettered second level;
    - a title placed after the body in the shape tree, as after **Bring to Front** on
      the body;
    - a text box, a slide number placeholder, grouped text boxes and a picture;
    - a table with `gridSpan`, `hMerge`, `rowSpan` and `vMerge`, and a subtitle;
    - notes pages.
  - **Writer:** a heading, a footnote, numbered and bulleted list styles with
    nesting, a spanned table cell and a page-number field.
  - **Calc:** cells with date, percentage, currency and thousands display.
- **Preview output.** A scratch example program, not kept in the tree, opened each
  document through the crate's public `OfficeSession` API in a development build and
  printed every page as text, following **Next contents** links.
- **What Office shows.** This was taken from the format specifications and Office's
  documented behaviour: ECMA-376 number format codes, numbering definitions and
  placeholder rules, and the OpenDocument list and field elements. No Office
  application or LibreOffice ran on the test machine (see
  [Not checked](#not-checked)).

## Findings before the changes

Kinds: **wrong content** (a different value), **missing content**, **wrong order**,
**wrong formatting** (same text, different presentation), **false notice** (an
"omitted" notice with nothing omitted) and **refused** (the page fails). No test
document was refused.

### Excel (XLSX)

| Cell | Excel shows | The preview showed | Kind |
| --- | --- | --- | --- |
| Date, built-in format 14 | 1/1/2024 (regional) | `45292` | Wrong content |
| Date, `d. mmmm yyyy` | 4. December 2024 | `45630` | Wrong content |
| Percentage, `0.00%` | 23.42% | `0.23417777126958556` | Wrong content |
| Currency, `#,##0.00 "Kč"` | 19.99 Kč | `19.99` | Wrong content |
| Revenue 1200 × 19.99, `#,##0.00` | 23,988.00 | `23987.999999999996` | Wrong content |
| Sum 0.1 + 0.2, General | 0.3 | `0.30000000000000004` | Wrong content |
| Thousands, `#,##0` | 1,200 | `1200` | Wrong formatting |
| Time `h:mm`; elapsed `[h]:mm:ss` | 13:30; 36:00:00 | `0.5625`; `1.5` | Wrong content |
| Scaling, `#,##0,"k"` | 123,457k | `123456789` | Wrong content |
| Scientific, `0.00E+00` | 6.02E+23 | `6.02214076E+23` | Wrong formatting |
| 15-digit integer, General | 1.23457E+14 | `123456789012345` | Wrong formatting |
| Zero in the accounting format (built-in 44) | - | `0` | Wrong formatting |
| Any number | right-aligned | left-aligned | Wrong formatting |
| Serial 45292 in a 1904 workbook | 2 January 2028 | `45292`, as in a 1900 workbook | Wrong content |
| Hidden row 5, hidden column G | not shown | shown | Wrong content (still open) |
| Merged title A1:F1 | one cell across six columns | first cell | Wrong formatting (still open) |
| Formula without a cached value | its result, 0.6 | `Formula (not evaluated): A9*2` | Missing content (by design) |

### Word (DOCX)

| Paragraph | Word shows | The preview showed | Kind |
| --- | --- | --- | --- |
| `heading 1` style with the Czech ID `Nadpis1` | Heading 1 | a plain paragraph | Wrong formatting |
| `Title` style | Title | a plain paragraph | Wrong formatting |
| Headings in an outline-numbered list | 1 Introduction, 2.1 Regional results | no numbers | Missing content |
| Numbered list, levels `%1.` and `%2)` | 1., 2., a), b), 3. | a bullet for every item | Wrong content |
| A list that restarts at 1 | 1., 2. | bullets | Wrong content |
| Courier New "o" second-level bullet | ◦ | • | Wrong formatting |
| `gridSpan` cell, then the Q3 cell | the Q3 value under Q3 | under Q2 | Wrong order |
| A row with `gridBefore` and `gridAfter` | cells under Q2 and Q3 | under Region and Q2 | Wrong order |
| Run with `w:vanish` (hidden text) | not shown | `Visible hidden end` | Wrong content |
| No-break hyphen, soft hyphen | e‑mail, hy­phen | `email`, `hyphen` | Missing content |
| Tracked property changes, `w14:` properties | not visible | "Some drawings, objects or unsupported layout contents are omitted." | False notice |
| Table of contents entries | Introduction …… 1 | leading tab characters before each entry | Wrong formatting (fixed by a related change; see [Related change](#related-change-on-main)) |
| Text box | its text, "Key fact: revenue grew 12 %." | the omitted notice only | Missing content (still open) |
| Footnote | reference mark and note text | neither | Missing content (still open) |
| Header and footer | their text | nothing | Missing content (still open) |
| Bold run, hyperlink | bold, a link | plain text | Wrong formatting (links by design) |

### PowerPoint (PPTX)

| Slide content | PowerPoint shows | The preview showed | Kind |
| --- | --- | --- | --- |
| Title after the body in the shape tree | the title, then the body | `Step one … Step three`, then `Process` | Wrong order |
| Title | the slide's title | a plain paragraph | Wrong formatting |
| Body levels 1–3 | indented | flat | Wrong formatting |
| Content placeholder paragraphs | • bullets | no bullets | Missing content |
| `arabicPeriod` list with an `alphaLcParenR` level | 1., 2., a), 3. | no numbers | Missing content |
| Speaker notes | in the Notes pane | not shown | Missing content |
| Slide number placeholder | the number in a corner | `2` as a body paragraph | Wrong content |
| Grouped text boxes, merged table cells, slide order | as PowerPoint | correct | — |

### OpenDocument (ODT, ODS)

| Content | LibreOffice shows | The preview showed | Kind |
| --- | --- | --- | --- |
| `text:page-number` and other fields | Page 1 of the document. | `Page  of the document.` (field dropped) | Missing content |
| Nested list item | indented | flat | Wrong formatting |
| Numbered list style | 1., 2., a) | bullets | Wrong content (still open) |
| Footnote | reference and note | omitted notice | Missing content (still open) |
| Calc cells | the display text | the same text (ODS stores it) | — |
| Calc numbers | right-aligned | left-aligned | Wrong formatting (still open) |

## Changes

Each change below is one "Office preview:" commit on the branch, and has tests that
failed against the code before it and pass after it.

### XLSX numbers in their cell formats

- **What changed.** The workbook's style sheet is read for its number formats
  (`numFmts`) and each cell style's format (`cellXfs`), along with the workbook's
  `date1904` setting. Each numeric cell in the page's window is formatted as Excel
  does, and numeric cells align right.
  - Files: [numfmt.rs](../../crates/midnight-office-preview/src/numfmt.rs) (new),
    `workbook.rs`, `sheet.rs` and `html.rs`.
  - Behaviour and choices are described in
    [Office contents](../developer/viewer-preferences.md#office-packages-what-opens-and-what-is-refused).
    Regional formats show ISO dates; fractions show as General.
- **Bounds.** At most 65,536 cell styles and 4,096 custom codes of up to 1,024 bytes
  are read; further definitions show as General. Formatting runs only for cells
  inside the window (at most 4,096). Dates after 31 December 9999 and negative dates
  keep their stored value. A code was parsed per cell from a bounded string, and
  nothing is recursive. (Corrected on 5 December 2026: parsing per cell took about
  30 s for a window of 4,096 cells with 1,024-byte codes in a development build; a
  page now parses each code once, in time linear in its length.)
- **Tests.**
  - In `fidelity_tests.rs`, `xlsx_numbers_show_their_cell_formats_as_excel_does`,
    `xlsx_1904_dates_formulas_and_text_cells_keep_their_meaning` and
    `xlsx_without_a_style_sheet_shows_general_numbers` failed before the change.
  - `numfmt_tests.rs` covers General, decimals, percentages and scaling, sections,
    literals and currencies, scientific notation, dates and times, built-in IDs and
    hostile codes.

After: `2024-01-01 | North | 1,200 | 19.99 Kč | 23,988.00 | 23.42%`;
`4. December 2024 | 2024-12-04 | 36:00:00 | 4-Dec-24 | … | 123,457k | 6.02E+23`.

### Word headings, list numbers and tables

- **What changed.** The document's style sheet and numbering part are read.
  - Headings come from the style's name (`heading N`, `Title`) or its outline level,
    through `basedOn` chains.
  - List numbers are counted as Word counts them: per definition, restarting deeper
    levels, with start overrides and numbering from styles.
  - Merged and skipped grid columns keep later cells under their columns.
  - Hidden text is left out. No-break and soft hyphens are kept.
  - Tracked deletions and property changes are left out without the omitted notice.
  - In ODT, text fields show their stored values and nested lists indent.
  - Files: [word_styles.rs](../../crates/midnight-office-preview/src/word_styles.rs)
    (new), `docx.rs`, `document.rs` and `odt.rs`.
- **Bounds.** At most 8,192 styles, 4,096 list definitions, 16,384 lists, nine
  levels, 64-character level texts and `basedOn` chains of 16 are read.
- **Tests.**
  - In `fidelity_tests.rs`, `docx_localized_heading_styles_and_list_numbers_show_as_in_word`,
    `docx_tracked_changes_and_newer_formatting_are_not_omitted_objects`,
    `docx_merged_and_skipped_grid_columns_keep_cells_under_their_columns` and
    `odt_fields_show_their_values_and_nested_lists_their_level` failed before the
    change.
  - `word_styles_tests.rs` covers counters, headings and style numbering.

After: `# 1 Introduction`, `1. Grow revenue`, `a) Cloud hosting`, `◦ Euro`,
`## 2.1 Regional results`, and `Totals for both quarters | | 1 250` with the value
under Q3.

### PowerPoint title first, bullets, numbers and speaker notes

- **What changed.** A slide page reads as PowerPoint's outline does.
  - The title placeholder comes first, as a heading.
  - The other shapes follow in shape-tree order.
  - The notes page's text follows under a **Speaker notes** heading.
  - Paragraph levels indent. A paragraph's own bullet character, picture bullet or
    automatic number shows; numbering continues past deeper levels. Content
    placeholders show the default bullet.
  - The slide number placeholder and the notes page's slide image and number are left
    out.
  - Files: `pptx.rs`, `presentation.rs` and `document.rs`; `odp.rs` only follows the
    scanner's new signature.
- **Bounds.** The slide part is read in two passes over one block window, so later
  windows continue the same block numbers. The title pass stops when the title shape
  ends, so it is short when the title is first, as it usually is; the notes page is a
  third read. All reads count against the page's 256 MiB work budget, as before.
- **Tests.** In `fidelity_tests.rs`,
  `pptx_titles_come_first_and_bullets_numbers_and_levels_show_as_in_powerpoint` and
  `pptx_speaker_notes_follow_the_slide_in_every_window` failed before the change. The
  second also checks that a 70-paragraph slide's second window starts where the first
  ended and carries the notes.

After, slide 3: `## Process`, `1. Step one`, `2. Step two`, `a) Sub-step` (indented),
`3. Step three`, `Grouped A`, `Grouped B`, `## Speaker notes`, followed by the notes.

### Test results

On the branch with all three changes, rebased onto the related change below:

- `cargo test -p midnight-office-preview --locked`: 113 unit tests, 3 performance
  tests (1 ignored, as before) and 23 XLSX integration tests passed.
- `cargo clippy -p midnight-office-preview --lib --tests --locked -- -D warnings`:
  no warnings.
- `rustfmt --edition 2024 --check`: clean.
- XLSX integration expectations for numeric cells now include `class="n"`: three
  existing ones, and five in tests that the related change added.

## Proposals

These are ordered by how much of a typical business document they make readable.
Sizes are rough estimates for one developer, including tests.

| # | Proposal | What users would see | Size |
| --- | --- | --- | --- |
| 1 | DOCX text boxes and shapes with text: read `w:txbxContent` from the DrawingML choice, or the VML fallback, never both, and show it after the anchoring paragraph | Callouts, sidebars and boxed key facts appear, and many "omitted" notices go away | Medium, 1–2 days: nested paragraphs inside a paragraph need a pending-paragraph stack |
| 2 | XLSX hidden rows and columns: honour `row/@hidden` and `cols/col/@hidden`, leaving them out or marking them | Helper columns and hidden rows no longer appear as data | Small to medium, 1 day: column headers and window navigation must skip hidden columns |
| 3 | PPTX inherited bullets: read the slide's layout and master text styles (`p:txStyles`, `a:lstStyle`) for bullets, `buNone` and numbering | Correct bullets for templates that change or remove them, where the preview now assumes Office's default | Medium to large, 2–3 days: two more bounded parts per slide, with a per-session cache |
| 4 | DOCX and ODT footnotes and endnotes: show reference marks as `[1]` and the notes at the end of the document | Sources and remarks become readable | Medium, 1 day |
| 5 | ODT numbered list styles (`text:list-level-style-number`: format, suffix, start value, continued numbering) | Writer's numbered lists show numbers instead of bullets | Medium, 1 day; can reuse the Word counter spellings |
| 6 | Bold, italic and underline in DOCX, PPTX and ODF runs, as `<strong>`, `<em>` and `<u>` in the inert HTML | Emphasis is visible | Medium, 1–2 days: `Text` must carry spans within the same byte and HTML budgets |
| 7 | XLSX merged cells as `colspan`/`rowspan` | Titles and merged blocks look as in Excel | Small to medium, 1 day |
| 8 | Regional number display: the host passes the user's decimal and thousands separators, date order and month names | Dates and numbers look as in the user's own Excel, not ISO | Medium, 2 days; crosses into the viewer engine and needs an Architect decision |
| 9 | DOCX headers and footers of the first section | Letterheads and document IDs appear | Small to medium, 0.5–1 day |
| 10 | Slide titles in the catalog (`Slide 3: Process`) | All contents lists what each slide is about | Small, 0.5 day, plus a bounded title read per slide when the catalog opens |
| 11 | Reading order of free text boxes by position, not z-order | A box placed at the top but drawn last no longer appears at the end | Medium, 1 day: needs `a:off` of every shape and a sort within the shape budget |
| 12 | ODS numeric cells align right (`office:value-type` float, percentage, currency, date, time) | Same alignment as Calc and XLSX | Small, 0.5 day |
| 13 | Fraction formats (`# ?/?`) | 1/2 instead of 0.5 | Small, 0.5 day |
| 14 | Chart titles and SmartArt text from their cached parts | Diagrams contribute their words | Large, 3+ days: new part types and bounds |

Formula evaluation stays out of scope: the preview shows stored results, as documented.

## Related change on main

A separate change, "a sheet page reads only down to its window and shortens heavy
text" (commit a233135c), covered three findings, and this work did not touch them.
The three changes above were rebased onto it.

- **Table-of-contents tab stops.** Before it, the Word sample showed entries as
  `\t\t1\tIntroduction\t1`, because `w:tabs` tab stops became leading tabs. On the
  rebased branch they show as `1\tIntroduction\t1`.
- **Whole-worksheet parsing.** The 20,000-row sheet's first page parsed the whole
  worksheet: 2.1 s in the development build before these changes, and 2.6 to 4.2 s
  with them while other builds ran on the machine. On the rebased branch the page
  reads only down to its window and took 63 ms. Formatting runs only for window cells.
- **ODP speaker notes and animations.** They are no longer shown as slide text. ODP
  pages still leave the notes out; PPTX pages show theirs under a **Speaker notes**
  heading.

The two changes meet in `presentation::scan`, which now takes the page's `Collector`
and `Dialect::Drawing(Pass)` and also skips ODP notes and animations.

## Not checked

- No Office application or LibreOffice ran on the test machine. "What Office shows" is
  taken from the format specifications and Office's documented behaviour, not from
  screenshots of the same files.
- The documents were written by hand to resemble Office's output. Real documents may
  use constructs not covered here: content controls bound to data, deeply nested
  fields, legacy VML shapes, right-to-left text, East Asian numbering and date formats,
  and the locale-specific built-in format IDs 27–36 and 50–58, which show as ISO dates.
- Indents, alignment and headings were checked in the generated HTML, not in the
  running application's HTML viewer.
- Only the crate's own tests ran. The viewer engine, acceptance and full validation
  suites were not run.
