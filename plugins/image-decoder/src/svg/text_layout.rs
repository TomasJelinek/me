//! Bounded text layout, estimated before usvg converts the document.
//!
//! usvg lays text out one chunk at a time: a chunk is a line of a `text` element that
//! starts at a character with an absolute `x` or `y` (or at a `textPath`). Every text run
//! of a chunk (the character data between two tags or comments) shapes the whole chunk
//! again with its font, and every glyph of a run after the first is then looked up by a
//! linear search of the chunk's glyphs (`process_chunk` in usvg 0.48.1's
//! `text/layout.rs`). Placing the chunk's glyphs also counts, for each glyph cluster, the
//! characters before it. A chunk therefore takes time growing with its runs times its
//! characters and with the square of its characters, whatever their values: one chunk of
//! 5,000 one-letter runs took 3.5 s, 100,000 letters in one run 2.2 s, and one letter
//! followed by a `tspan` of 200,000 letters 32 s.
//!
//! This pass charges each `text` element every time it is converted (each `use` of it
//! again): per chunk, its runs times its bytes plus its bytes squared over a divisor,
//! smaller once the chunk has two runs. It splits chunks only where usvg
//! certainly does, at a `tspan` with a plain number in `x` or `y` whose own text starts
//! the chunk and that nothing can hide or shrink to size zero, so the estimate never falls
//! below usvg's work. Multi-line labels and exported paragraphs, one positioned `tspan`
//! per line, cost about their bytes.
use super::document::{SVG_NAMESPACE, limit};
use resvg::usvg::roxmltree::Node;
use std::{collections::HashMap, io};

/// Most text layout work in one document. One unit is one byte shaped for one run, about
/// 140 ns of release work here (5,000 one-letter runs in one chunk, 25 million units,
/// took 3.5 s), so 2^24 units is about two seconds. Lines of up to about 100 characters
/// in one or two runs cost under three units per byte, so even 4 MiB of them fit.
pub(super) const MAX_TEXT_LAYOUT: u64 = 1 << 24;
/// Units per byte pair of a chunk of one run: placing its clusters takes about 0.22 ns per
/// pair (100,000 letters in one run took 2.2 s), 1/636 unit, rounded up to 1/512.
const SQUARE_DIVISOR: u64 = 512;
/// The same for a chunk of two runs or more, whose glyph lookups add about 0.6 ns per
/// pair (one letter and a `tspan` of 200,000 letters took 32 s), 1/175 unit, rounded up
/// to 1/128.
const SQUARE_DIVISOR_RUNS: u64 = 128;
/// Whether text that declares no font size has a positive one: usvg's default
/// (`usvg::Options::font_size`) is 12.
const DEFAULT_SIZED: bool = true;

/// The text layout estimate of a document's `text` elements.
pub(super) struct TextLayout {
    /// Style rules may hide a `tspan` or change its size, so no chunk split is certain.
    rules_hide: bool,
    /// Work per `text` element, by whether its font size is certainly positive.
    cache: HashMap<(usize, bool), u64>,
    /// Bytes of character data that a `tref` copies, per referenced element.
    copied: HashMap<usize, u64>,
    total: u64,
}

/// One chunk being collected.
#[derive(Default)]
struct Chunk {
    runs: u64,
    bytes: u64,
}

impl Chunk {
    fn add(&mut self, bytes: u64) {
        self.runs += 1;
        self.bytes = self.bytes.saturating_add(bytes);
    }

    fn work(&self) -> u64 {
        let divisor = if self.runs > 1 {
            SQUARE_DIVISOR_RUNS
        } else {
            SQUARE_DIVISOR
        };
        let square = self.bytes.saturating_mul(self.bytes) / divisor;
        self.runs.saturating_mul(self.bytes).saturating_add(square)
    }
}

/// What an element's own declarations make of its font size.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Size {
    /// It declares none and inherits its parent's.
    Inherited,
    /// A positive number with an absolute unit (or none).
    Positive,
    /// Anything else: relative, zero, a keyword or the `font` shorthand.
    Unknown,
}

