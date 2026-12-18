//! Find launch boundaries: display paths are not authority and stale captures never publish.
use crate::{NativeCapture, capture_find};
use midnight_core::*;
use midnight_plugin_host::{CapturedFile, ContentSource, Error};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

#[derive(Debug)]
struct Source {
    entry: FindEntry,
    checks: AtomicUsize,
    valid: AtomicBool,
}
impl CapturedFindFile for Source {
    fn request(&self) -> FindValidationRequest {
        FindValidationRequest {
            session: FindSessionId(1),
            generation: FindGeneration(1),
            result: FindResultId(1),
            token: 1,
        }
    }
    fn entry(&self) -> &FindEntry {
        &self.entry
    }
    fn sibling(&self, id: FindResultId) -> Option<Arc<FindResult>> {
        let path = match id.0 {
            2 => "next.txt",
            3 => "previous.txt",
            _ => return None,
        };
        let mut entry = self.entry.clone();
        entry.path = path.into();
        entry.identity.device = id.0;
        Some(Arc::new(FindResult {
            id,
            entry,
            duplicate_group: None,
            duplicate_group_size: 0,
            archive: None,
        }))
    }
    fn validate_sibling(&self, id: FindResultId, cancel: &Cancellation) -> Result<(), FsError> {
        assert!(self.sibling(id).is_some());
        self.validate(cancel)
    }
    fn validate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        self.checks.fetch_add(1, Ordering::Relaxed);
        if !self.valid.load(Ordering::Acquire) || cancel.is_cancelled() {
            return Err(find_error(
                &self.entry.path,
                std::io::ErrorKind::Interrupted,
                "revoked Find",
            ));
        }
        Ok(())
    }
}
#[derive(Debug)]
struct Foreign {
    releases: AtomicUsize,
    fail_release: bool,
    version: Vec<u8>,
}
impl ContentSource for Foreign {
    fn length(&self) -> u64 {
        4
    }
    fn display_name(&self) -> String {
        "foreign.txt".into()
    }
    fn version(&self) -> Vec<u8> {
        self.version.clone()
    }
    fn validate(&self) -> Result<(), Error> {
        Ok(())
    }
    fn read_at(&self, _: u64, _: u32) -> Result<Vec<u8>, Error> {
        panic!("foreign source must never be read")
    }
    fn release_on_worker(self: Arc<Self>) -> Result<(), Error> {
        self.releases.fetch_add(1, Ordering::Relaxed);
        if self.fail_release {
            return Err(Error("release unconfirmed".into()));
        }
        Ok(())
    }
}
fn fixture(valid: bool, kind: EntryKind) -> (ViewerLaunch, Arc<Source>) {
    let source = Arc::new(Source {
        valid: AtomicBool::new(valid),
        checks: AtomicUsize::new(0),
        entry: FindEntry {
            path: PathBuf::from("retained-native-path"),
            kind,
            metadata: Default::default(),
            identity: TransferIdentity {
                device: 1,
                object: [0; 16],
            },
            revision: FindRevision([4, 0, 0, 0, 0, 0]),
        },
    });
    (
        ViewerLaunch {
            find: Some(FindViewer {
                source: source.clone(),
                navigation: Arc::from([]),
            }),
            associations: Arc::default(),
            generated: None,
            preferences: Arc::default(),
            archive: None,
            tree: None,
            entries: Arc::from([]),
            view: Arc::new(DirectoryIndex::from_entries(&[])),
            focused: "display-is-not-authority".into(),
            basic: true,
            disabled_plugins: Arc::from([]),
        },
        source,
    )
}
#[test]
fn closed_or_revoked_find_never_calls_native_capture() {
    for (valid, closed) in [(true, true), (false, false)] {
        let (launch, _) = fixture(valid, EntryKind::File);
        let callback: NativeCapture = Arc::new(|_, _| panic!("no native admission"));
        assert!(
            capture_find::prepare(&launch, &Arc::new(AtomicBool::new(closed)), callback).is_err()
        );
    }
}
#[test]
fn folder_find_results_do_not_enter_file_viewer() {
    let (launch, source) = fixture(true, EntryKind::Directory);
    let callback: NativeCapture = Arc::new(|_, _| panic!("folder capture not allowed"));
    assert!(capture_find::prepare(&launch, &Arc::default(), callback).is_err());
    assert_eq!(source.checks.load(Ordering::Relaxed), 0);
}
#[test]
fn native_capture_uses_retained_path_and_rejects_unknown_content_identity() {
    for fail_release in [false, true] {
        let (launch, source) = fixture(true, EntryKind::File);
        let expected = source.entry.path.clone();
        let lease = Arc::new(Foreign {
            releases: AtomicUsize::new(0),
            fail_release,
            version: b"unknown-provider-version".to_vec(),
        });
        let content = lease.clone();
        let callback: NativeCapture = Arc::new(move |path, _| {
            assert_eq!(path, expected);
            CapturedFile::from_source(content.clone()).map_err(|error| error.to_string())
        });
        let error = capture_find::prepare(&launch, &Arc::default(), callback)
            .err()
            .unwrap();
        assert!(error.contains("identity"));
        assert_eq!(source.checks.load(Ordering::Relaxed), 1);
        assert_eq!(lease.releases.load(Ordering::Relaxed), 1);
        assert_eq!(error.contains("release unconfirmed"), fail_release);
    }
}
#[test]
fn cancellation_observes_external_close_without_cancel_authority() {
    let external = Arc::new(AtomicBool::new(false));
    let token = Cancellation::observing(external.clone());
    let second = Cancellation::observing(external.clone());
    token.cancel();
    assert!(!external.load(Ordering::Acquire));
    assert!(!second.is_cancelled());
    external.store(true, Ordering::Release);
    assert!(second.is_cancelled());
}

