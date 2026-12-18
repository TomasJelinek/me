use super::*;
use std::cell::RefCell;

#[derive(Debug)]
struct Source {
    request: FindValidationRequest,
    entry: FindEntry,
}
impl CapturedFindFile for Source {
    fn request(&self) -> FindValidationRequest {
        self.request
    }
    fn entry(&self) -> &FindEntry {
        &self.entry
    }
    fn validate(&self, _: &Cancellation) -> Result<(), FsError> {
        panic!("UI must never execute provider validation")
    }
}
fn fixture(kind: EntryKind) -> (Presenter, FindSessionId, FindEntry) {
    fixture_with(kind, FindForm::default())
}
fn fixture_with(kind: EntryKind, form: FindForm) -> (Presenter, FindSessionId, FindEntry) {
    let root = std::env::temp_dir();
    let mut p = Presenter::new(root.clone(), root.clone());
    let id = p.create_find(PaneId::Left).unwrap();
    assert!(p.start_find(id, form, &|_| true));
    let entry = FindEntry {
        path: root.join("raw result 文档"),
        kind,
        metadata: EntryMetadata::default(),
        identity: TransferIdentity {
            device: 1,
            object: [1; 16],
        },
        revision: FindRevision([1; 6]),
    };
    p.apply_find(FindEvent {
        session: id,
        generation: FindGeneration(1),
        update: FindUpdate::Batch(
            vec![Arc::new(FindResult {
                id: FindResultId(1),
                entry: entry.clone(),
                duplicate_group: None,
                duplicate_group_size: 0,
                archive: None,
            })]
            .into(),
        ),
    });
    (p, id, entry)
}
fn capture_request(
    p: &mut Presenter,
    id: FindSessionId,
    action: FileAction,
) -> FindValidationRequest {
    let commands = RefCell::new(Vec::new());
    assert!(p.find_file_action(id, "1:1", action, &|c| {
        commands.borrow_mut().push(c);
        true
    }));
    let Command::CaptureFindFile(request) = commands.borrow_mut().remove(0) else {
        panic!("actions require a separate capability capture, never a navigation receipt")
    };
    request
}
#[test]
fn file_actions_capture_ids_then_pass_capability_and_frozen_editor_to_backend() {
    let (mut p, id, entry) = fixture(EntryKind::File);
    let editor = p.preferences.values.editor.clone();
    let request = capture_request(&mut p, id, FileAction::Edit);
    p.preferences.values.editor.arguments = vec!["changed settings".into()];
    let commands = RefCell::new(Vec::new());
    p.find_file_captured(
        FindFileCaptureResult {
            request,
            result: Ok(Arc::new(Source {
                request,
                entry: entry.clone(),
            })),
        },
        &|c| {
            commands.borrow_mut().push(c);
            true
        },
    );
    let Command::ExecuteFindFile {
        source,
        action: FindFileOperation::Edit(actual),
        cancel,
        ..
    } = commands.borrow_mut().remove(0)
    else {
        panic!()
    };
    assert_eq!(source.entry().path, entry.path);
    assert_eq!(actual, editor);
    assert!(!cancel.is_cancelled());
    p.close_find(id, &|_| true);
    assert!(cancel.is_cancelled());
}
#[test]
fn stale_or_substituted_capture_never_executes_and_queue_rejection_preserves_retry() {
    let (mut p, id, mut entry) = fixture(EntryKind::File);
    assert!(!p.find_file_action(id, "1:1", FileAction::Open, &|_| false));
    let request = capture_request(&mut p, id, FileAction::Open);
    assert!(!p.find_file_action(id, "1:1", FileAction::Edit, &|_| panic!()));
    entry.identity.object = [9; 16];
    p.find_file_captured(
        FindFileCaptureResult {
            request,
            result: Ok(Arc::new(Source {
                request,
                entry: entry.clone(),
            })),
        },
        &|_| panic!("substituted capture must not execute"),
    );
    assert!(p.finds.sessions[&id].error.contains("changed"));
    let request = capture_request(&mut p, id, FileAction::Open);
    p.start_find(id, FindForm::default(), &|_| true);
    p.find_file_captured(
        FindFileCaptureResult {
            request,
            result: Ok(Arc::new(Source { request, entry })),
        },
        &|_| panic!("stale capture must not execute"),
    );
    assert!(p.take_find_viewer().is_none());
}
#[test]
fn folder_actions_only_request_navigation_validation() {
    let (mut p, id, _) = fixture(EntryKind::Directory);
    assert!(p.find_file_action(id, "1:1", FileAction::Open, &|command| {
        assert!(matches!(command, Command::ValidateFindResult(_)));
        true
    }));
}
#[test]
fn find_uses_current_shortcuts_and_never_routes_other_panel_commands() {
    let (mut p, _, _) = fixture(EntryKind::File);
    for (key, action) in [
        ("F3", FileAction::View(false)),
        ("Alt+F3", FileAction::View(true)),
        ("F4", FileAction::Edit),
        ("F8", FileAction::Delete(DeleteMode::Trash)),
        ("Delete", FileAction::Delete(DeleteMode::Trash)),
    ] {
        assert_eq!(
            p.find_action_key(&ShortcutChord::parse(key).unwrap()),
            Some(action)
        );
    }
    assert!(p.change_shortcuts("files.view", vec!["Ctrl+Alt+Y".into()], &|_| true));
    assert_eq!(
        p.find_action_key(&ShortcutChord::parse("F3").unwrap()),
        None
    );
    assert_eq!(
        p.find_action_key(&ShortcutChord::parse("Ctrl+Alt+Y").unwrap()),
        Some(FileAction::View(false))
    );
    assert_eq!(
        p.find_action_key(&ShortcutChord::parse("F5").unwrap()),
        None
    );
}

