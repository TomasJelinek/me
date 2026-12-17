//! Whole-file search cost, block separation and cancellation.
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
            display_name: "search.md".into(),
        },
    );
    assert!(host.finish().iter().any(|e| e.kind == abi::EVENT_OPENED));
    host
}

fn search(host: &mut Host, query: &str, anchor: u64, backwards: bool) -> Option<SearchMatch> {
    let request = host.submit(
        abi::REQUEST_SEARCH,
        &Search {
            query: query.into(),
            source_anchor: anchor,
            backwards,
            case_sensitive: true,
        },
    );
    let events = host.finish();
    assert!(
        events.iter().all(|e| e.kind != abi::EVENT_FAILED),
        "{events:?}"
    );
    events
        .iter()
        .find(|e| e.id == request && e.kind == abi::EVENT_SEARCH_MATCH)
        .map(|e| codec::decode(&e.payload).unwrap())
}

/// About 1 MB of ordinary Markdown sections.
fn document() -> String {
    use std::fmt::Write;

    let words = "words ".repeat(45);
    let mut input = String::with_capacity(3000 * (words.len() + 55));
    for index in 0..3000 {
        write!(
            input,
            "## Part {index}\n\nSome **styled** prose with `code` {words}\n\n"
        )
        .unwrap();
    }
    input
}

#[test]
fn a_no_match_search_reads_each_byte_about_once_and_polls_sparsely() {
    let input = document();
    let mut host = open(&input);
    let reads = host.reads().len();
    let polls = host.polls();
    assert_eq!(search(&mut host, "absent needle", 0, false), None);
    let bytes: u64 = host.reads()[reads..]
        .iter()
        .map(|read| u64::from(read.length))
        .sum();
    let length = input.len() as u64;
    assert!(
        bytes <= length + length / 4,
        "search requested {bytes} bytes for {length}"
    );
    let polls = host.polls() - polls;
    assert!(
        polls <= input.len() / 256,
        "{polls} host cancellation polls for {length} bytes"
    );
    // Backward search scans from the beginning with the same amplification.
    let reads = host.reads().len();
    assert_eq!(search(&mut host, "absent needle", length, true), None);
    let bytes: u64 = host.reads()[reads..]
        .iter()
        .map(|read| u64::from(read.length))
        .sum();
    assert!(bytes <= length + length / 4);
}

#[test]
fn matches_are_found_across_reads_in_both_directions() {
    let mut input = document();
    let first = input.len();
    input.push_str("A paragraph with the needle inside.\n\n");
    input.extend_from_within(..first);
    let second = input.len();
    input.push_str("Another needle here.\n");
    let mut host = open(&input);
    let found = search(&mut host, "needle", 0, false).unwrap();
    assert_eq!(found.source.offset, (first + 21) as u64);
    let found = search(&mut host, "needle", found.source.offset + 1, false).unwrap();
    assert_eq!(found.source.offset, (second + 8) as u64);
    let found = search(&mut host, "needle", input.len() as u64, true).unwrap();
    assert_eq!(found.source.offset, (second + 8) as u64);
    let found = search(&mut host, "needle", (second + 8) as u64, true).unwrap();
    assert_eq!(found.source.offset, (first + 21) as u64);
}

#[test]
fn a_match_never_joins_two_paragraphs_even_across_reads() {
    // An 8 KiB paragraph filled a whole former search page; a 58 KB one ends
    // at the last proven boundary of the first 64 KiB read, so the next one
    // starts the next read.
    for first in ["x".repeat(8187), "x ".repeat(29_000)] {
        let input = format!(
            "{first}foo\n\nbar {}\n\nshort foo\n\nbar\n",
            "y ".repeat(20_000)
        );
        let mut host = open(&input);
        assert_eq!(search(&mut host, "foobar", 0, false), None);
        assert_eq!(search(&mut host, "foo bar", 0, false), None);
        let joined = search(&mut host, "foo\nbar", 0, false).unwrap();
        assert_eq!(joined.source.offset, first.len() as u64);
    }
}

