use super::*;

#[test]
fn dragging_a_native_nested_tree_occurrence_requests_exact_backend_capture() {
    let (mut p, root) = super::tree::fixture();
    p.apply_with_sender(
        Event::Tree(Box::new(TreeEvent::Published(super::tree::publication(
            root, 1, true, false,
        )))),
        &|_| true,
    );
    let row = p.panes[0].tree_row(1).unwrap();
    let identity = p.panes[0].row_identity(&row.entry);
    let sent = RefCell::new(Vec::new());
    assert!(p.begin_file_drag(PaneId::Left, 2, &identity, &|command| {
        sent.borrow_mut().push(command);
        true
    }));
    assert!(sent.borrow().iter().any(|command| matches!(
        command,
        Command::Tree(request) if matches!(request.as_ref(), TreeCommand::Clipboard(_))
    )));
    assert!(
        !sent
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::PrepareDrag { .. }))
    );
}

fn loaded() -> (Presenter, PathBuf) {
    let base = test_root().join("drag 文档 & $(literal)");
    let mut presenter = Presenter::new(base.clone(), test_root().join("target"));
    let navigation = begin(&mut presenter, PaneId::Left, base.to_str().unwrap());
    finish(
        &mut presenter,
        PaneId::Left,
        navigation,
        vec![
            Entry::new(EntryId(1), base.join("one"), EntryKind::File),
            Entry::new(EntryId(2), base.join("two"), EntryKind::File),
            Entry::new(EntryId(3), base.join("three"), EntryKind::File),
        ],
    );
    (presenter, base)
}

fn identity(presenter: &Presenter, entry: u64) -> String {
    let p = &presenter.panes[0];
    p.row_identity(p.entry_by_id(EntryId(entry)).expect("fixture row"))
}

#[test]
fn dragging_selected_group_preserves_selection_and_unselected_row_targets_itself() {
    let (mut p, base) = loaded();
    set_selected(&mut p, PaneId::Left, &[EntryId(1), EntryId(2)]);
    let selected = p.panes[0].selected.clone();
    let commands = RefCell::new(Vec::new());
    let send = |command| {
        commands.borrow_mut().push(command);
        true
    };
    assert!(p.begin_file_drag(PaneId::Left, 2, &identity(&p, 2), &send));
    let Command::PrepareDrag { id, files, .. } = commands.borrow_mut().remove(0) else {
        panic!("selected group must prepare on the worker");
    };
    assert!(Arc::ptr_eq(&files.selection, &selected));
    assert_eq!(files.fallback.as_ref(), Some(&base.join("two")));
    p.cancel_file_drag(&send);
    commands.borrow_mut().clear();
    assert!(p.begin_file_drag(PaneId::Left, 3, &identity(&p, 3), &send));
    let Command::PrepareDrag {
        id: next, files, ..
    } = commands.borrow_mut().remove(0)
    else {
        panic!("unselected row must prepare itself");
    };
    assert_ne!(next, id);
    assert!(files.selection.is_empty());
    assert_eq!(files.fallback.as_ref(), Some(&base.join("three")));
    assert!(Arc::ptr_eq(&p.panes[0].selected, &selected));
}

#[test]
fn same_panel_drop_excludes_the_dragged_group_and_panel_background() {
    let base = test_root().join("folders");
    let mut p = Presenter::new(base.clone(), test_root().join("other"));
    let pane = PaneId::Left;
    let navigation = begin(&mut p, pane, base.to_str().unwrap());
    finish(
        &mut p,
        pane,
        navigation,
        (1..=3)
            .map(|id| Entry::new(EntryId(id), base.join(id.to_string()), EntryKind::Directory))
            .collect(),
    );
    set_selected(&mut p, pane, &[EntryId(1), EntryId(2)]);
    let target = identity(&p, 2);
    assert!(p.begin_file_drag(pane, 1, &identity(&p, 1), &|_| true));
    assert!(p.preview_internal_drag_target(pane, None).is_none());
    assert!(
        p.preview_internal_drag_target(pane, Some((2, &target)))
            .is_none()
    );
    p.cancel_file_drag(&|_| true);
    // Dragging an unmarked item leaves the marks out of the source group.
    assert!(p.begin_file_drag(pane, 3, &identity(&p, 3), &|_| true));
    assert!(matches!(
        p.preview_internal_drag_target(pane, Some((2, &target))),
        Some(InternalDropDestination::PanelEntry {
            entry: EntryId(2),
            ..
        })
    ));
}

#[test]
fn drag_waits_for_exact_pending_selection_then_rejects_late_preparation_after_release() {
    let (mut p, _) = loaded();
    let commands = RefCell::new(Vec::new());
    let send = |command| {
        commands.borrow_mut().push(command);
        true
    };
    p.bulk_selection(PaneId::Left, SelectionOperation::All, &send);
    let Command::Selection(all) = commands.borrow_mut().remove(0) else {
        panic!()
    };
    assert!(p.begin_file_drag(PaneId::Left, 1, &identity(&p, 1), &send));
    assert!(commands.borrow().is_empty());
    p.apply_with_sender(
        Event::SelectionChanged {
            pane: PaneId::Left,
            navigation: all.navigation,
            revision: all.revision,
            selection: Arc::new(SelectionSnapshot::from_bits(all.view.unwrap(), vec![7]).unwrap()),
            deferred: Default::default(),
        },
        &send,
    );
    let id = commands
        .borrow()
        .iter()
        .find_map(|command| match command {
            Command::PrepareDrag { id, files, .. } => {
                assert_eq!(files.selection.len(), 3);
                Some(*id)
            }
            _ => None,
        })
        .unwrap();
    p.release_file_drag(None, InternalDropIntent::Copy, &send);
    p.apply_with_sender(
        Event::DragDrop(DragDropEvent::Prepared { id, item_count: 3 }),
        &send,
    );
    assert!(
        p.drag_native_ready().is_none(),
        "release must disarm delayed preparation"
    );
    assert!(
        !commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::StartDrag { .. }))
    );
}

