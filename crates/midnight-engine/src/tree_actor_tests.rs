use super::*;
use crate::providers::{MountedFilesystem, ProviderEntry, ProviderTarget};
use midnight_core::{EntryId, EntryKind, EntryMetadata, NavigationId, NodeToken, PaneId};
use std::{collections::HashMap, path::PathBuf, sync::atomic::AtomicUsize};

#[path = "tree_checksum_capture_tests.rs"]
mod checksum_capture_tests;
#[path = "tree_delete_capture_tests.rs"]
mod delete_capture_tests;
#[path = "tree_editor_capture_tests.rs"]
mod editor_capture_tests;
#[path = "tree_rename_capture_tests.rs"]
mod rename_capture_tests;
#[path = "tree_user_command_capture_tests.rs"]
mod user_command_capture_tests;

#[path = "tree_reclaim_tests.rs"]
mod reclaim_tests;
#[path = "tree_recursive_tests.rs"]
mod recursive_tests;
#[path = "tree_refresh_tests.rs"]
mod refresh_tests;

struct Graph {
    root_path: PathBuf,
    lists: AtomicUsize,
    rows: Mutex<HashMap<u64, Vec<ProviderEntry>>>,
    listed: Mutex<Vec<u64>>,
    failures: Mutex<std::collections::HashSet<u64>>,
    target_calls: AtomicUsize,
    target_failure: Mutex<Option<u64>>,
    // Error of `target_failure`; a capacity failure unless set.
    target_error: Mutex<Option<ProviderError>>,
    target_paths: Mutex<HashMap<u64, PathBuf>>,
    browse_identities:
        Mutex<HashMap<u64, Result<Option<midnight_core::SizeDirectoryIdentity>, ProviderError>>>,
    blocked: Mutex<Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
}

fn token(value: u64) -> NodeToken {
    NodeToken::new(&value.to_le_bytes()).unwrap()
}

fn directory(value: u64, name: &str) -> ProviderEntry {
    ProviderEntry {
        token: token(value),
        raw_name: Arc::from(name.as_bytes()),
        display_name: name.into(),
        kind: EntryKind::Directory,
        metadata: EntryMetadata::default(),
    }
}

impl MountedFilesystem for Graph {
    fn browse_directory_identity(
        &self,
        node: &NodeToken,
        cancel: &Cancellation,
    ) -> Result<Option<midnight_core::SizeDirectoryIdentity>, ProviderError> {
        check_cancel(cancel)?;
        let value = u64::from_le_bytes(node.as_bytes().try_into().unwrap());
        self.browse_identities
            .lock()
            .unwrap()
            .get(&value)
            .cloned()
            .unwrap_or(Ok(Some(midnight_core::SizeDirectoryIdentity {
                device: 1,
                object: u128::from(value).to_le_bytes(),
            })))
    }

    fn list(
        &self,
        node: &NodeToken,
        _: &Cancellation,
        emit: &mut dyn FnMut(ProviderEntry) -> bool,
    ) -> Result<(), ProviderError> {
        self.lists.fetch_add(1, Ordering::Relaxed);
        let value = u64::from_le_bytes(node.as_bytes().try_into().unwrap());
        self.listed.lock().unwrap().push(value);
        if self.failures.lock().unwrap().contains(&value) {
            return Err(ProviderError::Failed("fixture listing denied".into()));
        }
        if value == 1
            && let Some((entered, release)) = self.blocked.lock().unwrap().as_ref()
        {
            entered.send(()).unwrap();
            release.recv().unwrap();
        }
        for row in self.rows.lock().unwrap().get(&value).into_iter().flatten() {
            if !emit(row.clone()) {
                break;
            }
        }
        Ok(())
    }

    fn parent(&self, _: &NodeToken, _: &Cancellation) -> Result<Option<NodeToken>, ProviderError> {
        Ok(None)
    }

    fn resolve_target(
        &self,
        node: &NodeToken,
        _: &Cancellation,
    ) -> Result<ProviderTarget, ProviderError> {
        self.target_calls.fetch_add(1, Ordering::SeqCst);
        let value = u64::from_le_bytes(node.as_bytes().try_into().unwrap());
        if *self.target_failure.lock().unwrap() == Some(value) {
            return Err(self
                .target_error
                .lock()
                .unwrap()
                .clone()
                .unwrap_or(ProviderError::ResourceLimited));
        }
        if let Some(path) = self.target_paths.lock().unwrap().get(&value) {
            return Ok(ProviderTarget::Native(path.clone()));
        }
        let path = match value {
            0 => self.root_path.clone(),
            1 => self.root_path.join("z-parent"),
            2 => self.root_path.join("a-parent"),
            3 => self.root_path.join("file.txt"),
            4 => self.root_path.join("z-parent").join("child"),
            5 => self.root_path.join("new.txt"),
            6 => self
                .root_path
                .join("z-parent")
                .join("child")
                .join("grandchild"),
            7 => self.root_path.join("z-parent").join("keep"),
            value if value >= 10 => self.root_path.join(format!("b-folder-{:03}", value - 10)),
            _ => return Err(ProviderError::StaleReference),
        };
        Ok(ProviderTarget::Native(path))
    }
}

