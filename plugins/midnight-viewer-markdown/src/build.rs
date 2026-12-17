//! Parser events to inert semantic blocks with exact source anchors.
use crate::{
    decode::{self, Decoded},
    fence::{self, Kind, OpenBlock},
    inline::{self, Html, Style},
    markdown::link_target,
};
use midnight_plugin_sdk::api::{document::*, viewer::*};
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd,
};
use std::ops::Range;

mod html_block;

/// Parser events after which a parse builds no further top-level unit: four
/// per byte of the 64 KiB a read decodes at most. It is checked where a unit
/// starts, and a unit is built whole: building is linear in the events and the
/// decoded text, so no unit has a budget of its own, and a long list or deeply
/// nested quotes keep their formatting. Text makes at most about two events a
/// byte (a GFM table row of empty cells), but GFM pads each row shorter than
/// the header with empty cells, which a table of one-cell rows under a
/// 64-column header turns into about 65 events a byte. The parser pads at most
/// 262,144 cells a table, so a parse builds at most this cap and one unit's
/// events, below a million. Units after the cap are shown as one literal block
/// while their complete top-level boundaries are still recorded, so later
/// reads from those boundaries build them.
const PARSE_EVENTS: usize = 4 * 65536;
/// The deepest block depth shown; deeper blocks keep their content and
/// formatting at this indentation, the deepest the API accepts.
const MAX_DEPTH: usize = 16;
/// Minimum distance between the checkpoints recorded from one parse.
const CHECKPOINT_SPACING: u64 = 1024;
/// Parser events between cancellation polls; each poll may call the host.
const POLL_EVENTS: usize = 256;

fn parser(text: &str) -> Parser<'_> {
    Parser::new_ext(
        text,
        Options::ENABLE_TABLES
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_FOOTNOTES
            | Options::ENABLE_GFM,
    )
}

/// One parsed read window.
pub(crate) struct Parsed {
    pub page: DocumentPage,
    /// Complete top-level boundaries after the read start, ascending and at
    /// least [`CHECKPOINT_SPACING`] apart, plus the last proven boundary.
    pub checkpoints: Vec<u64>,
    /// Source end of the last top-level unit the parser proved complete in this
    /// read, or `u64::MAX` at EOF. Later blocks may continue past the read
    /// edge, so they are never presented as complete layout units.
    pub proven_end: u64,
    /// A top-level fenced code block, GFM table or HTML block of type 6 or 7
    /// cut by the read edge, whose end later plain reads can find.
    pub open_block: Option<OpenBlock>,
}

enum Container {
    Quote,
    /// `label` is the displayed number and delimiter of an ordered item (`7.`)
    /// or a footnote definition's label (`[1]`), and `marker` its source
    /// marker; `first` holds until the item's first block.
    Item {
        label: Option<String>,
        marker: Range<usize>,
        first: bool,
    },
}

/// Styles opened by inline HTML tags. A paragraph's end closes them, as it
/// does in a browser.
#[derive(Default)]
struct HtmlStyles {
    strong: u8,
    emphasis: u8,
    strike: u8,
    underline: u8,
    code: u8,
    /// The pending link is an `<a href>` link.
    link: bool,
}

/// A top-level parser unit: a depth-0 tag with all its events, or a rule.
struct Unit {
    start: usize,
    /// The kind of a fenced code block, table or HTML block of type 6 or 7.
    kind: Option<Kind>,
    /// A list, whose later items start proven boundaries of their own, with
    /// the number its next item is shown with when it is ordered.
    list: Option<Option<u64>>,
}