#[test]
fn accepted_drop_retries_one_operation_identity_and_keeps_captured_destination() {
    let (mut p, _) = loaded();
    let destination = Arc::new(test_root().join("captured target"));
    let event = Event::DragDrop(DragDropEvent::DropAccepted {
        confirm_move: false,
        drag: None,
        intent: TransferIntent::Copy,
        verification: None,
        token: DropToken(7),
        pane: PaneId::Right,
        item_count: 2,
        destination: destination.clone(),
    });
    p.apply_with_sender(event.clone(), &|_| false);
    assert_eq!(p.copies.progress.len(), 1);
    let id = p.copies.progress[0].id;
    assert_eq!(p.copies.progress[0].destination_directory, *destination);
    p.apply_with_sender(event, &|_| false);
    assert_eq!(
        p.copies.progress.len(),
        1,
        "replayed token cannot create another UI job"
    );
    p.panes[1].path = test_root().join("new navigation");
    let sent = RefCell::new(Vec::new());
    p.flush_drag_commands(&|command| {
        sent.borrow_mut().push(command);
        true
    });
    let sent = sent.borrow();
    let [
        Command::AcceptDrop {
            token, id: actual, ..
        },
    ] = sent.as_slice()
    else {
        panic!("one admitted drop must enqueue exactly one handoff");
    };
    assert_eq!(*token, DropToken(7));
    assert_eq!(*actual, id);
    assert_eq!(p.copies.progress[0].destination_directory, *destination);
    p.flush_drag_commands(&|_| panic!("accepted handoff must not repeat"));
}

#[test]
fn accepted_internal_move_retains_its_frozen_verification_and_operation_label() {
    let (mut p, _) = loaded();
    assert_eq!(p.transfer_verification(), TransferVerification::FullSha256);
    let sent = RefCell::new(Vec::new());
    p.apply_with_sender(
        Event::DragDrop(DragDropEvent::DropAccepted {
            confirm_move: false,
            drag: None,
            token: DropToken(8),
            pane: PaneId::Right,
            item_count: 1,
            destination: Arc::new(test_root().join("captured target")),
            intent: TransferIntent::Move,
            verification: Some(TransferVerification::SizeAndSamples),
        }),
        &|command| {
            sent.borrow_mut().push(command);
            true
        },
    );
    assert_eq!(p.copies.progress[0].intent, TransferIntent::Move);
    assert_eq!(
        p.copies.progress[0].verification,
        TransferVerification::SizeAndSamples
    );
    assert!(sent.borrow().iter().any(|command| matches!(
        command,
        Command::AcceptDrop {
            verification: TransferVerification::SizeAndSamples,
            ..
        }
    )));
}

#[test]
fn late_internal_acceptance_cannot_clear_marks_from_a_new_source_navigation() {
    let (mut p, base) = loaded();
    let destination = test_root().join("accepted target");
    let navigation = begin(&mut p, PaneId::Right, destination.to_str().unwrap());
    finish(&mut p, PaneId::Right, navigation, Vec::new());
    set_selected(&mut p, PaneId::Left, &[EntryId(1)]);
    assert!(p.begin_file_drag(PaneId::Left, 1, &identity(&p, 1), &|_| true));
    let drag = DragId(p.drag_drop.lifecycle.active().unwrap().id);
    p.apply_with_sender(
        Event::DragDrop(DragDropEvent::Prepared {
            id: drag,
            item_count: 1,
        }),
        &|_| true,
    );
    let target = p.preview_internal_drag_target(PaneId::Right, None).unwrap();
    p.release_file_drag(Some(target), InternalDropIntent::Copy, &|_| true);
    let away = test_root().join("another location");
    let navigation = begin(&mut p, PaneId::Left, away.to_str().unwrap());
    finish(&mut p, PaneId::Left, navigation, Vec::new());
    let navigation = begin(&mut p, PaneId::Left, base.to_str().unwrap());
    finish(
        &mut p,
        PaneId::Left,
        navigation,
        vec![Entry::new(EntryId(101), base.join("one"), EntryKind::File)],
    );
    set_selected(&mut p, PaneId::Left, &[EntryId(101)]);
    p.apply_with_sender(
        Event::DragDrop(DragDropEvent::DropAccepted {
            confirm_move: false,
            drag: Some(drag),
            token: DropToken(12),
            pane: PaneId::Right,
            item_count: 1,
            destination: Arc::new(test_root().join("accepted target")),
            intent: TransferIntent::Copy,
            verification: Some(TransferVerification::FullSha256),
        }),
        &|_| true,
    );
    let operation = p.copies.progress[0].id;
    p.apply(Event::Copy(CopyEvent::RootsCompleted {
        id: operation,
        sources: vec![CompletedCopySource::Native(base.join("one"))],
    }));
    let sent = RefCell::new(Vec::new());
    p.flush_copy_selection(&|command| {
        sent.borrow_mut().push(command);
        true
    });
    assert!(
        !sent
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::Selection(_))),
        "a late acceptance must retain the old gesture origin, not clear new marks"
    );
}