pub(super) struct Fixture {
    pub(super) session: Session,
    graph: Arc<Graph>,
    _directory: tempfile::TempDir,
}

/// Wait without spinning until backend retirement returns one capture permit.
fn wait_released(capacity: &Semaphore) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let permit = runtime.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(2), capacity.acquire()).await
    });
    assert!(
        matches!(permit, Ok(Ok(_))),
        "capture admission returns after retirement"
    );
    drop(permit);
    assert_eq!(capacity.available_permits(), 1);
}

pub(super) fn fixture() -> Fixture {
    fixture_with_extra_directories(0)
}

fn fixture_with_extra_directories(extra: usize) -> Fixture {
    fixture_with_directory_kind(extra, EntryKind::Directory)
}

pub(super) fn fixture_with_directory_kind(extra: usize, kind: EntryKind) -> Fixture {
    fixture_with_root_path(extra, kind, None)
}

fn fixture_with_root_path(extra: usize, kind: EntryKind, root_path: Option<PathBuf>) -> Fixture {
    let directory_root = tempfile::tempdir().unwrap();
    let root_path = root_path.unwrap_or_else(|| directory_root.path().to_owned());
    let mut file = directory(3, "file.txt");
    file.kind = EntryKind::File;
    let mut roots = vec![directory(1, "z-parent"), directory(2, "a-parent"), file];
    roots[0].kind = kind;
    roots.extend((0..extra).map(|i| directory(i as u64 + 10, &format!("b-folder-{i:03}"))));
    let entries: Arc<[midnight_core::Entry]> = roots
        .iter()
        .map(|row| {
            midnight_core::Entry::new(
                EntryId(u64::from_le_bytes(row.token.as_bytes().try_into().unwrap())),
                root_path.join(&row.display_name),
                row.kind,
            )
        })
        .collect::<Vec<_>>()
        .into();
    let graph = Arc::new(Graph {
        root_path,
        lists: AtomicUsize::new(0),
        rows: Mutex::new(HashMap::from([
            (0, roots),
            (1, vec![directory(4, "child")]),
        ])),
        blocked: Mutex::new(None),
        listed: Mutex::default(),
        failures: Mutex::default(),
        target_calls: AtomicUsize::new(0),
        target_failure: Mutex::default(),
        target_error: Mutex::default(),
        target_paths: Mutex::default(),
        browse_identities: Mutex::default(),
    });
    let root = TreeRootSnapshot {
        pane: PaneId::Left,
        navigation: NavigationId(7),
        index: Arc::new(midnight_core::DirectoryIndex::from_entries(&entries)),
        entries,
    };
    let session = Session::new(
        root,
        OpenedLocation {
            mount: graph.clone(),
            root: token(0),
        },
        Arc::new(ProviderRegistry::default()),
        WorkerBudget::new(Arc::new(Semaphore::new(2))),
        ProjectionOptions::default(),
        &Cancellation::default(),
        crate::ReportArena::testing(),
    )
    .unwrap();
    Fixture {
        session,
        graph,
        _directory: directory_root,
    }
}

#[test]
fn captured_root_is_consumed_once_preserves_flat_arc_and_sorts_siblings() {
    let mut fixture = fixture();
    let first = fixture.session.projection().clone();
    assert_eq!(fixture.graph.lists.load(Ordering::Relaxed), 1);
    assert_eq!(
        first
            .rows
            .iter()
            .map(|row| row.entry.display_name.as_str())
            .collect::<Vec<_>>(),
        ["a-parent", "z-parent", "file.txt"]
    );
    assert_eq!(first.root.entries[0].display_name, "z-parent");
    fixture
        .session
        .reproject(ProjectionOptions::default(), &Cancellation::default())
        .unwrap();
    assert_eq!(fixture.graph.lists.load(Ordering::Relaxed), 1);
    assert!(Arc::ptr_eq(
        &first.root.entries,
        &fixture.session.projection().root.entries
    ));
}

#[test]
fn acknowledgments_and_expand_require_the_exact_current_published_basis() {
    let mut fixture = fixture();
    let view = fixture.session.projection().clone();
    let row = view.rows[0].id;
    assert!(
        fixture
            .session
            .branch(&view, TreeRequestId(1), row, BranchAction::Expand)
            .is_err()
    );
    assert!(!fixture.session.commit(&Arc::new((*view).clone())));
    assert!(fixture.session.commit(&view));
    assert!(
        fixture
            .session
            .branch(
                &Arc::new((*view).clone()),
                TreeRequestId(1),
                row,
                BranchAction::Expand
            )
            .is_err()
    );
    fixture
        .session
        .branch(&view, TreeRequestId(1), row, BranchAction::Expand)
        .unwrap();
    fixture
        .session
        .reproject(ProjectionOptions::default(), &Cancellation::default())
        .unwrap();
    assert!(!fixture.session.commit(&view));
    fixture
        .session
        .branch(&view, TreeRequestId(2), row, BranchAction::Expand)
        .unwrap();
    let newer = fixture.session.projection().clone();
    assert!(fixture.session.commit(&newer));
    assert!(
        fixture
            .session
            .branch(&view, TreeRequestId(3), row, BranchAction::Expand)
            .is_err()
    );
}