#[test]
fn find_permanent_delete_shortcuts_prepare_only_the_focused_file_without_marks() {
    for key in ["Shift+F8", "Shift+Delete"] {
        let (mut p, id, entry) = fixture(EntryKind::File);
        let chord = ShortcutChord::parse(key).unwrap();
        let action = p.find_action_key(&chord).expect("permanent Delete in Find");
        assert!(p.find_file_action(id, "1:1", action, &|command| {
            let Command::PrepareCapturedDelete(request) = command else {
                panic!("expected Delete preparation");
            };
            assert_eq!(request.sources.mode(), DeleteMode::Permanent);
            assert_eq!(request.sources.root_count(), 1);
            true
        }));
        let (_, paths) = p.finds.sessions[&id].deleting.as_ref().unwrap();
        assert_eq!(paths, &[entry.path]);
        assert!(p.change_shortcuts("files.delete", vec![], &|_| true));
        assert_eq!(p.find_action_key(&chord), None);
    }
}

#[test]
fn internal_viewer_launch_contains_only_retained_capability_authority() {
    let (mut p, id, entry) = fixture(EntryKind::File);
    p.viewer_plugins.startup_disabled = Some(Arc::from([]));
    let request = capture_request(&mut p, id, FileAction::View(true));
    p.find_file_captured(
        FindFileCaptureResult {
            request,
            result: Ok(Arc::new(Source {
                request,
                entry: entry.clone(),
            })),
        },
        &|_| panic!(),
    );
    let launch = p.take_find_viewer().unwrap();
    assert!(launch.basic);
    assert!(launch.focused.as_os_str().is_empty());
    assert!(launch.entries.is_empty());
    assert!(launch.find.unwrap().source.entry().matches_capture(&entry));
    assert!(p.take_find_viewer().is_none());
}

