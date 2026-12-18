//! Real job callbacks keep presentation closure separate from operation decisions.
#[path = "support/window_input.rs"]
mod input;
use crate::support::{clipboard_copy, modeless, owned_commands};

use midnight_core::*;
use midnight_ui::{BeginOwned, MainWindow, NoticePresentation, Presenter, refresh};
use slint::{
    ComponentHandle, Model,
    platform::{Key, WindowAdapter, WindowEvent, software_renderer::MinimalSoftwareWindow},
};
use std::{
    cell::{Cell, RefCell},
    io,
    path::Path,
    rc::Rc,
    sync::Arc,
};

struct Boundary {
    windows: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>,
    refuse_window: Rc<Cell<bool>>,
    attempts: Rc<Cell<usize>>,
}
impl slint::platform::Platform for Boundary {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        self.attempts.set(self.attempts.get() + 1);
        if self.refuse_window.replace(false) {
            return Err("injected native creation failure".into());
        }
        let native = MinimalSoftwareWindow::new(
            slint::platform::software_renderer::RepaintBufferType::NewBuffer,
        );
        self.windows.borrow_mut().push(native.clone());
        Ok(native)
    }
}

struct Harness {
    main: MainWindow,
    refuse_window: Rc<Cell<bool>>,
    attempts: Rc<Cell<usize>>,
    windows: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>,
    state: Rc<RefCell<Presenter>>,
    commands: Rc<RefCell<Vec<Command>>>,
    refuse: Rc<Cell<bool>>,
    begin: BeginOwned,
}
impl Harness {
    fn new() -> Self {
        let windows = Rc::new(RefCell::new(Vec::new()));
        let refuse_window = Rc::new(Cell::new(false));
        let attempts = Rc::new(Cell::new(0));
        slint::platform::set_platform(Box::new(Boundary {
            windows: windows.clone(),
            refuse_window: refuse_window.clone(),
            attempts: attempts.clone(),
        }))
        .unwrap();
        let main = MainWindow::new().unwrap();
        let path = std::env::temp_dir().join("native-jobs-owned-fixture");
        let state = Rc::new(RefCell::new(Presenter::new(path.clone(), path)));
        let commands = Rc::new(RefCell::new(Vec::new()));
        let refuse = Rc::new(Cell::new(false));
        let gate = refuse.clone();
        let saved = commands.clone();
        let send: Rc<dyn Fn(Command) -> bool> = Rc::new(move |command| {
            if gate.get()
                && matches!(
                    command,
                    Command::DecideCopy(_)
                        | Command::ResolveMetadataConflict { .. }
                        | Command::CancelCopy(_)
                        | Command::CopyCancelConfirmation { .. }
                        | Command::CancelOperation(_)
                        | Command::SetCopyPaused { .. }
                        | Command::SetOperationPaused { .. }
                )
            {
                return false;
            }
            saved.borrow_mut().push(command);
            true
        });
        let begin = owned_commands::install(&main, state.clone(), send);
        main.set_preferences_ready(true);
        main.show().unwrap();
        main.window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        modeless::draw(&windows.borrow()[0], 900, 600, "jobs-owner");
        commands.borrow_mut().clear();
        Self {
            main,
            refuse_window,
            attempts,
            windows,
            state,
            commands,
            refuse,
            begin,
        }
    }
    fn apply(&self, event: Event) {
        owned_commands::run(&self.state, &self.begin, |presenter, send| {
            presenter.apply_with_sender(event, send);
        });
        refresh(&self.main, &self.state.borrow());
    }
    fn start(&self, id: u64) {
        self.apply(clipboard_copy::read_event(
            &self.main,
            &self.commands,
            std::env::temp_dir().join(format!("native-jobs-source-{id}")),
        ));
        assert!(
            self.main
                .get_operations()
                .iter()
                .any(|row| row.identity == format!("copy-job:{id}")),
            "fixture must use the actual assigned operation ID"
        );
    }
    fn complete(&self, id: u64) {
        let mut progress = CopyProgress::queued(
            OperationId(id),
            "destination".into(),
            1,
            TransferIntent::Copy,
        );
        progress.state = CopyOperationState::Completed;
        self.apply(Event::Copy(CopyEvent::Progress(Arc::new(progress))));
    }
    fn confirmation_token(&self, id: u64) -> u64 {
        self.commands
            .borrow()
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::CopyCancelConfirmation {
                    id: target,
                    token,
                    action: CopyCancelConfirmationAction::Begin,
                } if target.0 == id => Some(*token),
                _ => None,
            })
            .expect("confirmation should request the hold for this job")
    }
    fn copy_progress(
        &self,
        id: u64,
        intent: TransferIntent,
        state: CopyOperationState,
        ready: Option<u64>,
    ) {
        let mut progress = CopyProgress::queued(OperationId(id), "destination".into(), 1, intent);
        progress.state = state;
        progress.cancel_confirmation_ready = ready;
        progress.paused = ready.is_some();
        progress.pause_requested = ready.is_some();
        self.apply(Event::Copy(CopyEvent::Progress(Arc::new(progress))));
    }
    fn acknowledge_confirmation(&self, id: u64, intent: TransferIntent) -> u64 {
        let token = self.confirmation_token(id);
        self.copy_progress(id, intent, CopyOperationState::Running, Some(token));
        token
    }
    fn failure(&self, id: u64, version: u64) {
        self.apply(Event::Copy(CopyEvent::Failure(Arc::new(CopyFailure {
            id: OperationId(id),
            version,
            error: FsError::from_io(
                "write",
                Path::new("destination/file.txt"),
                io::Error::from(io::ErrorKind::PermissionDenied),
            ),
            source: Some("source/file.txt".into()),
            destination: "destination/file.txt".into(),
            stage: CopyErrorStage::Writing,
            can_retry: true,
            can_skip: true,
        }))));
    }
    fn children(&self, expected: usize) -> Vec<Rc<MinimalSoftwareWindow>> {
        slint::platform::update_timers_and_animations();
        let children: Vec<_> = self
            .windows
            .borrow()
            .iter()
            .skip(1)
            .filter(|w| w.window().is_visible())
            .cloned()
            .collect();
        assert_eq!(
            children.len(),
            expected,
            "Jobs and decisions must own independent visible adapters"
        );
        assert!(
            !self.main.get_dialog_input_blocked(),
            "modeless jobs must not block the owner"
        );
        assert!(
            i_slint_core::window::WindowInner::from_pub(self.main.window())
                .active_popups()
                .is_empty()
        );
        for child in &children {
            modeless::draw(child, 820, 500, "jobs-child");
        }
        children
    }
    fn choices(&self) -> Vec<(OperationId, u64, CopyChoice)> {
        self.commands
            .borrow()
            .iter()
            .filter_map(|c| match c {
                Command::DecideCopy(d) => Some((d.id, d.version, d.choice.clone())),
                _ => None,
            })
            .collect()
    }
}

