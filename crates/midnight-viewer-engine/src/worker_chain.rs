//! Byte-capped text replies joined to the line budget of their request.
//!
//! The engine asks a Text or Source provider for the viewport's rows plus its retained
//! guards (`page_viewport`). A provider may stop earlier at a byte budget of its own: the
//! basic and source viewers send at most about 8 KiB per page. Rows of a few hundred bytes
//! then give a page barely taller than the viewport, or shorter, and scrolling across it
//! loses travel, jumps and shows cut rows as lines. Such a reply is held back here, the
//! contiguous next range is requested, and the joined page reaches the worker as the one
//! reply to the original request: positions, motion and raster continuity are unchanged.
//!
//! A refill asks for the rows around the camera, and the shown page already holds most of
//! them: the page moves a little each time the camera nears its edge. Such a request reads
//! only the rows past the page's edge, and its reply is joined to the rows the page holds
//! (`Worker::overlap`), as the reply to a byte-capped read is joined to the next range.
//!
//! A joined page stays within its budget (`Budget`, `fit`): one text layout, or for a page of
//! unwrapped Text or Source rows, which is laid out in row groups that a refill shares with
//! the shown page (`TextRenderer::layout_rows`), the rows it holds of the shown page and at
//! most one layout's worth more, so that such a page grows to hold the prepared screens
//! however long its rows are. Before the renderer bounded its shaping runs, whose glyph
//! clusters keep their offset in 16 bits (parley 0.11, `ClusterData::text_offset`), every
//! byte past 64 KiB of a page mapped to the wrong glyph: the caret of offset 72,000 of a
//! 73,200-byte page lay on the page's end, a row too low, and refills placed on it lost
//! travel.
use super::*;

#[path = "worker_document_chain.rs"]
mod document;
#[cfg(test)]
pub(crate) use document::join as document_join;

/// The most bytes one joined page lays out, tabs expanded (`viewport::PAGE_BYTES`).
pub(super) const JOIN_BYTES: usize = crate::viewport::PAGE_BYTES;
/// The most color spans one layout takes (`midnight_viewer_render`'s span limit).
pub(super) const JOIN_SPANS: usize = crate::viewport::PAGE_SPANS;
/// Ranges read for one request at most, however little each one holds.
const JOIN_READS: u8 = 16;
/// First request ID a test worker without a plugin session gives a chained read.
#[cfg(test)]
pub(super) const CHAINED_ID: u64 = 1 << 40;

/// One request whose reply is still being joined. The worker knows only `logical`; the
/// events of `physical`, the range read last, are translated to it.
pub(super) struct Chain {
    logical: u64,
    physical: u64,
    viewport: messages::Viewport,
    /// The rows read so far, joined; with the rows of the shown page before a forward
    /// request's reads.
    page: Option<viewer::TextPage>,
    /// A backward request's rows of the shown page (`Worker::overlap`), which follow the
    /// rows it reads. They join those once, when the chain finishes (`Chain::take`): a page
    /// of row groups holds up to `MAX_ROWS_BYTES` with an anchor per character, and joining
    /// each read of about 8 KiB before them copied all of it again.
    seed: Option<viewer::TextPage>,
    /// The edge flags of the reads joined before `seed`: the newest one's, and whether an
    /// older one's was set. Joined one by one before the seed, as each read arrives, the
    /// page's flag would have kept those (`Chain::take`).
    partial: (bool, bool),
    /// What `page` and `seed` take together (`Measure`); the default without either.
    measure: Measure,
    /// The range read last of a backward chain may start inside a row.
    cut_start: bool,
    /// Ranges read so far; the last one added no byte, or filled the layout, when `stalled`.
    reads: u8,
    stalled: bool,
    /// The request's first part came from the shown page (`Worker::overlap`).
    seeded: bool,
    /// What the joined page may hold (`Budget`).
    budget: Budget,
    /// The range read after that part did not continue it: read the whole request.
    whole: bool,
}

