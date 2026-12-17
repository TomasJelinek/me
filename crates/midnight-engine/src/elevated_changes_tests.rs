use super::*;

fn error(kind: io::ErrorKind) -> FsError {
    FsError::from_io("mutate entry", Path::new("/data/item"), kind.into())
}

#[test]
fn only_denials_are_tried_with_root_permission() {
    let none = Authorization::new(None);
    assert!(!none.applies(&error(io::ErrorKind::PermissionDenied)));
    // A service whose changes are not supported (Windows) is dropped.
    struct Listing;
    impl ElevatedDirectoryService for Listing {
        fn read_directory(
            &self,
            path: &Path,
            _: &Cancellation,
            _: &mut dyn FnMut(midnight_core::Entry) -> bool,
        ) -> Result<(), FsError> {
            Err(FsError::from_io(
                "list",
                path,
                io::ErrorKind::Unsupported.into(),
            ))
        }
    }
    let listing = Authorization::new(Some(Arc::new(Listing)));
    assert!(!listing.applies(&error(io::ErrorKind::PermissionDenied)));
    let outside = FsError::outside_authorization(Path::new("/a/b"), Path::new("/a"), "");
    assert!(outside.kind == io::ErrorKind::PermissionDenied);
    let mut supported = Authorization::new(None);
    supported.service = Some(Arc::new(Listing));
    assert!(supported.applies(&error(io::ErrorKind::PermissionDenied)));
    assert!(!supported.applies(&outside));
    for kind in [
        io::ErrorKind::NotFound,
        io::ErrorKind::AlreadyExists,
        io::ErrorKind::Interrupted,
    ] {
        assert!(!supported.applies(&error(kind)), "{kind:?}");
    }
    supported.given_up = true;
    assert!(!supported.applies(&error(io::ErrorKind::PermissionDenied)));
}

#[test]
fn a_session_covers_its_folder_and_plain_names_below_it() {
    let root = Path::new("/data/root");
    assert!(within(root, root));
    assert!(within(root, Path::new("/data/root/a/b")));
    for outside in ["/data", "/data/rooted", "/data/root/../x", "/other/root"] {
        assert!(!within(root, Path::new(outside)), "{outside}");
    }
}

/// Counts the prompts (opened change sessions); each session lives until `expired` is set.
#[derive(Default)]
struct Prompts {
    opened: std::sync::atomic::AtomicUsize,
    expired: Arc<std::sync::atomic::AtomicBool>,
}
struct Granted {
    root: PathBuf,
    expired: Arc<std::sync::atomic::AtomicBool>,
}
impl ElevatedChangeSession for Granted {
    fn root(&self) -> &Path {
        &self.root
    }
    fn is_live(&self) -> bool {
        !self.expired.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn rename(&self, _: &Path, _: &OsStr, _: &Cancellation) -> Result<(), FsError> {
        Ok(())
    }
    fn delete(&self, _: &Path, _: &Cancellation) -> Result<(), FsError> {
        Ok(())
    }
}
impl ElevatedDirectoryService for Prompts {
    fn read_directory(
        &self,
        path: &Path,
        _: &Cancellation,
        _: &mut dyn FnMut(midnight_core::Entry) -> bool,
    ) -> Result<(), FsError> {
        Err(FsError::from_io(
            "list",
            path,
            io::ErrorKind::Unsupported.into(),
        ))
    }
    fn changes_supported(&self) -> bool {
        true
    }
    fn open_change_session(
        &self,
        root: &Path,
        _: &Cancellation,
    ) -> Result<Option<Box<dyn ElevatedChangeSession>>, FsError> {
        self.opened
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.expired
            .store(false, std::sync::atomic::Ordering::SeqCst);
        Ok(Some(Box::new(Granted {
            root: root.to_owned(),
            expired: self.expired.clone(),
        })))
    }
}

/// One prompt serves a job's denials in a folder and the folders inside it while its
/// session lives; a denial after the session expired asks again (as SECURITY.md and the
/// user guide say; they claimed one prompt per folder for the whole job).
#[test]
fn a_session_serves_a_folder_until_it_expires_and_then_the_job_asks_again() {
    let prompts = Arc::new(Prompts::default());
    let mut authorization = Authorization::new(Some(prompts.clone()));
    let denied = error(io::ErrorKind::PermissionDenied);
    let cancel = Cancellation::default();
    let opened = || prompts.opened.load(std::sync::atomic::Ordering::SeqCst);
    authorization
        .delete(Path::new("/data/item"), &denied, &cancel)
        .unwrap();
    authorization
        .delete(Path::new("/data/inside/other"), &denied, &cancel)
        .unwrap();
    assert_eq!(opened(), 1, "a live session serves the folder and below it");
    prompts
        .expired
        .store(true, std::sync::atomic::Ordering::SeqCst);
    authorization
        .rename(Path::new("/data/item"), OsStr::new("new"), &denied, &cancel)
        .unwrap();
    assert_eq!(opened(), 2, "an expired session asks again");
}