impl TextLayout {
    /// `sheet` holds every style rule of the document.
    pub(super) fn new(sheet: &simplecss::StyleSheet<'_>) -> Self {
        let rules_hide = sheet.rules.iter().any(|rule| {
            rule.declarations
                .iter()
                .any(|declaration| hides(declaration.name, declaration.value))
        });
        Self {
            rules_hide,
            cache: HashMap::new(),
            copied: HashMap::new(),
            total: 0,
        }
    }

    /// The work charged so far.
    pub(super) fn total(&self) -> u64 {
        self.total
    }

    /// Charge one conversion of the `text` element `node`. `instanced` says that it is
    /// converted as reused content, whose font size the use site may set.
    pub(super) fn charge<'a, 'input>(
        &mut self,
        ids: &HashMap<&'a str, Vec<Node<'a, 'input>>>,
        node: Node<'a, 'input>,
        instanced: bool,
    ) -> io::Result<()> {
        let sized = if instanced {
            size(node) == Size::Positive
        } else {
            match node
                .ancestors()
                .map(size)
                .find(|&size| size != Size::Inherited)
            {
                Some(size) => size == Size::Positive,
                None => DEFAULT_SIZED,
            }
        };
        let key = (node.id().get_usize(), sized);
        let work = match self.cache.get(&key) {
            Some(work) => *work,
            None => {
                let mut chunk = Chunk::default();
                let mut work = 0;
                self.chunks(ids, node, sized, &mut chunk, &mut work);
                let work = work.saturating_add(chunk.work());
                self.cache.insert(key, work);
                work
            }
        };
        self.total = self.total.saturating_add(work);
        if self.total > MAX_TEXT_LAYOUT {
            return Err(limit(format!(
                "This SVG's text needs more than {MAX_TEXT_LAYOUT} layout steps (text runs \
                 times characters of each line), the limit for SVG images."
            )));
        }
        Ok(())
    }

    /// Collect the runs of `parent`'s content into chunks as usvg's text tree keeps them:
    /// character data and `tspan`, `a`, `tref` and (directly in `text`) `textPath`
    /// elements. `sized` says that `parent`'s font size is certainly positive.
    fn chunks<'a, 'input>(
        &mut self,
        ids: &HashMap<&'a str, Vec<Node<'a, 'input>>>,
        parent: Node<'a, 'input>,
        sized: bool,
        chunk: &mut Chunk,
        work: &mut u64,
    ) {
        for child in parent.children() {
            if child.is_text() {
                chunk.add(child.text().map_or(0, str::len) as u64);
                continue;
            }
            if !child.is_element()
                || !child
                    .tag_name()
                    .namespace()
                    .is_none_or(|namespace| namespace == SVG_NAMESPACE)
            {
                continue;
            }
            let sized = match size(child) {
                Size::Inherited => sized,
                size => size == Size::Positive,
            };
            match child.tag_name().name() {
                "tref" => {
                    let bytes = self.copied_bytes(ids, child);
                    if bytes > 0 {
                        chunk.add(bytes);
                    }
                }
                "tspan" | "a" => {
                    if sized && !self.rules_hide && splits(child) {
                        *work = work.saturating_add(chunk.work());
                        *chunk = Chunk::default();
                    }
                    self.chunks(ids, child, sized, chunk, work);
                }
                // usvg skips the characters of a `textPath` it cannot follow, also the
                // first of a positioned `tspan`, so no split inside one is certain.
                "textPath" if parent.tag_name().name() == "text" => {
                    self.chunks(ids, child, false, chunk, work);
                }
                _ => {}
            }
        }
    }

    /// Bytes of the character data a `tref` copies: all text inside the first element
    /// with its ID, as usvg resolves it (`xlink:href` before `href`).
    fn copied_bytes<'a, 'input>(
        &mut self,
        ids: &HashMap<&'a str, Vec<Node<'a, 'input>>>,
        node: Node<'a, 'input>,
    ) -> u64 {
        const XLINK: &str = "http://www.w3.org/1999/xlink";
        let Some(target) = node
            .attribute((XLINK, "href"))
            .or_else(|| node.attribute("href"))
            .and_then(|href| href.trim().strip_prefix('#'))
            .and_then(|id| ids.get(id))
            .and_then(|targets| targets.first())
        else {
            return 0;
        };
        *self
            .copied
            .entry(target.id().get_usize())
            .or_insert_with(|| {
                target
                    .descendants()
                    .filter(Node::is_text)
                    .filter_map(|text| text.text())
                    .map(|text| text.len() as u64)
                    .sum()
            })
    }
}

