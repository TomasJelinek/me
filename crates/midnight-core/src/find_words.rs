//! Whole-word Find's word characters, in one place for every Find that offers Whole words:
//! the text viewer's, the file comparison's, a command output window's and the filesystem
//! Find's Containing text.
use unicode_segmentation::UnicodeSegmentation;

/// Whether `value` belongs to a word: a match of Whole words is one that no word
/// character touches on either side. Word characters are ASCII letters, digits and `_`,
/// every other Unicode letter and digit (`char::is_alphanumeric`), and what Unicode word
/// segmentation keeps inside a word after a letter: combining marks, joiners, format
/// characters and connector punctuation. Allocation-free.
pub fn word_character(value: char) -> bool {
    if value.is_ascii() {
        return value.is_ascii_alphanumeric() || value == '_';
    }
    if value.is_alphanumeric() {
        return true;
    }
    // The pinned Unicode word-boundary tables decide marks, joiners and connectors: a
    // letter followed by `value` is one word exactly when `value` extends it.
    let mut bytes = [0; 5];
    bytes[0] = b'a';
    let length = 1 + value.encode_utf8(&mut bytes[1..]).len();
    std::str::from_utf8(&bytes[..length]).is_ok_and(|text| {
        text.unicode_words()
            .next()
            .is_some_and(|word| word.len() == text.len())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_letters_digits_and_the_underscore_are_word_characters() {
        for value in ['a', 'Z', '0', '9', '_'] {
            assert!(word_character(value), "{value:?}");
        }
        for value in [
            ' ', '\t', '\n', '-', '.', ',', '\'', '"', '/', '$', '\0', '\u{7f}',
        ] {
            assert!(!word_character(value), "{value:?}");
        }
    }

    #[test]
    fn unicode_letters_digits_and_word_extenders_are_word_characters() {
        for value in [
            'Č',        // Latin letter
            'ß',        // lower-case letter without a single upper case
            'Ω',        // Greek
            'Ж',        // Cyrillic
            'ع',        // Arabic
            '世',       // Han
            'カ',       // Katakana
            '٣',        // Arabic-Indic digit
            '\u{0301}', // combining acute accent (Extend)
            '\u{200D}', // zero width joiner
            '\u{00AD}', // soft hyphen (Format)
            '\u{203F}', // undertie (ExtendNumLet connector)
            '\u{FF3F}', // fullwidth low line (ExtendNumLet connector)
        ] {
            assert!(word_character(value), "{value:?}");
        }
    }

    #[test]
    fn unicode_spaces_punctuation_and_symbols_are_not_word_characters() {
        for value in [
            '\u{00A0}',  // no-break space
            '\u{2003}',  // em space
            '\u{3000}',  // ideographic space
            '\u{2028}',  // line separator
            '—',         // em dash
            '“',         // quotation mark
            '。',        // ideographic full stop
            '€',         // currency symbol
            '😀',        // emoji
            '\u{1F1E8}', // regional indicator
        ] {
            assert!(!word_character(value), "{value:?}");
        }
    }
}
