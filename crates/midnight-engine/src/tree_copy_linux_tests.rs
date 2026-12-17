//! Tree-captured Move with links on Linux.
use super::*;
use midnight_core::{
    TransferStartPolicy, TransferVerification, TreeRequestId, TreeTransferRequest,
};

/// Regression: F6 in the tree with "Copy the files links point to" (the dialog's default
/// for a removable or network destination) failed with "Following links is available
/// only for Copy", although a Move from a panel with that choice copies what the link
/// points to and then removes only the link.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tree_move_that_follows_links_copies_the_target_and_removes_only_the_link() {
    let (folder, mut session, _registry) = crate::tree_copy::tests::fixture(false);
    let target = folder.path().join("link-target");
    fs::write(&target, b"bytes the link points to").unwrap();
    std::os::unix::fs::symlink("link-target", folder.path().join("file-1")).unwrap();
    fs::write(folder.path().join("file-2"), b"plain file").unwrap();
    let publication = session.publication().unwrap();
    session.commit(&publication.view);
    let capture = session
        .capture_transfer(
            &TreeTransferRequest {
                intent: TransferIntent::Move,
                view: publication.view.clone(),
                request: TreeRequestId(1),
                selection_revision: publication.selection_revision,
                selection: publication.selection.clone(),
                fallback: None,
                cancel: Cancellation::default(),
            },
            &Arc::new(tokio::sync::Semaphore::new(4)),
            &Cancellation::default(),
        )
        .unwrap();
    let destination = fixture();
    let mut h = Harness::native();
    h.controller
        .enqueue_options(CopyOptionsRequest {
            input: CopyOptionsInput::Captured(CapturedTransferRequest {
                extras: Default::default(),
                start_policy: TransferStartPolicy::Immediate,
                verification: TransferVerification::default(),
                id: OperationId(1),
                sources: capture.sources,
                destination: destination.path().to_owned(),
                metadata: TransferMetadataPolicy::ContentOnly,
            }),
            links: CopyLinkPolicy::FollowLinks,
        })
        .await;
    let done = tokio::time::timeout(std::time::Duration::from_secs(20), h.terminal(1))
        .await
        .expect("the tree Move ends");
    assert_eq!(done.state, CopyOperationState::Completed, "{done:?}");
    assert_eq!(done.intent, TransferIntent::Move);
    let copied = destination.path().join("file-1");
    assert!(fs::symlink_metadata(&copied).unwrap().is_file());
    assert_eq!(fs::read(&copied).unwrap(), b"bytes the link points to");
    assert_eq!(
        fs::read(destination.path().join("file-2")).unwrap(),
        b"plain file"
    );
    assert!(
        fs::symlink_metadata(folder.path().join("file-1")).is_err(),
        "the moved link is removed"
    );
    assert!(!folder.path().join("file-2").exists());
    assert_eq!(
        fs::read(&target).unwrap(),
        b"bytes the link points to",
        "what the link points to was not selected and stays"
    );
    h.close().await;
    drop(session);
}
