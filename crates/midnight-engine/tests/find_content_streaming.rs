#[path = "../src/find_content.rs"]
mod content;
use midnight_core::*;
use std::{io, path::PathBuf};

/// One standalone content check; the recursive worker reuses `PreparedContent`.
fn matches_once(
    source: &mut dyn FindSource,
    query: &FindContentQuery,
    limits: FindLimits,
    progress: &mut FindProgress,
    cancel: &Cancellation,
) -> content::ContentMatch {
    match content::PreparedContent::new(query, 1250) {
        Ok(mut prepared) => {
            let budget = content::ContentBudget::new(limits.max_content_bytes);
            budget.charge(progress.content_bytes);
            let outcome = prepared.matches(source, limits, &budget, cancel);
            progress.content_bytes = budget.used();
            outcome
        }
        Err(error) => content::ContentMatch::Failed(find_error(
            &source.entry().path,
            io::ErrorKind::InvalidInput,
            &error,
        )),
    }
}

struct Source {
    entry: FindEntry,
    length: usize,
    offset: usize,
    maximum_read: usize,
    bytes: Option<Vec<u8>>,
}
impl Source {
    fn new(length: usize, bytes: Option<Vec<u8>>, maximum_read: usize) -> Self {
        Self {
            entry: FindEntry {
                path: PathBuf::from("generated-content.txt"),
                kind: EntryKind::File,
                metadata: EntryMetadata {
                    size: Some(length as u64),
                    ..Default::default()
                },
                identity: TransferIdentity {
                    device: 1,
                    object: [1; 16],
                },
                revision: FindRevision([0; 6]),
            },
            length,
            offset: 0,
            maximum_read,
            bytes,
        }
    }
}
impl FindSource for Source {
    fn entry(&self) -> &FindEntry {
        &self.entry
    }
    fn revalidate(&self, _: &Cancellation) -> Result<(), FsError> {
        Ok(())
    }
    fn next_child(&mut self, _: &Cancellation) -> Result<Option<FindChild>, FsError> {
        Err(find_error(
            &self.entry.path,
            io::ErrorKind::InvalidInput,
            "Not a directory",
        ))
    }
    fn read_chunk(&mut self, output: &mut [u8], _: &Cancellation) -> Result<usize, FsError> {
        assert!(
            output.len() <= 64 * 1024,
            "Content read workspace exceeded 64 KiB"
        );
        let count = output
            .len()
            .min(self.maximum_read)
            .min(self.length - self.offset);
        if let Some(bytes) = &self.bytes {
            output[..count].copy_from_slice(&bytes[self.offset..self.offset + count]);
        } else {
            output[..count].fill(b'x');
            for (index, byte) in output[..count].iter_mut().enumerate() {
                let absolute = self.offset + index;
                if absolute >= self.length - 6 {
                    *byte = b"needle"[absolute - (self.length - 6)];
                }
            }
        }
        self.offset += count;
        Ok(count)
    }
}

#[test]
fn practical_default_content_scan_finds_a_late_match_above_the_old_whole_file_limit() {
    let mut source = Source::new(9 * 1024 * 1024, None, usize::MAX);
    let mut progress = FindProgress::default();
    let result = matches_once(
        &mut source,
        &FindContentQuery {
            text: "needle".into(),
            case_sensitive: true,
            whole_words: false,
            regex: false,
            legacy_code_page: None,
        },
        FindLimits::default(),
        &mut progress,
        &Cancellation::default(),
    );
    assert!(
        matches!(result, content::ContentMatch::Match(true)),
        "A 9 MiB file should be searched with bounded streaming state"
    );
    assert_eq!(progress.content_bytes, 9 * 1024 * 1024);
}