#[test]
fn a_drop_sooner_than_the_minimum_drag_duration_cancels_and_one_at_it_proceeds() {
    use crate::presenter::drag_drop::MIN_DRAG_DURATION;
    use std::time::Duration;
    let (mut p, _) = loaded();
    let other = test_root().join("target");
    let navigation = begin(&mut p, PaneId::Right, other.to_str().unwrap());
    finish(
        &mut p,
        PaneId::Right,
        navigation,
        vec![Entry::new(
            EntryId(9),
            other.join("folder 資料"),
            EntryKind::Directory,
        )],
    );
    let folder = {
        let right = &p.panes[1];
        let entry = right.entry_by_id(EntryId(9)).unwrap();
        (right.parent_offset(), right.row_identity(entry))
    };
    set_selected(&mut p, PaneId::Left, &[EntryId(1), EntryId(2)]);
    let selected = p.panes[0].selected.clone();
    let quick = MIN_DRAG_DURATION - Duration::from_millis(1);
    for (held, onto_folder, intent) in [
        (quick, false, InternalDropIntent::Auto),
        (quick, true, InternalDropIntent::Move),
        (MIN_DRAG_DURATION, false, InternalDropIntent::Move),
        (MIN_DRAG_DURATION, true, InternalDropIntent::Copy),
    ] {
        let sent = RefCell::new(Vec::new());
        let send = |command| {
            sent.borrow_mut().push(command);
            true
        };
        assert!(p.begin_file_drag(PaneId::Left, 2, &identity(&p, 2), &send));
        assert!(
            p.quick_drag_note(PaneId::Left).is_none(),
            "a new drag outdates the note"
        );
        let id = DragId(p.drag_drop.lifecycle.active().unwrap().id);
        p.apply_with_sender(
            Event::DragDrop(DragDropEvent::Prepared { id, item_count: 2 }),
            &send,
        );
        let cursor = p.panes[0].cursor;
        let row = onto_folder.then_some((folder.0, folder.1.as_str()));
        let target = p.preview_internal_drag_target(PaneId::Right, row).unwrap();
        sent.borrow_mut().clear();
        let noted = p.release_file_drag_held(held, Some(target.clone()), intent, &send);
        let sent = sent.into_inner();
        let drops: Vec<_> = sent
            .iter()
            .filter_map(|command| match command {
                Command::InternalDrop(request) => Some(request),
                _ => None,
            })
            .collect();
        let note = p.panel_details(PaneId::Left).remove(0);
        if held < MIN_DRAG_DURATION {
            assert_eq!(noted, Some(PaneId::Left), "{held:?}");
            assert!(drops.is_empty(), "a quick release transfers nothing");
            assert!(
                !sent
                    .iter()
                    .any(|command| matches!(command, Command::StartDrag { .. }))
            );
            assert!(
                sent.iter()
                    .any(|command| matches!(command, Command::CancelDrag(actual) if *actual == id)),
                "the prepared sources are released"
            );
            assert!(p.drag_drop.lifecycle.active().is_none());
            assert!(p.drag_drop.hover.is_none() && !p.drag_drop.pointer_down);
            assert_eq!(p.panes[0].cursor, cursor);
            assert!(Arc::ptr_eq(&p.panes[0].selected, &selected));
            assert_eq!(note.label, "Drag");
            assert_eq!(note.value, "Drag cancelled: released within 0.4 s");
            assert!(
                p.panel_details(PaneId::Right)
                    .iter()
                    .all(|field| field.label != "Drag"),
                "only the source panel notes it"
            );
        } else {
            assert_eq!(noted, None);
            assert_eq!(drops.len(), 1, "{held:?} drops as before");
            assert_eq!(drops[0].id, id);
            assert_eq!(drops[0].intent, intent, "Ctrl and Shift choices are kept");
            assert!(match (&drops[0].destination, &target) {
                (
                    InternalDropDestination::PanelEntry {
                        pane,
                        entry: dropped,
                        ..
                    },
                    InternalDropDestination::PanelEntry { entry, .. },
                ) => *pane == PaneId::Right && dropped == entry && *entry == EntryId(9),
                (
                    InternalDropDestination::PaneRoot { pane, navigation },
                    InternalDropDestination::PaneRoot {
                        navigation: wanted, ..
                    },
                ) => *pane == PaneId::Right && navigation == wanted,
                _ => false,
            });
            assert_ne!(note.label, "Drag");
        }
    }
    // A release without a gesture (a drag already ended) notes nothing.
    assert_eq!(
        p.release_file_drag_held(Duration::ZERO, None, InternalDropIntent::Auto, &|_| true),
        None
    );
    assert!(p.quick_drag_note(PaneId::Left).is_none());
}

#[test]
fn stale_rows_parent_and_changed_projection_never_prepare_a_drag() {
    let (mut p, _) = loaded();
    let token = identity(&p, 1);
    assert!(!p.begin_file_drag(PaneId::Left, 0, &token, &|_| panic!()));
    p.panes[0].search.view_revision += 1;
    assert!(!p.begin_file_drag(PaneId::Left, 1, &token, &|_| panic!()));
    assert!(!p.begin_file_drag(PaneId::Left, usize::MAX, &token, &|_| panic!()));
}

