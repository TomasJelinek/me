//! Inline constructs the parser leaves as text: GitHub's extended autolinks
//! and the inert inline HTML subset. This module has no I/O capability.
//!
//! Inline HTML is never executed or fetched. A small allowlist of formatting
//! tags becomes styles or a line break, `<a href>` and `<img>` become link
//! metadata like their Markdown forms, layout-only tags and comments are
//! hidden, and every other tag stays literal, inert text.
use crate::markdown::link_target;
use midnight_plugin_sdk::api::{document::*, viewer::*};
use pulldown_cmark::{Event, Parser};
use std::{iter::Peekable, ops::Range};

/// What one inline HTML tag means for the displayed text.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Html {
    /// `<br>`: a hard line break.
    Break,
    /// Opens (`true`) or closes a style.
    Style(Style, bool),
    /// `<a href>` opens a link; `None` for an anchor without a usable target.
    LinkOpen(Option<String>),
    LinkClose,
    /// `<img>`: its alternative text and its source as a link target.
    Image {
        alt: String,
        target: Option<String>,
    },
    /// Layout-only markup and comments: nothing is displayed.
    Hidden,
    /// Anything else stays literal text.
    Literal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Style {
    Strong,
    Emphasis,
    Strike,
    Underline,
    Code,
}

/// Tags whose markup is hidden while their content is shown as ordinary text.
const TRANSPARENT: &[&str] = &[
    "abbr",
    "bdi",
    "big",
    "center",
    "data",
    "details",
    "div",
    "figcaption",
    "figure",
    "font",
    "mark",
    "nobr",
    "p",
    "picture",
    "q",
    "small",
    "source",
    "span",
    "sub",
    "summary",
    "sup",
    "time",
    "wbr",
];

/// One HTML tag (`<name attributes>` or `</name>`), as inline HTML and HTML
/// blocks both read it.
pub(crate) struct Tag<'a> {
    /// The lowercase tag name.
    pub name: String,
    pub closing: bool,
    /// The text between the name and the closing `>`.
    pub attributes: &'a str,
}

/// The tag `raw` is, when it is one: `<`, an optional `/`, a name of ASCII
/// alphanumerics and `-` that starts with a letter, then anything up to `>`.
pub(crate) fn tag(raw: &str) -> Option<Tag<'_>> {
    let body = raw.strip_prefix('<')?.strip_suffix('>')?;
    let (closing, body) = match body.strip_prefix('/') {
        Some(rest) => (true, rest),
        None => (false, body),
    };
    let length = body
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
        .count();
    if length == 0 || !body.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    Some(Tag {
        name: body[..length].to_ascii_lowercase(),
        closing,
        attributes: &body[length..],
    })
}

/// Interpret one inline HTML event (a single tag, comment or declaration).
pub(crate) fn html(raw: &str) -> Html {
    if raw.starts_with("<!--") {
        return Html::Hidden;
    }
    tag(raw).map_or(Html::Literal, |tag| tag.html())
}

impl Tag<'_> {
    /// What the tag means for the displayed text.
    pub(crate) fn html(&self) -> Html {
        let style = |style| Html::Style(style, !self.closing);
        let decoded = |name| attribute(self.attributes, name).map(|value| decode_entities(&value));
        match self.name.as_str() {
            "br" if !self.closing => Html::Break,
            "b" | "strong" => style(Style::Strong),
            "i" | "em" | "cite" | "dfn" | "var" => style(Style::Emphasis),
            "s" | "del" | "strike" => style(Style::Strike),
            "u" | "ins" => style(Style::Underline),
            "code" | "kbd" | "samp" | "tt" => style(Style::Code),
            "a" if self.closing => Html::LinkClose,
            "a" => Html::LinkOpen(decoded("href").filter(|href| link_target(href))),
            "img" if !self.closing => Html::Image {
                alt: decoded("alt").unwrap_or_default(),
                target: decoded("src").filter(|src| link_target(src)),
            },
            name if TRANSPARENT.contains(&name) => Html::Hidden,
            _ => Html::Literal,
        }
    }
}

