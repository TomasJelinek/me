use midnight_core::ViewerAppearance;
use midnight_plugin_host::api::{document, viewer};
use midnight_viewer_render::{
    CellAlignment, ColorSpan, DocumentBlock, DocumentKind, DocumentStyle, RowLayout, StyleSpan,
    TableCell, TableRow, TextOptions, TextPage, TextRenderer,
};
use std::sync::Arc;

#[cfg(test)]
#[path = "page_color_tests.rs"]
mod color_tests;
#[cfg(test)]
#[path = "page_document_tests.rs"]
mod document_tests;
#[cfg(test)]
#[path = "page_text_range_tests.rs"]
mod text_range_tests;

#[derive(Clone)]
pub(crate) struct Page {
    /// Converted once per received page. Every frame's accessible text shares it by
    /// reference count instead of copying up to a whole page per paint.
    pub text: Arc<str>,
    pub spans: Vec<ColorSpan>,
    /// One bounded semantic role record per concrete color span.
    pub roles: Vec<RoleSpan>,
    pub styles: Vec<StyleSpan>,
    pub tables: Vec<TableRow>,
    pub document_blocks: Vec<DocumentBlock>,
    /// A document page's links and headings (`worker_links.rs`).
    pub links: PageLinks,
    /// Font size used when converting semantic styles; reflow scales these styles.
    pub style_size: f32,
    pub anchors: Vec<viewer::Anchor>,
    pub start: u64,
    pub end: u64,
    pub before: bool,
    pub after: bool,
    /// The provider may have cropped either logical edge of this text packet.
    pub partial_line: bool,
    /// The source revision the provider read this page from.
    pub revision: u64,
}

/// The links and headings of a document page, in its text's byte offsets.
#[derive(Clone, Debug, Default)]
pub(crate) struct PageLinks {
    /// In text order, never empty and never overlapping (the plugin API checks both).
    pub links: Vec<PageLink>,
    /// In text order, with the source offset each heading starts at.
    pub headings: Vec<PageHeading>,
}

#[derive(Clone, Debug)]
pub(crate) struct PageLink {
    pub range: std::ops::Range<usize>,
    /// As the document states it; the link policy decides what it does.
    pub target: Arc<str>,
}

#[derive(Clone, Debug)]
pub(crate) struct PageHeading {
    pub range: std::ops::Range<usize>,
    pub source: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RoleSpan {
    pub range: std::ops::Range<usize>,
    pub role: u16,
}

/// The color that text and document pages paint a `viewer::STYLE_*` role with in
/// `appearance`, shared with the text comparison (`midnight_core::text_role_color`).
pub use midnight_core::text_role_color as role_color;

// The shared role colors name the API's roles by number.
const _: () = {
    use midnight_core::text_role;
    assert!(text_role::KEYWORD == viewer::STYLE_KEYWORD);
    assert!(text_role::STRING == viewer::STYLE_STRING);
    assert!(text_role::COMMENT == viewer::STYLE_COMMENT);
    assert!(text_role::NUMBER == viewer::STYLE_NUMBER);
    assert!(text_role::TYPE == viewer::STYLE_TYPE);
    assert!(text_role::FUNCTION == viewer::STYLE_FUNCTION);
    assert!(text_role::HEADING == viewer::STYLE_HEADING);
    assert!(text_role::LINK == viewer::STYLE_LINK);
    assert!(text_role::INVALID == viewer::STYLE_INVALID);
};

struct Palette {
    roles: [[u8; 4]; 12],
    foreground: [u8; 4],
}

impl Palette {
    fn new(appearance: &ViewerAppearance) -> Self {
        Self {
            roles: std::array::from_fn(|role| role_color(role as u16, appearance)),
            foreground: appearance.foreground,
        }
    }

    fn color(&self, role: u16) -> [u8; 4] {
        self.roles
            .get(usize::from(role))
            .copied()
            .unwrap_or(self.foreground)
    }
}

/// What a document page shows before a block's own text: list, quote and rule marks.
pub(crate) fn block_prefix(kind: u16) -> &'static str {
    match kind {
        document::BLOCK_LIST_ITEM => "• ",
        document::BLOCK_QUOTE => "│ ",
        document::BLOCK_RULE => "────────────",
        _ => "",
    }
}