#[test]
fn session_identity_exhaustion_never_wraps_or_reuses_a_value() {
    let ids = AtomicU64::new(u64::MAX - 1);
    assert_eq!(next_session(&ids).unwrap().0, u64::MAX - 1);
    assert_eq!(next_session(&ids), Err(ProviderError::ResourceLimited));
    assert_eq!(next_session(&ids), Err(ProviderError::ResourceLimited));
}

#[test]
fn branch_queue_coalesces_and_explicit_expansion_precedes_viewport_probe() {
    let mut fixture = fixture();
    let view = fixture.session.projection().clone();
    fixture.session.commit(&view);
    let probe = view.rows[0].id;
    let expand = view.rows[1].id;
    fixture
        .session
        .viewport(&view, &[probe, expand, probe])
        .unwrap();
    fixture
        .session
        .branch(&view, TreeRequestId(1), expand, BranchAction::Expand)
        .unwrap();
    assert_eq!(fixture.session.queued(), 2);
    let work = fixture.session.take_work().unwrap().unwrap();
    assert_eq!(work.row(), expand);
    assert_eq!(work.request(), TreeRequestId(1));
    assert!(fixture.session.take_work().unwrap().is_none());
    assert!(
        fixture
            .session
            .apply(work.run(), &Cancellation::default())
            .unwrap()
    );
    assert_eq!(fixture.graph.lists.load(Ordering::Relaxed), 2);
    let names = fixture
        .session
        .projection()
        .rows
        .iter()
        .map(|row| row.entry.display_name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["a-parent", "z-parent", "child", "file.txt"]);
}

#[test]
fn viewport_larger_than_queue_completes_in_bounded_batches() {
    let mut fixture = fixture_with_extra_directories(40);
    let mut completed = 0;
    loop {
        let view = fixture.session.projection().clone();
        fixture.session.commit(&view);
        let visible = view.rows.iter().map(|row| row.id).collect::<Vec<_>>();
        fixture.session.viewport(&view, &visible).unwrap();
        assert!(fixture.session.queued() <= QUEUE_CAPACITY);
        let Some(job) = fixture.session.take_work().unwrap() else {
            break;
        };
        fixture
            .session
            .apply(job.run(), &Cancellation::default())
            .unwrap();
        completed += 1;
        assert!(
            completed <= 42,
            "each visible directory is probed only once"
        );
    }
    assert_eq!(completed, 42);
    assert!(fixture.session.projection().rows.iter().all(|row| {
        row.disclosure != midnight_core::TreeDisclosure::Unknown
            && row.disclosure != midnight_core::TreeDisclosure::Failed
    }));
}

#[test]
fn expansion_displaces_a_background_probe_when_the_queue_is_full() {
    let mut fixture = fixture_with_extra_directories(20);
    let view = fixture.session.projection().clone();
    fixture.session.commit(&view);
    let visible = view
        .rows
        .iter()
        .take(QUEUE_CAPACITY)
        .map(|row| row.id)
        .collect::<Vec<_>>();
    fixture.session.viewport(&view, &visible).unwrap();
    let row = view
        .rows
        .iter()
        .find(|row| row.entry.display_name == "z-parent")
        .unwrap()
        .id;
    fixture
        .session
        .branch(&view, TreeRequestId(1), row, BranchAction::Expand)
        .unwrap();
    assert_eq!(fixture.session.queued(), QUEUE_CAPACITY);
    let job = fixture.session.take_work().unwrap().unwrap();
    assert_eq!(job.row(), row);
    fixture
        .session
        .apply(job.run(), &Cancellation::default())
        .unwrap();
    assert!(
        fixture
            .session
            .projection()
            .rows
            .iter()
            .any(|row| row.entry.display_name == "child")
    );
}

#[test]
fn viewport_checks_do_not_displace_explicit_work_or_expand_the_queue_limit() {
    let mut fixture = fixture_with_extra_directories(20);
    let view = fixture.session.projection().clone();
    fixture.session.commit(&view);
    for (i, row) in view.rows.iter().take(QUEUE_CAPACITY).enumerate() {
        fixture
            .session
            .branch(
                &view,
                TreeRequestId(i as u64 + 1),
                row.id,
                BranchAction::Expand,
            )
            .unwrap();
    }
    let visible = view.rows.iter().map(|row| row.id).collect::<Vec<_>>();
    fixture.session.viewport(&view, &visible).unwrap();
    assert_eq!(fixture.session.queued(), QUEUE_CAPACITY);
    assert_eq!(
        fixture.session.branch(
            &view,
            TreeRequestId(9),
            view.rows[8].id,
            BranchAction::Expand
        ),
        Err(ProviderError::ResourceLimited)
    );
    assert_eq!(
        fixture.session.take_work().unwrap().unwrap().row(),
        view.rows[0].id
    );
}

