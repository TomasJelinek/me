//! Backend-only discovery and supervision of persistent restricted image-viewer processes.
#![forbid(unsafe_code)]

pub use midnight_image_viewer_api::{
    CaptureTime, DocumentMetadata, Exif, ExifText, Frame, GpsPosition, MAX_DECODED_BYTES,
    MAX_DECODED_EDGE, MAX_EDGE, MAX_PIXELS, Metadata, Ratio, SignedRatio, Viewport,
};
mod providers;
pub use providers::{Discovery, Provider, discover, discover_with_diagnostics};
mod raster_reply;
mod session;
pub use session::{ImageSession, Source};
mod startup;
pub use startup::{CleanupStatus, PreparedImageWorker, cleanup_status};

/// Discovery validates a plugin installation and every ancestor of it. A fixture root
/// below a checkout whose ancestors other accounts may change (for example a secondary
/// drive with the default ACL) can never pass, so say how to provide a private root
/// instead of failing later inside discovery.
#[cfg(test)]
fn require_private_fixture_root(root: &std::path::Path) {
    if let Err(error) = midnight_plugin_host::validate_plugin_path(root) {
        panic!(
            "plugin fixture root {} is not private ({error}); set HOST_TEST_INSTALL_ROOT to a \
             directory that only your account, SYSTEM and Administrators (Linux: only your \
             account or root) can change, with private ancestors; see docs/developer/test-execution.md",
            root.display()
        );
    }
}