#[test]
fn a_long_multiline_code_span_keeps_exact_interior_positions() {
    let code = "code line\n".repeat(1000);
    let input = format!("Intro\n\n`{code}` after\n\nneedle here\n");
    let mut host = open(&input);
    let found = search(&mut host, "needle", 0, false).unwrap();
    assert_eq!(found.source.offset, input.find("needle").unwrap() as u64);
    // A viewport inside the oversized code span shows a bounded fragment and
    // advances instead of returning an empty page at the same anchor.
    let anchor = 8 + 5000;
    let request = host.submit(
        abi::REQUEST_VIEWPORT,
        &Viewport {
            source_anchor: anchor,
            backwards: false,
            max_bytes: 8192,
            max_lines: 60,
        },
    );
    let events = host.finish();
    let page: DocumentPage = codec::decode(
        &events
            .iter()
            .find(|e| e.id == request && e.kind == abi::EVENT_DOCUMENT_PAGE)
            .unwrap()
            .payload,
    )
    .unwrap();
    assert!(page.blocks.iter().any(|b| !b.text.text.is_empty()));
    assert!(page.source.end().unwrap() > anchor);
    let text = &page.blocks[0].text;
    assert!(text.text.starts_with("code line code line"));
    assert!(text.anchors.len() > text.text.len() / 2, "interior anchors");
}

#[test]
#[ignore = "manual timing: cargo test --test search_scan -- --ignored --nocapture"]
fn search_throughput() {
    let input = document().repeat(4);
    let mut host = open(&input);
    let started = std::time::Instant::now();
    assert_eq!(search(&mut host, "absent needle", 0, false), None);
    let elapsed = started.elapsed();
    let bytes: u64 = host.reads().iter().map(|read| u64::from(read.length)).sum();
    println!(
        "markdown_search length={} requested_bytes={bytes} host_polls={} elapsed_ms={} mb_per_s={:.2}",
        input.len(),
        host.polls(),
        elapsed.as_millis(),
        input.len() as f64 / 1e6 / elapsed.as_secs_f64()
    );
}

#[test]
fn host_side_cancellation_stops_a_running_search() {
    let input = document();
    let mut host = open(&input);
    let request = host.submit(
        abi::REQUEST_SEARCH,
        &Search {
            query: "absent needle".into(),
            source_anchor: 0,
            backwards: false,
            case_sensitive: true,
        },
    );
    host.run_steps(6);
    let reads = host.reads().len();
    assert!(reads >= 3, "the scan is running");
    host.cancel_in_host(request);
    let events = host.finish();
    assert!(
        events
            .iter()
            .all(|e| e.id != request || e.kind != abi::EVENT_COMPLETED),
        "a cancelled search does not complete normally"
    );
    assert!(
        host.reads().len() - reads <= 1,
        "the scan stops within one more read"
    );
}

fn absent_search(host: &mut Host) -> u64 {
    host.submit(
        abi::REQUEST_SEARCH,
        &Search {
            query: "absent needle".into(),
            source_anchor: 0,
            backwards: false,
            case_sensitive: true,
        },
    )
}

#[test]
fn running_searches_keep_their_work_slot_and_leave_one_to_viewports() {
    let input = document();
    let mut host = open(&input);
    // Three searches each hold a slot for their whole scan, across reads.
    let searches: Vec<u64> = (0..3)
        .map(|_| {
            let request = absent_search(&mut host);
            let events = host.run_steps(1);
            assert!(
                events.iter().all(|e| e.kind != abi::EVENT_FAILED),
                "{events:?}"
            );
            request
        })
        .collect();
    // A fourth search finds no free search slot ...
    let refused = absent_search(&mut host);
    let events = host.run_steps(1);
    assert!(
        events
            .iter()
            .any(|e| e.id == refused && e.kind == abi::EVENT_FAILED),
        "{events:?}"
    );
    // ... but viewports still run beside them, and every step of the running
    // searches continues: none fails between its reads.
    let viewport = host.submit(
        abi::REQUEST_VIEWPORT,
        &Viewport {
            source_anchor: 0,
            backwards: false,
            max_bytes: 8192,
            max_lines: 20,
        },
    );
    let events = host.finish();
    assert!(
        events
            .iter()
            .any(|e| e.id == viewport && e.kind == abi::EVENT_DOCUMENT_PAGE),
        "{events:?}"
    );
    for search in searches {
        assert!(
            events
                .iter()
                .any(|e| e.id == search && e.kind == abi::EVENT_COMPLETED),
            "search {search} completes"
        );
        assert!(
            events
                .iter()
                .all(|e| e.id != search || e.kind != abi::EVENT_FAILED),
            "{events:?}"
        );
    }
}

