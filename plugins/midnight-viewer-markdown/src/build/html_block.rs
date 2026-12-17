//! CommonMark HTML blocks as an inert document fragment. Nothing is executed or
//! fetched, and no Markdown is parsed inside, as CommonMark specifies.
//!
//! The inline allowlist ([`inline::html`]) applies: formatting tags become styles,
//! `<br>` a line break, `<a href>` and `<img>` links, layout tags and comments are
//! hidden, and any other tag stays literal text. Block markup adds structure:
//! `<p>`, `<div>`, `<details>` and similar end a paragraph, `<h1>` to `<h6>` are
//! headings, `<ul>`/`<ol>`/`<li>` list items, `<blockquote>` a quote, `<pre>` a
//! code block, `<hr>` a rule and `<table>` rows table rows. Whitespace collapses
//! as in a browser outside `<pre>`, and character references are decoded.
//! `<script>`, `<style>` and `<textarea>` blocks keep their source text.
use super::{Builder, Container, append};
use crate::{
    decode::Decoded,
    fence,
    inline::{self, Html, Tag},
};
use midnight_plugin_sdk::api::{document::*, viewer::STYLE_PLAIN};
use std::ops::Range;

/// Markup that ends a paragraph, opened or closed.
const BREAKS: &[&str] = &[
    "address",
    "article",
    "aside",
    "caption",
    "center",
    "details",
    "dialog",
    "dd",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "header",
    "hgroup",
    "legend",
    "main",
    "menu",
    "nav",
    "p",
    "section",
    "summary",
];

/// Table markup that only groups rows or columns.
const TABLE_PARTS: &[&str] = &["thead", "tbody", "tfoot", "colgroup", "col"];

/// `<script>`, `<style>` and `<textarea>` blocks (CommonMark HTML block type
/// 1, apart from `<pre>`) are shown as their source text.
pub(super) fn shown_as_source(text: &str) -> bool {
    fence::html_type_one(text.trim_start_matches([' ', '\t'])).is_some_and(|name| name != "pre")
}

/// The lines of one HTML block as the parser gives them: container prefixes
/// (`> `, list indentation) are not part of them.
pub(super) struct Lines {
    text: String,
    segments: Vec<Segment>,
    /// The builder's open containers and lists when the block started; what
    /// the block opens closes with it.
    containers: usize,
    lists: usize,
}

struct Segment {
    /// Start in [`Lines::text`].
    at: usize,
    length: usize,
    /// The decoded text range of the line.
    range: Range<usize>,
    /// The line is the decoded text of its range, so each position maps.
    exact: bool,
}

impl Lines {
    pub(super) fn new(builder: &Builder<'_>) -> Self {
        Self {
            text: String::new(),
            segments: Vec::new(),
            containers: builder.containers.len(),
            lists: builder.lists.len(),
        }
    }

    pub(super) fn push(&mut self, decoded: &Decoded, text: &str, range: Range<usize>) {
        let exact = decoded.text.get(range.clone()) == Some(text);
        self.segments.push(Segment {
            at: self.text.len(),
            length: text.len(),
            range,
            exact,
        });
        self.text.push_str(text);
    }

    /// The decoded text range of a range of [`Self::text`]. Inside one line it
    /// is exact; a range across lines maps its endpoints.
    fn source(&self, range: Range<usize>) -> Range<usize> {
        let start = self.position(
            self.segments.partition_point(|s| s.at <= range.start),
            range.start,
        );
        let end = self.position(
            self.segments.partition_point(|s| s.at < range.end),
            range.end,
        );
        start..end.max(start)
    }

    fn position(&self, after: usize, at: usize) -> usize {
        let Some(segment) = after
            .checked_sub(1)
            .and_then(|index| self.segments.get(index))
        else {
            return self
                .segments
                .first()
                .map_or(0, |segment| segment.range.start);
        };
        let offset = at.saturating_sub(segment.at).min(segment.length);
        if segment.exact {
            segment.range.start + offset
        } else if offset == segment.length {
            segment.range.end
        } else {
            segment.range.start
        }
    }

    /// `range` split at line boundaries, so each piece maps exactly. Only the
    /// lines it covers are visited: a word costs no walk over the block.
    fn pieces(&self, range: Range<usize>) -> impl Iterator<Item = Range<usize>> + '_ {
        // The lines are contiguous: skip those that end before the range.
        let first = self
            .segments
            .partition_point(|segment| segment.at + segment.length <= range.start);
        self.segments[first..]
            .iter()
            .take_while(move |segment| segment.at < range.end)
            .map(move |segment| {
                segment.at.max(range.start)..(segment.at + segment.length).min(range.end)
            })
            .filter(|piece| !piece.is_empty())
    }
}

