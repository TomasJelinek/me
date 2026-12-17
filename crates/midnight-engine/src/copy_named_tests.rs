//! One item copied or moved under a name of its own (`Command::EnqueueTransferAs`), as
//! the Copy/Move dialog asks for a destination such as `D:\out\report-2.txt`.
use super::*;

/// `sources` copied (or moved) to `destination`, the one item taking `name` there.
fn named(id: u64, sources: &[PathBuf], destination: &Path, name: &str, moving: bool) -> CopyInput {
    let request = request(id, sources, destination);
    let transfer = if moving {
        Command::EnqueueMove(request)
    } else {
        Command::EnqueueCopy(request)
    };
    let command = Command::EnqueueTransferAs(Box::new(midnight_core::TransferAsRequest {
        name: name.into(),
        mask: false,
        transfer,
    }));
    assert_eq!(input::copy_command_id(&command), Some(OperationId(id)));
    match CopyInput::from_command(command) {
        Ok(input) => input,
        Err(_) => panic!("a named transfer is a Copy-family command"),
    }
}

/// The file takes the new name; a file of the item's own name there stays as it was. A
/// Move removes the source. A file already of the new name is the job's question.
#[tokio::test]
async fn one_file_is_copied_and_moved_under_a_new_name() {
    for moving in [false, true] {
        let (_temp, folder) = moves::protected_fixture();
        let source = folder.join("report.txt");
        fs::write(&source, b"report").unwrap();
        let target = folder.join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("report.txt"), b"keep").unwrap();
        let mut h = Harness::native();
        h.controller
            .enqueue_input(named(
                1,
                std::slice::from_ref(&source),
                &target,
                "report-2.txt",
                moving,
            ))
            .await;
        let done = h.terminal(1).await;
        assert_eq!(done.state, CopyOperationState::Completed, "{done:?}");
        assert_eq!(done.completed_roots, 1);
        assert_eq!(fs::read(target.join("report-2.txt")).unwrap(), b"report");
        assert_eq!(fs::read(target.join("report.txt")).unwrap(), b"keep");
        assert_eq!(source.exists(), !moving, "moving {moving}");

        // The new name is taken: the job asks before replacing it.
        fs::write(&source, b"second").unwrap();
        h.controller
            .enqueue_input(named(
                2,
                std::slice::from_ref(&source),
                &target,
                "report-2.txt",
                moving,
            ))
            .await;
        let conflict = h.conflict(2).await;
        assert_eq!(conflict.target.path, target.join("report-2.txt"));
        h.controller
            .decide(CopyDecision {
                id: conflict.id,
                version: conflict.version,
                choice: CopyChoice::Replace {
                    all: false,
                    keep_original: true,
                },
            })
            .await;
        let done = h.terminal(2).await;
        assert_eq!(done.state, CopyOperationState::Completed, "{done:?}");
        assert_eq!(fs::read(target.join("report-2.txt")).unwrap(), b"second");
        h.close().await;
    }
}

/// Only one item takes a new name, and only a plain name: several items or a name with a
/// folder in it fail the job, which makes nothing.
#[tokio::test]
async fn a_new_name_is_refused_for_several_items_or_a_path() {
    let temp = fixture();
    let first = temp.path().join("first.txt");
    let second = temp.path().join("second.txt");
    let folder = temp.path().join("folder");
    fs::write(&first, b"first").unwrap();
    fs::write(&second, b"second").unwrap();
    fs::create_dir(&folder).unwrap();
    let target = temp.path().join("target");
    fs::create_dir(&target).unwrap();
    let mut h = Harness::native();
    let cases: [(&[PathBuf], &str); 5] = [
        (&[first.clone(), second.clone()], "renamed.txt"),
        (&[first.clone(), folder.clone()], "renamed"),
        (std::slice::from_ref(&first), "sub/renamed.txt"),
        (std::slice::from_ref(&first), ".."),
        (std::slice::from_ref(&first), ""),
    ];
    for (id, (sources, name)) in (1..).zip(cases) {
        h.controller
            .enqueue_input(named(id, sources, &target, name, false))
            .await;
        let done = h.terminal(id).await;
        assert_eq!(done.state, CopyOperationState::Failed, "{name:?}: {done:?}");
        assert!(
            !done.message.is_empty() || !done.errors.is_empty(),
            "{name:?}"
        );
    }
    assert_eq!(
        fs::read_dir(&target).unwrap().count(),
        0,
        "nothing was made"
    );
    h.close().await;
}

