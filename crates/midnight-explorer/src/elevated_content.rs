//! Content of files that this process may not open itself but a live authorization covers
//! (**Retry with authorization**): the authorization helper opens the file as root (Linux) or
//! with administrator rights (Windows) and hands this process a read-only descriptor or
//! handle (`midnight_engine::ElevatedReads`). This host reads through it and serves plugins
//! the content through the ordinary bounded reader (`CapturedFile::from_source`, as archive
//! members are served); no plugin receives the descriptor, a path or the elevated rights.
use midnight_engine::ElevatedReads;
use midnight_plugin_host::{CapturedFile, ContentSource, Error};
use std::{
    fs::File,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// The file behind one authorized descriptor or handle. Its revision is the file's length
/// and modification time (and on Linux its identity; the handle itself pins it on
/// Windows), so a later read of a file that was changed fails as a native read does; a
/// change of the change time alone is accepted, as for viewers (VIEW-05).
#[derive(Debug)]
struct AuthorizedFile {
    file: File,
    name: String,
    /// Set once a read or validation saw another revision than the capture's.
    changed: AtomicBool,
}

impl AuthorizedFile {
    /// The revision as bytes after the platform's tag, with the file's length first.
    #[cfg(unix)]
    fn revision(&self) -> Option<(u64, Vec<u8>)> {
        use std::os::unix::fs::MetadataExt;
        let metadata = self.file.metadata().ok()?;
        metadata.is_file().then(|| {
            let mut version = b"authorized-linux-1".to_vec();
            for value in [metadata.dev(), metadata.ino(), metadata.len()] {
                version.extend_from_slice(&value.to_le_bytes());
            }
            version.extend_from_slice(&metadata.mtime().to_le_bytes());
            version.extend_from_slice(&metadata.mtime_nsec().to_le_bytes());
            (metadata.len(), version)
        })
    }

    #[cfg(windows)]
    fn revision(&self) -> Option<(u64, Vec<u8>)> {
        use std::os::windows::fs::MetadataExt;
        let metadata = self.file.metadata().ok()?;
        metadata.is_file().then(|| {
            let mut version = b"authorized-windows-1".to_vec();
            version.extend_from_slice(&metadata.file_size().to_le_bytes());
            version.extend_from_slice(&metadata.last_write_time().to_le_bytes());
            (metadata.file_size(), version)
        })
    }

    /// Fill `bytes` from `offset`; the end of the file is an error.
    #[cfg(unix)]
    fn read_exact_at(&self, bytes: &mut [u8], offset: u64) -> std::io::Result<()> {
        std::os::unix::fs::FileExt::read_exact_at(&self.file, bytes, offset)
    }

    #[cfg(windows)]
    fn read_exact_at(&self, mut bytes: &mut [u8], mut offset: u64) -> std::io::Result<()> {
        use std::os::windows::fs::FileExt;
        while !bytes.is_empty() {
            match self.file.seek_read(bytes, offset) {
                Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                Ok(read) => {
                    bytes = &mut bytes[read..];
                    offset += read as u64;
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

impl ContentSource for AuthorizedFile {
    fn length(&self) -> u64 {
        self.revision().map_or(0, |(length, _)| length)
    }

    fn display_name(&self) -> String {
        self.name.clone()
    }

    fn version(&self) -> Vec<u8> {
        self.revision()
            .map_or_else(Vec::new, |(_, version)| version)
    }

    fn validate(&self) -> Result<(), Error> {
        self.revision().map(drop).ok_or_else(unreadable)
    }

    fn read_at(&self, offset: u64, length: u32) -> Result<Vec<u8>, Error> {
        let mut bytes = vec![0; length as usize];
        self.read_exact_at(&mut bytes, offset)
            .map_err(|error| Error(format!("Authorized read failed: {error}")))?;
        Ok(bytes)
    }

    fn read_checked(
        &self,
        offset: u64,
        length: u32,
        expected_length: u64,
        expected_version: &[u8],
    ) -> Result<Vec<u8>, Error> {
        // One metadata query per check: on a network share each one is a round trip.
        let unchanged = || {
            let (length, version) = self.revision().ok_or_else(unreadable)?;
            if length != expected_length || version != expected_version {
                self.changed.store(true, Ordering::Release);
                return Err(Error(
                    "Source changed since capture (LiveValidated revision)".into(),
                ));
            }
            Ok(())
        };
        unchanged()?;
        let bytes = self.read_at(offset, length)?;
        unchanged()?;
        Ok(bytes)
    }

    fn changed_since_capture(&self) -> bool {
        self.changed.load(Ordering::Acquire)
    }

    /// Thumbnails of such a file stay in memory: they must not outlive the authorization.
    fn persistable(&self) -> bool {
        false
    }

    /// Closing a regular file's descriptor needs no confirmation.
    fn release_on_worker(self: Arc<Self>) -> Result<(), Error> {
        drop(self);
        Ok(())
    }
}

/// The error of a validation or checked read whose file no longer has a revision.
fn unreadable() -> Error {
    Error("The authorized file can no longer be read".into())
}

/// Why [`capture`] read nothing.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Unread {
    /// No live authorization covers the file: this process's own denial stands.
    NotAuthorized,
    /// An authorization covers the file, and opening or capturing it failed for this reason.
    Failed(String),
}

impl Unread {
    /// What a capture that this process's own read `denied` reports: the denial, followed
    /// by the authorized read's reason when there was one.
    pub(crate) fn describe(self, denied: String) -> String {
        match self {
            Self::NotAuthorized => denied,
            Self::Failed(reason) => format!("{denied}\nWith authorization: {reason}"),
        }
    }
}

/// The content of `path` through a live authorization, after this process's own capture
/// was denied.
pub(crate) fn capture(
    reads: &ElevatedReads,
    path: &Path,
    cancel: &midnight_core::Cancellation,
) -> Result<CapturedFile, Unread> {
    let file = match reads.open_file(path, cancel) {
        None => return Err(Unread::NotAuthorized),
        Some(Err(error)) => return Err(Unread::Failed(error.to_string())),
        Some(Ok(file)) => file,
    };
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned();
    CapturedFile::from_source(Arc::new(AuthorizedFile {
        file,
        name,
        changed: AtomicBool::new(false),
    }))
    .map_err(|error| Unread::Failed(error.0))
}

#[cfg(test)]
#[path = "elevated_content_tests.rs"]
mod tests;
