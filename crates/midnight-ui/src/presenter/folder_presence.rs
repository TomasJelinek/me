//! Bounded flat-row presentation hints. Probing never changes flat action authority.
use super::*;
use std::collections::VecDeque;

const CACHE_ROWS: usize = 1024;

/// Display provenance is independent of the current request's action authority.
#[derive(Clone)]
pub(super) struct Source {
    navigation: NavigationId,
    path: PathBuf,
    entries: Arc<[Entry]>,
    index: Arc<DirectoryIndex>,
    pub(super) viewport: (usize, usize),
}
impl Source {
    pub(super) fn capture(pane: &Pane) -> Option<Self> {
        if !pane.native_capabilities() {
            return None;
        }
        Some(Self {
            navigation: pane.successful_generation?,
            path: pane.path.clone(),
            entries: pane.entries.clone(),
            index: pane.index.clone(),
            viewport: pane.tree.viewport,
        })
    }
    pub(super) fn matches(&self, pane: &Pane) -> bool {
        pane.successful_generation == Some(self.navigation)
            && pane.path == self.path
            && Arc::ptr_eq(&self.entries, &pane.entries)
            && Arc::ptr_eq(&self.index, &pane.index)
    }
    fn entry(&self, id: EntryId) -> Option<&Entry> {
        self.index
            .by_id
            .get(&id)
            .and_then(|position| self.entries.get(*position))
    }
}

/// One bounded diagnostic basis survives failed navigation back to these rows.
pub(super) struct Retained {
    source: Source,
    values: HashMap<EntryId, TreeDiagnostic>,
    order: VecDeque<EntryId>,
}
impl Retained {
    fn new(source: Source) -> Self {
        Self {
            source,
            values: HashMap::new(),
            order: VecDeque::new(),
        }
    }
    fn insert(&mut self, id: EntryId, error: TreeDiagnostic, retired: &mut Vec<DeferredDrop>) {
        if !self.source.entry(id).is_some_and(|entry| {
            matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink)
                && entry.virtual_node.is_none()
        }) {
            retired.push(Box::new(error));
            return;
        }
        if !self.values.contains_key(&id) {
            // `order` mirrors `values`; never spin if an invariant break empties it.
            while self.values.len() >= CACHE_ROWS {
                let Some(old) = self.order.pop_front() else {
                    break;
                };
                retired.push(Box::new(self.values.remove(&old)));
            }
            self.order.push_back(id);
        }
        if let Some(previous) = self.values.insert(id, error) {
            retired.push(Box::new(previous));
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    root: Option<TreeRootSnapshot>,
    revision: FolderPresenceRevision,
    viewport: Vec<EntryId>,
    values: HashMap<EntryId, FolderPresence>,
    order: VecDeque<EntryId>,
    /// Rows whose hint was carried over from an earlier listing of the same folder: shown
    /// until a probe answers again, so a refresh never blanks a status that did not change.
    stale: HashSet<EntryId>,
    pending: Option<(Arc<FolderPresenceRequest>, bool)>,
}
impl State {
    fn retire(&mut self) -> Self {
        if let Some((request, _)) = &self.pending {
            request.cancel.cancel();
        }
        let old = std::mem::take(self);
        self.revision = old.revision;
        old
    }
    /// Keep the hints of folders that `entries` still lists under the same identity and
    /// path, and mark those that must be probed again (`stale`); drop the others. Cancels a
    /// pending probe, which described the old rows.
    fn rebase(
        &mut self,
        old_entries: &[Entry],
        old_index: &DirectoryIndex,
        entries: &[Entry],
        index: &DirectoryIndex,
        retired: &mut Vec<DeferredDrop>,
    ) {
        let folder = |entries: &'_ [Entry], index: &DirectoryIndex, id: &EntryId| {
            index
                .by_id
                .get(id)
                .and_then(|row| entries.get(*row))
                .filter(|entry| {
                    matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink)
                })
                .map(|entry| {
                    (
                        entry.kind,
                        entry.path.clone(),
                        entry.metadata.modified,
                        entry.metadata.unix_mode,
                        entry.metadata.native_attributes,
                    )
                })
        };
        let mut gone = Vec::new();
        for (id, value) in &self.values {
            let old = folder(old_entries, old_index, id);
            let new = folder(entries, index, id);
            match (old, new) {
                (Some(old), Some(new)) if old.0 == new.0 && old.1 == new.1 => {
                    if old != new
                        || new.0 == EntryKind::DirectoryLink
                        || matches!(value, FolderPresence::Unavailable(_))
                    {
                        self.stale.insert(*id);
                    }
                }
                _ => gone.push(*id),
            }
        }
        for id in gone {
            self.stale.remove(&id);
            retired.push(Box::new(self.values.remove(&id)));
        }
        self.order.retain(|id| self.values.contains_key(id));
        if let Some((request, _)) = self.pending.take() {
            request.cancel.cancel();
            retired.push(Box::new(request));
        }
        self.viewport.clear();
    }
    fn same_root(&self, pane: &Pane) -> bool {
        self.root.as_ref().is_some_and(|root| {
            root.navigation == NavigationId(pane.generation)
                && Arc::ptr_eq(&root.entries, &pane.entries)
                && Arc::ptr_eq(&root.index, &pane.index)
        })
    }
    /// Whether these hints describe the rows the pane shows: its current root,
    /// or the shown rows a background re-read keeps (`row_continuity`).
    fn describes(&self, pane: &Pane) -> bool {
        self.same_root(pane)
            || (pane.keeps_rows_in_background()
                && self.root.as_ref().is_some_and(|root| {
                    Arc::ptr_eq(&root.entries, &pane.entries)
                        && Arc::ptr_eq(&root.index, &pane.index)
                }))
    }
}
impl Pane {
    /// Called when a background re-read commits `entries` in place of the
    /// shown rows (`row_continuity`). Every folder that is still listed under the
    /// same identity and path keeps its hint, so its badge neither disappears nor
    /// flashes back: the hint stays shown until a probe answers again. A pending probe
    /// of the old root is cancelled. Folders whose identity, modification time,
    /// permissions or attributes changed, directory links (whose listing metadata
    /// describes the link rather than its target) and unavailable folders (which may
    /// have become readable without a visible change) are probed again (`stale`); new
    /// folders are probed as usual.
    pub(super) fn carry_folder_presence(
        &mut self,
        navigation: NavigationId,
        entries: &Arc<[Entry]>,
        index: &Arc<DirectoryIndex>,
        retired: &mut Vec<DeferredDrop>,
    ) {
        let Some(root) = self.folder_presence.root.as_mut().filter(|root| {
            Arc::ptr_eq(&root.entries, &self.entries) && Arc::ptr_eq(&root.index, &self.index)
        }) else {
            return;
        };
        let pane = root.pane;
        let before = std::mem::replace(
            root,
            TreeRootSnapshot {
                pane,
                navigation,
                entries: entries.clone(),
                index: index.clone(),
            },
        );
        self.folder_presence
            .rebase(&before.entries, &before.index, entries, index, retired);
        retired.push(Box::new(before));
    }

