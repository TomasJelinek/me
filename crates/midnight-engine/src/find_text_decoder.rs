//! Incremental decoding of a file's content for a search, with reusable storage. A BOM
//! names UTF-8 or UTF-16. Without one, a file whose first read is UTF-8 is read as
//! UTF-8; any other file (legacy text such as Windows-1250 sources, or binary data) is
//! read in the legacy code page, a byte for a character, so that the text in it is
//! found as Salamander finds it. No content fails to decode: a sequence that is not
//! UTF-8 later in a UTF-8 file is read in the legacy code page, and broken UTF-16 shows
//! U+FFFD where it breaks.

#[path = "find_legacy_text.rs"]
mod legacy;

/// The bytes a file's encoding is decided on: one read of the content search.
const SNIFF_BYTES: usize = 64 * 1024;

#[cfg(test)]
#[test]
fn complete_utf8_reads_borrow_the_input_and_only_strip_the_initial_bom() {
    let mut decoder = Decoder::new(1252);
    let mut bytes = vec![b'a'; SNIFF_BYTES];
    bytes[..3].copy_from_slice(b"\xef\xbb\xbf");
    let text = decoder.push(&bytes, false);
    assert!(std::ptr::eq(text.as_bytes(), &bytes[3..]));
    let text = decoder.push(&bytes, false);
    assert!(std::ptr::eq(text.as_bytes(), bytes.as_slice()));
    assert_eq!(decoder.push(&[0xc3], false), "");
    assert_eq!(decoder.push(&[0xa9, b'!'], true), "é!");
    decoder.reset();
    assert_eq!(decoder.push(&[0xe9], true), "é");
}

#[derive(Clone, Copy)]
enum Encoding {
    Utf8,
    Utf16 { little: bool },
    Legacy,
}

pub(super) struct Decoder {
    legacy: &'static [char; 128],
    encoding: Option<Encoding>,
    /// The first bytes, held until the encoding is decided.
    head: Vec<u8>,
    tail: [u8; 3],
    tail_len: usize,
    odd: Option<u8>,
    high: Option<u16>,
    text: String,
}

impl Decoder {
    /// A decoder whose legacy text is in Windows code page `code_page` (Windows-1252
    /// when there is no table for it).
    pub(super) fn new(code_page: u16) -> Self {
        Self {
            legacy: legacy::upper_half(code_page),
            encoding: None,
            head: Vec::new(),
            tail: [0; 3],
            tail_len: 0,
            odd: None,
            high: None,
            text: String::new(),
        }
    }

    pub(super) fn reset(&mut self) {
        self.encoding = None;
        self.head.clear();
        self.tail_len = 0;
        self.odd = None;
        self.high = None;
        self.text.clear();
    }

    /// The text of `bytes`, the file's next bytes; `end` after its last ones.
    pub(super) fn push<'a>(&'a mut self, bytes: &'a [u8], end: bool) -> &'a str {
        // A complete first read can establish UTF-8 directly. Never decide on a
        // short prefix, skip a BOM mid-file or bypass a split scalar.
        let first =
            self.encoding.is_none() && self.head.is_empty() && (bytes.len() >= SNIFF_BYTES || end);
        if (first || (matches!(self.encoding, Some(Encoding::Utf8)) && self.tail_len == 0))
            && let Ok(text) = std::str::from_utf8(bytes)
        {
            if first {
                self.encoding = Some(Encoding::Utf8);
                return text.strip_prefix('\u{feff}').unwrap_or(text);
            }
            return text;
        }
        self.text.clear();
        let encoding = match self.encoding {
            Some(encoding) => {
                self.decode(bytes, encoding);
                encoding
            }
            None => {
                self.head.extend_from_slice(bytes);
                if self.head.len() < SNIFF_BYTES && !end {
                    return "";
                }
                let head = std::mem::take(&mut self.head);
                let (encoding, skip) = Self::sniff(&head, end);
                self.encoding = Some(encoding);
                self.decode(&head[skip..], encoding);
                // The storage is kept for the next file.
                self.head = head;
                self.head.clear();
                encoding
            }
        };
        if end {
            self.finish(encoding);
        }
        &self.text
    }

    /// The encoding of a file that begins with `head`, and the BOM's length.
    fn sniff(head: &[u8], end: bool) -> (Encoding, usize) {
        if head.starts_with(&[0xff, 0xfe]) {
            return (Encoding::Utf16 { little: true }, 2);
        }
        if head.starts_with(&[0xfe, 0xff]) {
            return (Encoding::Utf16 { little: false }, 2);
        }
        if head.starts_with(&[0xef, 0xbb, 0xbf]) {
            return (Encoding::Utf8, 3);
        }
        match std::str::from_utf8(head) {
            Ok(_) => (Encoding::Utf8, 0),
            // Cut inside a character by the end of the read, not by the file's end.
            Err(error) if error.error_len().is_none() && !end => (Encoding::Utf8, 0),
            Err(_) => (Encoding::Legacy, 0),
        }
    }

