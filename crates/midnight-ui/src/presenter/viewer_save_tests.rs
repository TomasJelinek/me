use super::*;
use std::cell::RefCell;

#[derive(Debug)]
struct Bytes;
impl GeneratedTextSource for Bytes {
    fn length(&self) -> u64 {
        4
    }
    fn read_at(&self, _: u64, _: &mut [u8]) -> std::io::Result<usize> {
        Ok(0)
    }
}

fn file() -> ViewedFile {
    ViewedFile {
        name: "Clipboard image.png".into(),
        content: Arc::new(Bytes),
        image: None,
    }
}

struct Fixture {
    presenter: Presenter,
    sent: Rc<RefCell<Vec<Command>>>,
    outcomes: Rc<RefCell<Vec<ViewerSaveOutcome>>>,
}

impl Fixture {
    fn new() -> Self {
        Self {
            presenter: Presenter::new(PathBuf::from("left"), PathBuf::from("right")),
            sent: Rc::default(),
            outcomes: Rc::default(),
        }
    }

    fn send(&self) -> impl Fn(Command) -> bool + use<> {
        let sent = self.sent.clone();
        move |command| {
            sent.borrow_mut().push(command);
            true
        }
    }

    fn save_as(&mut self) -> DesktopRequestId {
        let outcomes = self.outcomes.clone();
        let sent = self.sent.clone();
        self.presenter.save_viewed_file(
            file(),
            PathPickerOwner::Windows(42),
            Rc::new(move |outcome| outcomes.borrow_mut().push(outcome)),
            &move |command| {
                sent.borrow_mut().push(command);
                true
            },
        );
        match self.sent.borrow_mut().pop() {
            Some(Command::PickPath { request, input }) => {
                assert_eq!(input.kind, PathPickerKind::ViewedFileSave);
                assert_eq!(input.owner, PathPickerOwner::Windows(42));
                assert_eq!(
                    input.initial_name.as_deref(),
                    Some(std::ffi::OsStr::new("Clipboard image.png"))
                );
                request
            }
            other => panic!("expected the Save dialog, got {other:?}"),
        }
    }

    fn pick(&mut self, request: DesktopRequestId, path: Option<&str>) {
        let send = self.sent.clone();
        self.presenter.apply_with_sender(
            Event::PathPicked {
                request,
                result: Ok(path.map(PathBuf::from)),
            },
            &move |command| {
                send.borrow_mut().push(command);
                true
            },
        );
    }

    /// The save the presenter sent: its request, destination and consent.
    fn sent_save(&self) -> (DesktopRequestId, PathBuf, bool) {
        let sent = std::mem::take(&mut *self.sent.borrow_mut());
        let saves: Vec<_> = sent
            .into_iter()
            .filter_map(|command| match command {
                Command::SaveViewedFile(request) => Some(*request),
                _ => None,
            })
            .collect();
        let [save] = saves.as_slice() else {
            panic!("expected one save, got {saves:?}");
        };
        assert_eq!(save.file.name, "Clipboard image.png");
        (
            save.request,
            save.destination.clone(),
            save.overwrite.allowed(),
        )
    }

    fn outcome(&self) -> ViewerSaveOutcome {
        self.outcomes.borrow_mut().pop().expect("an outcome")
    }
}

fn exists(destination: &str) -> FsError {
    FsError::from_io(
        "save viewed file",
        Path::new(destination),
        std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "A file with this name already exists.",
        ),
    )
}

#[test]
fn a_chosen_destination_is_saved_and_the_viewer_hears_where() {
    let mut f = Fixture::new();
    let picker = f.save_as();
    f.pick(picker, Some("/saved/copy.png"));
    let (request, destination, overwrite) = f.sent_save();
    assert_eq!(destination, PathBuf::from("/saved/copy.png"));
    assert!(!overwrite, "never replaces without the user's consent");
    f.presenter.apply(Event::ViewedFileSaved {
        request,
        result: Ok(PreferencesExportReceipt {
            path: destination,
            bytes: 1234,
            recovery: Vec::new(),
        }),
    });
    let ViewerSaveOutcome::Status(status) = f.outcome() else {
        panic!("expected a status line");
    };
    assert!(status.starts_with("Saved 1"), "{status}");
    assert!(status.contains("copy.png"), "{status}");
    assert!(f.presenter.desktop.viewer_saves.saves.is_empty());
}

#[test]
fn a_cancelled_dialog_says_nothing_and_saves_nothing() {
    let mut f = Fixture::new();
    let picker = f.save_as();
    f.pick(picker, None);
    assert!(f.sent.borrow().is_empty());
    assert!(f.outcomes.borrow().is_empty());
    assert!(f.presenter.desktop.viewer_saves.saves.is_empty());
}

