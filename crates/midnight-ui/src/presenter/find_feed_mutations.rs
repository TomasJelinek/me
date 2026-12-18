//! Native mutation authority for fed rows, independent of the hidden directory.
use super::*;

pub(super) struct PendingMutation {
    id: OperationId,
    rename_from: Option<PathBuf>,
}

fn captured(entry: &Entry) -> CapturedPath {
    CapturedPath {
        path: entry.path.clone(),
        kind: entry.kind,
        size: entry.metadata.size,
    }
}

impl Presenter {
    fn feed_mutation_ready(&mut self, pane: PaneId) -> bool {
        let Some(feed) = self.feed(pane) else {
            return false;
        };
        if feed.mutation.is_some() || feed.deleting.is_some() || feed.projection.paths_pending() {
            self.desktop.report(
                "File change pending",
                "Wait for the previous change to these search results to finish.".into(),
            );
            return false;
        }
        true
    }

    pub(in crate::presenter) fn feed_rename(
        &mut self,
        pane: PaneId,
        send: &dyn Fn(Command) -> bool,
    ) {
        self.prepare_feed_rename(pane, None, send);
    }

    pub(in crate::presenter) fn prepare_feed_rename(
        &mut self,
        pane: PaneId,
        inline_name: Option<String>,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        if self.operations.closing
            || self.comparison_refuses("Rename")
            || !self.feed_mutation_ready(pane)
        {
            return false;
        }
        let Some(target) = self.feed(pane).and_then(FeedPane::focused).map(captured) else {
            return false;
        };
        let Some(serial) = self.finds.feed_serial.checked_add(1) else {
            return false;
        };
        let source = match CapturedPathRename::new(pane, serial, target) {
            Ok(source) => Arc::new(source),
            Err(error) => {
                self.desktop.report("Rename", error.into());
                return false;
            }
        };
        let path = source.target().path.clone();
        let Some(directory) = path.parent().map(std::path::Path::to_owned) else {
            return false;
        };
        let Some(id) = self.next_operation_id(send) else {
            return false;
        };
        self.retired.push(Box::new(source.clone()));
        if send(Command::PrepareCapturedRename(PrepareCapturedRename {
            id,
            source,
            source_directory: directory.clone(),
        })) {
            self.finds.feed_serial = serial;
            self.register_preparing_operation(id, MutationKind::Rename, directory);
            self.operations.inline_rename = inline_name.map(|name| (id, name));
            if let Some(feed) = self.feed_mut(pane) {
                feed.mutation = Some(PendingMutation {
                    id,
                    rename_from: Some(path),
                });
            }
            true
        } else {
            self.desktop
                .report("Rename queue busy", "Try the action again.".into());
            false
        }
    }

    pub(in crate::presenter) fn feed_metadata(
        &mut self,
        pane: PaneId,
        case: bool,
        send: &dyn Fn(Command) -> bool,
    ) {
        if self.operations.closing
            || self.feed_selection_waiting(pane)
            || self.comparison_refuses("Attributes, times and case")
            || !self.feed_mutation_ready(pane)
        {
            return;
        }
        let Some(feed) = self.feed(pane) else { return };
        if feed.selected_count > MAX_METADATA_TARGETS {
            self.desktop.report(
                "Metadata selection too large",
                "Select at most 256 search results to edit metadata.".into(),
            );
            return;
        }
        let targets = feed.targets().into_iter().map(captured).collect();
        let Some(serial) = self.finds.feed_serial.checked_add(1) else {
            return;
        };
        let sources = match CapturedPathsMetadata::new(pane, serial, targets) {
            Ok(sources) => Arc::new(sources),
            Err(error) => {
                self.desktop
                    .report("Attributes, times and case", error.into());
                return;
            }
        };
        let Some(directory) = sources
            .targets()
            .first()
            .and_then(|target| target.path.parent())
            .map(std::path::Path::to_owned)
        else {
            return;
        };
        let Some(id) = self.next_operation_id(send) else {
            return;
        };
        self.retired.push(Box::new(sources.clone()));
        if send(Command::PrepareCapturedMetadata(PrepareCapturedMetadata {
            id,
            sources,
            source_directory: directory.clone(),
        })) {
            self.finds.feed_serial = serial;
            self.register_preparing_operation(id, MutationKind::EditMetadata, directory);
            self.retire_metadata();
            self.metadata = crate::presenter::metadata::MetadataState {
                id: Some(id),
                start_case: case,
                busy: true,
                ..Default::default()
            };
            if let Some(feed) = self.feed_mut(pane) {
                feed.mutation = Some(PendingMutation {
                    id,
                    rename_from: None,
                });
            }
        } else {
            self.desktop
                .report("Metadata queue busy", "Try the action again.".into());
        }
    }

    /// Rebase a confirmed rename on the worker, keeping row IDs and marks.
    /// Attribute edits refresh the snapshot, including previously hidden rows.
    pub(in crate::presenter) fn finish_feed_mutation(&mut self, pane: PaneId) {
        let Some(pending) = self.feed(pane).and_then(|feed| feed.mutation.as_ref()) else {
            return;
        };
        let id = pending.id;
        let Some(progress) = self
            .operations
            .progress
            .iter()
            .find(|progress| progress.id == id)
        else {
            if let Some(feed) = self.feed_mut(pane) {
                feed.mutation = None;
            }
            return;
        };
        if !progress.state.is_terminal() {
            return;
        }
        let renamed = progress.renamed_to.clone();
        let changed = self
            .operations
            .metadata_results
            .get(&id)
            .map_or(progress.completed > 0, |result| result.changed > 0);
        let Some(feed) = self.feed_mut(pane) else {
            return;
        };
        let Some(mutation) = feed.mutation.take() else {
            return;
        };
        if let Some(old) = mutation.rename_from {
            if let Some(new) = renamed {
                feed.projection.renamed = Some((old, new));
                feed.projection.changed();
            }
        } else if changed {
            self.refresh_feed(pane);
        }
    }
}

#[cfg(test)]
#[path = "find_feed_mutations_tests.rs"]
mod tests;
