use super::*;
use midnight_filesystem_plugin_api::*;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

#[derive(Debug, Default)]
struct Fake {
    requests: Mutex<Vec<Request>>,
    replies: Mutex<std::collections::VecDeque<Response>>,
    cancel_after_resolve: AtomicBool,
    cancel_after_open: AtomicBool,
    cancelled: AtomicBool,
}
impl Transport for Fake {
    fn call(&self, request: &Request, _: Cancel<'_>) -> Result<Response, Failure> {
        self.requests.lock().unwrap().push(request.clone());
        if matches!(request, Request::Resolve { .. })
            && self.cancel_after_resolve.load(Ordering::Acquire)
        {
            self.cancelled.store(true, Ordering::Release);
        }
        if matches!(request, Request::OpenRead { .. })
            && self.cancel_after_open.load(Ordering::Acquire)
        {
            self.cancelled.store(true, Ordering::Release);
        }
        if matches!(
            request,
            Request::CloseMount { .. }
                | Request::CloseList { .. }
                | Request::CloseRead { .. }
                | Request::CloseRename { .. }
                | Request::ValidateRead { .. }
        ) {
            return Ok(Response::Unit);
        }
        self.replies
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| Failure::new(ErrorCode::Invalid, "Unexpected request"))
    }
}
fn fixture(replies: Vec<Response>) -> (NativeProvider, Arc<Fake>) {
    let fake = Arc::new(Fake {
        replies: Mutex::new(replies.into()),
        ..Default::default()
    });
    (
        NativeProvider {
            transport: fake.clone(),
            capabilities: abi::CAP_NATIVE_ADDRESS
                | abi::CAP_BROWSE
                | abi::CAP_READ
                | abi::CAP_STAT
                | abi::CAP_VOLUMES
                | abi::CAP_STORAGE
                | abi::CAP_VOLUME_DETAILS,
        },
        fake,
    )
}
fn node() -> Node {
    Node {
        id: 2,
        address: test_path::address(
            &std::env::temp_dir()
                .join("host-native-tests")
                .join("žluťoučký.txt"),
        ),
        name_encoding: test_path::encoding(),
        raw_name: test_path::name("žluťoučký.txt"),
        display: "žluťoučký.txt".into(),
        kind: Kind::File,
        metadata: Metadata {
            size: Some(5),
            ..Metadata::default()
        },
    }
}
fn resolve() -> Response {
    Response::Resolved {
        mount: 1,
        node: node(),
    }
}
fn resolve_directory() -> Response {
    let mut root = node();
    root.id = 1;
    root.address = test_path::address(&path());
    root.kind = Kind::Directory;
    Response::Resolved {
        mount: 1,
        node: root,
    }
}
fn path() -> std::path::PathBuf {
    std::env::temp_dir().join("host-native-tests")
}

#[test]
fn stopping_listing_closes_cursor_before_mount_and_preserves_native_name() {
    let (host, fake) = fixture(vec![
        resolve_directory(),
        Response::Page {
            cursor: 7,
            page: 0,
            done: false,
            entries: vec![node()],
        },
    ]);
    let mut names = Vec::new();
    host.read_directory(&path(), &|| false, &mut |entry| {
        names.push(entry.name);
        false
    })
    .unwrap();
    assert_eq!(names, [std::ffi::OsString::from("žluťoučký.txt")]);
    let calls = fake.requests.lock().unwrap();
    assert!(matches!(
        calls.as_slice(),
        [
            Request::Resolve { .. },
            Request::ListBegin { .. },
            Request::CloseList { cursor: 7 },
            Request::CloseMount { mount: 1 }
        ]
    ));
}