/// The value of attribute `name` in a tag's attribute text: quoted with `"` or
/// `'`, or unquoted up to whitespace.
pub(crate) fn attribute(attributes: &str, name: &str) -> Option<String> {
    let bytes = attributes.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        while at < bytes.len() && (bytes[at].is_ascii_whitespace() || bytes[at] == b'/') {
            at += 1;
        }
        let start = at;
        while at < bytes.len() && !matches!(bytes[at], b'=' | b'>' | b'/') {
            if bytes[at].is_ascii_whitespace() {
                break;
            }
            at += 1;
        }
        let key = &attributes[start..at];
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let mut value = None;
        if bytes.get(at) == Some(&b'=') {
            at += 1;
            while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                at += 1;
            }
            match bytes.get(at) {
                Some(&quote @ (b'"' | b'\'')) => {
                    let end = attributes[at + 1..].find(char::from(quote))? + at + 1;
                    value = Some(&attributes[at + 1..end]);
                    at = end + 1;
                }
                Some(_) => {
                    let end = attributes[at..]
                        .find(|ch: char| ch.is_ascii_whitespace())
                        .map_or(attributes.len(), |end| at + end);
                    value = Some(&attributes[at..end]);
                    at = end;
                }
                None => {}
            }
        }
        if key.eq_ignore_ascii_case(name) {
            return value.map(str::to_owned);
        }
        if at == start {
            at += 1;
        }
    }
    None
}

/// The longest character reference: `&CounterClockwiseContourIntegral;`.
const MAX_REFERENCE: usize = 33;

/// A character reference at the start of `text` (`&amp;`, `&#38;`, `&eacute;`):
/// its length and what it stands for. The CommonMark parser resolves it, so
/// every HTML5 entity name is known and a numeric reference to no character is
/// U+FFFD, as in Markdown text.
pub(crate) fn reference(text: &str) -> Option<(usize, String)> {
    // `;` is ASCII, so its byte position is a character boundary.
    let end = text
        .bytes()
        .take(MAX_REFERENCE)
        .position(|byte| byte == b';')?;
    let name = text.strip_prefix('&')?.get(..end - 1)?;
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'#')
    {
        return None;
    }
    let raw = &text[..=end];
    let mut out = String::new();
    for event in Parser::new(raw) {
        if let Event::Text(text) = event {
            out.push_str(&text);
        }
    }
    (out != raw).then_some((end + 1, out))
}

