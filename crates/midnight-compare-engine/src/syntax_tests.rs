use super::*;
use crate::{Frame, Input, Output, Service, Session};
use midnight_core::{FileCompareLaunch, FileCompareSource, ViewerAppearance, ViewerGeometry};
use std::{path::PathBuf, sync::mpsc};

fn span(start: u32, end: u32, role: u16) -> viewer::Span {
    viewer::Span {
        start,
        end,
        role,
        flags: 0,
    }
}

fn role(start: u16, end: u16, role: u16) -> RoleSpan {
    RoleSpan { start, end, role }
}

const KEYWORD: u16 = viewer::STYLE_KEYWORD;
const COMMENT: u16 = viewer::STYLE_COMMENT;

#[test]
fn crlf_lines_take_the_spans_of_the_plugins_lf_lines() {
    let syntax = map_lines(
        "fn a\r\nlet b\r\nlast",
        "fn a\nlet b\nlast",
        &[
            span(0, 2, KEYWORD),
            span(5, 8, KEYWORD),
            span(11, 15, COMMENT),
        ],
    );
    assert_eq!(syntax.line(0), [role(0, 2, KEYWORD)]);
    assert_eq!(syntax.line(1), [role(0, 3, KEYWORD)]);
    // The last line has no line break.
    assert_eq!(syntax.line(2), [role(0, 4, COMMENT)]);
    assert_eq!(syntax.line(3), []);
}

#[test]
fn a_span_over_several_lines_colours_each_of_them() {
    let text = "/* a\nb */ fn\n";
    let syntax = map_lines(text, text, &[span(0, 9, COMMENT), span(10, 12, KEYWORD)]);
    assert_eq!(syntax.line(0), [role(0, 4, COMMENT)]);
    assert_eq!(syntax.line(1), [role(0, 4, COMMENT), role(5, 7, KEYWORD)]);
}

#[test]
fn a_token_split_by_a_page_boundary_is_one_span() {
    let syntax = map_lines(
        "let x\n",
        "let x\n",
        &[
            span(0, 2, KEYWORD),
            span(2, 3, KEYWORD),
            span(3, 4, COMMENT),
        ],
    );
    assert_eq!(syntax.line(0), [role(0, 3, KEYWORD), role(3, 4, COMMENT)]);
}

#[test]
fn lines_the_plugin_shows_otherwise_stay_plain_and_later_lines_keep_their_place() {
    // A lone CR is a line break to the plugin; the comparison shows it as ␍.
    let syntax = map_lines("x\ry\nfn z\n", "x\ny\nfn z\n", &[span(4, 6, KEYWORD)]);
    assert_eq!(syntax.line(0), []);
    assert_eq!(syntax.line(1), [role(0, 2, KEYWORD)]);
    // Both show a vertical tab as ␋; only the comparison escapes a bidi control.
    let syntax = map_lines(
        "a\u{0b}fn\n\u{202e}fn\nfn\n",
        "a\u{240b}fn\n\u{fffd}fn\nfn\n",
        &[
            span(4, 6, KEYWORD),
            span(10, 12, KEYWORD),
            span(13, 15, KEYWORD),
        ],
    );
    assert_eq!(syntax.line(0), [role(4, 6, KEYWORD)]);
    assert_eq!(syntax.line(1), []);
    assert_eq!(syntax.line(2), [role(0, 2, KEYWORD)]);
}

#[test]
fn plain_overlapping_and_excess_spans_are_left_out() {
    let syntax = map_lines(
        "fn x\n",
        "fn x\n",
        &[
            span(0, 2, viewer::STYLE_PLAIN),
            span(0, 2, KEYWORD),
            span(1, 4, COMMENT),
        ],
    );
    assert_eq!(syntax.line(0), [role(0, 2, KEYWORD)]);
    let crowded = "a ".repeat(crate::text::MAX_SYNTAX_SPANS + 1) + "\nfn\n";
    let mut spans: Vec<_> = (0..=crate::text::MAX_SYNTAX_SPANS as u32)
        .map(|index| span(2 * index, 2 * index + 1, KEYWORD))
        .collect();
    let second = crowded.find("fn").unwrap() as u32;
    spans.push(span(second, second + 2, KEYWORD));
    let syntax = map_lines(&crowded, &crowded, &spans);
    assert_eq!(syntax.line(0), []);
    assert_eq!(syntax.line(1), [role(0, 2, KEYWORD)]);
}