impl Chain {
    fn parts(&self) -> Parts<'_> {
        Parts([self.page.as_ref(), self.seed.as_ref()])
    }

    /// The page the chain holds: the rows it read, then the seed's. Joining each read to
    /// the seed as it arrived, the edge flag of `join` would have ended as the newest
    /// read's, or the seed's cut end with the flag of any older read or of the seed.
    fn take(&mut self) -> Option<viewer::TextPage> {
        match (self.page.take(), self.seed.take()) {
            (Some(page), Some(seed)) => {
                let (newest, older) = self.partial;
                let cut_end = seed.has_after && !seed.text.ends_with('\n');
                let partial = newest || (cut_end && (older || seed.partial_line));
                let mut joined = join(page, seed);
                joined.partial_line = partial;
                Some(joined)
            }
            (page, seed) => page.or(seed),
        }
    }
}

/// Text chains, and the document chains of `worker_document_chain.rs`.
#[derive(Default)]
pub(super) struct Chains(Vec<Chain>, document::DocumentChains);

/// What one joined page may hold. A page is one layout of at most `JOIN_BYTES` and
/// `JOIN_SPANS`, except a page of unwrapped rows (`Worker::row_pages`): laid out in row
/// groups that a refill shares with the shown page, it holds the shown page's rows (`seed`)
/// and at most one layout's worth more, up to the row groups' limits, and no row it reads
/// grows past one layout.
#[derive(Clone, Copy, Debug)]
pub(super) struct Budget {
    bytes: usize,
    spans: usize,
    rows: bool,
}

impl Budget {
    /// The budget of a request whose first part `seed` takes `measure`.
    pub(super) fn new(rows: bool, seed: Option<(&viewer::TextPage, Measure)>) -> Self {
        let (bytes, spans) = seed
            .filter(|_| rows)
            .map_or((0, 0), |(seed, measure)| (measure.bytes, seed.spans.len()));
        Self {
            bytes: if rows {
                (bytes + JOIN_BYTES).min(midnight_viewer_render::MAX_ROWS_BYTES)
            } else {
                JOIN_BYTES
            },
            spans: if rows {
                (spans + JOIN_SPANS).min(midnight_viewer_render::MAX_ROWS_SPANS)
            } else {
                JOIN_SPANS
            },
            rows,
        }
    }

    /// The colour spans of the row a read in this direction continues (`open_row`).
    fn open_row_spans(parts: Parts<'_>, backwards: bool) -> usize {
        let row = Self::open_row(parts, backwards);
        let mut spans = 0;
        if backwards {
            let mut offset = 0;
            for part in parts.iter() {
                if row <= offset {
                    break;
                }
                spans += part
                    .spans
                    .partition_point(|span| span.start as usize + offset < row);
                offset += part.text.len();
            }
        } else {
            let start = parts.len() - row;
            let mut offset = parts.len();
            for part in parts.iter().rev() {
                offset -= part.text.len();
                spans += part.spans.len()
                    - part
                        .spans
                        .partition_point(|span| span.end as usize + offset <= start);
                if offset <= start {
                    break;
                }
            }
        }
        spans
    }

    /// The bytes of the row a read in this direction continues: after the page's last
    /// line break, or before its first one for a backward read.
    fn open_row(parts: Parts<'_>, backwards: bool) -> usize {
        let mut row = 0;
        if backwards {
            for part in parts.iter() {
                match part.text.find('\n') {
                    Some(at) => return row + at + 1,
                    None => row += part.text.len(),
                }
            }
        } else {
            for part in parts.iter().rev() {
                match part.text.rfind('\n') {
                    Some(at) => return row + part.text.len() - at - 1,
                    None => row += part.text.len(),
                }
            }
        }
        row
    }
}

/// The page a chain holds, as its parts in text order: the rows it read and, for a backward
/// request, the rows of the shown page after them (`Chain::seed`), which join them once.
#[derive(Clone, Copy)]
struct Parts<'a>([Option<&'a viewer::TextPage>; 2]);

impl<'a> Parts<'a> {
    fn one(page: &'a viewer::TextPage) -> Self {
        Self([Some(page), None])
    }

    fn iter(self) -> impl DoubleEndedIterator<Item = &'a viewer::TextPage> {
        self.0.into_iter().flatten()
    }

    /// The first part, where a backward read continues the page.
    fn first(self) -> Option<&'a viewer::TextPage> {
        self.iter().next()
    }

    /// The last part, where a forward read continues the page.
    fn last(self) -> Option<&'a viewer::TextPage> {
        self.iter().next_back()
    }

    fn len(self) -> usize {
        self.iter().map(|part| part.text.len()).sum()
    }

    fn spans(self) -> usize {
        self.iter().map(|part| part.spans.len()).sum()
    }
}