/// Expand z-parent (model depth 1) and its only descendants down to deep-362 at
/// model depth 64, where no listing may start. Returns the acknowledged view and
/// that deepest row.
fn expand_to_depth_limit(fixture: &mut Fixture) -> (Arc<TreeProjection>, TreeRowId) {
    let mut parent = 1;
    for value in 300..364 {
        fixture
            .graph
            .rows
            .lock()
            .unwrap()
            .insert(parent, vec![directory(value, &format!("deep-{value}"))]);
        parent = value;
    }
    let mut name = "z-parent".to_owned();
    for (request, value) in (1..).zip(300..364) {
        let view = fixture.session.projection().clone();
        assert!(fixture.session.commit(&view));
        let row = view
            .rows
            .iter()
            .find(|row| row.entry.display_name == name)
            .unwrap()
            .id;
        fixture
            .session
            .branch(&view, TreeRequestId(request), row, BranchAction::Expand)
            .unwrap();
        let job = fixture.session.take_work().unwrap().unwrap();
        assert!(
            fixture
                .session
                .apply(job.run(), &Cancellation::default())
                .unwrap()
        );
        name = format!("deep-{value}");
    }
    let view = fixture.session.projection().clone();
    assert!(fixture.session.commit(&view));
    let deepest = view
        .rows
        .iter()
        .find(|row| row.entry.display_name == name)
        .unwrap();
    assert_eq!(deepest.depth, 64);
    let deepest = deepest.id;
    (view, deepest)
}

#[test]
fn branch_requests_at_the_depth_limit_stay_local_to_their_row() {
    let mut fixture = fixture();
    let (view, deepest) = expand_to_depth_limit(&mut fixture);
    // The folder at the deepest admitted depth holds a folder of its own.
    fixture
        .graph
        .rows
        .lock()
        .unwrap()
        .insert(363, vec![directory(364, "deep-364")]);
    let shown = |view: &TreeProjection| {
        view.rows
            .iter()
            .find(|row| row.id == deepest)
            .unwrap()
            .clone()
    };
    // An optional probe of that row runs: it adds no row.
    fixture.session.viewport(&view, &[deepest]).unwrap();
    let probe = fixture.session.take_work().unwrap().unwrap();
    fixture
        .session
        .apply(probe.run(), &Cancellation::default())
        .unwrap();
    let view = fixture.session.projection().clone();
    assert!(fixture.session.commit(&view));
    assert_eq!(
        shown(&view).disclosure,
        midnight_core::TreeDisclosure::Collapsed
    );
    // An explicit expansion fails on that row, never the session, and adds nothing.
    fixture
        .session
        .branch(&view, TreeRequestId(100), deepest, BranchAction::Expand)
        .unwrap();
    let job = fixture.session.take_work().unwrap().unwrap();
    assert!(
        fixture
            .session
            .apply(job.run(), &Cancellation::default())
            .unwrap(),
        "the row failure is published"
    );
    let failed = fixture.session.projection().clone();
    assert_eq!(failed.stamp.session, view.stamp.session);
    assert_eq!(failed.rows.len(), view.rows.len());
    let refused = shown(&failed);
    assert_eq!(refused.disclosure, midnight_core::TreeDisclosure::Failed);
    assert_eq!(
        refused.error.as_deref(),
        Some("Subfolders here are more than 64 levels deep and are not shown.")
    );
    assert!(fixture.session.take_branch_notice().is_none());
    assert_eq!(fixture.session.queued(), 0);
}

