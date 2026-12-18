//! Typed internal destinations resolve on the coalescing backend worker.
use super::*;
use std::path::PathBuf;

pub(super) struct Work {
    request: InternalDropRequest,
    target: Option<Arc<dyn CapturedDropDirectory>>,
    source_pane: PaneId,
    source_navigation: NavigationId,
    files: Arc<FileClipboard>,
    captured: Option<Arc<dyn CapturedClipboardFiles>>,
    cancel: Cancellation,
    host: Host,
    service: Option<Arc<dyn TransferService>>,
}

impl Controller {
    pub(crate) async fn internal_request(
        &self,
        request: InternalDropRequest,
    ) -> Option<TreeCommand> {
        self.retire_backlog().await;
        let id = request.id;
        let command = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let valid = state.pending_internal.is_none()
                && state.internal.is_none()
                && state.source.as_ref().is_some_and(|source| {
                    source.id == request.id
                        && !source.running
                        && !source.released
                        && source.files.is_some()
                        && !source.cancel.is_cancelled()
                });
            if !valid {
                None
            } else if let InternalDropDestination::TreeOccurrence {
                view,
                row,
                request: target_request,
            } = &request.destination
            {
                state.clear_preview();
                state.source.as_mut().expect("validated source").released = true;
                let command = TreeCommand::CaptureDropDirectory {
                    id: request.id,
                    view: view.clone(),
                    row: *row,
                    request: *target_request,
                };
                state.pending_internal = Some(request);
                return Some(command);
            } else {
                state.clear_preview();
                state.source.as_mut().expect("validated source").released = true;
                Self::schedule_internal(&mut state, request, None, self.transfers.clone())
            }
        };
        if command.is_some() {
            self.wake_prepare();
        } else {
            self.failed(
                Some(id),
                error(
                    io::ErrorKind::InvalidInput,
                    "The internal drag is no longer current.",
                ),
            )
            .await;
        }
        None
    }

    pub(crate) async fn complete_internal(
        &self,
        id: DragId,
        target: Arc<dyn CapturedDropDirectory>,
    ) {
        self.retire_backlog().await;
        // Whether this drag still waited for its folder and could not use it.
        let failed = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let pending = state
                .pending_internal
                .as_ref()
                .is_some_and(|request| request.id == id);
            let valid = pending
                && state.pending_internal.as_ref().is_some_and(|request| {
                    matches!(&request.destination,
                    InternalDropDestination::TreeOccurrence { view, row, .. }
                    if view.stamp == target.stamp() && *row == target.row())
                });
            if valid {
                let request = state
                    .pending_internal
                    .take()
                    .expect("validated pending drop");
                Self::schedule_internal(&mut state, request, Some(target), self.transfers.clone())
                    .is_none()
            } else {
                if pending {
                    state.clear_source();
                }
                state.retired.push(Box::new(target));
                // A drag that no longer waits was cancelled, which already published
                // its terminal reply, or replaced by a newer gesture: retire silently.
                pending
            }
        };
        self.wake_prepare();
        if failed {
            self.failed(
                Some(id),
                error(
                    io::ErrorKind::InvalidInput,
                    "The captured drop folder is no longer current.",
                ),
            )
            .await;
        }
    }

    fn schedule_internal(
        state: &mut State,
        request: InternalDropRequest,
        target: Option<Arc<dyn CapturedDropDirectory>>,
        service: Option<Arc<dyn TransferService>>,
    ) -> Option<()> {
        let prepared = state
            .source
            .as_ref()
            .filter(|source| {
                source.id == request.id && !source.running && !source.cancel.is_cancelled()
            })
            .and_then(|source| {
                Some((
                    source.pane,
                    source.navigation,
                    source.files.clone()?,
                    source.captured.clone(),
                    source.cancel.clone(),
                    state.host.clone()?,
                ))
            });
        let Some((source_pane, source_navigation, files, captured, cancel, host)) = prepared else {
            state.retired.push(Box::new(target));
            return None;
        };
        if let Some(old) = state.internal.take() {
            state.retired.push(Box::new(old));
        }
        state.internal = Some(Work {
            service,
            request,
            target,
            source_pane,
            source_navigation,
            files,
            captured,
            cancel,
            host,
        });
        Some(())
    }
}

