//! Large or deep Markdown keeps its formatting: a list with tens of thousands of
//! parser events, quotes nested past the shown depth, a table wider than the API's
//! columns, and lists longer than one read, reached by a jump into their middle.
#[allow(dead_code)]
mod support;

use midnight_plugin_sdk::api::{abi, codec, codec::Model, document::*, messages::*, viewer::*};
use midnight_viewer_markdown::{
    decode::{Encoding, decode},
    markdown::{render, render_window},
    midnight_plugin_entry_v1 as entry,
};
use support::Host;

fn page(input: &str) -> DocumentPage {
    let decoded = decode(
        input.as_bytes(),
        0,
        Encoding::Utf8,
        true,
        65536,
        usize::MAX,
        || false,
    )
    .unwrap();
    let page = render(&decoded, 1, true, || false).unwrap();
    page.validate().unwrap();
    page
}

fn assert_no_markers(page: &DocumentPage, at: u64) {
    assert!(!page.blocks.is_empty(), "page at {at} is empty");
    for block in &page.blocks {
        let text = &block.text.text;
        assert!(
            !text.contains('`') && !text.contains("**") && !text.starts_with("- "),
            "page at {at} shows Markdown source: {:?}",
            &text[..text.len().min(60)]
        );
    }
    assert!(
        page.blocks
            .iter()
            .any(|block| block.text.spans.iter().any(|span| span.role == STYLE_CODE)),
        "page at {at} has no code span"
    );
}

#[test]
fn a_list_of_many_parser_events_keeps_its_formatting() {
    // 13 parser events an item: about 20,800 in one read, past the 16,384 a unit
    // could have before it was shown as source.
    let input: String = (0..1600)
        .map(|index| format!("- `run_started` {index} *a* **b** `c`\n"))
        .collect();
    assert!(input.len() < 65536);
    let decoded = decode(
        input.as_bytes(),
        0,
        Encoding::Utf8,
        true,
        65536,
        usize::MAX,
        || false,
    )
    .unwrap();
    // A page from deep inside the list: the whole unit was built as Markdown.
    let at = input.find("- `run_started` 1234 ").unwrap() as u64;
    let page = render_window(&decoded, 1, true, at, 8192, usize::MAX, || false).unwrap();
    page.validate().unwrap();
    assert!(
        page.blocks
            .iter()
            .all(|block| block.kind == BLOCK_LIST_ITEM)
    );
    for (index, block) in page.blocks.iter().enumerate() {
        assert_eq!(
            block.text.text,
            format!("run_started {} a b c", 1234 + index)
        );
    }
    assert_no_markers(&page, at);
}

#[test]
fn quotes_nested_past_the_shown_depth_keep_their_text() {
    let page = page(&format!("{}deep **bold**\n\nAfter\n", "> ".repeat(200)));
    let blocks: Vec<_> = page
        .blocks
        .iter()
        .map(|block| (block.kind, block.depth, block.text.text.as_str()))
        .collect();
    assert_eq!(
        blocks,
        [
            (BLOCK_QUOTE, 16, "deep bold"),
            (BLOCK_PARAGRAPH, 0, "After")
        ]
    );
    let page = self::page(&format!("{}item\n", "- ".repeat(100)));
    assert_eq!(page.blocks.last().unwrap().text.text, "item");
    assert_eq!(page.blocks.last().unwrap().depth, 16);
}

#[test]
fn a_table_wider_than_the_api_shows_tab_separated_rows() {
    let row = |cell: &str| {
        (0..65)
            .map(|column| format!(" {cell}{column} "))
            .collect::<Vec<_>>()
            .join("|")
    };
    let delimiter = vec![" --- "; 65].join("|");
    let input = format!("|{}|\n|{delimiter}|\n|{}|\n", row("h"), row("`v`"));
    let page = page(&input);
    assert_eq!(page.blocks.len(), 2);
    assert!(page.blocks.iter().all(|block| block.table.is_none()));
    let header = &page.blocks[0].text;
    assert!(
        header.text.starts_with("h0\th1\t"),
        "{}",
        &header.text[..20]
    );
    assert!(header.spans.iter().all(|span| span.flags & 1 != 0));
    let body = &page.blocks[1].text;
    assert!(body.text.starts_with("v0\tv1\t"));
    assert_eq!(body.text.matches('\t').count(), 64);
    assert!(body.spans.iter().any(|span| span.role == STYLE_CODE));
}