#[test]
fn completed_drop_shows_a_toast_and_keeps_its_job_until_cleared() {
    let (mut p, _) = loaded();
    p.apply_with_sender(
        Event::DragDrop(DragDropEvent::DropAccepted {
            confirm_move: false,
            drag: None,
            token: DropToken(1),
            pane: PaneId::Right,
            item_count: 1,
            destination: Arc::new(test_root().join("destination")),
            intent: TransferIntent::Copy,
            verification: None,
        }),
        &|_| true,
    );
    assert_eq!(p.desktop.toast, "Copy queued. See Jobs for details.");
    let mut done = (*p.copies.progress[0]).clone();
    done.state = CopyOperationState::Completed;
    done.completed_roots = 1;
    let done = Event::Copy(CopyEvent::Progress(Arc::new(done)));
    p.apply(done.clone());
    assert_eq!(p.desktop.toast, "Copy completed. See Jobs for details.");
    assert!(p.desktop.notice.is_none());
    assert_eq!(p.copies.progress[0].state, CopyOperationState::Completed);
    let generation = p.desktop.toast_generation;
    p.apply(done);
    assert_eq!(p.desktop.toast_generation, generation);
    p.clear_finished_jobs(false);
    assert!(p.copies.progress.is_empty());
}

#[test]
fn an_unconfirmed_external_drop_shows_a_toast_instead_of_a_notice() {
    let (mut p, _) = loaded();
    p.apply_with_sender(
        Event::DragDrop(DragDropEvent::Finished {
            id: DragId(1),
            outcome: DragFinish::Unconfirmed,
        }),
        &|_| true,
    );
    assert!(p.desktop.toast.starts_with("Drop not confirmed."));
    assert!(p.desktop.notice.is_none());
}

#[test]
fn exhausted_operation_ids_reject_an_admitted_drop_without_creating_a_job() {
    let (mut p, _) = loaded();
    p.operations.next_id = u64::MAX;
    let event = Event::DragDrop(DragDropEvent::DropAccepted {
        confirm_move: false,
        drag: None,
        intent: TransferIntent::Copy,
        verification: None,
        token: DropToken(7),
        pane: PaneId::Right,
        item_count: 1,
        destination: Arc::new(test_root().join("captured target")),
    });
    let sent = RefCell::new(Vec::new());
    p.apply_with_sender(event.clone(), &|command| {
        sent.borrow_mut().push(command);
        true
    });
    assert!(p.copies.progress.is_empty());
    assert_eq!(p.operations.next_id, u64::MAX);
    assert!(matches!(
        sent.borrow().as_slice(),
        [Command::RejectDrop(DropToken(7))]
    ));
    p.apply_with_sender(event, &|_| panic!("a replayed token must stay retired"));
}

#[test]
fn refused_external_drop_reports_its_reason_and_keeps_native_dragging() {
    let (mut p, _) = loaded();
    let send = |_: Command| true;
    p.attach_drag_host(NativeDragWindow::Windows { hwnd: 1 }, &send);
    let host_generation = p.drag_drop.host.as_ref().unwrap().generation;
    let ready = |supported| {
        Event::DragDrop(DragDropEvent::Ready {
            host_generation,
            supported,
        })
    };
    p.apply_with_sender(ready(true), &send);
    assert_eq!(p.drag_drop.supported, Some(true));
    p.apply_with_sender(
        Event::DragDrop(DragDropEvent::Failed {
            id: None,
            error: FsError::from_io(
                "Windows file drag/drop",
                Path::new(""),
                io::Error::other("The drop destination changed."),
            ),
        }),
        &send,
    );
    // The reason alone: no repeated operation name and no empty path suffix.
    assert_eq!(p.desktop.status, "Drag/drop: The drop destination changed.");
    let path = test_root().join("拖放 & $(literal)").join("e\u{301}.txt");
    p.apply_with_sender(
        Event::DragDrop(DragDropEvent::Failed {
            id: None,
            error: FsError::from_io(
                "Windows file drag/drop",
                &path,
                io::Error::other("The drag source did not provide its file list.\nDetails"),
            ),
        }),
        &send,
    );
    assert_eq!(
        p.desktop.status,
        format!(
            "Drag/drop: The drag source did not provide its file list. ({})",
            path.display()
        )
    );
    assert_eq!(
        p.drag_drop.supported,
        Some(true),
        "a refused drop must not disable native dragging"
    );
    p.apply_with_sender(ready(false), &send);
    assert_eq!(
        p.drag_drop.supported,
        Some(false),
        "a lost session still revokes native dragging"
    );
}

#[test]
fn unavailable_native_gesture_keeps_the_next_gesture_eligible_for_native_dragging() {
    let (mut p, _) = loaded();
    let sent = RefCell::new(Vec::new());
    let send = |command| {
        sent.borrow_mut().push(command);
        true
    };
    p.drag_drop.supported = Some(true);
    let mut previous = None;
    for attempt in 0..2 {
        assert!(p.begin_file_drag(PaneId::Left, 1, &identity(&p, 1), &send));
        let id = sent
            .borrow()
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::PrepareDrag { id, .. } => Some(*id),
                _ => None,
            })
            .unwrap();
        assert_ne!(Some(id), previous);
        p.apply_with_sender(
            Event::DragDrop(DragDropEvent::Prepared { id, item_count: 1 }),
            &send,
        );
        assert_eq!(p.drag_native_ready(), Some(id), "native attempt {attempt}");
        assert!(p.arm_native_drag(id));
        p.apply_with_sender(
            Event::DragDrop(DragDropEvent::Finished {
                id,
                outcome: DragFinish::Unavailable,
            }),
            &send,
        );
        assert_eq!(p.drag_native_ready(), None, "do not retry the same gesture");
        p.release_file_drag(None, InternalDropIntent::Copy, &send);
        previous = Some(id);
    }
}

