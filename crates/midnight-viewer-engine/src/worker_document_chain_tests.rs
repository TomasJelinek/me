//! Document replies cut short by the provider's wire budget, joined to the page after them
//! (`worker_document_chain.rs`). The Markdown viewer showed the 2.7 KiB of prose before a
//! 15-column table alone: blank space below it, and nothing to scroll over.
use super::*;
use midnight_plugin_host::HostEvent;
use midnight_plugin_host::api::document;

const GEOMETRY: ViewerGeometry = ViewerGeometry {
    width: 900,
    height: 600,
    scale: 1.0,
};

/// One block at `offset`; several cells form a table row. Anchors cover every character,
/// as the Markdown provider's exact source map does.
fn block(offset: u64, cells: &[String], row: Option<bool>) -> document::Block {
    let text = cells.join("\t");
    let mut cursor = 0u32;
    let table = row.map(|header| document::TableRow {
        header,
        cells: cells
            .iter()
            .map(|cell| {
                let start = cursor;
                cursor += cell.len() as u32 + 1;
                document::TableCell {
                    start,
                    end: start + cell.len() as u32,
                    alignment: document::TABLE_ALIGN_LEFT,
                }
            })
            .collect(),
    });
    let anchors = text
        .char_indices()
        .map(|(at, _)| at)
        .chain(std::iter::once(text.len()))
        .map(|at| viewer::Anchor {
            text_offset: at as u32,
            source_offset: offset + at as u64,
        })
        .collect();
    document::Block {
        kind: if row.is_some() {
            document::BLOCK_PARAGRAPH
        } else {
            document::BLOCK_LIST_ITEM
        },
        depth: 0,
        heading_level: 0,
        links: vec![],
        text: viewer::TextPage {
            revision: 1,
            source: viewer::SourceRange {
                offset,
                length: text.len() as u64,
            },
            text,
            spans: vec![],
            anchors,
            has_before: false,
            has_after: false,
            partial_line: false,
        },
        table,
        strikethrough: None,
    }
}

/// The document: six list items of prose, then a table of 15 columns and 20 rows, then
/// a closing list item. Blocks are one separator byte apart.
fn blocks() -> Vec<document::Block> {
    let mut offset = 0;
    let mut place = |cells: Vec<String>, row: Option<bool>| {
        let block = block(offset, &cells, row);
        offset += block.text.source.length + 2;
        block
    };
    let mut blocks: Vec<_> = (1..=6)
        .map(|item| {
            place(
                vec![format!("Prose item {item} before the table. ").repeat(3)],
                None,
            )
        })
        .collect();
    blocks.push(place(
        (1..=15).map(|column| format!("Column {column}")).collect(),
        Some(true),
    ));
    for row in 1..=20 {
        blocks.push(place(
            (1..=15).map(|column| format!("r{row}c{column}")).collect(),
            Some(false),
        ));
    }
    blocks.push(place(vec!["Closing item after the table.".into()], None));
    blocks
}

/// The provider page holding `blocks[range]`: its source runs to the next block's start.
fn page(blocks: &[document::Block], range: std::ops::Range<usize>) -> document::DocumentPage {
    let start = if range.start == 0 {
        0
    } else {
        blocks[range.start].text.source.offset
    };
    let end = blocks.get(range.end).map_or_else(
        || {
            let last = &blocks[range.end - 1].text.source;
            last.offset + last.length
        },
        |next| next.text.source.offset,
    );
    document::DocumentPage {
        revision: 1,
        source: viewer::SourceRange {
            offset: start,
            length: end - start,
        },
        blocks: blocks[range.clone()].to_vec(),
        has_before: range.start > 0,
        has_after: range.end < blocks.len(),
    }
}

fn markdown_worker() -> (Worker, Mailbox) {
    let (mut worker, output) = worker();
    worker.mode = viewer::MODE_DOCUMENT;
    worker.modes = vec![viewer::MODE_DOCUMENT];
    worker.geometry = GEOMETRY;
    worker.apply_font();
    (worker, output)
}

/// Admit `viewport` as foreground request `id`, as `request_viewport` does with a session.
fn admit(worker: &mut Worker, id: u64, viewport: &messages::Viewport) {
    worker.viewport_request = Some(id);
    worker.anchor = viewport.source_anchor;
    worker.land_at_bottom = viewport.backwards;
    worker.chain_requested(id, viewport);
    unsent::take();
}

