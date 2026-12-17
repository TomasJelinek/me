//! Rename and permanent Delete with root permission (Linux), tried when the plain change was
//! denied: the job asks the system for permission (its own prompt is the question) and
//! repeats the change through an elevated change session. A session serves the job's later
//! denials in the same folder and the folders inside it while it lives (5 minutes idle, 30
//! minutes in all); a later denial after it expired asks again. A prompt that was dismissed
//! or failed is not shown again for the job.
use midnight_core::{
    Cancellation, ElevatedChangeSession, ElevatedDirectoryService, ElevationAvailability, FsError,
};
use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

/// One job's use of root permission.
pub(crate) struct Authorization {
    service: Option<Arc<dyn ElevatedDirectoryService>>,
    session: Option<Box<dyn ElevatedChangeSession>>,
    /// Permission was refused, could not be asked for, or failed: not asked again.
    given_up: bool,
}

impl Authorization {
    pub(crate) fn new(service: Option<Arc<dyn ElevatedDirectoryService>>) -> Self {
        Self {
            service: service.filter(|service| service.changes_supported()),
            session: None,
            given_up: false,
        }
    }

    /// Whether `error` is a denial that root permission may overcome, and this job may still
    /// ask for it.
    pub(crate) fn applies(&self, error: &FsError) -> bool {
        self.service.is_some()
            && !self.given_up
            && error.kind == io::ErrorKind::PermissionDenied
            && !error.is_outside_authorization()
    }

    /// Delete `path` permanently with root permission. `denied` is the plain attempt's error.
    pub(crate) fn delete(
        &mut self,
        path: &Path,
        denied: &FsError,
        cancel: &Cancellation,
    ) -> Result<(), FsError> {
        let session = self.session_for(path, denied, cancel)?;
        session
            .delete(path, cancel)
            .map_err(|error| with_root(denied, &error))
    }

    /// Give `path` the name `name` with root permission; the renamed item's path.
    pub(crate) fn rename(
        &mut self,
        path: &Path,
        name: &OsStr,
        denied: &FsError,
        cancel: &Cancellation,
    ) -> Result<PathBuf, FsError> {
        let session = self.session_for(path, denied, cancel)?;
        session
            .rename(path, name, cancel)
            .map(|()| path.with_file_name(name))
            .map_err(|error| with_root(denied, &error))
    }

    /// A live session that covers `path`'s folder, asking for one when there is none.
    fn session_for(
        &mut self,
        path: &Path,
        denied: &FsError,
        cancel: &Cancellation,
    ) -> Result<&dyn ElevatedChangeSession, FsError> {
        let folder = path
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty());
        let (Some(service), Some(folder)) = (self.service.clone(), folder) else {
            return Err(denied.clone());
        };
        let covered = self
            .session
            .as_ref()
            .is_some_and(|session| session.is_live() && within(session.root(), folder));
        if !covered {
            self.session = None;
            if self.given_up {
                return Err(denied.clone());
            }
            if let ElevationAvailability::Unavailable { reason, .. } = service.availability() {
                self.given_up = true;
                // The reason is worded for a folder that could not be opened.
                let reason = reason.replacen("Opening it needs", "Changing it needs", 1);
                return Err(with_note(denied, &reason));
            }
            match service.open_change_session(folder, cancel) {
                Ok(Some(session)) => self.session = Some(session),
                Ok(None) => {
                    self.given_up = true;
                    return Err(denied.clone());
                }
                Err(error) => {
                    // Dismissed, refused or failed: the job does not ask again.
                    self.given_up = true;
                    return Err(with_note(
                        denied,
                        &format!("Root permission was not given: {}", error.message),
                    ));
                }
            }
        }
        Ok(self
            .session
            .as_deref()
            .expect("a session covers the folder"))
    }
}

/// Whether `path` is `root` or below it through plain names: the helper decides again on
/// the folder it opens.
fn within(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root).is_ok_and(|rest| {
        rest.components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
    })
}

/// `denied` with what the attempt with root permission reported.
fn with_root(denied: &FsError, error: &FsError) -> FsError {
    let mut failed = error.clone();
    failed.message = format!(
        "{}\nWith root permission it failed too: {}",
        denied.message, error.message
    );
    failed
}

fn with_note(denied: &FsError, note: &str) -> FsError {
    let mut failed = denied.clone();
    failed.message = format!("{}\n{note}", denied.message);
    failed
}

#[cfg(test)]
#[path = "elevated_changes_tests.rs"]
mod tests;
