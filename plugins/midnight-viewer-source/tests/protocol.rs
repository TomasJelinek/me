#[allow(dead_code)]
mod support;
use midnight_plugin_sdk::api::{abi, codec, messages::*, viewer::*};
use midnight_viewer_source::midnight_plugin_entry_v1 as entry;
use support::Host;

fn open(host: &mut Host, length: u64) {
    host.submit(
        abi::REQUEST_OPEN,
        &Open {
            reader: 1,
            length: Some(length),
            revision: 3,
            mode: MODE_SOURCE,
            display_name: "test.rs".into(),
        },
    );
    let events = host.finish();
    assert!(
        events.iter().any(|e| e.kind == abi::EVENT_OPENED),
        "{events:?}"
    );
}

#[test]
fn open_short_reads_viewport_styles_search_and_close() {
    let input = b"/* multi\ncomment */\nlet value = 42;\n";
    let mut host = Host::new(input, entry);
    host.short_reads(7);
    open(&mut host, input.len() as u64);
    host.submit(
        abi::REQUEST_VIEWPORT,
        &Viewport {
            source_anchor: 9,
            backwards: false,
            max_bytes: 8192,
            max_lines: 20,
        },
    );
    let events = host.finish();
    let page: TextPage = codec::decode(
        &events
            .iter()
            .find(|e| e.kind == abi::EVENT_TEXT_PAGE)
            .expect("page")
            .payload,
    )
    .unwrap();
    assert!(page.text.starts_with("comment */"));
    assert_eq!(page.spans[0].role, STYLE_COMMENT);
    assert!(page.spans.iter().any(|s| s.role == STYLE_KEYWORD));
    host.submit(
        abi::REQUEST_SEARCH,
        &Search {
            query: "value".into(),
            source_anchor: 0,
            backwards: false,
            case_sensitive: true,
        },
    );
    let events = host.finish();
    let found: SearchMatch = codec::decode(
        &events
            .iter()
            .find(|e| e.kind == abi::EVENT_SEARCH_MATCH)
            .expect("match")
            .payload,
    )
    .unwrap();
    assert_eq!(
        found.source,
        SourceRange {
            offset: 24,
            length: 5
        }
    );
    host.submit_bytes(abi::REQUEST_CLOSE, &[]);
    let events = host.finish();
    assert!(events.iter().any(|e| e.kind == abi::EVENT_COMPLETED));
    assert!(host.reads().iter().all(|r| r.length <= 65536));
}

#[test]
fn cancelled_delayed_reads_and_large_offsets_do_not_apply_stale_pages() {
    let mut host = Host::new(b"let x = 1;", entry);
    open(&mut host, 1_u64 << 35);
    host.base(1_u64 << 34);
    host.submit(
        abi::REQUEST_VIEWPORT,
        &Viewport {
            source_anchor: 1_u64 << 34,
            backwards: false,
            max_bytes: 128,
            max_lines: 20,
        },
    );
    let events = host.finish();
    let page: TextPage = codec::decode(
        &events
            .iter()
            .find(|e| e.kind == abi::EVENT_TEXT_PAGE)
            .unwrap()
            .payload,
    )
    .unwrap();
    assert!(page.source.offset >= (1_u64 << 34));
    let id = host.submit(
        abi::REQUEST_VIEWPORT,
        &Viewport {
            source_anchor: 0,
            backwards: false,
            max_bytes: 128,
            max_lines: 20,
        },
    );
    assert!(host.run_one());
    host.cancel(id);
    let events = host.finish();
    assert_eq!(
        events
            .iter()
            .filter(|e| e.id == id && e.kind == abi::EVENT_CANCELLED)
            .count(),
        1
    );
    assert!(
        !events
            .iter()
            .any(|e| e.id == id && e.kind == abi::EVENT_TEXT_PAGE)
    );
}

#[test]
fn cross_page_search_and_reverse_search_preserve_offsets() {
    let mut input = vec![b'x'; 32765];
    input.extend_from_slice(b"needle tail needle");
    let mut host = Host::new(&input, entry);
    open(&mut host, input.len() as u64);
    for (backwards, anchor, expected) in [(false, 0, 32765), (true, input.len() as u64, 32777)] {
        host.submit(
            abi::REQUEST_SEARCH,
            &Search {
                query: "NEEDLE".into(),
                source_anchor: anchor,
                backwards,
                case_sensitive: false,
            },
        );
        let events = host.finish();
        let found: SearchMatch = codec::decode(
            &events
                .iter()
                .find(|e| e.kind == abi::EVENT_SEARCH_MATCH)
                .unwrap()
                .payload,
        )
        .unwrap();
        assert_eq!(found.source.offset, expected);
    }
}