pub(crate) fn render_raw(
    decoded: &Decoded,
    revision: u64,
    eof: bool,
    cancelled: impl Fn() -> bool,
) -> Option<Parsed> {
    if cancelled() {
        return None;
    }
    // Every decoder caps its text at 64 KiB, which also bounds parser work.
    debug_assert!(decoded.text.len() <= 65536);
    let start = decoded.anchors.first()?.source_offset;
    let end = decoded.anchors.last()?.source_offset;
    let mut builder = Builder::new(decoded, revision, eof, start, end);
    let mut checkpoints: Vec<u64> = Vec::new();
    let mut skipped = None;
    let mut proven = start;
    let mut depth = 0usize;
    let mut unit: Option<Unit> = None;
    let mut unbuilt: Option<usize> = None;
    let mut open_block = None;
    for (count, (event, range)) in parser(&decoded.text).into_offset_iter().enumerate() {
        if count.is_multiple_of(POLL_EVENTS) && cancelled() {
            return None;
        }
        if depth == 0 {
            if unbuilt.is_none() && count >= PARSE_EVENTS {
                unbuilt = Some(range.start);
            }
            let kind = match &event {
                Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))) => {
                    fence::opening(decoded.text.get(range.start..)?)
                        .map(|(marker, length)| Kind::Fence { marker, length })
                }
                Event::Start(Tag::Table(_)) => Some(Kind::Table),
                Event::Start(Tag::HtmlBlock) => {
                    fence::html_block_kind(decoded.text.get(range.start..)?)
                }
                _ => None,
            };
            unit = Some(Unit {
                start: range.start,
                kind,
                list: match &event {
                    Event::Start(Tag::List(start)) => Some(*start),
                    _ => None,
                },
            });
        } else if depth == 1
            && matches!(event, Event::Start(Tag::Item))
            && let Some(unit) = unit.as_mut()
            && let Some(next) = unit.list.as_mut()
        {
            let number = *next;
            if let Some(next) = next {
                *next = next.saturating_add(1);
            }
            // A later item of a top-level list on a complete line ends the items
            // before it, and a parse from its line start reads the same list from
            // there, tight and loose items alike. A list longer than one read
            // therefore keeps checkpoints inside it, as separate top-level blocks
            // would.
            if let Some(line) = item_boundary(&decoded.text, unit.start, range.start, number) {
                let offset = decoded.source_at(line)?;
                if unbuilt.is_none() {
                    proven = offset;
                }
                record(&mut checkpoints, &mut skipped, start, offset);
            }
        }
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
        if unbuilt.is_none() {
            builder.event(event, range.clone())?;
        }
        if depth != 0 {
            continue;
        }
        let finished = unit.take()?;
        if unbuilt.is_none() {
            builder.flush();
            builder.reset();
        }
        // A unit is complete only when the line after it is complete too, or at
        // EOF: the parser takes a partial last line, such as the indentation of
        // the next row, as if it ended the input. A unit ending at the read edge
        // or before such a line may continue in the next read.
        let complete = eof
            || decoded
                .text
                .get(range.end..)
                .is_some_and(|rest| rest.contains('\n'));
        if !complete {
            if let Some(kind) = finished.kind {
                open_block = continued_block(decoded, finished.start, kind);
            }
        } else if range.end < decoded.text.len() {
            // Rendering already traverses the exact parser events. Record complete
            // top-level boundaries here rather than parsing the same window again.
            let offset = decoded.source_at(range.end)?;
            if unbuilt.is_none() {
                proven = offset;
            }
            record(&mut checkpoints, &mut skipped, start, offset);
        }
    }
    checkpoints.extend(skipped);
    if let Some(at) = unbuilt {
        builder.literal(at..decoded.text.len())?;
    }
    builder.flush();
    let mut page = builder.page;
    for block in &mut page.blocks {
        block.text.has_before = block.text.source.offset != 0;
        block.text.has_after = !eof || block.text.source.end().ok()? < end;
    }
    Some(Parsed {
        page,
        checkpoints,
        proven_end: if eof { u64::MAX } else { proven },
        open_block,
    })
}

/// Keep a proven boundary at least [`CHECKPOINT_SPACING`] after the previous
/// checkpoint; a closer one is kept only as the last proven boundary.
fn record(checkpoints: &mut Vec<u64>, skipped: &mut Option<u64>, start: u64, offset: u64) {
    let last = checkpoints.last().copied().unwrap_or(start);
    if offset >= last.saturating_add(CHECKPOINT_SPACING) {
        checkpoints.push(offset);
        *skipped = None;
    } else if offset > last {
        *skipped = Some(offset);
    }
}

/// The line start of a top-level list item at `marker`, when it is a later
/// item (after the list's `start`), its marker is indented by at most three
/// spaces and its line is complete, so the parser saw the whole marker. An
/// ordered item also needs the source number it is shown with (`number`).
fn item_boundary(text: &str, start: usize, marker: usize, number: Option<u64>) -> Option<usize> {
    let line = text.get(..marker)?.rfind('\n').map_or(0, |at| at + 1);
    let indent = text.get(line..marker)?;
    if let Some(number) = number {
        // Items are numbered from the list's start, which a parse from this
        // item takes from its source number: a lazily numbered list (`1.` on
        // every item) has no boundary inside it.
        let rest = text.get(marker..)?.trim_start_matches(' ');
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if rest.get(..digits)?.parse::<u64>().ok()? != number {
            return None;
        }
    }
    (line > start
        && indent.len() <= 3
        && indent.bytes().all(|byte| byte == b' ')
        && text.get(marker..)?.contains('\n'))
    .then_some(line)
}

