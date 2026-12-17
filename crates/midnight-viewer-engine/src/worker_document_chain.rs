//! Document replies that a provider's budgets cut short, joined to their neighbours.
//!
//! A Markdown provider keeps layout units whole: a table, a list or a paragraph is in a
//! page completely or not at all. A page ends at the request's line budget, or earlier,
//! where the next unit would not fit the public wire budgets (one anchor per character,
//! and at most 65,536 items per message). A 15-column table of 14 KiB cannot share a page
//! with the 2.7 KiB of prose before it: the first page held only the prose, the window
//! showed blank space below it, and scrolling had nothing to move over. A page step at
//! that seam then placed the camera by the travel it had wanted on the old page, past the
//! table's first rows.
//!
//! Such a reply, one with fewer lines than its request asked for and more content past
//! its edge, is held back here and the page beyond that edge is read; the joined page
//! reaches the worker as the one reply to the original request, as byte-capped text
//! replies do (`worker_chain.rs`). A joined page stays within one document layout.
use super::*;
use midnight_plugin_host::api::document::{Block, DocumentPage};

/// Ranges read for one request at most.
const JOIN_READS: u8 = 8;
/// The most displayed bytes one joined page holds: two of the provider's largest reads,
/// well inside one layout (`midnight_viewer_render::MAX_TEXT_BYTES`).
const JOIN_BYTES: usize = 128 * 1024;
/// The most blocks, table cells and colour spans one document layout takes.
const JOIN_BLOCKS: usize = 512;
const JOIN_CELLS: usize = 4096;
const JOIN_SPANS: usize = 4096;
/// The most style spans: each block's styles alternate with its unstyled runs.
const JOIN_STYLES: usize = 16 * 1024;
/// The most hard lines, blank lines between blocks included.
const JOIN_LINES: usize = 4096;

/// One document request whose reply is still being joined.
pub(super) struct DocumentChain {
    logical: u64,
    physical: u64,
    viewport: messages::Viewport,
    page: Option<DocumentPage>,
    reads: u8,
    /// The range read last added nothing, or would have passed a layout budget.
    stalled: bool,
}

#[derive(Default)]
pub(super) struct DocumentChains(Vec<DocumentChain>);

impl DocumentChains {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Ranges read so far by every chain, for test request IDs (`chain_request`).
    #[cfg(test)]
    pub fn reads(&self) -> u64 {
        self.0.iter().map(|chain| u64::from(chain.reads)).sum()
    }
}

/// The lines a provider counts for `blocks`: each block's own, at least one.
fn lines(blocks: &[Block]) -> usize {
    blocks
        .iter()
        .map(|block| block.text.text.lines().count().max(1))
        .sum()
}

/// Whether `blocks` fit one document layout.
fn fits(blocks: &[Block]) -> bool {
    let mut bytes = 0;
    let mut cells = 0;
    let mut spans = 0;
    let mut styles = 0;
    let mut hard_lines = 0;
    for block in blocks {
        let strikes = block.strikethrough.as_ref().map_or(0, Vec::len);
        bytes += block.text.text.len() + 2 + 8;
        cells += block.table.as_ref().map_or(0, |row| row.cells.len());
        spans += block.text.spans.len() + 1;
        styles += 2 * (block.text.spans.len() + strikes) + 1;
        hard_lines += block.text.text.lines().count().max(1) + 1;
    }
    blocks.len() <= JOIN_BLOCKS
        && bytes <= JOIN_BYTES
        && cells <= JOIN_CELLS
        && spans <= JOIN_SPANS
        && styles <= JOIN_STYLES
        && hard_lines <= JOIN_LINES
}

/// The page `first` and `second` show together, `second` continuing after `first`: its
/// blocks that `first` already holds are dropped. `None` when they are not contiguous,
/// read from different revisions, `second` adds nothing, or the join would not fit one
/// layout.
pub(crate) fn join(first: &DocumentPage, second: &DocumentPage) -> Option<DocumentPage> {
    let end = first.source.offset + first.source.length;
    let second_end = second.source.offset + second.source.length;
    if first.revision != second.revision || second.source.offset > end || second_end <= end {
        return None;
    }
    // Blocks are whole units: one that `second` repeats starts before `first`'s end.
    let new = second
        .blocks
        .iter()
        .position(|block| block.text.source.offset >= end)?;
    let mut blocks = first.blocks.clone();
    blocks.extend_from_slice(&second.blocks[new..]);
    fits(&blocks).then(|| DocumentPage {
        revision: first.revision,
        source: viewer::SourceRange {
            offset: first.source.offset,
            length: second_end - first.source.offset,
        },
        blocks,
        has_before: first.has_before,
        has_after: second.has_after,
    })
}