/// What a page's text takes: its layout bytes (`layout_bytes`) and its logical lines, the
/// unit of a request's line budget. A chain keeps the measure of the page it holds and adds
/// each joined read's, so that a page of row groups, up to `MAX_ROWS_BYTES`, is not counted
/// again for every read of about 8 KiB that grows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Measure {
    pub bytes: usize,
    pub lines: u32,
}

impl Measure {
    pub(super) fn of(text: &str) -> Self {
        let (mut tabs, mut lines) = (0usize, 0usize);
        for byte in text.bytes() {
            tabs += usize::from(byte == b'\t');
            lines += usize::from(byte == b'\n');
        }
        let width = usize::from(TextOptions::default().tab_width);
        Self {
            bytes: text.len() + tabs * width.saturating_sub(1),
            lines: u32::try_from(lines).unwrap_or(u32::MAX),
        }
    }

    /// The measure of two texts joined.
    fn and(self, other: Self) -> Self {
        Self {
            bytes: self.bytes + other.bytes,
            lines: self.lines.saturating_add(other.lines),
        }
    }
}

/// The bytes `text` takes in its layout, which expands a tab to at most a tab width.
pub(super) fn layout_bytes(text: &str) -> usize {
    let tabs = text.bytes().filter(|byte| *byte == b'\t').count();
    let width = usize::from(TextOptions::default().tab_width);
    text.len() + tabs * width.saturating_sub(1)
}

/// Whether a joined page of `measure` reads on for a request of `max_lines`: up to its
/// line budget, while its layout has room. A backward page holds one newline less than its
/// line budget: its last row runs up to the anchor. One missing line is enough.
fn reads_on(
    measure: Measure,
    page: Parts<'_>,
    max_lines: u32,
    budget: Budget,
    backwards: bool,
) -> bool {
    measure.lines.saturating_add(1) < max_lines
        && measure.bytes < budget.bytes
        && page.spans() < budget.spans
        && (!budget.rows
            || Budget::open_row(page, backwards) < JOIN_BYTES
                && Budget::open_row_spans(page, backwards) < JOIN_SPANS)
}

/// The bytes a read after `page`, which takes `measure`, may add to its layout.
fn room(page: Parts<'_>, measure: Measure, budget: Budget, backwards: bool) -> u32 {
    let mut room = budget.bytes.saturating_sub(measure.bytes);
    if budget.rows {
        room = room.min(JOIN_BYTES.saturating_sub(Budget::open_row(page, backwards)));
    }
    u32::try_from(room).unwrap_or(u32::MAX)
}

/// The colour spans a read after `page` may add: no row it continues grows past one
/// layout's.
fn span_room(page: Parts<'_>, budget: Budget, backwards: bool) -> usize {
    let mut room = budget.spans.saturating_sub(page.spans());
    if budget.rows {
        room = room.min(JOIN_SPANS.saturating_sub(Budget::open_row_spans(page, backwards)));
    }
    room
}

/// The longest part of `page` that fits `bytes` of layout and `spans` spans, cut at one of
/// its anchors: from its start, or up to its end for a backward read.
pub(super) fn fit(
    page: viewer::TextPage,
    bytes: usize,
    spans: usize,
    backwards: bool,
) -> viewer::TextPage {
    if layout_bytes(&page.text) <= bytes && page.spans.len() <= spans {
        return page;
    }
    let anchors = &page.anchors;
    let offset = |index: usize| anchors[index].text_offset as usize;
    let mut used = 0;
    let range = if backwards {
        let mut keep = anchors.len() - 1;
        for index in (0..anchors.len() - 1).rev() {
            used += layout_bytes(&page.text[offset(index)..offset(index + 1)]);
            let kept = page.spans.len()
                - page
                    .spans
                    .partition_point(|span| span.end as usize <= offset(index));
            if used > bytes || kept > spans {
                break;
            }
            keep = index;
        }
        offset(keep)..page.text.len()
    } else {
        let mut keep = 0;
        for index in 1..anchors.len() {
            used += layout_bytes(&page.text[offset(index - 1)..offset(index)]);
            let kept = page
                .spans
                .partition_point(|span| (span.start as usize) < offset(index));
            if used > bytes || kept > spans {
                break;
            }
            keep = index;
        }
        0..offset(keep)
    };
    slice(&page, range)
}

