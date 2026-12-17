//! Measurement of the worker's per-input and per-frame costs on a Source page of long,
//! densely coloured rows: revalidating the retained strips (a
//! drag-selection move, a retained refill or a raw scroll step), the status line's line
//! and column (every Source paint), keeping a focused link on a published page, and
//! publishing a decoded video frame.
use super::*;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

/// The synthetic file: rows of `width` bytes, words of 3 to 8 bytes, 2 MiB in all.
fn long_rows(width: usize) -> String {
    let mut text = String::with_capacity(2 << 20);
    let mut word = 0usize;
    while text.len() < 2 << 20 {
        let start = text.len();
        while text.len() - start + 10 < width {
            word = word.wrapping_mul(6364136223846793005).wrapping_add(1);
            let length = 3 + (word >> 33) % 6;
            text.extend(std::iter::repeat_n(
                char::from(b'a' + (word >> 40) as u8 % 26),
                length,
            ));
            text.push(' ');
        }
        text.push('\n');
    }
    text
}

/// The mean time of `run` over up to `count` calls, after one warm-up call; calls stop
/// after two seconds, so that a slow operation is measured in bounded time.
fn mean(count: u32, mut run: impl FnMut()) -> Duration {
    run();
    let started = Instant::now();
    let mut calls = 0;
    while calls < count && (calls == 0 || started.elapsed() < Duration::from_secs(2)) {
        run();
        calls += 1;
    }
    started.elapsed() / calls
}

/// A worker showing rows of `width` bytes from a quarter into a 2 MiB file in Source, as
/// the largest page the worker joins: 1 MiB of unwrapped rows in row groups with up to
/// `MAX_ROWS_SPANS` colour spans, one every 6 bytes (`worker_chain::Budget`), or one layout
/// of wrapped rows (`viewport::PAGE_BYTES`) with `MAX_SPANS` spread over it. The page has
/// an anchor at every scalar, as the Source viewer sends them; its prepared strips are
/// painted.
fn shown(width: usize, wrap: bool) -> (Worker, Mailbox) {
    let source = long_rows(width);
    let start = source[..source.len() / 4]
        .rfind('\n')
        .map_or(0, |at| at + 1);
    let (bytes, spans) = if wrap {
        (crate::viewport::PAGE_BYTES, viewer::MAX_SPANS)
    } else {
        (
            midnight_viewer_render::MAX_ROWS_BYTES,
            midnight_viewer_render::MAX_ROWS_SPANS,
        )
    };
    let limit = (start + bytes).min(source.len());
    let end = source[start..limit]
        .rfind('\n')
        .map_or(limit, |at| start + at + 1);
    let text = &source[start..end];
    let step = (text.len() / spans).max(6);
    let page = viewer::TextPage {
        revision: 1,
        source: viewer::SourceRange {
            offset: start as u64,
            length: text.len() as u64,
        },
        anchors: (0..=text.len())
            .map(|at| viewer::Anchor {
                text_offset: at as u32,
                source_offset: (start + at) as u64,
            })
            .collect(),
        spans: (0..text.len().saturating_sub(4))
            .step_by(step)
            .take(spans)
            .map(|at| viewer::Span {
                start: at as u32,
                end: at as u32 + 4,
                role: [
                    viewer::STYLE_KEYWORD,
                    viewer::STYLE_STRING,
                    viewer::STYLE_NUMBER,
                ][at % 3],
                flags: 0,
            })
            .collect(),
        text: text.into(),
        has_before: true,
        has_after: true,
        partial_line: false,
    };
    let (mut worker, output) = super::worker();
    let page = Page::text(page, &worker.appearance);
    let size = ViewerGeometry {
        width: 1312,
        height: 720,
        scale: 1.0,
    };
    worker.mode = viewer::MODE_SOURCE;
    worker.wrap = wrap;
    worker.geometry = size;
    worker.image_size = [size.width, size.height];
    worker.length = source.len() as u64;
    worker.input(ViewerInput::RetainedRaster(true), &output);
    assert!(worker.set_page(page, &output));
    worker.paint(&output).unwrap();
    for _ in 0..200 {
        let pending = worker.prepare_strips();
        if worker.dirty {
            worker.dirty = false;
            worker.paint(&output).unwrap();
        }
        if !pending && !worker.dirty {
            break;
        }
    }
    (worker, output)
}