/// A fence, table or HTML block unit cut by the read edge: every complete line
/// after its opening line belongs to it, except possibly the last complete
/// line, which may end it exactly at the edge (a closing fence or a blank line)
/// or was judged before the next line was complete; the scan resumes there.
fn continued_block(decoded: &Decoded, start: usize, kind: Kind) -> Option<OpenBlock> {
    let text = &decoded.text;
    let content = start + text.get(start..)?.find('\n')? + 1;
    let complete = &text[..text.rfind('\n')?];
    let last = complete.rfind('\n').map_or(0, |at| at + 1).max(content);
    Some(OpenBlock {
        start: decoded.source_at(start)?,
        kind,
        resume: decoded.source_at(last)?,
    })
}

struct Builder<'a> {
    decoded: &'a Decoded,
    revision: u64,
    eof: bool,
    /// Provisional source of a block until its first displayed text.
    origin: u64,
    page: DocumentPage,
    active: Option<Block>,
    containers: Vec<Container>,
    lists: Vec<Option<u64>>,
    strong: u8,
    emphasis: u8,
    strike: u8,
    images: u8,
    html: HtmlStyles,
    /// The pending link is an image's own link to its source.
    image_link: bool,
    /// The text length where the current image's alternative text starts.
    image_start: usize,
    columns: Vec<u8>,
    table_start: usize,
    /// A table with more columns than the API describes: its rows are shown as
    /// lines of tab-separated cells, the header row in bold.
    wide: bool,
    /// The next cell's column in the current table row.
    cell: usize,
    pending_link: Option<(u32, String)>,
    /// The lines of the HTML block being read, rendered at its end.
    html_block: Option<html_block::Lines>,
}

impl<'a> Builder<'a> {
    fn new(decoded: &'a Decoded, revision: u64, eof: bool, start: u64, end: u64) -> Self {
        Self {
            decoded,
            revision,
            eof,
            origin: start,
            page: DocumentPage {
                revision,
                source: SourceRange {
                    offset: start,
                    length: end - start,
                },
                blocks: Vec::new(),
                has_before: start != 0,
                has_after: !eof,
            },
            active: None,
            containers: Vec::new(),
            lists: Vec::new(),
            strong: 0,
            emphasis: 0,
            strike: 0,
            images: 0,
            html: HtmlStyles::default(),
            image_link: false,
            image_start: 0,
            columns: Vec::new(),
            table_start: 0,
            wide: false,
            cell: 0,
            pending_link: None,
            html_block: None,
        }
    }

    /// Build one event. `None` is an invariant failure of the parser's source
    /// ranges.
    fn event(&mut self, event: Event<'_>, range: Range<usize>) -> Option<()> {
        match event {
            Event::Start(tag) => self.start(tag, range)?,
            Event::End(tag) => self.end(tag, range)?,
            Event::Rule => {
                self.flush();
                self.child_block()?;
                let source = self.decoded.source_at(range.start)?;
                // Empty semantic rule, represented by one exact source point.
                let rule = self.block(BLOCK_RULE, 0, source);
                self.page.blocks.push(rule);
            }
            Event::InlineHtml(text) => self.inline_html(inline::html(&text), &text, range)?,
            // An HTML block's lines, with the indentation the parser gives as
            // text before an indented line, are rendered at its end.
            Event::Text(text) | Event::Html(text) if self.html_block.is_some() => {
                let decoded = self.decoded;
                self.html_block.as_mut()?.push(decoded, &text, range);
            }
            Event::Text(text) | Event::Html(text) => self.text(&text, range)?,
            Event::Code(text) => {
                let decoded = self.decoded;
                let flags = self.flags() & !2;
                let current = self.current()?;
                append(current, decoded, &text, range, STYLE_CODE, flags)?;
            }
            Event::FootnoteReference(label) => {
                let decoded = self.decoded;
                let flags = self.flags();
                let current = self.current()?;
                let text = format!("[{label}]");
                append(current, decoded, &text, range, STYLE_PLAIN, flags)?;
            }
            Event::TaskListMarker(checked) => {
                let decoded = self.decoded;
                let current = self.current()?;
                // The checkbox is the marker; legacy hosts must not add a
                // second bullet. Keep the nesting depth and exact source map.
                current.kind = BLOCK_PARAGRAPH;
                append(
                    current,
                    decoded,
                    // Plain markers stay readable in user-selected text fonts;
                    // Unicode ballot boxes can become emoji or missing glyphs.
                    if checked { "[x] " } else { "[ ] " },
                    range,
                    STYLE_PLAIN,
                    0,
                )?;
            }
            Event::SoftBreak | Event::HardBreak => {
                let decoded = self.decoded;
                if let Some(current) = self.active.as_mut() {
                    let separator = if matches!(event, Event::SoftBreak) {
                        " "
                    } else {
                        "\n"
                    };
                    append(current, decoded, separator, range, STYLE_PLAIN, 0)?;
                }
            }
            _ => {}
        }
        Some(())
    }