/// The part of `page` between two of its anchors, with its spans clipped to it. An edge cut
/// inside a row makes it partial, as a provider marks a cropped edge.
fn slice(page: &viewer::TextPage, range: std::ops::Range<usize>) -> viewer::TextPage {
    let first = page
        .anchors
        .partition_point(|anchor| (anchor.text_offset as usize) < range.start);
    let last = page
        .anchors
        .partition_point(|anchor| anchor.text_offset as usize <= range.end)
        - 1;
    let (start, end) = (range.start as u32, range.end as u32);
    let text = page.text[range.clone()].to_owned();
    let cut_start = range.start > 0 && !page.text[..range.start].ends_with('\n');
    let cut_end = range.end < page.text.len() && !text.ends_with('\n');
    viewer::TextPage {
        revision: page.revision,
        source: viewer::SourceRange {
            offset: page.anchors[first].source_offset,
            length: page.anchors[last].source_offset - page.anchors[first].source_offset,
        },
        spans: page
            .spans
            .iter()
            .filter(|span| span.start < end && span.end > start)
            .map(|span| viewer::Span {
                start: span.start.max(start) - start,
                end: span.end.min(end) - start,
                ..span.clone()
            })
            .collect(),
        anchors: page.anchors[first..=last]
            .iter()
            .map(|anchor| viewer::Anchor {
                text_offset: anchor.text_offset - start,
                source_offset: anchor.source_offset,
            })
            .collect(),
        has_before: page.has_before || range.start > 0,
        has_after: page.has_after || range.end < page.text.len(),
        partial_line: page.partial_line || cut_start || cut_end,
        text,
    }
}

/// Whether `second` continues `first`: the next source range of the same revision.
pub(super) fn adjacent(first: &viewer::TextPage, second: &viewer::TextPage) -> bool {
    let end = first.source.offset.checked_add(first.source.length);
    end == Some(second.source.offset)
        && first.revision == second.revision
        && second
            .anchors
            .first()
            .is_some_and(|anchor| anchor.text_offset == 0)
        && first.anchors.last().map(|anchor| anchor.source_offset) == end
        && u32::try_from(first.text.len() + second.text.len()).is_ok()
}

/// `first` followed by `second`, which continues it (`adjacent`).
pub(super) fn join(mut first: viewer::TextPage, second: viewer::TextPage) -> viewer::TextPage {
    let shift = first.text.len() as u32;
    // A row cut at the junction is whole again; either outer edge can still be cut.
    let first_cut_end = first.has_after && !first.text.ends_with('\n');
    let first_cut_start = first.partial_line && !first_cut_end;
    let second_cut_end = second.has_after && !second.text.ends_with('\n');
    // The second page's opening anchor is the first page's closing one.
    first
        .anchors
        .extend(second.anchors.iter().skip(1).map(|anchor| viewer::Anchor {
            text_offset: anchor.text_offset + shift,
            source_offset: anchor.source_offset,
        }));
    first
        .spans
        .extend(second.spans.iter().map(|span| viewer::Span {
            start: span.start + shift,
            end: span.end + shift,
            ..span.clone()
        }));
    first.text.push_str(&second.text);
    first.source.length += second.source.length;
    first.has_after = second.has_after;
    first.partial_line = first_cut_start
        || (first.partial_line && first_cut_end)
        || (second.partial_line && second_cut_end);
    first
}

/// Drop the cut row a backward read starts with, so that it never shows as a line of its
/// own, and tell whether it did. A page without a whole row keeps it: an enormous line is
/// all there is to show.
pub(super) fn trim_cut_start(mut page: viewer::TextPage) -> (viewer::TextPage, bool) {
    let Some(newline) = page.text.find('\n') else {
        return (page, false);
    };
    let start = newline + 1;
    if start >= page.text.len() {
        return (page, false);
    }
    let Some(index) = page
        .anchors
        .iter()
        .position(|anchor| anchor.text_offset as usize == start)
    else {
        return (page, false);
    };
    let source = page.anchors[index].source_offset;
    let Ok(shift) = u32::try_from(start) else {
        return (page, false);
    };
    page.text.drain(..start);
    page.anchors.drain(..index);
    for anchor in &mut page.anchors {
        anchor.text_offset -= shift;
    }
    page.spans.retain(|span| span.end > shift);
    for span in &mut page.spans {
        span.start = span.start.max(shift) - shift;
        span.end -= shift;
    }
    page.source.length -= source - page.source.offset;
    page.source.offset = source;
    page.has_before = true;
    (page, true)
}

