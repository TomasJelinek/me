//! Syntax colours of a text comparison, from the installed Source viewer plugin: its
//! lexers and roles, painted in the viewers' role colours. A `comparator-syntax` thread
//! gives each side's decoded text (what the comparison shows, not the file read again)
//! to one plugin session, reads its pages in order from the start and maps their role
//! spans onto the comparison's lines. Display only: alignment, Find and identity read
//! the text, never the colours.
use crate::{
    Inbox,
    text::{SharedText, line_body, visible_controls},
};
use midnight_plugin_host::{
    CapturedFile, ContentSource, Error, EventKind, HostEvent, OPEN_REQUEST_ID, Runtime, Session,
    api::{messages, viewer},
};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, TrySendError, sync_channel},
    },
    time::{Duration, Instant},
};

pub(crate) const PLUGIN_ID: &str = "midnight.viewer.source";

/// A larger side stays plain: its colours would take plugin time and memory out of
/// proportion to a comparison.
pub(crate) const MAX_TEXT: usize = 4 << 20;
/// What one page request asks for; the plugin answers with less.
const PAGE_BYTES: u32 = 256 * 1024;
const PAGE_LINES: u32 = 4096;
/// A plugin that does not answer a request in this time leaves the side plain.
const REPLY_TIMEOUT: Duration = Duration::from_secs(10);

/// One coloured run of a line's shown text (after its line-number gutter), in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RoleSpan {
    pub start: u16,
    pub end: u16,
    /// A `viewer::STYLE_*` role other than plain text.
    pub role: u16,
}

/// The role spans of one side's lines.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SideSyntax {
    /// Line `n` has `spans[starts[n]..starts[n + 1]]`; lines past the end have none.
    starts: Vec<u32>,
    spans: Vec<RoleSpan>,
}

impl SideSyntax {
    pub(crate) fn line(&self, line: usize) -> &[RoleSpan] {
        match (self.starts.get(line), self.starts.get(line + 1)) {
            (Some(&start), Some(&end)) => &self.spans[start as usize..end as usize],
            _ => &[],
        }
    }

    fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }
}

/// Maps the plugin's decoded `text` and its role `spans` (byte ranges of `text`, in
/// order) onto the lines of `source`, the text the plugin read. The plugin breaks lines
/// with `\n` (CRLF and a lone CR included) and shows the accepted controls as the same
/// pictures as the comparison, so a line's shown text equals the plugin's line. A line
/// that does not (one with a lone CR, which the plugin breaks, or a bidirectional
/// control, which the comparison shows escaped) stays plain, as does one with more spans
/// than a row can paint.
pub(crate) fn map_lines(source: &str, text: &str, spans: &[viewer::Span]) -> SideSyntax {
    // The end of the plugin's line starting at `from`, and where the next one starts.
    let line_at = |from: usize| -> (usize, usize) {
        let rest = text.get(from..).unwrap_or_default();
        rest.find('\n')
            .map_or((text.len(), text.len()), |at| (from + at, from + at + 1))
    };
    let mut syntax = SideSyntax {
        starts: vec![0],
        spans: Vec::new(),
    };
    let mut cursor = 0;
    // The first span that can reach the current line.
    let mut next = 0;
    for line in source.split_inclusive('\n') {
        let body = line_body(line);
        let breaks = body.matches('\r').count();
        let (end, mut after) = line_at(cursor);
        for _ in 0..breaks {
            after = line_at(after).1;
        }
        if breaks == 0 && text.get(cursor..end) == Some(&*visible_controls(body)) {
            while spans
                .get(next)
                .is_some_and(|span| span.end as usize <= cursor)
            {
                next += 1;
            }
            let first = syntax.spans.len();
            let mut previous = 0;
            for span in &spans[next..] {
                let (start, stop) = (span.start as usize, span.end as usize);
                if start >= end {
                    break;
                }
                let range = start.max(cursor) - cursor..stop.min(end).saturating_sub(cursor);
                if span.role == viewer::STYLE_PLAIN || range.start >= range.end {
                    continue;
                }
                let (Ok(start), Ok(stop)) = (u16::try_from(range.start), u16::try_from(range.end))
                else {
                    break;
                };
                if start < previous {
                    continue;
                }
                previous = stop;
                // A page boundary splits a token into two spans of its role.
                match syntax.spans[first..].last_mut() {
                    Some(last) if last.end == start && last.role == span.role => last.end = stop,
                    _ => syntax.spans.push(RoleSpan {
                        start,
                        end: stop,
                        role: span.role,
                    }),
                }
            }
            if syntax.spans.len() - first > crate::text::MAX_SYNTAX_SPANS {
                syntax.spans.truncate(first);
            }
        }
        syntax.starts.push(syntax.spans.len() as u32);
        cursor = after;
    }
    syntax
}