    pub(super) fn retain_folder_errors(&mut self, retired: &mut Vec<DeferredDrop>) {
        let Some(source) = Source::capture(self) else {
            return;
        };
        if self
            .folder_errors
            .as_ref()
            .is_some_and(|errors| !errors.source.matches(self))
        {
            retired.push(Box::new(self.folder_errors.take()));
        }
        if self.folder_presence.same_root(self) {
            for (id, value) in &self.folder_presence.values {
                if let FolderPresence::Unavailable(error) = value {
                    self.folder_errors
                        .get_or_insert_with(|| Retained::new(source.clone()))
                        .insert(*id, error.clone(), retired);
                }
            }
        }
    }
    pub(super) fn record_folder_failure(
        &mut self,
        navigation: NavigationId,
        path: &Path,
        error: &FsError,
        retired: &mut Vec<DeferredDrop>,
    ) {
        if self.generation != navigation.0 || self.loading || self.pending.is_some() {
            return;
        }
        self.retain_folder_errors(retired);
        let Some(source) = Source::capture(self) else {
            return;
        };
        let Some(id) = source.index.by_path.get(path).copied() else {
            return;
        };
        let errors = self
            .folder_errors
            .get_or_insert_with(|| Retained::new(source));
        if error.kind == std::io::ErrorKind::Interrupted && errors.values.contains_key(&id) {
            return;
        }
        errors.insert(
            id,
            TreeDiagnostic::new(&crate::error_presentation::describe(error)),
            retired,
        );
    }
    fn retained_folder_diagnostic(&self, entry: &Entry) -> Option<&TreeDiagnostic> {
        if !self.native_capabilities() || self.tree_view().is_some() {
            return None;
        }
        let errors = self.folder_errors.as_ref()?;
        let source_entry = errors.source.entry(entry.id)?;
        if errors.source.matches(self)
            && source_entry.path == entry.path
            && std::ptr::eq(source_entry, entry)
        {
            errors.values.get(&entry.id)
        } else {
            None
        }
    }
    pub(crate) fn root_presence_disclosure(&self, entry: &Entry) -> i32 {
        if self.retained_folder_diagnostic(entry).is_some() {
            return 6;
        }
        if !matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink)
            || !self.root_disclosure_shown()
        {
            return 0;
        }
        match self
            .folder_presence
            .describes(self)
            .then(|| self.folder_presence.values.get(&entry.id))
            .flatten()
        {
            Some(FolderPresence::Empty) => 5,
            Some(FolderPresence::HasFolders) => 3,
            Some(FolderPresence::Unavailable(_)) => 6,
            None => 1,
        }
    }
    pub(crate) fn root_presence_error(&self, id: EntryId) -> &str {
        self.root_presence_diagnostic(id)
            .map_or("", TreeDiagnostic::as_str)
    }
    pub(super) fn root_presence_diagnostic(&self, id: EntryId) -> Option<&TreeDiagnostic> {
        // A streamed row may reuse a committed ID. Prefer that actual row; only
        // an ID absent from the stream can still describe the retained source.
        let entry = self
            .showing_stream()
            .then(|| {
                self.streaming_index
                    .get(&id)
                    .and_then(|position| self.streaming.get(*position))
            })
            .flatten()
            .or_else(|| {
                self.index
                    .by_id
                    .get(&id)
                    .and_then(|position| self.entries.get(*position))
            });
        if let Some(error) = entry.and_then(|entry| self.retained_folder_diagnostic(entry)) {
            return Some(error);
        }
        if self.folder_presence.describes(self)
            && let Some(FolderPresence::Unavailable(error)) = self.folder_presence.values.get(&id)
        {
            Some(error)
        } else {
            None
        }
    }
}
/// Whether two listings show the same folder: some row of `old` and of `new` share their
/// parent folder. Listings of one folder always do; an empty listing carries nothing.
fn same_folder(old: &[Entry], new: &[Entry]) -> bool {
    let parent = |entries: &[Entry]| {
        entries
            .iter()
            .find(|entry| entry.virtual_node.is_none())
            .and_then(|entry| entry.path.parent().map(Path::to_path_buf))
    };
    parent(old).is_some_and(|old| parent(new).is_some_and(|new| old == new))
}