/// `sources` copied (or moved) to `destination`, each item taking the name `mask` makes
/// of its own.
fn masked(id: u64, sources: &[PathBuf], destination: &Path, mask: &str, moving: bool) -> CopyInput {
    let request = request(id, sources, destination);
    let transfer = if moving {
        Command::EnqueueMove(request)
    } else {
        Command::EnqueueCopy(request)
    };
    let command = Command::EnqueueTransferAs(Box::new(midnight_core::TransferAsRequest {
        name: mask.into(),
        mask: true,
        transfer,
    }));
    match CopyInput::from_command(command) {
        Ok(input) => input,
        Err(_) => panic!("a masked transfer is a Copy-family command"),
    }
}

/// A mask names every item, folders included, in the items' own folder as the dialog
/// sends a mask typed alone: Copy makes the copies beside the items, Move renames them.
/// A folder's contents keep their names.
#[tokio::test]
async fn a_mask_names_several_items_and_a_folder_beside_them() {
    for moving in [false, true] {
        let (_temp, folder) = items_fixture();
        let first = folder.join("report.txt");
        let second = folder.join("notes.md");
        let inner = folder.join("data");
        fs::write(&first, b"report").unwrap();
        fs::write(&second, b"notes").unwrap();
        fs::create_dir(&inner).unwrap();
        fs::write(inner.join("inside.txt"), b"inside").unwrap();
        let mut h = Harness::native();
        let sources = [first.clone(), second.clone(), inner.clone()];
        h.controller
            .enqueue_input(masked(1, &sources, &folder, "*.bak", moving))
            .await;
        let done = h.terminal(1).await;
        assert_eq!(done.state, CopyOperationState::Completed, "{done:?}");
        assert_eq!(done.completed_roots, 3);
        assert_eq!(fs::read(folder.join("report.bak")).unwrap(), b"report");
        assert_eq!(fs::read(folder.join("notes.bak")).unwrap(), b"notes");
        assert_eq!(
            fs::read(folder.join("data.bak").join("inside.txt")).unwrap(),
            b"inside"
        );
        for source in &sources {
            assert_eq!(source.exists(), !moving, "{source:?} moving {moving}");
        }
        h.close().await;
    }
}

/// An item the mask names as itself (`*` in its own folder), and one the mask makes no
/// name of, are left as they are and reported; the others are still copied.
#[tokio::test]
async fn a_mask_leaves_an_item_it_names_as_itself_or_cannot_name() {
    for moving in [false, true] {
        let (_temp, folder) = items_fixture();
        let file = folder.join("report.txt");
        fs::write(&file, b"report").unwrap();
        let mut h = Harness::native();
        h.controller
            .enqueue_input(masked(1, std::slice::from_ref(&file), &folder, "*", moving))
            .await;
        let done = h.terminal(1).await;
        assert_ne!(done.state, CopyOperationState::Completed, "{done:?}");
        assert_eq!(done.errors.len(), 1, "{done:?}");
        assert_eq!(fs::read(&file).unwrap(), b"report");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);

        // `.*` makes no name of a name without an extension; `report.txt` becomes `.txt`.
        let bare = folder.join("README");
        fs::write(&bare, b"readme").unwrap();
        h.controller
            .enqueue_input(masked(
                2,
                &[bare.clone(), file.clone()],
                &folder,
                ".*",
                moving,
            ))
            .await;
        let done = h.terminal(2).await;
        assert_eq!(
            done.state,
            CopyOperationState::CompletedWithErrors,
            "{done:?}"
        );
        assert_eq!(done.errors.len(), 1, "{done:?}");
        assert_eq!(fs::read(&bare).unwrap(), b"readme");
        assert_eq!(fs::read(folder.join(".txt")).unwrap(), b"report");
        assert_eq!(file.exists(), !moving);
        h.close().await;
    }
}

/// A new name that is the file's own name in its own folder (a name typed alone that
/// equals it) is refused: the file stays exactly as it was.
#[tokio::test]
async fn a_new_name_that_is_the_file_itself_leaves_it() {
    for moving in [false, true] {
        let (_temp, folder) = items_fixture();
        let file = folder.join("report.txt");
        fs::write(&file, b"report").unwrap();
        let mut h = Harness::native();
        h.controller
            .enqueue_input(named(
                1,
                std::slice::from_ref(&file),
                &folder,
                "report.txt",
                moving,
            ))
            .await;
        let done = h.terminal(1).await;
        assert_ne!(done.state, CopyOperationState::Completed, "{done:?}");
        assert_eq!(fs::read(&file).unwrap(), b"report");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        h.close().await;
    }
}

