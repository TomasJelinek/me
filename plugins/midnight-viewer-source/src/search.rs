//! Streaming KMP search, preserving source positions through case folding.
//!
//! Forward search, and backward search of a source of unknown length, scan
//! linearly. Backward search of a known length scans fixed windows backwards
//! from the anchor and stops at the first window that proves its last match is
//! the nearest one, so repeated "find previous" costs about one window instead
//! of the whole preceding content.
use crate::{
    decode::{self, Decoded, Encoding},
    plugin::{self, Session, lock},
};
use midnight_plugin_sdk::{
    Context, Output,
    api::{abi, messages, viewer::*},
};
use std::{
    char::ToLowercase,
    collections::VecDeque,
    iter::Once,
    sync::Arc,
    time::{Duration, Instant},
};

/// Source bytes requested per step. The whole read is decoded and scanned, so
/// each byte is requested once (plus at most an incomplete trailing scalar).
const READ_BYTES: u64 = 32768;
/// Decoded text per step; only control/malformed expansion can reach it.
const MAX_TEXT: usize = 64 * 1024;
/// The host cancellation callback is polled once per this many scalars.
const POLL_SCALARS: usize = 4096;
/// Source bytes of one backward window. A source byte displays as at most
/// three UTF-8 text bytes, so a whole window always decodes within MAX_TEXT.
const BACKWARD_WINDOW: u64 = 16 * 1024;
/// Bytes read past a backward window's end. A lone CR, an invalid UTF-8 lead byte
/// or an unpaired UTF-16 high surrogate ending there is decoded only once the next
/// unit is known, so a match ending exactly at the anchor needs them.
const LOOKAHEAD: u64 = 4;
// A window, its UTF-16 alignment byte and its look-ahead decode within MAX_TEXT.
const _: () = assert!((BACKWARD_WINDOW + 1 + LOOKAHEAD) * 3 <= MAX_TEXT as u64);
/// A displayed scalar spans at most four source bytes (a UTF-8 scalar, a
/// UTF-16 surrogate pair or CRLF), and the decoder resynchronizes on a real
/// scalar boundary within four bytes of an arbitrary window start.
const SCALAR_BYTES: u64 = 4;

struct Scan {
    session: Arc<Session>,
    request: messages::Search,
    /// The next read of a linear scan, or the end of the next backward window.
    offset: u64,
    /// Where a backward window scan started, for its progress.
    origin: u64,
    known_boundary: bool,
    query: Vec<char>,
    prefix: Vec<usize>,
    matched: usize,
    starts: VecDeque<u64>,
    last: Option<messages::SearchMatch>,
    progress: Instant,
    _permit: plugin::Permit,
}
pub fn start(
    context: Context,
    session: Arc<Session>,
    request: messages::Search,
    permit: plugin::Permit,
) {
    let query: Vec<char> = request
        .query
        .chars()
        .flat_map(|c| fold(c, request.case_sensitive))
        .collect();
    if query.is_empty() {
        let _ = context.complete();
        return;
    }
    let mut prefix = vec![0; query.len()];
    for i in 1..query.len() {
        let mut j = prefix[i - 1];
        while j > 0 && query[i] != query[j] {
            j = prefix[j - 1];
        }
        if query[i] == query[j] {
            j += 1;
        }
        prefix[i] = j;
    }
    let (bom, encoding) = {
        let metadata = lock(&session.metadata);
        (metadata.bom, metadata.encoding)
    };
    // A match spans at most this many source bytes. Windows advance by at
    // least half their size; a longer query scans linearly from the start.
    let span = SCALAR_BYTES.saturating_mul(query.len() as u64);
    let windows = request.backwards
        && span.saturating_add(SCALAR_BYTES) <= BACKWARD_WINDOW / 2
        && session.length.is_some();
    let offset = if windows {
        let length = session.length.unwrap_or(bom);
        request.source_anchor.min(length).max(bom)
    } else if request.backwards {
        bom
    } else {
        decode::lookbehind(request.source_anchor, bom, encoding)
    };
    let scan = Scan {
        session,
        request,
        offset,
        origin: offset,
        known_boundary: offset == bom,
        starts: VecDeque::with_capacity(query.len()),
        query,
        prefix,
        matched: 0,
        last: None,
        progress: Instant::now(),
        _permit: permit,
    };
    if windows {
        step_backward(context, scan);
    } else {
        step(context, scan);
    }
}