/// A faulty plugin that answers ListNext with another cursor (another panel's live listing
/// of the same instance) fails this listing without closing that cursor: only the
/// listing's own cursor is closed, once, before its mount.
#[test]
fn a_page_naming_another_cursor_fails_without_closing_that_cursor() {
    let (host, fake) = fixture(vec![
        resolve_directory(),
        Response::Page {
            cursor: 7,
            page: 0,
            done: false,
            entries: vec![node()],
        },
        Response::Page {
            cursor: 9,
            page: 1,
            done: true,
            entries: vec![],
        },
    ]);
    let result = host.read_directory(&path(), &|| false, &mut |_| true);
    assert!(result.is_err());
    let calls = fake.requests.lock().unwrap();
    assert!(
        matches!(
            calls.as_slice(),
            [
                Request::Resolve { .. },
                Request::ListBegin { .. },
                Request::ListNext { cursor: 7, .. },
                Request::CloseList { cursor: 7 },
                Request::CloseMount { mount: 1 }
            ]
        ),
        "{calls:?}"
    );
}

/// Thumbnail captures keep a failure as `io::Error` with this kind, so the thumbnail
/// service tells a missing, refused or unsupported file from one that may pass.
#[test]
fn a_failure_keeps_its_io_kind() {
    use std::io::ErrorKind;
    for (code, kind) in [
        (ErrorCode::NotFound, ErrorKind::NotFound),
        (ErrorCode::PermissionDenied, ErrorKind::PermissionDenied),
        (ErrorCode::Unsupported, ErrorKind::Unsupported),
        (ErrorCode::Invalid, ErrorKind::InvalidData),
        (ErrorCode::Busy, ErrorKind::WouldBlock),
        (ErrorCode::Io, ErrorKind::Other),
        (ErrorCode::SourceChanged, ErrorKind::Other),
    ] {
        assert_eq!(io_kind(&Failure::new(code, "failed")), kind, "{code:?}");
    }
}

/// ACC WP2, a file's path in the path bar: a listing of a node that is no directory
/// fails with `NotADirectory`, as with every other provider, whoever finds it: the host
/// before any listing request (a file, a special file), or the plugin when the operating
/// system refuses to list a link's target. Another invalid reply stays `InvalidData`.
#[test]
fn a_listing_of_a_node_that_is_no_directory_is_not_a_directory() {
    let list = |host: &NativeProvider, path: &std::path::Path| {
        midnight_core::DirectoryService::read_directory(
            host,
            path,
            &midnight_core::Cancellation::default(),
            &mut |_| panic!("a node that is no directory lists no entry"),
        )
        .unwrap_err()
        .kind
    };
    let file = path().join("žluťoučký.txt");
    for kind in [Kind::File, Kind::Other] {
        let mut named = node();
        named.kind = kind;
        let (host, fake) = fixture(vec![Response::Resolved {
            mount: 1,
            node: named,
        }]);
        assert_eq!(
            list(&host, &file),
            std::io::ErrorKind::NotADirectory,
            "{kind:?}"
        );
        assert!(matches!(
            fake.requests.lock().unwrap().as_slice(),
            [Request::Resolve { .. }, Request::CloseMount { mount: 1 }]
        ));
    }
    // What this operating system answers to a listing of a file, as a plugin reports it
    // (`Failure::from_io`): Linux may know a link without its target's type, so a link
    // to a file reaches the plugin's directory open.
    let directory = tempfile::tempdir().unwrap();
    let real = directory.path().join("file");
    std::fs::write(&real, b"file").unwrap();
    let refused = std::fs::read_dir(&real).unwrap_err();
    assert_eq!(refused.raw_os_error(), Some(paths::NOT_A_DIRECTORY));
    let mut link = node();
    link.kind = Kind::Symlink;
    let (host, _) = fixture(vec![
        Response::Resolved {
            mount: 1,
            node: link,
        },
        Response::Failed(Failure::from_io(refused)),
    ]);
    assert_eq!(list(&host, &file), std::io::ErrorKind::NotADirectory);
    let (host, _) = fixture(vec![resolve_directory(), Response::Unit]);
    assert_eq!(list(&host, &path()), std::io::ErrorKind::InvalidData);
}