#[test]
fn host_cancellation_frees_one_search_slot_before_the_cancel_call() {
    let mut host = open("# Heading\n\nSome text.\n");
    let reads = host.reads().len();
    let queue = |host: &mut Host| {
        let id = absent_search(host);
        assert!(host.run_one());
        id
    };
    // Fill the search budget while leaving the reads unanswered. The host
    // sees cancellation before its dispatcher calls the SDK's cancel.
    let [old, second, third]: [u64; 3] = std::array::from_fn(|_| queue(&mut host));
    assert_eq!(host.reads().len(), reads + 3);
    host.cancel_in_host(old);
    let replacement = queue(&mut host);
    let excess = queue(&mut host);
    assert_eq!(host.reads().len(), reads + 4);

    let events = host.finish();
    let has = |id, kind| events.iter().any(|e| e.id == id && e.kind == kind);
    assert!(has(old, abi::EVENT_CANCELLED));
    assert!(!has(old, abi::EVENT_COMPLETED));
    for id in [second, third, replacement] {
        assert!(has(id, abi::EVENT_COMPLETED), "{events:?}");
    }
    let failure = events
        .iter()
        .find(|e| e.id == excess && e.kind == abi::EVENT_FAILED)
        .expect("one slot must remain reserved for viewports");
    assert_eq!(
        codec::decode::<Failure>(&failure.payload).unwrap().code,
        abi::QUEUE_FULL
    );
}

#[test]
fn superseded_searches_waiting_for_reads_do_not_exhaust_work_slots() {
    let input = document();
    let mut host = open(&input);
    // Each search is admitted and cancelled while its read is still queued,
    // as when the user retypes the query faster than slow storage answers.
    for _ in 0..6 {
        let request = absent_search(&mut host);
        let events = host.run_steps(1);
        assert!(
            events.iter().all(|e| e.kind != abi::EVENT_FAILED),
            "{events:?}"
        );
        host.cancel(request);
    }
    let found = search(&mut host, "Part 2999", 0, false).expect("the latest search runs");
    assert_eq!(
        &input[found.source.offset as usize..][..found.source.length as usize],
        "Part 2999"
    );
}

/// Visit the document with viewports every 16 KiB, as reading it does: the
/// session then holds checkpoints across it.
fn read_through(host: &mut Host, length: u64) {
    for anchor in (0..length).step_by(16 * 1024) {
        host.submit(
            abi::REQUEST_VIEWPORT,
            &Viewport {
                source_anchor: anchor,
                backwards: false,
                max_bytes: 8192,
                max_lines: 60,
            },
        );
        host.finish();
    }
}

#[test]
fn find_previous_from_checkpoints_matches_a_scan_from_the_start() {
    let section = document();
    let mut input = String::with_capacity(section.len());
    for index in 0..40 {
        input.push_str(&section[..20_000 + index * 37]);
        input.push_str(&format!("Text with a **nee**dle {index} and `needle`.\n\n"));
        if index % 7 == 0 {
            input.push_str(
                "```\nneedle in a fence\n```\n\n| a | needle |\n|---|---|\n| b | c |\n\n",
            );
        }
    }
    let length = input.len() as u64;
    let mut read = open(&input);
    read_through(&mut read, length);
    let mut fresh = open(&input);
    let mut found = 0;
    for anchor in (0..=length).step_by(9_973).chain([length]) {
        let near = search(&mut read, "needle", anchor, true);
        let reference = search(&mut fresh, "needle", anchor, true);
        let insensitive = |host: &mut Host| {
            let request = host.submit(
                abi::REQUEST_SEARCH,
                &Search {
                    query: "NEEDLE".into(),
                    source_anchor: anchor,
                    backwards: true,
                    case_sensitive: false,
                },
            );
            let events = host.finish();
            events
                .iter()
                .find(|e| e.id == request && e.kind == abi::EVENT_SEARCH_MATCH)
                .map(|e| codec::decode::<SearchMatch>(&e.payload).unwrap())
        };
        found += usize::from(near.is_some());
        assert_eq!(
            near.map(|found| found.source),
            reference.map(|found| found.source),
            "before {anchor}"
        );
        assert_eq!(
            insensitive(&mut read).map(|found| found.source),
            insensitive(&mut fresh).map(|found| found.source),
            "before {anchor}"
        );
    }
    assert!(found > 50, "{found} searches found a match");
}

#[test]
fn find_previous_near_a_match_reads_about_one_window() {
    let mut input = document();
    let target = input.len();
    input.push_str("The needle is here.\n\n");
    input.extend_from_within(..target);
    let length = input.len() as u64;
    let mut host = open(&input);
    read_through(&mut host, length);
    let anchor = (target + 30_000) as u64;
    let reads = host.reads().len();
    let found = search(&mut host, "needle", anchor, true).unwrap();
    assert_eq!(found.source.offset, (target + 4) as u64);
    let bytes: u64 = host.reads()[reads..]
        .iter()
        .map(|read| u64::from(read.length))
        .sum();
    assert!(
        bytes <= 3 * 64 * 1024,
        "requested {bytes} bytes of {length} for a match 30 KB back"
    );
}