#[test]
fn bom_scalars_and_case_folding_work_when_every_read_is_one_byte() {
    let bytes = "\u{feff}prefix Straße 文档 suffix".as_bytes().to_vec();
    let mut source = Source::new(bytes.len(), Some(bytes), 1);
    let result = matches_once(
        &mut source,
        &FindContentQuery {
            text: "STRASSE 文档".into(),
            case_sensitive: false,
            whole_words: false,
            regex: false,
            legacy_code_page: None,
        },
        FindLimits::default(),
        &mut FindProgress::default(),
        &Cancellation::default(),
    );
    assert!(matches!(result, content::ContentMatch::Match(true)));
}

/// Bytes that are not UTF-8 after a match neither fail the file nor hide the match.
#[test]
fn a_match_stands_beside_bytes_that_are_not_utf8() {
    for suffix in [vec![0xff], vec![0xf0, 0x9f]] {
        let mut bytes = b"needle".to_vec();
        bytes.extend(suffix);
        let mut source = Source::new(bytes.len(), Some(bytes), 1);
        let result = matches_once(
            &mut source,
            &FindContentQuery {
                text: "needle".into(),
                case_sensitive: true,
                whole_words: false,
                regex: false,
                legacy_code_page: None,
            },
            FindLimits::default(),
            &mut FindProgress::default(),
            &Cancellation::default(),
        );
        assert!(matches!(result, content::ContentMatch::Match(true)));
    }
}

#[test]
fn a_file_that_ends_before_its_recorded_size_fails_instead_of_matching() {
    let bytes = b"needle".to_vec();
    let mut source = Source::new(bytes.len(), Some(bytes), usize::MAX);
    source.entry.metadata.size = Some(64);
    let result = matches_once(
        &mut source,
        &FindContentQuery {
            text: "needle".into(),
            case_sensitive: true,
            whole_words: false,
            regex: false,
            legacy_code_page: None,
        },
        FindLimits::default(),
        &mut FindProgress::default(),
        &Cancellation::default(),
    );
    assert!(
        matches!(&result, content::ContentMatch::Failed(error) if error.kind == io::ErrorKind::InvalidData),
        "A file that changed while it was read is an error, not a result"
    );
}

#[test]
fn streaming_content_limits_remain_explicit() {
    let mut source = Source::new(32, None, 1);
    let limits = FindLimits {
        max_content_bytes_per_file: 3,
        ..Default::default()
    };
    let result = matches_once(
        &mut source,
        &FindContentQuery {
            text: "needle".into(),
            case_sensitive: true,
            whole_words: false,
            regex: false,
            legacy_code_page: None,
        },
        limits,
        &mut FindProgress::default(),
        &Cancellation::default(),
    );
    assert!(matches!(
        result,
        content::ContentMatch::Limited(FindBudget::FileContent)
    ));
}

fn scan(
    bytes: Vec<u8>,
    text: &str,
    whole_words: bool,
    maximum_read: usize,
) -> content::ContentMatch {
    let mut source = Source::new(bytes.len(), Some(bytes), maximum_read);
    matches_once(
        &mut source,
        &FindContentQuery {
            text: text.into(),
            case_sensitive: false,
            whole_words,
            regex: false,
            legacy_code_page: None,
        },
        FindLimits::default(),
        &mut FindProgress::default(),
        &Cancellation::default(),
    )
}

#[test]
fn utf16_endianness_surrogates_and_bom_survive_single_byte_reads() {
    for little in [true, false] {
        for maximum_read in [1, 2, 3, 7, 65_536] {
            let mut bytes = if little {
                vec![0xff, 0xfe]
            } else {
                vec![0xfe, 0xff]
            };
            for word in "prefix Straße 文档 🦀 suffix".encode_utf16() {
                bytes.extend(if little {
                    word.to_le_bytes()
                } else {
                    word.to_be_bytes()
                });
            }
            assert!(
                matches!(
                    scan(bytes, "STRASSE 文档 🦀", false, maximum_read),
                    content::ContentMatch::Match(true)
                ),
                "UTF-16 little={little}, read={maximum_read}"
            );
        }
    }
}

