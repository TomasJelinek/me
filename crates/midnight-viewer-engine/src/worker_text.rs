//! Source coordinates and presentation prepared on the viewer worker.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Coordinate {
    pub source_offset: u64,
    pub line: u64,
    pub column: Option<u64>,
}

/// One logical line start of the current page. Its number is shaped only when painted.
pub(super) struct GutterLine {
    pub y: f32,
    pub line: u64,
    pub label: Option<TextPage>,
}

#[derive(Default)]
pub(super) struct Presentation {
    pub syntax: syntax::SourceSyntax,
    pub coordinate: Option<Coordinate>,
    pub locate_request: Option<(u64, u64)>,
    pub located_start: Option<u64>,
    pub unavailable: bool,
    pub locate_unsupported: bool,
    pub locate_retry_at: Option<std::time::Instant>,
    pub locate_retries: u8,
    pub gutter: Option<Vec<GutterLine>>,
    /// The line breaks of the shown page's text, found when first asked for.
    lines: std::cell::RefCell<Option<Arc<LineIndex>>>,
}

/// The byte offsets of a page text's line breaks, in order: a status line, a strip's hash
/// or the gutter finds a line or its start without walking the text.
pub(super) struct LineIndex {
    /// The text the offsets belong to; a page with other text has an index of its own.
    text: Arc<str>,
    /// `\n`, U+2028 and U+2029: each starts a numbered line.
    lines: Vec<usize>,
    /// `\r`, which also ends a row of the strips' hash (`Worker::strip_hash`).
    returns: Vec<usize>,
}

impl LineIndex {
    fn new(text: &Arc<str>) -> Self {
        // Each kind of break is searched for on its own (`str::find` skips the bytes between
        // them word by word): a page of long rows holds up to a MiB, and each refill
        // indexes a new one.
        let breaks = |kind: char| {
            let (mut found, mut from) = (Vec::new(), 0);
            while let Some(at) = text[from..].find(kind) {
                found.push(from + at);
                from += at + kind.len_utf8();
            }
            found
        };
        let mut lines = breaks('\n');
        for separator in ['\u{2028}', '\u{2029}'] {
            let separators = breaks(separator);
            if !separators.is_empty() {
                lines.extend(separators);
                lines.sort_unstable();
            }
        }
        let returns = breaks('\r');
        Self {
            text: text.clone(),
            lines,
            returns,
        }
    }

    /// Line breaks that start before byte `index`.
    fn before(&self, index: usize) -> usize {
        self.lines.partition_point(|&at| at < index)
    }

    /// The byte after line break `number` (0-based), where its line starts.
    fn start(&self, number: usize) -> usize {
        let at = self.lines[number];
        at + if self.text.as_bytes()[at] == b'\n' {
            1
        } else {
            3
        }
    }

    /// One byte past the last `\n`, `\r`, U+2028 or U+2029 that starts before `index`,
    /// or 0: where the strips' hash takes a row's logical line to start.
    pub fn row_line_start(&self, index: usize) -> usize {
        let last = |breaks: &[usize]| {
            breaks[..breaks.partition_point(|&at| at < index)]
                .last()
                .map_or(0, |at| at + 1)
        };
        last(&self.lines).max(last(&self.returns))
    }
}

impl Presentation {
    pub fn page(&mut self, previous: Option<&Page>, page: &Page) {
        // An optional bounded Locate may decline this page without disabling
        // cheap coordinates on a later nearby page.
        self.unavailable = false;
        self.locate_retry_at = None;
        self.locate_retries = 0;
        self.located_start = None;
        self.coordinate = (!page.before)
            .then_some(Coordinate {
                source_offset: page.start,
                line: 1,
                column: Some(1),
            })
            .or_else(|| {
                let previous = previous?;
                let first = page
                    .anchors
                    .partition_point(|anchor| anchor.source_offset < previous.start);
                let transferred = page
                    .anchors
                    .get(first)
                    .filter(|anchor| anchor.source_offset <= previous.end)
                    .and_then(|anchor| {
                        previous
                            .anchors
                            .binary_search_by_key(&anchor.source_offset, |anchor| {
                                anchor.source_offset
                            })
                            .ok()
                    })
                    .and_then(|index| {
                        self.at(previous, previous.anchors[index].text_offset as usize)
                    });
                transferred.or_else(|| {
                    self.coordinate.filter(|coordinate| {
                        page.anchors
                            .binary_search_by_key(&coordinate.source_offset, |anchor| {
                                anchor.source_offset
                            })
                            .is_ok()
                    })
                })
            });
        self.gutter = None;
        *self.lines.get_mut() = None;
    }