/// A name alone resolved in the file's own folder: Copy makes a copy beside it, Move
/// renames it there.
#[tokio::test]
async fn a_new_name_in_the_files_own_folder_copies_beside_it_or_renames_it() {
    for moving in [false, true] {
        let (_temp, folder) = items_fixture();
        let file = folder.join("report.txt");
        fs::write(&file, b"report").unwrap();
        let mut h = Harness::native();
        h.controller
            .enqueue_input(named(
                1,
                std::slice::from_ref(&file),
                &folder,
                "report-old.txt",
                moving,
            ))
            .await;
        let done = h.terminal(1).await;
        assert_eq!(done.state, CopyOperationState::Completed, "{done:?}");
        assert_eq!(fs::read(folder.join("report-old.txt")).unwrap(), b"report");
        assert_eq!(file.exists(), !moving);
        h.close().await;
    }
}

/// A mask that is not one name fails the job, which makes nothing.
#[tokio::test]
async fn a_mask_must_be_one_name() {
    let (_temp, folder) = items_fixture();
    let file = folder.join("report.txt");
    fs::write(&file, b"report").unwrap();
    let mut h = Harness::native();
    for (id, mask) in (1..).zip(["sub/*.bak", "..", ""]) {
        h.controller
            .enqueue_input(masked(
                id,
                std::slice::from_ref(&file),
                &folder,
                mask,
                false,
            ))
            .await;
        let done = h.terminal(id).await;
        assert_eq!(done.state, CopyOperationState::Failed, "{mask:?}: {done:?}");
    }
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    h.close().await;
}

/// One folder given a new name that does not exist yet (`D:\out\renamed`), as Salamander
/// does: the copy, or the moved folder, is that name, holding the folder's contents
/// under their own names.
#[tokio::test]
async fn one_folder_takes_a_new_name() {
    for moving in [false, true] {
        let (_temp, folder) = items_fixture();
        let source = folder.join("docs");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("inside.txt"), b"inside").unwrap();
        let target = folder.join("out");
        fs::create_dir(&target).unwrap();
        let mut h = Harness::native();
        h.controller
            .enqueue_input(named(
                1,
                std::slice::from_ref(&source),
                &target,
                "renamed",
                moving,
            ))
            .await;
        let done = h.terminal(1).await;
        assert_eq!(done.state, CopyOperationState::Completed, "{done:?}");
        assert_eq!(
            fs::read(target.join("renamed").join("inside.txt")).unwrap(),
            b"inside"
        );
        assert!(!target.join("docs").exists());
        assert!(!target.join("renamed").join("docs").exists());
        assert_eq!(source.exists(), !moving, "moving {moving}");
        h.close().await;
    }
}

/// A folder given a new name inside itself is refused as any copy into itself is, and
/// nothing is made or removed.
#[tokio::test]
async fn a_folder_named_inside_itself_is_refused() {
    for moving in [false, true] {
        let (_temp, folder) = items_fixture();
        let source = folder.join("docs");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("inside.txt"), b"inside").unwrap();
        let mut h = Harness::native();
        h.controller
            .enqueue_input(named(
                1,
                std::slice::from_ref(&source),
                &source,
                "renamed",
                moving,
            ))
            .await;
        let done = h.terminal(1).await;
        assert_ne!(done.state, CopyOperationState::Completed, "{done:?}");
        assert!(!source.join("renamed").exists(), "moving {moving}");
        assert_eq!(fs::read(source.join("inside.txt")).unwrap(), b"inside");
        h.close().await;
    }
}

/// A mask without `*` or `?` gives every item that one name: the first takes it, and the
/// next one meets it as an existing name, which the job asks about.
#[tokio::test]
async fn a_mask_without_wildcards_gives_every_item_one_name() {
    let (_temp, folder) = items_fixture();
    let first = folder.join("first.txt");
    let second = folder.join("second.txt");
    fs::write(&first, b"first").unwrap();
    fs::write(&second, b"second").unwrap();
    let target = folder.join("out");
    fs::create_dir(&target).unwrap();
    let mut h = Harness::native();
    h.controller
        .enqueue_input(masked(
            1,
            &[first.clone(), second.clone()],
            &target,
            "same.txt",
            false,
        ))
        .await;
    let conflict = h.conflict(1).await;
    assert_eq!(conflict.target.path, target.join("same.txt"));
    h.controller
        .decide(CopyDecision {
            id: conflict.id,
            version: conflict.version,
            choice: CopyChoice::Skip,
        })
        .await;
    let done = h.terminal(1).await;
    assert_eq!(fs::read(target.join("same.txt")).unwrap(), b"first");
    assert!(!target.join("first.txt").exists());
    assert!(!target.join("second.txt").exists());
    assert_ne!(done.state, CopyOperationState::Failed, "{done:?}");
    h.close().await;
}

/// An empty folder of its own for the items, inside the protected fixture.
fn items_fixture() -> (tempfile::TempDir, PathBuf) {
    let (temp, protected) = moves::protected_fixture();
    let folder = protected.join("items");
    fs::create_dir(&folder).unwrap();
    (temp, folder)
}