#[test]
fn a_release_too_soon_that_the_operating_system_reports_notes_the_source_panel() {
    let (mut p, _) = loaded();
    let send = |_| true;
    p.drag_drop.supported = Some(true);
    for outcome in [DragFinish::ReleasedTooSoon, DragFinish::Cancelled] {
        assert!(p.begin_file_drag(PaneId::Left, 1, &identity(&p, 1), &send));
        let id = DragId(p.drag_drop.lifecycle.active().unwrap().id);
        p.apply_with_sender(
            Event::DragDrop(DragDropEvent::Prepared { id, item_count: 1 }),
            &send,
        );
        assert!(p.arm_native_drag(id));
        let before = p.quick_drag_note_shown();
        p.apply_with_sender(
            Event::DragDrop(DragDropEvent::Finished { id, outcome }),
            &send,
        );
        assert!(p.drag_drop.lifecycle.active().is_none());
        if outcome == DragFinish::ReleasedTooSoon {
            let (pane, number) = p.quick_drag_note_shown().unwrap();
            assert_eq!(pane, PaneId::Left);
            assert_ne!(Some(number), before.map(|(_, number)| number));
            assert!(p.quick_drag_note(PaneId::Left).is_some());
            assert!(p.quick_drag_note(PaneId::Right).is_none());
            p.clear_quick_drag_note();
        } else {
            assert_eq!(
                p.quick_drag_note_shown(),
                None,
                "an ordinary cancel says nothing"
            );
        }
    }
}

#[test]
fn a_network_request_says_why_it_does_not_drag() {
    let (mut p, _) = loaded();
    p.panes[0].network_request = true;
    assert!(!p.begin_file_drag(PaneId::Left, 1, &identity(&p, 1), &|_| true));
    assert_eq!(p.desktop.status, crate::presenter::drag_drop::NOT_DRAGGABLE);
    assert!(p.drag_drop.lifecycle.active().is_none());
}

#[test]
fn drag_hover_is_latest_only_and_escape_cancels_under_queue_backpressure() {
    use crate::presenter::drag_drop::preview::Status;
    let (mut p, _) = loaded();
    assert!(p.begin_file_drag(PaneId::Left, 1, &identity(&p, 1), &|_| true));
    let id = DragId(p.drag_drop.lifecycle.active().unwrap().id);
    p.apply_with_sender(
        Event::DragDrop(DragDropEvent::Prepared { id, item_count: 1 }),
        &|_| true,
    );
    let destination = InternalDropDestination::PaneRoot {
        pane: PaneId::Left,
        navigation: NavigationId(p.panes[0].generation),
    };
    let sent = RefCell::new(Vec::new());
    let send = |command| {
        sent.borrow_mut().push(command);
        true
    };
    p.update_drag_preview(Some(destination.clone()), InternalDropIntent::Auto, &send);
    let first = match sent.borrow_mut().remove(0) {
        Command::PreviewInternalDrop(request) => *request,
        _ => panic!("hover preview"),
    };
    assert_eq!(p.drag_preview_status(), Status::Pending);
    p.update_drag_preview(Some(destination.clone()), InternalDropIntent::Copy, &send);
    let second = match sent.borrow_mut().remove(0) {
        Command::PreviewInternalDrop(request) => *request,
        _ => panic!("changed modifier preview"),
    };
    assert!(first.cancel.is_cancelled());
    assert!(second.revision.0 > first.revision.0);
    p.apply_with_sender(
        Event::DragDrop(DragDropEvent::InternalPreview {
            id,
            revision: first.revision,
            intent: Some(TransferIntent::Move),
        }),
        &send,
    );
    assert_eq!(
        p.drag_preview_status(),
        Status::Pending,
        "late reply cannot claim Move for the current Copy gesture"
    );
    p.apply_with_sender(
        Event::DragDrop(DragDropEvent::InternalPreview {
            id,
            revision: second.revision,
            intent: Some(TransferIntent::Copy),
        }),
        &send,
    );
    assert_eq!(
        p.drag_preview_status(),
        Status::Allowed(TransferIntent::Copy)
    );
    assert!(sent.borrow().is_empty(), "hover never admits a transfer");
    p.cancel_file_drag(&|_| false);
    assert!(
        second.cancel.is_cancelled(),
        "Escape revokes worker checks even with a full command queue"
    );
    assert!(p.drag_drop.lifecycle.active().is_none());
    p.apply_with_sender(
        Event::DragDrop(DragDropEvent::InternalPreview {
            id,
            revision: second.revision,
            intent: Some(TransferIntent::Move),
        }),
        &|_| false,
    );
    assert_eq!(p.drag_preview_status(), Status::Rejected);
    p.release_file_drag(Some(destination), InternalDropIntent::Move, &send);
    assert!(
        sent.borrow()
            .iter()
            .all(|command| !matches!(command, Command::InternalDrop(_)))
    );
}