    /// The line breaks of `page`'s text, indexed once per text.
    pub fn line_index(&self, page: &Page) -> Arc<LineIndex> {
        let mut cached = self.lines.borrow_mut();
        if let Some(index) = cached
            .as_ref()
            .filter(|index| Arc::ptr_eq(&index.text, &page.text))
        {
            return index.clone();
        }
        let index = Arc::new(LineIndex::new(&page.text));
        *cached = Some(index.clone());
        index
    }

    pub fn at(&self, page: &Page, index: usize) -> Option<Coordinate> {
        let mut position = self.coordinate?;
        let start = self.start_index(page)?;
        let lines = self.line_index(page);
        // The column after the last of the `before` line breaks, where there is one.
        let column_after_break = |before: usize| {
            let line = lines.start(before.checked_sub(1)?);
            Some(page.text.get(line..index)?.chars().count() as u64 + 1)
        };
        if index >= start {
            let between = page.text.get(start..index)?;
            let before = lines.before(index);
            let breaks = (before - lines.before(start)) as u64;
            if breaks == 0 {
                position.column = position
                    .column
                    .and_then(|column| column.checked_add(between.chars().count() as u64));
            } else {
                position.line = position.line.checked_add(breaks)?;
                position.column = column_after_break(before);
            }
        } else {
            let between = page.text.get(index..start)?;
            let before = lines.before(index);
            let breaks = (lines.before(start) - before) as u64;
            position.line = position.line.checked_sub(breaks)?;
            position.column = if breaks == 0 {
                position
                    .column
                    .and_then(|column| column.checked_sub(between.chars().count() as u64))
            } else {
                // The first fragment's missing logical-line prefix is unknown;
                // keep Locate rather than inventing its global scalar column.
                column_after_break(before)
            };
        }
        // Anchors are in strictly increasing text order (`viewer::TextPage::validate`).
        let at = page
            .anchors
            .partition_point(|anchor| (anchor.text_offset as usize) < index);
        position.source_offset = page
            .anchors
            .get(at)
            .filter(|anchor| anchor.text_offset as usize == index)
            .map_or(position.source_offset, |anchor| anchor.source_offset);
        Some(position)
    }

    fn start_index(&self, page: &Page) -> Option<usize> {
        let position = self.coordinate?;
        if position.source_offset == page.start {
            Some(0)
        } else {
            // Source offsets never decrease along the anchors: this is the first anchor
            // at the coordinate's offset, as a linear search finds it.
            let at = page
                .anchors
                .partition_point(|anchor| anchor.source_offset < position.source_offset);
            page.anchors
                .get(at)
                .filter(|anchor| anchor.source_offset == position.source_offset)
                .map(|anchor| anchor.text_offset as usize)
        }
    }

    fn line_starts(&self, page: &Page) -> Vec<(usize, u64)> {
        let (Some(position), Some(start)) = (self.coordinate, self.start_index(page)) else {
            return Vec::new();
        };
        let lines = self.line_index(page);
        let Some(mut line) = position.line.checked_sub(lines.before(start) as u64) else {
            return Vec::new();
        };
        let mut starts = vec![(0, line)];
        for number in 0..lines.lines.len() {
            let Some(next) = line.checked_add(1) else {
                break;
            };
            line = next;
            starts.push((lines.start(number), line));
        }
        starts
    }
}

impl Worker {
    pub(super) fn cancel_locate(&mut self) {
        if let Some((request, _)) = self.text.locate_request.take()
            && let Some(session) = &self.session
        {
            session.cancel(request);
        }
    }

    fn locate_candidate(&self) -> Option<(&Session, u64)> {
        if self.mode != viewer::MODE_SOURCE
            || self.page.as_ref().is_some_and(|page| {
                self.text.coordinate.is_some_and(|coordinate| {
                    coordinate.source_offset == page.start && coordinate.column.is_some()
                }) || self.text.located_start == Some(page.start)
            })
            || self.text.unavailable
            || self.text.locate_unsupported
            || self.text.locate_request.is_some()
            || self.viewport_request.is_some()
        {
            return None;
        }
        Some((self.session.as_ref()?, self.page.as_ref()?.start))
    }

    pub(super) fn locate_retry_deadline(&self) -> Option<std::time::Instant> {
        self.locate_candidate()?;
        self.text.locate_retry_at
    }