/// An attribute value with its character references decoded.
fn decode_entities(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        match reference(rest) {
            Some((length, decoded)) => {
                out.push_str(&decoded);
                rest = &rest[length..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The text after which an extended autolink may start: the start of the
/// text, whitespace, or one of `*`, `_`, `~` and `(`.
fn may_precede(text: &str, at: usize) -> bool {
    text[..at]
        .chars()
        .next_back()
        .is_none_or(|ch| ch.is_whitespace() || matches!(ch, '*' | '_' | '~' | '('))
}

/// A run of domain characters (alphanumerics, `_`, `-` and `.`) with the
/// positions that decide whether the domain starting at any position inside it
/// is valid. Each run is scanned once, however many autolinks start in it.
struct DomainRun {
    start: usize,
    /// The end of the run.
    limit: usize,
    /// The end without trailing periods, which end a sentence, not a domain.
    end: usize,
    /// The last two periods before `end`.
    last_dot: Option<usize>,
    second_dot: Option<usize>,
    /// The second period of the last `..` (an empty segment).
    double_dot: Option<usize>,
    /// The last `_` before `end`.
    underscore: Option<usize>,
}

impl DomainRun {
    fn new(text: &str, start: usize) -> Self {
        let rest = &text[start..];
        let length = rest
            .find(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.')))
            .unwrap_or(rest.len());
        let run = rest[..length].trim_end_matches('.');
        let mut found = Self {
            start,
            limit: start + length,
            end: start + run.len(),
            last_dot: None,
            second_dot: None,
            double_dot: None,
            underscore: None,
        };
        // `.` and `_` are ASCII, so they never occur inside another character.
        for (index, byte) in run.bytes().enumerate() {
            let at = start + index;
            match byte {
                b'.' => {
                    if found.last_dot == at.checked_sub(1) {
                        found.double_dot = Some(at);
                    }
                    found.second_dot = found.last_dot;
                    found.last_dot = Some(at);
                }
                b'_' => found.underscore = Some(at),
                _ => {}
            }
        }
        found
    }

    /// The run containing `at`: `cache`, or a new one scanned from `at`.
    fn cached<'a>(cache: &'a mut Option<Self>, text: &str, at: usize) -> &'a Self {
        if cache
            .as_ref()
            .is_some_and(|run| !(run.start..run.limit).contains(&at))
        {
            *cache = None;
        }
        cache.get_or_insert_with(|| Self::new(text, at))
    }

    /// Whether a GFM valid domain starts at `at` in `text`, inside this run:
    /// segments of alphanumerics, `_` and `-` separated by periods, at least
    /// one period, no empty segment and no `_` in the last two segments.
    fn valid(&self, text: &str, at: usize) -> bool {
        // A first segment, a period after it and no empty segment.
        if at >= self.end
            || text.as_bytes()[at] == b'.'
            || self.last_dot.is_none_or(|dot| dot < at)
            || self.double_dot.is_some_and(|dot| dot > at)
        {
            return false;
        }
        // The last two segments follow the second-to-last period after `at`,
        // or are the whole domain when it has one period.
        let tail = self
            .second_dot
            .filter(|&dot| dot > at)
            .map_or(at, |dot| dot + 1);
        self.underscore.is_none_or(|underscore| underscore < tail)
    }
}

/// GFM extended autolink path validation: the link runs to whitespace or `<`,
/// then loses trailing punctuation, unbalanced closing parentheses and a
/// trailing entity-like reference.
fn trim_path(link: &str) -> usize {
    let mut end = link
        .find(|ch: char| ch.is_whitespace() || ch == '<')
        .unwrap_or(link.len());
    // The link's `(` and `)`, counted once at the first trailing `)` and then
    // kept current, so a link ending in many `)` is trimmed in linear time.
    let mut parentheses: Option<(usize, usize)> = None;
    loop {
        let current = &link[..end];
        let Some(last) = current.chars().next_back() else {
            return 0;
        };
        if matches!(
            last,
            '?' | '!' | '.' | ',' | ':' | '*' | '_' | '~' | '\'' | '"'
        ) {
            end -= 1;
        } else if last == ')' {
            let (open, close) = parentheses.get_or_insert_with(|| {
                current
                    .bytes()
                    .fold((0, 0), |(open, close), byte| match byte {
                        b'(' => (open + 1, close),
                        b')' => (open, close + 1),
                        _ => (open, close),
                    })
            });
            if *close > *open {
                end -= 1;
                *close -= 1;
            } else {
                return end;
            }
        } else if last == ';' {
            let body = &current[..current.len() - 1];
            let name = body
                .rfind('&')
                .filter(|&amp| body[amp + 1..].chars().all(|ch| ch.is_ascii_alphanumeric()));
            match name {
                Some(amp) if amp + 1 < body.len() => end = amp,
                _ => return end,
            }
        } else {
            return end;
        }
    }
}

/// A character of an email address's local part.
fn local_part(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | '+')
}

/// An email autolink's address at `text`: local part, `@`, a domain with a
/// period whose last character is neither `-` nor `_`.
fn email(text: &str, at: usize) -> Option<Range<usize>> {
    let local_start = text[..at]
        .char_indices()
        .rev()
        .take_while(|&(_, ch)| local_part(ch))
        .last()?
        .0;
    if !may_precede(text, local_start) {
        return None;
    }
    let after = &text[at + 1..];
    let length = after
        .find(|ch: char| !(ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_')))
        .unwrap_or(after.len());
    let domain = after[..length].trim_end_matches('.');
    if !domain.contains('.') || domain.ends_with(['-', '_']) || domain.starts_with('.') {
        return None;
    }
    Some(local_start..at + 1 + domain.len())
}

/// Every extended autolink in `text` with its target, ascending and disjoint.
pub(crate) fn autolinks(text: &str) -> Vec<(Range<usize>, String)> {
    let mut found = Vec::new();
    let mut run: Option<DomainRun> = None;
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let Some(offset) = rest.find(['h', 'w', 'm', '@']) else {
            break;
        };
        let start = at + offset;
        let tail = &text[start..];
        let mut next = start + 1;
        let scheme = ["https://", "http://", "www.", "mailto:"]
            .into_iter()
            .find(|scheme| {
                tail.get(..scheme.len())
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
            });
        if let Some(scheme) = scheme
            && may_precede(text, start)
        {
            let host_at = start + if scheme == "www." { 0 } else { scheme.len() };
            let host = &text[host_at..];
            if scheme == "mailto:" {
                // The address's local part runs up to its `@`: look no further.
                let local = host.find(|ch: char| !local_part(ch)).unwrap_or(host.len());
                if host[local..].starts_with('@')
                    && let Some(range) = email(host, local)
                    && range.start == 0
                {
                    let end = start + scheme.len() + range.end;
                    found.push((start..end, text[start..end].to_owned()));
                    next = end;
                }
            } else if DomainRun::cached(&mut run, text, host_at).valid(text, host_at) {
                let end = start + trim_path(tail);
                if end > start + scheme.len() {
                    let link = &text[start..end];
                    let target = if scheme == "www." {
                        format!("http://{link}")
                    } else {
                        link.to_owned()
                    };
                    found.push((start..end, target));
                    next = end;
                }
            }
        } else if tail.starts_with('@')
            && let Some(range) = email(text, start)
            && range.start >= found.last().map_or(0, |(last, _)| last.end)
        {
            found.push((range.clone(), format!("mailto:{}", &text[range.clone()])));
            next = range.end;
        }
        at = next;
        while !text.is_char_boundary(at) {
            at += 1;
        }
    }
    found.retain(|(_, target)| link_target(target));
    found
}

/// Add extended autolinks to a finished text block: only in text that is not
/// code and not already a link.
pub(crate) fn link_block(block: &mut Block) {
    if block.kind == BLOCK_CODE || block.kind == BLOCK_RULE {
        return;
    }
    let text = &block.text.text;
    if !text.contains(['.', '@']) {
        return;
    }
    let found = autolinks(text);
    if found.is_empty() {
        return;
    }
    // The block's links and code spans are ascending and disjoint, as `found`
    // is: one pass over each finds the autolinks that overlap neither.
    let mut links = block
        .links
        .iter()
        .map(|link| link.start..link.end)
        .peekable();
    let mut code = block
        .text
        .spans
        .iter()
        .filter(|span| span.role == STYLE_CODE)
        .map(|span| span.start..span.end)
        .peekable();
    let mut added = Vec::new();
    for (range, target) in found {
        let range = range.start as u32..range.end as u32;
        // Evaluate both, so that each sequence advances past `range`.
        let taken = overlaps(&mut links, &range);
        if !(overlaps(&mut code, &range) || taken) {
            added.push(Link {
                start: range.start,
                end: range.end,
                target,
            });
        }
    }
    if added.is_empty() {
        return;
    }
    paint(
        &mut block.text.spans,
        added.iter().map(|link| link.start..link.end),
        STYLE_LINK,
    );
    block.links.append(&mut added);
    block.links.sort_by_key(|link| link.start);
}

/// Whether `range` overlaps an item of `items`, ascending and disjoint, which
/// is advanced past the items that end before `range`: called with ascending
/// ranges, it visits each item once.
fn overlaps(items: &mut Peekable<impl Iterator<Item = Range<u32>>>, range: &Range<u32>) -> bool {
    while items.next_if(|item| item.end <= range.start).is_some() {}
    items.peek().is_some_and(|item| item.start < range.end)
}

/// Give `ranges`, ascending and disjoint, the role `role`, keeping each
/// covered span's style flags and splitting spans at their edges, in one pass
/// over the spans. Spans stay ascending and disjoint.
fn paint(spans: &mut Vec<Span>, ranges: impl Iterator<Item = Range<u32>>, role: u16) {
    let mut ranges = ranges.peekable();
    let mut out = Vec::with_capacity(spans.len() + 2 * ranges.size_hint().0);
    // A new span of `role` over `start..end`, where no span was.
    let gap = |out: &mut Vec<Span>, start: u32, end: u32| {
        if start < end {
            out.push(Span {
                start,
                end,
                role,
                flags: 0,
            });
        }
    };
    // The end of the previous span: a range's part before it is painted.
    let mut cursor = 0;
    for span in spans.drain(..) {
        // The ranges, or a range's part, between the previous span and this one.
        while let Some(range) = ranges.next_if(|range| range.end <= span.start) {
            gap(&mut out, range.start.max(cursor), range.end);
        }
        if let Some(range) = ranges.peek().filter(|range| range.start < span.start) {
            gap(&mut out, range.start.max(cursor), span.start);
        }
        // The span split at the ranges that cover part of it.
        let mut at = span.start;
        while let Some(range) = ranges.peek().filter(|range| range.start < span.end) {
            if at < range.start {
                out.push(Span {
                    start: at,
                    end: range.start,
                    ..span.clone()
                });
                at = range.start;
            }
            let end = range.end.min(span.end);
            out.push(Span {
                start: at,
                end,
                role,
                flags: span.flags,
            });
            at = end;
            if range.end > span.end {
                break;
            }
            ranges.next();
        }
        cursor = span.end;
        if at < span.end {
            out.push(Span { start: at, ..span });
        }
    }
    for range in ranges {
        gap(&mut out, range.start.max(cursor), range.end);
    }
    *spans = out;
}

#[cfg(test)]
#[path = "inline_tests.rs"]
mod tests;