impl Page {
    /// Pages keep their anchors in text and source order. Only listed boundaries
    /// are exact, even when a selection ends inside a displayed character.
    pub fn source_at(&self, index: usize) -> Option<u64> {
        let at = self
            .anchors
            .partition_point(|anchor| (anchor.text_offset as usize) < index);
        self.anchors
            .get(at)
            .filter(|anchor| anchor.text_offset as usize == index)
            .map(|anchor| anchor.source_offset)
    }

    /// Several displayed boundaries can share one source offset. Selection and
    /// camera restoration use its first anchor, never an arbitrary equal one.
    pub fn first_text_at(&self, source: u64) -> Option<usize> {
        let at = self
            .anchors
            .partition_point(|anchor| anchor.source_offset < source);
        self.anchors
            .get(at)
            .filter(|anchor| anchor.source_offset == source)
            .map(|anchor| anchor.text_offset as usize)
    }

    pub fn recolor(&mut self, appearance: &ViewerAppearance) {
        let palette = Palette::new(appearance);
        self.spans = self
            .roles
            .iter()
            .map(|span| ColorSpan {
                range: span.range.clone(),
                color: palette.color(span.role),
            })
            .collect();
    }

    pub fn text(page: viewer::TextPage, appearance: &ViewerAppearance) -> Self {
        let palette = Palette::new(appearance);
        Self {
            tables: Vec::new(),
            document_blocks: Vec::new(),
            links: Default::default(),
            style_size: appearance.font_size,
            anchors: page.anchors,
            styles: page
                .spans
                .iter()
                .filter(|span| span.flags != 0)
                .map(|span| StyleSpan {
                    range: span.start as usize..span.end as usize,
                    size: appearance.font_size,
                    weight: if span.flags & 1 != 0 { 700 } else { 400 },
                    italic: span.flags & 2 != 0,
                    underline: span.flags & 4 != 0,
                    strikethrough: false,
                    monospace: false,
                })
                .collect(),
            roles: page
                .spans
                .iter()
                .map(|span| RoleSpan {
                    range: span.start as usize..span.end as usize,
                    role: span.role,
                })
                .collect(),
            spans: page
                .spans
                .iter()
                .map(|span| ColorSpan {
                    range: span.start as usize..span.end as usize,
                    color: palette.color(span.role),
                })
                .collect(),
            text: page.text.into(),
            start: page.source.offset,
            end: page.source.offset.saturating_add(page.source.length),
            before: page.has_before,
            after: page.has_after,
            partial_line: page.partial_line,
            revision: page.revision,
        }
    }

    /// The provider page that answers a read of `range`, a text range between two of this
    /// text page's anchors: the same text, anchors and styles, as this page shows them.
    /// A refill joins it to the rows it reads beyond (`worker_chain.rs`).
    pub fn text_range(&self, range: std::ops::Range<usize>) -> Option<viewer::TextPage> {
        if !self.tables.is_empty() || !self.document_blocks.is_empty() || range.is_empty() {
            return None;
        }
        let first = self
            .anchors
            .binary_search_by_key(&range.start, |anchor| anchor.text_offset as usize)
            .ok()?;
        let last = self
            .anchors
            .binary_search_by_key(&range.end, |anchor| anchor.text_offset as usize)
            .ok()?;
        let text = self.text.get(range.clone())?;
        let shift = u32::try_from(range.start).ok()?;
        // A text page's styles are its flagged spans: both lists follow the text, as the
        // wire orders spans, so one cursor walks the styles along the roles.
        let mut styles = self.styles.iter().peekable();
        let spans = self
            .roles
            .iter()
            .filter(|span| span.range.start < range.end && span.range.end > range.start)
            .map(|span| {
                let key = |range: &std::ops::Range<usize>| (range.start, range.end);
                while styles
                    .next_if(|style| key(&style.range) < key(&span.range))
                    .is_some()
                {}
                let flags = styles
                    .peek()
                    .filter(|style| style.range == span.range)
                    .map_or(0, |style| {
                        u8::from(style.weight >= 700)
                            | u8::from(style.italic) << 1
                            | u8::from(style.underline) << 2
                    });
                viewer::Span {
                    start: (span.range.start.max(range.start) - range.start) as u32,
                    end: (span.range.end.min(range.end) - range.start) as u32,
                    role: span.role,
                    flags,
                }
            })
            .collect();
        let start = self.anchors[first].source_offset;
        let end = self.anchors[last].source_offset;
        let row_start = |at: usize| at == 0 || self.text[..at].ends_with('\n');
        let after = range.end < self.text.len() || self.after;
        Some(viewer::TextPage {
            revision: self.revision,
            source: viewer::SourceRange {
                offset: start,
                length: end - start,
            },
            text: text.to_owned(),
            spans,
            anchors: self.anchors[first..=last]
                .iter()
                .map(|anchor| viewer::Anchor {
                    text_offset: anchor.text_offset - shift,
                    source_offset: anchor.source_offset,
                })
                .collect(),
            has_before: range.start > 0 || self.before,
            has_after: after,
            // Like the provider's flag, either cut edge; the page's own first row is
            // never part of a range that starts inside it.
            partial_line: (range.start > 0 && !row_start(range.start))
                || (after && !text.ends_with('\n')),
        })
    }