#[test]
fn an_existing_file_is_replaced_only_after_the_viewer_asked() {
    let mut f = Fixture::new();
    let picker = f.save_as();
    f.pick(picker, Some("/saved/copy.png"));
    let (request, ..) = f.sent_save();
    f.presenter.apply(Event::ViewedFileSaved {
        request,
        result: Err(exists("/saved/copy.png")),
    });
    let ViewerSaveOutcome::Replace { question, ticket } = f.outcome() else {
        panic!("expected the question");
    };
    assert_eq!(question, "copy.png already exists. Replace it?");
    let send = f.send();
    f.presenter.answer_viewer_save(ticket, true, &send);
    let (request, destination, overwrite) = f.sent_save();
    assert_eq!(destination, PathBuf::from("/saved/copy.png"));
    assert!(overwrite);
    f.presenter.apply(Event::ViewedFileSaved {
        request,
        result: Ok(PreferencesExportReceipt {
            path: destination,
            bytes: 4,
            recovery: vec![PathBuf::from("/saved/copy (replaced).png")],
        }),
    });
    let ViewerSaveOutcome::Status(status) = f.outcome() else {
        panic!("expected a status line");
    };
    assert!(status.contains("kept as"), "{status}");
    // A second answer to the same question does nothing.
    let send = f.send();
    f.presenter.answer_viewer_save(ticket, true, &send);
    assert!(f.sent.borrow().is_empty());
}

#[test]
fn cancel_keeps_the_existing_file_and_failures_show_on_the_status_line() {
    let mut f = Fixture::new();
    let picker = f.save_as();
    f.pick(picker, Some("/saved/copy.png"));
    let (request, ..) = f.sent_save();
    f.presenter.apply(Event::ViewedFileSaved {
        request,
        result: Err(exists("/saved/copy.png")),
    });
    let ViewerSaveOutcome::Replace { ticket, .. } = f.outcome() else {
        panic!("expected the question");
    };
    let send = f.send();
    f.presenter.answer_viewer_save(ticket, false, &send);
    assert_eq!(f.outcome(), ViewerSaveOutcome::Status("Not saved.".into()));
    assert!(f.sent.borrow().is_empty());

    let picker = f.save_as();
    f.pick(picker, Some("/saved/other.png"));
    let (request, ..) = f.sent_save();
    let denied = FsError::from_io(
        "save viewed file",
        Path::new("/saved/other.png"),
        std::io::Error::new(std::io::ErrorKind::PermissionDenied, "Access is denied."),
    );
    f.presenter.apply(Event::ViewedFileSaved {
        request,
        result: Err(denied),
    });
    let ViewerSaveOutcome::Status(status) = f.outcome() else {
        panic!("expected a status line");
    };
    assert!(status.starts_with("Could not save: "), "{status}");
    assert!(f.presenter.desktop.viewer_saves.saves.is_empty());
}

#[test]
fn a_busy_queue_is_said_on_the_status_line() {
    let mut f = Fixture::new();
    let outcomes = f.outcomes.clone();
    f.presenter.save_viewed_file(
        file(),
        PathPickerOwner::None,
        Rc::new(move |outcome| outcomes.borrow_mut().push(outcome)),
        &|_| false,
    );
    let ViewerSaveOutcome::Status(status) = f.outcome() else {
        panic!("expected a status line");
    };
    assert!(status.contains("busy"), "{status}");
    assert!(f.presenter.desktop.viewer_saves.saves.is_empty());
}

#[test]
fn a_decoded_image_is_offered_in_the_image_formats_as_png_by_default() {
    let f = Fixture::new();
    let sent = f.sent.clone();
    let mut presenter = f.presenter;
    presenter.save_viewed_file(
        ViewedFile {
            name: "holiday.jpg".into(),
            image: Some(midnight_core::ClipboardPixels {
                width: 1,
                height: 1,
                rgba: Arc::new(vec![0, 0, 0, 255]),
            }),
            ..file()
        },
        PathPickerOwner::None,
        Rc::new(|_| {}),
        &move |command| {
            sent.borrow_mut().push(command);
            true
        },
    );
    let Some(Command::PickPath { input, .. }) = f.sent.borrow_mut().pop() else {
        panic!("expected the Save dialog");
    };
    assert_eq!(input.kind, PathPickerKind::ImageSave);
    assert_eq!(
        input.initial_name.as_deref(),
        Some(std::ffi::OsStr::new("holiday.png"))
    );
}