/// Provider fixtures with zero timestamps and file IDs. The device distinguishes the
/// three identities, so reusing the initial capture for a neighbor cannot succeed.
fn version(device: u64) -> Vec<u8> {
    #[cfg(target_os = "linux")]
    let (prefix, words) = (
        b"native.linux.read.v1".as_slice(),
        [device, 0, 4, 0, 0, 0, 0],
    );
    #[cfg(windows)]
    let (prefix, words) = (
        b"native.windows.read.v1".as_slice(),
        [device, 0, 0, 4, 0, 0],
    );
    prefix
        .iter()
        .copied()
        .chain(words.into_iter().flat_map(u64::to_le_bytes))
        .collect()
}

#[test]
fn find_navigation_uses_visible_file_order_and_revalidates_each_capture() {
    let (mut launch, source) = fixture(true, EntryKind::File);
    // Result 4 has no native file capability.
    launch.find.as_mut().unwrap().navigation = [3, 4, 1, 2].map(FindResultId).into();
    let closed = Arc::default();
    let replaced = Arc::new(AtomicBool::new(false));
    let changed = replaced.clone();
    let capture: NativeCapture = Arc::new(move |path, _| {
        let device = match path.to_str().unwrap() {
            "retained-native-path" => 1,
            "next.txt" if changed.load(Ordering::Acquire) => 99,
            "next.txt" => 2,
            "previous.txt" => 3,
            _ => panic!("unexpected capture {path:?}"),
        };
        CapturedFile::from_source(Arc::new(Foreign {
            version: version(device),
            releases: AtomicUsize::new(0),
            fail_release: false,
        }))
        .map_err(|error| error.to_string())
    });
    let order = capture_find::prepare(&launch, &closed, capture).unwrap();
    assert_eq!(order.current, 1);
    assert_eq!(
        &*order.files,
        &["previous.txt", "retained-native-path", "next.txt"].map(PathBuf::from)
    );
    assert_eq!(order.focused.unwrap().stable_version(), version(1));
    let capture = order.capture.unwrap();
    for (index, device) in [(2, 2), (0, 3), (1, 1)] {
        assert_eq!(
            capture(index, &closed).unwrap().stable_version(),
            version(device)
        );
    }
    assert_eq!(source.checks.load(Ordering::Acquire), 8);
    assert!(capture(3, &closed).is_err());
    replaced.store(true, Ordering::Release);
    assert!(capture(2, &closed).unwrap_err().contains("identity"));
    source.valid.store(false, Ordering::Release);
    assert!(capture(0, &closed).unwrap_err().contains("revoked"));
}
