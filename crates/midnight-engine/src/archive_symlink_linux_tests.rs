use super::*;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;

fn link(id: u64, parent: u64, name: &[u8], target: &[u8]) -> ArchiveNode {
    let mut member = node(id, parent, name, EntryKind::Symlink);
    member.access.unreadable = Some(ArchiveUnreadable::SymbolicLink);
    member.size = Some(target.len() as u64);
    member
}

fn links(nodes: Vec<ArchiveNode>, target: &[u8]) -> Arc<MemoryMount> {
    Arc::new(MemoryMount {
        nodes,
        payload: target.to_vec(),
        changed: AtomicBool::new(false),
    })
}

#[tokio::test]
async fn selected_and_nested_links_preserve_raw_targets_without_opening_them() {
    let temp = fixture();
    let target = b"./lib-\xff.so.1";
    let archive = links(
        vec![
            link(2, 1, b"lib.so", target),
            node(3, 1, b"lib", EntryKind::Directory),
            link(4, 3, b"nested", target),
        ],
        target,
    );
    let mut request = input(archive, temp.path());
    request.metadata = TransferMetadataPolicy::PreserveTimesAndAttributes;
    let mut h = Harness::native();
    h.controller.enqueue_archive(request).await;
    let done = h.terminal(1).await;
    h.close().await;
    assert_eq!(done.state, CopyOperationState::Completed, "{done:?}");
    assert_eq!(
        (done.files_completed, done.completed_roots, done.skipped),
        (2, 2, 0)
    );
    assert_eq!((done.copied_bytes, done.verified_bytes), (0, 0));
    for name in ["lib.so", "lib/nested"] {
        let actual = fs::read_link(temp.path().join(name)).unwrap();
        assert_eq!(actual.as_os_str().as_bytes(), target);
    }
}

#[tokio::test]
async fn escaping_links_are_refused_and_leading_parents_within_extraction_are_kept() {
    let temp = fixture();
    let target = b"../other";
    let archive = links(
        vec![
            link(2, 1, b"outside", target),
            node(3, 1, b"dir", EntryKind::Directory),
            link(4, 3, b"inside", target),
        ],
        target,
    );
    let mut h = Harness::native();
    h.controller
        .enqueue_archive(input(archive, temp.path()))
        .await;
    let done = h.terminal(1).await;
    h.close().await;
    assert_eq!(
        done.state,
        CopyOperationState::CompletedWithErrors,
        "{done:?}"
    );
    assert_eq!((done.skipped, done.files_completed), (1, 1));
    assert!(done.errors[0].path.ends_with("outside"));
    assert!(fs::symlink_metadata(temp.path().join("outside")).is_err());
    assert_eq!(
        fs::read_link(temp.path().join("dir/inside")).unwrap(),
        Path::new("../other")
    );
}

#[test]
fn unsafe_malformed_and_changed_link_targets_cannot_be_published() {
    let temp = fixture();
    let cancel = Cancellation::default();
    for target in [
        b"/tmp/file".as_slice(),
        b"a\0b",
        b"C:/file",
        b"..\\file",
        b"alias/../file",
        b"../outside",
        b"",
        &[b'a'; 4096],
    ] {
        let archive = links(vec![link(2, 1, b"link", target)], target);
        let roots = archive_source::resolve(&input(archive, temp.path()), &cancel).unwrap();
        assert!(roots[0].link_representation(&cancel).is_err(), "{target:?}");
    }
    let archive = links(vec![link(2, 1, b"link", b"target")], b"target");
    let roots = archive_source::resolve(&input(archive.clone(), temp.path()), &cancel).unwrap();
    assert_eq!(
        roots[0]
            .link_representation(&cancel)
            .unwrap()
            .linux_target(),
        Some(&b"target"[..])
    );
    archive.changed.store(true, Ordering::Release);
    assert!(roots[0].link_representation(&cancel).is_err());
    let archive = links(vec![link(2, 1, b"link", b"short")], b"shorter");
    let roots = archive_source::resolve(&input(archive, temp.path()), &cancel).unwrap();
    assert!(roots[0].link_representation(&cancel).is_err());
}

#[tokio::test]
#[ignore = "requires ARCHIVE_TEST_INSTALL_ROOT containing the bundled protocol 6 worker"]
async fn installed_worker_extracts_a_library_and_its_symlinks() {
    let temp = fixture();
    let path = temp.path().join("libs.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.add_symlink(
        "libs/libaddress_sorting.so",
        "libaddress_sorting.so.1",
        options,
    )
    .unwrap();
    zip.start_file("libs/libaddress_sorting.so.1", options)
        .unwrap();
    zip.write_all(b"library").unwrap();
    zip.add_symlink("libs/lib/alias", "../libaddress_sorting.so", options)
        .unwrap();
    zip.finish().unwrap();
    let mut request = installed_zip(path, temp.path());
    // Dragging an unmarked folder onto the archive's own parent row.
    assert_eq!(request.entries.len(), 1);
    request.fallback = Some(request.entries[0].id);
    request.selected = Arc::default();
    let mut h = Harness::native();
    h.controller.enqueue_archive(request).await;
    let done = h.terminal(1).await;
    h.close().await;
    assert_eq!(done.state, CopyOperationState::Completed, "{done:?}");
    assert_eq!((done.files_completed, done.verified_bytes), (3, 7));
    assert_eq!(
        fs::read_link(temp.path().join("libs/libaddress_sorting.so")).unwrap(),
        Path::new("libaddress_sorting.so.1")
    );
    assert_eq!(
        fs::read_link(temp.path().join("libs/lib/alias")).unwrap(),
        Path::new("../libaddress_sorting.so")
    );
    assert_eq!(
        fs::read(temp.path().join("libs/lib/alias")).unwrap(),
        b"library"
    );
}