enum Token {
    Text(Range<usize>),
    Tag(Range<usize>),
}

/// Text and tags; comments, declarations, processing instructions and CDATA
/// are dropped. A `<` that does not start markup is text.
fn tokens(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut plain = 0;
    let mut at = 0;
    while let Some(found) = text[at..].find('<') {
        let start = at + found;
        match markup(&text[start..]) {
            Some((length, tag)) => {
                if plain < start {
                    tokens.push(Token::Text(plain..start));
                }
                if tag {
                    tokens.push(Token::Tag(start..start + length));
                }
                plain = start + length;
                at = plain;
            }
            None => at = start + 1,
        }
    }
    if plain < text.len() {
        tokens.push(Token::Text(plain..text.len()));
    }
    tokens
}

/// The length of the markup that starts `rest` (at a `<`) and whether it is a
/// tag. Unterminated comments and declarations run to the end of the block.
fn markup(rest: &str) -> Option<(usize, bool)> {
    for (open, close) in [
        ("<!--", "-->"),
        ("<![CDATA[", "]]>"),
        ("<?", ">"),
        ("<!", ">"),
    ] {
        if let Some(body) = rest.strip_prefix(open) {
            let end = body
                .find(close)
                .map_or(rest.len(), |at| open.len() + at + close.len());
            return Some((end, false));
        }
    }
    let bytes = rest.as_bytes();
    let name = if bytes.get(1) == Some(&b'/') { 2 } else { 1 };
    if !bytes.get(name).is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    let mut quote = None;
    for (index, &byte) in bytes.iter().enumerate().skip(name) {
        match quote {
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if matches!(byte, b'"' | b'\'') => quote = Some(byte),
            None if byte == b'>' => return Some((index + 1, true)),
            None if byte == b'<' => return None,
            None => {}
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    List,
    Item,
    Quote,
}

#[derive(Default)]
struct Table {
    /// The first row's cell count, which every later row keeps, as in GFM.
    columns: Option<usize>,
    /// More columns than the API describes: rows are lines of tab-separated
    /// cells.
    wide: bool,
    rows: usize,
    /// The first row is a header row even without `<th>`, so that a table
    /// right after another starts a table of its own.
    separate: bool,
    row: bool,
    cell: bool,
    cells: usize,
    /// The open cell is a `<th>` outside the header row, shown bold.
    bold: bool,
    /// Tables nested in a cell are read as that cell's text.
    nested: usize,
}

#[derive(Default)]
struct State {
    /// Whitespace not yet shown: one space before the next visible text.
    space: Option<Range<usize>>,
    pre: u8,
    /// A line ending right after `<pre>` is not shown.
    pre_start: bool,
    table: Option<Table>,
    /// The lists, items and quotes this block opened.
    open: Vec<Open>,
}

impl State {
    /// A table row is open: its cell, or the markup between its cells.
    fn in_row(&self) -> bool {
        self.table.as_ref().is_some_and(|table| table.row)
    }
}

impl Builder<'_> {
    /// Render the HTML block's lines once the parser has given all of them.
    pub(super) fn html_block_end(&mut self, lines: Lines) -> Option<()> {
        let mut state = State::default();
        for token in tokens(&lines.text) {
            match token {
                Token::Text(range) => self.html_text(&lines, &mut state, range)?,
                Token::Tag(range) => self.html_tag(&lines, &mut state, range)?,
            }
        }
        let end = lines.segments.last().map_or(0, |segment| segment.range.end);
        self.html_row_end(&mut state, end)?;
        self.flush();
        self.containers.truncate(lines.containers);
        self.lists.truncate(lines.lists);
        Some(())
    }

    fn html_text(&mut self, lines: &Lines, state: &mut State, range: Range<usize>) -> Option<()> {
        let text = &lines.text[range.clone()];
        if state.pre > 0 {
            for mut piece in lines.pieces(range) {
                if std::mem::take(&mut state.pre_start)
                    && lines.text[piece.clone()].starts_with('\n')
                {
                    piece.start += 1;
                }
                self.html_words(lines, piece)?;
            }
            return Some(());
        }
        if state.table.as_ref().is_some_and(|table| !table.cell) {
            // Text between a table's cells: whitespace, or a caption-like line
            // that ends the row.
            if text.trim_ascii().is_empty() {
                return Some(());
            }
            let at = lines.source(range.clone()).start;
            self.html_row_end(state, at)?;
        }
        let mut start = range.start;
        let bytes = lines.text.as_bytes();
        while start < range.end {
            let space = bytes[start].is_ascii_whitespace();
            let length = bytes[start..range.end]
                .iter()
                .take_while(|byte| byte.is_ascii_whitespace() == space)
                .count();
            let run = start..start + length;
            if space {
                state.space.get_or_insert_with(|| lines.source(run));
            } else {
                self.html_space(state)?;
                self.html_words(lines, run)?;
            }
            start += length;
        }
        Some(())
    }

    /// Show pending whitespace as one space, unless the block is empty or
    /// already ends with whitespace.
    fn html_space(&mut self, state: &mut State) -> Option<()> {
        if let Some(space) = state.space.take()
            && self.active.as_ref().is_some_and(|block| {
                !block.text.text.is_empty() && !block.text.text.ends_with(char::is_whitespace)
            })
        {
            self.text(" ", space)?;
        }
        Some(())
    }

    /// Text shown as written, with character references decoded.
    fn html_words(&mut self, lines: &Lines, range: Range<usize>) -> Option<()> {
        for piece in lines.pieces(range) {
            let text = &lines.text[piece.clone()];
            let mut plain = 0;
            let mut at = 0;
            while let Some(found) = text[at..].find('&') {
                let start = at + found;
                match inline::reference(&text[start..]) {
                    Some((length, decoded)) => {
                        if plain < start {
                            let range = piece.start + plain..piece.start + start;
                            self.text(&text[plain..start], lines.source(range))?;
                        }
                        let range = piece.start + start..piece.start + start + length;
                        self.text(&decoded, lines.source(range))?;
                        plain = start + length;
                        at = plain;
                    }
                    None => at = start + 1,
                }
            }
            if plain < text.len() {
                let range = piece.start + plain..piece.end;
                self.text(&text[plain..], lines.source(range))?;
            }
        }
        Some(())
    }

    fn html_tag(&mut self, lines: &Lines, state: &mut State, range: Range<usize>) -> Option<()> {
        let raw = &lines.text[range.clone()];
        let source = lines.source(range);
        // `tokens` gives only text that is a tag.
        let Some(tag) = inline::tag(raw) else {
            return self.text(raw, source);
        };
        let (name, closing) = (tag.name.as_str(), tag.closing);
        if state.pre > 0 && name != "pre" && is_block(name) {
            return Some(());
        }
        if matches!(name, "table" | "tr" | "td" | "th") || TABLE_PARTS.contains(&name) {
            return self.html_table(&tag, state, source);
        }
        if state.in_row() && (is_block(name) || name == "br") {
            // A cell holds one line of text: its block markup separates words.
            // Between a row's cells, as in a browser, block markup does not end
            // the row, whose block is still being built.
            state.space.get_or_insert(source);
            return Some(());
        }
        match name {
            name if BREAKS.contains(&name) => self.html_break(state),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.html_break(state);
                if !closing {
                    self.child_block()?;
                    let level = name[1..].parse().ok()?;
                    let at = self.decoded.source_at(source.start)?;
                    self.active = Some(self.block(BLOCK_HEADING, level, at));
                }
            }
            "ul" | "ol" if !closing => {
                self.html_break(state);
                self.child_block()?;
                // A browser reads the digits after any whitespace, so an
                // unquoted `start=3/` is 3 too.
                let start = inline::attribute(tag.attributes, "start")
                    .and_then(|start| {
                        let start = start.trim_start();
                        let digits = start.bytes().take_while(u8::is_ascii_digit).count();
                        start[..digits].parse().ok()
                    })
                    .unwrap_or(1);
                self.lists.push((name == "ol").then_some(start));
                state.open.push(Open::List);
            }
            "ul" | "ol" => {
                self.html_break(state);
                self.html_close(state, Open::List);
            }
            "li" => {
                self.html_break(state);
                if state.open.last() == Some(&Open::Item) {
                    self.html_close(state, Open::Item);
                }
                if !closing {
                    let label = match (state.open.last(), self.lists.last_mut()) {
                        (Some(Open::List), Some(Some(next))) => {
                            let number = *next;
                            *next = next.saturating_add(1);
                            Some(format!("{number}."))
                        }
                        _ => None,
                    };
                    self.containers.push(Container::Item {
                        label,
                        marker: source,
                        first: true,
                    });
                    state.open.push(Open::Item);
                }
            }
            "blockquote" => {
                self.html_break(state);
                if closing {
                    self.html_close(state, Open::Quote);
                } else {
                    self.child_block()?;
                    self.containers.push(Container::Quote);
                    state.open.push(Open::Quote);
                }
            }
            "pre" => {
                self.html_break(state);
                if closing {
                    state.pre = state.pre.saturating_sub(1);
                } else {
                    state.pre = state.pre.saturating_add(1);
                    state.pre_start = true;
                    self.child_block()?;
                    let at = self.decoded.source_at(source.start)?;
                    self.active = Some(self.block(BLOCK_CODE, 0, at));
                }
            }
            "hr" => {
                self.html_break(state);
                self.child_block()?;
                let at = self.decoded.source_at(source.start)?;
                let rule = self.block(BLOCK_RULE, 0, at);
                self.page.blocks.push(rule);
            }
            _ => {
                let html = tag.html();
                match html {
                    Html::Break => state.space = None,
                    // Whitespace before a closing tag or hidden markup stays
                    // pending: it belongs after the styled or linked text.
                    Html::Style(_, false) | Html::LinkClose | Html::Hidden => {}
                    _ => self.html_space(state)?,
                }
                self.inline_html(html, raw, source)?;
            }
        }
        Some(())
    }

    /// The end of a paragraph: what follows starts a new block.
    fn html_break(&mut self, state: &mut State) {
        self.flush();
        state.space = None;
    }

    /// Close the innermost open `kind` and what this block opened inside it.
    fn html_close(&mut self, state: &mut State, kind: Open) {
        let Some(at) = state.open.iter().rposition(|open| *open == kind) else {
            return;
        };
        for open in state.open.drain(at..).rev() {
            match open {
                Open::List => {
                    self.lists.pop();
                }
                Open::Item | Open::Quote => {
                    self.containers.pop();
                }
            }
        }
    }

    fn html_table(&mut self, tag: &Tag<'_>, state: &mut State, source: Range<usize>) -> Option<()> {
        let (name, closing) = (tag.name.as_str(), tag.closing);
        if TABLE_PARTS.contains(&name) {
            return Some(());
        }
        let Some(table) = state.table.as_mut() else {
            // Rows and cells outside a table separate text; a table starts one.
            match name {
                "table" if !closing => {
                    self.html_break(state);
                    self.child_block()?;
                    let separate = self
                        .page
                        .blocks
                        .last()
                        .is_some_and(|block| block.table.is_some());
                    state.table = Some(Table {
                        separate,
                        ..Table::default()
                    });
                }
                "tr" => self.html_break(state),
                _ => {
                    state.space.get_or_insert(source);
                }
            }
            return Some(());
        };
        if table.nested > 0 || (name == "table" && !closing && table.cell) {
            match (name, closing) {
                ("table", false) => table.nested += 1,
                ("table", true) => table.nested = table.nested.saturating_sub(1),
                _ => {}
            }
            state.space.get_or_insert(source);
            return Some(());
        }
        match (name, closing) {
            ("table", false) => {}
            ("table", true) => {
                self.html_row_end(state, source.start)?;
                state.table = None;
                self.html_break(state);
            }
            ("tr", _) => {
                self.html_row_end(state, source.start)?;
                if !closing {
                    self.html_row_start(state, source.start)?;
                }
            }
            (_, true) => self.html_cell_end(state),
            (_, false) => {
                // A cell starts a row when none is open, or when the open row's
                // block has ended, so that the cell always has a row to join.
                if !table.row || self.active.is_none() {
                    self.html_row_end(state, source.start)?;
                    self.html_row_start(state, source.start)?;
                }
                self.html_cell_end(state);
                let alignment = match inline::attribute(tag.attributes, "align")
                    .map(|align| align.trim().to_ascii_lowercase())
                    .as_deref()
                {
                    Some("center") => TABLE_ALIGN_CENTER,
                    Some("right") => TABLE_ALIGN_RIGHT,
                    _ => TABLE_ALIGN_LEFT,
                };
                self.html_cell_start(state, name == "th", alignment, source.start)?;
            }
        }
        Some(())
    }

    fn html_row_start(&mut self, state: &mut State, at: usize) -> Option<()> {
        self.html_break(state);
        let table = state.table.as_mut()?;
        let source = self.decoded.source_at(at)?;
        let mut row = self.block(BLOCK_PARAGRAPH, 0, source);
        row.table = (!table.wide).then(|| TableRow {
            cells: Vec::new(),
            header: false,
        });
        self.active = Some(row);
        table.row = true;
        table.cells = 0;
        Some(())
    }

    fn html_cell_start(
        &mut self,
        state: &mut State,
        header: bool,
        alignment: u8,
        at: usize,
    ) -> Option<()> {
        state.space = None;
        let table = state.table.as_mut()?;
        let column = table.cells;
        table.cells += 1;
        table.cell = true;
        let decoded = self.decoded;
        let row = self.active.as_mut()?;
        if table.columns.is_some_and(|columns| column >= columns) {
            // A cell past the first row's columns joins the last cell.
            state.space = Some(at..at);
        } else {
            if column != 0 {
                append(row, decoded, "\t", at..at, STYLE_PLAIN, 0)?;
            } else if row.text.text.is_empty() {
                row.text.source.offset = decoded.source_at(at)?;
                row.text.anchors[0].source_offset = row.text.source.offset;
            }
            let start = row.text.text.len() as u32;
            if let Some(cells) = row.table.as_mut() {
                cells.cells.push(TableCell {
                    start,
                    end: start,
                    alignment,
                });
            }
        }
        let first = table.rows == 0 && !table.wide;
        if header && first {
            if let Some(cells) = row.table.as_mut() {
                cells.header = true;
            }
        } else if header {
            table.bold = true;
            self.html.strong = self.html.strong.saturating_add(1);
        }
        Some(())
    }

    fn html_cell_end(&mut self, state: &mut State) {
        let Some(table) = state.table.as_mut().filter(|table| table.cell) else {
            return;
        };
        table.cell = false;
        if std::mem::take(&mut table.bold) {
            self.html.strong = self.html.strong.saturating_sub(1);
        }
        state.space = None;
        if let Some(row) = self.active.as_mut() {
            let end = row.text.text.len() as u32;
            if let Some(cell) = row.table.as_mut().and_then(|cells| cells.cells.last_mut()) {
                cell.end = end;
            }
        }
    }

    /// End the open row: the first row sets the column count, later rows are
    /// padded to it with empty cells.
    fn html_row_end(&mut self, state: &mut State, at: usize) -> Option<()> {
        if !state.in_row() {
            return Some(());
        }
        self.html_cell_end(state);
        let table = state.table.as_mut()?;
        table.row = false;
        if table.cells == 0 {
            // A row without cells (`<tr></tr>`, or text before a row's first
            // cell) sets no columns and is no table row, which the API requires
            // to have a cell: any text it has is a paragraph.
            if let Some(row) = self.active.as_mut() {
                row.table = None;
            }
            self.html_break(state);
            return Some(());
        }
        let decoded = self.decoded;
        let count = self
            .active
            .as_ref()
            .and_then(|row| row.table.as_ref())
            .map(|cells| cells.cells.len());
        if let (Some(count), Some(row)) = (count, self.active.as_mut()) {
            match table.columns {
                None if count > MAX_TABLE_COLUMNS => {
                    table.wide = true;
                    row.table = None;
                }
                None => row.table.as_mut()?.header |= table.separate,
                Some(columns) => {
                    for column in count..columns {
                        if column != 0 {
                            append(row, decoded, "\t", at..at, STYLE_PLAIN, 0)?;
                        }
                        let start = row.text.text.len() as u32;
                        row.table.as_mut()?.cells.push(TableCell {
                            start,
                            end: start,
                            alignment: TABLE_ALIGN_LEFT,
                        });
                    }
                }
            }
        }
        table.columns.get_or_insert(table.cells);
        table.rows += 1;
        self.html_break(state);
        Some(())
    }
}

/// Markup with block structure, ignored inside `<pre>` and in a table row.
fn is_block(name: &str) -> bool {
    BREAKS.contains(&name)
        || matches!(
            name,
            "h1" | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "ul"
                | "ol"
                | "li"
                | "blockquote"
                | "pre"
                | "hr"
        )
}

#[cfg(test)]
#[path = "html_block_tests.rs"]
mod tests;