    fn start(&mut self, tag: Tag<'_>, range: Range<usize>) -> Option<()> {
        match tag {
            Tag::Table(alignments) => {
                self.flush();
                self.child_block()?;
                self.table_start = self.page.blocks.len();
                self.wide = alignments.len() > MAX_TABLE_COLUMNS;
                if self.wide {
                    return Some(());
                }
                self.columns = alignments
                    .into_iter()
                    .map(|alignment| match alignment {
                        Alignment::Center => TABLE_ALIGN_CENTER,
                        Alignment::Right => TABLE_ALIGN_RIGHT,
                        _ => TABLE_ALIGN_LEFT,
                    })
                    .collect();
            }
            Tag::TableHead | Tag::TableRow => {
                self.flush();
                let source = self.decoded.source_at(range.start)?;
                let mut row = self.block(BLOCK_PARAGRAPH, 0, source);
                row.table = (!self.wide).then(|| TableRow {
                    cells: Vec::new(),
                    header: tag == Tag::TableHead,
                });
                self.active = Some(row);
                self.cell = 0;
                if self.wide && tag == Tag::TableHead {
                    self.strong = self.strong.saturating_add(1);
                }
            }
            Tag::TableCell => {
                // The parser drops a row's cells past the header row's, so a row
                // of a table that is not wide has at most `columns` cells.
                let decoded = self.decoded;
                let column = self.cell;
                self.cell += 1;
                let alignment = self
                    .columns
                    .get(column)
                    .copied()
                    .unwrap_or(TABLE_ALIGN_LEFT);
                let row = self.active.as_mut()?;
                if column != 0 {
                    append(row, decoded, "\t", range.start..range.start, STYLE_PLAIN, 0)?;
                } else if row.text.text.is_empty() {
                    row.text.source.offset = decoded.source_at(range.start)?;
                    row.text.anchors[0].source_offset = row.text.source.offset;
                }
                let start = row.text.text.len() as u32;
                if let Some(table) = row.table.as_mut() {
                    table.cells.push(TableCell {
                        start,
                        end: start,
                        alignment,
                    });
                }
            }
            Tag::BlockQuote(kind) => {
                self.flush();
                self.child_block()?;
                self.containers.push(Container::Quote);
                if let Some(kind) = kind {
                    self.alert(kind, range)?;
                }
            }
            Tag::FootnoteDefinition(label) => {
                self.flush();
                self.child_block()?;
                let rest = self.decoded.text.get(range.clone())?;
                let marker = rest.find("]:").map_or(range.start..range.start, |at| {
                    range.start..range.start + at + 2
                });
                self.containers.push(Container::Item {
                    label: Some(format!("[{label}]")),
                    marker,
                    first: true,
                });
            }
            Tag::List(start) => {
                self.flush();
                self.child_block()?;
                self.lists.push(start);
            }
            Tag::Item => {
                self.flush();
                let (marker, delimiter) = item_marker(&self.decoded.text, range.start);
                let label = match self.lists.last_mut() {
                    Some(Some(next)) => {
                        let number = *next;
                        *next = next.saturating_add(1);
                        Some(format!("{number}{delimiter}"))
                    }
                    _ => None,
                };
                self.containers.push(Container::Item {
                    label,
                    marker,
                    first: true,
                });
            }
            Tag::Paragraph => {
                self.flush();
                let block = self.text_block()?;
                self.active = Some(block);
            }
            Tag::Heading { level, .. } => {
                self.flush();
                self.child_block()?;
                self.active = Some(self.block(BLOCK_HEADING, level as u8, self.origin));
            }
            Tag::CodeBlock(_) => {
                self.flush();
                self.child_block()?;
                self.active = Some(self.block(BLOCK_CODE, 0, self.origin));
            }
            Tag::HtmlBlock => {
                self.flush();
                if html_block::shown_as_source(self.decoded.text.get(range.start..)?) {
                    // `<script>`, `<style>` and `<textarea>` blocks keep their
                    // source text, as inert code.
                    self.child_block()?;
                    self.active = Some(self.block(BLOCK_CODE, 0, self.origin));
                } else {
                    self.html_block = Some(html_block::Lines::new(self));
                }
            }
            Tag::Strong => self.strong = self.strong.saturating_add(1),
            Tag::Emphasis => self.emphasis = self.emphasis.saturating_add(1),
            Tag::Strikethrough => self.strike = self.strike.saturating_add(1),
            Tag::Image { dest_url, .. } => {
                if self.images == 0 {
                    // An image shows its alternative text as a link to its source,
                    // unless it is the content of a link (a badge), whose target wins.
                    let at = self.current()?.text.text.len();
                    self.image_start = at;
                    if self.pending_link.is_none() && link_target(&dest_url) {
                        self.pending_link = Some((at as u32, dest_url.into_string()));
                        self.image_link = true;
                    }
                }
                self.images = self.images.saturating_add(1);
            }
            Tag::Link {
                link_type,
                dest_url,
                ..
            } if self.images == 0 => {
                // An email autolink's destination is the bare address.
                let target = if link_type == LinkType::Email {
                    format!("mailto:{dest_url}")
                } else {
                    dest_url.into_string()
                };
                if link_target(&target) {
                    // The block that receives the link's text exists first: an ordered
                    // item's first block starts with its number, which the link must not
                    // cover.
                    let at = self.current()?.text.text.len() as u32;
                    self.pending_link = Some((at, target));
                }
            }
            _ => {}
        }
        Some(())
    }