#[test]
fn the_plugin_reads_the_compared_text_within_its_bounds() {
    let source = Arc::new(DecodedText {
        name: "main.rs".into(),
        text: Arc::new("fn main() {}\n".to_owned()),
    });
    assert_eq!(source.display_name(), "main.rs");
    assert_eq!(source.length(), 13);
    assert_eq!(source.read_at(3, 4).unwrap(), b"main");
    assert_eq!(source.read_at(10, 100).unwrap(), b"{}\n");
    assert!(source.read_at(13, 1).unwrap().is_empty());
    assert!(source.read_at(14, 1).is_err());
    // A content lease of its own, released without a native owner.
    let file = CapturedFile::from_source(source.clone()).unwrap();
    assert_eq!(file.display_name(), "main.rs");
    assert!(source.release_on_worker().is_ok());
}

/// "fn" and "let" at a line's start as keywords.
fn keywords(text: &str) -> Vec<viewer::Span> {
    let mut spans = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        for word in ["fn ", "let "] {
            if line.starts_with(word) {
                spans.push(span(offset, offset + word.len() as u32 - 1, KEYWORD));
            }
        }
        offset += line.len() as u32;
    }
    spans
}

fn open(service: &Service, paths: &[PathBuf; 2], disabled: &[&str]) -> Session {
    let comparators = midnight_core::FileComparatorSnapshot::default();
    service
        .open(
            FileCompareLaunch {
                sources: paths
                    .iter()
                    .cloned()
                    .map(FileCompareSource::Focused)
                    .collect(),
                disabled_plugins: disabled.iter().map(|id| id.to_string()).collect(),
                comparators: comparators.preferences.clone(),
                comparator_policy: comparators.id,
            },
            ViewerAppearance {
                family: "monospace".into(),
                font_size: 14.0,
                foreground: [230, 230, 230, 255],
                background: [30, 30, 30, 255],
                selection: [50, 80, 120, 255],
                selection_text: [0; 4],
                accent: [200, 120, 255, 255],
            },
            ViewerGeometry {
                width: 640,
                height: 200,
                scale: 1.0,
            },
        )
        .unwrap()
}