fn installed_zip(path: PathBuf, destination: &Path) -> ArchiveCopyRequest {
    use midnight_filesystem_host::{Catalog, Mount};
    let root = PathBuf::from(std::env::var_os("ARCHIVE_TEST_INSTALL_ROOT").unwrap());
    let catalog = Catalog::discover(&root).unwrap();
    let (package, format) = catalog.choose(&path).expect("installed ZIP worker");
    let captured = midnight_plugin_host::CapturedFile::capture(&path).unwrap();
    let cancel = Cancellation::default();
    let archive = Mount::open_captured(package, format, &path, captured, &cancel).unwrap();
    let address = archive.address();
    let nodes = archive.list(1, &cancel).unwrap();
    let mut request = archive_input(archive, &nodes, destination);
    request.location.address = address;
    request
}

/// Check a ZIP whose selected tree has mode 2755 on every directory,
/// including the metadata pass used by the Copy dialog.
#[tokio::test]
#[ignore = "requires ARCHIVE_TEST_INSTALL_ROOT, ARCHIVE_TEST_SETGID_ZIP and ARCHIVE_TEST_FOLDER"]
async fn installed_worker_preserves_setgid_on_a_selected_zip_folder() {
    use std::os::unix::fs::PermissionsExt;
    let temp = fixture();
    let path = PathBuf::from(std::env::var_os("ARCHIVE_TEST_SETGID_ZIP").unwrap());
    let name = std::env::var_os("ARCHIVE_TEST_FOLDER").unwrap();
    let mut request = installed_zip(path, temp.path());
    let folder = request
        .entries
        .iter()
        .find(|entry| entry.name == name)
        .expect("folder in ZIP");
    assert_eq!(folder.kind, EntryKind::Directory);
    assert_eq!(
        folder.virtual_node.as_ref().unwrap().unix_mode,
        Some(0o2755)
    );
    request.fallback = Some(folder.id);
    request.selected = Arc::default();
    request.metadata = TransferMetadataPolicy::PreserveTimesAndAttributes;
    let mut h = Harness::native();
    h.controller.enqueue_archive(request).await;
    let done = h.terminal(1).await;
    h.close().await;
    assert_eq!(done.state, CopyOperationState::Completed, "{done:?}");
    assert_eq!(done.completed_roots, 1);
    let mut pending = vec![temp.path().join(name)];
    let mut checked = 0;
    while let Some(path) = pending.pop() {
        let mode = fs::symlink_metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o2755, "{path:?}");
        checked += 1;
        for entry in fs::read_dir(path).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                pending.push(entry.path());
            }
        }
    }
    assert_eq!(checked, done.completed_directories);
    println!("Verified {checked} directories with mode 2755");
}

/// Time Copy from an installed worker into a fresh folder on the TMPDIR volume.
/// Optionally compare the result with an independently extracted tree after timing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "manual measurement with ARCHIVE_TEST_INSTALL_ROOT and ARCHIVE_TEST_ZIP"]
async fn installed_worker_zip_benchmark() {
    let path = PathBuf::from(std::env::var_os("ARCHIVE_TEST_ZIP").unwrap());
    let temp = fixture();
    let start = std::time::Instant::now();
    let mut request = installed_zip(path, temp.path());
    request.verification = TransferVerification::FullSha256;
    request.metadata = TransferMetadataPolicy::PreserveTimesAndAttributes;
    let open = start.elapsed();
    let mut h = Harness::native();
    let start = std::time::Instant::now();
    h.controller.enqueue_archive(request).await;
    let done = loop {
        match h.next().await {
            CopyEvent::Progress(progress) if progress.state.is_terminal() => break progress,
            CopyEvent::Failure(failure) => panic!("unexpected failure {failure:?}"),
            CopyEvent::Conflict(conflict) => panic!("unexpected conflict {conflict:?}"),
            _ => {}
        }
    };
    println!(
        "ZIP open {open:?} copy {:?} files {} bytes {}",
        start.elapsed(),
        done.files_completed,
        done.verified_bytes
    );
    h.close().await;
    assert_eq!(done.state, CopyOperationState::Completed, "{done:?}");
    assert_eq!(done.verified_bytes, done.completed_bytes);
    if let Some(reference) = std::env::var_os("ARCHIVE_TEST_REFERENCE") {
        assert!(
            std::process::Command::new("diff")
                .args(["-qr", "--no-dereference", "--"])
                .arg(reference)
                .arg(temp.path())
                .status()
                .unwrap()
                .success()
        );
    }
}