/// A decision window's one Decide later control, the footer button: the native
/// frame's X closes the window, so the header has no second X.
fn later_control(decision: &MinimalSoftwareWindow) -> i_slint_core::item_tree::ItemRc {
    let [later] = modeless::accessible_items(
        decision,
        i_slint_core::items::AccessibleRole::Button,
        "Decide later",
    )
    .try_into()
    .unwrap_or_else(|found: Vec<_>| {
        panic!(
            "expected only the footer's Decide later, found {}",
            found.len()
        )
    });
    later
}

/// The Jobs row whose accessible value is this job identity.
fn job_row(jobs: &MinimalSoftwareWindow, identity: &str) -> i_slint_core::item_tree::ItemRc {
    use i_slint_core::{accessibility::AccessibleStringProperty, item_tree::ItemRc};
    fn find(item: ItemRc, identity: &str) -> Option<ItemRc> {
        if item
            .accessible_string_property(AccessibleStringProperty::Value)
            .is_some_and(|v| v == identity)
        {
            return Some(item);
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            child = item.next_sibling();
            if let Some(found) = find(item, identity) {
                return Some(found);
            }
        }
        None
    }
    let root =
        ItemRc::new_root(i_slint_core::window::WindowInner::from_pub(jobs.window()).component());
    find(root, identity).unwrap_or_else(|| panic!("Jobs shows no row {identity}"))
}

#[test]
fn native_jobs_close_never_cancels_and_manual_completion_stays_visible() {
    let h = Harness::new();
    h.main.invoke_show_operations();
    let jobs = h.children(1).remove(0);
    h.start(1);
    h.complete(1);
    assert!(
        Rc::ptr_eq(&jobs, &h.children(1)[0]),
        "refresh retains the actual Jobs occurrence"
    );
    h.commands.borrow_mut().clear();
    jobs.window().dispatch_event(WindowEvent::CloseRequested);
    h.children(0);
    assert!(
        h.commands.borrow().is_empty(),
        "native Jobs close is presentation-only"
    );
    h.main.invoke_show_operations();
    let reopened = h.children(1).remove(0);
    input::key(&reopened, Key::Escape);
    h.children(0);
    assert!(h.commands.borrow().is_empty());
}

#[test]
fn native_automatic_jobs_close_after_success_but_keep_the_history() {
    let h = Harness::new();
    h.start(1);
    h.children(1);
    h.complete(1);
    h.children(0);
    h.main.invoke_show_operations();
    let jobs = h.children(1).remove(0);
    assert!(
        modeless::accessible_item(
            &jobs,
            i_slint_core::items::AccessibleRole::Text,
            "Completed"
        )
        .is_some()
    );
}

#[test]
fn drops_open_copy_and_move_progress_and_keep_finished_jobs() {
    let h = Harness::new();
    for (id, intent) in [(1, TransferIntent::Copy), (2, TransferIntent::Move)] {
        h.apply(Event::DragDrop(DragDropEvent::DropAccepted {
            confirm_move: false,
            drag: None,
            token: DropToken(id),
            pane: PaneId::Right,
            item_count: 1,
            intent,
            verification: None,
            destination: Arc::new(std::env::temp_dir().join("drop-jobs-destination")),
        }));
        let progress = h.children(1).remove(0);
        h.copy_progress(id, intent, CopyOperationState::Running, None);
        assert!(Rc::ptr_eq(&progress, &h.children(1)[0]));
        h.copy_progress(id, intent, CopyOperationState::Completed, None);
        h.children(0);
    }

    h.main.invoke_show_operations();
    let jobs = h.children(1).remove(0);
    input::click(&jobs, &job_row(&jobs, "copy-job:1"));
    modeless::click(&jobs, "Open");
    let children = h.children(2);
    assert!(Rc::ptr_eq(&jobs, &children[0]));
    assert!(outcome_notices::shows(&children[1], "Completed"));
}

