//! View image from clipboard: the image opens in the image viewer as a generated file that
//! no panel, folder or other file stands behind. A viewer's Paste (Ctrl+V) reads it the
//! same way, for a viewer that replaces the one that asked; its outcome goes to that
//! viewer's status line instead of a notice. An image viewer's Copy (Ctrl+C) puts the
//! shown image on the clipboard, and its outcome also goes to that viewer's status line.
use super::*;
use std::rc::Rc;

const TITLE: &str = "View image from clipboard";
const IMAGE_VIEWER: &str = "midnight.viewer.image";
/// Image copies whose outcome a viewer still waits for; an older one is forgotten.
const COPIES: usize = 8;

/// Where an image viewer's Copy shows how it ended: that viewer's status line.
pub type ViewerCopyReply = Rc<dyn Fn(String)>;

/// Kept in the path paste state, beside the other clipboard read.
#[derive(Default)]
pub(crate) struct State {
    /// The read in progress, and whether a viewer's Paste asked for it; a newer request
    /// supersedes it.
    pending: Option<(DesktopRequestId, bool)>,
    /// The viewer to open, until the main window takes it.
    ready: Option<ViewerLaunch>,
    /// For a viewer's Paste: the viewer that replaces it, or why there is none.
    pasted: Option<Result<ViewerLaunch, String>>,
}

impl Presenter {
    /// Read the clipboard's image on the backend; the viewer opens when it arrives.
    pub fn request_clipboard_image(&mut self, send: &dyn Fn(Command) -> bool) {
        if let Err(message) = self.read_clipboard_image(false, send) {
            self.desktop.report(TITLE, message);
        }
    }

    /// A viewer's Paste: the clipboard's image for a viewer in its place
    /// (`take_pasted_viewer`). Err is the viewer's status line.
    pub fn paste_clipboard_image(&mut self, send: &dyn Fn(Command) -> bool) -> Result<(), String> {
        self.read_clipboard_image(true, send)
    }

    /// An image viewer's Copy: its pixels go to the clipboard on the backend, which
    /// encodes them; `reply` hears how it ended.
    pub fn copy_viewer_image(
        &mut self,
        image: midnight_core::ClipboardPixels,
        reply: ViewerCopyReply,
        send: &dyn Fn(Command) -> bool,
    ) {
        let request = self.desktop.request();
        if !send(Command::CopyImage { request, image }) {
            return reply("The clipboard queue is busy. Try copying again.".into());
        }
        let copies = &mut self.desktop.viewer_copies;
        if copies.len() >= COPIES {
            copies.remove(0);
        }
        copies.push((request, reply));
    }

    /// The outcome of an image viewer's Copy, told to that viewer. False for any other
    /// request.
    pub(super) fn viewer_image_copied(
        &mut self,
        request: DesktopRequestId,
        result: &Result<DesktopActionResult, FsError>,
    ) -> bool {
        let copies = &mut self.desktop.viewer_copies;
        let Some(index) = copies.iter().position(|(id, _)| *id == request) else {
            return false;
        };
        let (_, reply) = copies.remove(index);
        reply(match result {
            Ok(_) => "Image copied to the clipboard.".into(),
            Err(error) => format!(
                "Could not copy the image: {}",
                crate::error_presentation::describe(error)
            ),
        });
        true
    }

    fn read_clipboard_image(
        &mut self,
        paste: bool,
        send: &dyn Fn(Command) -> bool,
    ) -> Result<(), String> {
        let id = self.desktop.request();
        if !send(Command::ReadClipboardImage { request: id }) {
            return Err("The clipboard queue is busy. Try again.".into());
        }
        self.path_paste.image.pending = Some((id, paste));
        Ok(())
    }

    /// The clipboard reads' and viewers' saves' replies, applied here; any other event is
    /// returned.
    pub(super) fn apply_clipboard_reads(&mut self, event: Event) -> Option<Event> {
        match self.apply_viewer_save(event)? {
            Event::PathClipboardTextRead { request, result } => {
                self.apply_path_paste(request, result)
            }
            Event::ClipboardImageRead { request, result } => {
                self.apply_clipboard_image(request, result)
            }
            event => return Some(event),
        }
        None
    }

    fn apply_clipboard_image(
        &mut self,
        request: DesktopRequestId,
        result: Result<ClipboardImageView, FsError>,
    ) {
        let Some((_, paste)) = self
            .path_paste
            .image
            .pending
            .take_if(|(pending, _)| *pending == request)
        else {
            self.retired.push(Box::new(result));
            return;
        };
        let launch = self.clipboard_viewer(result);
        let state = &mut self.path_paste.image;
        let previous = match launch {
            Ok(launch) if !paste => state.ready.replace(launch),
            Err(message) if !paste => {
                self.desktop.report(TITLE, message);
                None
            }
            outcome => state.pasted.replace(outcome).and_then(Result::ok),
        };
        self.retired.push(Box::new(previous));
    }

    /// The image viewer for the read image, or why there is none.
    fn clipboard_viewer(
        &mut self,
        result: Result<ClipboardImageView, FsError>,
    ) -> Result<ViewerLaunch, String> {
        let image = result.map_err(|error| crate::error_presentation::describe(&error))?;
        let Some(disabled_plugins) = self.viewer_plugins.startup_disabled.clone() else {
            self.retired.push(Box::new(image));
            return Err(self.viewer_plugins.policy_unavailable().into());
        };
        // Any other viewer would show the image's bytes as text.
        if disabled_plugins.iter().any(|id| id == IMAGE_VIEWER) {
            self.retired.push(Box::new(image));
            return Err("The image viewer is turned off in Options, Plugins.".into());
        }
        Ok(ViewerLaunch {
            find: None,
            // The default associations: a user's choice of viewer for .png or .bmp files
            // does not apply to the clipboard, which only the image viewer shows.
            associations: Arc::default(),
            tree: None,
            generated: Some(image.content),
            preferences: Arc::new(self.preferences.values.viewer.clone()),
            archive: None,
            // No panel entries: Insert and the next or previous (selected) file commands
            // have no source to act on.
            entries: Arc::from([]),
            view: Arc::new(DirectoryIndex::default()),
            focused: PathBuf::from(image.name),
            basic: false,
            disabled_plugins,
        })
    }

    /// The clipboard image's viewer, once its image was read.
    pub fn take_clipboard_viewer(&mut self) -> Option<ViewerLaunch> {
        self.path_paste.image.ready.take()
    }

    /// A viewer's Paste, once its image was read: the viewer that replaces it, or the
    /// status line that says why there is none.
    pub fn take_pasted_viewer(&mut self) -> Option<Result<ViewerLaunch, String>> {
        self.path_paste.image.pasted.take()
    }
}

#[cfg(test)]
#[path = "clipboard_image_tests.rs"]
mod tests;