#[test]
fn cancelled_owned_resolve_is_closed_without_starting_enumeration() {
    let (host, fake) = fixture(vec![resolve_directory()]);
    fake.cancel_after_resolve.store(true, Ordering::Release);
    let error = host
        .read_directory(
            &path(),
            &|| fake.cancelled.load(Ordering::Acquire),
            &mut |_| panic!("cancelled entry"),
        )
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::Cancelled);
    assert!(matches!(
        fake.requests.lock().unwrap().as_slice(),
        [Request::Resolve { .. }, Request::CloseMount { mount: 1 }]
    ));
}

#[test]
fn wrong_page_number_fails_and_still_closes_cursor_and_mount() {
    let (host, fake) = fixture(vec![
        resolve_directory(),
        Response::Page {
            cursor: 7,
            page: 9,
            done: true,
            entries: vec![],
        },
    ]);
    assert!(
        host.read_directory(&path(), &|| false, &mut |_| true)
            .is_err()
    );
    assert!(matches!(
        &fake.requests.lock().unwrap()[2..],
        [
            Request::CloseList { cursor: 7 },
            Request::CloseMount { mount: 1 }
        ]
    ));
}

#[test]
fn reader_is_retained_for_captured_content_and_released_before_mount() {
    let (host, fake) = fixture(vec![
        resolve(),
        Response::Opened {
            reader: 8,
            length: 5,
            revision: vec![1],
        },
        Response::Content {
            bytes: b"hello".to_vec(),
            eof: true,
        },
    ]);
    let captured = host.capture(&path(), &|| false).unwrap();
    assert_eq!(captured.read_at(0, 5).unwrap(), b"hello");
    assert_eq!(captured.display_name(), "žluťoučký.txt");
    assert_eq!(captured.length(), 5);
    assert!(
        !fake
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| matches!(r, Request::CloseRead { .. }))
    );
    drop(captured);
    assert!(fake.requests.lock().unwrap().ends_with(&[
        Request::CloseRead { reader: 8 },
        Request::CloseMount { mount: 1 }
    ]));
}

#[test]
fn short_provider_read_is_an_error_not_fabricated_eof() {
    let (host, _) = fixture(vec![
        resolve(),
        Response::Opened {
            reader: 8,
            length: 5,
            revision: vec![1],
        },
        Response::Content {
            bytes: b"he".to_vec(),
            eof: true,
        },
    ]);
    let captured = host.capture(&path(), &|| false).unwrap();
    assert!(captured.read_at(0, 5).is_err());
}

#[test]
fn cancelled_owned_reader_closes_before_mount() {
    let (host, fake) = fixture(vec![
        resolve(),
        Response::Opened {
            reader: 8,
            length: 5,
            revision: vec![1],
        },
    ]);
    fake.cancel_after_open.store(true, Ordering::Release);
    assert_eq!(
        host.capture(&path(), &|| fake.cancelled.load(Ordering::Acquire))
            .unwrap_err()
            .code,
        ErrorCode::Cancelled
    );
    assert!(fake.requests.lock().unwrap().ends_with(&[
        Request::CloseRead { reader: 8 },
        Request::CloseMount { mount: 1 }
    ]));
}

#[test]
fn repeated_node_and_unexpected_owned_response_are_rejected_and_closed() {
    let (host, fake) = fixture(vec![
        resolve_directory(),
        Response::Page {
            cursor: 7,
            page: 0,
            done: false,
            entries: vec![node()],
        },
        Response::Page {
            cursor: 7,
            page: 1,
            done: true,
            entries: vec![node()],
        },
    ]);
    let mut emitted = 0;
    assert!(
        host.read_directory(&path(), &|| false, &mut |_| {
            emitted += 1;
            true
        })
        .is_err()
    );
    assert_eq!(emitted, 1);
    assert!(fake.requests.lock().unwrap().ends_with(&[
        Request::CloseList { cursor: 7 },
        Request::CloseMount { mount: 1 }
    ]));
    let (host, fake) = fixture(vec![Response::Opened {
        reader: 8,
        length: 5,
        revision: vec![1],
    }]);
    assert!(host.capture(&path(), &|| false).is_err());
    assert!(
        fake.requests
            .lock()
            .unwrap()
            .ends_with(&[Request::CloseRead { reader: 8 }])
    );
}