#[test]
fn native_decision_later_keeps_jobs_and_retry_uses_the_exact_revision() {
    let h = Harness::new();
    h.start(1);
    let jobs = h.children(1).remove(0);
    h.failure(1, 9);
    let children = h.children(2);
    assert!(Rc::ptr_eq(&jobs, &children[0]));
    let decision = children[1].clone();
    let footer = later_control(&decision);
    modeless::click_item(&decision, &footer, "Decide later");
    assert!(h.choices().is_empty(), "Later must not send Cancel or Skip");
    assert!(Rc::ptr_eq(&jobs, &h.children(1)[0]));
    refresh(&h.main, &h.state.borrow());
    h.children(1);
    modeless::click(&jobs, "Resolve");
    let decision = h.children(2).pop().unwrap();
    h.refuse.set(true);
    modeless::click(&decision, "Retry");
    assert!(h.choices().is_empty());
    assert!(
        decision.window().is_visible(),
        "rejected admission preserves an actionable prompt"
    );
    h.refuse.set(false);
    modeless::click(&decision, "Retry");
    assert!(matches!(
        h.choices().as_slice(),
        [(OperationId(1), 9, CopyChoice::Retry)]
    ));
    assert!(Rc::ptr_eq(&jobs, &h.children(1)[0]));
}

#[test]
fn native_decision_escape_and_x_defer_exact_jobs_without_cancelling() {
    let h = Harness::new();
    // Escape, the window's X and Decide later only close the window.
    for (id, dismissal) in [(1, "Escape"), (2, "X"), (3, "Decide later")] {
        h.start(id);
        h.failure(id, id + 100);
        // Each started job keeps its progress window, plus this decision.
        let decision = h.children(id as usize + 1).pop().unwrap();
        modeless::draw(&decision, 320, 200, "jobs-decision-compact");
        match dismissal {
            "Escape" => input::key(&decision, Key::Escape),
            "X" => decision
                .window()
                .dispatch_event(WindowEvent::CloseRequested),
            _ => {
                let later = later_control(&decision);
                modeless::click_item(&decision, &later, "Decide later");
            }
        }
        assert!(
            h.choices().is_empty(),
            "{dismissal} must not cancel job {id}"
        );
        assert!(!decision.window().is_visible(), "{dismissal} closes it");
        h.children(id as usize);
    }
    h.main.invoke_show_operations();
    let jobs = h.children(4).pop().unwrap();
    for id in 1..=3_u64 {
        input::click(&jobs, &job_row(&jobs, &format!("copy-job:{id}")));
        modeless::click(&jobs, "Resolve");
        let decision = h.children(5).pop().unwrap();
        assert_eq!(
            h.main.get_copy_token(),
            format!("copy-error:{id}:{}", id + 100),
            "Resolve reopens the exact deferred decision"
        );
        modeless::click(&decision, "Cancel job");
        assert_eq!(h.choices().len(), id as usize);
        assert!(
            matches!(h.choices().last(), Some((target, version, CopyChoice::Cancel)) if *target == OperationId(id) && *version == id + 100)
        );
        h.children(4);
    }
}

#[test]
fn native_decision_new_revision_replaces_the_window_and_decides_exactly() {
    // decision_windows::tests proves that the retired window has no authority.
    let h = Harness::new();
    h.start(1);
    h.failure(1, 4);
    let old = h.children(2).pop().unwrap();
    h.failure(1, 5);
    let current = h.children(2).pop().unwrap();
    assert!(
        !Rc::ptr_eq(&old, &current),
        "new revision owns a new decision occurrence"
    );
    assert!(!old.window().is_visible());
    modeless::click(&current, "Skip");
    assert!(matches!(
        h.choices().as_slice(),
        [(OperationId(1), 5, CopyChoice::Skip)]
    ));
}