/// Measurement: run in release with
/// `cargo test -p midnight-viewer-engine --release --lib hot_paths -- --ignored --nocapture`.
#[test]
#[ignore = "measurement; prints per-input and per-frame worker costs on long Source rows"]
fn measure_worker_hot_paths() {
    // Each line is printed as it is measured.
    let mut report = Report;
    for (width, wrap) in [
        (60_000, true),
        (16_000, false),
        (2_400, false),
        (120, false),
    ] {
        let started = Instant::now();
        let (mut worker, _output) = shown(width, wrap);
        let setup = started.elapsed();
        let worker = &mut worker;
        let page = worker.page.as_ref().expect("a shown page");
        let _ = writeln!(
            report,
            "-- rows of {width} bytes, wrap {wrap} (set up in {:.1} s): page {} KiB, \
             {} spans, {} anchors, {} rows",
            setup.as_secs_f64(),
            page.text.len() / 1024,
            page.spans.len(),
            page.anchors.len(),
            worker
                .shaped
                .as_ref()
                .map_or(0, |shaped| shaped.scroll_anchors().len()),
        );

        let kept = worker.revalidate_strips_for_probe();
        let revalidate = mean(20, || {
            assert_eq!(worker.revalidate_strips_for_probe(), kept, "strips kept");
        });
        let _ = writeln!(
            report,
            "strip revalidation: {kept} strips, {:.3} ms",
            revalidate.as_secs_f64() * 1e3
        );

        // The status line of a selection that ends on the page's last row, counted from
        // the page's first byte.
        let page = worker.page.clone().expect("a shown page");
        let shaped = worker.shaped.take().expect("a shaped page");
        worker.text.coordinate = Some(super::super::text::Coordinate {
            source_offset: page.start,
            line: 1000,
            column: Some(1),
        });
        let end = page
            .text
            .floor_char_boundary(page.text.len().saturating_sub(1));
        worker.selection = Some((0, end));
        let status = worker.source_status(&page, &shaped);
        let status_time = mean(200, || {
            assert_eq!(worker.source_status(&page, &shaped), status);
        });
        let _ = writeln!(
            report,
            "status line {status:?}: {:.3} ms",
            status_time.as_secs_f64() * 1e3
        );
        worker.selection = None;
        worker.shaped = Some(shaped);

        // A link every 64 bytes, the last one focused, on the page with an anchor at each
        // byte.
        let mut linked = page.clone();
        linked.links.links = (0..linked.text.len().saturating_sub(8))
            .step_by(64)
            .map(|start| crate::page::PageLink {
                range: start..start + 8,
                target: Arc::from("https://example.com/"),
            })
            .collect();
        let last = linked.links.links.len() - 1;
        let source = linked.start + linked.links.links[last].range.start as u64;
        let links = linked.links.links.len();
        worker.page = Some(linked);
        let output = Mailbox::default();
        let shown = mean(20, || {
            worker.focus_link_for_probe(last, source);
            worker.link_page_shown(&output);
            assert_eq!(worker.focused_link_for_probe(), Some(last));
        });
        let _ = output.take();
        let _ = writeln!(
            report,
            "focused link kept over {links} links: {:.3} ms",
            shown.as_secs_f64() * 1e3
        );
    }

    // One opaque 1920x1080 video frame published by the worker.
    let (mut worker, output) = worker();
    worker.positions.reset().unwrap();
    worker.mode = VIEWER_MODE_VIDEO;
    let generation = worker.positions.generation;
    let mut publish = Duration::ZERO;
    for _ in 0..30 {
        let update = crate::video_actor::VideoUpdate {
            frame: Some(midnight_media_host::video_transport::VideoFrame {
                presentation: Duration::ZERO,
                width: 1920,
                height: 1080,
                rgba: vec![255u8; 1920 * 1080 * 4].into(),
            }),
            snapshot: crate::video_actor::opening(MediaSessionId(generation)),
            status: None,
        };
        let started = Instant::now();
        worker.publish_video(update, &output).unwrap();
        publish += started.elapsed();
        let _ = output.take();
    }
    let _ = writeln!(
        report,
        "-- video frame 1920x1080, opaque: publish {:.3} ms",
        publish.as_secs_f64() * 1e3 / 30.0
    );
    let mut rgba = vec![255u8; 1920 * 1080 * 4];
    let premultiply = mean(30, || crate::image_pixels::premultiply(&mut rgba));
    let _ = writeln!(
        report,
        "   premultiplying it with image_pixels::premultiply: {:.3} ms",
        premultiply.as_secs_f64() * 1e3
    );
}

/// Lines written to standard output at once.
struct Report;

impl std::fmt::Write for Report {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        print!("{text}");
        Ok(())
    }
}