    pub(super) fn locate_source(&mut self) {
        if self
            .text
            .locate_retry_at
            .is_some_and(|at| std::time::Instant::now() < at)
        {
            return;
        }
        let Some((session, start)) = self.locate_candidate() else {
            return;
        };
        match session.try_locate(messages::Locate {
            source_anchor: start,
        }) {
            Ok(id) => self.text.locate_request = Some((id, start)),
            Err(midnight_plugin_host::AdmissionError::Capacity) => self.retry_locate(),
            Err(_) => {
                self.text.located_start = Some(start);
                self.text.unavailable = true;
            }
        }
    }

    pub(super) fn retry_locate(&mut self) {
        self.text.locate_retries = self.text.locate_retries.saturating_add(1).min(5);
        let millis = 20u64 << self.text.locate_retries;
        self.text.locate_retry_at = Some(std::time::Instant::now() + Duration::from_millis(millis));
    }

    pub(super) fn located(&mut self, id: u64, position: &viewer::TextPosition) {
        if let Some((request, start)) = self.text.locate_request
            && request == id
            && let Some(page) = &self.page
            && page.start == start
            && position.source_offset >= start
            && position.source_offset <= page.end
            && (position.source_offset == start
                || page
                    .anchors
                    .iter()
                    .any(|anchor| anchor.source_offset == position.source_offset))
        {
            self.text.coordinate = Some(Coordinate {
                source_offset: position.source_offset,
                line: position.line,
                column: Some(position.column),
            });
            self.text.gutter = None;
            self.raster.invalidate();
            self.dirty = true;
        }
    }

    pub(super) fn text_margin(&self) -> f32 {
        let width = self.geometry.width as f32;
        let scale = self.geometry.scale;
        if self.mode == viewer::MODE_SOURCE && self.preferences.line_numbers {
            // File length bounds its possible line count. Stable across viewport
            // arrivals and asynchronous indexing, including unnumbered fragments.
            let digits = self.length.max(999).ilog10() + 1;
            ((digits as f32 + 2.0) * self.appearance.font_size * 0.65 * scale)
                .ceil()
                .min((width - 1.0).max(0.0))
        } else if self.mode == viewer::MODE_DOCUMENT {
            let (padding, maximum) = match self.preferences.markdown_preset {
                MarkdownPreset::Compact => (8.0, None),
                MarkdownPreset::GitHub => (
                    if width / scale >= 768.0 { 32.0 } else { 16.0 },
                    Some(980.0),
                ),
                MarkdownPreset::Comfortable => (28.0, Some(760.0)),
            };
            // Full width keeps the preset's padding and drops its centred reading column.
            let column = maximum
                .filter(|_| !self.preferences.markdown_full_width)
                .map_or(0.0, |maximum: f32| (width - maximum * scale) / 2.0);
            (padding * scale)
                .max(column)
                .min(((width - 1.0) / 2.0).max(0.0))
        } else {
            0.0
        }
    }

    pub(super) fn text_width(&self) -> f32 {
        let margin = self.text_margin();
        (self.geometry.width as f32
            - margin
                * if self.mode == viewer::MODE_DOCUMENT {
                    2.0
                } else {
                    1.0
                })
        .max(1.0)
    }

    pub(super) fn line_height(&self) -> Option<f32> {
        (self.mode == viewer::MODE_DOCUMENT).then_some(match self.preferences.markdown_preset {
            MarkdownPreset::Compact => 1.25,
            MarkdownPreset::GitHub => 1.5,
            MarkdownPreset::Comfortable => 1.8,
        })
    }

    pub(super) fn source_status(&self, page: &Page, shaped: &TextPage) -> String {
        if self.mode != viewer::MODE_SOURCE {
            return String::new();
        }
        let index = self
            .selection
            .map(|(_, end)| end)
            .or_else(|| {
                shaped
                    .line_at_y(self.origin[1] + 0.5)
                    .ok()
                    .map(|(range, _)| range.start)
            })
            .unwrap_or(0);
        match self.text.at(page, index) {
            Some(Coordinate {
                line,
                column: Some(column),
                ..
            }) => format!("Ln {line}, Col {column}  "),
            Some(Coordinate {
                line, column: None, ..
            }) => format!("Ln {line}, Col unavailable  "),
            None if self.text.unavailable
                || (self.text.coordinate.is_some() && self.text.locate_request.is_none()) =>
            {
                "Line/column unavailable  ".into()
            }
            None => "Line/column indexing…  ".into(),
        }
    }