    fn end(&mut self, tag: TagEnd, range: Range<usize>) -> Option<()> {
        match tag {
            TagEnd::TableCell => {
                let row = self.active.as_mut()?;
                let end = row.text.text.len() as u32;
                if let Some(table) = row.table.as_mut() {
                    table.cells.last_mut()?.end = end;
                }
            }
            TagEnd::TableHead => {
                if self.wide {
                    self.strong = self.strong.saturating_sub(1);
                }
                self.flush();
            }
            TagEnd::TableRow => self.flush(),
            TagEnd::Table => {
                self.flush();
                // The parser closes an unfinished table at the raw read
                // boundary too. Its missing rows could change every column.
                if !self.eof && range.end == self.decoded.text.len() {
                    for block in &mut self.page.blocks[self.table_start..] {
                        block.table = None;
                    }
                }
                self.columns.clear();
                self.wide = false;
            }
            TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::CodeBlock => self.flush(),
            TagEnd::HtmlBlock => {
                if let Some(lines) = self.html_block.take() {
                    self.html_block_end(lines)?;
                }
                self.flush();
            }
            TagEnd::Item | TagEnd::BlockQuote(_) | TagEnd::FootnoteDefinition => {
                self.flush();
                self.containers.pop();
            }
            TagEnd::List(_) => {
                self.flush();
                self.lists.pop();
            }
            TagEnd::Strong => self.strong = self.strong.saturating_sub(1),
            TagEnd::Emphasis => self.emphasis = self.emphasis.saturating_sub(1),
            TagEnd::Strikethrough => self.strike = self.strike.saturating_sub(1),
            TagEnd::Image => {
                self.images = self.images.saturating_sub(1);
                if self.images == 0 {
                    self.image_end(range)?;
                }
            }
            TagEnd::Link => self.end_link(),
            _ => {}
        }
        Some(())
    }

    fn depth(&self) -> u8 {
        self.containers.len().min(MAX_DEPTH) as u8
    }

    /// Style flags: bold 1, italic 2, underline 4, and 8 for strikethrough,
    /// which becomes block metadata rather than a span flag.
    fn flags(&self) -> u8 {
        let html = &self.html;
        u8::from(self.strong != 0 || html.strong != 0)
            | (u8::from(self.emphasis != 0 || html.emphasis != 0) << 1)
            | (u8::from(html.underline != 0) << 2)
            | (u8::from(self.strike != 0 || html.strike != 0) << 3)
    }

    /// Inline text, or a line of an HTML block.
    fn text(&mut self, text: &str, range: Range<usize>) -> Option<()> {
        let decoded = self.decoded;
        let linked = self.pending_link.is_some();
        let code = self.html.code != 0;
        let flags = self.flags();
        let current = self.current()?;
        let role = if current.kind == BLOCK_CODE || code {
            STYLE_CODE
        } else if current.kind == BLOCK_HEADING {
            STYLE_HEADING
        } else if linked {
            STYLE_LINK
        } else {
            STYLE_PLAIN
        };
        append(current, decoded, text, range, role, flags)
    }