#[test]
fn row_rejections_of_a_completion_and_the_next_request_are_both_kept() {
    let mut fixture = fixture();
    let (view, deepest) = expand_to_depth_limit(&mut fixture);
    let other = view
        .rows
        .iter()
        .find(|row| row.entry.display_name == "a-parent")
        .unwrap()
        .id;
    fixture
        .session
        .branch(&view, TreeRequestId(100), other, BranchAction::Expand)
        .unwrap();
    let job = fixture.session.take_work().unwrap().unwrap();
    fixture
        .session
        .branch(&view, TreeRequestId(101), deepest, BranchAction::Expand)
        .unwrap();
    // A cancelled build stands in for a display projection that fails even
    // after the branch is restored with its error: the row is rejected.
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(!fixture.session.apply(job.run(), &cancelled).unwrap());
    // The worker flushes notices only after its next pump has taken work,
    // and that request cannot start while every listing permit is held.
    let root = fixture.session.tree.root();
    let held = (0..8)
        .map(|_| {
            fixture
                .session
                .tree
                .request(root, TreeRequest::Refresh)
                .unwrap()
        })
        .collect::<Vec<_>>();
    assert!(fixture.session.take_work().unwrap().is_none());
    drop(held);
    let rejected = std::iter::from_fn(|| fixture.session.take_branch_notice())
        .map(|event| match event {
            midnight_core::TreeEvent::Rejected { request, row, .. } => (request, row),
            other => panic!("row rejection expected: {other:?}"),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        rejected,
        [(TreeRequestId(100), other), (TreeRequestId(101), deepest)]
    );
}

#[test]
fn explicit_expand_beyond_the_projection_budget_fails_its_row_and_keeps_the_session() {
    // Each path is legitimate (< 4 KiB). 2,500 children fit the tree's own budget,
    // which does not charge display paths, but not the 16 MiB display projection.
    let mut root = std::env::temp_dir().join("midnight-explicit-long-projection");
    for _ in 0..185 {
        root.push("valid-segment-1234");
    }
    let mut fixture = fixture_with_root_path(0, EntryKind::Directory, Some(root.clone()));
    let mut children = Vec::new();
    for value in 10..2510 {
        let name = format!("child-{value}");
        children.push(directory(value, &name));
        fixture
            .graph
            .target_paths
            .lock()
            .unwrap()
            .insert(value, root.join("z-parent").join(&name));
    }
    fixture.graph.rows.lock().unwrap().insert(1, children);
    let view = fixture.session.projection().clone();
    assert!(fixture.session.commit(&view));
    let parent = view
        .rows
        .iter()
        .find(|row| row.entry.display_name == "z-parent")
        .unwrap()
        .id;
    fixture
        .session
        .branch(&view, TreeRequestId(1), parent, BranchAction::Expand)
        .unwrap();
    let job = fixture.session.take_work().unwrap().unwrap();
    assert!(
        fixture
            .session
            .apply(job.run(), &Cancellation::default())
            .unwrap(),
        "the row failure is published"
    );
    let failed = fixture.session.projection().clone();
    assert_eq!(failed.stamp.session, view.stamp.session);
    assert_eq!(failed.rows.len(), view.rows.len());
    let row = &failed.rows[failed.index.row_positions[&parent]];
    assert_eq!(row.disclosure, midnight_core::TreeDisclosure::Failed);
    assert!(!row.expanded);
    assert!(
        row.error
            .as_deref()
            .is_some_and(|error| error.contains("resource budget"))
    );
    // The session keeps serving other branches.
    assert!(fixture.session.commit(&failed));
    let other = failed
        .rows
        .iter()
        .find(|row| row.entry.display_name == "a-parent")
        .unwrap()
        .id;
    fixture
        .session
        .branch(&failed, TreeRequestId(2), other, BranchAction::Expand)
        .unwrap();
    let job = fixture.session.take_work().unwrap().unwrap();
    assert!(
        fixture
            .session
            .apply(job.run(), &Cancellation::default())
            .unwrap()
    );
}

#[test]
fn admitted_target_lease_survives_session_navigation_then_revokes_on_release() {
    let mut fixture = fixture();
    let view = fixture.session.projection().clone();
    fixture.session.commit(&view);
    let capture = fixture
        .session
        .capture_target(&view, view.rows[0].id, &Cancellation::default())
        .unwrap();
    drop(fixture.session);
    assert!(capture.target.value().is_ok());
    let target = capture.target;
    drop(capture._registration);
    assert!(matches!(target.value(), Err(ProviderError::StaleReference)));
}

#[tokio::test]
async fn cancelled_waiter_and_session_keep_worker_slots_until_the_blocked_call_finishes() {
    let mut fixture = fixture();
    let budget = fixture.session.budget.clone();
    let view = fixture.session.projection().clone();
    fixture.session.commit(&view);
    fixture
        .session
        .branch(
            &view,
            TreeRequestId(1),
            view.rows[1].id,
            BranchAction::Expand,
        )
        .unwrap();
    let work = fixture.session.take_work().unwrap().unwrap();
    let (entered_send, entered) = std::sync::mpsc::channel();
    let (release, release_receive) = std::sync::mpsc::channel();
    *fixture.graph.blocked.lock().unwrap() = Some((entered_send, release_receive));
    let worker = tokio::task::spawn_blocking(move || work.run());
    let waiter = tokio::spawn(worker);
    entered
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    waiter.abort();
    drop(fixture.session);
    assert_eq!(
        budget.listing.available_permits(),
        1,
        "navigation retains its other slot"
    );
    assert!(
        budget.acquire(false).unwrap().is_none(),
        "cancelled call must retain the branch slot"
    );
    release.send(()).unwrap();
    // Both listing slots and the branch slot return once the blocked call has really
    // finished. The worker's permit releases its listing grant before its branch grant,
    // so wait for both instead of racing the branch release on the blocking thread.
    let both = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        budget.listing.clone().acquire_many_owned(2),
    )
    .await
    .unwrap()
    .unwrap();
    let branch = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        budget.branch.clone().acquire_owned(),
    )
    .await
    .unwrap()
    .unwrap();
    drop((both, branch));
    assert!(budget.acquire(false).unwrap().is_some());
}

#[test]
fn collapse_discards_a_late_branch_reply_and_prunes_its_queue() {
    let mut fixture = fixture();
    let view = fixture.session.projection().clone();
    fixture.session.commit(&view);
    let row = view.rows[1].id;
    fixture
        .session
        .branch(&view, TreeRequestId(1), row, BranchAction::Expand)
        .unwrap();
    let work = fixture.session.take_work().unwrap().unwrap();
    fixture
        .session
        .branch(&view, TreeRequestId(2), row, BranchAction::Collapse)
        .unwrap();
    assert!(
        !fixture
            .session
            .apply(work.run(), &Cancellation::default())
            .unwrap()
    );
    fixture
        .session
        .reproject(ProjectionOptions::default(), &Cancellation::default())
        .unwrap();
    assert_eq!(fixture.session.projection().rows.len(), 3);
    assert!(!fixture.session.projection().rows[1].expanded);
    assert_eq!(fixture.session.queued(), 0);
}

