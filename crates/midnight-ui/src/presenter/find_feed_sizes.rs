//! Captured Find-result folder scans. Only input, cached presentation and cancellation live here.
use crate::Presenter;
use midnight_core::*;
use std::{collections::HashMap, sync::Arc};

/// Single-folder scans (Space) that run or stay listed at once, as in a native panel.
const MAX_ENTRY_SCANS: usize = 64;

struct Scope {
    request: Arc<FindFeedSizeRequest>,
    index: Arc<DirectoryIndex>,
    marked: bool,
    running: bool,
}

impl Scope {
    /// Whether this scan measures `entry` (the same captured row, still a folder).
    fn covers(&self, entry: &Entry) -> bool {
        let Some(&row) = self.index.by_id.get(&entry.id) else {
            return false;
        };
        self.request
            .entries
            .get(row)
            .is_some_and(|captured| captured.path == entry.path)
            && (!self.marked || self.request.selected.get(row) == Some(&true))
            && matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink)
    }
}

/// The folder sizes of fed Find results: one full scan (every folder, or the marked
/// ones) and, beside it, single-folder scans that Space starts. Neither kind cancels
/// the other, and each Space keeps the scans started before it.
#[derive(Default)]
pub(crate) struct FeedSizeState {
    next: u64,
    full: Option<Scope>,
    entries: Vec<Scope>,
    values: HashMap<EntryId, FolderSize>,
}

impl FeedSizeState {
    /// Stop every scan.
    pub(crate) fn cancel(&mut self) {
        for scope in self.full.iter_mut().chain(self.entries.iter_mut()) {
            scope.request.cancel.cancel();
            scope.running = false;
        }
    }

    /// Whether the full scan runs (the Calculate key then stops it).
    pub(crate) fn running(&self) -> bool {
        self.full.as_ref().is_some_and(|scope| scope.running)
    }

    fn scopes(&self) -> impl Iterator<Item = &Scope> {
        self.full.iter().chain(self.entries.iter())
    }

    fn scope_mut(&mut self, id: FolderSizeScanId) -> Option<&mut Scope> {
        self.full
            .iter_mut()
            .chain(self.entries.iter_mut())
            .find(|scope| scope.request.id == id)
    }

    /// Retire the returned owner on a worker; it may own many cached warnings and paths.
    pub(crate) fn reset(&mut self) -> Box<dyn Send> {
        self.cancel();
        Box::new(std::mem::take(self))
    }

    /// The finished totals a Size `sort` orders folder rows by; none for other columns.
    pub(crate) fn sort_sizes(&self, sort: FindSortSpec) -> Arc<HashMap<EntryId, u64>> {
        if sort.column != FindSortColumn::Size {
            return Arc::default();
        }
        Arc::new(
            self.values
                .iter()
                .filter_map(|(entry, size)| Some((*entry, size.sort_bytes()?)))
                .collect(),
        )
    }

    fn covers(&self, entry: &Entry) -> bool {
        self.scopes().any(|scope| scope.covers(entry))
    }

    fn measuring(&self, entry: &Entry) -> bool {
        self.scopes()
            .any(|scope| scope.running && scope.covers(entry))
    }

    pub(crate) fn size(&self, entry: &Entry) -> Option<&FolderSize> {
        self.values.get(&entry.id)
    }

    pub(crate) fn presentation(
        &self,
        entry: &Entry,
        presenter: &Presenter,
    ) -> (String, i32, bool, String) {
        crate::size_presentation::folder_size(
            self.size(entry),
            self.measuring(entry),
            self.covers(entry),
            presenter.preferences.values.size_display,
            &presenter.number_locale,
        )
    }

    pub(crate) fn folder_size_text(&self, entry: &Entry, presenter: &Presenter) -> Option<String> {
        (self.size(entry).is_some() || self.covers(entry))
            .then(|| self.presentation(entry, presenter).0)
    }
}

impl Drop for FeedSizeState {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Presenter {
    pub(crate) fn request_find_feed_sizes(&mut self, pane: PaneId, send: &dyn Fn(Command) -> bool) {
        if self.operations.closing {
            return;
        }
        let Some(feed) = self.feed_mut(pane) else {
            return;
        };
        if feed.sizes.running() {
            if let Some(full) = &mut feed.sizes.full {
                full.request.cancel.cancel();
                full.running = false;
            }
            feed.revision = feed.revision.wrapping_add(1);
            self.desktop.status = "Cancelling folder size scan…".into();
            return;
        }
        if feed.projection.selection_pending() {
            self.feed_selection_waiting(pane);
            return;
        }
        let Some(next) = feed.sizes.next.checked_add(1) else {
            return;
        };
        let request = Arc::new(FindFeedSizeRequest {
            pane,
            id: FolderSizeScanId(next),
            rows_serial: feed.rows_serial,
            entries: feed.entries.clone(),
            selected: feed.selected.clone(),
            cancel: Cancellation::default(),
        });
        let index = feed.index.clone();
        let marked = feed.selected_count > 0;
        self.submit_find_feed_sizes(request, index, marked, true, send);
    }

