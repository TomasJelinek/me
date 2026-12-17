//! Copy (Ctrl+C) in the image viewer: the worker asks the image actor for the shown image
//! at its original size once the actor is idle, and hands its pixels to the host.
use super::tests::worker;
use super::*;
use crate::image_worker::{Event, Render, copy_chunk, test_worker_with_events};
use std::sync::mpsc;

fn opened(
    document: bool,
) -> (
    Worker,
    Mailbox,
    mpsc::Receiver<Render>,
    mpsc::SyncSender<Event>,
) {
    let (mut worker, output) = worker();
    let (actor, requests, events) = test_worker_with_events();
    worker.image = Some(crate::image_view::ImageView::new(
        actor,
        worker.image_ids.clone(),
    ));
    events
        .send(Event::Opened {
            pages: vec![midnight_image_viewer_host::Metadata {
                width: 3,
                height: 2,
            }],
            document,
            photo: None,
        })
        .unwrap();
    worker.poll_image(&output);
    output.take();
    (worker, output, requests, events)
}

#[test]
fn copy_renders_the_image_at_its_original_size_and_hands_the_pixels_to_the_host() {
    let (mut worker, output, requests, events) = opened(false);
    // The first band of tiles is still rendering: the copy waits for it.
    worker.image.as_mut().unwrap().pending = Some(1);
    worker.input(ViewerInput::Copy { frame: 0 }, &output);
    let _ = worker.paint(&output);
    assert!(
        !std::iter::from_fn(|| requests.try_recv().ok())
            .any(|request| matches!(request, Render::Copy { .. })),
        "a copy waits for the render in progress"
    );
    worker.image.as_mut().unwrap().pending = None;
    let _ = worker.paint(&output);
    let Ok(Render::Copy { page }) = requests.try_recv() else {
        panic!("the idle actor is asked for the image's pixels");
    };
    assert_eq!(page, 0);
    let rgba = Arc::new((0..24).collect::<Vec<u8>>());
    events
        .send(Event::Copied(Ok(midnight_core::ClipboardPixels {
            width: 3,
            height: 2,
            rgba: rgba.clone(),
        })))
        .unwrap();
    worker.poll_image(&output);
    assert_eq!(worker.image.as_ref().unwrap().pending, None);
    let copied = output
        .take()
        .into_iter()
        .find_map(|output| match output {
            ViewerOutput::CopyImage(pixels) => Some(pixels),
            _ => None,
        })
        .expect("the host gets the copied pixels");
    assert_eq!((copied.width, copied.height), (3, 2));
    assert!(
        Arc::ptr_eq(&copied.rgba, &rgba),
        "the pixels are not copied again"
    );
}

#[test]
fn a_refused_copy_says_why_and_keeps_the_image() {
    let (mut worker, output, _requests, events) = opened(false);
    events
        .send(Event::Copied(Err(
            "There is not enough memory to copy this image.".into(),
        )))
        .unwrap();
    worker.poll_image(&output);
    assert!(worker.image.is_some());
    assert!(output.take().into_iter().any(|output| matches!(
        output,
        ViewerOutput::Status(status) if status == "There is not enough memory to copy this image."
    )));
}

#[test]
fn a_document_page_is_not_copied_as_an_image() {
    let (mut worker, output, requests, _events) = opened(true);
    worker.input(ViewerInput::Copy { frame: 0 }, &output);
    assert!(!worker.image.as_ref().unwrap().copy);
    let _ = worker.paint(&output);
    assert!(
        !std::iter::from_fn(|| requests.try_recv().ok())
            .any(|request| matches!(request, Render::Copy { .. }))
    );
    assert!(output.take().into_iter().any(|output| matches!(
        output,
        ViewerOutput::Status(status) if status.contains("document page")
    )));
}

#[test]
fn copy_renders_stay_within_the_decoders_output_limits() {
    use midnight_image_viewer_host::{MAX_EDGE, MAX_PIXELS};
    for (width, height) in [
        (1, 1),
        (3, 2),
        (4096, 4096),
        (32768, 2048),
        (5000, 3000),
        (100, 32768),
    ] {
        let (columns, rows) = copy_chunk(width, height);
        assert!(columns <= MAX_EDGE && rows <= MAX_EDGE, "{width}×{height}");
        assert!(
            u64::from(columns) * u64::from(rows) <= MAX_PIXELS,
            "{width}×{height}"
        );
        assert!(
            columns == width.min(MAX_EDGE) && rows <= height,
            "{width}×{height}"
        );
    }
}
