//! Delete in a Find window and in a list fed to a panel share the same native
//! capture, preparation, confirmation and operation progress.
use super::*;
use result_selection::{Shown, slot};

impl Presenter {
    pub(super) fn delete_find_results(
        &mut self,
        id: FindSessionId,
        cursor: FindResultId,
        mode: DeleteMode,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let Some(s) = self.finds.session_mut(&id) else {
            return false;
        };
        if s.deleting.is_some() || s.feeding {
            return false;
        }
        let pane = s.origin;
        let fallback = s.selection.is_empty().then_some(cursor);
        let mut targets = Vec::new();
        for result in s
            .selection
            .slots()
            .map(|slot| FindResultId(slot as u64 + 1))
            .chain(fallback)
        {
            let Some(found) = s.result(result) else {
                return false;
            };
            if found.archive.is_some() {
                s.error =
                    "Archive members cannot be deleted here. Select only native files and folders."
                        .into();
                return false;
            }
            targets.push(CapturedPath {
                path: found.entry.path.clone(),
                kind: found.entry.kind,
                size: found.entry.metadata.size,
            });
        }
        let prepared = self.prepare_result_delete(pane, mode, targets, send);
        let s = self
            .finds
            .sessions
            .get_mut(&id)
            .expect("existing Find session");
        match prepared {
            Ok(pending) => {
                s.deleting = Some(pending);
                s.error.clear();
                true
            }
            Err(message) => {
                s.error = message.into();
                false
            }
        }
    }

    pub(super) fn prepare_result_delete(
        &mut self,
        pane: PaneId,
        mode: DeleteMode,
        targets: Vec<CapturedPath>,
        send: &dyn Fn(Command) -> bool,
    ) -> Result<(OperationId, Vec<PathBuf>), &'static str> {
        let serial = self
            .finds
            .feed_serial
            .checked_add(1)
            .ok_or("Delete identities exhausted.")?;
        let sources = Arc::new(CapturedPathsDelete::new(pane, serial, mode, targets)?);
        // Keep an owner for worker reclamation even if the sender drops a refused command.
        self.retired.push(Box::new(sources.clone()));
        let busy = "Operation queue busy. Try again.";
        let id = self.next_operation_id(send).ok_or(busy)?;
        let paths = sources
            .targets()
            .iter()
            .map(|target| target.path.clone())
            .collect();
        let source_directory = self.panes[pane.index()].path.clone();
        if !send(Command::PrepareCapturedDelete(PrepareCapturedDelete {
            id,
            sources,
            source_directory: source_directory.clone(),
        })) {
            return Err(busy);
        }
        self.finds.feed_serial = serial;
        self.register_preparing_operation(id, MutationKind::Delete(mode), source_directory);
        Ok((id, paths))
    }

    pub(super) fn flush_find_deletes(&mut self) {
        for s in self.finds.sessions.values_mut() {
            let Some((id, _)) = &s.deleting else { continue };
            let progress = self.operations.progress.iter().find(|job| job.id == *id);
            if progress.is_some_and(|job| !job.state.is_terminal()) {
                continue;
            }
            let (_, paths) = s.deleting.take().expect("pending Find delete");
            s.revision = s.revision.wrapping_add(1);
            if progress.is_some_and(|job| job.state == OperationState::Completed && job.failed == 0)
            {
                let order = s.after_delete(&paths);
                self.retired.push(Box::new(order));
            }
            self.retired.push(Box::new(paths));
        }
    }
}

impl FindSession {
    /// Keep discovery slots stable for the backend, later sorts and open viewers.
    pub(super) fn filtered_order(
        &self,
        ids: impl Iterator<Item = FindResultId>,
        keep: impl Fn(&FindResult) -> bool,
    ) -> Arc<FindOrder> {
        let mut positions = vec![usize::MAX; self.results.len()];
        let mut visible = Vec::with_capacity(self.visible_count());
        for id in ids {
            if let Some(result) = self.result(id)
                && keep(result)
                && let Some(slot) = slot(id).filter(|&slot| slot < positions.len())
            {
                positions[slot] = visible.len();
                visible.push(id);
            }
        }
        Arc::new(FindOrder {
            revision: self.sort_revision,
            sort: self.sort,
            ids: visible.into(),
            positions: positions.into(),
        })
    }

    fn after_delete(&mut self, paths: &[PathBuf]) -> Option<Arc<FindOrder>> {
        let cursor = self.selection.cursor_index(&Shown::of(self));
        let order = self.filtered_order(self.visible_ids(), |result| {
            // CapturedPathsDelete sorted and collapsed the roots, so only the
            // last root at or before this path can contain it.
            let path = result
                .archive
                .as_ref()
                .map_or(&result.entry.path, |member| &member.container.path);
            let end = paths.partition_point(|root| root <= path);
            end == 0 || !path.starts_with(&paths[end - 1])
        });
        let previous = self.order.replace(order.clone());
        for (slot, &row) in order.positions.iter().enumerate() {
            if row == usize::MAX {
                self.selection.set(slot, false);
            }
        }
        if let Some(index) = cursor
            && self.selection.cursor_index(&Shown::of(self)).is_none()
        {
            let next = order
                .ids
                .get(index)
                .or_else(|| order.ids.last())
                .and_then(|id| slot(*id));
            self.selection.set_cursor(next);
        }
        if self
            .selection
            .anchor()
            .is_some_and(|slot| order.row_of(slot).is_none())
        {
            self.selection.set_anchor(self.selection.cursor());
        }
        self.summarize_selection();
        self.selection_revision = self.selection_revision.wrapping_add(1);
        previous
    }
}