#[test]
fn flat_file_drop_targets_the_root_only_with_current_native_identity() {
    for kind in [
        EntryKind::File,
        EntryKind::Directory,
        EntryKind::DirectoryLink,
        EntryKind::Symlink,
        EntryKind::Other,
    ] {
        let base = test_root().join("drop target kinds");
        let mut p = Presenter::new(base.clone(), base.clone());
        let navigation = begin(&mut p, PaneId::Left, base.to_str().unwrap());
        finish(
            &mut p,
            PaneId::Left,
            navigation,
            vec![Entry::new(EntryId(1), base.join("target"), kind)],
        );
        let current = identity(&p, 1);
        let destination = p.preview_internal_drag_target(PaneId::Left, Some((1, &current)));
        match kind {
            EntryKind::File => assert!(matches!(destination,
                Some(InternalDropDestination::PaneRoot { pane: PaneId::Left, navigation: captured })
                    if captured == navigation
            )),
            EntryKind::Directory => assert!(matches!(destination,
                Some(InternalDropDestination::PanelEntry { pane: PaneId::Left, navigation: captured, entry: EntryId(1) })
                    if captured == navigation
            )),
            _ => assert!(destination.is_none()),
        }
        assert!(
            p.preview_internal_drag_target(PaneId::Left, Some((1, "stale-identity")))
                .is_none()
        );
        // The `..` row drops into the parent of the shown native folder.
        assert!(matches!(
            p.preview_internal_drag_target(PaneId::Left, Some((0, ""))),
            Some(InternalDropDestination::PanelParent { pane: PaneId::Left, navigation: captured })
                if captured == navigation
        ));
        assert!(
            p.preview_internal_drag_target(PaneId::Left, Some((2, &current)))
                .is_none()
        );
    }
}

#[test]
fn watch_refresh_waits_for_a_drag_from_its_pane_and_refused_navigation_keeps_it() {
    let (mut p, _) = loaded();
    let sent = RefCell::new(Vec::new());
    let send = |command| {
        sent.borrow_mut().push(command);
        true
    };
    assert!(p.begin_file_drag(PaneId::Left, 1, &identity(&p, 1), &send));
    let committed = p.panes[0].successful_generation.unwrap();
    sent.borrow_mut().clear();
    assert!(!p.refresh_if_changed(PaneId::Left, committed, &send));
    p.flush_selection(&send);
    assert!(
        p.drag_drop.lifecycle.active().is_some(),
        "the gesture survives"
    );
    assert!(
        !sent
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::Refresh { .. } | Command::CancelDrag(_))),
        "a watch hint neither re-reads the source nor cancels the drag"
    );
    assert!(
        !p.navigate(PaneId::Left, test_root().join("elsewhere"), None, &|_| {
            false
        })
    );
    assert!(
        p.drag_drop.lifecycle.active().is_some(),
        "a refused navigation leaves the drag alive"
    );
    p.cancel_file_drag(&send);
    p.flush_selection(&send);
    assert!(
        sent.borrow().iter().any(|command| matches!(
            command,
            Command::Refresh {
                pane: PaneId::Left,
                ..
            }
        )),
        "the retained hint re-reads the folder after the gesture"
    );
}

#[test]
fn archive_folder_to_parent_queues_one_extraction_without_a_native_drag() {
    use crate::presenter::drag_drop::preview::Status;
    let mut p = super::archives::archive_pane();
    let pane = PaneId::Left;
    p.drag_drop.supported = Some(true);
    let entries = p.panes[0].entries.clone();
    let archive = p.panes[0].archive.as_mut().unwrap();
    // An unmarked folder takes precedence over unrelated marked rows.
    archive.selected = Arc::new([EntryId(3)].into());
    let destination = archive.origin.clone();
    let sent = RefCell::new(Vec::new());
    let send = |command| {
        sent.borrow_mut().push(command);
        true
    };
    assert!(p.begin_file_drag(pane, 1, &identity(&p, 2), &send));
    assert!(p.drag_native_ready().is_none());
    assert!(p.preview_internal_drag_target(pane, None).is_none());
    let parent = p.preview_internal_drag_target(pane, Some((0, ""))).unwrap();
    p.update_drag_preview(Some(parent.clone()), InternalDropIntent::Move, &send);
    assert_eq!(p.drag_preview_status(), Status::Rejected);
    p.update_drag_preview(Some(parent.clone()), InternalDropIntent::Auto, &send);
    assert_eq!(
        p.drag_preview_status(),
        Status::Allowed(TransferIntent::Copy)
    );
    p.release_file_drag_held(
        std::time::Duration::from_secs(1),
        Some(parent),
        InternalDropIntent::Auto,
        &send,
    );
    assert!(p.drag_drop.lifecycle.active().is_none());
    let commands = sent.borrow();
    let [Command::EnqueueArchiveCopy(request)] = commands.as_slice() else {
        panic!("one archive job, no native paths or drag payload")
    };
    assert!(Arc::ptr_eq(&entries, &request.entries));
    assert_eq!(request.location.mount_id(), Some(42));
    assert_eq!(request.fallback, Some(EntryId(2)));
    assert!(request.selected.is_empty());
    assert_eq!(request.destination, destination);
    assert!(p.copies.drop_jobs.contains(&request.id));
}

#[test]
fn archive_parent_rejects_virtual_destinations_and_stale_or_cancelled_drags() {
    let pane = PaneId::Left;
    for case in ["inner", "cancel", "move", "stale", "quick"] {
        let mut p = super::archives::archive_pane();
        let send = |_| panic!("no native drag or transfer");
        if case == "inner" {
            let location = &mut p.panes[0].archive.as_mut().unwrap().location;
            location.directory = 9;
            location.trail.push((9, "inside".into()));
        }
        assert!(p.begin_file_drag(pane, 1, &identity(&p, 2), &send));
        let target = p.preview_internal_drag_target(pane, Some((0, "")));
        assert_eq!(target.is_none(), case == "inner");
        match case {
            "cancel" => p.cancel_file_drag(&send),
            "move" => p.release_file_drag(target, InternalDropIntent::Move, &send),
            "quick" => {
                p.release_file_drag_held(
                    std::time::Duration::ZERO,
                    target,
                    InternalDropIntent::Copy,
                    &send,
                );
            }
            _ => {
                if case == "stale" {
                    p.panes[0].generation += 1;
                }
                p.release_file_drag(target, InternalDropIntent::Copy, &send);
            }
        }
        assert!(p.drag_drop.lifecycle.active().is_none());
        assert!(p.copies.progress.is_empty());
    }
}