#[test]
fn native_metadata_decision_later_and_cancel_keep_exact_tokens() {
    let h = Harness::new();
    h.main.invoke_show_operations();
    h.apply(Event::Operation(OperationEvent::Progress(Arc::new(
        OperationProgress {
            pause_requested: false,
            paused: false,
            discovery: Default::default(),
            id: OperationId(91),
            kind: MutationKind::EditMetadata,
            state: OperationState::Running,
            total: 1,
            completed: 0,
            failed: 0,
            processed_entries: 0,
            throughput: Arc::default(),
            current_path: None,
            message: "Waiting for name conflict".into(),
            errors: Vec::new(),
            source_directory: "source".into(),
            renamed_to: None,
        },
    ))));
    let conflict = |token| {
        Event::Operation(OperationEvent::MetadataConflict(Arc::new(
            MetadataConflict {
                id: OperationId(91),
                token,
                source: "source/old.txt".into(),
                destination: "source/new.txt".into(),
            },
        )))
    };
    let resolved = || {
        h.commands
            .borrow()
            .iter()
            .any(|c| matches!(c, Command::ResolveMetadataConflict { .. }))
    };
    h.apply(conflict(8));
    let decision = h.children(2).pop().unwrap();
    let footer = later_control(&decision);
    modeless::click_item(&decision, &footer, "Decide later");
    assert!(!resolved());
    let jobs = h.children(1).remove(0);
    refresh(&h.main, &h.state.borrow());
    h.children(1);
    modeless::click(&jobs, "Resolve");
    let old = h.children(2).pop().unwrap();
    h.apply(conflict(9));
    let current = h.children(2).pop().unwrap();
    assert!(!Rc::ptr_eq(&old, &current) && !old.window().is_visible());
    // The window's X defers like Decide later; Jobs can resolve the same token.
    current.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(!resolved(), "X must not cancel the metadata job");
    h.children(1);
    modeless::click(&jobs, "Resolve");
    assert_eq!(h.main.get_metadata_conflict_token(), "metadata:91:9");
    let reopened = h.children(2).pop().unwrap();
    modeless::click(&reopened, "Cancel job");
    assert!(h.commands.borrow().iter().any(|c| matches!(
        c,
        Command::ResolveMetadataConflict {
            id: OperationId(91),
            token: 9,
            choice: MetadataConflictPolicy::Cancel,
        }
    )));
    h.children(1);
}

#[test]
fn native_jobs_resolve_selects_the_requested_metadata_job_across_refresh() {
    let h = Harness::new();
    h.main.invoke_show_operations();
    for id in [91, 92] {
        h.apply(Event::Operation(OperationEvent::Progress(Arc::new(
            OperationProgress {
                pause_requested: false,
                paused: false,
                discovery: Default::default(),
                id: OperationId(id),
                kind: MutationKind::EditMetadata,
                state: OperationState::Running,
                total: 1,
                completed: 0,
                failed: 0,
                processed_entries: 0,
                throughput: Arc::default(),
                current_path: None,
                message: "Waiting".into(),
                errors: Vec::new(),
                source_directory: "source".into(),
                renamed_to: None,
            },
        ))));
        h.apply(Event::Operation(OperationEvent::MetadataConflict(
            Arc::new(MetadataConflict {
                id: OperationId(id),
                token: id + 10,
                source: format!("source/{id}.txt").into(),
                destination: format!("target/{id}.txt").into(),
            }),
        )));
    }
    let children = h.children(2);
    let jobs = children[0].clone();
    let old = children[1].clone();
    input::click(&jobs, &job_row(&jobs, "metadata-job:92"));
    modeless::click(&jobs, "Resolve");
    assert_eq!(h.main.get_metadata_conflict_token(), "metadata:92:102");
    refresh(&h.main, &h.state.borrow());
    assert_eq!(
        h.main.get_metadata_conflict_token(),
        "metadata:92:102",
        "progress must not retarget the chosen job"
    );
    assert!(
        !old.window().is_visible(),
        "the chosen job replaces the first job's decision"
    );
    assert!(
        !h.commands
            .borrow()
            .iter()
            .any(|c| matches!(c, Command::ResolveMetadataConflict { .. }))
    );
    let current = h.children(2).pop().unwrap();
    modeless::click(&current, "Skip");
    assert!(h.commands.borrow().iter().any(|c| matches!(
        c,
        Command::ResolveMetadataConflict {
            id: OperationId(92),
            token: 102,
            choice: MetadataConflictPolicy::Skip,
        }
    )));
}

#[test]
fn native_decision_failed_creation_preserves_job_and_retries_only_on_resolve() {
    let h = Harness::new();
    h.start(1);
    let jobs = h.children(1).remove(0);
    h.refuse_window.set(true);
    h.failure(1, 6);
    let notice = creation_notice(&h, "Operation decision");
    assert!(!Rc::ptr_eq(&notice, &jobs));
    let attempts = h.attempts.get();
    for _ in 0..3 {
        refresh(&h.main, &h.state.borrow());
    }
    assert_eq!(
        h.attempts.get(),
        attempts,
        "progress must not repeatedly reopen a failed native host"
    );
    assert!(
        h.choices().is_empty(),
        "failed creation cannot cancel or skip the waiting job"
    );
    input::key(&notice, Key::Escape);
    assert!(h.main.window().is_visible());
    assert!(!h.main.get_embedded_modal_open());
    assert!(h.main.global::<NoticePresentation>().get_token().is_empty());
    h.children(1);
    h.refuse_window.set(false);
    modeless::click(&jobs, "Resolve");
    let decision = h.children(2).pop().unwrap();
    modeless::click(&decision, "Retry");
    assert!(matches!(
        h.choices().as_slice(),
        [(OperationId(1), 6, CopyChoice::Retry)]
    ));
}

fn visible_error(item: i_slint_core::item_tree::ItemRc) -> bool {
    use i_slint_core::accessibility::AccessibleStringProperty;
    if item.is_visible()
        && item.accessible_role() == i_slint_core::items::AccessibleRole::Text
        && item
            .accessible_string_property(AccessibleStringProperty::Label)
            .is_some_and(|text| text.contains("injected native creation failure"))
    {
        return true;
    }
    let mut child = item.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        if visible_error(item) {
            return true;
        }
    }
    false
}

