//! Compiled literal matcher; only query-sized state survives content chunks.
//!
//! Without whole words the text (case-folded unless the search is case-sensitive)
//! is searched with the standard library's substring search, which compares many
//! bytes at once; the end of each chunk is carried so a match across chunks is
//! found. Whole words follow each scalar's boundaries through a KMP automaton.
use midnight_core::{FindContentQuery, word_character};
use unicase::UniCase;

const SCALAR_FOLD_CACHE_ENTRIES: usize = 512;
const INLINE_FOLD_BYTES: usize = 12;

#[derive(Clone, Copy)]
struct ScalarFold {
    scalar: char,
    bytes: [u8; INLINE_FOLD_BYTES],
    length: u8,
}

enum FoldedScalar {
    Inline(ScalarFold),
    // Preserve exact library behavior if a future Unicode table exceeds our cache entry.
    Uncached(String),
}

impl FoldedScalar {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Inline(value) => &value.bytes[..usize::from(value.length)],
            Self::Uncached(value) => value.as_bytes(),
        }
    }
}

pub(super) struct Matcher {
    /// The searched text, case-folded unless the search is case-sensitive.
    pattern: String,
    prefix: Vec<usize>,
    starts: Vec<bool>,
    cursor: usize,
    matched: usize,
    found: bool,
    pending_end: bool,
    previous_word: bool,
    case_sensitive: bool,
    whole_words: bool,
    // Allocate only for Unicode whole-word searches. Reset keeps these bounded,
    // query-independent folds so repeated text/files do not allocate per scalar.
    scalar_folds: Option<Box<[Option<ScalarFold>; SCALAR_FOLD_CACHE_ENTRIES]>>,
    /// Substring search: the end of the text so far, at least `pattern.len() - 1`
    /// bytes (all of it when shorter), widened to a character boundary.
    carry: String,
    /// `carry` and the start of the next text, where a match across them lies.
    window: String,
    /// Reused storage for the case-folded text.
    folded: String,
}

impl Matcher {
    pub(super) fn new(query: &FindContentQuery) -> Self {
        let pattern = if query.case_sensitive {
            query.text.clone()
        } else {
            UniCase::unicode(&query.text).to_folded_case()
        };
        // Substring search never uses the whole-word automaton.
        let bytes: &[u8] = if query.whole_words {
            pattern.as_bytes()
        } else {
            &[]
        };
        let mut prefix = vec![0; bytes.len()];
        let mut matched = 0;
        for index in 1..bytes.len() {
            while matched != 0 && bytes[index] != bytes[matched] {
                matched = prefix[matched - 1];
            }
            if bytes[index] == bytes[matched] {
                matched += 1;
            }
            prefix[index] = matched;
        }
        Self {
            starts: vec![false; bytes.len()],
            pattern,
            prefix,
            cursor: 0,
            matched: 0,
            found: false,
            pending_end: false,
            previous_word: false,
            case_sensitive: query.case_sensitive,
            whole_words: query.whole_words,
            scalar_folds: None,
            carry: String::new(),
            window: String::new(),
            folded: String::new(),
        }
    }

    pub(super) fn reset(&mut self) {
        self.cursor = 0;
        self.matched = 0;
        self.found = false;
        self.pending_end = false;
        self.previous_word = false;
        self.starts.fill(false);
        self.carry.clear();
    }

    pub(super) fn consume(&mut self, text: &str) {
        if self.found {
            return;
        }
        if !self.whole_words {
            let mut folded = std::mem::take(&mut self.folded);
            let text = if self.case_sensitive {
                text
            } else {
                if text.is_ascii() {
                    // ASCII is common in logs and source: fold it in reused storage.
                    folded.clear();
                    folded.push_str(text);
                    folded.make_ascii_lowercase();
                } else {
                    folded = UniCase::unicode(text).to_folded_case();
                }
                folded.as_str()
            };
            self.found = streamed_contains(&self.pattern, &mut self.carry, &mut self.window, text);
            self.folded = folded;
            return;
        }
        for scalar in text.chars() {
            let word = word_character(scalar);
            if self.pending_end && !word {
                self.found = true;
                return;
            }
            self.pending_end = false;
            // Until a possible start, no byte can belong to a future match.
            // A complete match always overwrites the entire boundary ring.
            if self.matched == 0 && self.previous_word {
                self.previous_word = word;
                continue;
            }
            if scalar.is_ascii() {
                let byte = if self.case_sensitive {
                    scalar as u8
                } else {
                    scalar.to_ascii_lowercase() as u8
                };
                if self.matched != 0 || byte == self.pattern.as_bytes()[0] {
                    self.advance(byte, !self.previous_word, true);
                }
                self.previous_word = word;
                continue;
            }
            let mut encoded = [0; 4];
            let text: &str = scalar.encode_utf8(&mut encoded);
            let folded = (!self.case_sensitive).then(|| self.fold_scalar(scalar, text));
            let bytes = folded.as_ref().map_or(text.as_bytes(), FoldedScalar::bytes);
            for (index, &byte) in bytes.iter().enumerate() {
                self.advance(
                    byte,
                    index == 0 && !self.previous_word,
                    index + 1 == bytes.len(),
                );
            }
            self.previous_word = word;
        }
    }

    fn advance(&mut self, byte: u8, can_start: bool, scalar_end: bool) {
        self.starts[self.cursor] = can_start;
        self.cursor += 1;
        if self.cursor == self.pattern.len() {
            self.cursor = 0;
        }
        if self.byte(byte) && self.starts[self.cursor] && scalar_end {
            self.pending_end = true;
        }
    }