    pub fn binary(page: viewer::BinaryPage, bytes: &[u8]) -> Self {
        use std::fmt::Write;
        let mut text = String::new();
        let mut anchors = Vec::with_capacity(bytes.len() + 1);
        for (row, line) in bytes.chunks(16).enumerate() {
            let offset = page.source.offset + (row as u64 * 16);
            let _ = write!(text, "{offset:016X}  ");
            for index in 0..16 {
                if let Some(byte) = line.get(index) {
                    anchors.push(viewer::Anchor {
                        text_offset: text.len() as u32,
                        source_offset: offset + index as u64,
                    });
                    let _ = write!(text, "{byte:02X} ");
                } else {
                    text.push_str("   ");
                }
            }
            if row * 16 + line.len() == bytes.len() {
                anchors.push(viewer::Anchor {
                    text_offset: text.len() as u32,
                    source_offset: page.source.offset + bytes.len() as u64,
                });
            }
            text.push_str(" │ ");
            for byte in line {
                text.push(if (32..127).contains(byte) {
                    char::from(*byte)
                } else {
                    '·'
                });
            }
            text.push('\n');
        }
        Self {
            text: text.into(),
            tables: Vec::new(),
            document_blocks: Vec::new(),
            links: Default::default(),
            spans: vec![],
            roles: vec![],
            styles: vec![],
            style_size: 14.0,
            anchors,
            start: page.source.offset,
            end: page.source.offset + page.source.length,
            before: page.has_before,
            after: page.has_after,
            partial_line: false,
            revision: page.revision,
        }
    }

    pub fn document(page: document::DocumentPage, appearance: &ViewerAppearance) -> Self {
        let palette = Palette::new(appearance);
        let mut text = String::new();
        let mut roles = Vec::new();
        let mut styles = Vec::new();
        let mut anchors = Vec::new();
        let mut tables = Vec::new();
        let mut document_blocks = Vec::new();
        let mut links = PageLinks::default();
        for block in page.blocks {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            let prefix = block_prefix(block.kind);
            let block_start = text.len();
            text.push_str(prefix);
            let start = text.len();
            text.push_str(&block.text.text);
            links.links.extend(block.links.iter().map(|link| PageLink {
                range: start + link.start as usize..start + link.end as usize,
                target: link.target.as_str().into(),
            }));
            if block.kind == document::BLOCK_HEADING {
                links.headings.push(PageHeading {
                    range: start..text.len(),
                    source: block.text.source.offset,
                });
            }
            document_blocks.push(DocumentBlock {
                range: block_start..text.len(),
                kind: match block.kind {
                    document::BLOCK_HEADING => DocumentKind::Heading(block.heading_level),
                    document::BLOCK_CODE => DocumentKind::Code,
                    document::BLOCK_QUOTE => DocumentKind::Quote,
                    document::BLOCK_LIST_ITEM => DocumentKind::ListItem,
                    document::BLOCK_RULE => DocumentKind::Rule,
                    _ => DocumentKind::Paragraph,
                },
                depth: block.depth,
            });
            if let Some(row) = &block.table {
                tables.push(TableRow {
                    range: start..text.len(),
                    header: row.header,
                    cells: row
                        .cells
                        .iter()
                        .map(|cell| TableCell {
                            range: start + cell.start as usize..start + cell.end as usize,
                            alignment: match cell.alignment {
                                document::TABLE_ALIGN_CENTER => CellAlignment::Center,
                                document::TABLE_ALIGN_RIGHT => CellAlignment::Right,
                                _ => CellAlignment::Left,
                            },
                        })
                        .collect(),
                });
            }
            anchors.extend(block.text.anchors.iter().map(|anchor| viewer::Anchor {
                text_offset: start as u32 + anchor.text_offset,
                source_offset: anchor.source_offset,
            }));
            if block.kind == document::BLOCK_HEADING && start < text.len() {
                roles.push(RoleSpan {
                    range: start..text.len(),
                    role: viewer::STYLE_HEADING,
                });
            } else {
                roles.extend(block.text.spans.iter().map(|span| RoleSpan {
                    range: start + span.start as usize..start + span.end as usize,
                    role: span.role,
                }));
            }
            append_document_styles(&block, start, appearance.font_size, &mut styles);
        }
        Self {
            text: text.into(),
            spans: roles
                .iter()
                .map(|span| ColorSpan {
                    range: span.range.clone(),
                    color: palette.color(span.role),
                })
                .collect(),
            roles,
            styles,
            tables,
            document_blocks,
            links,
            style_size: appearance.font_size,
            anchors,
            start: page.source.offset,
            end: page.source.offset + page.source.length,
            before: page.has_before,
            after: page.has_after,
            partial_line: false,
            revision: page.revision,
        }
    }