/// Reads a side through the plugin: its file name, its decoded text and a cancellation
/// predicate give the plugin's decoded text and role spans, or `None` when the file
/// type, the plugin or the read leaves the side plain.
pub(crate) type ReadSyntax = dyn Fn(&str, SharedText, &dyn Fn() -> bool) -> Option<(String, Vec<viewer::Span>)>
    + Send
    + Sync;

/// The service's access to the Source viewer plugin.
pub(crate) struct Highlighter {
    read: Box<ReadSyntax>,
}

/// One comparison's highlighting; dropping it stops the thread that reads for it.
pub(crate) struct Highlighting {
    /// The inbox number of the colours this highlighting delivers.
    pub request: u64,
    stop: Arc<AtomicBool>,
}

impl Drop for Highlighting {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Highlighter {
    /// The installed plugin, found by the first comparison that highlights and kept for
    /// the service; a failed discovery is not kept, so the next comparison retries it.
    /// Only the file types the plugin declares are highlighted.
    pub(crate) fn installed() -> Self {
        let runtime = Mutex::new(None::<Arc<Runtime>>);
        Self::with_reader(move |name, text, cancelled| {
            let runtime = installed_runtime(&runtime)?;
            let plugin = runtime
                .catalog()
                .iter()
                .find(|plugin| plugin.id == PLUGIN_ID)?;
            midnight_core::ViewerAssociations::default().suffix_match(
                PLUGIN_ID,
                &plugin.extensions,
                name,
            )?;
            read_pages(&runtime, name, text, cancelled)
        })
    }

    pub(crate) fn with_reader(
        read: impl Fn(&str, SharedText, &dyn Fn() -> bool) -> Option<(String, Vec<viewer::Span>)>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            read: Box::new(read),
        }
    }

    /// Starts reading `sides` (each a file name and the decoded text) on their own
    /// thread. Each side's colours reach `inbox` as they are mapped; a side without
    /// colours sends nothing. A failed thread start leaves both sides plain.
    pub(crate) fn start(
        self: &Arc<Self>,
        sides: [Option<(String, SharedText)>; 2],
        inbox: &Arc<Inbox>,
        cancel: &Arc<AtomicBool>,
    ) -> Highlighting {
        let stop = Arc::new(AtomicBool::new(false));
        let request = inbox.syntax_request();
        let highlighter = Arc::clone(self);
        let (inbox, cancel, stopped) = (Arc::clone(inbox), Arc::clone(cancel), stop.clone());
        let _ = std::thread::Builder::new()
            .name("comparator-syntax".into())
            .spawn(move || {
                let cancelled =
                    || cancel.load(Ordering::Acquire) || stopped.load(Ordering::Acquire);
                for (side, source) in sides.into_iter().enumerate() {
                    let Some((name, text)) = source else {
                        continue;
                    };
                    if cancelled() {
                        return;
                    }
                    // A failure inside the plugin host leaves this side plain.
                    let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        (highlighter.read)(&name, text.clone(), &cancelled)
                    }));
                    let Ok(Some((decoded, spans))) = read else {
                        continue;
                    };
                    let syntax = map_lines(&text, &decoded, &spans);
                    if !cancelled() && !syntax.is_empty() {
                        inbox.highlighted(request, side, syntax);
                    }
                }
            });
        Highlighting { request, stop }
    }
}

fn installed_runtime(kept: &Mutex<Option<Arc<Runtime>>>) -> Option<Arc<Runtime>> {
    let mut kept = kept.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(runtime) = kept.as_ref() {
        return Some(runtime.clone());
    }
    let executable = midnight_plugin_host::installed_executable().ok()?;
    let runtime = Arc::new(Runtime::discover(executable.parent()?).ok()?);
    *kept = Some(runtime.clone());
    Some(runtime)
}

/// The comparison's decoded text as the plugin's content.
#[derive(Debug)]
struct DecodedText {
    name: String,
    text: SharedText,
}