impl Chains {
    pub(super) fn clear(&mut self) {
        self.0.clear();
        self.1.clear();
    }
}

impl Worker {
    /// Whether the replies to this worker's viewport requests may need joining.
    fn joins_replies(&self) -> bool {
        !self.binary && matches!(self.mode, viewer::MODE_TEXT | viewer::MODE_SOURCE)
    }

    /// Track a Text or Source viewport request whose reply may need joining.
    pub(super) fn chain_requested(&mut self, id: u64, viewport: &messages::Viewport) {
        self.chain_requested_with(id, viewport, None);
    }

    /// Track a request whose first part `held` came from the shown page (`overlap`).
    pub(super) fn chain_requested_with(
        &mut self,
        id: u64,
        viewport: &messages::Viewport,
        held: Option<viewer::TextPage>,
    ) {
        if self.mode == viewer::MODE_DOCUMENT {
            self.document_requested(id, viewport);
            return;
        }
        if !self.joins_replies() {
            return;
        }
        self.retire_stale_chains();
        let measure = held
            .as_ref()
            .map_or_else(Measure::default, |held| Measure::of(&held.text));
        let budget = Budget::new(self.row_pages(), held.as_ref().map(|held| (held, measure)));
        let seeded = held.is_some();
        let (page, seed) = if viewport.backwards {
            (None, held)
        } else {
            (held, None)
        };
        self.chains.0.push(Chain {
            logical: id,
            physical: id,
            viewport: viewport.clone(),
            seeded,
            budget,
            page,
            seed,
            partial: (false, false),
            measure,
            cut_start: false,
            reads: 1,
            stalled: false,
            whole: false,
        });
    }

    /// The part of the request `viewport` that the shown page holds, and the read of the
    /// rest: the rows past the page's end, or before its start for a backward request. A
    /// scrollbar position (`position`) keeps a whole read, which its recovery checks.
    pub(super) fn overlap(
        &self,
        viewport: &messages::Viewport,
        position: Option<u64>,
    ) -> Option<(viewer::TextPage, messages::Viewport)> {
        if position.is_some() || !self.joins_replies() {
            return None;
        }
        #[cfg(test)]
        if unsent::reads_whole() {
            return None;
        }
        let page = self.page.as_ref()?;
        let index = page
            .anchors
            .partition_point(|anchor| anchor.source_offset < viewport.source_anchor);
        let anchor = page.anchors.get(index)?;
        let at = anchor.text_offset as usize;
        // A page of row groups grows from its own edge too: a read from its start (its end,
        // backwards) holds every row it has (`Worker::long_rows`).
        let edge = self.row_pages();
        let (from_start, from_end) = (edge && !viewport.backwards, edge && viewport.backwards);
        if anchor.source_offset != viewport.source_anchor
            || (at == 0 && !from_start)
            || (at >= page.text.len() && !from_end)
        {
            return None;
        }
        let (held, source_anchor) = if viewport.backwards {
            (page.before.then(|| page.text_range(0..at))??, page.start)
        } else {
            let end = page.text.len();
            (page.after.then(|| page.text_range(at..end))??, page.end)
        };
        let measure = Measure::of(&held.text);
        // The rows read after the held ones end where a whole read would: at the line
        // budget, or where one layout is full (`fit`), however the reads fall. A piece of
        // an enormous row, without a row of its own, is read whole.
        if measure.lines == 0 {
            return None;
        }
        let budget = Budget::new(self.row_pages(), Some((&held, measure)));
        let parts = Parts::one(&held);
        if !reads_on(
            measure,
            parts,
            viewport.max_lines,
            budget,
            viewport.backwards,
        ) {
            return None;
        }
        let read = messages::Viewport {
            source_anchor,
            backwards: viewport.backwards,
            max_bytes: viewport
                .max_bytes
                .min(room(parts, measure, budget, viewport.backwards)),
            max_lines: viewport.max_lines - measure.lines,
        };
        Some((held, read))
    }