#[test]
fn disclosure_update_preserves_layout_while_expansion_changes_it() {
    let mut fixture = fixture();
    let view = fixture.session.projection().clone();
    fixture.session.commit(&view);
    fixture
        .session
        .branch(
            &view,
            TreeRequestId(1),
            view.rows[1].id,
            BranchAction::Probe,
        )
        .unwrap();
    let probe = fixture.session.take_work().unwrap().unwrap();
    fixture
        .session
        .apply(probe.run(), &Cancellation::default())
        .unwrap();
    let collapsed = fixture.session.projection().clone();
    assert_eq!(collapsed.layout_revision, view.layout_revision);
    assert_eq!(
        collapsed.rows[1].disclosure,
        midnight_core::TreeDisclosure::Collapsed
    );
    fixture.session.commit(&collapsed);
    fixture
        .session
        .branch(
            &collapsed,
            TreeRequestId(2),
            collapsed.rows[1].id,
            BranchAction::Expand,
        )
        .unwrap();
    let expand = fixture.session.take_work().unwrap().unwrap();
    fixture
        .session
        .apply(expand.run(), &Cancellation::default())
        .unwrap();
    assert_ne!(
        fixture.session.projection().layout_revision,
        collapsed.layout_revision
    );
}

#[test]
fn branch_result_cannot_cross_to_a_replacement_session_with_the_same_navigation() {
    let mut old = fixture();
    let view = old.session.projection().clone();
    old.session.commit(&view);
    old.session
        .branch(
            &view,
            TreeRequestId(1),
            view.rows[1].id,
            BranchAction::Expand,
        )
        .unwrap();
    let work = old.session.take_work().unwrap().unwrap();
    let mut replacement = fixture();
    assert_ne!(
        replacement.session.projection().stamp.session,
        view.stamp.session
    );
    assert!(
        !replacement
            .session
            .apply(work.run(), &Cancellation::default())
            .unwrap()
    );
    assert_eq!(replacement.session.projection().rows.len(), 3);
}

#[test]
fn expanding_an_empty_directory_publishes_confirmed_empty_without_a_false_expanded_affordance() {
    let mut fixture = fixture();
    let view = fixture.session.projection().clone();
    fixture.session.commit(&view);
    fixture
        .session
        .branch(
            &view,
            TreeRequestId(1),
            view.rows[0].id,
            BranchAction::Expand,
        )
        .unwrap();
    let work = fixture.session.take_work().unwrap().unwrap();
    assert!(
        fixture
            .session
            .apply(work.run(), &Cancellation::default())
            .unwrap()
    );
    let row = &fixture.session.projection().rows[0];
    assert_eq!(row.disclosure, midnight_core::TreeDisclosure::Empty);
    assert!(!row.expanded);
}

#[test]
fn tree_limit_rejection_preserves_the_complete_flat_listing_before_provider_work() {
    let fixture = fixture();
    let entries: Arc<[_]> = (0..10_000)
        .map(|id| {
            midnight_core::Entry::new(
                EntryId(id),
                fixture._directory.path().join(format!("file-{id}")),
                EntryKind::File,
            )
        })
        .collect::<Vec<_>>()
        .into();
    let root = TreeRootSnapshot {
        pane: PaneId::Left,
        navigation: NavigationId(8),
        index: Arc::new(midnight_core::DirectoryIndex::from_entries(&entries)),
        entries: entries.clone(),
    };
    let retained = root.clone();
    let result = Session::new(
        root,
        OpenedLocation {
            mount: fixture.graph.clone(),
            root: token(0),
        },
        Arc::new(ProviderRegistry::default()),
        WorkerBudget::new(Arc::new(Semaphore::new(2))),
        ProjectionOptions::default(),
        &Cancellation::default(),
        crate::ReportArena::testing(),
    );
    assert!(matches!(result, Err(ProviderError::ResourceLimited)));
    assert_eq!(fixture.graph.lists.load(Ordering::Relaxed), 1);
    assert_eq!(retained.entries.len(), 10_000);
    assert!(Arc::ptr_eq(&retained.entries, &entries));
}

#[test]
fn root_preflight_charges_the_boxed_node_of_each_archive_row() {
    // Captions fill the preflight budget to within one archive node per row.
    let count = 4_000;
    let node = std::mem::size_of::<midnight_core::ArchiveNode>();
    let inline = |caption: usize| std::mem::size_of::<midnight_core::Entry>() + 1 + 2 * caption;
    let caption = (TreeProjection::MAX_BYTES / count - inline(0)) / 2;
    let entries: Arc<[midnight_core::Entry]> = (0..count as u64)
        .map(|id| {
            let mut entry = midnight_core::Entry::from_archive(midnight_core::ArchiveNode {
                id: midnight_core::VirtualEntryId {
                    mount: 1,
                    entry: id + 2,
                },
                parent: 1,
                raw_name: Arc::from(*b"a"),
                display_name: String::new(),
                kind: EntryKind::File,
                size: None,
                readable: true,
                modified: None,
                unix_mode: None,
                windows_attributes: None,
                access: Default::default(),
            });
            entry.display_name = String::with_capacity(caption);
            entry
        })
        .collect::<Vec<_>>()
        .into();
    let charged = entries
        .iter()
        .map(|entry| {
            assert!(entry.path.capacity() == 0 && entry.name.capacity() == 0);
            inline(entry.display_name.capacity())
        })
        .sum::<usize>();
    assert!(charged <= TreeProjection::MAX_BYTES);
    assert!(charged + count * node > TreeProjection::MAX_BYTES);
    let root = TreeRootSnapshot {
        pane: PaneId::Left,
        navigation: NavigationId(1),
        index: Arc::new(midnight_core::DirectoryIndex::from_entries(&entries)),
        entries,
    };
    assert!(root.within_payload_budget());
    assert_eq!(
        preflight_root(&root, &Cancellation::default()),
        Err(ProviderError::ResourceLimited),
        "each boxed archive node counts toward the root budget"
    );
}