#[test]
fn whole_words_reject_substrings_connectors_combining_marks_and_partial_case_folds() {
    for (body, query, expected) in [
        ("foobar foo_bar", "foo", false),
        ("_word word_", "word", false),
        ("e\u{301}", "e", false),
        ("Straße", "STRASSE", true),
        ("ß", "s", false),
        ("Straßenbahn", "STRASSE", false),
        ("😀WORD!", "word", true),
        ("prefix. foo! suffix", "foo", true),
        ("foo", "foo", true),
        ("a a", "a a", true),
    ] {
        for maximum_read in [1, 3, 65_536] {
            assert!(
                matches!(
                    scan(body.as_bytes().to_vec(), query, true, maximum_read),
                    content::ContentMatch::Match(found) if found == expected
                ),
                "body={body:?}, query={query:?}, read={maximum_read}, expected={expected}"
            );
        }
    }
}

#[test]
fn whole_word_match_retains_both_boundaries_across_the_read_window() {
    for (before, after, expected) in [('x', ' ', false), (' ', 'x', false), (' ', ' ', true)] {
        let mut text = ".".repeat(65_532);
        text.push(before);
        text.push_str("needle");
        text.push(after);
        assert!(matches!(
            scan(text.into_bytes(), "needle", true, 65_536),
            content::ContentMatch::Match(found) if found == expected
        ));
    }
}