    /// Position every logical line start of the page. Shaping waits for painting.
    pub(super) fn prepare_gutter(&mut self) -> Result<(), String> {
        if self.mode != viewer::MODE_SOURCE
            || !self.preferences.line_numbers
            || self.text.gutter.is_some()
        {
            return Ok(());
        }
        let (Some(page), Some(shaped)) = (&self.page, &self.shaped) else {
            return Ok(());
        };
        let mut lines = Vec::new();
        for (index, line) in self.text.line_starts(page) {
            let y = shaped
                .caret_geometry(index)
                .map_err(|error| error.to_string())?
                .y0 as f32;
            lines.push(GutterLine {
                y,
                line,
                label: None,
            });
        }
        self.text.gutter = Some(lines);
        Ok(())
    }
}

/// Paint the gutter band of `raster`, shaping and caching only the numbers of rows that
/// can intersect it.
pub(super) fn paint_gutter(
    renderer: &mut TextRenderer,
    text: &mut Presentation,
    appearance: &ViewerAppearance,
    geometry: ViewerGeometry,
    origin: [f32; 2],
    margin: f32,
    raster: &mut midnight_viewer_render::RasterMut<'_>,
) -> Result<(), String> {
    let width = (margin as usize).min(raster.width() as usize);
    let stride = raster.width() as usize * 4;
    // The app theme uses opaque backgrounds; still preserve premultiplication.
    let background = appearance.background;
    let color = [
        ((u16::from(background[0]) * u16::from(background[3]) + 127) / 255) as u8,
        ((u16::from(background[1]) * u16::from(background[3]) + 127) / 255) as u8,
        ((u16::from(background[2]) * u16::from(background[3]) + 127) / 255) as u8,
        background[3],
    ];
    for row in raster.rgba_mut().chunks_exact_mut(stride) {
        for pixel in row[..width * 4].as_chunks_mut::<4>().0 {
            pixel.copy_from_slice(&color);
        }
    }
    let Some(lines) = &mut text.gutter else {
        return Ok(());
    };
    let options = TextOptions {
        family: "monospace",
        size: appearance.font_size,
        scale: geometry.scale,
        foreground: appearance.foreground,
        ..TextOptions::default()
    };
    let bottom = origin[1] + raster.height() as f32;
    // A number is one row tall. Line starts are ordered by y, so rows that end above the
    // band are skipped with a two-row allowance and painting stops below the band.
    let reach = appearance.font_size * geometry.scale * 2.0;
    let first = lines.partition_point(|line| line.y + reach < origin[1]);
    for line in &mut lines[first..] {
        if line.y > bottom {
            break;
        }
        if line.label.is_none() {
            line.label = Some(
                renderer
                    .layout_with_options(&line.line.to_string(), &options, &[])
                    .map_err(|error| error.to_string())?,
            );
        }
        let Some(label) = &line.label else {
            continue;
        };
        if line.y + label.height() < origin[1] {
            continue;
        }
        let x = (margin - label.width() - 8.0 * geometry.scale).max(0.0);
        renderer
            .paint_annotation_at_into(label, raster, [0.0, origin[1]], [x, line.y])
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod line_index_tests {
    use super::*;

    fn is_line_break(character: char) -> bool {
        matches!(character, '\n' | '\u{2028}' | '\u{2029}')
    }

    /// `Presentation::at` as it walked the text before the line index.
    fn walked(position: Option<Coordinate>, page: &Page, index: usize) -> Option<Coordinate> {
        let mut position = position?;
        let start = if position.source_offset == page.start {
            0
        } else {
            page.anchors
                .iter()
                .find(|anchor| anchor.source_offset == position.source_offset)
                .map(|anchor| anchor.text_offset as usize)?
        };
        if index >= start {
            for character in page.text.get(start..index)?.chars() {
                if is_line_break(character) {
                    position.line = position.line.checked_add(1)?;
                    position.column = Some(1);
                } else {
                    position.column = position.column.and_then(|column| column.checked_add(1));
                }
            }
        } else {
            let between = page.text.get(index..start)?;
            let lines = between.chars().filter(|c| is_line_break(*c)).count() as u64;
            position.line = position.line.checked_sub(lines)?;
            position.column = if lines == 0 {
                position
                    .column
                    .and_then(|column| column.checked_sub(between.chars().count() as u64))
            } else {
                let prefix = page.text.get(..index)?;
                prefix
                    .char_indices()
                    .rfind(|(_, c)| is_line_break(*c))
                    .map(|(at, newline)| {
                        prefix[at + newline.len_utf8()..].chars().count() as u64 + 1
                    })
            };
        }
        position.source_offset = page
            .anchors
            .iter()
            .find(|anchor| anchor.text_offset as usize == index)
            .map_or(position.source_offset, |anchor| anchor.source_offset);
        Some(position)
    }

    /// A page of every kind of line break, CRLF and multi-byte scalars, with anchors at
    /// most scalars whose source offsets repeat now and then.
    fn page() -> Page {
        const PIECES: [&str; 11] = [
            "a", "bc", "é", "€", "😀", "\n", "\r", "\r\n", "\u{2028}", "\u{2029}", "\t",
        ];
        let mut text = String::new();
        let mut seed = 7u64;
        for _ in 0..400 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            text.push_str(PIECES[(seed >> 33) as usize % PIECES.len()]);
        }
        let mut anchors = Vec::new();
        let mut source = 1000;
        for (at, _) in text.char_indices().chain([(text.len(), ' ')]) {
            if at % 3 != 2 || at == text.len() {
                anchors.push(viewer::Anchor {
                    text_offset: at as u32,
                    source_offset: source,
                });
            }
            if at % 5 != 1 {
                source += 1;
            }
        }
        let page = viewer::TextPage {
            revision: 1,
            source: viewer::SourceRange {
                offset: 1000,
                length: anchors.last().unwrap().source_offset - 1000,
            },
            text,
            spans: vec![],
            anchors,
            has_before: true,
            has_after: true,
            partial_line: true,
        };
        page.validate().unwrap();
        Page::text(page, &super::super::tests::worker().0.appearance)
    }

    #[test]
    fn indexed_lines_and_columns_match_the_walked_ones() {
        let page = page();
        let mut coordinates = vec![None];
        for anchor in page.anchors.iter().step_by(7) {
            for column in [Some(40), Some(1), None] {
                coordinates.push(Some(Coordinate {
                    source_offset: anchor.source_offset,
                    line: 500,
                    column,
                }));
            }
        }
        // A line too small to subtract the breaks before it, and an offset no anchor has.
        coordinates.push(Some(Coordinate {
            source_offset: page.anchors[page.anchors.len() / 2].source_offset,
            line: 2,
            column: Some(1),
        }));
        coordinates.push(Some(Coordinate {
            source_offset: page.end + 5,
            line: 9,
            column: Some(1),
        }));
        let mut presentation = Presentation::default();
        let mut compared = 0;
        for coordinate in coordinates {
            presentation.coordinate = coordinate;
            for index in 0..=page.text.len() + 1 {
                assert_eq!(
                    presentation.at(&page, index),
                    walked(coordinate, &page, index),
                    "{coordinate:?} at {index}"
                );
                compared += 1;
            }
        }
        assert!(compared > 10_000);
    }

    #[test]
    fn a_strip_row_starts_its_line_after_the_last_break_before_it() {
        let page = page();
        let index = LineIndex::new(&page.text);
        for start in (0..=page.text.len()).filter(|at| page.text.is_char_boundary(*at)) {
            let walked = page.text[..start]
                .rfind(['\n', '\r', '\u{2028}', '\u{2029}'])
                .map_or(0, |at| at + 1);
            assert_eq!(index.row_line_start(start), walked, "{start}");
        }
    }

    #[test]
    fn gutter_line_starts_follow_every_line_break() {
        let page = page();
        let mut presentation = Presentation::default();
        let anchor = &page.anchors[page.anchors.len() / 3];
        presentation.coordinate = Some(Coordinate {
            source_offset: anchor.source_offset,
            line: 500,
            column: None,
        });
        let start = page
            .anchors
            .iter()
            .find(|candidate| candidate.source_offset == anchor.source_offset)
            .unwrap()
            .text_offset as usize;
        let mut line = 500
            - page.text[..start]
                .chars()
                .filter(|c| is_line_break(*c))
                .count() as u64;
        let mut walked = vec![(0, line)];
        for (at, character) in page.text.char_indices() {
            if is_line_break(character) {
                line += 1;
                walked.push((at + character.len_utf8(), line));
            }
        }
        assert_eq!(presentation.line_starts(&page), walked);
    }

    #[test]
    fn a_new_page_text_is_indexed_again() {
        let page = page();
        let presentation = Presentation::default();
        let first = presentation.line_index(&page);
        assert!(Arc::ptr_eq(&first, &presentation.line_index(&page)));
        let mut other = page.clone();
        other.text = Arc::from("one\ntwo");
        let second = presentation.line_index(&other);
        assert_eq!(second.lines, [3]);
        assert!(!Arc::ptr_eq(&first, &second));
    }
}