    fn decode(&mut self, bytes: &[u8], encoding: Encoding) {
        match encoding {
            Encoding::Utf8 => self.utf8(bytes),
            Encoding::Utf16 { little } => self.utf16(bytes, little),
            Encoding::Legacy => self.legacy(bytes),
        }
    }

    /// What the last bytes left unfinished.
    fn finish(&mut self, encoding: Encoding) {
        match encoding {
            Encoding::Utf8 => {
                let tail = self.tail;
                let held = std::mem::take(&mut self.tail_len);
                self.legacy(&tail[..held]);
            }
            Encoding::Utf16 { .. } => {
                if self.odd.take().is_some() || self.high.take().is_some() {
                    self.text.push(char::REPLACEMENT_CHARACTER);
                }
            }
            Encoding::Legacy => {}
        }
    }

    fn legacy(&mut self, bytes: &[u8]) {
        let upper = self.legacy;
        self.text.extend(bytes.iter().map(|&byte| {
            if byte < 0x80 {
                char::from(byte)
            } else {
                upper[usize::from(byte - 0x80)]
            }
        }));
    }

    /// UTF-8 text as is, and each byte of a sequence that is not UTF-8 in the legacy
    /// code page. Returns the incomplete sequence that `bytes` ends inside, if any.
    fn utf8_run<'a>(&mut self, mut bytes: &'a [u8]) -> &'a [u8] {
        loop {
            match std::str::from_utf8(bytes) {
                Ok(text) => {
                    self.text.push_str(text);
                    return &[];
                }
                Err(error) => {
                    let (valid, rest) = bytes.split_at(error.valid_up_to());
                    if let Ok(text) = std::str::from_utf8(valid) {
                        self.text.push_str(text);
                    }
                    match error.error_len() {
                        Some(invalid) => {
                            self.legacy(&rest[..invalid]);
                            bytes = &rest[invalid..];
                        }
                        None => return rest,
                    }
                }
            }
        }
    }

    fn utf8(&mut self, mut bytes: &[u8]) {
        if self.tail_len != 0 {
            // The character the previous bytes ended inside, completed by these: at
            // most four more bytes settle it.
            let held = std::mem::take(&mut self.tail_len);
            let take = bytes.len().min(4);
            let mut joined = [0; 7];
            joined[..held].copy_from_slice(&self.tail[..held]);
            joined[held..held + take].copy_from_slice(&bytes[..take]);
            let joined = &joined[..held + take];
            let mut at = 0;
            while at < held {
                let rest = &joined[at..];
                match std::str::from_utf8(rest) {
                    Ok(text) => {
                        self.text.push_str(text);
                        at = joined.len();
                    }
                    Err(error) if error.valid_up_to() > 0 => {
                        if let Ok(text) = std::str::from_utf8(&rest[..error.valid_up_to()]) {
                            self.text.push_str(text);
                        }
                        at += error.valid_up_to();
                    }
                    Err(error) => match error.error_len() {
                        Some(invalid) => {
                            self.legacy(&rest[..invalid]);
                            at += invalid;
                        }
                        // Still incomplete: every byte so far is in `rest`.
                        None if take == bytes.len() => {
                            self.tail[..rest.len()].copy_from_slice(rest);
                            self.tail_len = rest.len();
                            return;
                        }
                        None => {
                            self.legacy(&rest[..1]);
                            at += 1;
                        }
                    },
                }
            }
            bytes = &bytes[at - held..];
        }
        let rest = self.utf8_run(bytes);
        self.tail[..rest.len()].copy_from_slice(rest);
        self.tail_len = rest.len();
    }

    fn utf16(&mut self, bytes: &[u8], little: bool) {
        for &byte in bytes {
            let Some(first) = self.odd.take() else {
                self.odd = Some(byte);
                continue;
            };
            let word = if little {
                u16::from_le_bytes([first, byte])
            } else {
                u16::from_be_bytes([first, byte])
            };
            if let Some(high) = self.high.take() {
                if (0xdc00..=0xdfff).contains(&word) {
                    let scalar =
                        0x10000 + (((u32::from(high) - 0xd800) << 10) | (u32::from(word) - 0xdc00));
                    self.text
                        .push(char::from_u32(scalar).unwrap_or(char::REPLACEMENT_CHARACTER));
                    continue;
                }
                // A high surrogate without its low half.
                self.text.push(char::REPLACEMENT_CHARACTER);
            }
            if (0xd800..=0xdbff).contains(&word) {
                self.high = Some(word);
            } else {
                // A low surrogate alone is not a character.
                self.text
                    .push(char::from_u32(u32::from(word)).unwrap_or(char::REPLACEMENT_CHARACTER));
            }
        }
    }
}
