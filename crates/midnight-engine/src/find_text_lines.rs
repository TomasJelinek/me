//! Regular expression content search: the decoded stream is split into lines and
//! each line is matched on its own, like grep. Only one bounded line is retained.
use midnight_core::FindContentQuery;
use midnight_platform_common::content_pattern::LinePattern;

/// A longer line is matched in windows of this size that overlap by `OVERLAP`
/// bytes, so retained text stays bounded; a match that spans a window boundary
/// and is longer than the overlap can be missed. A window's cut is never taken for
/// the line's start, end or a word boundary: the character before a window is kept
/// as context, and a match that ends at a cut is tried again in the next window.
pub(super) const MAX_LINE_BYTES: usize = 1024 * 1024;
pub(super) const OVERLAP: usize = 4 * 1024;

pub(super) struct Lines {
    pattern: LinePattern,
    line: String,
    /// Where matches may start in `line`: the text before it is context from the
    /// previous window (0 at a line's start).
    start: usize,
    found: bool,
}

impl Lines {
    pub(super) fn new(query: &FindContentQuery) -> Result<Self, String> {
        Ok(Self {
            pattern: LinePattern::new(&query.text, query.case_sensitive, query.whole_words)?,
            line: String::new(),
            start: 0,
            found: false,
        })
    }

    pub(super) fn reset(&mut self) {
        self.line.clear();
        self.start = 0;
        if self.line.capacity() > 2 * MAX_LINE_BYTES {
            self.line.shrink_to(MAX_LINE_BYTES);
        }
        self.found = false;
    }

    pub(super) fn consume(&mut self, text: &str) {
        if self.found {
            return;
        }
        let mut rest = text;
        while let Some(end) = rest.find('\n') {
            // Only a line split across input chunks needs scratch storage.
            let line = &rest[..end];
            let matched = if self.line.is_empty() {
                self.pattern
                    .is_match(line.strip_suffix('\r').unwrap_or(line))
            } else {
                self.line.push_str(line);
                self.matches()
            };
            if matched {
                self.found = true;
                self.clear();
                return;
            }
            self.clear();
            rest = &rest[end + 1..];
        }
        self.line.push_str(rest);
        if self.line.len() >= MAX_LINE_BYTES {
            // The line goes on: a match that reaches the cut may need what follows (`$`,
            // `\b`, a longer repetition), so only one that ends before it counts here.
            if self
                .pattern
                .find_at(&self.line, self.start)
                .is_some_and(|found| found.end < self.line.len())
            {
                self.found = true;
                self.clear();
                return;
            }
            let mut keep = self.line.len() - OVERLAP;
            while !self.line.is_char_boundary(keep) {
                keep -= 1;
            }
            // One more character stays as context for the next window's first match.
            let context = self.line[..keep]
                .chars()
                .next_back()
                .map_or(0, char::len_utf8);
            self.line.drain(..keep - context);
            self.start = context;
        }
    }

    /// The whole rest of a line, at its end: the line feed or the end of the text.
    fn matches(&self) -> bool {
        // CRLF files: the carriage return is not part of the line.
        let line = self.line.strip_suffix('\r').unwrap_or(&self.line);
        self.pattern
            .find_at(line, self.start.min(line.len()))
            .is_some()
    }

    fn clear(&mut self) {
        self.line.clear();
        self.start = 0;
    }

    /// The last line has no terminator; an empty remainder is no line.
    pub(super) fn finish(&mut self) -> bool {
        if !self.found && !self.line.is_empty() {
            self.found = self.matches();
        }
        self.clear();
        self.found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str, case_sensitive: bool, whole_words: bool) -> Lines {
        Lines::new(&FindContentQuery {
            text: text.into(),
            case_sensitive,
            whole_words,
            regex: true,
            legacy_code_page: None,
        })
        .unwrap()
    }

    fn search(lines: &mut Lines, chunks: &[&str]) -> bool {
        lines.reset();
        for chunk in chunks {
            lines.consume(chunk);
        }
        lines.finish()
    }

    #[test]
    fn complete_lines_are_searched_in_place_and_only_fragments_need_storage() {
        let mut pattern = lines(r"^result: \d+$", true, false);
        pattern.consume("ordinary text\r\n\nresult: invalid\n");
        assert_eq!(pattern.line.capacity(), 0);
        pattern.consume("res");
        pattern.consume("ult: 42\r");
        pattern.consume("\nmore lines");
        assert!(pattern.finish());
        assert!(!search(
            &mut pattern,
            &["prefix result: 42\n", "result:\n42"]
        ));
    }

    #[test]
    fn matches_within_lines_across_chunks_and_never_across_lines() {
        let mut pattern = lines(r"^fn \w+\(\)$", true, false);
        assert!(search(&mut pattern, &["struct A;\r\nfn ma", "in()\r\n"]));
        assert!(!search(&mut pattern, &["fn main(", "\n)"]));
        let mut across = lines("alpha.beta", false, false);
        assert!(!search(&mut across, &["alpha\nbeta"]));
        assert!(search(&mut across, &["ALPHA beta"]));
    }

    #[test]
    fn whole_words_and_case_and_last_line_without_newline() {
        let mut words = lines("cat|dog", false, true);
        assert!(!search(&mut words, &["concatenate\ndogma"]));
        assert!(search(&mut words, &["hot\nDOG"]));
        let mut exact = lines("Dog", true, false);
        assert!(!search(&mut exact, &["dog"]));
        let mut empty = lines("^$", false, false);
        assert!(!search(&mut empty, &["text\n"]), "no phantom last line");
        assert!(search(&mut empty, &["a\n\nb"]));
    }

    #[test]
    fn a_very_long_line_stays_bounded_and_still_matches_in_windows() {
        let mut pattern = lines("needle", false, false);
        pattern.reset();
        let filler = "x".repeat(64 * 1024);
        for _ in 0..40 {
            pattern.consume(&filler);
            assert!(pattern.line.len() < MAX_LINE_BYTES + filler.len());
        }
        pattern.consume("needle");
        assert!(pattern.finish());
    }

    #[test]
    fn a_window_cut_is_neither_a_line_end_nor_a_line_start() {
        // `^x+$` describes the whole line; this one goes on past its first windows.
        let mut whole = lines(r"^x+$", false, false);
        whole.reset();
        let filler = "x".repeat(64 * 1024);
        for _ in 0..40 {
            whole.consume(&filler);
        }
        whole.consume("y\n");
        assert!(
            !whole.finish(),
            "a long line of x and a final y is not all x"
        );
        // The line's real end is still an end: a short match there is found.
        let mut end = lines(r"xy$", false, false);
        end.reset();
        for _ in 0..40 {
            end.consume(&filler);
        }
        end.consume("xy\r\n");
        assert!(end.finish());
    }

    #[test]
    fn a_window_cut_is_not_a_word_boundary() {
        // The window is cut exactly between "foo" and "bar": "foobar" holds no word "bar".
        let mut words = lines("bar", false, true);
        words.reset();
        let head = "x".repeat(MAX_LINE_BYTES - OVERLAP - 3);
        let tail = "x".repeat(OVERLAP - 4);
        words.consume(&format!("{head}foobar {tail}"));
        words.consume("\n");
        assert!(!words.finish());
        words.reset();
        words.consume(&format!("{head}foo bar {tail}"));
        words.consume("\n");
        assert!(words.finish(), "a real word at the cut is still found");
    }
}
