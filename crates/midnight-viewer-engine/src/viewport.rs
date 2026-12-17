//! Demand for one visible fragment; source offsets preserve overlap when it moves.
use midnight_core::ViewerGeometry;

pub(crate) fn line_budget(geometry: ViewerGeometry, line_height: f32) -> u32 {
    let height = if line_height.is_finite() {
        line_height.max(1.0)
    } else {
        1.0
    };
    // Two potentially clipped edge lines, rather than a file-sized prefetch.
    ((geometry.height as f32 / height).ceil() as u32 + 2).clamp(1, 512)
}

/// A small file already fits one fixed source block; avoid splitting its layout
/// solely because a short window asks for fewer lines. Larger files stay lazy.
pub(crate) fn request_line_budget(
    geometry: ViewerGeometry,
    line_height: f32,
    length: u64,
    mode: u16,
) -> u32 {
    use midnight_plugin_host::api::viewer;
    if length <= 8192 && matches!(mode, viewer::MODE_TEXT | viewer::MODE_SOURCE) {
        512
    } else {
        line_budget(geometry, line_height)
    }
}
/// A text fragment's final visual line can still gain content. In particular,
/// a terminating newline creates an empty layout row for data not loaded yet.
/// Semantic document windows already retain their complete layout context.
pub(crate) fn available_height(
    page: &crate::page::Page,
    shaped: &midnight_viewer_render::TextPage,
    viewport: f32,
) -> f32 {
    if page.after && page.document_blocks.is_empty() && page.tables.is_empty() {
        shaped
            .line_at_y(shaped.height())
            .map_or(shaped.height(), |(_, top)| {
                if top >= viewport {
                    top
                } else {
                    shaped.height()
                }
            })
    } else {
        shaped.height()
    }
}

/// Retained pixels a refill keeps beyond each side of the window, in logical pixels.
pub(crate) const GUARD: u32 = 256;
/// The most bytes one text layout takes, and the most color spans (`worker_chain.rs`).
/// Fifteen plugin reads of 8 KiB, so the last of a chain's sixteen takes the room left: 51
/// rows of 2400 bytes, more than a 720-pixel window shows (44). The renderer shapes a layout
/// past 64 KiB in several runs (`midnight_viewer_render`). A page of unwrapped rows is laid
/// out in row groups and grows by this much per request (`worker_chain::Budget`).
pub(crate) const PAGE_BYTES: usize = 120 * 1024;
pub(crate) const PAGE_SPANS: usize = 4096;

/// How far a retained camera moves over a page: from 0 to `span`, with `view` pixels of the
/// page below it that a refill keeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Span {
    pub span: f32,
    pub view: f32,
}

/// The camera's [`Span`] over `page` in a window of `geometry`. While the page fills the
/// window and a guard below it, the camera moves until the page's end meets the window's
/// bottom, and a refill keeps the window's height below it.
///
/// Text and Source `rows` too long for one page to hold the window and a guard on each side
/// (their bytes or spans over those pixels exceed a page's) give pages that hold less. One
/// that barely fills the window, or does not, left its camera too little room for the
/// guard a refill keeps above it, or none: no refill advanced, or the camera fell between
/// two pages that each covered only one side of it. Such a page lets its camera move a
/// guard's height, as far as its last row's top, and the window shows blank space below
/// the page's rows; a refill keeps the rest of the page below the camera. A page that ends
/// the file keeps its end at the window's bottom unless it is shorter than the window. The
/// camera always passes the page's first row, so that a refill advances. Pages of shorter
/// rows, and a piece of an enormous row without a row break, keep the window's range.
pub(crate) fn camera_span(
    page: &crate::page::Page,
    shaped: &midnight_viewer_render::TextPage,
    geometry: ViewerGeometry,
    rows: bool,
) -> Span {
    let viewport = geometry.height as f32;
    let available = available_height(page, shaped, viewport);
    let full = Span {
        span: (available - viewport).max(0.0),
        view: viewport,
    };
    let guard = GUARD as f32 * geometry.scale;
    if !rows
        || full.span >= guard
        || !(page.before || page.after)
        || (!page.after && available >= viewport)
        || !page.document_blocks.is_empty()
        || !page.tables.is_empty()
    {
        return full;
    }
    let Some(second) = first_row_end(page)
        .and_then(|end| shaped.caret_geometry(end).ok())
        .map(|caret| caret.y0 as f32)
        .filter(|second| *second > 0.0)
    else {
        return full;
    };
    // The last line of a page with more after it may be cut, as in `available_height`.
    let content = if page.after {
        shaped
            .line_at_y(shaped.height())
            .map_or(available, |(_, top)| top)
    } else {
        available
    };
    // How much of one page the rows over the window and its guards would fill.
    let filled = f64::from(viewport + 2.0 * guard) / f64::from(content)
        * (page.text.len() as f64 / PAGE_BYTES as f64)
            .max(page.spans.len() as f64 / PAGE_SPANS as f64);
    if content <= 0.0 || filled <= 1.0 {
        return full;
    }
    let last = shaped
        .line_at_y((content - 0.5).max(0.0))
        .map_or(0.0, |(_, top)| top);
    let span = (available - viewport)
        .max(guard.min(last))
        .max(second)
        .min(content);
    if span <= full.span {
        return full;
    }
    Span {
        span,
        view: content - span,
    }
}