#[test]
fn entry_address_cannot_escape_parent_or_disagree_with_raw_name() {
    for change in [false, true] {
        let mut entry = node();
        if change {
            entry.raw_name = test_path::name("different.txt");
        } else {
            entry.address =
                test_path::address(&std::env::temp_dir().join("elsewhere").join("žluťoučký.txt"));
        }
        let (host, _) = fixture(vec![
            resolve_directory(),
            Response::Page {
                cursor: 7,
                page: 0,
                done: true,
                entries: vec![entry],
            },
        ]);
        assert!(
            host.read_directory(&path(), &|| false, &mut |_| panic!("invalid row published"))
                .is_err()
        );
    }
}

#[test]
fn missing_capability_and_relative_path_never_invoke_plugin() {
    let (mut host, fake) = fixture(vec![]);
    assert!(
        host.capture(std::path::Path::new("relative.txt"), &|| false)
            .is_err()
    );
    host.capabilities = abi::CAP_NATIVE_ADDRESS;
    assert!(
        host.read_directory(&path(), &|| false, &mut |_| true)
            .is_err()
    );
    assert!(host.capture(&path(), &|| false).is_err());
    assert!(fake.requests.lock().unwrap().is_empty());
}

use crate::test_path;
#[path = "volume_tests.rs"]
mod volume;

#[test]
fn prepared_rename_unexpected_owned_reply_is_closed_on_legacy_operations() {
    let unexpected = Response::RenamePrepared(midnight_filesystem_plugin_api::PreparedRename {
        handle: 71,
        source: RenameObject {
            identity: vec![1],
            revision: vec![2],
            name: NativeText {
                encoding: test_path::encoding(),
                bytes: test_path::name("žluťoučký.txt"),
            },
            kind: Kind::File,
            metadata: Metadata {
                size: Some(5),
                ..Metadata::default()
            },
        },
        parent_identity: vec![3],
        recoverable_replace: true,
    });
    for during_capture in [false, true] {
        let (host, fake) = fixture(vec![unexpected.clone()]);
        if during_capture {
            assert!(host.capture(&path(), &|| false).is_err());
        } else {
            assert!(midnight_core::VolumeService::list_volumes(&host).is_err());
        }
        let calls = fake.requests.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert!(matches!(calls[1], Request::CloseRename { prepared: 71 }));
        if during_capture {
            assert!(matches!(calls[0], Request::Resolve { .. }));
        } else {
            assert!(matches!(calls[0], Request::Volumes));
        }
    }
}

/// An unexpected prepared-rename reply whose close fails leaves its native owner retained:
/// the exchange reports its cleanup as unconfirmed, as for every other retained lease.
#[test]
fn an_unexpected_prepared_rename_whose_close_fails_is_unconfirmed() {
    #[derive(Debug)]
    struct FailingClose;
    impl Transport for FailingClose {
        fn call(&self, request: &Request, _: Cancel<'_>) -> Result<Response, Failure> {
            match request {
                Request::CloseRename { .. } => Err(Failure::new(ErrorCode::Io, "close failed")),
                _ => Ok(Response::RenamePrepared(
                    midnight_filesystem_plugin_api::PreparedRename {
                        handle: 71,
                        source: RenameObject {
                            identity: vec![1],
                            revision: vec![2],
                            name: NativeText {
                                encoding: test_path::encoding(),
                                bytes: test_path::name("x"),
                            },
                            kind: Kind::File,
                            metadata: Metadata::default(),
                        },
                        parent_identity: vec![3],
                        recoverable_replace: true,
                    },
                )),
            }
        }
    }
    let host = NativeProvider {
        transport: Arc::new(FailingClose),
        capabilities: abi::CAP_NATIVE_ADDRESS,
    };
    let mut unconfirmed = false;
    assert!(
        host.resolve_status(&path(), &|| false, &mut unconfirmed)
            .is_err()
    );
    assert!(
        unconfirmed,
        "a retained prepared rename was reported as closed"
    );
}