/// Insert in a viewer opened from a Find window marks its result there; the cursor stays.
#[test]
fn a_find_viewer_marks_its_result_in_the_find_window() {
    let (mut p, id, entry) = fixture(EntryKind::File);
    p.viewer_plugins.startup_disabled = Some(Arc::from([]));
    let request = capture_request(&mut p, id, FileAction::View(false));
    let other = entry.path.with_file_name("next.txt");
    let session = p.finds.sessions.get_mut(&id).unwrap();
    let mut next = (*session.results[0]).clone();
    next.id = FindResultId(2);
    next.entry.path = other.clone();
    session.results.push(Arc::new(next));
    session.order = Some(Arc::new(FindOrder {
        revision: 0,
        sort: FindSortSpec::default(),
        ids: [FindResultId(2), FindResultId(1)].into(),
        positions: [1, 0].into(),
    }));
    p.find_file_captured(
        FindFileCaptureResult {
            request,
            result: Ok(Arc::new(Source {
                request,
                entry: entry.clone(),
            })),
        },
        &|_| panic!(),
    );
    let launch = p.take_find_viewer().unwrap();
    assert_eq!(
        &*launch.find.unwrap().navigation,
        &[FindResultId(2), FindResultId(1)]
    );
    let source = p.take_viewer_source().expect("a Find result is a source");
    assert!(p.take_viewer_source().is_none(), "handed out once");
    assert_eq!(source.label(), "Find window");
    let cursor = p.finds.sessions[&id].selection.cursor();
    let mark = |p: &mut Presenter, path: &Path, toggle| {
        p.viewer_source_mark(&source, path, toggle, &|_| panic!("no command"))
    };
    assert_eq!(mark(&mut p, &entry.path, false), Some(false));
    let revision = p.finds.sessions[&id].selection_revision;
    assert_eq!(mark(&mut p, &entry.path, true), Some(true));
    assert_eq!(
        p.viewer_source_selection(&source),
        Some(std::collections::HashSet::from([entry.path.clone()]))
    );
    let s = &p.finds.sessions[&id];
    assert!(s.selection.is_selected(0));
    assert_ne!(s.selection_revision, revision, "the window shows it");
    assert_eq!(s.selection.cursor(), cursor);
    assert_eq!(mark(&mut p, &entry.path, true), Some(false));
    assert_eq!(mark(&mut p, &other, true), Some(true));
    assert!(p.finds.sessions[&id].selection.is_selected(1));
    assert_eq!(mark(&mut p, &entry.path, false), Some(false));
    assert_eq!(mark(&mut p, Path::new("linked.md"), true), None);
    p.start_find(id, FindForm::default(), &|_| true);
    assert_eq!(mark(&mut p, &entry.path, false), None, "a new search");
}

/// The viewer of a result starts with the search's containing text and its options, so
/// F3 there finds it; a regular expression, which the viewer cannot search, is left out.
#[test]
fn a_find_viewer_starts_with_the_searched_text() {
    let content = |text: &str, regex| FindContentQuery {
        text: text.into(),
        case_sensitive: true,
        whole_words: true,
        regex,
        legacy_code_page: None,
    };
    let view = |form: FindForm| {
        let (mut p, id, entry) = fixture_with(EntryKind::File, form);
        p.viewer_plugins.startup_disabled = Some(Arc::from([]));
        let request = capture_request(&mut p, id, FileAction::View(false));
        p.find_file_captured(
            FindFileCaptureResult {
                request,
                result: Ok(Arc::new(Source { request, entry })),
            },
            &|_| panic!(),
        );
        assert!(p.take_find_viewer().is_some());
        let query = p.take_viewer_query();
        assert!(p.take_viewer_query().is_none(), "handed out once");
        query
    };
    let form = |content| FindForm {
        content: Some(content),
        ..FindForm::default()
    };
    assert_eq!(
        view(form(content("needle", false))),
        Some(ViewerQuery {
            query: "needle".into(),
            case_sensitive: Some(true),
            whole_words: true,
        })
    );
    assert_eq!(view(form(content("ne+dle", true))), None);
    assert_eq!(view(FindForm::default()), None);
}
