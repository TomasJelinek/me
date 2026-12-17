//! A viewer's Paste (Ctrl+V) and Save as (Ctrl+S), which the main window does for it
//! (`midnight_viewer_ui::ViewerHostRequest`):
//!
//! - Paste reads the clipboard's image on the backend. A viewer of it opens where the
//!   viewer that asked is, which then closes, as PictView's Paste replaces the shown
//!   image. Without an image, the viewer that asked stays and its status line says why.
//! - Save as asks where to save a copy of the viewed file in the system's Save dialog over
//!   the viewer, and saves it on the backend. The viewer asks whether to replace an
//!   existing file, and its status line shows how the save ended.
use super::{Command, MainWindow, Presenter, ViewerWindows, open_placed};
use midnight_core::PathPickerOwner;
use midnight_ui::{ViewerSaveOutcome, ViewerSaveReply};
use midnight_viewer_ui::{ViewerHandle, ViewerHostRequest};
use slint::ComponentHandle;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

/// Install the viewers' listener. The returned callback opens a pasted viewer once the
/// image was read; the main window's refresh calls it.
pub(super) fn install(
    window: &MainWindow,
    presenter: &Rc<RefCell<Presenter>>,
    commands: &Rc<dyn Fn(Command) -> bool>,
    viewers: &Rc<ViewerWindows>,
) -> impl Fn() + use<> {
    // The viewer whose Paste waits for the clipboard; a newer Paste replaces it.
    let pasting: Rc<RefCell<Option<ViewerHandle>>> = Rc::default();
    let (state, sender, weak, asking) = (
        presenter.clone(),
        commands.clone(),
        window.as_weak(),
        pasting.clone(),
    );
    viewers.set_host_listener(Rc::new(move |request, handle| {
        // A viewer's key or its worker's answer, never inside a Presenter borrow.
        let Ok(mut presenter) = state.try_borrow_mut() else {
            return handle.status("The main window is busy. Try again.".into());
        };
        match request {
            ViewerHostRequest::Paste => match presenter.paste_clipboard_image(sender.as_ref()) {
                Ok(()) => drop(asking.replace(Some(handle))),
                Err(message) => handle.status(message),
            },
            ViewerHostRequest::CopyImage(pixels) => {
                let handle = handle.clone();
                let reply: Rc<dyn Fn(String)> = Rc::new(move |text| handle.status(text));
                presenter.copy_viewer_image(pixels, reply, sender.as_ref());
            }
            ViewerHostRequest::SaveAs(file) => {
                let owner = handle
                    .window()
                    .and_then(|viewer| viewer.upgrade())
                    .map_or(PathPickerOwner::None, |viewer| {
                        midnight_ui::native_path_picker_owner(viewer.window())
                    });
                let reply = save_reply(&state, &sender, &weak, handle);
                presenter.save_viewed_file(file, owner, reply, sender.as_ref());
            }
        }
        drop(presenter);
        if let Some(main) = weak.upgrade() {
            midnight_ui::refresh(&main, &state.borrow());
        }
    }));
    // Refresh runs inside a Presenter borrow: open after it returns.
    let scheduled = Rc::new(Cell::new(false));
    let (state, sender, weak, manager) = (
        presenter.clone(),
        commands.clone(),
        window.as_weak(),
        Rc::downgrade(viewers),
    );
    move || {
        if scheduled.replace(true) {
            return;
        }
        let (scheduled, state, sender, weak, manager, pasting) = (
            scheduled.clone(),
            state.clone(),
            sender.clone(),
            weak.clone(),
            manager.clone(),
            pasting.clone(),
        );
        slint::Timer::single_shot(Duration::ZERO, move || {
            scheduled.set(false);
            let (Some(window), Some(manager)) = (weak.upgrade(), manager.upgrade()) else {
                return;
            };
            let Some(outcome) = state.borrow_mut().take_pasted_viewer() else {
                return;
            };
            // A viewer that asked and was closed meanwhile has nothing to replace.
            let Some(handle) = pasting.borrow_mut().take() else {
                return;
            };
            match (outcome, handle.placement()) {
                (Ok(launch), Some(placement)) => {
                    match open_placed(
                        &window, &state, &sender, &manager, launch, None, None, placement,
                    ) {
                        Ok(()) => handle.close(),
                        Err(error) => handle.status(error),
                    }
                }
                (Err(message), _) => handle.status(message),
                (Ok(_), None) => {}
            }
        });
    }
}

/// How a viewer's Save as ends, or its question, in that viewer.
fn save_reply(
    presenter: &Rc<RefCell<Presenter>>,
    commands: &Rc<dyn Fn(Command) -> bool>,
    window: &slint::Weak<MainWindow>,
    handle: ViewerHandle,
) -> ViewerSaveReply {
    let (state, sender, weak) = (presenter.clone(), commands.clone(), window.clone());
    Rc::new(move |outcome| match outcome {
        ViewerSaveOutcome::Status(text) => handle.status(text),
        ViewerSaveOutcome::Replace { question, ticket } => {
            let (state, sender, weak) = (state.clone(), sender.clone(), weak.clone());
            handle.ask(
                question,
                Box::new(move |replace| {
                    // A button or Escape in the viewer, never inside a Presenter borrow.
                    let Ok(mut presenter) = state.try_borrow_mut() else {
                        return;
                    };
                    presenter.answer_viewer_save(ticket, replace, sender.as_ref());
                    drop(presenter);
                    if let Some(main) = weak.upgrade() {
                        midnight_ui::refresh(&main, &state.borrow());
                    }
                }),
            );
        }
    })
}