/// Broken UTF-16 after a match reads as U+FFFD: the match stands.
#[test]
fn a_utf16_match_stands_beside_a_malformed_tail() {
    for tail in [
        vec![0x01],
        vec![0x00, 0xd8],
        vec![0x00, 0xdc],
        vec![0x00, 0xd8, 0x41, 0x00],
    ] {
        let mut bytes = vec![0xff, 0xfe];
        for word in "needle".encode_utf16() {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(tail);
        assert!(matches!(
            scan(bytes, "needle", false, 1),
            content::ContentMatch::Match(true)
        ));
    }
}

/// Text that is neither UTF-8 nor marked UTF-16 is read in the legacy code page
/// (Windows-1250 here, as on a Czech system), at every read size: Czech sources written
/// in it are found by their accented words.
#[test]
fn legacy_text_is_read_in_the_legacy_code_page() {
    // "Příliš žluťoučký kůň" in Windows-1250.
    let czech = b"// P\xf8\xedli\x9a \x9elu\x9dou\xe8k\xfd k\xf9\xf2\r\n".to_vec();
    for maximum_read in [1, 2, 3, 7, 65_536] {
        for (text, expected) in [
            ("žluťoučký", true),
            ("KŮŇ", true),
            ("příliš", true),
            ("kun", false),
        ] {
            assert!(
                matches!(scan(czech.clone(), text, false, maximum_read),
                    content::ContentMatch::Match(found) if found == expected),
                "{text} in reads of {maximum_read}"
            );
        }
    }
    // A byte run that also happens to be UTF-8 ("čšž" is E8 9A 9E) is read in the legacy
    // code page once the file's first read is not UTF-8.
    let mut bytes = b"\xe8\x9a\x9e ".to_vec();
    bytes.extend(&czech);
    assert!(matches!(
        scan(bytes, "čšž", false, 65_536),
        content::ContentMatch::Match(true)
    ));
}

/// A binary file is searched, not refused: the text in it is found.
#[test]
fn binary_content_is_searched_for_its_text() {
    let mut bytes = vec![0x4d, 0x5a, 0x90, 0x00, 0x03, 0x00, 0x00, 0x00, 0xff, 0xff];
    bytes.extend(b"\0\0Copyright needle corp.\0\x80\x81\xfe");
    bytes.extend((0..=255u8).cycle().take(200_000));
    for maximum_read in [7, 65_536] {
        assert!(matches!(
            scan(bytes.clone(), "needle", true, maximum_read),
            content::ContentMatch::Match(true)
        ));
        assert!(matches!(
            scan(bytes.clone(), "absent", false, maximum_read),
            content::ContentMatch::Match(false)
        ));
    }
}

/// Every code page the Find window offers has its own table, and the query's code page
/// wins over the system's (1250 here).
#[test]
fn every_offered_code_page_reads_its_own_letters() {
    // One byte per code page whose letter differs from the system's reading of it.
    let sample = |code_page: u16| match code_page {
        1256 => (0xC7, '\u{0627}'),
        1257 | 1250 | 28592 => (0xE8, '\u{010D}'),
        852 => (0x9F, '\u{010D}'),
        1251 => (0xE0, '\u{0430}'),
        866 => (0xA0, '\u{0430}'),
        20866 => (0xC1, '\u{0430}'),
        1253 => (0xE1, '\u{03B1}'),
        1255 => (0xE0, '\u{05D0}'),
        874 => (0xA1, '\u{0E01}'),
        1254 => (0xF0, '\u{011F}'),
        437 => (0x82, '\u{00E9}'),
        1258 => (0xDD, '\u{01AF}'),
        1252 => (0xE8, '\u{00E8}'),
        _ => panic!("No sample for offered code page {code_page}"),
    };
    let find = |bytes: &[u8], letter: char, code_page: Option<u16>| {
        let mut source = Source::new(bytes.len(), Some(bytes.to_vec()), usize::MAX);
        matches_once(
            &mut source,
            &FindContentQuery {
                text: format!("a{letter}b"),
                case_sensitive: true,
                whole_words: false,
                regex: false,
                legacy_code_page: code_page,
            },
            FindLimits::default(),
            &mut FindProgress::default(),
            &Cancellation::default(),
        )
    };
    for (code_page, label) in FIND_LEGACY_CODE_PAGES {
        let (byte, letter) = sample(code_page);
        let bytes = [b'a', byte, b'b'];
        assert!(
            matches!(
                find(&bytes, letter, Some(code_page)),
                content::ContentMatch::Match(true)
            ),
            "{label} should read byte {byte:#04X} as {letter}"
        );
        if code_page != 1250 && letter != '\u{010D}' {
            assert!(
                matches!(
                    find(&bytes, letter, None),
                    content::ContentMatch::Match(false)
                ),
                "Without {label} the system's code page reads byte {byte:#04X}"
            );
        }
    }
}

/// A UTF-8 file with a stray byte after its first read stays UTF-8 around it: the
/// characters before and after it are found, the byte itself reads in the legacy page.
#[test]
fn a_stray_byte_late_in_a_utf8_file_keeps_the_text_around_it() {
    let mut bytes = "žluťoučký ".repeat(10_000).into_bytes();
    bytes.extend(b"\x9a ");
    bytes.extend("kůň".as_bytes());
    // A lead byte without its continuation reads in the legacy page too (Ĺ).
    bytes.extend([0xc5]);
    bytes.extend("dál".as_bytes());
    for maximum_read in [1, 3, 65_536] {
        for (text, expected) in [
            ("kůň", true),
            ("š kůň", true),
            ("Ĺdál", true),
            ("žluťoučký", true),
        ] {
            assert!(
                matches!(scan(bytes.clone(), text, false, maximum_read),
                    content::ContentMatch::Match(found) if found == expected),
                "{text} in reads of {maximum_read}"
            );
        }
    }
}

#[test]
#[ignore = "explicit measured content scan; generated source is bounded and contains no user data"]
fn content_matcher_throughput_probe() {
    use std::time::Instant;
    let length = 32 * 1024 * 1024;
    for case_sensitive in [true, false] {
        let query = FindContentQuery {
            text: "needle".into(),
            case_sensitive,
            whole_words: false,
            regex: false,
            legacy_code_page: None,
        };
        let started = Instant::now();
        for _ in 0..3 {
            let mut source = Source::new(length, None, 65_536);
            assert!(matches!(
                matches_once(
                    &mut source,
                    &query,
                    FindLimits::default(),
                    &mut FindProgress::default(),
                    &Cancellation::default()
                ),
                content::ContentMatch::Match(true)
            ));
        }
        eprintln!(
            "CONTENT_PROBE case_sensitive={case_sensitive} bytes={} elapsed_ms={}",
            length * 3,
            started.elapsed().as_millis()
        );
    }
}