/// Whether a declaration may hide an element's text or make its font size zero.
fn hides(name: &str, value: &str) -> bool {
    match name.trim() {
        "display" | "transform" | "font" => true,
        "font-size" => font_size(value) != Size::Positive,
        _ => false,
    }
}

/// What `node`'s own attributes and `style` declarations make of its font size.
fn size(node: Node<'_, '_>) -> Size {
    let mut result = Size::Inherited;
    let mut note = |name: &str, value: &str| {
        let declared = match name.trim() {
            "font-size" => font_size(value),
            "font" => Size::Unknown,
            _ => return,
        };
        if result != Size::Unknown {
            result = declared;
        }
    };
    for attribute in node.attributes() {
        if attribute.name() == "style" {
            for declaration in simplecss::DeclarationTokenizer::from(attribute.value()) {
                note(declaration.name, declaration.value);
            }
        } else {
            note(attribute.name(), attribute.value());
        }
    }
    result
}

/// A `font-size` value: positive with an absolute unit (or none), or unknown.
fn font_size(value: &str) -> Size {
    let value = value.trim();
    let unit = value.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    let positive = value[..value.len() - unit.len()]
        .parse::<f64>()
        .is_ok_and(|number| number.is_finite() && number > 1e-30);
    match unit.trim() {
        "" | "px" | "pt" | "pc" | "mm" | "cm" | "in" if positive => Size::Positive,
        _ => Size::Unknown,
    }
}

/// Whether usvg certainly starts a new chunk at the first character of this `tspan`: it
/// has a plain number in `x` or `y`, its own character data comes first and has a visible
/// character, and nothing on it can hide that text.
fn splits(node: Node<'_, '_>) -> bool {
    if node.tag_name().name() != "tspan" {
        return false;
    }
    let positioned = ["x", "y"]
        .iter()
        .any(|name| node.attribute(*name).is_some_and(starts_with_number));
    let first = node
        .first_child()
        .filter(|child| child.is_text())
        .and_then(|child| child.text())
        .is_some_and(|text| text.chars().any(|c| !c.is_whitespace()));
    positioned
        && first
        && node.attributes().all(|attribute| match attribute.name() {
            "display" | "transform" | "systemLanguage" | "requiredFeatures"
            | "requiredExtensions" => false,
            "style" => simplecss::DeclarationTokenizer::from(attribute.value())
                .all(|declaration| !hides(declaration.name, declaration.value)),
            _ => true,
        })
}

/// A list of numbers that starts with a plain number: a sign, digits with at most one
/// decimal point, then the end, white space or a comma.
fn starts_with_number(value: &str) -> bool {
    let value = value.trim_start();
    let value = value.strip_prefix(['+', '-']).unwrap_or(value);
    let rest = value.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    let number = &value[..value.len() - rest.len()];
    number.bytes().any(|byte| byte.is_ascii_digit())
        && number.bytes().filter(|byte| *byte == b'.').count() <= 1
        && rest
            .chars()
            .next()
            .is_none_or(|c| c.is_whitespace() || c == ',')
}

#[cfg(test)]
mod tests {
    use super::*;
    use resvg::usvg::roxmltree::Document;

    /// The layout work of every `text` element of `body`, as drawn content.
    fn work(body: &str) -> u64 {
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg">{body}</svg>"#);
        let document = Document::parse(&svg).unwrap();
        let mut layout = TextLayout::new(&simplecss::StyleSheet::new());
        let ids = HashMap::new();
        for text in document
            .descendants()
            .filter(|node| node.has_tag_name("text"))
        {
            layout.charge(&ids, text, false).unwrap();
        }
        layout.total
    }