    fn fold_scalar(&mut self, scalar: char, text: &str) -> FoldedScalar {
        let cache = self
            .scalar_folds
            .get_or_insert_with(|| Box::new([None; SCALAR_FOLD_CACHE_ENTRIES]));
        let index = scalar as usize % SCALAR_FOLD_CACHE_ENTRIES;
        if let Some(value) = cache[index]
            && value.scalar == scalar
        {
            return FoldedScalar::Inline(value);
        }
        let folded = UniCase::unicode(text).to_folded_case();
        if folded.len() > INLINE_FOLD_BYTES {
            return FoldedScalar::Uncached(folded);
        }
        let mut value = ScalarFold {
            scalar,
            bytes: [0; INLINE_FOLD_BYTES],
            length: folded.len() as u8,
        };
        value.bytes[..folded.len()].copy_from_slice(folded.as_bytes());
        cache[index] = Some(value);
        FoldedScalar::Inline(value)
    }

    fn byte(&mut self, byte: u8) -> bool {
        let pattern = self.pattern.as_bytes();
        while self.matched != 0 && byte != pattern[self.matched] {
            self.matched = self.prefix[self.matched - 1];
        }
        if byte == pattern[self.matched] {
            self.matched += 1;
        }
        if self.matched == self.pattern.len() {
            self.matched = self.prefix[self.matched - 1];
            true
        } else {
            false
        }
    }

    pub(super) fn finish(&self) -> bool {
        self.found || self.pending_end
    }
}

/// Whether `pattern` (not empty) occurs in a stream whose next text is `text`;
/// `carry` holds the stream's end before `text` and is updated to the end after it.
fn streamed_contains(pattern: &str, carry: &mut String, window: &mut String, text: &str) -> bool {
    let keep = pattern.len() - 1;
    if !carry.is_empty() {
        // A match across the boundary ends within the first `keep` bytes of `text`.
        let mut head = keep.min(text.len());
        while !text.is_char_boundary(head) {
            head += 1;
        }
        window.clear();
        window.push_str(carry);
        window.push_str(&text[..head]);
        if window.contains(pattern) {
            return true;
        }
    }
    if text.contains(pattern) {
        return true;
    }
    if keep != 0 {
        let mut from = text.len().saturating_sub(keep);
        while !text.is_char_boundary(from) {
            from -= 1;
        }
        if from != 0 {
            carry.clear();
        }
        carry.push_str(&text[from..]);
        if carry.len() > keep {
            let mut cut = carry.len() - keep;
            while !carry.is_char_boundary(cut) {
                cut -= 1;
            }
            carry.drain(..cut);
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(text: &str, case_sensitive: bool, chunks: &[&str]) -> bool {
        let mut matcher = Matcher::new(&FindContentQuery {
            text: text.into(),
            case_sensitive,
            whole_words: false,
            regex: false,
            legacy_code_page: None,
        });
        matcher.reset();
        for chunk in chunks {
            matcher.consume(chunk);
        }
        matcher.finish()
    }

    #[test]
    fn whole_words_keep_context_across_ascii_gaps_and_unicode_expansions() {
        for (needle, input, expected) in [
            ("strasse", "junk xstraße Straße!", true),
            ("strasse", "Straße_ strasse\u{301}", false),
            ("foo", "afoo foo2 foo", true),
            ("aba", "aaba:ababa", false),
            ("aba", "aaba:aba.", true),
            ("ß", "ßx sſ", true),
            ("s", "ß", false),
            (".a", "x.a .a", true),
            (".a", "x.a", false),
        ] {
            let mut matcher = Matcher::new(&FindContentQuery {
                text: needle.into(),
                case_sensitive: false,
                whole_words: true,
                regex: false,
                legacy_code_page: None,
            });
            for (split, _) in input.char_indices() {
                matcher.reset();
                matcher.consume(&input[..split]);
                matcher.consume(&input[split..]);
                assert_eq!(
                    matcher.finish(),
                    expected,
                    "{needle:?} in {input:?} at {split}"
                );
            }
        }
    }

    #[test]
    fn a_match_split_across_chunks_of_any_size_is_found() {
        let text = "alpha beta Gamma délta needle omega";
        for pattern in ["needle", "a", "Gamma délta", "délta n", "omega"] {
            for split in 1..text.len() {
                let mut chunks = Vec::new();
                let mut rest = text;
                while !rest.is_empty() {
                    let mut cut = split.min(rest.len());
                    while !rest.is_char_boundary(cut) {
                        cut += 1;
                    }
                    chunks.push(&rest[..cut]);
                    rest = &rest[cut..];
                }
                assert!(
                    search(pattern, true, &chunks),
                    "{pattern} in chunks of {split}"
                );
                assert!(
                    search(&pattern.to_uppercase(), false, &chunks),
                    "{pattern} without case in chunks of {split}"
                );
            }
        }
        assert!(!search("needles", true, &["need", "le", "", "x"]));
        assert!(!search("Gamma", true, &["gam", "ma"]));
        assert!(search("STRASSE", false, &["die stra", "ße"]));
    }

    #[test]
    fn a_reset_forgets_the_previous_file() {
        let mut matcher = Matcher::new(&FindContentQuery {
            text: "needle".into(),
            case_sensitive: true,
            whole_words: false,
            regex: false,
            legacy_code_page: None,
        });
        matcher.reset();
        matcher.consume("nee");
        assert!(!matcher.finish());
        matcher.reset();
        matcher.consume("dle");
        assert!(!matcher.finish(), "the end of the last file is not carried");
    }
}
