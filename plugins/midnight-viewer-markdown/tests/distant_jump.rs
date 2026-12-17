//! A jump far into a document (Find, Ctrl+End, the scrollbar) renders Markdown, not
//! its source text: the viewport first catches up its checkpoints, and a found match
//! leaves the boundaries its search proved.
#[allow(dead_code)]
mod support;

use midnight_plugin_sdk::api::{abi, codec, document::*, messages::*, viewer::*};
use midnight_viewer_markdown::midnight_plugin_entry_v1 as entry;
use support::Host;

fn open(input: &str) -> Host {
    let mut host = Host::new(input.as_bytes(), entry);
    host.submit(
        abi::REQUEST_OPEN,
        &Open {
            reader: 1,
            revision: 3,
            length: Some(input.len() as u64),
            mode: MODE_DOCUMENT,
            display_name: "events.md".into(),
        },
    );
    assert!(host.finish().iter().any(|e| e.kind == abi::EVENT_OPENED));
    host
}

fn page(host: &mut Host, anchor: u64, backwards: bool) -> DocumentPage {
    let request = host.submit(
        abi::REQUEST_VIEWPORT,
        &Viewport {
            source_anchor: anchor,
            backwards,
            max_bytes: 16384,
            max_lines: 80,
        },
    );
    let events = host.finish();
    codec::decode(
        &events
            .iter()
            .find(|e| e.id == request && e.kind == abi::EVENT_DOCUMENT_PAGE)
            .unwrap_or_else(|| panic!("document missing: {events:?}"))
            .payload,
    )
    .unwrap()
}

/// About 1.3 MB of sections with code spans, emphasis and lists.
fn events() -> String {
    (0..12000)
        .map(|index| {
            format!(
                "## Event {index}\n\nThe `run_started` event of run {index} has **bold** text and a list:\n\n- `run_finished` follows\n\n"
            )
        })
        .collect()
}

fn assert_markdown(page: &DocumentPage, at: u64) {
    assert!(!page.blocks.is_empty(), "page at {at} is empty");
    for block in &page.blocks {
        let text = &block.text.text;
        assert!(
            !text.contains('`') && !text.contains("**") && !text.contains("## "),
            "page at {at} shows Markdown source: {:?}",
            &text[..text.len().min(60)]
        );
    }
    assert!(
        page.blocks
            .iter()
            .any(|block| { block.text.spans.iter().any(|span| span.role == STYLE_CODE) })
    );
}

#[test]
fn a_jump_to_the_end_or_the_middle_renders_markdown() {
    let input = events();
    assert!(input.len() as u64 > 1024 * 1024);
    let mut host = open(&input);
    // Ctrl+End: a backward page from the end of the file.
    let end = input.len() as u64;
    assert_markdown(&page(&mut host, end, true), end);
    // A scrollbar jump into the middle, and back towards the start.
    for at in [input.len() as u64 / 2, input.len() as u64 / 5] {
        let anchor = input[at as usize..].find("## Event").unwrap() as u64 + at;
        assert_markdown(&page(&mut host, anchor, false), anchor);
    }
    // Every read is bounded; the catch-up read the file about once.
    let reads = host.reads();
    assert!(reads.iter().all(|read| read.length <= 65536));
    let total: u64 = reads.iter().map(|read| u64::from(read.length)).sum();
    assert!(total < 2 * input.len() as u64, "{total} bytes read");
}

#[test]
fn a_found_match_far_away_renders_markdown() {
    let input = events();
    let mut host = open(&input);
    let request = host.submit(
        abi::REQUEST_SEARCH,
        &Search {
            query: "run 5000 has".into(),
            source_anchor: 0,
            backwards: false,
            case_sensitive: true,
        },
    );
    let events = host.finish();
    let found: SearchMatch = codec::decode(
        &events
            .iter()
            .find(|e| e.id == request && e.kind == abi::EVENT_SEARCH_MATCH)
            .expect("match")
            .payload,
    )
    .unwrap();
    let before = host.reads().len();
    let page = page(&mut host, found.source.offset, false);
    assert_markdown(&page, found.source.offset);
    // The search left its boundaries: the viewport needs one read, not a catch-up.
    assert_eq!(host.reads().len() - before, 1);
}

#[test]
fn a_jump_beyond_the_catch_up_distance_or_a_dead_end_shows_source_text() {
    // A single block quote longer than a read proves no boundary inside it (a long
    // list does: tests/large_units.rs).
    let mut input = String::from("# Log\n\n");
    for index in 0..60000 {
        input.push_str(&format!("> - `run_started` {index}\n"));
    }
    let mut host = open(&input);
    let far = input.len() as u64 - 100;
    let page = page(&mut host, far, false);
    assert!(
        page.blocks
            .iter()
            .any(|block| block.text.text.contains('`'))
    );
    let reads = host.reads().len();
    // The dead end is not read again by the next jump.
    let again = self::page(&mut host, far - 5000, false);
    assert!(
        again
            .blocks
            .iter()
            .any(|block| block.text.text.contains('`'))
    );
    assert_eq!(host.reads().len() - reads, 1);
}