impl Presenter {
    pub(super) fn clear_folder_presence(&mut self, pane: PaneId) {
        self.retired
            .push(Box::new(self.panes[pane.index()].folder_presence.retire()));
    }
    pub(super) fn flush_folder_presence(&mut self, send: &dyn Fn(Command) -> bool) {
        if self.operations.closing {
            for pane in [PaneId::Left, PaneId::Right] {
                self.clear_folder_presence(pane);
                self.retired
                    .push(Box::new(self.panes[pane.index()].folder_errors.take()));
            }
            return;
        }
        for side in [PaneId::Left, PaneId::Right] {
            let p = &mut self.panes[side.index()];
            // The shown rows' hints stay while a background re-read keeps them;
            // an in-place commit carries them over (`carry_folder_presence`).
            if p.tree_view().is_none() && p.keeps_rows_in_background() {
                continue;
            }
            if p.tree_view().is_some() || !p.root_disclosure_available() {
                if p.folder_presence.root.is_some() {
                    self.retired.push(Box::new(p.folder_presence.retire()));
                }
                continue;
            }
            if !p.folder_presence.same_root(p) {
                let mut old = p.folder_presence.retire();
                // A new listing of the same folder (a refresh that replaced the rows)
                // keeps the hints of folders it lists at the same path, shown until they
                // are probed again: a refresh must not blank badges that did not change.
                if let Some(root) = old
                    .root
                    .take()
                    .filter(|root| root.pane == side && same_folder(&root.entries, &p.entries))
                {
                    for (id, value) in std::mem::take(&mut old.values) {
                        let carried = root
                            .entries
                            .get(root.index.by_id.get(&id).copied().unwrap_or(usize::MAX))
                            .and_then(|entry| p.index.by_path.get(&entry.path))
                            .copied()
                            .filter(|new| {
                                p.index
                                    .by_id
                                    .get(new)
                                    .and_then(|row| p.entries.get(*row))
                                    .is_some_and(|entry| {
                                        matches!(
                                            entry.kind,
                                            EntryKind::Directory | EntryKind::DirectoryLink
                                        )
                                    })
                            });
                        match carried {
                            Some(new) => {
                                p.folder_presence.order.push_back(new);
                                p.folder_presence.stale.insert(new);
                                if let Some(previous) = p.folder_presence.values.insert(new, value)
                                {
                                    self.retired.push(Box::new(previous));
                                }
                            }
                            None => self.retired.push(Box::new(value)),
                        }
                    }
                    p.folder_presence
                        .order
                        .retain(|id| p.folder_presence.values.contains_key(id));
                    self.retired.push(Box::new(root));
                }
                self.retired.push(Box::new(old));
                p.folder_presence.root = Some(TreeRootSnapshot {
                    pane: side,
                    navigation: NavigationId(p.generation),
                    entries: p.entries.clone(),
                    index: p.index.clone(),
                });
            }
            let (first, end) = p.tree.viewport;
            let first = first.saturating_sub(p.parent_offset()).min(p.entries.len());
            let end = end
                .saturating_sub(p.parent_offset())
                .min(p.entries.len())
                .min(first.saturating_add(FolderPresenceRequest::MAX_VISIBLE));
            let visible: Vec<_> = p.entries[first..end.max(first)]
                .iter()
                .filter(|entry| {
                    matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink)
                })
                .map(|entry| entry.id)
                .collect();
            if visible != p.folder_presence.viewport {
                if let Some((request, _)) = p.folder_presence.pending.take() {
                    request.cancel.cancel();
                    self.retired.push(Box::new(request));
                }
                p.folder_presence.viewport = visible;
            }
            if p.folder_presence.pending.is_none() {
                let unknown: Vec<_> = p
                    .folder_presence
                    .viewport
                    .iter()
                    .filter(|id| {
                        !p.folder_presence.values.contains_key(id)
                            || p.folder_presence.stale.contains(id)
                    })
                    .copied()
                    .collect();
                if !unknown.is_empty()
                    && let Some(revision) = p.folder_presence.revision.0.checked_add(1)
                {
                    p.folder_presence.revision = FolderPresenceRevision(revision);
                    let request = Arc::new(FolderPresenceRequest {
                        root: p.folder_presence.root.clone().expect("current flat root"),
                        revision: p.folder_presence.revision,
                        visible: unknown,
                        cancel: Cancellation::default(),
                    });
                    p.folder_presence.pending = Some((request, false));
                }
            }
            if let Some((request, sent)) = &mut p.folder_presence.pending
                && !*sent
            {
                *sent = send(Command::ProbeFolderPresence(request.clone()));
            }
        }
    }
    pub(super) fn apply_folder_presence(&mut self, result: Box<FolderPresenceSnapshot>) {
        let p = &mut self.panes[result.root.pane.index()];
        let valid = !p.loading
            && p.tree_view().is_none()
            && p.root_disclosure_available()
            && p.folder_presence.same_root(p)
            && result.values.len() <= FolderPresenceRequest::MAX_VISIBLE
            && p.folder_presence
                .pending
                .as_ref()
                .is_some_and(|(request, sent)| {
                    *sent
                        && !request.cancel.is_cancelled()
                        && request.revision == result.revision
                        && request.root.same_snapshot(&result.root)
                        && result.values.len() == request.visible.len()
                        && result
                            .values
                            .iter()
                            .all(|(id, _)| request.visible.contains(id))
                });
        if valid
            && result
                .values
                .iter()
                .map(|(id, _)| *id)
                .collect::<HashSet<_>>()
                .len()
                == result.values.len()
        {
            for (id, value) in result.values.iter() {
                if !p.folder_presence.values.contains_key(id) {
                    while p.folder_presence.values.len() >= CACHE_ROWS {
                        let Some(old) = p.folder_presence.order.pop_front() else {
                            break;
                        };
                        p.folder_presence.stale.remove(&old);
                        self.retired
                            .push(Box::new(p.folder_presence.values.remove(&old)));
                    }
                    p.folder_presence.order.push_back(*id);
                }
                p.folder_presence.stale.remove(id);
                if let Some(previous) = p.folder_presence.values.insert(*id, value.clone()) {
                    self.retired.push(Box::new(previous));
                }
            }
            self.retired
                .push(Box::new(p.folder_presence.pending.take()));
        }
        self.retired.push(Box::new(result));
    }
}