#[test]
fn archive_drag_keeps_the_marked_group_and_checks_the_other_panels_parent_at_release() {
    for stale in [false, true] {
        let mut p = super::archives::archive_pane();
        let directory = test_root().join("extract").join("child");
        let nav = begin(&mut p, PaneId::Right, directory.to_str().unwrap());
        finish(&mut p, PaneId::Right, nav, vec![]);
        let selected = Arc::new(
            [EntryId(2), EntryId(4)]
                .into_iter()
                .collect::<std::collections::HashSet<_>>(),
        );
        p.panes[0].archive.as_mut().unwrap().selected = selected.clone();
        let sent = RefCell::new(Vec::new());
        let send = |command| {
            sent.borrow_mut().push(command);
            true
        };
        assert!(p.begin_file_drag(PaneId::Left, 1, &identity(&p, 2), &send));
        assert_eq!(p.drag_drop.item_count, 2);
        let target = p
            .preview_internal_drag_target(PaneId::Right, Some((0, "")))
            .unwrap();
        p.panes[0].archive.as_mut().unwrap().selected = Arc::default();
        if stale {
            p.panes[1].generation += 1;
        }
        p.release_file_drag(Some(target), InternalDropIntent::Copy, &send);
        let commands = sent.borrow();
        if stale {
            assert!(commands.is_empty());
        } else {
            let [Command::EnqueueArchiveCopy(request)] = commands.as_slice() else {
                panic!("one extraction")
            };
            assert_eq!(request.destination, test_root().join("extract"));
            assert!(Arc::ptr_eq(&request.selected, &selected));
        }
    }
}

fn install_result_folder(p: &mut Presenter, base: &Path) {
    let entries: Arc<[Entry]> = [
        Entry::new(EntryId(1), base.join("one"), EntryKind::File),
        Entry::new(EntryId(2), base.join("sub").join("one"), EntryKind::File),
        Entry::new(EntryId(3), base.join("sub"), EntryKind::Directory),
    ]
    .into();
    p.install_built_feed(
        PaneId::Left,
        FindFeedBuilt {
            index: Arc::new(DirectoryIndex::from_entries(&entries)),
            entries,
            selected: Arc::new(vec![true, true, false]),
            selected_count: 2,
            selected_bytes: 0,
            cursor: 0,
            omitted: 0,
        },
        "Search results".into(),
        FindSortSpec::default(),
    );
}

#[test]
fn dragging_search_results_captures_marked_paths_or_the_unmarked_row_and_expires() {
    let (mut p, base) = loaded();
    let left = PaneId::Left;
    let cursor = p.panes[0].cursor_index();
    install_result_folder(&mut p, &base);
    let commands = RefCell::new(Vec::new());
    let send = |command| {
        commands.borrow_mut().push(command);
        true
    };
    assert!(!p.begin_file_drag(left, 1, &identity(&p, 1), &send));
    assert!(p.preview_internal_drag_target(left, None).is_none());
    for (row, expected) in [
        (1, vec![base.join("one"), base.join("sub").join("one")]),
        (2, vec![base.join("sub")]),
    ] {
        let feed = p.feed(left).unwrap();
        let token = feed.row_identity(&feed.entries[row]);
        assert!(p.begin_file_drag(left, row, &token, &send));
        assert_eq!(p.panes[0].cursor_index(), cursor);
        assert_eq!(p.feed(left).unwrap().cursor, row);
        let Command::PrepareCapturedDrag { id, source, .. } = commands.borrow_mut().pop().unwrap()
        else {
            panic!("drag must use the captured results");
        };
        install_result_folder(&mut p, &base);
        let files = source.resolve(&Cancellation::default()).unwrap();
        assert_eq!(files.intent, FileClipboardIntent::Copy);
        assert_eq!(files.paths, expected);
        let cancelled = Cancellation::default();
        cancelled.cancel();
        assert_eq!(
            source.resolve(&cancelled).unwrap_err().kind,
            io::ErrorKind::Interrupted
        );
        source.release_on_worker().unwrap();
        p.apply_with_sender(
            Event::DragDrop(DragDropEvent::Prepared {
                id,
                item_count: files.paths.len(),
            }),
            &send,
        );
        assert!(p.drag_drop.lifecycle.active().is_none());
        assert!(!p.begin_file_drag(left, row, &token, &send));
    }
}

#[test]
fn completed_result_transfers_leave_hidden_marks_and_replacement_results_alone() {
    let (mut p, base) = loaded();
    let left = PaneId::Left;
    set_selected(&mut p, left, &[EntryId(1)]);
    install_result_folder(&mut p, &base);
    let id = OperationId(1);
    p.track_copy_selection(id);
    p.apply(Event::Copy(CopyEvent::RootsCompleted {
        id,
        sources: vec![CompletedCopySource::Native(base.join("one"))],
    }));
    p.flush_copy_selection(&|_| panic!("the hidden panel must keep its marks"));
    assert_eq!(*p.feed(left).unwrap().selected, [false, true, false]);
    assert_eq!(p.feed(left).unwrap().selected_count, 1);
    assert_eq!(p.panes[0].selected_count(), 1);
    install_result_folder(&mut p, &base);
    p.apply(Event::Copy(CopyEvent::RootsCompleted {
        id,
        sources: vec![CompletedCopySource::Native(base.join("sub").join("one"))],
    }));
    assert_eq!(*p.feed(left).unwrap().selected, [true, true, false]);
}