/// The next frame that `accept` takes, within 15 seconds.
fn frame_where(session: &Session, accept: impl Fn(&Frame) -> bool) -> Frame {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(Output::Frame { frame, .. }) = session.mailbox.take()
            && accept(&frame)
        {
            return frame;
        }
        assert!(Instant::now() < deadline, "no such frame");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn colours_follow_the_first_frame_and_the_windows_choice() {
    let directory = tempfile::tempdir().unwrap();
    let paths = ["left.rs", "right.rs"].map(|name| directory.path().join(name));
    std::fs::write(&paths[0], "fn main() {}\nlet same = 1;\n").unwrap();
    std::fs::write(&paths[1], "fn main() {}\nlet other = 2;\n").unwrap();
    let (release, held) = mpsc::channel::<()>();
    let held = Mutex::new(held);
    let reads = Arc::new(Mutex::new(Vec::new()));
    let read = reads.clone();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (_owner, spawner) = crate::resident_test_support::workers();
    let service = Service::new(runtime.handle().clone(), spawner)
        .with_image_viewer_discovery(|| Ok(Vec::new()))
        .with_font_scan(|_| Some(Arc::from([])))
        .with_syntax_reader(move |name, text, _| {
            // Held until the test saw the first frame.
            let _ = held.lock().unwrap().recv_timeout(Duration::from_secs(15));
            read.lock().unwrap().push(name.to_owned());
            Some((text.to_string(), keywords(&text)))
        });
    let session = open(&service, &paths, &[]);
    let first = frame_where(&session, |_| true);
    assert_eq!(
        first.syntax_spans, 0,
        "the first frame never waits for colours"
    );
    release.send(()).unwrap();
    release.send(()).unwrap();
    // Two keywords on each side.
    frame_where(&session, |frame| frame.syntax_spans == 4);
    assert_eq!(*reads.lock().unwrap(), ["left.rs", "right.rs"]);
    session.send(Input::Highlighting(false)).unwrap();
    frame_where(&session, |frame| frame.syntax_spans == 0);
    session.send(Input::Highlighting(true)).unwrap();
    frame_where(&session, |frame| frame.syntax_spans == 4);
    assert_eq!(reads.lock().unwrap().len(), 2, "colours are read once");
    session.close();
}

#[test]
fn a_disabled_source_viewer_or_a_choice_made_before_opening_reads_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let paths = ["left.rs", "right.rs"].map(|name| directory.path().join(name));
    std::fs::write(&paths[0], "fn a() {}\n").unwrap();
    std::fs::write(&paths[1], "fn b() {}\n").unwrap();
    let reads = Arc::new(AtomicBool::new(false));
    let read = reads.clone();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (_owner, spawner) = crate::resident_test_support::workers();
    let service = Service::new(runtime.handle().clone(), spawner)
        .with_image_viewer_discovery(|| Ok(Vec::new()))
        .with_font_scan(|_| Some(Arc::from([])))
        .with_syntax_reader(move |_, text, _| {
            read.store(true, Ordering::SeqCst);
            Some((text.to_string(), keywords(&text)))
        });
    let disabled = open(&service, &paths, &[PLUGIN_ID]);
    frame_where(&disabled, |frame| {
        frame.identity != crate::IdentityVerdict::Pending
    });
    disabled.close();
    let off = open(&service, &paths, &[]);
    off.send(Input::Highlighting(false)).unwrap();
    frame_where(&off, |frame| {
        frame.identity != crate::IdentityVerdict::Pending
    });
    assert!(!reads.load(Ordering::SeqCst));
    off.close();
}

#[test]
#[ignore = "requires MIDNIGHT_VIEWER_TEST_INSTALL with the source plugin"]
fn the_installed_source_plugin_colours_every_page_of_the_compared_text() {
    let install = std::env::var_os("MIDNIGHT_VIEWER_TEST_INSTALL").expect("installation path");
    let runtime = Runtime::discover(std::path::Path::new(&install)).unwrap();
    let source = "fn main() {\r\n    let text = \"x\"; // note\r\n}\r\n";
    let (text, spans) =
        read_pages(&runtime, "main.rs", Arc::new(source.to_owned()), &|| false).unwrap();
    let syntax = map_lines(source, &text, &spans);
    assert!(syntax.line(0).contains(&role(0, 2, KEYWORD)), "{syntax:?}");
    let roles: Vec<_> = syntax.line(1).iter().map(|span| span.role).collect();
    assert!(roles.contains(&viewer::STYLE_STRING), "{syntax:?}");
    assert!(roles.contains(&COMMENT), "{syntax:?}");
    // Many pages, each with its spans.
    let large: String = (0..20_000)
        .map(|line| format!("let value_{line} = {line}; // line\n"))
        .collect();
    let (text, spans) =
        read_pages(&runtime, "large.rs", Arc::new(large.clone()), &|| false).expect("every page");
    assert_eq!(text, large);
    let syntax = map_lines(&large, &text, &spans);
    let plain: Vec<usize> = (0..20_000)
        .filter(|&line| !syntax.line(line).contains(&role(0, 3, KEYWORD)))
        .collect();
    assert!(
        plain.is_empty(),
        "{} plain lines, first {:?}, spans {}, first line spans {:?}",
        plain.len(),
        plain.iter().take(5).collect::<Vec<_>>(),
        spans.len(),
        plain.first().map(|&line| syntax.line(line))
    );
    // A cancelled read ends.
    assert!(read_pages(&runtime, "large.rs", Arc::new(large.clone()), &|| true).is_none());
}
