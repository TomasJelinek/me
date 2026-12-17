use super::*;

/// A private temporary folder, removed afterwards.
struct Folder(std::path::PathBuf);
impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "midnight-authorized-content-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn authorized(path: &Path) -> CapturedFile {
    CapturedFile::from_source(Arc::new(AuthorizedFile {
        file: File::open(path).unwrap(),
        name: "notes.txt".into(),
        changed: AtomicBool::new(false),
    }))
    .unwrap()
}

/// The host serves a plugin the authorized file's content through the ordinary bounded
/// reader: bounds, end of file and the captured revision are checked as for a native file.
#[test]
fn an_authorized_file_is_read_through_the_bounded_reader() {
    let folder = Folder::new();
    let path = folder.0.join("notes.txt");
    std::fs::write(&path, b"hello world").unwrap();
    let captured = authorized(&path);
    assert!(
        captured.path().as_os_str().is_empty(),
        "no path reaches a plugin"
    );
    assert!(
        !captured.persistable(),
        "thumbnails of it never reach the disk cache"
    );
    assert_eq!(captured.display_name(), "notes.txt");
    assert_eq!(captured.length(), 11);
    assert_eq!(captured.read_at(6, 100).unwrap(), b"world");
    assert!(captured.read_at(11, 1).unwrap().is_empty());
    assert!(captured.read_at(0, 0).is_err());
    captured.revalidate().unwrap();
    assert!(!captured.changed_since_capture());
    // A change after the capture fails the reads, as for a native capture.
    std::fs::write(&path, b"hello there, world").unwrap();
    assert!(captured.read_at(0, 5).is_err());
    assert!(captured.revalidate().is_err());
    assert!(captured.changed_since_capture());
    captured.release_on_worker().unwrap();
}

/// Without a live authorization that covers the file, the original denial stands and
/// nothing else is tried.
#[test]
fn without_an_authorization_the_denial_stands() {
    let reads = ElevatedReads::default();
    let path = Path::new("/root/secret.txt");
    assert!(!reads.covers(path));
    let Err(unread) = capture(&reads, path, &midnight_core::Cancellation::default()) else {
        panic!("nothing authorizes the read");
    };
    assert_eq!(unread, Unread::NotAuthorized);
    assert_eq!(
        unread.describe("Permission denied".into()),
        "Permission denied"
    );
    assert_eq!(
        Unread::Failed("Access is denied.".into()).describe("Permission denied".into()),
        "Permission denied\nWith authorization: Access is denied."
    );
    let denied: crate::native_content::ThumbnailCapture = Arc::new(|_: &Path, _: &AtomicBool| {
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Permission denied",
        ))
    });
    let wrapped = crate::native_content::capture_with_elevated_reads(denied, reads);
    let Err(error) = wrapped(path, &AtomicBool::new(false)) else {
        panic!("a denied capture without an authorization stays denied");
    };
    // The kind survives, so the thumbnail service does not retry the file.
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(error.to_string(), "Permission denied");
}