fn creation_notice(h: &Harness, expected_title: &str) -> Rc<MinimalSoftwareWindow> {
    let attempts = h.attempts.get();
    let adapters = h.windows.borrow().len();
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
    }
    // Blocking Notice is embedded in Main. A surviving modeless Jobs adapter
    // must never be mistaken for the diagnostic's presentation owner.
    let notice = h.windows.borrow()[0].clone();
    modeless::draw(&notice, 320, 200, "jobs-creation-error-compact");
    assert!(notice.window().is_visible());
    assert_eq!(
        h.attempts.get(),
        attempts,
        "Notice attempted an extra OS adapter"
    );
    assert_eq!(h.windows.borrow().len(), adapters);
    let presentation = h.main.global::<NoticePresentation>();
    let generation = h.main.get_message_generation();
    assert_ne!(generation, 0, "creation failure must publish a diagnostic");
    assert_eq!(presentation.get_generation(), generation);
    assert_eq!(presentation.get_token().as_str(), generation.to_string());
    assert_eq!(presentation.get_title().as_str(), expected_title);
    assert_eq!(h.main.get_message_title().as_str(), expected_title);
    assert_eq!(presentation.get_body(), h.main.get_message_body());
    assert!(h.main.get_embedded_modal_open());
    assert!(!h.main.get_dialog_input_blocked());
    let inner = i_slint_core::window::WindowInner::from_pub(notice.window());
    let component = {
        let popups = inner.active_popups();
        let mut notices = popups.iter().filter(|popup| {
            !matches!(popup.window_kind, i_slint_core::window::WindowKind::ToolTip)
        });
        let popup = notices
            .next()
            .expect("creation failure must show a Main popup");
        assert!(notices.next().is_none(), "unexpected competing Main popup");
        popup.component.clone()
    };
    assert!(
        visible_error(i_slint_core::item_tree::ItemRc::new_root(component)),
        "the failure text must be visibly rendered in the compact owned notice"
    );
    notice
}

#[test]
fn native_jobs_failed_creation_reports_visibly_and_only_explicit_open_retries() {
    let h = Harness::new();
    h.refuse_window.set(true);
    h.main.invoke_show_operations();
    let notice = creation_notice(&h, "Jobs window");
    let attempts = h.attempts.get();
    assert!(
        h.commands.borrow().is_empty(),
        "failed Jobs creation is presentation-only"
    );
    input::key(&notice, Key::Escape);
    assert!(h.main.window().is_visible());
    assert!(!h.main.get_embedded_modal_open());
    assert!(h.main.global::<NoticePresentation>().get_token().is_empty());
    assert!(!h.main.get_operations_visible());
    for _ in 0..3 {
        refresh(&h.main, &h.state.borrow());
    }
    h.children(0);
    assert_eq!(
        h.attempts.get(),
        attempts,
        "ordinary refresh cannot repeatedly reopen failed Jobs"
    );
    h.main.invoke_show_operations();
    h.children(1);
    assert!(h.commands.borrow().is_empty());
}

/// Rename job 90 waiting for its overwrite decision, version 5.
fn rename_conflict(h: &Harness) {
    h.apply(Event::Operation(OperationEvent::Progress(Arc::new(
        OperationProgress {
            pause_requested: false,
            paused: false,
            discovery: Default::default(),
            id: OperationId(90),
            kind: MutationKind::Rename,
            state: OperationState::Running,
            total: 1,
            completed: 0,
            failed: 0,
            processed_entries: 0,
            throughput: Arc::default(),
            current_path: Some("source/old.txt".into()),
            message: String::new(),
            errors: vec![],
            source_directory: "source".into(),
            renamed_to: None,
        },
    ))));
    let item = |name| MutationItem {
        path: std::path::PathBuf::from(name),
        kind: EntryKind::File,
        metadata: EntryMetadata::default(),
    };
    h.apply(Event::Operation(OperationEvent::RenameConflict(Arc::new(
        CopyConflict {
            id: OperationId(90),
            version: 5,
            source: item("source/old.txt"),
            target: item("source/existing.txt"),
            destination: "source/existing.txt".into(),
            can_replace: true,
            can_merge: false,
        },
    ))));
}

