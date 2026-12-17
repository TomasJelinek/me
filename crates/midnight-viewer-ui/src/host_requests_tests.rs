//! A viewer window's requests to the application (`host_requests.rs`): Ctrl+V and the
//! worker's answer to Ctrl+S reach its listener with a handle that answers in the
//! window, and a question's Replace, Cancel and Escape.
use super::image_presentation_tests::{self, present as present_outputs};
use super::*;
use std::{io, sync::Arc};

fn captured(open: &OpenWindow) -> Rc<RefCell<Vec<ViewerInput>>> {
    open.timer.stop();
    let inputs = Rc::new(RefCell::new(Vec::new()));
    let capture = inputs.clone();
    *open.input.borrow_mut() = Rc::new(move |input| {
        capture.borrow_mut().push(input);
        true
    });
    inputs
}

#[derive(Debug)]
struct Bytes;

impl GeneratedTextSource for Bytes {
    fn length(&self) -> u64 {
        4
    }
    fn read_at(&self, _: u64, _: &mut [u8]) -> io::Result<usize> {
        Ok(0)
    }
}

type Requests = Rc<RefCell<Vec<(ViewerHostRequest, ViewerHandle)>>>;

fn listen(manager: &ViewerWindows) -> Requests {
    let requests: Requests = Rc::default();
    let record = requests.clone();
    manager.set_host_listener(Rc::new(move |request, handle| {
        record.borrow_mut().push((request, handle));
    }));
    requests
}

#[test]
fn paste_and_save_as_reach_the_application_whose_status_shows_in_the_window() {
    let (_runtime, manager, open, service) = image_presentation_tests::open();
    let inputs = captured(&open);
    let requests = listen(&manager);
    assert!(dispatch_key(&open, "viewer.paste"));
    assert!(dispatch_key(&open, "viewer.save-as"));
    assert!(matches!(inputs.borrow().last(), Some(ViewerInput::SaveAs)));
    let file = ViewedFile {
        name: "photo.png".into(),
        content: Arc::new(Bytes),
        image: None,
    };
    present_outputs(&open, &service, &|_| {}, vec![ViewerOutput::Save(file)]);
    let requests = std::mem::take(&mut *requests.borrow_mut());
    assert!(matches!(requests[0].0, ViewerHostRequest::Paste));
    assert!(matches!(
        &requests[1].0,
        ViewerHostRequest::SaveAs(file) if file.name == "photo.png"
    ));
    let handle = requests[1].1.clone();
    assert!(handle.placement().is_some());
    handle.status("The clipboard contains no image.".into());
    assert!(matches!(
        inputs.borrow().last(),
        Some(ViewerInput::LinkOutcome(text)) if text == "The clipboard contains no image."
    ));
    // Closed, the handle answers nowhere.
    handle.close();
    assert!(open.closed.get());
    let sent = inputs.borrow().len();
    handle.status("late".into());
    assert_eq!(inputs.borrow().len(), sent);
    assert!(handle.window().is_none() && handle.placement().is_none());
}

#[test]
fn an_html_page_keeps_ctrl_v() {
    let (_runtime, manager, open, _service) = image_presentation_tests::open();
    let requests = listen(&manager);
    open.window.set_web_mode(true);
    assert!(!dispatch_key(&open, "viewer.paste"));
    assert!(requests.borrow().is_empty());
    close(&open);
}

#[test]
fn a_question_is_answered_with_replace_cancel_or_escape_and_a_newer_one_declines_it() {
    let (_runtime, _manager, open, _service) = image_presentation_tests::open();
    let _inputs = captured(&open);
    let handle = host_requests::handle(&open);
    let answers = Rc::new(RefCell::new(Vec::new()));
    let ask = |question: &str| {
        let record = answers.clone();
        handle.ask(
            question.into(),
            Box::new(move |accepted| record.borrow_mut().push(accepted)),
        );
    };
    ask("photo.png already exists. Replace it?");
    assert_eq!(
        open.window.get_question(),
        "photo.png already exists. Replace it?"
    );
    open.window.invoke_answer_question(true);
    assert_eq!(open.window.get_question(), "");
    ask("first?");
    ask("second?");
    assert_eq!(open.window.get_question(), "second?");
    // Escape answers the question and leaves the window open.
    fullscreen::escape(&open);
    assert!(!open.closed.get());
    assert_eq!(open.window.get_question(), "");
    open.window.invoke_answer_question(true);
    assert_eq!(*answers.borrow(), [true, false, false]);
    close(&open);
    let late = Rc::new(Cell::new(None));
    let record = late.clone();
    handle.ask(
        "late?".into(),
        Box::new(move |accepted| record.set(Some(accepted))),
    );
    assert_eq!(late.get(), Some(false), "a closed window declines at once");
}
