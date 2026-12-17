use super::*;
use std::cell::RefCell;

#[derive(Debug)]
struct Bytes(&'static [u8]);
impl GeneratedTextSource for Bytes {
    fn length(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_at(&self, offset: u64, output: &mut [u8]) -> std::io::Result<usize> {
        let rest = &self.0[offset as usize..];
        let count = rest.len().min(output.len());
        output[..count].copy_from_slice(&rest[..count]);
        Ok(count)
    }
}

fn image() -> ClipboardImageView {
    ClipboardImageView {
        name: "Clipboard image.png",
        width: 2,
        height: 1,
        content: Arc::new(Bytes(b"\x89PNG")),
    }
}

fn presenter() -> Presenter {
    let mut p = Presenter::new(PathBuf::from("left"), PathBuf::from("right"));
    p.viewer_plugins.startup_disabled = Some(Arc::from([]));
    p
}

/// Request a read and return its request ID.
fn request(p: &mut Presenter) -> DesktopRequestId {
    let sent = RefCell::new(Vec::new());
    p.request_clipboard_image(&|command| {
        sent.borrow_mut().push(command);
        true
    });
    match sent.into_inner().as_slice() {
        [Command::ReadClipboardImage { request }] => *request,
        other => panic!("unexpected commands {other:?}"),
    }
}

fn notice(p: &Presenter) -> String {
    let (title, body) = p.desktop.notice.clone().expect("a notice");
    assert_eq!(title, TITLE);
    body
}

#[test]
fn the_image_opens_in_the_image_viewer_with_no_panel_behind_it() {
    let mut p = presenter();
    let id = request(&mut p);
    assert!(
        p.take_clipboard_viewer().is_none(),
        "nothing before the reply"
    );
    p.apply(Event::ClipboardImageRead {
        request: id,
        result: Ok(image()),
    });
    let launch = p.take_clipboard_viewer().expect("a viewer");
    assert_eq!(launch.focused, PathBuf::from("Clipboard image.png"));
    assert!(!launch.basic);
    // The default associations route .png and .bmp to the image viewer.
    assert_eq!(*launch.associations, ViewerAssociations::default());
    let content = launch.generated.expect("generated content");
    let mut bytes = [0; 4];
    assert_eq!(content.read_at(0, &mut bytes).unwrap(), 4);
    assert_eq!(&bytes, b"\x89PNG");
    assert!(launch.entries.is_empty() && launch.view.by_id.is_empty());
    assert!(launch.archive.is_none() && launch.tree.is_none() && launch.find.is_none());
    assert!(p.take_clipboard_viewer().is_none(), "taken once");
    assert!(p.desktop.notice.is_none());
}

#[test]
fn failures_are_reported_and_only_the_latest_request_opens() {
    let mut p = presenter();
    let first = request(&mut p);
    let second = request(&mut p);
    p.apply(Event::ClipboardImageRead {
        request: first,
        result: Ok(image()),
    });
    assert!(
        p.take_clipboard_viewer().is_none(),
        "a superseded reply is dropped"
    );
    let missing = FsError::from_io(
        "Windows clipboard image",
        std::path::Path::new(""),
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "The clipboard contains no image.",
        ),
    );
    p.apply(Event::ClipboardImageRead {
        request: second,
        result: Err(missing),
    });
    assert!(p.take_clipboard_viewer().is_none());
    assert!(notice(&p).contains("no image"), "{}", notice(&p));
    // A reply after the request was answered opens nothing.
    p.apply(Event::ClipboardImageRead {
        request: second,
        result: Ok(image()),
    });
    assert!(p.take_clipboard_viewer().is_none());
}

#[test]
fn a_busy_queue_or_a_turned_off_image_viewer_is_reported() {
    let mut p = presenter();
    p.request_clipboard_image(&|_| false);
    assert!(notice(&p).contains("busy"));
    p.viewer_plugins.startup_disabled = Some(Arc::from([IMAGE_VIEWER.to_owned()]));
    let id = request(&mut p);
    p.apply(Event::ClipboardImageRead {
        request: id,
        result: Ok(image()),
    });
    assert!(p.take_clipboard_viewer().is_none());
    assert!(notice(&p).contains("image viewer is turned off"));
}

#[test]
fn closing_retires_a_pending_read() {
    let mut p = presenter();
    let id = request(&mut p);
    p.retire_all();
    p.apply(Event::ClipboardImageRead {
        request: id,
        result: Ok(image()),
    });
    assert!(p.take_clipboard_viewer().is_none());
}

#[test]
fn a_viewers_paste_gets_the_viewer_or_its_status_line_and_never_a_notice() {
    let mut p = presenter();
    let sent = RefCell::new(Vec::new());
    let send = |command| {
        sent.borrow_mut().push(command);
        true
    };
    p.paste_clipboard_image(&send).unwrap();
    let Some(Command::ReadClipboardImage { request: id }) = sent.borrow_mut().pop() else {
        panic!("expected a clipboard read");
    };
    p.apply(Event::ClipboardImageRead {
        request: id,
        result: Ok(image()),
    });
    assert!(p.take_clipboard_viewer().is_none(), "not the main window's");
    let launch = p
        .take_pasted_viewer()
        .expect("an outcome")
        .expect("a viewer");
    assert_eq!(launch.focused, PathBuf::from("Clipboard image.png"));
    assert!(launch.entries.is_empty() && launch.generated.is_some());
    assert!(p.take_pasted_viewer().is_none(), "taken once");

    p.paste_clipboard_image(&send).unwrap();
    let Some(Command::ReadClipboardImage { request: id }) = sent.borrow_mut().pop() else {
        panic!("expected a clipboard read");
    };
    let missing = FsError::from_io(
        "Windows clipboard image",
        std::path::Path::new(""),
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "The clipboard contains no image.",
        ),
    );
    p.apply(Event::ClipboardImageRead {
        request: id,
        result: Err(missing),
    });
    let status = p.take_pasted_viewer().expect("an outcome").unwrap_err();
    assert!(status.contains("no image"), "{status}");
    assert!(p.desktop.notice.is_none());
    assert!(
        p.paste_clipboard_image(&|_| false)
            .unwrap_err()
            .contains("busy")
    );
    assert!(p.desktop.notice.is_none());
}

