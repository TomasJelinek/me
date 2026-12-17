//! Bounded regular expressions for Find's line-based content search. Patterns are
//! untrusted input: compiled programs and lazy DFAs are capped, nesting is
//! limited, and matching runs in time linear in the searched line.
use regex::{Regex, RegexBuilder};

/// Compiled program and lazy DFA ceiling of each pattern (the panel filter's budget).
const ENGINE_BYTES: usize = crate::filter::REGEX_BYTES;
const NEST_LIMIT: u32 = 64;

/// A content pattern that matches within one line of decoded text.
pub struct LinePattern {
    regex: Regex,
}

impl LinePattern {
    /// `whole_words` requires a word boundary on both sides of every match.
    /// Errors are the regular expression library's own explanation.
    pub fn new(pattern: &str, case_sensitive: bool, whole_words: bool) -> Result<Self, String> {
        let build = |source: &str| {
            RegexBuilder::new(source)
                .case_insensitive(!case_sensitive)
                .size_limit(ENGINE_BYTES)
                .dfa_size_limit(ENGINE_BYTES)
                .nest_limit(NEST_LIMIT)
                .build()
                .map_err(|error| error.to_string())
        };
        // The user's pattern is validated alone first: wrapping an invalid
        // pattern in a group could turn it into a different valid one.
        let regex = build(pattern)?;
        let regex = if whole_words {
            build(&format!(r"\b(?:{pattern})\b"))?
        } else {
            regex
        };
        Ok(Self { regex })
    }

    /// Whether a complete line matches. No offsets or match range are needed.
    pub fn is_match(&self, line: &str) -> bool {
        self.regex.is_match(line)
    }

    /// The first match that starts at or after `start`, as a byte range of `text`. The text
    /// before `start` is context only: `^` does not match at `start` and `\b` sees the
    /// character before it, as within the whole line.
    pub fn find_at(&self, text: &str, start: usize) -> Option<std::ops::Range<usize>> {
        self.regex.find_at(text, start).map(|found| found.range())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_whole_words_and_errors() {
        let matches = |pattern: &LinePattern, line: &str| pattern.find_at(line, 0).is_some();
        let pattern = LinePattern::new(r"qu?ick\d+", false, false).unwrap();
        assert!(matches(&pattern, "a QUICK42 fox"));
        assert!(!matches(&pattern, "a quick fox"));
        let exact = LinePattern::new("Quick", true, false).unwrap();
        assert!(!matches(&exact, "quick"));
        let words = LinePattern::new("quick|lazy", false, true).unwrap();
        assert!(matches(&words, "the lazy dog"));
        assert!(!matches(&words, "quickly lazyness"));
        let error = LinePattern::new("a)|(b", false, true).err().unwrap();
        assert!(
            error.contains("unopened group") || error.contains("regex parse error"),
            "{error}"
        );
        // Text before the start is context: no line start there, and a word goes on.
        assert_eq!(words.find_at("the lazy dog", 4), Some(4..8));
        assert_eq!(words.find_at("blazy dog", 1), None);
        let start = LinePattern::new("^b", false, false).unwrap();
        assert_eq!(start.find_at("ab", 1), None);
        assert_eq!(start.find_at("b", 0), Some(0..1));
        let nested = format!("{}a{}", "(".repeat(70), ")".repeat(70));
        assert!(
            LinePattern::new(&nested, false, false).is_err(),
            "nesting is bounded"
        );
    }
}