/// Case-folded scalars of `ch`, without allocating.
enum Folded {
    Exact(Once<char>),
    Lower(ToLowercase),
}

impl Iterator for Folded {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        match self {
            Self::Exact(ch) => ch.next(),
            Self::Lower(lower) => lower.next(),
        }
    }
}

fn fold(ch: char, sensitive: bool) -> Folded {
    if sensitive {
        Folded::Exact(std::iter::once(ch))
    } else {
        Folded::Lower(ch.to_lowercase())
    }
}

fn step(context: Context, mut scan: Scan) {
    if context.is_cancelled() {
        return;
    }
    if scan.request.backwards && scan.offset >= scan.request.source_anchor {
        finish(context, scan.last);
        return;
    }
    let count = (u64::MAX - scan.offset).min(READ_BYTES) as u32;
    if count == 0 {
        finish(context, scan.last);
        return;
    }
    plugin::read(
        context,
        scan.session.clone(),
        scan.offset,
        count,
        Box::new(move |context, data, eof| {
            let encoding = lock(&scan.session.metadata).encoding;
            let Some(decoded) = decode::fragment(
                &data,
                (scan.offset, encoding, scan.known_boundary),
                eof,
                MAX_TEXT,
                None,
                || context.is_cancelled(),
            ) else {
                return;
            };
            let consumed = decoded.consumed;
            if consumed == 0 {
                if eof {
                    finish(context, scan.last);
                } else {
                    let _ = context.fail(abi::INVALID, "Search decoder made no progress");
                }
                return;
            }
            match feed(&context, &mut scan, &decoded) {
                None => return,
                Some(Some(found)) => {
                    finish(context, Some(found));
                    return;
                }
                Some(None) => {}
            }
            scan.offset += consumed as u64;
            scan.known_boundary = true;
            if eof && consumed == data.len() {
                finish(context, scan.last);
                return;
            }
            proceed(context, scan, step);
        }),
    );
}

/// Scan the window that ends at `scan.offset`. Only matches that end where the
/// window decodes exactly like a scan from the BOM are trusted; an earlier
/// match is found again by the next window, which ends where trust begins.
fn step_backward(context: Context, mut scan: Scan) {
    if context.is_cancelled() {
        return;
    }
    let (bom, encoding) = {
        let metadata = lock(&scan.session.metadata);
        (metadata.bom, metadata.encoding)
    };
    let end = scan.offset;
    let mut start = end.saturating_sub(BACKWARD_WINDOW).max(bom);
    if encoding != Encoding::Utf8 {
        start -= (start - bom) % 2;
    }
    if start >= end {
        finish(context, None);
        return;
    }
    plugin::read(
        context,
        scan.session.clone(),
        start,
        (end - start)
            .saturating_add(LOOKAHEAD)
            .min(u64::MAX - start) as u32,
        Box::new(move |context, data, eof| {
            let Some(decoded) = decode::fragment(
                &data,
                (start, encoding, start == bom),
                eof,
                MAX_TEXT,
                None,
                || context.is_cancelled(),
            ) else {
                return;
            };
            scan.matched = 0;
            scan.starts.clear();
            scan.last = None;
            if feed(&context, &mut scan, &decoded).is_none() {
                return;
            }
            let span = SCALAR_BYTES * scan.query.len() as u64;
            let proven = start + span + SCALAR_BYTES;
            let complete = scan.last.as_ref().is_some_and(|found| {
                start == bom || found.source.offset + found.source.length >= proven
            });
            if complete || start == bom {
                finish(context, scan.last);
                return;
            }
            // `start` was not clamped to the BOM, so the window is full and
            // `proven` lies within its first half.
            if proven >= end {
                let _ = context.fail(abi::INVALID, "Search window cannot hold the query");
                return;
            }
            // No match ends in [proven, end]; continue with matches ending earlier.
            scan.offset = proven;
            proceed(context, scan, step_backward);
        }),
    );
}