#[test]
fn the_main_windows_command_supersedes_a_viewers_paste() {
    let mut p = presenter();
    p.paste_clipboard_image(&|_| true).unwrap();
    let id = request(&mut p);
    p.apply(Event::ClipboardImageRead {
        request: id,
        result: Ok(image()),
    });
    assert!(p.take_pasted_viewer().is_none());
    assert!(p.take_clipboard_viewer().is_some());
}

#[test]
fn an_image_viewers_copy_goes_to_the_clipboard_and_its_outcome_to_that_viewer() {
    let mut p = presenter();
    let told = Rc::new(RefCell::new(Vec::<String>::new()));
    let sent = RefCell::new(Vec::new());
    let pixels = midnight_core::ClipboardPixels {
        width: 1,
        height: 1,
        rgba: Arc::new(vec![1, 2, 3, 4]),
    };
    let reply = {
        let told = told.clone();
        Rc::new(move |text: String| told.borrow_mut().push(text))
    };
    p.copy_viewer_image(pixels.clone(), reply.clone(), &|command| {
        sent.borrow_mut().push(command);
        true
    });
    let request = match sent.into_inner().as_slice() {
        [Command::CopyImage { request, image }] => {
            assert!(Arc::ptr_eq(&image.rgba, &pixels.rgba));
            *request
        }
        other => panic!("unexpected commands {other:?}"),
    };
    assert!(told.borrow().is_empty(), "nothing before the reply");
    p.apply(Event::DesktopActionFinished {
        request,
        result: Ok(DesktopActionResult::ClipboardCopied),
    });
    assert_eq!(*told.borrow(), ["Image copied to the clipboard."]);
    assert!(p.desktop.notice.is_none(), "the main window shows nothing");

    // A refused copy says why, in the viewer.
    let sent = RefCell::new(Vec::new());
    p.copy_viewer_image(pixels.clone(), reply.clone(), &|command| {
        sent.borrow_mut().push(command);
        true
    });
    let request = match sent.into_inner().as_slice() {
        [Command::CopyImage { request, .. }] => *request,
        other => panic!("unexpected commands {other:?}"),
    };
    p.apply(Event::DesktopActionFinished {
        request,
        result: Err(FsError::from_io(
            "Linux file clipboard",
            std::path::Path::new(""),
            std::io::Error::new(std::io::ErrorKind::Unsupported, "No bridge."),
        )),
    });
    assert!(told.borrow()[1].starts_with("Could not copy the image:"));

    // A full queue answers at once.
    p.copy_viewer_image(pixels, reply, &|_| false);
    assert!(told.borrow()[2].contains("busy"));
}
