//! Links inside compared folders on the native Linux filesystem.
use super::{native_bench_tests::request, *};
use std::{fs, os::unix::fs::symlink};

/// Linux lists every link as a `Symlink`; the panels show one to a folder as a folder
/// link. Inside compared folders it is the same: opposite a folder it differs by kind,
/// and Ignore folders leaves it out. Before, it was grouped as a file: two one-sided
/// names, and Ignore folders missed the link.
#[test]
fn a_folder_symlink_inside_compared_folders_is_a_folder_link() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    for path in ["left/p/x", "right/p", "target"] {
        fs::create_dir_all(root.join(path)).unwrap();
    }
    fs::write(root.join("left/p/x/inner"), b"i").unwrap();
    symlink(root.join("target"), root.join("right/p/x")).unwrap();
    let service = midnight_platform::LocalFileSystem::new(None);
    let compare = |options: CompareOptions| {
        let cancel = Cancellation::default();
        compute::compare(
            request(root, options),
            &|| false,
            Some(compute::Deep {
                find: &service,
                transfer: Some(&service),
                cancel: &cancel,
                report: &mut |_: &CompareProgress| {},
            }),
        )
        .unwrap()
    };
    let recursive = CompareOptions {
        recursive: true,
        ..CompareOptions::default()
    };
    let result = compare(recursive.clone());
    let marks = result.marks.as_ref().unwrap();
    for (side, path) in [(0, root.join("left/p/x")), (1, root.join("right/p/x"))] {
        let outcome = marks.outcome(side, &path);
        assert!(
            outcome.is_some_and(|(mark, detail)| mark == CompareMark::Differs
                && detail.flags.contains(CompareFlags::KIND)),
            "{}: {outcome:?}",
            path.display()
        );
    }
    let result = compare(CompareOptions {
        ignore_folders: Some("x".into()),
        ..recursive
    });
    let marks = result.marks.as_ref().unwrap();
    assert_eq!(marks.mark(1, &root.join("right/p/x")), None);
    assert_eq!(
        marks.mark(1, &root.join("right/p")),
        Some(CompareMark::Same)
    );
}
