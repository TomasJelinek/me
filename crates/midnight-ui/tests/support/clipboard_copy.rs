//! Start a regular Copy through the installed clipboard callback.
use midnight_core::{Command, Event, FileClipboard, FileClipboardIntent};
use midnight_ui::MainWindow;
use std::{cell::RefCell, path::PathBuf};

pub fn read_event(window: &MainWindow, commands: &RefCell<Vec<Command>>, source: PathBuf) -> Event {
    let before = commands.borrow().len();
    window.invoke_file_clipboard(1, 1);
    let commands = commands.borrow();
    let (request, destination) = commands[before..]
        .iter()
        .find_map(|command| match command {
            Command::ReadFileClipboard {
                request,
                destination,
            } => Some((*request, destination.clone())),
            _ => None,
        })
        .expect("Paste must request the file clipboard");
    Event::ClipboardFilesRead {
        request,
        destination,
        result: Ok(FileClipboard {
            paths: vec![source],
            intent: FileClipboardIntent::Copy,
        }),
    }
}