#[test]
fn filtering_retains_unselectable_ancestor_context_and_rebases_selection_by_occurrence() {
    let mut fixture = fixture();
    let first = fixture.session.projection().clone();
    fixture.session.commit(&first);
    fixture
        .session
        .branch(
            &first,
            TreeRequestId(1),
            first.rows[1].id,
            BranchAction::Expand,
        )
        .unwrap();
    let work = fixture.session.take_work().unwrap().unwrap();
    fixture
        .session
        .apply(work.run(), &Cancellation::default())
        .unwrap();
    let expanded = fixture.session.projection().clone();
    let selected =
        midnight_core::TreeSelectionSnapshot::from_bits(expanded.clone(), vec![0b1111]).unwrap();
    fixture
        .session
        .reproject(
            ProjectionOptions {
                filter: midnight_core::PanelFilter {
                    enabled: true,
                    mode: midnight_core::FilterMode::Expression,
                    expression: "name = \"child\"".into(),
                    case_sensitive: true,
                },
                ..Default::default()
            },
            &Cancellation::default(),
        )
        .unwrap();
    let filtered = fixture.session.projection().clone();
    assert_eq!(
        filtered
            .rows
            .iter()
            .map(|row| row.entry.display_name.as_str())
            .collect::<Vec<_>>(),
        ["z-parent", "child"]
    );
    assert!(filtered.rows[0].context_only);
    assert!(!filtered.rows[0].selectable);
    assert!(filtered.rows[1].selectable);
    assert_ne!(expanded.layout_revision, filtered.layout_revision);
    let selected = selected.rebase(filtered.clone()).unwrap();
    assert_eq!(selected.len(), 1);
    assert!(selected.contains_row(filtered.rows[1].id));
    fixture.session.commit(&filtered);
    assert!(matches!(
        fixture
            .session
            .capture_target(&filtered, filtered.rows[0].id, &Cancellation::default()),
        Err(ProviderError::Unsupported)
    ));
}

#[path = "tree_metadata_capture_tests.rs"]
mod metadata_capture_tests;

#[test]
fn acknowledged_row_gesture_never_rebinds_a_replaced_or_hidden_occurrence() {
    for replace in [false, true] {
        let mut fixture = fixture();
        let initial = fixture.session.projection().clone();
        let parent = initial
            .rows
            .iter()
            .find(|row| row.entry.name == "z-parent")
            .unwrap()
            .id;
        fixture.session.commit(&initial);
        fixture
            .session
            .branch(&initial, TreeRequestId(1), parent, BranchAction::Expand)
            .unwrap();
        let job = fixture.session.take_work().unwrap().unwrap();
        fixture
            .session
            .apply(job.run(), &Cancellation::default())
            .unwrap();
        let visible = fixture.session.projection().clone();
        fixture.session.commit(&visible);
        let child = visible
            .rows
            .iter()
            .find(|row| row.parent == Some(parent))
            .unwrap()
            .id;
        if replace {
            fixture
                .graph
                .rows
                .lock()
                .unwrap()
                .insert(1, vec![directory(7, "child")]);
            fixture
                .session
                .branch(&visible, TreeRequestId(2), parent, BranchAction::Refresh)
                .unwrap();
            let job = fixture.session.take_work().unwrap().unwrap();
            fixture
                .session
                .apply(job.run(), &Cancellation::default())
                .unwrap();
        } else {
            fixture
                .session
                .branch(&visible, TreeRequestId(2), parent, BranchAction::Collapse)
                .unwrap();
            fixture
                .session
                .update_projection(&Cancellation::default())
                .unwrap();
        }
        let calls = fixture.graph.target_calls.load(Ordering::SeqCst);
        assert!(
            fixture
                .session
                .navigate(
                    &visible,
                    TreeRequestId(3),
                    child,
                    NavigationId(8),
                    &Cancellation::default()
                )
                .is_err()
        );
        assert!(
            fixture
                .session
                .branch(&visible, TreeRequestId(3), child, BranchAction::Expand)
                .is_err()
        );
        assert_eq!(
            fixture.graph.target_calls.load(Ordering::SeqCst),
            calls,
            "stale row must not reach the provider"
        );
    }
}

