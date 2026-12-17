//! A viewer's Save as (Ctrl+S): the system's Save dialog, opened over the viewer, chooses
//! where a copy of the viewed file goes; the backend saves it (`Command::SaveViewedFile`)
//! without replacing an existing file unless the viewer's "Replace it?" question was
//! answered Replace. Every outcome goes to the viewer's status line.
use super::*;
use midnight_core::{ViewedFile, ViewedFileSaveRequest};
use std::rc::Rc;

/// Saves waiting for the user or the backend, at most this many; the oldest gives way.
const LIMIT: usize = 8;

/// What the viewer that asked shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewerSaveOutcome {
    Status(String),
    /// Ask in the viewer; the answer goes to `Presenter::answer_viewer_save`.
    Replace {
        question: String,
        ticket: DesktopRequestId,
    },
}

pub type ViewerSaveReply = Rc<dyn Fn(ViewerSaveOutcome)>;

#[derive(Default)]
pub(crate) struct State {
    saves: Vec<Save>,
}

struct Save {
    file: ViewedFile,
    reply: ViewerSaveReply,
    step: Step,
}

enum Step {
    Picking(DesktopRequestId),
    /// Chosen; sent with the next sender (`flush_viewer_saves`).
    Ready(DesktopRequestId, PathBuf),
    Saving(DesktopRequestId, PathBuf),
    /// The destination exists; `ticket` names the question asked about it.
    Asking(DesktopRequestId, PathBuf),
}

impl Step {
    fn id(&self) -> DesktopRequestId {
        match self {
            Self::Picking(id) | Self::Ready(id, _) | Self::Saving(id, _) | Self::Asking(id, _) => {
                *id
            }
        }
    }
}

impl Presenter {
    /// Save as in a viewer: ask where, with the viewer (`owner`) as the dialog's parent.
    pub fn save_viewed_file(
        &mut self,
        file: ViewedFile,
        owner: PathPickerOwner,
        reply: ViewerSaveReply,
        send: &dyn Fn(Command) -> bool,
    ) {
        let request = self.desktop.request();
        // A decoded image is offered in every image format, PNG by default; any other file
        // is saved as it is, under the name it has.
        let (kind, name) = if file.image.is_some() {
            let stem = std::path::Path::new(&file.name).file_stem().map_or_else(
                || "image".into(),
                |stem| stem.to_string_lossy().into_owned(),
            );
            (PathPickerKind::ImageSave, format!("{stem}.png"))
        } else {
            (PathPickerKind::ViewedFileSave, file.name.clone())
        };
        let sent = send(Command::PickPath {
            request,
            input: PathPickerRequest {
                kind,
                title: "Save as".into(),
                initial_directory: None,
                initial_name: Some(name.into()),
                owner,
            },
        });
        if !sent {
            self.retired.push(Box::new(file));
            return reply(ViewerSaveOutcome::Status(
                "The file chooser queue is busy. Try Save as again.".into(),
            ));
        }
        let saves = &mut self.desktop.viewer_saves.saves;
        if saves.len() >= LIMIT {
            let oldest = saves.remove(0);
            self.retired.push(Box::new(oldest.file));
        }
        self.desktop.viewer_saves.saves.push(Save {
            file,
            reply,
            step: Step::Picking(request),
        });
    }

    /// The answer to the viewer's "Replace it?" question named `ticket`.
    pub fn answer_viewer_save(
        &mut self,
        ticket: DesktopRequestId,
        replace: bool,
        send: &dyn Fn(Command) -> bool,
    ) {
        let Some(index) = self.viewer_save_index(ticket) else {
            return;
        };
        let Step::Asking(_, destination) = &self.desktop.viewer_saves.saves[index].step else {
            return;
        };
        let destination = destination.clone();
        let save = self.desktop.viewer_saves.saves.remove(index);
        if !replace {
            (save.reply)(ViewerSaveOutcome::Status("Not saved.".into()));
            return self.retired.push(Box::new(save.file));
        }
        self.send_viewer_save(save, destination, true, send);
    }

    fn viewer_save_index(&self, id: DesktopRequestId) -> Option<usize> {
        self.desktop
            .viewer_saves
            .saves
            .iter()
            .position(|save| save.step.id() == id)
    }