impl ContentSource for DecodedText {
    fn length(&self) -> u64 {
        self.text.len() as u64
    }
    fn display_name(&self) -> String {
        self.name.clone()
    }
    fn version(&self) -> Vec<u8> {
        b"decoded comparison text".to_vec()
    }
    fn validate(&self) -> Result<(), Error> {
        Ok(())
    }
    fn read_at(&self, offset: u64, length: u32) -> Result<Vec<u8>, Error> {
        let bytes = self.text.as_bytes();
        let start = usize::try_from(offset)
            .ok()
            .filter(|&start| start <= bytes.len())
            .ok_or_else(|| Error("Read past the compared text".into()))?;
        let end = start.saturating_add(length as usize).min(bytes.len());
        Ok(bytes[start..end].to_vec())
    }
    fn release_on_worker(self: Arc<Self>) -> Result<(), Error> {
        drop(self);
        Ok(())
    }
}

/// Reads `text` through a Source viewer session, one page at a time from the start, so
/// that every page carries its spans: the decoded text and its spans, or `None` when the
/// plugin refused, failed, stopped answering or the read was cancelled.
fn read_pages(
    runtime: &Runtime,
    name: &str,
    text: SharedText,
    cancelled: &dyn Fn() -> bool,
) -> Option<(String, Vec<viewer::Span>)> {
    let source = DecodedText {
        name: name.into(),
        text,
    };
    let file = CapturedFile::from_source(Arc::new(source)).ok()?;
    let session = runtime.open(PLUGIN_ID, file, 1, viewer::MODE_SOURCE).ok()?;
    let (ready, wake) = sync_channel(1);
    session.notify_on_ready(Arc::new(move || {
        !matches!(ready.try_send(()), Err(TrySendError::Disconnected(_)))
    }));
    let mut events = Events {
        session: &session,
        wake,
        cancelled,
        queue: VecDeque::new(),
    };
    loop {
        match events.next(OPEN_REQUEST_ID)? {
            EventKind::Opened(_) => break,
            EventKind::Failed(_) | EventKind::Cancelled | EventKind::Completed => return None,
            _ => {}
        }
    }
    let (mut decoded, mut spans, mut anchor) = (String::new(), Vec::new(), 0);
    loop {
        // One request at a time: the plugin runs only a few at once.
        let request = session
            .viewport(messages::Viewport {
                source_anchor: anchor,
                backwards: false,
                max_bytes: PAGE_BYTES,
                max_lines: PAGE_LINES,
            })
            .ok()?;
        let mut page = None;
        let page = loop {
            match events.next(request)? {
                EventKind::TextPage(text) => page = Some(text),
                EventKind::Completed => break page?,
                EventKind::Failed(_) | EventKind::Cancelled => return None,
                _ => {}
            }
        };
        if page.source.offset != anchor {
            return None;
        }
        let base = u32::try_from(decoded.len()).ok()?;
        for span in page.spans {
            spans.push(viewer::Span {
                start: base.checked_add(span.start)?,
                end: base.checked_add(span.end)?,
                ..span
            });
        }
        decoded.push_str(&page.text);
        let end = page.source.end().ok()?;
        if !page.has_after {
            break;
        }
        if end <= anchor || decoded.len() > 4 * MAX_TEXT {
            return None;
        }
        anchor = end;
    }
    session.close();
    Some((decoded, spans))
}

/// A session's events, taken in order as its ready notification wakes the reader.
struct Events<'a> {
    session: &'a Session,
    wake: Receiver<()>,
    cancelled: &'a dyn Fn() -> bool,
    queue: VecDeque<HostEvent>,
}

impl Events<'_> {
    /// The next event of `request`; `None` once the session failed, the read was
    /// cancelled or the plugin did not answer in time. Other requests' events are skipped.
    fn next(&mut self, request: u64) -> Option<EventKind> {
        let deadline = Instant::now() + REPLY_TIMEOUT;
        loop {
            while let Some(event) = self.queue.pop_front() {
                if event.fatal {
                    return None;
                }
                if event.request_id == request {
                    return Some(event.kind);
                }
            }
            if (self.cancelled)() {
                return None;
            }
            self.queue.extend(self.session.drain(64));
            if self.queue.is_empty() {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() || self.session.is_closed() {
                    return None;
                }
                // The bounded wait also notices a cancellation.
                match self
                    .wake
                    .recv_timeout(remaining.min(Duration::from_millis(100)))
                {
                    Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return None,
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "syntax_tests.rs"]
mod tests;
