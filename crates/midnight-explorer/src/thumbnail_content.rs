//! Compose deferred backend captures from typed presentation snapshots.
use midnight_core::{StorageKind, StorageService};
use midnight_thumbnail_host::{archive_source::ArchiveThumbnailSource, service};
use midnight_ui::{ThumbnailContent, ThumbnailTarget};
use std::{
    io,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

type StorageQuery = Arc<dyn Fn(&Path) -> StorageKind + Send + Sync>;

pub(super) struct Factory {
    pub(super) native: crate::native_content::ThumbnailCapture,
    pub(super) storage: StorageQuery,
}

impl Factory {
    pub(super) fn installed(
        filesystem: Arc<midnight_native_filesystem_host::InstalledProvider>,
    ) -> Self {
        Self {
            // As viewers: a file whose change time alone moved still reads (WIN-11).
            native: crate::native_content::thumbnail_factory(filesystem.clone()),
            storage: Arc::new(move |path| filesystem.storage_kind(path).unwrap_or_default()),
        }
    }

    /// Thumbnails of files in a folder listed with authorization read them through it.
    pub(super) fn with_elevated_reads(self, reads: midnight_engine::ElevatedReads) -> Self {
        Self {
            native: crate::native_content::capture_with_elevated_reads(self.native, reads),
            ..self
        }
    }

    /// Copies bounded metadata only. Every filesystem query is deferred to the capture closure.
    pub(super) fn target(
        &self,
        row: &ThumbnailTarget,
        token: u64,
        edge: u32,
    ) -> Option<service::Target> {
        let (identity, extension, confirmed_ssd, capture) = match &row.content {
            ThumbnailContent::ExecutableIcon(_) | ThumbnailContent::FileIcon(_) => return None,
            ThumbnailContent::Native(path) | ThumbnailContent::LocalOnly(path) => {
                let mut capture = crate::native_content::thumbnail(
                    self.native.clone(),
                    path.clone(),
                    row.confirmed_ssd,
                );
                if matches!(row.content, ThumbnailContent::LocalOnly(_)) {
                    let storage = self.storage.clone();
                    let folder = path.parent()?.to_owned();
                    capture = Arc::new(move |cancel| {
                        check_cancel(cancel)?;
                        let local = storage(&folder).is_local();
                        check_cancel(cancel)?;
                        if !local {
                            return Err(io::Error::new(
                                io::ErrorKind::PermissionDenied,
                                "Previews require permission for network or unknown storage",
                            ));
                        }
                        capture(cancel)
                    });
                }
                (
                    path.as_os_str().as_encoded_bytes().to_vec(),
                    path.extension()
                        .and_then(|suffix| suffix.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase(),
                    row.confirmed_ssd,
                    capture,
                )
            }
            ThumbnailContent::Archive {
                mount,
                node,
                address,
                network_allowed,
            } => {
                let source = ArchiveThumbnailSource {
                    mount: mount.clone(),
                    node: node.clone(),
                    source_version: address.source_version.clone(),
                }
                .capture();
                let address = address.clone();
                let mount = mount.clone();
                let storage = self.storage.clone();
                let network_allowed = *network_allowed;
                let capture: service::Capture = Arc::new(move |cancel| {
                    check_cancel(cancel)?;
                    address.validate().map_err(io::Error::other)?;
                    // A restored archive/Hot Path may live on a different device than the
                    // previous native panel. Never inherit that panel's cached SSD hint.
                    // Only positively local storage (a local disk of unknown media type
                    // included) is read without the network permission.
                    if !network_allowed {
                        mount.validate().map_err(io::Error::other)?;
                        let kind = mount
                            .native_container_locator()
                            .map_or(StorageKind::Unknown, |path| storage(path));
                        if !kind.is_local() {
                            return Err(io::Error::new(
                                io::ErrorKind::PermissionDenied,
                                "Archive previews require permission for network or unknown storage",
                            ));
                        }
                    }
                    check_cancel(cancel)?;
                    source(cancel)
                });
                (
                    // The source supplies an independently validated persistent identity,
                    // including provider implementation, container revision and member ID.
                    b"archive-preview-v1".to_vec(),
                    raw_extension(&node.raw_name),
                    // Member captures consult the archive provider: never shared admission.
                    false,
                    capture,
                )
            }
        };
        Some(service::Target {
            token,
            edge,
            identity,
            extension,
            selected: row.selected,
            hovered: row.hovered,
            confirmed_ssd,
            capture,
        })
    }
}

fn raw_extension(name: &[u8]) -> String {
    name.iter()
        .rposition(|byte| *byte == b'.')
        .and_then(|dot| std::str::from_utf8(&name[dot + 1..]).ok())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err(io::ErrorKind::Interrupted.into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
#[path = "thumbnail_content_tests.rs"]
mod tests;