fn rename_decisions(h: &Harness) -> Vec<(OperationId, u64, CopyChoice)> {
    h.commands
        .borrow()
        .iter()
        .filter_map(|c| match c {
            Command::DecideRename(d) => Some((d.id, d.version, d.choice.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn native_rename_decision_escape_and_x_defer_and_only_cancel_job_cancels() {
    let h = Harness::new();
    h.main.invoke_show_operations();
    rename_conflict(&h);
    let jobs = h.children(2).remove(0);
    for dismissal in ["Escape", "X"] {
        let decision = h.children(2).pop().unwrap();
        assert_eq!(h.main.get_copy_token(), "rename:90:5");
        if dismissal == "Escape" {
            input::key(&decision, Key::Escape);
        } else {
            decision
                .window()
                .dispatch_event(WindowEvent::CloseRequested);
        }
        assert!(
            rename_decisions(&h).is_empty(),
            "{dismissal} must not decide or cancel the rename"
        );
        assert!(!decision.window().is_visible(), "{dismissal} closes it");
        h.children(1);
        modeless::click(&jobs, "Resolve");
    }
    let decision = h.children(2).pop().unwrap();
    assert_eq!(
        h.main.get_copy_token(),
        "rename:90:5",
        "Resolve reopens the exact deferred rename decision"
    );
    modeless::click(&decision, "Cancel job");
    assert!(matches!(
        rename_decisions(&h).as_slice(),
        [(OperationId(90), 5, CopyChoice::Cancel)]
    ));
    assert!(h.choices().is_empty(), "a rename never decides a Copy");
    h.children(1);
}

#[test]
fn native_rename_overwrite_uses_shared_decision_and_exact_mutation_dispatch() {
    let h = Harness::new();
    h.main.invoke_show_operations();
    rename_conflict(&h);
    let decision = h.children(2).pop().unwrap();
    assert!(rename_decisions(&h).is_empty());
    modeless::click(&decision, "Decide later");
    let jobs = h.children(1).remove(0);
    modeless::click(&jobs, "Resolve");
    let decision = h.children(2).pop().unwrap();
    modeless::click(&decision, "Replace");
    assert!(h.commands.borrow().iter().any(|command| matches!(
        command,
        Command::DecideRename(CopyDecision {
            id: OperationId(90),
            version: 5,
            choice: CopyChoice::Replace {
                all: false,
                keep_original: false
            }
        })
    )));
    assert!(
        h.commands
            .borrow()
            .iter()
            .all(|command| !matches!(command, Command::DecideCopy(_)))
    );
    h.children(1);
}

/// The Jobs window follows its rows when they change in place, as a progress report
/// changes them (`operation_presentation::refresh`), not only when the model is
/// replaced: a job that finished enables the Clear actions.
#[test]
fn native_jobs_follow_rows_changed_in_place() {
    use i_slint_core::{accessibility::AccessibleStringProperty, items::AccessibleRole};
    let h = Harness::new();
    h.main.invoke_show_operations();
    h.start(1);
    // Jobs, then the job's own progress window.
    let jobs = h.children(2).remove(0);
    let model = h.main.get_operations();
    let rows = model
        .as_any()
        .downcast_ref::<slint::VecModel<midnight_ui::OperationRow>>()
        .expect("the Jobs rows are a VecModel");
    let enabled = |label: &str| {
        modeless::draw(&jobs, 820, 500, "jobs-in-place");
        modeless::accessible_item(&jobs, AccessibleRole::Button, label)
            .unwrap_or_else(|| panic!("no {label} button"))
            .accessible_string_property(AccessibleStringProperty::Enabled)
            .is_some_and(|enabled| enabled == "true")
    };
    assert!(!enabled("Clear all finished"), "the only job runs");
    let mut row = rows.row_data(0).unwrap();
    assert!(row.active);
    row.active = false;
    row.state = "Completed in place".into();
    rows.set_row_data(0, row);
    assert!(h.main.get_operations() == model, "the same model");
    assert!(enabled("Clear all finished"), "the finished row enables it");
    assert!(enabled("Clear finished without errors"));
    modeless::click(&jobs, "Clear all finished");
    assert_eq!(
        h.main.get_operations().row_count(),
        1,
        "the job really runs"
    );
}

#[test]
fn native_jobs_clear_actions_preserve_active_work_and_repair_selected_details() {
    let h = Harness::new();
    h.main.invoke_show_operations();
    h.start(1);
    h.complete(1);
    h.start(2);
    let mut failed = CopyProgress::queued(
        OperationId(2),
        "failed-target".into(),
        1,
        TransferIntent::Move,
    );
    failed.state = CopyOperationState::Failed;
    failed.failed = 1;
    h.apply(Event::Copy(CopyEvent::Progress(Arc::new(failed))));
    h.start(3);
    let jobs = h.children(3).remove(0);
    h.commands.borrow_mut().clear();
    modeless::click(&jobs, "Clear finished without errors");
    assert_eq!(
        h.main
            .get_operations()
            .iter()
            .map(|r| r.identity.to_string())
            .collect::<Vec<_>>(),
        ["copy-job:3", "copy-job:2"]
    );
    assert!(
        h.commands.borrow().is_empty(),
        "clearing receipts must not dispatch cancellation or filesystem work"
    );
    modeless::draw(&jobs, 820, 500, "jobs-cleared-success");
    modeless::click(&jobs, "Copy details");
    assert!(h.commands.borrow().iter().any(
        |command| matches!(command, Command::CopyText { text, .. } if text.contains("Queued"))
    ));
    h.commands.borrow_mut().clear();
    modeless::click(&jobs, "Clear all finished");
    assert_eq!(
        h.main
            .get_operations()
            .iter()
            .map(|r| r.identity.to_string())
            .collect::<Vec<_>>(),
        ["copy-job:3"]
    );
    assert!(h.commands.borrow().is_empty());
    h.complete(3);
    modeless::draw(&jobs, 820, 500, "jobs-last-completed");
    modeless::click(&jobs, "Clear all finished");
    assert_eq!(h.main.get_operations().row_count(), 0);
    modeless::draw(&jobs, 320, 200, "jobs-empty-compact");
    h.children(1);
}

#[test]
fn independent_progress_windows_route_exact_jobs_and_manual_reopen_does_not_autoclose() {
    let h = Harness::new();
    h.start(1);
    h.copy_progress(1, TransferIntent::Copy, CopyOperationState::Running, None);
    let first = h.children(1).remove(0);
    h.start(2);
    h.copy_progress(2, TransferIntent::Copy, CopyOperationState::Running, None);
    let second = h.children(2).pop().unwrap();
    h.commands.borrow_mut().clear();
    modeless::click(&first, "Cancel operation");
    let first_token = h.acknowledge_confirmation(1, TransferIntent::Copy);
    h.children(2);
    h.commands.borrow_mut().clear();
    modeless::click(&first, "Cancel operation");
    h.children(2);
    assert!(matches!(
        h.commands.borrow().as_slice(),
        [Command::CopyCancelConfirmation {
            id: OperationId(1), token, action: CopyCancelConfirmationAction::Confirm,
        }] if *token == first_token
    ));
    h.copy_progress(
        1,
        TransferIntent::Copy,
        CopyOperationState::CancelRequested,
        None,
    );
    input::key(&first, Key::Escape);
    h.children(1);
    h.commands.borrow_mut().clear();
    input::key(&second, Key::Escape);
    let second_token = h.acknowledge_confirmation(2, TransferIntent::Copy);
    h.children(1);
    h.commands.borrow_mut().clear();
    modeless::click(&second, "Cancel operation");
    h.children(1);
    assert!(matches!(
        h.commands.borrow().as_slice(),
        [Command::CopyCancelConfirmation {
            id: OperationId(2), token, action: CopyCancelConfirmationAction::Confirm,
        }] if *token == second_token
    ));
    h.copy_progress(
        2,
        TransferIntent::Copy,
        CopyOperationState::CancelRequested,
        None,
    );
    input::key(&second, Key::Escape);
    h.commands.borrow_mut().clear();
    refresh(&h.main, &h.state.borrow());
    h.children(0);
    h.main.invoke_open_job_progress("copy-job:2".into());
    let reopened = h.children(1).pop().unwrap();
    h.complete(2);
    assert!(
        reopened.window().is_visible(),
        "manually reopened progress stays open"
    );
    h.complete(1);
    h.children(1);
    first.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(
        h.commands.borrow().is_empty(),
        "retired callbacks have no job authority"
    );
    h.main.invoke_show_operations();
    h.children(2);
    input::key(&reopened, Key::Escape);
    h.children(1);
    assert!(h.main.get_operations_visible());
}

#[test]
fn progress_close_retains_window_if_cancellation_cannot_be_admitted() {
    let h = Harness::new();
    h.start(1);
    h.copy_progress(1, TransferIntent::Copy, CopyOperationState::Running, None);
    let progress = h.children(1).remove(0);
    h.commands.borrow_mut().clear();
    progress
        .window()
        .dispatch_event(WindowEvent::CloseRequested);
    let confirmation = h.acknowledge_confirmation(1, TransferIntent::Copy);
    h.children(1);
    h.commands.borrow_mut().clear();
    h.refuse.set(true);
    assert!(h.commands.borrow().is_empty());
    assert!(h.main.get_operations().row_data(0).unwrap().cancellable);
    modeless::click(&progress, "Cancel operation");
    h.children(1);
    assert!(h.commands.borrow().is_empty());
    assert!(h.main.get_operations().row_data(0).unwrap().cancellable);
    modeless::accessible_item(
        &progress,
        i_slint_core::items::AccessibleRole::Button,
        "Continue",
    )
    .expect("rejected cancellation must retain the retryable question");
    h.refuse.set(false);
    modeless::click(&progress, "Cancel operation");
    h.children(1);
    assert!(matches!(
        h.commands.borrow().as_slice(),
        [Command::CopyCancelConfirmation {
            id: OperationId(1), token, action: CopyCancelConfirmationAction::Confirm,
        }] if *token == confirmation
    ));
    h.copy_progress(
        1,
        TransferIntent::Copy,
        CopyOperationState::CancelRequested,
        None,
    );
    let row = h.main.get_operations().row_data(0).unwrap();
    assert_eq!(row.state, "Cancelling");
    assert!(
        !row.cancellable,
        "accepted cancellation remains visible in the ledger"
    );
    let mut cancelled = CopyProgress::queued(
        OperationId(1),
        "destination".into(),
        1,
        TransferIntent::Copy,
    );
    cancelled.state = CopyOperationState::Cancelled;
    cancelled.closure = Some(CopyClosureReceipt {
        unfinished_roots: 1,
        uncommitted_files: None,
        uncommitted_bytes: None,
        omitted_error_details: 0,
    });
    h.apply(Event::Copy(CopyEvent::Progress(Arc::new(cancelled))));
    h.children(1);
    assert!(
        modeless::accessible_item(
            &progress,
            i_slint_core::items::AccessibleRole::Text,
            "Copy cancelled; nothing was copied.\nSelected items copied: 0 · Not copied: 1"
        )
        .is_some()
    );
    input::key(&progress, Key::Return);
    h.children(0);
}

#[test]
fn pause_and_resume_are_exact_job_requests_and_wait_for_backend_acknowledgement() {
    let h = Harness::new();
    h.start(1);
    let progress = h.children(1).remove(0);
    h.start(2);
    h.commands.borrow_mut().clear();
    modeless::click(&progress, "Pause");
    assert!(matches!(
        h.commands.borrow().as_slice(),
        [Command::SetCopyPaused {
            id: OperationId(1),
            paused: true
        }]
    ));
    let rows: Vec<_> = h.main.get_operations().iter().collect();
    assert!(
        rows.iter()
            .find(|row| row.identity == "copy-job:1")
            .unwrap()
            .pause_requested
    );
    assert!(
        rows.iter().all(|row| !row.paused),
        "only a safe backend checkpoint acknowledges pause"
    );
    assert!(
        !rows
            .iter()
            .find(|row| row.identity == "copy-job:2")
            .unwrap()
            .pause_requested
    );
    h.commands.borrow_mut().clear();
    h.children(2);
    modeless::click(&progress, "Resume");
    assert!(matches!(
        h.commands.borrow().as_slice(),
        [Command::SetCopyPaused {
            id: OperationId(1),
            paused: false
        }]
    ));
    h.complete(1);
    h.commands.borrow_mut().clear();
    h.main.invoke_pause_job("copy-job:1".into(), true);
    h.main.invoke_pause_job("copy-job:99999".into(), true);
    assert!(
        h.commands.borrow().is_empty(),
        "finished or unknown identities have no pause authority"
    );
}

#[path = "native_job_windows/confirmation.rs"]
mod confirmation;
#[path = "native_job_windows/jobs_actions.rs"]
mod jobs_actions;
#[path = "native_job_windows/minimum_size.rs"]
mod minimum_size;
#[path = "native_job_windows/outcome_notices.rs"]
mod outcome_notices;
#[path = "native_job_windows/outcome_view.rs"]
mod outcome_view;
#[path = "native_job_windows/paused_file_progress.rs"]
mod paused_file_progress;
#[path = "support/window_polish.rs"]
mod polish;

/// Measurement, not a check (docs/verification/2026-11-24-progress-cadence.md): what one
/// progress heartbeat costs the UI thread with the Jobs window and each job's progress
/// window open: the presenter's event, the refresh and a software render of every window
/// (the application renders on the GPU, so this is an upper bound). Run in a release
/// build: `MIDNIGHT_MEASURE_JOBS=2 cargo test --release -p midnight-ui --test integration
/// native_job_windows::measure_progress_event_cost -- --ignored --nocapture`.
#[test]
#[ignore = "measurement; run explicitly in a release build"]
fn measure_progress_event_cost() {
    let jobs: u64 = std::env::var("MIDNIGHT_MEASURE_JOBS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(1);
    let h = Harness::new();
    h.main.invoke_show_operations();
    for id in 1..=jobs {
        h.start(id);
        h.main
            .invoke_open_job_progress(format!("copy-job:{id}").into());
    }
    let samples: Arc<[ThroughputSample]> = (0..240)
        .map(|index| ThroughputSample {
            start_millis: index * 250,
            elapsed_millis: (index + 1) * 250,
            transfer_per_second: 400e6 + (index % 7) as f64 * 1e6,
            verification_per_second: 900e6,
            items_per_second: 120.0,
        })
        .collect();
    let draw = |h: &Harness| {
        for window in h.windows.borrow().iter().skip(1) {
            if window.window().is_visible() {
                modeless::draw(window, 820, 500, "measure");
            }
        }
    };
    let tick = |h: &Harness, index: u64| {
        for id in 1..=jobs {
            let mut progress = CopyProgress::queued(
                OperationId(id),
                "destination".into(),
                1,
                TransferIntent::Copy,
            );
            progress.state = CopyOperationState::Running;
            progress.phase = CopyOperationPhase::Copying;
            progress.discovery.files = 100_000;
            progress.discovery.bytes = Some(4_000_000_000);
            progress.files_completed = index * 50;
            progress.completed_bytes = index * 2_000_000;
            progress.copied_bytes = index * 2_000_000;
            progress.verified_bytes = index * 1_900_000;
            progress.current_file_size = Some(4_000_000);
            progress.current_file_copied = index * 37 % 4_000_000;
            progress.current_file_active_millis = 2_000;
            progress.current_path = Some(format!("source/folder/file-{index}.bin").into());
            progress.throughput = Arc::new(OperationThroughput {
                samples: samples.clone(),
                transfer_per_second: 400e6,
                verification_per_second: 900e6,
                items_per_second: 120.0,
                smoothed_transfer_per_second: 400e6,
                smoothed_verification_per_second: 900e6,
                smoothed_entries_per_second: 120.0,
            });
            h.apply(Event::Copy(CopyEvent::Progress(Arc::new(progress))));
        }
        draw(h);
    };
    for index in 0..50 {
        tick(&h, index);
    }
    let ticks = 1_000u64;
    let started = std::time::Instant::now();
    for index in 50..50 + ticks {
        tick(&h, index);
    }
    let per_tick = started.elapsed().as_secs_f64() / ticks as f64;
    eprintln!(
        "MEASURE jobs={jobs} windows={} ms_per_tick={:.3} ui_pct_at_4hz={:.2} ui_pct_at_8hz={:.2}",
        h.windows
            .borrow()
            .iter()
            .filter(|w| w.window().is_visible())
            .count(),
        per_tick * 1e3,
        per_tick * 4.0 * 100.0,
        per_tick * 8.0 * 100.0,
    );
}