#[test]
fn dense_tokens_keep_styles_by_shortening_the_page_to_fit_the_wire_budget() {
    let input = "\"\" ".repeat(2730);
    let mut host = Host::new(input.as_bytes(), entry);
    open(&mut host, input.len() as u64);
    host.submit(
        abi::REQUEST_VIEWPORT,
        &Viewport {
            source_anchor: 0,
            backwards: false,
            max_bytes: 8192,
            max_lines: 20,
        },
    );
    let events = host.finish();
    let page: TextPage = codec::decode(
        &events
            .iter()
            .find(|e| e.kind == abi::EVENT_TEXT_PAGE)
            .expect("bounded styled page")
            .payload,
    )
    .unwrap();
    assert!(input.starts_with(&page.text));
    assert!(!page.text.is_empty());
    assert!(page.has_after);
    assert!(page.partial_line);
    assert_eq!(page.source.offset, 0);
    assert_eq!(page.source.length, page.text.len() as u64);
    assert_eq!(page.spans[0].role, STYLE_STRING);
    assert_eq!(
        page.spans.last().unwrap().end as usize,
        page.text.trim_end().len()
    );
    page.validate().unwrap();
}

#[test]
fn backward_dense_utf16_output_keeps_the_requested_end_and_styles() {
    for big_endian in [false, true] {
        let text = "\"\" ".repeat(2730);
        let mut data = if big_endian {
            vec![0xfe, 0xff]
        } else {
            vec![0xff, 0xfe]
        };
        data.extend(text.encode_utf16().flat_map(|u| {
            if big_endian {
                u.to_be_bytes()
            } else {
                u.to_le_bytes()
            }
        }));
        let mut host = Host::new(&data, entry);
        open(&mut host, data.len() as u64);
        let id = host.submit(
            abi::REQUEST_VIEWPORT,
            &Viewport {
                source_anchor: data.len() as u64,
                backwards: true,
                max_bytes: 8192,
                max_lines: 20,
            },
        );
        let events = host.finish();
        let page: TextPage = codec::decode(
            &events
                .iter()
                .find(|e| e.id == id && e.kind == abi::EVENT_TEXT_PAGE)
                .expect("styled suffix")
                .payload,
        )
        .unwrap();
        assert!(!page.spans.is_empty());
        assert!(text.ends_with(&page.text));
        assert!(page.has_before);
        assert!(!page.has_after);
        assert_eq!(page.source.end().unwrap(), data.len() as u64);
        assert_eq!(page.anchors[0].source_offset, page.source.offset);
        assert!(page.anchors.iter().all(|a| a.source_offset % 2 == 0));
        page.validate().unwrap();
    }
}

fn viewport_bytes() -> Vec<u8> {
    codec::encode(&Viewport {
        source_anchor: 0,
        backwards: false,
        max_bytes: 8192,
        max_lines: 20,
    })
    .unwrap()
}

fn terminal(events: &[support::Event], request: u64) -> u32 {
    events
        .iter()
        .find(|e| {
            e.id == request
                && [
                    abi::EVENT_COMPLETED,
                    abi::EVENT_FAILED,
                    abi::EVENT_CANCELLED,
                ]
                .contains(&e.kind)
        })
        .unwrap_or_else(|| panic!("request {request} has no terminal event: {events:?}"))
        .kind
}

#[test]
fn requests_of_a_stale_generation_are_rejected_after_reopen() {
    let input = b"fn main() {}\n";
    let mut host = Host::new(input, entry);
    open(&mut host, input.len() as u64);
    host.submit_bytes(abi::REQUEST_CLOSE, &[]);
    host.finish();
    let reopen = codec::encode(&Open {
        reader: 1,
        length: Some(input.len() as u64),
        revision: 4,
        mode: MODE_SOURCE,
        display_name: "test.rs".into(),
    })
    .unwrap();
    host.submit_generation(abi::REQUEST_OPEN, &reopen, 3);
    assert!(host.finish().iter().any(|e| e.kind == abi::EVENT_OPENED));
    let stale = host.submit_generation(abi::REQUEST_VIEWPORT, &viewport_bytes(), 2);
    let events = host.finish();
    assert_eq!(terminal(&events, stale), abi::EVENT_FAILED, "{events:?}");
    assert!(events.iter().all(|e| e.kind != abi::EVENT_TEXT_PAGE));
    // A stale Close leaves the live generation open.
    host.submit_generation(abi::REQUEST_CLOSE, &[], 2);
    host.finish();
    let live = host.submit_generation(abi::REQUEST_VIEWPORT, &viewport_bytes(), 3);
    let events = host.finish();
    let page: TextPage = codec::decode(
        &events
            .iter()
            .find(|e| e.id == live && e.kind == abi::EVENT_TEXT_PAGE)
            .expect("live generation page")
            .payload,
    )
    .unwrap();
    assert_eq!(page.revision, 4);
    // The live generation's Close closes it.
    host.submit_generation(abi::REQUEST_CLOSE, &[], 3);
    host.finish();
    let closed = host.submit_generation(abi::REQUEST_VIEWPORT, &viewport_bytes(), 3);
    let events = host.finish();
    assert_eq!(terminal(&events, closed), abi::EVENT_FAILED, "{events:?}");
}

