//! Save as (Ctrl+S): the shown file's bytes go to the host, which asks where to save them
//! and publishes them on its backend (`Command::SaveViewedFile`). An image goes with its
//! decoded pixels, so that the host can offer the image formats. They are read from the
//! identity the viewer captured when the file opened, in bounded pieces, so a file that
//! changes before it is saved fails the save instead of saving other content. This
//! worker does no I/O for it.
use super::*;
use midnight_plugin_host::CapturedFile;
use std::io;

#[cfg(test)]
#[path = "worker_save_tests.rs"]
mod tests;

/// One read of the saved file: the broker's largest.
const PIECE: usize = viewer::MAX_PAGE_BYTES;

/// The shown file, `files[current]`, as Save as hands it over; or why there is none.
pub(super) fn viewed_file(
    captured: Option<&(usize, crate::capture::Captured)>,
    current: usize,
) -> Result<ViewedFile, String> {
    let file = match captured {
        Some((index, Ok(file))) if *index == current => file,
        Some((index, Err(error))) if *index == current => {
            return Err(format!("This file cannot be saved: {error}"));
        }
        _ => return Err("The file is still opening. Save it once it shows.".into()),
    };
    let shown = file.display_name();
    // A provider names an archive member by its path inside the archive.
    let name = std::path::Path::new(&shown)
        .file_name()
        .map_or(shown.clone(), |name| name.to_string_lossy().into_owned());
    Ok(ViewedFile {
        name,
        content: Arc::new(Saved(file.clone())),
        image: None,
    })
}

/// The captured file, read for the host's save.
#[derive(Debug)]
struct Saved(CapturedFile);

impl GeneratedTextSource for Saved {
    fn length(&self) -> u64 {
        self.0.length()
    }

    fn read_at(&self, offset: u64, output: &mut [u8]) -> io::Result<usize> {
        let wanted = output.len().min(PIECE);
        if wanted == 0 || offset >= self.0.length() {
            return Ok(0);
        }
        let bytes = self
            .0
            .read_at(offset, wanted as u32)
            .map_err(|error| io::Error::other(error.0))?;
        if bytes.len() > wanted {
            return Err(io::Error::other("The file returned more than was asked."));
        }
        output[..bytes.len()].copy_from_slice(&bytes);
        Ok(bytes.len())
    }
}

impl Worker {
    /// Save as: the shown file for the host, or a status line saying why there is none.
    pub(super) fn save_as(&mut self, output: &Mailbox) {
        // An image shown whole is saved from its decoded pixels too, so that Save as can
        // offer the image formats: they come from the same render as Copy's.
        if let Some(image) = &mut self.image
            && !image.document
            && !image.pages.is_empty()
        {
            image.save = true;
            self.dirty = true;
            return;
        }
        match viewed_file(self.captured.as_ref(), self.current) {
            Ok(file) => output.put(ViewerOutput::Save(file)),
            Err(reason) => self.status(reason, output),
        }
    }
}