    /// Space takes this one raw row before its selection/cursor gesture advances.
    pub(super) fn measure_find_feed_entry(
        &mut self,
        pane: PaneId,
        entry: Entry,
        send: &dyn Fn(Command) -> bool,
    ) {
        if self.operations.closing
            || !matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink)
        {
            return;
        }
        let Some(feed) = self.feed(pane) else {
            return;
        };
        let running = feed
            .sizes
            .entries
            .iter()
            .filter(|scope| scope.running)
            .count();
        if feed.sizes.measuring(&entry) || running >= MAX_ENTRY_SCANS {
            return;
        }
        let Some(next) = feed.sizes.next.checked_add(1) else {
            return;
        };
        let entries: Arc<[Entry]> = Arc::from([entry]);
        let index = Arc::new(DirectoryIndex::from_entries(&entries));
        let request = Arc::new(FindFeedSizeRequest {
            pane,
            id: FolderSizeScanId(next),
            rows_serial: feed.rows_serial,
            entries,
            selected: Arc::new(vec![false]),
            cancel: Cancellation::default(),
        });
        self.submit_find_feed_sizes(request, index, false, false, send);
    }

    /// Start a scan: the full scan replaces (and cancels) the previous full scan; a
    /// single-folder scan joins the others, the oldest finished ones leaving the list.
    fn submit_find_feed_sizes(
        &mut self,
        request: Arc<FindFeedSizeRequest>,
        index: Arc<DirectoryIndex>,
        marked: bool,
        full: bool,
        send: &dyn Fn(Command) -> bool,
    ) {
        let Some(feed) = self.feed_mut(request.pane) else {
            return;
        };
        // The engine keeps the two kinds apart as well: a full scan replaces the
        // previous full scan, and a Space measurement runs beside both.
        let command = if full {
            Command::ComputeFindFeedSizes(request.clone())
        } else {
            Command::MeasureFindFeedEntry(request.clone())
        };
        if !send(command) {
            self.retired.push(Box::new(request));
            self.desktop.report(
                "Folder size queue busy",
                "The scan was not started. Try again.".into(),
            );
            return;
        }
        let next = request.id.0;
        let scope = Scope {
            request,
            index,
            marked,
            running: true,
        };
        let mut old = Vec::new();
        if full {
            if let Some(previous) = feed.sizes.full.replace(scope) {
                previous.request.cancel.cancel();
                old.push(previous);
            }
        } else {
            feed.sizes.entries.push(scope);
            while feed.sizes.entries.len() > MAX_ENTRY_SCANS {
                let Some(finished) = feed.sizes.entries.iter().position(|scope| !scope.running)
                else {
                    break;
                };
                old.push(feed.sizes.entries.remove(finished));
            }
        }
        feed.sizes.next = next;
        feed.revision = feed.revision.wrapping_add(1);
        self.retired.push(Box::new(old));
    }

    pub(crate) fn apply_find_feed_size(&mut self, event: FindFeedSizeEvent) {
        let Some(feed) = self.feed_mut(event.pane).filter(|feed| {
            feed.rows_serial == event.rows_serial
                && feed
                    .sizes
                    .scopes()
                    .any(|scope| scope.running && scope.request.id == event.id)
        }) else {
            self.retired.push(Box::new(event));
            return;
        };
        let (old, error) = match event.update {
            FindFeedSizeUpdate::Updated { entry, size } => {
                // Only a folder of the scan that measured it: an entry scan's answer
                // is for its one folder, the full scan's for the folders it captured.
                let valid = feed.sizes.scope_mut(event.id).is_some_and(|scope| {
                    scope
                        .index
                        .by_id
                        .get(&entry)
                        .and_then(|row| scope.request.entries.get(*row))
                        .is_some_and(|captured| scope.covers(captured))
                });
                if !valid {
                    self.retired.push(Box::new(size));
                    return;
                }
                (feed.sizes.values.insert(entry, size), None)
            }
            FindFeedSizeUpdate::Finished {
                cancelled: _,
                error,
            } => {
                if let Some(scope) = feed.sizes.scope_mut(event.id) {
                    scope.running = false;
                }
                // Sorted by Size: order the rows by the totals just calculated,
                // keeping the cursor and marks on their rows.
                if feed.projection.desired.sort.column == FindSortColumn::Size {
                    feed.projection.changed();
                }
                (None, error)
            }
        };
        feed.revision = feed.revision.wrapping_add(1);
        self.retired.push(Box::new(old));
        if let Some(error) = error {
            self.desktop
                .report("Folder sizes", crate::error_presentation::describe(&error));
        }
    }
}

#[cfg(test)]
#[path = "find_feed_sizes_tests.rs"]
mod tests;