    /// One inline HTML tag `raw` that means `html`: an allowlisted style, break,
    /// link or image, hidden layout markup, or literal inert text
    /// ([`inline::html`]).
    fn inline_html(&mut self, html: Html, raw: &str, range: Range<usize>) -> Option<()> {
        let count = |counter: &mut u8, open: bool| {
            *counter = if open {
                counter.saturating_add(1)
            } else {
                counter.saturating_sub(1)
            };
        };
        match html {
            Html::Break => {
                let decoded = self.decoded;
                append(self.current()?, decoded, "\n", range, STYLE_PLAIN, 0)?;
            }
            Html::Style(style, open) => {
                let styles = &mut self.html;
                match style {
                    Style::Strong => count(&mut styles.strong, open),
                    Style::Emphasis => count(&mut styles.emphasis, open),
                    Style::Strike => count(&mut styles.strike, open),
                    Style::Underline => count(&mut styles.underline, open),
                    Style::Code => count(&mut styles.code, open),
                }
            }
            Html::LinkOpen(target) => {
                if self.images == 0
                    && self.pending_link.is_none()
                    && let Some(target) = target
                {
                    let at = self.current()?.text.text.len() as u32;
                    self.pending_link = Some((at, target));
                    self.html.link = true;
                }
            }
            Html::LinkClose => {
                if self.html.link {
                    self.end_link();
                }
            }
            Html::Image { alt, target } => {
                let decoded = self.decoded;
                let linked = self.pending_link.is_some();
                let flags = self.flags();
                let current = self.current()?;
                let start = current.text.text.len() as u32;
                let alt = if alt.trim().is_empty() {
                    image_name(target.as_deref().unwrap_or_default())
                } else {
                    alt
                };
                let role = if linked || target.is_some() {
                    STYLE_LINK
                } else {
                    STYLE_PLAIN
                };
                append(current, decoded, &alt, range, role, flags)?;
                let end = current.text.text.len() as u32;
                if !linked
                    && let Some(target) = target
                    && start < end
                {
                    current.links.push(Link { start, end, target });
                }
            }
            Html::Hidden => {}
            Html::Literal => self.text(raw, range)?,
        }
        Some(())
    }

    /// The end of a Markdown, HTML or image link: its text becomes a link.
    fn end_link(&mut self) {
        self.image_link = false;
        self.html.link = false;
        if let (Some((start, target)), Some(block)) =
            (self.pending_link.take(), self.active.as_mut())
        {
            let end = block.text.text.len() as u32;
            if start < end {
                block.links.push(Link { start, end, target });
            }
        }
    }

    /// An image without alternative text shows its file name instead, so that
    /// it stays visible and, as a link, can be opened.
    fn image_end(&mut self, range: Range<usize>) -> Option<()> {
        let decoded = self.decoded;
        let image_link = self.image_link;
        let target = self
            .pending_link
            .as_ref()
            .filter(|_| image_link)
            .map(|(_, target)| target.clone());
        let linked = self.pending_link.is_some();
        let flags = self.flags();
        let start = self.image_start;
        let current = self.current()?;
        if current.text.text.len() == start {
            let name = image_name(target.as_deref().unwrap_or_default());
            let role = if linked { STYLE_LINK } else { STYLE_PLAIN };
            // The name is not source text: it maps onto the image's end.
            append(current, decoded, &name, range.end..range.end, role, flags)?;
        }
        if image_link {
            self.end_link();
        }
        Some(())
    }

    /// A GitHub alert (`> [!NOTE]`) opens with its kind as a bold first line.
    fn alert(&mut self, kind: BlockQuoteKind, range: Range<usize>) -> Option<()> {
        let label = match kind {
            BlockQuoteKind::Note => "Note",
            BlockQuoteKind::Tip => "Tip",
            BlockQuoteKind::Important => "Important",
            BlockQuoteKind::Warning => "Warning",
            BlockQuoteKind::Caution => "Caution",
        };
        let text = self.decoded.text.get(range.clone())?;
        let marker = text
            .find("[!")
            .and_then(|at| Some(range.start + at..range.start + at + text[at..].find(']')? + 1))
            .unwrap_or(range.start..range.start);
        let mut block = self.block(BLOCK_QUOTE, 0, self.origin);
        append(&mut block, self.decoded, label, marker, STYLE_PLAIN, 1)?;
        self.page.blocks.push(block);
        Some(())
    }

    fn block(&self, kind: u16, level: u8, source: u64) -> Block {
        block(kind, self.depth(), level, self.revision, source)
    }

    /// The paragraph-like block receiving inline text; created on demand.
    fn current(&mut self) -> Option<&mut Block> {
        if self.active.is_none() {
            let block = self.text_block()?;
            self.active = Some(block);
        }
        self.active.as_mut()
    }