/// The nearest match before `anchor`, from a host that either states the
/// length (bounded backward windows) or does not (a linear scan from the BOM).
fn find_previous(input: &[u8], known: bool, query: &str, anchor: u64, sensitive: bool) -> String {
    let mut host = Host::new(input, entry);
    host.submit(
        abi::REQUEST_OPEN,
        &Open {
            reader: 1,
            length: known.then_some(input.len() as u64),
            revision: 3,
            mode: MODE_SOURCE,
            display_name: "mixed.txt".into(),
        },
    );
    assert!(host.finish().iter().any(|e| e.kind == abi::EVENT_OPENED));
    let id = host.submit(
        abi::REQUEST_SEARCH,
        &Search {
            query: query.into(),
            source_anchor: anchor,
            backwards: true,
            case_sensitive: sensitive,
        },
    );
    let events = host.finish();
    assert!(
        events.iter().all(|e| e.kind != abi::EVENT_FAILED),
        "{events:?}"
    );
    events
        .iter()
        .find(|e| e.id == id && e.kind == abi::EVENT_SEARCH_MATCH)
        .map(|e| {
            let found: SearchMatch = codec::decode(&e.payload).unwrap();
            format!("{}+{}", found.source.offset, found.source.length)
        })
        .unwrap_or_default()
}

#[test]
fn backward_windows_find_the_same_match_as_a_scan_from_the_start() {
    // Multi-byte and four-byte scalars, CRLF, controls, invalid UTF-8 and a
    // capital whose lowercase is two scalars, across several 16 KiB windows.
    let mut unit = Vec::new();
    for index in 0..9000 {
        match index % 9 {
            0 => unit.extend_from_slice("needle ".as_bytes()),
            1 => unit.extend_from_slice("NÉÉDLE\r\n".as_bytes()),
            2 => unit.extend_from_slice("x😀x needle\x01".as_bytes()),
            3 => unit.extend_from_slice(b"ne\xffedle \xe2\x82"),
            4 => unit.extend_from_slice("İstanbul\r\nneedle".as_bytes()),
            _ => unit.extend_from_slice(format!("filler {index} ").as_bytes()),
        }
    }
    let utf8 = unit;
    let text = String::from_utf8_lossy(&utf8).into_owned();
    let mut utf16 = vec![0xff, 0xfe];
    for code in text.encode_utf16() {
        utf16.extend_from_slice(&code.to_le_bytes());
    }
    let queries = [
        ("needle", true),
        ("néédle", false),
        ("le\nne", true),
        ("😀x", true),
        ("i̇stanbul", false),
    ];
    let mut found = 0;
    for input in [&utf8, &utf16] {
        let length = input.len() as u64;
        let anchors = (0..24).map(|step| length * step / 23).chain([
            length - 1,
            16 * 1024,
            16 * 1024 + 1,
            length - 16 * 1024 + 3,
        ]);
        for anchor in anchors {
            for (query, sensitive) in queries {
                let windowed = find_previous(input, true, query, anchor, sensitive);
                assert_eq!(
                    windowed,
                    find_previous(input, false, query, anchor, sensitive),
                    "query {query:?} before {anchor} of {length}"
                );
                found += usize::from(!windowed.is_empty());
            }
        }
    }
    assert!(found > 200, "only {found} searches found a match");
}

#[test]
fn backward_search_finds_a_match_whose_last_scalar_ends_at_the_anchor() {
    // Each match's last scalar ends exactly at the anchor but is decided only by the
    // bytes after it: an invalid UTF-8 lead byte, a lone CR and an unpaired UTF-16
    // high surrogate. A scan from the start finds each match.
    let mut utf16 = vec![0xff, 0xfe];
    for word in [u16::from(b'a'), 0xd800, u16::from(b'b')] {
        utf16.extend_from_slice(&word.to_le_bytes());
    }
    let cases: [(&[u8], &str, u64, &str); 3] = [
        (b"ab\xe4cd", "b\u{fffd}", 3, "1+2"),
        (b"abc\rdef", "c\n", 4, "2+2"),
        (&utf16, "a\u{fffd}", 6, "2+4"),
    ];
    for (input, query, anchor, expected) in cases {
        for known in [true, false] {
            assert_eq!(
                find_previous(input, known, query, anchor, true),
                expected,
                "{query:?} before {anchor}, known length {known}"
            );
        }
    }
}
