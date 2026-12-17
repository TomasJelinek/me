//! Presence hints do not issue child identities or retain irrelevant file rows.
use super::{NativeProvider, ProviderError, check_cancel, native_location};
use midnight_core::{Cancellation, EntryKind};
use std::path::Path;

impl NativeProvider {
    /// `link`: `directory` is a directory link, which a denied Windows compatibility
    /// junction probes through its target (`browse_listing`).
    #[cfg(test)]
    pub(crate) fn has_subfolders(
        &self,
        directory: &Path,
        link: bool,
        cancel: &Cancellation,
    ) -> Result<bool, ProviderError> {
        self.probe_subfolders(directory, link, cancel)
            .map_err(|(error, _)| error)
    }

    /// [`Self::has_subfolders`], whose failure also says whether this process's listing was
    /// denied for lack of permission (the only failure an authorization may answer).
    pub(crate) fn probe_subfolders(
        &self,
        directory: &Path,
        link: bool,
        cancel: &Cancellation,
    ) -> Result<bool, (ProviderError, bool)> {
        let plain = |error| (error, false);
        check_cancel(cancel).map_err(plain)?;
        native_location(directory).map_err(plain)?;
        let mut present = false;
        let mut failure = None;
        let result = crate::providers::browse_listing::read_browse_directory(
            self.filesystem.as_ref(),
            directory,
            link,
            cancel,
            &mut |entry| {
                if present || failure.is_some() {
                    return false;
                }
                if cancel.is_cancelled() {
                    failure = Some(ProviderError::Cancelled);
                    return false;
                }
                let valid = entry.native_path().is_some_and(|path| {
                    path.is_absolute()
                        && path.parent() == Some(directory)
                        && path.file_name().is_some_and(|name| name == entry.name)
                        && !path.as_os_str().as_encoded_bytes().contains(&0)
                });
                if !valid {
                    failure = Some(ProviderError::InvalidResponse(
                        "native presence entry outside its directory",
                    ));
                    return false;
                }
                present = matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink);
                !present
            },
        );
        check_cancel(cancel).map_err(plain)?;
        if let Some(error) = failure {
            return Err(plain(error));
        }
        result.map_err(|error| {
            (
                ProviderError::Failed(format!(
                    "{error}\nNative path: {:?}\nError kind: {:?}",
                    error.path, error.kind,
                )),
                error.kind == std::io::ErrorKind::PermissionDenied,
            )
        })?;
        Ok(present)
    }
}

#[cfg(test)]
#[path = "native_presence_tests.rs"]
mod tests;