/// The plugin's events for `id` as the worker drains them from its session.
fn reply(worker: &mut Worker, output: &Mailbox, id: u64, page: document::DocumentPage) {
    let generation = worker.generation;
    worker.session_events(
        [EventKind::DocumentPage(page), EventKind::Completed]
            .into_iter()
            .map(|kind| HostEvent {
                request_id: id,
                generation,
                kind,
                fatal: false,
            })
            .collect(),
        output,
    );
}

/// The one range read since the last call, and the request ID that answers it.
fn chained(worker: &Worker, logical: u64) -> messages::Viewport {
    let requests = unsent::take();
    assert_eq!(
        requests.len(),
        1,
        "the page after the cut one is read: {requests:?}"
    );
    assert!(worker.document_chained_request(logical).is_some());
    requests[0].clone()
}

#[test]
fn a_document_page_cut_before_a_table_is_joined_to_the_table() {
    let (mut worker, output) = markdown_worker();
    let blocks = blocks();
    let table = 6..27;
    let viewport = worker.page_viewport(0, false);
    admit(&mut worker, 7, &viewport);
    // The prose alone, as the provider's wire budget leaves it: fewer lines than asked.
    reply(&mut worker, &output, 7, page(&blocks, 0..table.start));
    assert!(
        worker.page.is_none(),
        "the cut page waits for the table instead of showing blank space below it"
    );
    let next = chained(&worker, 7);
    let prose_end = blocks[table.start].text.source.offset;
    assert_eq!(next.source_anchor, prose_end);
    assert!(!next.backwards);
    assert!(next.max_lines < viewport.max_lines);
    // The provider keeps whole units: the table page repeats the last prose item.
    let physical = worker.document_chained_request(7).unwrap();
    reply(&mut worker, &output, physical, page(&blocks, 5..table.end));
    // Prose and table fill the request's lines: nothing more is read.
    assert!(unsent::take().is_empty());
    let shown = worker.page.as_ref().expect("the joined page is shown");
    assert_eq!(shown.start, 0);
    assert_eq!(shown.end, blocks[table.end].text.source.offset);
    assert!(shown.after);
    assert_eq!(
        shown.document_blocks.len(),
        table.end,
        "every block once: the repeated prose item is dropped"
    );
    assert_eq!(shown.tables.len(), 21);
    assert!(
        worker.shaped.as_ref().unwrap().height() > GEOMETRY.height as f32,
        "the first screen is filled"
    );
}

#[test]
fn a_backward_document_page_cut_after_a_table_is_joined_to_the_prose() {
    let (mut worker, output) = markdown_worker();
    let blocks = blocks();
    let table_start = blocks[6].text.source.offset;
    let mut viewport = worker.page_viewport(table_start + 40, true);
    viewport.source_anchor = blocks[27].text.source.offset;
    admit(&mut worker, 7, &viewport);
    reply(&mut worker, &output, 7, page(&blocks, 6..27));
    let next = chained(&worker, 7);
    assert!(next.backwards);
    assert_eq!(next.source_anchor, table_start);
    let physical = worker.document_chained_request(7).unwrap();
    reply(&mut worker, &output, physical, page(&blocks, 0..6));
    let shown = worker.page.as_ref().expect("the joined page is shown");
    assert_eq!(shown.start, 0);
    assert_eq!(shown.document_blocks.len(), 27);
}

#[test]
fn a_document_page_that_fills_its_request_is_shown_at_once() {
    let (mut worker, output) = markdown_worker();
    let blocks = blocks();
    let mut viewport = worker.page_viewport(0, false);
    viewport.max_lines = 4;
    admit(&mut worker, 7, &viewport);
    reply(&mut worker, &output, 7, page(&blocks, 0..6));
    assert!(unsent::take().is_empty());
    assert_eq!(worker.page.as_ref().unwrap().document_blocks.len(), 6);
}

#[test]
fn document_pages_join_only_when_contiguous_and_of_one_revision() {
    use super::super::chain::document_join as join;
    let blocks = blocks();
    let first = page(&blocks, 0..6);
    let gap = page(&blocks, 7..27);
    assert!(join(&first, &gap).is_none(), "a gap is never bridged");
    let mut changed = page(&blocks, 6..27);
    changed.revision = 2;
    assert!(join(&first, &changed).is_none(), "the file changed");
    assert!(
        join(&first, &page(&blocks, 3..6)).is_none(),
        "nothing past the first page's end"
    );
    let joined = join(&first, &page(&blocks, 4..27)).unwrap();
    assert_eq!(joined.blocks.len(), 27);
    assert_eq!(joined.source.offset, 0);
    assert_eq!(
        joined.source.length, blocks[27].text.source.offset,
        "the joined source runs to the second page's end"
    );
    assert!(joined.has_after && !joined.has_before);
}