    /// The first text block of a list item carries its marker: the host's
    /// bullet for unordered items, or the displayed number of an ordered item
    /// (a paragraph, so no bullet is added). Later blocks of the same item are
    /// paragraphs at the item's depth.
    fn text_block(&mut self) -> Option<Block> {
        let mut number = None;
        let kind = match self.containers.last_mut() {
            Some(Container::Item {
                label,
                marker,
                first,
            }) if *first => {
                *first = false;
                number = label
                    .as_ref()
                    .map(|label| (format!("{label} "), marker.clone()));
                if number.is_some() {
                    BLOCK_PARAGRAPH
                } else {
                    BLOCK_LIST_ITEM
                }
            }
            Some(Container::Quote) => BLOCK_QUOTE,
            Some(Container::Item { .. }) | None => BLOCK_PARAGRAPH,
        };
        let mut block = self.block(kind, 0, self.origin);
        if let Some((text, marker)) = number {
            append(&mut block, self.decoded, &text, marker, STYLE_PLAIN, 0)?;
        }
        Some(block)
    }

    /// A non-text block opening an ordered item keeps the item's number on a
    /// short line of its own; an unordered item then shows no bullet.
    fn child_block(&mut self) -> Option<()> {
        let mut number = None;
        if let Some(Container::Item {
            label,
            marker,
            first,
        }) = self.containers.last_mut()
            && *first
        {
            *first = false;
            number = label
                .as_ref()
                .map(|label| (format!("{label} "), marker.clone()));
        }
        if let Some((text, marker)) = number {
            let mut block = self.block(BLOCK_PARAGRAPH, 0, self.origin);
            append(&mut block, self.decoded, &text, marker, STYLE_PLAIN, 0)?;
            self.page.blocks.push(block);
        }
        Some(())
    }

    fn flush(&mut self) {
        // Inline HTML styles and an unclosed `<a href>` end with their block, as
        // they do in a browser; a Markdown link never crosses a block.
        if self.html.link {
            self.end_link();
        }
        self.html = HtmlStyles::default();
        if let Some(mut block) = self
            .active
            .take()
            .filter(|b| !b.text.text.is_empty() || b.table.is_some())
        {
            inline::link_block(&mut block);
            self.page.blocks.push(block);
        }
    }

    fn reset(&mut self) {
        self.active = None;
        self.containers.clear();
        self.lists.clear();
        self.strong = 0;
        self.emphasis = 0;
        self.strike = 0;
        self.images = 0;
        self.html = HtmlStyles::default();
        self.image_link = false;
        self.image_start = 0;
        self.columns.clear();
        self.wide = false;
        self.cell = 0;
        self.pending_link = None;
        self.html_block = None;
    }

    /// Source text as one readable paragraph with exact anchors.
    fn literal(&mut self, range: Range<usize>) -> Option<()> {
        let text = self.decoded.text.get(range.clone())?;
        let end = range.start + text.trim_end_matches('\n').len();
        if end > range.start {
            let block = fragment(self.decoded, self.revision, range.start..end)?;
            self.page.blocks.push(block);
        }
        Some(())
    }
}

/// The file name an image without alternative text shows: the last path
/// segment of its source, or "image".
fn image_name(target: &str) -> String {
    let path = target.split(['?', '#']).next().unwrap_or_default();
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    if name.is_empty() {
        "image".into()
    } else {
        name.into()
    }
}

/// The ordered-list marker (`12.` or `3)`) at the start of an item, with its
/// delimiter; an empty range when the item has no numeric marker there.
fn item_marker(text: &str, start: usize) -> (Range<usize>, char) {
    let rest = text.get(start..).unwrap_or_default();
    let body = rest.trim_start_matches([' ', '\t']);
    let at = start + (rest.len() - body.len());
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    match body.as_bytes().get(digits) {
        Some(&delimiter @ (b'.' | b')')) if digits > 0 => {
            (at..at + digits + 1, char::from(delimiter))
        }
        _ => (start..start, '.'),
    }
}

/// A decoded text range as one plain paragraph with every exact anchor.
pub(crate) fn fragment(decoded: &Decoded, revision: u64, range: Range<usize>) -> Option<Block> {
    let first = decoded
        .anchors
        .partition_point(|a| (a.text_offset as usize) < range.start);
    let last = decoded
        .anchors
        .partition_point(|a| (a.text_offset as usize) <= range.end);
    let anchors: Vec<Anchor> = decoded
        .anchors
        .get(first..last)?
        .iter()
        .map(|a| Anchor {
            text_offset: a.text_offset - range.start as u32,
            source_offset: a.source_offset,
        })
        .collect();
    let offset = anchors.first()?.source_offset;
    let length = anchors.last()?.source_offset.checked_sub(offset)?;
    Some(Block {
        kind: BLOCK_PARAGRAPH,
        depth: 0,
        heading_level: 0,
        links: Vec::new(),
        table: None,
        strikethrough: None,
        text: TextPage {
            revision,
            source: SourceRange { offset, length },
            text: decoded.text.get(range)?.to_owned(),
            spans: Vec::new(),
            anchors,
            has_before: offset != 0,
            has_after: false,
            partial_line: false,
        },
    })
}