fn open(input: &str) -> Host {
    let mut host = Host::new(input.as_bytes(), entry);
    host.submit(
        abi::REQUEST_OPEN,
        &Open {
            reader: 1,
            revision: 3,
            length: Some(input.len() as u64),
            mode: MODE_DOCUMENT,
            display_name: "list.md".into(),
        },
    );
    assert!(host.finish().iter().any(|e| e.kind == abi::EVENT_OPENED));
    host
}

fn viewport(host: &mut Host, anchor: u64) -> DocumentPage {
    let request = host.submit(
        abi::REQUEST_VIEWPORT,
        &Viewport {
            source_anchor: anchor,
            backwards: false,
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

#[test]
fn a_jump_into_a_list_longer_than_a_read_shows_markdown() {
    // One top-level list of about 600 KB: its items are its only boundaries.
    let input: String = (0..16000)
        .map(|index| format!("- `run_started` event {index} with **bold** text\n"))
        .collect();
    assert!(input.len() > 9 * 65536);
    let mut host = open(&input);
    for at in [input.len() as u64 / 2, input.len() as u64 - 100, 300_000] {
        let page = viewport(&mut host, at);
        assert_no_markers(&page, at);
        assert!(
            page.blocks
                .iter()
                .all(|block| block.kind == BLOCK_LIST_ITEM)
        );
    }
}

#[test]
fn a_jump_into_a_long_ordered_list_keeps_the_item_numbers() {
    let input: String = (1..=16000)
        .map(|number| format!("{number}. `run_started` for run {number}\n"))
        .collect();
    let mut host = open(&input);
    let at = input.len() as u64 * 3 / 4;
    let page = viewport(&mut host, at);
    assert_no_markers(&page, at);
    for block in &page.blocks {
        let (number, rest) = block.text.text.split_once(". ").unwrap();
        assert_eq!(rest, format!("run_started for run {number}"));
    }
}

#[test]
fn a_lazily_numbered_list_is_never_renumbered() {
    // Every item is `1.`, and items are numbered from the list's start, so a
    // page parsed from an item inside the list would count from 1 again. Such a
    // list proves no boundary inside it: once a page is more than 32 KiB past
    // the list's start and outside the first read, it shows source text.
    let input: String = (0..3000)
        .map(|index| format!("1. `run_started` for item {index}\n"))
        .collect();
    assert!(input.len() > 65536);
    let check = |page: &DocumentPage, at: u64| {
        let mut numbered = 0;
        for block in &page.blocks {
            if block.text.text.contains('`') {
                continue;
            }
            let (number, rest) = block.text.text.split_once(". ").unwrap();
            let index: usize = rest
                .strip_prefix("run_started for item ")
                .unwrap()
                .parse()
                .unwrap();
            assert_eq!(number, (index + 1).to_string(), "page at {at}");
            numbered += 1;
        }
        numbered
    };
    let mut host = open(&input);
    let mut anchor = 0;
    let mut numbered = 0;
    loop {
        let page = viewport(&mut host, anchor);
        numbered += check(&page, anchor);
        if !page.has_after {
            break;
        }
        anchor = page.source.end().unwrap();
    }
    assert!(numbered > 1000, "{numbered} numbered items");
    // A jump to the end parses from the latest checkpoint before it.
    let mut host = open(&input);
    let first = viewport(&mut host, 0);
    assert!(check(&first, 0) > 0);
    let end = input.len() as u64 - 40;
    check(&viewport(&mut host, end), end);
}