    /// Whether `logical` is still a request the worker waits for.
    fn chain_current(&self, logical: u64) -> bool {
        self.viewport_request == Some(logical) || self.source_refresh_request() == Some(logical)
    }

    /// Superseded requests leave their chains: cancel a range still being read for one.
    fn retire_stale_chains(&mut self) {
        let mut index = 0;
        while index < self.chains.0.len() {
            let chain = &self.chains.0[index];
            if self.chain_current(chain.logical) {
                index += 1;
                continue;
            }
            let chain = self.chains.0.remove(index);
            if chain.physical != chain.logical
                && let Some(session) = &self.session
            {
                session.cancel(chain.physical);
            }
        }
    }

    /// The events that `id`'s `kind` stands for once joined: none while the range after a
    /// byte-capped reply is still being read, then its joined page and its completion
    /// under the original request.
    pub(super) fn chain_event(&mut self, id: u64, kind: EventKind) -> Vec<(u64, EventKind)> {
        if self.document_chain_reads(id) {
            return self.document_chain_event(id, kind);
        }
        let Some(index) = self.chains.0.iter().position(|chain| chain.physical == id) else {
            return vec![(id, kind)];
        };
        if !self.chain_current(self.chains.0[index].logical) {
            let chain = self.chains.0.remove(index);
            if chain.physical == chain.logical {
                return vec![(id, kind)];
            }
            if let Some(session) = &self.session {
                session.cancel(chain.physical);
            }
            return Vec::new();
        }
        match kind {
            EventKind::TextPage(_) if self.chains.0[index].whole => Vec::new(),
            EventKind::TextPage(page) => {
                let chain = &mut self.chains.0[index];
                // A reply joins the pages read before it within one layout.
                let (budget, backwards) = (chain.budget, chain.viewport.backwards);
                let held = chain.parts();
                let (bytes, spans) = match held.first() {
                    None => (budget.bytes, budget.spans),
                    Some(_) => (
                        room(held, chain.measure, budget, backwards) as usize,
                        span_room(held, budget, backwards),
                    ),
                };
                let length = page.text.len();
                let page = fit(page, bytes, spans, backwards);
                let measure = Measure::of(&page.text);
                chain.stalled = page.source.length == 0 || page.text.len() < length;
                // A backward read starts where its line budget or its byte budget ended:
                // at a row, or inside one. Its edge flag tells them apart only when it
                // also ends at a row; a newline count cannot, as a byte budget can end
                // just where the line budget would have.
                let cut_start =
                    page.has_before && !(page.text.ends_with('\n') && !page.partial_line);
                let held = chain.parts();
                let edge = if backwards { held.first() } else { held.last() };
                if let Some(edge) = edge {
                    let continues = if backwards {
                        adjacent(&page, edge) && u32::try_from(page.text.len() + held.len()).is_ok()
                    } else {
                        adjacent(edge, &page)
                    };
                    if !continues && chain.seeded && chain.reads == 1 {
                        // The rows read did not continue the shown page's: the
                        // request is read whole once this range completes.
                        chain.whole = true;
                        (chain.page, chain.seed) = (None, None);
                        return Vec::new();
                    }
                    if !continues {
                        // Not adjacent after all: the pages joined so far are the reply.
                        chain.physical = chain.logical;
                        return self.finish_chain(index);
                    }
                    chain.measure = chain.measure.and(measure);
                } else {
                    chain.measure = measure;
                }
                if chain.seed.is_some() {
                    chain.partial = (page.partial_line, chain.partial.0 || chain.partial.1);
                }
                let joined = match chain.page.take() {
                    None => page,
                    Some(previous) if backwards => join(page, previous),
                    Some(previous) => join(previous, page),
                };
                if backwards {
                    chain.cut_start = cut_start;
                }
                chain.page = Some(joined);
                Vec::new()
            }
            EventKind::Completed if self.chains.0[index].whole => {
                let whole = self.chains.0[index].viewport.clone();
                let rows = self.row_pages();
                if let Some(physical) = self.chain_request(whole) {
                    let chain = &mut self.chains.0[index];
                    chain.physical = physical;
                    chain.reads += 1;
                    chain.seeded = false;
                    // Read whole, the page holds nothing of the shown one.
                    chain.budget = Budget::new(rows, None);
                    chain.whole = false;
                    chain.stalled = false;
                    (chain.page, chain.seed) = (None, None);
                    chain.partial = (false, false);
                    chain.measure = Measure::default();
                    return Vec::new();
                }
                let chain = &mut self.chains.0[index];
                (chain.page, chain.seed) = (None, None);
                self.finish_chain(index)
            }
            EventKind::Completed => {
                let next = {
                    let chain = &self.chains.0[index];
                    let more = !chain.stalled && chain.reads < JOIN_READS;
                    let page = chain.parts();
                    page.first().filter(|_| more).and_then(|first| {
                        let held = chain.measure;
                        let anchor = if chain.viewport.backwards {
                            first.has_before.then_some(first.source.offset)
                        } else {
                            let last = page.last()?;
                            last.has_after
                                .then(|| last.source.offset + last.source.length)
                        }?;
                        let (budget, backwards) = (chain.budget, chain.viewport.backwards);
                        reads_on(held, page, chain.viewport.max_lines, budget, backwards).then(
                            || messages::Viewport {
                                source_anchor: anchor,
                                backwards,
                                max_bytes: chain
                                    .viewport
                                    .max_bytes
                                    .min(room(page, held, budget, backwards)),
                                max_lines: chain.viewport.max_lines - held.lines,
                            },
                        )
                    })
                };
                if let Some(next) = next
                    && let Some(physical) = self.chain_request(next)
                {
                    let chain = &mut self.chains.0[index];
                    chain.physical = physical;
                    chain.reads += 1;
                    return Vec::new();
                }
                self.finish_chain(index)
            }
            EventKind::Cancelled | EventKind::Failed(_)
                if self.chains.0[index].physical != self.chains.0[index].logical =>
            {
                // The range after a reply ended without a page: deliver what was joined.
                self.finish_chain(index)
            }
            other => {
                let chain = &self.chains.0[index];
                if chain.physical == chain.logical
                    && matches!(other, EventKind::Cancelled | EventKind::Failed(_))
                {
                    self.chains.0.remove(index);
                }
                vec![(id, other)]
            }
        }
    }