#[test]
fn move_completion_refreshes_only_the_original_result_folder() {
    for replace in [false, true] {
        let (mut p, base) = loaded();
        install_result_folder(&mut p, &base);
        let id = OperationId(1);
        p.track_copy_selection(id);
        let mut job = CopyProgress::queued(id, test_root().join("target"), 2, TransferIntent::Move);
        p.copies.progress.push(Arc::new(job.clone()));
        if replace {
            install_result_folder(&mut p, &base);
        }
        job.completed_roots = 1;
        job.state = CopyOperationState::CompletedWithErrors;
        let requests = RefCell::new(vec![]);
        p.apply_with_sender(
            Event::Copy(CopyEvent::Progress(Arc::new(job))),
            &|command| {
                if let Command::ProjectFindFeed(request) = command {
                    requests.borrow_mut().push((request.pane, request.refresh));
                }
                true
            },
        );
        if replace {
            assert!(requests.borrow().is_empty());
        } else {
            assert_eq!(*requests.borrow(), [(PaneId::Left, true)]);
        }
    }
}

fn proposed_drop(token: u64, intent: TransferIntent, confirm_move: bool) -> Event {
    Event::DragDrop(DragDropEvent::DropAccepted {
        token: DropToken(token),
        drag: None,
        pane: PaneId::Right,
        item_count: 2,
        destination: Arc::new(test_root().join("drop target")),
        intent,
        confirm_move,
        verification: None,
    })
}

#[test]
fn drop_confirmation_policy_only_asks_for_the_selected_cases() {
    for (policy, intent, risky, asks) in [
        (DropConfirmation::Never, TransferIntent::Move, true, false),
        (
            DropConfirmation::WhenAdvisable,
            TransferIntent::Move,
            true,
            true,
        ),
        (
            DropConfirmation::WhenAdvisable,
            TransferIntent::Move,
            false,
            false,
        ),
        (
            DropConfirmation::WhenAdvisable,
            TransferIntent::Copy,
            false,
            false,
        ),
        (DropConfirmation::Always, TransferIntent::Copy, false, true),
        (DropConfirmation::Always, TransferIntent::Move, false, true),
    ] {
        let (mut p, _) = loaded();
        p.preferences.values.drop_confirmation = policy;
        p.apply_with_sender(proposed_drop(1, intent, risky), &|_| true);
        assert_eq!(p.copies.draft.is_some(), asks);
        assert_eq!(p.copies.progress.is_empty(), asks);
        if asks {
            let draft = p.copies.draft.as_ref().unwrap();
            assert_eq!(draft.intent, intent);
            assert_eq!(draft.destination, test_root().join("drop target"));
            let token = draft.token.clone();
            p.cancel_copy_dialog(&token);
            p.flush_drag_commands(&|_| false);
            let commands = RefCell::new(Vec::new());
            p.flush_drag_commands(&|command| {
                commands.borrow_mut().push(command);
                true
            });
            assert!(matches!(
                commands.borrow().as_slice(),
                [Command::RejectDrop(DropToken(1))]
            ));
            assert!(p.copies.progress.is_empty());
        }
    }
}

#[test]
fn drop_confirmation_retries_the_original_token_and_submits_once() {
    let (mut p, _) = loaded();
    p.preferences.values.drop_confirmation = DropConfirmation::Always;
    p.apply_with_sender(proposed_drop(1, TransferIntent::Copy, false), &|_| true);
    let draft = p.copies.draft.as_ref().unwrap();
    let token = draft.token.clone();
    let path = draft.destination.clone();
    let destination = path.to_str().unwrap();
    p.confirm_copy_dialog(&token, destination, &|_| false);
    assert!(p.copies.progress.is_empty());
    let sent = RefCell::new(Vec::new());
    let send = |command| {
        sent.borrow_mut().push(command);
        true
    };
    p.confirm_copy_dialog(&token, destination, &send);
    p.confirm_copy_dialog(&token, destination, &send);
    p.flush_drag_commands(&send);
    assert!(p.copies.draft.is_none());
    assert_eq!(p.copies.progress.len(), 1);
    assert!(
        matches!(sent.borrow().as_slice(), [Command::AcceptDropWithOptions(options)]
        if options.token == DropToken(1) && options.destination == path && options.id == p.copies.progress[0].id)
    );
}

#[test]
fn always_confirms_an_archive_drop_on_parent_before_extracting() {
    let mut p = super::archives::archive_pane();
    p.preferences.values.drop_confirmation = DropConfirmation::Always;
    let pane = PaneId::Left;
    let destination = p.panes[0].archive.as_ref().unwrap().origin.clone();
    let send = |c| {
        assert!(!matches!(c, Command::EnqueueArchiveCopy(_)));
        true
    };
    assert!(p.begin_file_drag(pane, 1, &identity(&p, 2), &send));
    let parent = p.preview_internal_drag_target(pane, Some((0, "")));
    p.release_file_drag(parent, InternalDropIntent::Copy, &send);
    assert_eq!(p.copies.draft.as_ref().unwrap().destination, destination);
    assert!(p.copies.progress.is_empty());
}