#[test]
fn prepared_rename_network_kind_is_rejected_before_native_library_load() {
    let directory = std::env::temp_dir().join("midnight-never-load-network-rename-kind");
    let package = Package {
        id: "network.claiming-native-rename".into(),
        name: None,
        kind: PackageKind::Network,
        version: "0.2.0".into(),
        library: directory.join("not-a-native-filesystem-library"),
        directory,
        capabilities: abi::CAP_NATIVE_ADDRESS | abi::CAP_PREPARED_RENAME,
        encoding: crate::paths::ENCODING,
    };
    let failure =
        NativeProvider::open(&package).expect_err("Network kind acquired native authority");
    assert_eq!(failure.code, ErrorCode::Invalid);
    assert_eq!(
        failure.message,
        "A virtual discovery provider cannot supply native file access"
    );
}

/// Serves pre-generated listing pages, so timing covers only host-side page handling.
#[derive(Debug)]
struct PagedListing {
    root: Response,
    pages: Mutex<std::collections::VecDeque<Response>>,
}
impl Transport for PagedListing {
    fn call(&self, request: &Request, _: Cancel<'_>) -> Result<Response, Failure> {
        match request {
            Request::Resolve { .. } => Ok(self.root.clone()),
            Request::ListBegin { .. } | Request::ListNext { .. } => self
                .pages
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| Failure::new(ErrorCode::Invalid, "No listing page")),
            Request::CloseList { .. } | Request::CloseMount { .. } => Ok(Response::Unit),
            _ => Err(Failure::new(ErrorCode::Invalid, "Unexpected request")),
        }
    }
}

#[test]
#[ignore = "manual timing: -- --ignored --nocapture listing_cost"]
fn listing_cost_of_one_hundred_thousand_native_entries() {
    const ENTRIES: u64 = 100_000;
    let batch = u64::from(midnight_filesystem_plugin_api::MAX_BATCH);
    let mut samples = Vec::new();
    for _ in 0..5 {
        let mut pages = std::collections::VecDeque::new();
        for page in 0..ENTRIES.div_ceil(batch) {
            let start = page * batch;
            let end = (start + batch).min(ENTRIES);
            let entries = (start..end)
                .map(|index| {
                    let name = format!("entry-{index:06}.txt");
                    Node {
                        id: index + 2,
                        address: test_path::address(&path().join(&name)),
                        name_encoding: test_path::encoding(),
                        raw_name: test_path::name(&name),
                        display: name,
                        kind: Kind::File,
                        metadata: Metadata {
                            size: Some(index),
                            ..Metadata::default()
                        },
                    }
                })
                .collect();
            pages.push_back(Response::Page {
                cursor: 9,
                page,
                done: end == ENTRIES,
                entries,
            });
        }
        let host = NativeProvider {
            transport: Arc::new(PagedListing {
                root: resolve_directory(),
                pages: Mutex::new(pages),
            }),
            capabilities: abi::CAP_NATIVE_ADDRESS | abi::CAP_BROWSE,
        };
        let mut count = 0_u64;
        let start = std::time::Instant::now();
        host.read_directory(&path(), &|| false, &mut |entry| {
            count += 1;
            std::hint::black_box(entry);
            true
        })
        .unwrap();
        samples.push(start.elapsed());
        assert_eq!(count, ENTRIES);
    }
    samples.sort();
    eprintln!(
        "LISTING entries={ENTRIES} min_ms={:.1} median_ms={:.1}",
        samples[0].as_secs_f64() * 1000.0,
        samples[2].as_secs_f64() * 1000.0
    );
}