#[test]
fn explicit_size_sort_uses_cached_totals_for_ordinary_and_linked_folders() {
    for kind in [EntryKind::Directory, EntryKind::DirectoryLink] {
        let mut fixture = fixture_with_directory_kind(1, kind);
        let initial = fixture.session.projection().clone();
        let sizes = initial
            .rows
            .iter()
            .filter_map(|row| {
                let bytes = match row.entry.display_name.as_str() {
                    "a-parent" => 10,
                    "z-parent" => 20,
                    _ => return None,
                };
                Some((
                    row.id,
                    midnight_core::FolderSize {
                        bytes,
                        finished: true,
                        ..Default::default()
                    },
                ))
            })
            .collect();
        fixture.session.size_sort(Arc::new(sizes));
        assert!(Arc::ptr_eq(fixture.session.projection(), &initial));
        for (request, descending, expected) in [
            (
                1,
                false,
                ["a-parent", "z-parent", "b-folder-000", "file.txt"],
            ),
            (
                2,
                true,
                ["z-parent", "a-parent", "b-folder-000", "file.txt"],
            ),
        ] {
            let current = fixture.session.publication().unwrap();
            assert!(fixture.session.commit(&current.view));
            let changed = fixture
                .session
                .reproject_request(
                    &midnight_core::TreeReprojectRequest {
                        view: current.view,
                        request: TreeRequestId(request),
                        selection_revision: current.selection_revision,
                        selection: current.selection,
                        options: midnight_core::TreeProjectionOptions {
                            sort: midnight_core::SortSpec {
                                column: midnight_core::SortColumn::Size,
                                descending,
                            },
                            ..Default::default()
                        },
                    },
                    &Cancellation::default(),
                )
                .unwrap();
            assert_eq!(
                changed
                    .view
                    .rows
                    .iter()
                    .map(|row| row.entry.display_name.as_str())
                    .collect::<Vec<_>>(),
                expected,
                "kind {kind:?}, descending {descending}"
            );
        }
    }
}

#[test]
fn filtering_overlapping_matches_keeps_intervening_and_shared_ancestor_context() {
    let mut fixture = fixture();
    {
        let mut rows = fixture.graph.rows.lock().unwrap();
        rows.insert(1, vec![directory(4, "child"), directory(7, "keep")]);
        rows.insert(4, vec![directory(6, "grandchild")]);
        rows.insert(6, vec![directory(8, "leaf")]);
    }
    fixture.graph.target_paths.lock().unwrap().insert(
        8,
        fixture
            .graph
            .root_path
            .join("z-parent/child/grandchild/leaf"),
    );
    for (request, name) in [(1, "z-parent"), (2, "child"), (3, "grandchild")] {
        let view = fixture.session.projection().clone();
        assert!(fixture.session.commit(&view));
        let row = view
            .rows
            .iter()
            .find(|row| row.entry.display_name == name)
            .unwrap()
            .id;
        fixture
            .session
            .branch(&view, TreeRequestId(request), row, BranchAction::Expand)
            .unwrap();
        let job = fixture.session.take_work().unwrap().unwrap();
        fixture
            .session
            .apply(job.run(), &Cancellation::default())
            .unwrap();
    }
    for (expression, contexts, search_rows) in [
        (
            "name = \"leaf\" or name = \"keep\"",
            [true, true, true, false, false],
            vec![],
        ),
        (
            "name = \"child\" or name = \"leaf\" or name = \"keep\"",
            [true, false, true, false, false],
            vec![1],
        ),
    ] {
        fixture
            .session
            .reproject(
                ProjectionOptions {
                    filter: midnight_core::PanelFilter {
                        enabled: true,
                        mode: midnight_core::FilterMode::Expression,
                        expression: expression.into(),
                        case_sensitive: true,
                    },
                    search: midnight_core::TreeSearchOptions {
                        query: "CH".into(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                &Cancellation::default(),
            )
            .unwrap();
        let filtered = fixture.session.projection();
        assert_eq!(
            filtered
                .rows
                .iter()
                .map(|row| row.entry.display_name.as_str())
                .collect::<Vec<_>>(),
            ["z-parent", "child", "grandchild", "leaf", "keep"]
        );
        for (row, context_only) in filtered.rows.iter().zip(contexts) {
            assert_eq!(row.context_only, context_only);
            assert_eq!(row.selectable, !context_only);
            if context_only {
                assert_eq!(row.prefix_end, 0);
                assert!(!row.search_match);
            }
        }
        assert_eq!(&*filtered.index.search_rows, search_rows);
    }
}

#[test]
fn retained_row_membership_keeps_collapsed_children_but_excludes_removed_children() {
    let mut fixture = fixture();
    let parent = fixture.session.projection().rows[1].id;
    let expanded = action_capture_tests::expand(&mut fixture.session, parent);
    let child = expanded
        .view
        .rows
        .iter()
        .find(|row| row.parent == Some(parent))
        .unwrap()
        .id;
    assert!(fixture.session.retains_row(child));
    fixture
        .session
        .branch(
            &expanded.view,
            TreeRequestId(2),
            parent,
            BranchAction::Collapse,
        )
        .unwrap();
    fixture
        .session
        .update_projection(&Cancellation::default())
        .unwrap();
    let collapsed = fixture.session.projection().clone();
    assert!(!collapsed.index.row_positions.contains_key(&child));
    assert!(fixture.session.retains_row(child));
    fixture.graph.rows.lock().unwrap().insert(1, vec![]);
    assert!(fixture.session.commit(&collapsed));
    fixture
        .session
        .branch(&collapsed, TreeRequestId(3), parent, BranchAction::Refresh)
        .unwrap();
    let job = fixture.session.take_work().unwrap().unwrap();
    fixture
        .session
        .apply(job.run(), &Cancellation::default())
        .unwrap();
    assert!(!fixture.session.retains_row(child));
    assert!(fixture.session.retains_row(parent));
}