/// The text offset at which the page's second logical row starts.
fn first_row_end(page: &crate::page::Page) -> Option<usize> {
    let (at, character) = page
        .text
        .char_indices()
        .find(|(_, character)| logical_break(*character))?;
    let end = at + character.len_utf8();
    Some(end + usize::from(character == '\r' && page.text[end..].starts_with('\n')))
}

/// Lowest Source camera with complete leading logical-line context. A packet's
/// partial flag describes either edge, so its first logical line is uncertain
/// until a decoded hard break, even after some wrapped visual rows have passed.
/// None means this bounded packet has no complete leading-line boundary.
pub(crate) fn source_minimum_origin(
    page: &crate::page::Page,
    shaped: &midnight_viewer_render::TextPage,
) -> Option<f32> {
    if !page.before || !page.partial_line {
        return Some(0.0);
    }
    let end = first_row_end(page)?;
    shaped.caret_geometry(end).ok().map(|caret| caret.y0 as f32)
}

fn logical_break(character: char) -> bool {
    matches!(
        character,
        '\r' | '\n' | '\u{000b}' | '\u{000c}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

/// New prefix context can alter an initially partial line's tabs and wrapping.
pub(crate) fn retains_start_context(
    previous: &crate::page::Page,
    next: &crate::page::Page,
) -> bool {
    next.start >= previous.start
        || next
            .anchors
            .iter()
            .find(|anchor| anchor.source_offset == previous.start)
            .is_some_and(|anchor| {
                let at = anchor.text_offset as usize;
                at == 0
                    || next.text[..at]
                        .chars()
                        .next_back()
                        .is_some_and(logical_break)
            })
}

/// The first of `anchors` at or after text offset `index`. Anchors ascend in text and
/// source order (`TextPage::validate`) and a page of long rows holds one per character,
/// up to `MAX_ROWS_BYTES`: they are searched, not walked.
fn anchor_at_text(
    anchors: &[midnight_plugin_host::api::viewer::Anchor],
    index: usize,
) -> Option<&midnight_plugin_host::api::viewer::Anchor> {
    anchors.get(anchors.partition_point(|anchor| (anchor.text_offset as usize) < index))
}

fn complete_line_anchor(page: &crate::page::Page, source: u64, backwards: bool) -> Option<u64> {
    let anchors = &page.anchors;
    let at = anchors
        .get(anchors.partition_point(|anchor| anchor.source_offset < source))?
        .text_offset as usize;
    let boundary = if backwards {
        if at == 0
            || page.text[..at]
                .chars()
                .next_back()
                .is_some_and(logical_break)
        {
            at + usize::from(page.text[..at].ends_with('\r') && page.text[at..].starts_with('\n'))
        } else {
            page.text[at..]
                .char_indices()
                .find(|(_, ch)| logical_break(*ch))
                .map_or(page.text.len(), |(offset, ch)| {
                    let end = at + offset + ch.len_utf8();
                    end + usize::from(ch == '\r' && page.text[end..].starts_with('\n'))
                })
        }
    } else {
        page.text[..at]
            .char_indices()
            .rev()
            .find(|(_, ch)| logical_break(*ch))
            .map_or(0, |(offset, ch)| offset + ch.len_utf8())
    };
    anchor_at_text(anchors, boundary).map(|anchor| anchor.source_offset)
}

pub(crate) struct Continuation {
    pub anchor: u64,
    pub backwards: bool,
    reference: u64,
    offset: f32,
    horizontal: f32,
    /// Source range of the page that a scroll past its edge leaves (`bounded_by`).
    left: Option<std::ops::Range<u64>>,
}

impl Continuation {
    /// Remember the page this scroll leaves, so that a reply which cannot pass its edge
    /// continues at that edge (`seam`).
    pub fn bounded_by(mut self, page: &crate::page::Page) -> Self {
        self.left = Some(page.start..page.end);
        self
    }

    /// Where to continue when `reply`, the provider's answer to this continuation, does
    /// not reach past the edge of the page the scroll left. A provider keeps layout units
    /// such as a table whole, so a unit taller than the request window cannot always
    /// share a page with its neighbour, and an anchor inside it yields the same window
    /// again. The viewer then asks once for the page that starts at that edge (or ends
    /// there, backwards), which shows the neighbouring content without skipping any, as
    /// a page step would.
    pub fn seam(&self, reply: &crate::page::Page) -> Option<u64> {
        let left = self.left.as_ref()?;
        if self.backwards {
            (reply.before && reply.start >= left.start).then_some(left.start)
        } else {
            (reply.after && reply.end <= left.end).then_some(left.end)
        }
    }

    /// Where a camera moving by `delta` from `origin` continues when it leaves the page:
    /// the page holding its new top (forward) or bottom (backward). Text and Source `rows`
    /// keep their camera span ([`camera_span`]).
    pub fn capture(
        page: &crate::page::Page,
        shaped: &midnight_viewer_render::TextPage,
        geometry: ViewerGeometry,
        origin: [f32; 2],
        delta: f32,
        rows: bool,
    ) -> Option<Self> {
        let wanted = origin[1] + delta;
        let Span {
            span: maximum,
            view,
        } = camera_span(page, shaped, geometry, rows);
        let backwards = if wanted > maximum && page.after {
            false
        } else if wanted < 0.0 && page.before {
            true
        } else {
            return None;
        };
        let at = if backwards { wanted + view } else { wanted };
        let mut continuation = Self::at(page, shaped, [origin[0], wanted], at, backwards)?;
        // A piece of an enormous row, shorter than the window, advances to its neighbour.
        if page.document_blocks.is_empty() && page.tables.is_empty() && shaped.height() <= view {
            if !backwards && continuation.anchor <= page.start && page.end > page.start {
                continuation.anchor = page.end;
            } else if backwards && continuation.anchor >= page.end && page.end > page.start {
                continuation.anchor = page.start;
            }
        }
        Some(continuation)
    }

    /// Keep the visible camera authoritative while requesting a bounded guard around it.
    pub fn retained_refill(
        page: &crate::page::Page,
        shaped: &midnight_viewer_render::TextPage,
        geometry: ViewerGeometry,
        origin: [f32; 2],
        guard: f32,
        backwards: bool,
        logical_context: bool,
    ) -> Option<Self> {
        let view = camera_span(page, shaped, geometry, logical_context).view;
        let at = if backwards {
            origin[1] + view + guard
        } else {
            origin[1] - guard
        };
        let mut value = Self::at(page, shaped, origin, at.max(0.0), backwards)?;
        if logical_context {
            value.anchor = complete_line_anchor(page, value.anchor, backwards)?;
        }
        // Byte-limited logical lines must advance even when they cannot fill a viewport.
        if shaped.height() <= view {
            value.anchor = if backwards { page.start } else { page.end };
        }
        Some(value)
    }

    pub fn refill(
        page: &crate::page::Page,
        shaped: &midnight_viewer_render::TextPage,
        origin: [f32; 2],
    ) -> Option<Self> {
        Self::at(page, shaped, origin, origin[1], false)
    }

    fn at(
        page: &crate::page::Page,
        shaped: &midnight_viewer_render::TextPage,
        origin: [f32; 2],
        at: f32,
        backwards: bool,
    ) -> Option<Self> {
        let (line, top) = shaped.line_at_y(at).ok()?;
        // Binary address columns and document list prefixes have no source
        // boundary at visual x=0. Use the next authoritative anchor, including
        // the next row's first byte for a backwards exclusive endpoint.
        let source = |index| anchor_at_text(&page.anchors, index).or_else(|| page.anchors.last());
        let mut anchor = source(if backwards { line.end } else { line.start })?.source_offset;
        let reference_anchor = source(line.start)?;
        let reference = reference_anchor.source_offset;
        let caret = shaped
            .caret_geometry(reference_anchor.text_offset as usize)
            .ok()?;
        if !backwards && top > at {
            // A semantic crop starting at the next block would discard the
            // visible margin before it; restoring then clamps a negative origin.
            // Retain preceding context using an interior anchor, since the
            // provider's forward crop excludes a block ending at the anchor.
            if let Some(context) = page.document_blocks.iter().rev().find_map(|block| {
                if block.range.end > line.start {
                    return None;
                }
                page.anchors.iter().rev().find(|anchor| {
                    let index = anchor.text_offset as usize;
                    index >= block.range.start
                        && (index < block.range.end
                            || (block.kind == midnight_viewer_render::DocumentKind::Rule
                                && index == block.range.end))
                })
            }) {
                anchor = context.source_offset;
            }
        } else if backwards && caret.y1 < f64::from(at) {
            // The symmetric trailing margin needs the next block. A backward
            // crop excludes a block starting exactly at the requested anchor.
            if let Some(context) = page.document_blocks.iter().find_map(|block| {
                if block.range.start < line.end {
                    return None;
                }
                if block.kind == midnight_viewer_render::DocumentKind::Rule {
                    // A rule's displayed prefix is synthetic and its only
                    // source anchor is the zero-length delimiter start. Use
                    // the following exact boundary, including EOF when final.
                    let rule = page
                        .anchors
                        .iter()
                        .find(|anchor| anchor.text_offset as usize == block.range.end)?;
                    return page
                        .anchors
                        .iter()
                        .find(|anchor| {
                            anchor.text_offset as usize > block.range.end
                                && anchor.source_offset > rule.source_offset
                        })
                        .map(|anchor| anchor.source_offset)
                        .or_else(|| (page.end > rule.source_offset).then_some(page.end));
                }
                let first_source = page
                    .anchors
                    .iter()
                    .find(|anchor| {
                        let index = anchor.text_offset as usize;
                        index >= block.range.start && index <= block.range.end
                    })?
                    .source_offset;
                page.anchors
                    .iter()
                    .find(|anchor| {
                        let index = anchor.text_offset as usize;
                        index >= block.range.start
                            && index <= block.range.end
                            && anchor.source_offset > first_source
                    })
                    .map(|anchor| anchor.source_offset)
            }) {
                anchor = context;
            }
        }
        Some(Self {
            anchor,
            backwards,
            reference,
            offset: origin[1] - caret.y0 as f32,
            horizontal: origin[0],
            left: None,
        })
    }

    pub fn restore(
        self,
        page: &crate::page::Page,
        shaped: &midnight_viewer_render::TextPage,
    ) -> Option<[f32; 2]> {
        let index = page
            .anchors
            .iter()
            .find(|a| a.source_offset == self.reference)?
            .text_offset;
        let caret = shaped.caret_geometry(index as usize).ok()?;
        Some([self.horizontal, caret.y0 as f32 + self.offset])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::Page;
    use midnight_plugin_host::api::viewer::Anchor;
    use midnight_viewer_render::TextRenderer;

    fn fragment(text: &str, start: usize, end: usize) -> Page {
        let text = text[start..end].to_owned();
        Page {
            anchors: text
                .char_indices()
                .map(|(at, _)| at)
                .chain(std::iter::once(text.len()))
                .map(|at| Anchor {
                    text_offset: at as u32,
                    source_offset: (start + at) as u64,
                })
                .collect(),
            text: text.into(),
            spans: vec![],
            roles: vec![],
            styles: vec![],
            tables: vec![],
            document_blocks: Vec::new(),
            links: Default::default(),
            style_size: 14.0,
            start: start as u64,
            end: end as u64,
            before: start != 0,
            after: true,
            partial_line: false,
            revision: 1,
        }
    }

    fn document_fragment(selected: std::ops::Range<usize>) -> Page {
        use midnight_viewer_render::{DocumentBlock, DocumentKind};
        let contents = [
            ("Earlier café paragraph", DocumentKind::Paragraph),
            ("First heading", DocumentKind::Heading(2)),
            ("Body paragraph", DocumentKind::Paragraph),
            ("Next heading", DocumentKind::Heading(2)),
            ("Following paragraph", DocumentKind::Paragraph),
        ];
        let mut page = fragment("", 0, 0);
        page.start = 100 + selected.start as u64 * 100;
        page.end = 100 + selected.end as u64 * 100;
        page.before = true;
        page.anchors.clear();
        let mut text = String::new();
        for index in selected {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            let (content, kind) = contents[index];
            let start = text.len();
            text.push_str(content);
            page.document_blocks.push(DocumentBlock {
                range: start..text.len(),
                kind,
                depth: 0,
            });
            // Artificial block separators have no authoritative source anchors.
            page.anchors.extend(
                content
                    .char_indices()
                    .map(|(at, _)| at)
                    .chain(std::iter::once(content.len()))
                    .map(|at| Anchor {
                        text_offset: (start + at) as u32,
                        source_offset: 100 + index as u64 * 100 + at as u64,
                    }),
            );
        }
        page.text = text.into();
        page
    }

    fn document_layout(
        page: &Page,
        renderer: &mut TextRenderer,
    ) -> midnight_viewer_render::TextPage {
        page.layout(
            renderer,
            &midnight_viewer_render::TextOptions {
                family: "system-ui",
                size: 16.0,
                line_height: Some(1.5),
                wrap_width: Some(400.0),
                ..Default::default()
            },
            true,
            [255; 4],
        )
        .unwrap()
    }

    #[test]
    fn forward_continuation_retains_context_before_a_heading_gap() {
        let mut renderer = TextRenderer::default();
        let old = document_fragment(0..3);
        let shaped = document_layout(&old, &mut renderer);
        let heading = old.document_blocks[1].range.start;
        let wanted = shaped.caret_geometry(heading).unwrap().y0 as f32 - 6.0;
        let geometry = ViewerGeometry {
            width: 400,
            height: 100,
            scale: 1.0,
        };
        let pending =
            Continuation::capture(&old, &shaped, geometry, [0.0; 2], wanted, false).unwrap();
        let reference = pending.reference;
        let full = document_fragment(0..5);
        // Match semantic_window's strict forward end > anchor crop boundary.
        let first = full
            .document_blocks
            .iter()
            .position(|block| {
                full.anchors
                    .iter()
                    .find(|anchor| anchor.text_offset as usize == block.range.end)
                    .unwrap()
                    .source_offset
                    > pending.anchor
            })
            .unwrap();
        let new = document_fragment(first..5);
        let layout = document_layout(&new, &mut renderer);
        let restored = pending.restore(&new, &layout).unwrap()[1];
        let clamped = restored.clamp(0.0, layout.height() - geometry.height as f32);
        let index = new
            .anchors
            .iter()
            .find(|anchor| anchor.source_offset == reference)
            .unwrap()
            .text_offset as usize;
        let screen_y = layout.caret_geometry(index).unwrap().y0 as f32 - clamped;
        assert!(
            (screen_y - 6.0).abs() < 0.01,
            "heading margin was lost: {screen_y}"
        );
        assert_eq!(first, 0, "retain the preceding complete block");
    }

    #[test]
    fn backward_continuation_retains_context_after_a_paragraph_gap() {
        let mut renderer = TextRenderer::default();
        let old = document_fragment(1..4);
        let shaped = document_layout(&old, &mut renderer);
        let paragraph = old.document_blocks[1].range.start;
        let caret = shaped.caret_geometry(paragraph).unwrap();
        let geometry = ViewerGeometry {
            width: 400,
            height: 100,
            scale: 1.0,
        };
        let wanted = caret.y1 as f32 + 6.0 - geometry.height as f32;
        let pending =
            Continuation::capture(&old, &shaped, geometry, [0.0; 2], wanted, false).unwrap();
        let reference = pending.reference;
        let full = document_fragment(0..5);
        // Match semantic_window's strict backward start < anchor crop boundary.
        let last = full
            .document_blocks
            .iter()
            .rposition(|block| {
                full.anchors
                    .iter()
                    .find(|anchor| anchor.text_offset as usize == block.range.start)
                    .unwrap()
                    .source_offset
                    < pending.anchor
            })
            .unwrap();
        let new = document_fragment(0..last + 1);
        let layout = document_layout(&new, &mut renderer);
        let restored = pending.restore(&new, &layout).unwrap()[1];
        let clamped = restored.clamp(0.0, layout.height() - geometry.height as f32);
        let index = new
            .anchors
            .iter()
            .find(|anchor| anchor.source_offset == reference)
            .unwrap()
            .text_offset as usize;
        let screen_bottom = layout.caret_geometry(index).unwrap().y1 as f32 - clamped;
        assert!(
            (screen_bottom - (geometry.height as f32 - 6.0)).abs() < 0.01,
            "paragraph margin was lost: {screen_bottom}"
        );
        assert_eq!(last, 3, "retain the following complete block");
    }

    #[test]
    fn backward_gap_retains_prefixed_quote_and_list_blocks_by_source_boundary() {
        use midnight_viewer_render::DocumentKind;
        for (prefix, kind) in [("│ ", DocumentKind::Quote), ("• ", DocumentKind::ListItem)] {
            let mut page = document_fragment(1..4);
            let next = &mut page.document_blocks[2];
            let start = next.range.start;
            let mut text = page.text.to_string();
            text.insert_str(start, prefix);
            page.text = text.into();
            next.range.end += prefix.len();
            next.kind = kind;
            for anchor in &mut page.anchors {
                if anchor.text_offset as usize >= start {
                    anchor.text_offset += prefix.len() as u32;
                }
            }
            let first_source = page
                .anchors
                .iter()
                .find(|anchor| anchor.text_offset as usize >= start)
                .unwrap()
                .source_offset;
            let mut renderer = TextRenderer::default();
            let shaped = document_layout(&page, &mut renderer);
            let caret = shaped
                .caret_geometry(page.document_blocks[1].range.start)
                .unwrap();
            let bottom = caret.y1 as f32 + 6.0;
            let pending =
                Continuation::at(&page, &shaped, [0.0, bottom - 100.0], bottom, true).unwrap();
            assert!(
                pending.anchor > first_source,
                "{kind:?} must survive the provider's strict source-start < anchor crop"
            );
        }
    }

    #[test]
    fn exact_document_line_boundaries_do_not_request_neighboring_context() {
        let page = document_fragment(0..5);
        let mut renderer = TextRenderer::default();
        let shaped = document_layout(&page, &mut renderer);
        let paragraph = page.document_blocks[2].range.start;
        let caret = shaped.caret_geometry(paragraph).unwrap();
        let (line, top) = shaped.line_at_y(caret.y0 as f32).unwrap();
        for (backwards, at, expected_index) in
            [(false, top, line.start), (true, caret.y1 as f32, line.end)]
        {
            let expected = page
                .anchors
                .iter()
                .find(|anchor| anchor.text_offset as usize >= expected_index)
                .unwrap()
                .source_offset;
            let pending = Continuation::at(&page, &shaped, [0.0, at], at, backwards).unwrap();
            assert_eq!(pending.anchor, expected);
        }
    }

    #[test]
    fn gap_context_handles_rules_with_only_a_delimiter_source_anchor() {
        use midnight_viewer_render::DocumentKind;
        for backwards in [false, true] {
            let mut page = document_fragment(if backwards { 0..4 } else { 0..5 });
            let rule_index = if backwards { 3 } else { 2 };
            let rule = &mut page.document_blocks[rule_index];
            rule.kind = DocumentKind::Rule;
            let range = rule.range.clone();
            let source = 100 + rule_index as u64 * 100;
            page.anchors.retain_mut(|anchor| {
                let index = anchor.text_offset as usize;
                if index == range.end {
                    anchor.source_offset = source;
                    true
                } else {
                    !range.contains(&index)
                }
            });
            let mut renderer = TextRenderer::default();
            let shaped = document_layout(&page, &mut renderer);
            let at = if backwards {
                shaped
                    .caret_geometry(page.document_blocks[2].range.start)
                    .unwrap()
                    .y1 as f32
                    + 6.0
            } else {
                shaped
                    .caret_geometry(page.document_blocks[3].range.start)
                    .unwrap()
                    .y0 as f32
                    - 6.0
            };
            let pending = Continuation::at(&page, &shaped, [0.0, at], at, backwards).unwrap();
            assert_eq!(pending.anchor, if backwards { page.end } else { source });
        }
    }

    #[test]
    fn forward_and_backward_demands_overlap_and_preserve_the_same_visible_source_pixels() {
        let text = (0..100)
            .map(|i| format!("{i:03} café العربية 世界\n"))
            .collect::<String>();
        let starts: Vec<_> = text.match_indices('\n').map(|(at, _)| at + 1).collect();
        let old = fragment(&text, starts[19], starts[31]);
        let mut renderer = TextRenderer::default();
        let old_layout = renderer.layout(&old.text, 18.0, 1.0).unwrap();
        let line_height = old_layout
            .caret_geometry(old.text.find('\n').unwrap() + 1)
            .unwrap()
            .y0 as f32;
        let geometry = ViewerGeometry {
            width: 800,
            height: (6.0 * line_height) as u32,
            scale: 1.0,
        };
        for (origin, delta, backwards) in [
            (
                [111.0, old_layout.height() - geometry.height as f32],
                line_height * 2.0,
                false,
            ),
            ([111.0, 0.0], -line_height * 2.0, true),
        ] {
            let pending =
                Continuation::capture(&old, &old_layout, geometry, origin, delta, true).unwrap();
            assert_eq!(pending.backwards, backwards);
            assert!(
                pending.anchor > old.start && pending.anchor < old.end,
                "use overlap, not the next whole page"
            );
            let reference = pending.reference;
            let old_index = old
                .anchors
                .iter()
                .find(|a| a.source_offset == reference)
                .unwrap()
                .text_offset as usize;
            let expected_screen_y =
                old_layout.caret_geometry(old_index).unwrap().y0 as f32 - origin[1] - delta;
            let (start, end) = if backwards {
                let end = pending.anchor as usize;
                let start = text[..end]
                    .match_indices('\n')
                    .rev()
                    .nth(12)
                    .map_or(0, |(at, _)| at + 1);
                (start, end)
            } else {
                let start = pending.anchor as usize;
                let end = text[start..]
                    .match_indices('\n')
                    .nth(11)
                    .map(|(at, _)| start + at + 1)
                    .unwrap();
                (start, end)
            };
            let new = fragment(&text, start, end);
            let layout = renderer.layout(&new.text, 18.0, 1.0).unwrap();
            let restored = pending.restore(&new, &layout).unwrap();
            let index = new
                .anchors
                .iter()
                .find(|a| a.source_offset == reference)
                .unwrap()
                .text_offset as usize;
            let actual_screen_y = layout.caret_geometry(index).unwrap().y0 as f32 - restored[1];
            assert!((actual_screen_y - expected_screen_y).abs() < 0.01);
            assert_eq!(restored[0], 111.0, "horizontal pan survives paging");
        }
    }

    #[test]
    fn content_demand_tracks_visible_rows_instead_of_a_fixed_file_chunk() {
        let geometry = ViewerGeometry {
            width: 900,
            height: 160,
            scale: 1.0,
        };
        let rows = line_budget(geometry, 20.0);
        assert!(
            (8..=10).contains(&rows),
            "requested {rows} rows for eight visible rows"
        );
        assert_eq!(
            rows,
            line_budget(
                ViewerGeometry {
                    width: 1800,
                    height: 320,
                    scale: 2.0,
                },
                40.0,
            )
        );
        assert!(
            line_budget(
                ViewerGeometry {
                    height: 600,
                    ..geometry
                },
                20.0
            ) > rows
        );
    }
}