    #[test]
    fn a_chunk_costs_its_runs_times_its_bytes_plus_its_bytes_squared() {
        assert_eq!(work("<text>abcd</text>"), 4);
        assert_eq!(work("<text>ab<!---->cd</text>"), 2 * 4);
        let letters = "b".repeat(1023);
        assert_eq!(
            work(&format!("<text>a{letters}</text>")),
            1024 + 1024 * 1024 / SQUARE_DIVISOR
        );
        assert_eq!(
            work(&format!("<text>a<tspan>{letters}</tspan></text>")),
            2 * 1024 + 1024 * 1024 / SQUARE_DIVISOR_RUNS
        );
        // Each conversion counts.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><text id="t">ab<!---->cd</text></defs><use href="#t"/><use href="#t"/></svg>"##;
        let document = Document::parse(svg).unwrap();
        let census = crate::svg::references::check(&document).unwrap();
        assert_eq!(census.text_layout, 2 * 2 * 4);
    }

    #[test]
    fn only_certain_line_starts_split_chunks() {
        let lines = r#"<text><tspan x="1">ab</tspan><tspan x="1" dy="2">cd</tspan></text>"#;
        assert_eq!(work(lines), 2 + 2);
        // Whitespace between line elements is a run of the line before it.
        let spaced = "<text>\n<tspan x=\"1\">ab</tspan>\n<tspan y=\"2\">cd</tspan>\n</text>";
        assert_eq!(work(spaced), 1 + 2 * 3 + 2 * 3);
        // One line of two runs and four bytes, not two lines.
        for unsure in [
            r#"<tspan x="1" display="none">ab</tspan>"#,
            r#"<tspan x="1" style="display:none">ab</tspan>"#,
            r#"<tspan x="1" font-size="0">ab</tspan>"#,
            r#"<tspan x="1" font-size="50%">ab</tspan>"#,
            r#"<tspan x="1" transform="scale(0)">ab</tspan>"#,
            r#"<tspan x="1" systemLanguage="xx">ab</tspan>"#,
            r#"<tspan x="none">ab</tspan>"#,
            r#"<tspan x="1"><tspan>ab</tspan></tspan>"#,
            r#"<a x="1">ab</a>"#,
            r##"<textPath href="#p"><tspan x="1">ab</tspan></textPath>"##,
        ] {
            let text = format!("<text>cd{unsure}</text>");
            assert_eq!(work(&text), 2 * 4, "{text}");
        }
        // A size of zero above the text makes every line start uncertain.
        let hidden =
            r#"<g font-size="0"><text><tspan x="1">ab</tspan>cd<tspan x="1">ef</tspan></text></g>"#;
        assert_eq!(work(hidden), 3 * 6);
        let sized = r#"<g font-size="0"><text><tspan x="1" font-size="9px">ab</tspan>cd<tspan x="1" style="font-size:9">ef</tspan></text></g>"#;
        assert_eq!(work(sized), 2 * 4 + 2);
    }

    #[test]
    fn style_rules_that_may_hide_text_make_every_split_uncertain() {
        for (css, split) in [
            ("tspan { fill: red; font-size: 12px }", true),
            ("tspan { font-size: 0 }", false),
            ("tspan { display: none }", false),
            ("tspan { font: 12px serif }", false),
        ] {
            let sheet = simplecss::StyleSheet::parse(css);
            let layout = TextLayout::new(&sheet);
            assert_eq!(layout.rules_hide, !split, "{css}");
        }
    }

    #[test]
    fn numbers_and_sizes_are_read_strictly() {
        for (value, plain) in [
            ("1", true),
            (" -1.5 2", true),
            ("3,4", true),
            ("1e3", false),
            ("1px", false),
            (".", false),
            ("1.2.3", false),
            ("", false),
        ] {
            assert_eq!(starts_with_number(value), plain, "{value}");
        }
        for (value, positive) in [
            ("12", true),
            ("9.5px", true),
            (" 10pt ", true),
            ("0", false),
            ("0px", false),
            ("1em", false),
            ("150%", false),
            ("large", false),
            ("-3", false),
            ("1e-60", false),
        ] {
            assert_eq!(font_size(value) == Size::Positive, positive, "{value}");
        }
    }
}