pub(super) fn folder(
    snapshots: &Snapshots,
    target: &InternalDropDestination,
    captured: Option<&dyn CapturedDropDirectory>,
    cancel: &Cancellation,
) -> Result<(PaneId, NavigationId, PathBuf), FsError> {
    match target {
        InternalDropDestination::PaneRoot { pane, navigation } => {
            let snapshots = snapshots.lock().unwrap_or_else(|e| e.into_inner());
            Ok((
                *pane,
                *navigation,
                current_source(&snapshots[pane.index()], *navigation)?
                    .path
                    .clone(),
            ))
        }
        InternalDropDestination::PanelEntry {
            pane,
            navigation,
            entry,
        } => {
            let snapshots = snapshots.lock().unwrap_or_else(|e| e.into_inner());
            let snapshot = current_source(&snapshots[pane.index()], *navigation)?;
            let entry = snapshot
                .entries
                .iter()
                .find(|candidate| candidate.id == *entry && candidate.kind == EntryKind::Directory)
                .ok_or_else(|| {
                    error(
                        io::ErrorKind::InvalidInput,
                        "The hovered native folder changed.",
                    )
                })?;
            if entry.path.parent() != Some(snapshot.path.as_path())
                || entry.path.file_name().is_none()
            {
                return Err(error(
                    io::ErrorKind::InvalidInput,
                    "The drop folder is not a child of the acknowledged panel.",
                ));
            }
            Ok((*pane, *navigation, entry.path.clone()))
        }
        InternalDropDestination::PanelParent { pane, navigation } => {
            let snapshots = snapshots.lock().unwrap_or_else(|e| e.into_inner());
            let snapshot = current_source(&snapshots[pane.index()], *navigation)?;
            let parent = snapshot
                .path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .ok_or_else(|| {
                    error(
                        io::ErrorKind::InvalidInput,
                        "The acknowledged panel folder has no parent folder.",
                    )
                })?;
            Ok((*pane, *navigation, parent.to_path_buf()))
        }
        InternalDropDestination::TreeOccurrence { view, row, .. } => {
            let target = captured
                .filter(|target| target.stamp() == view.stamp && target.row() == *row)
                .ok_or_else(|| {
                    error(
                        io::ErrorKind::InvalidInput,
                        "The exact tree folder was not captured.",
                    )
                })?;
            let path = target.resolve(cancel)?;
            let snapshots = snapshots.lock().unwrap_or_else(|e| e.into_inner());
            current_source(&snapshots[view.stamp.pane.index()], view.stamp.navigation)?;
            Ok((view.stamp.pane, view.stamp.navigation, path))
        }
    }
}

pub(super) fn execute(
    mut work: Work,
    state: &SharedState,
    snapshots: &Snapshots,
    events: &mpsc::Sender<DragDropEvent>,
    shutdown: &Cancellation,
) {
    let result = (|| {
        if work.cancel.is_cancelled() || work.host.host.lifetime.is_cancelled() {
            return Err(error(
                io::ErrorKind::Interrupted,
                "Internal drag cancelled.",
            ));
        }
        {
            let snapshots = snapshots.lock().unwrap_or_else(|e| e.into_inner());
            current_source(&snapshots[work.source_pane.index()], work.source_navigation)?;
        }
        if let Some(source) = &work.captured
            && source.resolve(&work.cancel)? != *work.files
        {
            return Err(error(
                io::ErrorKind::InvalidInput,
                "The captured drag sources changed.",
            ));
        }
        let (pane, navigation, destination) = folder(
            snapshots,
            &work.request.destination,
            work.target.as_deref(),
            &work.cancel,
        )?;
        // Release is an independent admission boundary. A pending or successful
        // hover preview never substitutes for current native self/ancestry checks.
        if let Some(service) = work.service.as_deref() {
            super::preview::validate(service, &work.files, &destination, &work.cancel)?;
        }
        let (intent, confirm_move) = release_intent(
            work.request.intent,
            work.service.as_deref(),
            &work.files,
            &destination,
            &work.cancel,
        )?;
        let files = (*work.files).clone();
        files.validate()?;
        let mut staged = work.host.sink.capacity.stage_drop()?;
        let retention = (work.captured.is_some() || work.target.is_some()).then(|| {
            let completions = Arc::new(
                work.files
                    .paths
                    .iter()
                    .enumerate()
                    .filter_map(|(index, path)| {
                        Some((
                            path.clone(),
                            work.captured.as_ref()?.tree_copy_occurrence(index)?,
                        ))
                    })
                    .collect(),
            );
            Arc::new(Retention {
                _source: work.captured.take(),
                _target: work.target.take(),
                completions,
            })
        });
        if let Some(retention) = retention {
            staged.retain_registration(retention);
        }
        let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
        if work.cancel.is_cancelled()
            || state
                .source
                .as_ref()
                .is_none_or(|source| source.id != work.request.id || source.running)
            || state.host.as_ref().is_none_or(|host| {
                host.host.generation != work.host.host.generation
                    || host.host.lifetime.is_cancelled()
            })
        {
            return Err(error(
                io::ErrorKind::Interrupted,
                "The internal drag was superseded.",
            ));
        }
        let snapshots = snapshots.lock().unwrap_or_else(|e| e.into_inner());
        current_source(&snapshots[work.source_pane.index()], work.source_navigation)?;
        current_source(&snapshots[pane.index()], navigation)?;
        let permit = staged.publish()?;
        let token = DropToken(
            work.host
                .sink
                .next
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                    value.checked_add(1)
                })
                .map_err(|_| error(io::ErrorKind::Other, "Drop token sequence exhausted."))?
                + 1,
        );
        let destination = Arc::new(destination);
        let event = DragDropEvent::DropAccepted {
            token,
            drag: Some(work.request.id),
            pane,
            item_count: files.paths.len(),
            destination: destination.clone(),
            intent,
            confirm_move,
            verification: Some(work.request.verification),
        };
        let mut pending = work
            .host
            .sink
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        pending.insert(
            token,
            Accepted {
                // The user dragged native entries. Keep their links intact
                // regardless of the panel or row chosen as the destination.
                links: CopyLinkPolicy::Preserve,
                files,
                destination,
                intent,
                verification: Some(work.request.verification),
                permit,
            },
        );
        if events.try_send(event).is_err() {
            pending.remove(&token);
            return Err(error(
                io::ErrorKind::WouldBlock,
                "The application cannot receive this drop.",
            ));
        }
        state.clear_source();
        Ok(intent)
    })();
    let event = match result {
        Ok(intent) => DragDropEvent::Finished {
            id: work.request.id,
            outcome: if intent == TransferIntent::Move {
                DragFinish::Moved
            } else {
                DragFinish::Copied
            },
        },
        Err(error) => {
            let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
            let current = state
                .source
                .as_ref()
                .is_some_and(|source| source.id == work.request.id);
            let retired =
                !current || work.cancel.is_cancelled() || work.host.host.lifetime.is_cancelled();
            if current {
                state.clear_source();
            }
            // Cancellation already published its terminal reply. A blocked provider
            // returning later must not replace that outcome or a newer gesture's status.
            if retired {
                return;
            }
            DragDropEvent::Failed {
                id: Some(work.request.id),
                error,
            }
        }
    };
    send_worker_event(events, event, shutdown);
}