/// The next range a chain holding `page` reads for `viewport`, if the provider stopped
/// short of the request's line budget at the edge the request reads towards.
pub(super) fn next_read(
    page: &DocumentPage,
    viewport: &messages::Viewport,
) -> Option<messages::Viewport> {
    let held = lines(&page.blocks);
    let max_lines = viewport.max_lines as usize;
    if held >= max_lines || page.blocks.is_empty() {
        return None;
    }
    let source_anchor = if viewport.backwards {
        page.has_before.then_some(page.source.offset)?
    } else {
        page.has_after
            .then_some(page.source.offset + page.source.length)?
    };
    Some(messages::Viewport {
        source_anchor,
        backwards: viewport.backwards,
        max_bytes: viewport.max_bytes,
        max_lines: (max_lines - held) as u32,
    })
}

impl Worker {
    /// Track a Document viewport request whose reply may need joining.
    pub(super) fn document_requested(&mut self, id: u64, viewport: &messages::Viewport) {
        self.retire_stale_document_chains();
        self.chains.1.0.push(DocumentChain {
            logical: id,
            physical: id,
            viewport: viewport.clone(),
            page: None,
            reads: 1,
            stalled: false,
        });
    }

    fn retire_stale_document_chains(&mut self) {
        let mut index = 0;
        while index < self.chains.1.0.len() {
            if self.chain_current(self.chains.1.0[index].logical) {
                index += 1;
                continue;
            }
            let chain = self.chains.1.0.remove(index);
            if chain.physical != chain.logical
                && let Some(session) = &self.session
            {
                session.cancel(chain.physical);
            }
        }
    }

    /// Whether `id` is the range a document chain reads now.
    pub(super) fn document_chain_reads(&self, id: u64) -> bool {
        self.chains.1.0.iter().any(|chain| chain.physical == id)
    }

    /// The events that `id`'s `kind` stands for once joined (`chain_event`).
    pub(super) fn document_chain_event(
        &mut self,
        id: u64,
        kind: EventKind,
    ) -> Vec<(u64, EventKind)> {
        let Some(index) = self
            .chains
            .1
            .0
            .iter()
            .position(|chain| chain.physical == id)
        else {
            return vec![(id, kind)];
        };
        if !self.chain_current(self.chains.1.0[index].logical) {
            let chain = self.chains.1.0.remove(index);
            if chain.physical == chain.logical {
                return vec![(id, kind)];
            }
            if let Some(session) = &self.session {
                session.cancel(chain.physical);
            }
            return Vec::new();
        }
        match kind {
            EventKind::DocumentPage(page) => {
                let chain = &mut self.chains.1.0[index];
                let joined = match chain.page.take() {
                    None => Some(page),
                    Some(held) => {
                        let joined = if chain.viewport.backwards {
                            join(&page, &held)
                        } else {
                            join(&held, &page)
                        };
                        chain.stalled = joined.is_none();
                        Some(joined.unwrap_or(held))
                    }
                };
                chain.page = joined;
                Vec::new()
            }
            EventKind::Completed => {
                let next = {
                    let chain = &self.chains.1.0[index];
                    chain
                        .page
                        .as_ref()
                        .filter(|_| !chain.stalled && chain.reads < JOIN_READS)
                        .and_then(|page| next_read(page, &chain.viewport))
                };
                if let Some(next) = next
                    && let Some(physical) = self.chain_request(next)
                {
                    let chain = &mut self.chains.1.0[index];
                    chain.physical = physical;
                    chain.reads += 1;
                    return Vec::new();
                }
                self.finish_document_chain(index)
            }
            EventKind::Cancelled | EventKind::Failed(_)
                if self.chains.1.0[index].physical != self.chains.1.0[index].logical =>
            {
                // The range beyond a reply ended without a page: deliver what was joined.
                self.finish_document_chain(index)
            }
            other => {
                let chain = &self.chains.1.0[index];
                if chain.physical == chain.logical
                    && matches!(other, EventKind::Cancelled | EventKind::Failed(_))
                {
                    self.chains.1.0.remove(index);
                }
                vec![(id, other)]
            }
        }
    }

    fn finish_document_chain(&mut self, index: usize) -> Vec<(u64, EventKind)> {
        let chain = self.chains.1.0.remove(index);
        match chain.page {
            Some(page) => vec![
                (chain.logical, EventKind::DocumentPage(page)),
                (chain.logical, EventKind::Completed),
            ],
            None => vec![(chain.logical, EventKind::Completed)],
        }
    }

    /// The range a document chain for `logical` reads now, for tests that answer it.
    #[cfg(test)]
    pub(crate) fn document_chained_request(&self, logical: u64) -> Option<u64> {
        self.chains
            .1
            .0
            .iter()
            .find(|chain| chain.logical == logical)
            .map(|chain| chain.physical)
    }
}
