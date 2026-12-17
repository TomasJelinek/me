//! What a viewer window asks of the application, which owns the clipboard, the path
//! picker and saving:
//!
//! - Paste (Ctrl+V), as PictView's Edit, Paste: the clipboard's image replaces the viewed
//!   file. The application reads it and opens it in a viewer in this window's place,
//!   then closes this one; without an image this window stays and its status line says
//!   why.
//! - Copy (Ctrl+C) in the image viewer: the worker hands over the shown image's pixels at
//!   their original size (`ViewerOutput::CopyImage`), and the application puts them on
//!   the clipboard; a failure shows on the status line.
//! - Save as (Ctrl+S): the worker hands over the shown file (`ViewerOutput::Save`), and
//!   the application asks where to save a copy and saves it. A question it has, such as
//!   whether to replace an existing file, shows in this window (`ask`); the outcome shows
//!   on the status line.
//!
//! The application installs its listener with `ViewerWindows::set_host_listener`. Each
//! request carries a [`ViewerHandle`], which answers in this window while it is open
//! and does nothing once it has closed.
use super::*;

/// A request of a viewer window to the application.
#[derive(Debug)]
pub enum ViewerHostRequest {
    Paste,
    CopyImage(midnight_core::ClipboardPixels),
    SaveAs(ViewedFile),
}

/// What the application does for a viewer's request (`ViewerWindows::set_host_listener`).
pub type HostListener = Rc<dyn Fn(ViewerHostRequest, ViewerHandle)>;
pub(super) type Relay = Rc<RefCell<HostListener>>;
type Answer = Box<dyn FnOnce(bool)>;

pub(super) fn relay() -> Relay {
    Rc::new(RefCell::new(Rc::new(|_, _| {})))
}

/// Per window: the listener, and the answer the shown question waits for.
pub(super) struct State {
    relay: Relay,
    answer: RefCell<Option<Answer>>,
}

impl State {
    pub(super) fn new(relay: &Relay) -> Self {
        Self {
            relay: relay.clone(),
            answer: RefCell::default(),
        }
    }
}

/// A viewer window, for the application's answers to its request.
#[derive(Clone)]
pub struct ViewerHandle(std::rc::Weak<OpenWindow>);

impl ViewerHandle {
    fn open(&self) -> Option<Rc<OpenWindow>> {
        self.0.upgrade().filter(|open| !open.closed.get())
    }

    /// The window while it is open.
    pub fn window(&self) -> Option<slint::Weak<ViewerWindow>> {
        self.open().map(|open| open.window.as_weak())
    }

    /// Where the window is: a viewer that replaces it opens there.
    pub fn placement(&self) -> Option<WindowPlacement> {
        self.open()
            .map(|open| WindowPlacement::capture(open.window.window()))
    }

    /// Show `text` on the status line.
    pub fn status(&self, text: String) {
        if let Some(open) = self.open() {
            // As a link's outcome: also while the window waits for its first frame.
            let send = open.input.borrow().clone();
            send(ViewerInput::LinkOutcome(text));
        }
    }

    /// Ask `question` in the window; `answer` hears the user's choice: true to go ahead.
    /// A later question replaces it, which then counts as declined, and so does Escape;
    /// a window closed meanwhile leaves it unanswered.
    pub fn ask(&self, question: String, answer: Box<dyn FnOnce(bool)>) {
        let Some(open) = self.open() else {
            return answer(false);
        };
        let previous = open.host.answer.replace(Some(answer));
        open.window.set_question(question.into());
        if let Some(previous) = previous {
            previous(false);
        }
    }

    /// Close the window, as Escape does.
    pub fn close(&self) {
        if let Some(open) = self.open() {
            close(&open);
        }
    }
}

pub(super) fn bind(open: &Rc<OpenWindow>) {
    let weak = Rc::downgrade(open);
    open.window.on_answer_question(move |accepted| {
        if let Some(open) = weak.upgrade() {
            answer(&open, accepted);
        }
    });
}

/// The shown question's answer; false when none shows.
pub(super) fn answer(open: &OpenWindow, accepted: bool) -> bool {
    let Some(answer) = open.host.answer.borrow_mut().take() else {
        return false;
    };
    open.window.set_question(Default::default());
    open.window.invoke_focus_content();
    answer(accepted);
    true
}

fn request(open: &Rc<OpenWindow>, request: ViewerHostRequest) {
    let listener = open.host.relay.borrow().clone();
    listener(request, handle(open));
}

pub(super) fn handle(open: &Rc<OpenWindow>) -> ViewerHandle {
    ViewerHandle(Rc::downgrade(open))
}

/// Ctrl+V. An HTML page keeps it for its own fields.
pub(super) fn paste(open: &OpenWindow) -> bool {
    if open.window.get_web_mode() {
        return false;
    }
    let Some(open) = own(open) else {
        return false;
    };
    request(&open, ViewerHostRequest::Paste);
    true
}

/// The worker's answer to Save as.
pub(super) fn save(open: &OpenWindow, file: ViewedFile) {
    if let Some(open) = own(open) {
        request(&open, ViewerHostRequest::SaveAs(file));
    }
}

/// The worker's answer to Copy in the image viewer.
pub(super) fn copy_image(open: &OpenWindow, pixels: midnight_core::ClipboardPixels) {
    if let Some(open) = own(open) {
        request(&open, ViewerHostRequest::CopyImage(pixels));
    }
}

/// This window's own reference, which its handle keeps weakly.
fn own(open: &OpenWindow) -> Option<Rc<OpenWindow>> {
    let windows = open.windows.upgrade()?;
    let windows = windows.try_borrow().ok()?;
    windows
        .iter()
        .find(|candidate| std::ptr::eq(candidate.as_ref(), open))
        .cloned()
}

impl ViewerWindows {
    /// What the application does for a viewer's Paste, image Copy and Save as
    /// (`host_requests.rs`).
    pub fn set_host_listener(&self, listener: HostListener) {
        *self.host_listener.borrow_mut() = listener;
    }
}