    /// Request the next range of a chain. A test worker without a plugin session records
    /// it as unsent and answers it under a request ID of its own.
    fn chain_request(&self, next: messages::Viewport) -> Option<u64> {
        if let Some(session) = &self.session {
            return session.viewport(next).ok();
        }
        #[cfg(test)]
        {
            unsent::record(&next);
            if let Some(id) = unsent::admitted(&next) {
                return Some(id);
            }
            let reads: u64 = self
                .chains
                .0
                .iter()
                .map(|chain| u64::from(chain.reads))
                .sum::<u64>()
                + self.chains.1.reads();
            Some(CHAINED_ID + reads)
        }
        #[cfg(not(test))]
        None
    }

    /// The request whose events a chain waits for now, for tests that answer it.
    #[cfg(test)]
    pub(super) fn chained_request(&self, logical: u64) -> Option<u64> {
        self.chains
            .0
            .iter()
            .find(|chain| chain.logical == logical)
            .map(|chain| chain.physical)
    }

    fn finish_chain(&mut self, index: usize) -> Vec<(u64, EventKind)> {
        let mut chain = self.chains.0.remove(index);
        let Some(page) = chain.take() else {
            return vec![(chain.logical, EventKind::Completed)];
        };
        // A backward chain ends with the range read last: it starts at the file's start or
        // at a row, or its first row, which may be cut, is dropped here. A whole one is
        // dropped too when that cannot be told: the page above shows it. The other edge is
        // the request's anchor. A forward chain's first row starts at the anchor, which the
        // provider's flag does not tell apart from a cut end.
        let (mut page, whole_start) = if !chain.viewport.backwards {
            (page, false)
        } else if chain.cut_start {
            trim_cut_start(page)
        } else {
            (page, true)
        };
        if whole_start {
            page.partial_line = page.has_after && !page.text.ends_with('\n');
        }
        vec![
            (chain.logical, EventKind::TextPage(page)),
            (chain.logical, EventKind::Completed),
        ]
    }
}