    /// Reflow the accepted decoded page without changing text, source anchors or the
    /// chosen font. GitHub alone uses semantic block geometry and decoration.
    pub(crate) fn layout(
        &self,
        renderer: &mut TextRenderer,
        options: &TextOptions<'_>,
        github: bool,
        background: [u8; 4],
    ) -> Result<TextPage, midnight_viewer_render::LayoutError> {
        let styles = self.scaled_styles(options);
        if github && !self.document_blocks.is_empty() {
            renderer.layout_document(
                &self.text,
                options,
                &DocumentStyle {
                    colors: &self.spans,
                    styles: &styles,
                    tables: &self.tables,
                    blocks: &self.document_blocks,
                    background,
                    start_of_document: !self.before,
                },
            )
        } else {
            renderer.layout_with_tables(&self.text, options, &self.spans, &styles, &self.tables)
        }
    }

    /// Lay out unwrapped rows as row groups (`TextRenderer::layout_rows`), sharing the
    /// groups of `previous` (the page laid out before, and its layout) that this page
    /// repeats: a refill shapes only the rows it adds.
    pub(crate) fn layout_rows(
        &self,
        renderer: &mut TextRenderer,
        options: &TextOptions<'_>,
        previous: Option<(&Page, &TextPage)>,
    ) -> Result<(TextPage, RowLayout), midnight_viewer_render::LayoutError> {
        let styles = self.scaled_styles(options);
        let reuse = previous.and_then(|(page, shaped)| Some((shaped, page.shift_to(self)?)));
        renderer.layout_rows(&self.text, options, &self.spans, &styles, reuse)
    }

    /// Styles at `options`' font size: they were converted at `style_size`.
    pub(crate) fn scaled_styles(&self, options: &TextOptions<'_>) -> Vec<StyleSpan> {
        self.styles
            .iter()
            .cloned()
            .map(|mut style| {
                style.size = (style.size * options.size / self.style_size.max(1.0))
                    .min(256.0 / options.scale);
                style
            })
            .collect()
    }

    /// What takes an offset of this page's text to the same source byte in `next`'s, from a
    /// source offset that both pages anchor; `None` without one, or for another revision.
    fn shift_to(&self, next: &Page) -> Option<isize> {
        if self.revision != next.revision {
            return None;
        }
        let first = next
            .anchors
            .partition_point(|anchor| anchor.source_offset < self.start);
        next.anchors[first..]
            .iter()
            .take_while(|anchor| anchor.source_offset <= self.end)
            .find_map(|anchor| {
                let at = self
                    .anchors
                    .binary_search_by_key(&anchor.source_offset, |own| own.source_offset)
                    .ok()?;
                Some(anchor.text_offset as isize - self.anchors[at].text_offset as isize)
            })
    }
}

