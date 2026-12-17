//! Bounded streaming text search; compiled query/read storage is reused per search.
use midnight_core::*;
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

#[path = "find_text_decoder.rs"]
mod decoder;
#[path = "find_text_lines.rs"]
mod lines;
#[path = "find_text_matcher.rs"]
mod matcher;

const READ_BYTES: usize = 64 * 1024;
/// The search's total content budget (`FindLimits::max_content_bytes`), shared by
/// every reader of one search: the native content readers, archive members and
/// duplicate comparison. A reader takes a chunk's bytes before it reads them and
/// gives back what the read did not use, so concurrent readers never exceed it.
#[derive(Clone)]
pub(super) struct ContentBudget {
    used: Arc<AtomicU64>,
    maximum: u64,
}
impl ContentBudget {
    pub(super) fn new(maximum: u64) -> Self {
        Self {
            used: Arc::default(),
            maximum,
        }
    }
    /// Bytes read so far, with the chunks being read now.
    pub(super) fn used(&self) -> u64 {
        self.used.load(Ordering::Relaxed)
    }
    pub(super) fn remaining(&self) -> u64 {
        self.maximum.saturating_sub(self.used())
    }
    /// Takes up to `wanted` bytes of what remains: 0 when nothing does.
    pub(super) fn take(&self, wanted: u64) -> u64 {
        let mut granted = 0;
        let _ = self
            .used
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                granted = wanted.min(self.maximum.saturating_sub(used));
                (granted != 0).then_some(used + granted)
            });
        granted
    }
    /// Returns bytes taken and not read.
    pub(super) fn give_back(&self, unused: u64) {
        if unused != 0 {
            self.used.fetch_sub(unused, Ordering::Relaxed);
        }
    }
    /// Charges bytes whose total the caller checked against `remaining` first.
    pub(super) fn charge(&self, bytes: u64) {
        self.used.fetch_add(bytes, Ordering::Relaxed);
    }
}

pub(super) enum ContentMatch {
    /// Whether the file matched; a match was already revalidated by its path
    /// (`FindSource::revalidate`), a file that did not match only checked for changes
    /// while it was read (`FindSource::verify_read`).
    Match(bool),
    Limited(FindBudget),
    Failed(FsError),
    Cancelled,
}

/// Literal text (KMP over the decoded stream) or a regular expression per line.
enum Query {
    Literal(matcher::Matcher),
    Pattern(lines::Lines),
}
impl Query {
    fn reset(&mut self) {
        match self {
            Self::Literal(matcher) => matcher.reset(),
            Self::Pattern(lines) => lines.reset(),
        }
    }
    fn consume(&mut self, text: &str) {
        match self {
            Self::Literal(matcher) => matcher.consume(text),
            Self::Pattern(lines) => lines.consume(text),
        }
    }
    fn finish(&mut self) -> bool {
        match self {
            Self::Literal(matcher) => matcher.finish(),
            Self::Pattern(lines) => lines.finish(),
        }
    }
}

pub(super) struct PreparedContent {
    matcher: Query,
    decoder: decoder::Decoder,
    chunk: Vec<u8>,
}

impl PreparedContent {
    /// An invalid regular expression is refused here, with the library's reason. Text
    /// that is neither UTF-8 nor marked UTF-16 is read in the query's code page, or in
    /// the system's, `system_code_page` (`FindService::legacy_code_page`).
    pub(super) fn new(query: &FindContentQuery, system_code_page: u16) -> Result<Self, String> {
        if query.text.is_empty() || query.text.len() > 4096 || query.text.contains('\0') {
            return Err("Find content must contain 1 to 4096 UTF-8 bytes without NUL.".into());
        }
        let matcher = if query.regex {
            Query::Pattern(
                lines::Lines::new(query)
                    .map_err(|error| format!("Invalid content regular expression: {error}"))?,
            )
        } else {
            Query::Literal(matcher::Matcher::new(query))
        };
        Ok(Self {
            matcher,
            decoder: decoder::Decoder::new(query.legacy_code_page.unwrap_or(system_code_page)),
            chunk: vec![0; READ_BYTES],
        })
    }

    pub(super) fn matches(
        &mut self,
        source: &mut dyn FindSource,
        limits: FindLimits,
        budget: &ContentBudget,
        cancel: &Cancellation,
    ) -> ContentMatch {
        self.matcher.reset();
        self.decoder.reset();
        // The opened file's own size bounds the read, not a directory record's. It is
        // opened for reading at once: one native open per file, as Salamander's.
        if let Err(error) = source.pin_for_content(cancel) {
            return if cancel.is_cancelled() {
                ContentMatch::Cancelled
            } else {
                ContentMatch::Failed(error)
            };
        }
        let path = source.entry().path.clone();
        let expected = source.entry().metadata.size;
        if expected.is_some_and(|size| size > limits.max_content_bytes_per_file as u64) {
            return ContentMatch::Limited(FindBudget::FileContent);
        }
        if expected.is_some_and(|size| size > budget.remaining()) {
            return ContentMatch::Limited(FindBudget::TotalContent);
        }
        let mut file_bytes = 0u64;
        loop {
            if cancel.is_cancelled() {
                return ContentMatch::Cancelled;
            }
            if expected == Some(file_bytes) {
                break;
            }
            let file_remaining =
                (limits.max_content_bytes_per_file as u64).saturating_sub(file_bytes);
            if file_remaining == 0 {
                return ContentMatch::Limited(FindBudget::FileContent);
            }
            let count = budget.take(
                (READ_BYTES as u64)
                    .min(file_remaining)
                    .min(expected.map_or(u64::MAX, |size| size.saturating_sub(file_bytes))),
            ) as usize;
            if count == 0 {
                return ContentMatch::Limited(FindBudget::TotalContent);
            }
            let read = source.read_chunk(&mut self.chunk[..count], cancel);
            // A failed or invalid read used none of its bytes.
            budget.give_back(match read {
                Ok(read) if read <= count => (count - read) as u64,
                _ => count as u64,
            });
            let read = match read {
                Ok(read) if read <= count => read,
                Ok(_) => {
                    return ContentMatch::Failed(find_error(
                        &path,
                        io::ErrorKind::InvalidData,
                        "Find provider returned an invalid read count.",
                    ));
                }
                Err(error) => {
                    return if cancel.is_cancelled() {
                        ContentMatch::Cancelled
                    } else {
                        ContentMatch::Failed(error)
                    };
                }
            };
            if read == 0 {
                break;
            }
            file_bytes += read as u64;
            self.matcher
                .consume(self.decoder.push(&self.chunk[..read], false));
        }
        self.matcher.consume(self.decoder.push(&[], true));
        let found = self.matcher.finish();
        // A match is published, so its path must still name the object read; a file
        // that did not match only must not have changed while it was read.
        let checked = if found {
            source.revalidate(cancel)
        } else {
            source.verify_read(cancel)
        };
        if let Err(error) = checked {
            return if cancel.is_cancelled() {
                ContentMatch::Cancelled
            } else {
                ContentMatch::Failed(error)
            };
        }
        if expected.is_some_and(|size| size != file_bytes) {
            return ContentMatch::Failed(find_error(
                &path,
                io::ErrorKind::InvalidData,
                "Find file length changed during content reading.",
            ));
        }
        ContentMatch::Match(found)
    }
}