/// Feed every displayed scalar of `decoded` to the KMP automaton. `None` when
/// cancelled; the first match at or after the anchor of a forward search;
/// backward searches retain the latest match ending at or before the anchor.
fn feed(
    context: &Context,
    scan: &mut Scan,
    decoded: &Decoded,
) -> Option<Option<messages::SearchMatch>> {
    // The decoder records exactly one boundary per displayed scalar.
    let scalars = decoded.text.chars().zip(decoded.anchors.windows(2));
    for (index, (ch, boundary)) in scalars.enumerate() {
        if index % POLL_SCALARS == POLL_SCALARS - 1 && context.is_cancelled() {
            return None;
        }
        let start = boundary[0].source_offset;
        let end = boundary[1].source_offset;
        for value in fold(ch, scan.request.case_sensitive) {
            // An idle mismatch cannot belong to a future match. A full
            // match still records every start, even across a fold or read.
            if scan.matched == 0 && value != scan.query[0] {
                continue;
            }
            if scan.starts.len() == scan.query.len() {
                scan.starts.pop_front();
            }
            scan.starts.push_back(start);
            while scan.matched > 0 && value != scan.query[scan.matched] {
                scan.matched = scan.prefix[scan.matched - 1];
            }
            if value == scan.query[scan.matched] {
                scan.matched += 1;
            }
            if scan.matched == scan.query.len() {
                let start = scan.starts.front().copied().unwrap_or(start);
                if end > start
                    && if scan.request.backwards {
                        end <= scan.request.source_anchor
                    } else {
                        start >= scan.request.source_anchor
                    }
                {
                    let found = messages::SearchMatch {
                        source: SourceRange {
                            offset: start,
                            length: end - start,
                        },
                        preview: scan.request.query.clone(),
                    };
                    if !scan.request.backwards {
                        return Some(Some(found));
                    }
                    scan.last = Some(found);
                }
                scan.matched = scan.prefix[scan.matched - 1];
            }
        }
    }
    Some(None)
}

/// Continue with `next`, reporting progress at most four times a second.
fn proceed(context: Context, mut scan: Scan, next: fn(Context, Scan)) {
    if scan.progress.elapsed() < Duration::from_millis(250) {
        next(context, scan);
        return;
    }
    scan.progress = Instant::now();
    // Backward windows move down from their origin; linear scans move up.
    let progress = if scan.offset < scan.origin {
        let bom = lock(&scan.session.metadata).bom;
        messages::Progress {
            completed: scan.origin - scan.offset,
            total: Some(scan.origin - bom),
            phase: 1,
        }
    } else {
        messages::Progress {
            completed: scan.offset,
            total: scan.session.length.filter(|&length| length >= scan.offset),
            phase: 1,
        }
    };
    match Output::progress(&progress) {
        Ok(output) => {
            if let Err(error) = context.send(output, Box::new(move |context| next(context, scan))) {
                let _ = context.fail(error.status, "Search progress queue full");
            }
        }
        Err(_) => {
            let _ = context.fail(abi::INVALID, "Invalid search progress");
        }
    }
}

fn finish(context: Context, found: Option<messages::SearchMatch>) {
    if let Some(found) = found {
        plugin::send(context, Output::search_match(&found));
    } else {
        let _ = context.complete();
    }
}