fn append_document_styles(
    block: &document::Block,
    start: usize,
    size: f32,
    styles: &mut Vec<StyleSpan>,
) {
    let strikes = block.strikethrough.as_deref().unwrap_or_default();
    let mut boundaries = vec![0, block.text.text.len()];
    for span in &block.text.spans {
        boundaries.extend([span.start as usize, span.end as usize]);
    }
    for strike in strikes {
        boundaries.extend([strike.start as usize, strike.end as usize]);
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    let mut span_index = 0;
    let mut strike_index = 0;
    for range in boundaries.windows(2) {
        let [a, b] = [range[0], range[1]];
        while block
            .text
            .spans
            .get(span_index)
            .is_some_and(|span| span.end as usize <= a)
        {
            span_index += 1;
        }
        while strikes
            .get(strike_index)
            .is_some_and(|strike| strike.end as usize <= a)
        {
            strike_index += 1;
        }
        let span = block
            .text
            .spans
            .get(span_index)
            .filter(|span| span.start as usize <= a);
        let flags = span.map_or(0, |span| span.flags);
        let strikethrough = strikes
            .get(strike_index)
            .is_some_and(|strike| strike.start as usize <= a);
        let monospace = block.kind == document::BLOCK_CODE
            || span.is_some_and(|span| span.role == viewer::STYLE_CODE);
        let heading = block.kind == document::BLOCK_HEADING;
        if flags != 0 || strikethrough || monospace || heading {
            styles.push(StyleSpan {
                range: start + a..start + b,
                size: if heading {
                    size * (1.75 - f32::from(block.heading_level.min(6)) * 0.1)
                } else {
                    size
                },
                weight: if flags & 1 != 0 || heading { 700 } else { 400 },
                italic: flags & 2 != 0,
                underline: flags & 4 != 0,
                strikethrough,
                monospace,
            });
        }
    }
}

#[cfg(test)]
mod github_layout_tests {
    use super::*;

    #[test]
    fn github_layout_keeps_source_anchors_and_font_scaling_without_changing_other_presets() {
        let appearance = ViewerAppearance {
            family: "sans-serif".into(),
            font_size: 16.0,
            foreground: [31, 35, 40, 255],
            background: [255; 4],
            selection: [50, 100, 180, 255],
            selection_text: [0; 4],
            accent: [200, 80, 40, 255],
        };
        let page = Page::document(
            document::DocumentPage {
                revision: 1,
                source: viewer::SourceRange {
                    offset: 0,
                    length: 22,
                },
                has_before: false,
                has_after: false,
                blocks: vec![
                    block(document::BLOCK_HEADING, 1, "Heading", 0),
                    block(document::BLOCK_CODE, 0, "let value = 1;", 8),
                ],
            },
            &appearance,
        );
        let options = TextOptions {
            family: "sans-serif",
            size: 16.0,
            foreground: appearance.foreground,
            wrap_width: Some(400.0),
            line_height: Some(1.5),
            ..Default::default()
        };
        let mut renderer = TextRenderer::default();
        let github = page
            .layout(&mut renderer, &options, true, appearance.background)
            .unwrap();
        let legacy = page
            .layout(&mut renderer, &options, false, appearance.background)
            .unwrap();
        let large = page
            .layout(
                &mut renderer,
                &TextOptions {
                    size: 24.0,
                    ..options
                },
                true,
                appearance.background,
            )
            .unwrap();
        assert_eq!(legacy.caret_geometry(9).unwrap().x0, 0.0);
        assert_eq!(github.caret_geometry(9).unwrap().x0, 16.0);
        assert_eq!(large.caret_geometry(9).unwrap().x0, 24.0);
        assert_eq!(
            github.selected_text(0..page.text.len()).unwrap(),
            &*page.text
        );
        assert_eq!(
            legacy.selected_text(0..page.text.len()).unwrap(),
            &*page.text
        );
        assert_eq!(
            (page.anchors[1].text_offset, page.anchors[1].source_offset),
            (9, 8)
        );
    }

    fn block(kind: u16, heading_level: u8, text: &str, offset: u64) -> document::Block {
        document::Block {
            kind,
            heading_level,
            depth: 0,
            links: vec![],
            table: None,
            strikethrough: None,
            text: viewer::TextPage {
                revision: 1,
                source: viewer::SourceRange {
                    offset,
                    length: text.len() as u64,
                },
                text: text.into(),
                spans: vec![],
                anchors: vec![viewer::Anchor {
                    text_offset: 0,
                    source_offset: offset,
                }],
                has_before: false,
                has_after: false,
                partial_line: false,
            },
        }
    }
}