fn block(kind: u16, depth: u8, level: u8, revision: u64, source: u64) -> Block {
    Block {
        kind,
        depth,
        heading_level: level,
        links: Vec::new(),
        table: None,
        strikethrough: None,
        text: TextPage {
            revision,
            source: SourceRange {
                offset: source,
                length: 0,
            },
            text: String::new(),
            spans: Vec::new(),
            anchors: vec![Anchor {
                text_offset: 0,
                source_offset: source,
            }],
            has_before: source != 0,
            has_after: false,
            partial_line: false,
        },
    }
}

fn append(
    block: &mut Block,
    decoded: &Decoded,
    rendered: &str,
    range: Range<usize>,
    role: u16,
    flags: u8,
) -> Option<()> {
    if rendered.is_empty() {
        return Some(());
    }
    // Numeric character references are decoded after the source substitution:
    // display controls and bidirectional overrides like raw source ones.
    let rendered = decode::visible_text(rendered);
    let rendered = rendered.as_ref();
    let raw = decoded.text.get(range.clone())?;
    let exact = if raw == rendered {
        Some(range.start)
    } else if role == STYLE_CODE {
        // Code spans display each line ending as a space; both are one byte,
        // so the displayed scalars still map exactly onto source scalars.
        raw.find(rendered)
            .or_else(|| {
                raw.contains('\n')
                    .then(|| raw.replace('\n', " ").find(rendered))
                    .flatten()
            })
            .map(|at| range.start + at)
    } else if raw.strip_prefix('\\') == Some(rendered) {
        Some(range.start + 1)
    } else {
        None
    };
    let start = exact.unwrap_or(range.start);
    let end = exact.map_or(range.end, |start| start + rendered.len());
    let source_start = decoded.source_at(start)?;
    let source_end = decoded.source_at(end)?;
    let text = &mut block.text;
    let base = text.text.len() as u32;
    if base == 0 {
        text.source.offset = source_start;
        text.anchors[0].source_offset = source_start;
    }
    // A removed marker creates two source choices at one displayed boundary.
    // Keep the previous exact boundary; never fabricate/interpolate an offset.
    text.text.push_str(rendered);
    if let Some(exact) = exact {
        // An exact rendering repeats decoded scalars one to one, so the decoded
        // anchors after `exact` are its boundaries in order: step through them
        // instead of searching once per scalar.
        let mut index = decoded
            .anchors
            .binary_search_by_key(&(exact as u32), |a| a.text_offset)
            .ok()?;
        for (at, ch) in rendered.char_indices() {
            let end = exact + at + ch.len_utf8();
            index += 1;
            let anchor = decoded
                .anchors
                .get(index)
                .filter(|anchor| anchor.text_offset as usize == end)?;
            text.anchors.push(Anchor {
                text_offset: base + (end - exact) as u32,
                source_offset: anchor.source_offset,
            });
        }
    } else {
        // Entities and normalized code can map multiple source scalars to one
        // displayed span. Only event endpoints are exact; no guessed interior.
        text.anchors.push(Anchor {
            text_offset: text.text.len() as u32,
            source_offset: source_end,
        });
    }
    text.source.length = source_end.checked_sub(text.source.offset)?;
    if flags & 8 != 0 {
        let ranges = block.strikethrough.get_or_insert_with(Vec::new);
        if let Some(last) = ranges.last_mut().filter(|last| last.end == base) {
            last.end = text.text.len() as u32;
        } else {
            ranges.push(TextRange {
                start: base,
                end: text.text.len() as u32,
            });
        }
    }
    if role != STYLE_PLAIN || flags & 7 != 0 {
        let end = text.text.len() as u32;
        // Adjacent events with one style (each fenced-code line, say) share a
        // span, keeping dense documents within the public span/item budgets.
        if let Some(last) = text
            .spans
            .last_mut()
            .filter(|last| last.end == base && last.role == role && last.flags == flags & 7)
        {
            last.end = end;
        } else {
            text.spans.push(Span {
                start: base,
                end,
                role,
                flags: flags & 7,
            });
        }
    }
    Some(())
}

#[cfg(test)]
#[path = "build_tests.rs"]
mod tests;