    fn send_viewer_save(
        &mut self,
        mut save: Save,
        destination: PathBuf,
        overwrite: bool,
        send: &dyn Fn(Command) -> bool,
    ) {
        let request = self.desktop.request();
        let sent = send(Command::SaveViewedFile(Box::new(ViewedFileSaveRequest {
            request,
            file: save.file.clone(),
            destination: destination.clone(),
            overwrite: FileOverwrite::new(overwrite, self.keep_replaced_files()),
        })));
        if !sent {
            (save.reply)(ViewerSaveOutcome::Status(
                "The save queue is busy. Try Save as again.".into(),
            ));
            return self.retired.push(Box::new(save.file));
        }
        save.step = Step::Saving(request, destination);
        self.desktop.viewer_saves.saves.push(save);
    }

    /// Send the saves whose destination was chosen.
    pub(super) fn flush_viewer_saves(&mut self, send: &dyn Fn(Command) -> bool) {
        let saves = std::mem::take(&mut self.desktop.viewer_saves.saves);
        for save in saves {
            match save.step {
                Step::Ready(_, ref destination) => {
                    let destination = destination.clone();
                    self.send_viewer_save(save, destination, false, send);
                }
                _ => self.desktop.viewer_saves.saves.push(save),
            }
        }
    }

    /// The picker's and the backend's replies to viewers' saves; any other event is
    /// returned.
    pub(super) fn apply_viewer_save(&mut self, event: Event) -> Option<Event> {
        let id = match &event {
            Event::PathPicked { request, .. } | Event::ViewedFileSaved { request, .. } => *request,
            _ => return Some(event),
        };
        let Some(index) = self.viewer_save_index(id) else {
            return match event {
                Event::ViewedFileSaved { result, .. } => {
                    self.retired.push(Box::new(result));
                    None
                }
                event => Some(event),
            };
        };
        let mut save = self.desktop.viewer_saves.saves.remove(index);
        match (event, save.step) {
            (Event::PathPicked { result, .. }, Step::Picking(_)) => match result {
                // Cancelled: nothing to say.
                Ok(None) => self.retired.push(Box::new(save.file)),
                Ok(Some(destination)) => {
                    save.step = Step::Ready(id, destination);
                    self.desktop.viewer_saves.saves.insert(index, save);
                }
                Err(error) => {
                    (save.reply)(ViewerSaveOutcome::Status(format!(
                        "Could not choose where to save: {}",
                        crate::error_presentation::describe(&error)
                    )));
                    self.retired.push(Box::new((save.file, error)));
                }
            },
            (Event::ViewedFileSaved { result, .. }, Step::Saving(_, destination)) => {
                self.viewer_file_saved(save.file, save.reply, destination, result);
            }
            (event, step) => {
                // A reply of another step of this save cannot arrive; keep the save.
                self.desktop.viewer_saves.saves.insert(
                    index,
                    Save {
                        file: save.file,
                        reply: save.reply,
                        step,
                    },
                );
                self.retired.push(Box::new(event));
            }
        }
        None
    }

    fn viewer_file_saved(
        &mut self,
        file: ViewedFile,
        reply: ViewerSaveReply,
        destination: PathBuf,
        result: Result<PreferencesExportReceipt, FsError>,
    ) {
        let shown = |path: &Path| crate::shown_text(&path.to_string_lossy()).to_string();
        match result {
            Ok(receipt) => {
                let mut message = format!(
                    "Saved {} bytes to {}.",
                    self.number_locale.format_u64(receipt.bytes),
                    shown(&receipt.path)
                );
                for recovery in &receipt.recovery {
                    message.push_str(&format!(
                        " The replaced file was kept as {}.",
                        shown(recovery)
                    ));
                }
                reply(ViewerSaveOutcome::Status(message));
                self.retired.push(Box::new(file));
            }
            Err(error) if error.kind == std::io::ErrorKind::AlreadyExists => {
                let ticket = self.desktop.request();
                let name = destination
                    .file_name()
                    .map_or_else(|| shown(&destination), |name| shown(Path::new(name)));
                reply(ViewerSaveOutcome::Replace {
                    question: format!("{name} already exists. Replace it?"),
                    ticket,
                });
                self.retired.push(Box::new(error));
                self.desktop.viewer_saves.saves.push(Save {
                    file,
                    reply,
                    step: Step::Asking(ticket, destination),
                });
            }
            Err(error) => {
                reply(ViewerSaveOutcome::Status(format!(
                    "Could not save: {}",
                    crate::error_presentation::describe(&error)
                )));
                self.retired.push(Box::new((file, error)));
            }
        }
    }
}

#[cfg(test)]
#[path = "viewer_save_tests.rs"]
mod tests;