#[cfg(test)]
#[path = "drag_drop_retirement_tests.rs"]
mod retirement_tests;

/// A forced Move needs the same device evidence as an automatic drop to
/// skip confirmation. Only check at release, and never query that evidence
/// twice for an automatic Move.
pub(super) fn release_intent(
    requested: InternalDropIntent,
    service: Option<&dyn TransferService>,
    files: &FileClipboard,
    destination: &Path,
    cancel: &Cancellation,
) -> Result<(TransferIntent, bool), FsError> {
    let intent = resolve_intent(requested, service, files, destination, cancel)?;
    if intent == TransferIntent::Copy {
        return Ok((intent, false));
    }
    let network = admit_move(service, files, destination, cancel)?;
    let confirm = network
        || (requested == InternalDropIntent::Move
            && resolve_intent(
                InternalDropIntent::Auto,
                service,
                files,
                destination,
                cancel,
            )? != TransferIntent::Move);
    Ok((intent, confirm))
}

/// Whether a drop that moves may start: not from another drive to a destination that
/// refuses such a Move (a network location, a drive that cannot keep a replaced file
/// recoverable), decided as the Copy/Move dialog
/// and a Move job decide it (`transfer_destination::move_refusal`). Decided before the
/// drop is accepted, so no job starts. Where the destination's facts are unknown, the job
/// decides. On success, returns whether the destination is a network folder.
pub(super) fn admit_move(
    service: Option<&dyn TransferService>,
    files: &FileClipboard,
    destination: &Path,
    cancel: &Cancellation,
) -> Result<bool, FsError> {
    let Some(service) = service else {
        return Ok(false);
    };
    let admission = crate::transfer_destination::move_admission(
        service,
        files.paths.iter().map(|path| path.as_path()),
        destination,
        cancel,
    )?;
    match admission.refusal {
        Some(refusal) => Err(error(io::ErrorKind::Unsupported, refusal)),
        None => Ok(admission.network),
    }
}

pub(super) fn resolve_intent(
    intent: InternalDropIntent,
    service: Option<&dyn TransferService>,
    files: &FileClipboard,
    destination: &Path,
    cancel: &Cancellation,
) -> Result<TransferIntent, FsError> {
    if cancel.is_cancelled() {
        return Err(error(
            io::ErrorKind::Interrupted,
            "Internal drag cancelled.",
        ));
    }
    match intent {
        InternalDropIntent::Copy => return Ok(TransferIntent::Copy),
        InternalDropIntent::Move => return Ok(TransferIntent::Move),
        InternalDropIntent::Auto => {}
    }
    let device = |path: &Path| -> Result<Option<u64>, FsError> {
        let result = service.map(|service| service.native_drop_device(path, cancel));
        if cancel.is_cancelled() {
            return Err(error(
                io::ErrorKind::Interrupted,
                "Internal drag cancelled.",
            ));
        }
        match result {
            Some(Err(error)) if error.kind == io::ErrorKind::Interrupted => Err(error),
            Some(Ok(device)) => Ok(device),
            _ => Ok(None),
        }
    };
    let Some(target) = device(destination)? else {
        return Ok(TransferIntent::Copy);
    };
    if files.paths.is_empty() {
        return Ok(TransferIntent::Copy);
    }
    for source in &files.paths {
        if device(source)? != Some(target) {
            return Ok(TransferIntent::Copy);
        }
    }
    Ok(TransferIntent::Move)
}
