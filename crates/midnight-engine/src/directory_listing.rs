//! A pane's directory listing on the blocking pool: the native read with its
//! authorized retry and navigation fallback, the streamed row batches, and the
//! publication of the sorted, localized snapshot that the pane then shows.
use super::*;
use std::path::Path;

pub(super) struct ListingTask {
    pub(super) elevated: Option<Arc<dyn midnight_core::ElevatedDirectoryService>>,
    /// The authorization service, when this navigation may offer an authorized retry.
    pub(super) offer_elevation: Option<Arc<dyn midnight_core::ElevatedDirectoryService>>,
    pub(super) denied_navigations: elevation::DeniedNavigations,
    /// The panes' authorization sessions (`authorized_sessions`).
    pub(super) sessions: authorized_sessions::AuthorizedSessions,
    pub(super) navigation_fallback: Option<Arc<dyn midnight_core::NavigationFallbackService>>,
    pub(super) selection_stream: streaming_selection::StreamingSelections,
    pub(super) filesystem: Arc<dyn FileSystem>,
    pub(super) locale: Option<Arc<dyn midnight_core::LocaleService>>,
    /// Reads creation times and link targets for a sort by them (`read_sort_facts`).
    pub(super) desktop: Option<Arc<dyn DesktopServices>>,
    pub(super) outbox: Outbox,
    pub(super) pane: PaneId,
    pub(super) navigation: NavigationId,
    pub(super) path: PathBuf,
    pub(super) sort: SortSpec,
    pub(super) cancel: Cancellation,
    pub(super) icons: mpsc::Sender<IconKey>,
    pub(super) snapshots: Snapshots,
    pub(super) source: Option<CommittedSnapshot>,
    /// Hidden entries the re-sorted `source` listing left out.
    pub(super) source_hidden: usize,
    /// Leave hidden entries out of this listing (`hidden_entries`).
    pub(super) hide_hidden: bool,
    /// The rows the UI shows for `path`, listed again in place
    /// (`listing_refresh`).
    pub(super) shown: Option<Arc<[Entry]>>,
    pub(super) continued_sizes: Option<SharedSizes>,
    /// Told when the listing has read its first entry (`Reporter::listing_read`).
    pub(super) watch: Option<watch::Reporter>,
}

pub(super) fn list_directory(task: ListingTask) {
    let ListingTask {
        elevated,
        offer_elevation,
        denied_navigations,
        sessions,
        navigation_fallback,
        selection_stream,
        filesystem,
        locale,
        desktop,
        outbox,
        pane,
        navigation,
        path,
        sort,
        cancel,
        icons,
        snapshots,
        source,
        source_hidden,
        hide_hidden,
        shown,
        continued_sizes,
        watch,
    } = task;
    if let Some(source) = source {
        // Cloned straight into the new snapshot's one allocation: no second copy of
        // the rows through a Vec, nor both buffers held at once.
        let entries: Arc<[Entry]> = source.entries.iter().cloned().collect();
        publish_listing(
            &outbox,
            &snapshots,
            locale.as_deref(),
            desktop.as_deref(),
            pane,
            sort,
            &cancel,
            CommittedSnapshot {
                navigation,
                path,
                entries,
                sizes: source.sizes,
            },
            None,
            source_hidden,
        );
        return;
    }
    // A re-read of shown rows streams no batches: the UI keeps its rows until
    // the listing commits, and gets the change as row edits.
    let shown = shown.filter(|_| elevated.is_none());
    let quiet = shown.is_some();
    let mut icon_types = std::collections::HashSet::new();
    let mut entries = Vec::new();
    let mut batch = Vec::with_capacity(BATCH_SIZE);
    // What the authorization helper reads, this process may not: its folder is
    // never subscribed or checked (`watch::Controller::authorized_listing_started`,
    // `Reporter::listing_authorized`).
    let authorized = std::cell::Cell::new(false);
    let mut watch = watch.filter(|_| elevated.is_none());
    let done = watch.clone();
    let mut hidden = 0_usize;
    let mut emit = |mut entry: Entry| {
        if cancel.is_cancelled() {
            return false;
        }
        // The folder is readable: the pane's watch may subscribe it while the
        // rest is listed.
        if !authorized.get()
            && let Some(watch) = watch.take()
        {
            watch.listing_read(pane, navigation);
        }
        if hide_hidden && hidden_entries::is_hidden(&entry) {
            hidden += 1;
            return true;
        }
        if icon_types.len() < 128 {
            let key = IconKey::for_entry(&entry);
            if icon_types.insert(key.clone()) {
                let _ = icons.try_send(key);
            }
        }
        if quiet {
            // Adoption localizes only entries whose metadata changed.
            entries.push(entry);
            return true;
        }
        localize_metadata(&mut entry.metadata, locale.as_deref());
        entries.push(entry.clone());
        batch.push(entry);
        if batch.len() == BATCH_SIZE {
            selection_stream.append(pane, navigation, &path, &batch);
            return outbox.blocking_send(
                Event::EntriesBatch {
                    pane,
                    navigation,
                    entries: std::mem::replace(&mut batch, Vec::with_capacity(BATCH_SIZE)),
                },
                &cancel,
            );
        }
        true
    };
    let result = authorized_sessions::Reader {
        elevated: elevated.as_deref(),
        filesystem: filesystem.as_ref(),
        sessions: &sessions,
        pane,
        navigation,
        authorized: &authorized,
    }
    .read(&path, &cancel, &mut emit);
    if cancel.is_cancelled() {
        return;
    }
    let authorized = authorized.get();
    // Before the rows are published: the pane's watch checks them once shown
    // if its subscription took effect only after this. Rows that the pane's
    // authorization session read are marked instead, and so is the UI's request.
    if let (Ok(()), Some(done)) = (&result, &done) {
        if !authorized {
            done.listing_done(pane, navigation);
        } else {
            done.listing_authorized(pane, navigation);
        }
    }
    if result.is_ok()
        && authorized
        && elevated.is_none()
        && !outbox.blocking_send(Event::ListingAuthorized { pane, navigation }, &cancel)
    {
        return;
    }
    if let Err(error) = result {
        listing_failed(&snapshots, pane, navigation);
        // Checked before the failure is reported, so that the notice states at once whether
        // the retry can ask for permission. The service caches the answer.
        let availability = offer_elevation
            .as_ref()
            .filter(|_| {
                error.kind == std::io::ErrorKind::PermissionDenied
                    && path.is_absolute()
                    && !authorized
            })
            .map(|service| service.availability());
        if let Some(availability) = availability
            && denied_navigations.record(
                pane,
                navigation,
                &path,
                sort,
                availability == midnight_core::ElevationAvailability::Available,
            )
        {
            let available = availability == midnight_core::ElevationAvailability::Available;
            if outbox.blocking_send(
                Event::ListingFailed {
                    pane,
                    navigation,
                    error,
                },
                &cancel,
            ) && outbox.blocking_send(
                Event::DirectoryElevationAvailable {
                    pane,
                    navigation,
                    path: path.clone(),
                    availability,
                },
                &cancel,
            ) && available
                // Where a link leads, when this account may resolve it: the consent covers
                // the target, which the notice names before the user gives it.
                && let Some(target) = link_target(&path)
            {
                outbox.blocking_send(
                    Event::DirectoryElevationTarget {
                        pane,
                        navigation,
                        path,
                        target,
                    },
                    &cancel,
                );
            }
            return;
        }
        // A path that names a file: the path bar shows that file in its folder.
        if !authorized
            && !not_a_folder::report(
                filesystem.as_ref(),
                &outbox,
                (pane, navigation),
                &path,
                &error,
                &cancel,
            )
        {
            return;
        }
        let event = match navigation_fallback::next_path(
            &path,
            &error,
            if authorized {
                None
            } else {
                navigation_fallback.as_deref()
            },
            &cancel,
        ) {
            Ok(Some(path)) => Event::ListingFallback {
                pane,
                navigation,
                path,
                error,
            },
            Ok(None) => Event::ListingFailed {
                pane,
                navigation,
                error,
            },
            Err(error) => Event::ListingFailed {
                pane,
                navigation,
                error,
            },
        };
        outbox.blocking_send(event, &cancel);
        return;
    }
    if !quiet {
        selection_stream.append(pane, navigation, &path, &batch);
    }
    if !batch.is_empty()
        && !outbox.blocking_send(
            Event::EntriesBatch {
                pane,
                navigation,
                entries: batch,
            },
            &cancel,
        )
    {
        return;
    }

    let mut metadata = Vec::with_capacity(BATCH_SIZE);
    let lookup = shown.as_deref().map(listing_refresh::Shown::new);
    let mut adoption = listing_refresh::Adoption::default();
    for entry in &mut entries {
        if cancel.is_cancelled() {
            return;
        }
        let complete = authorized || filesystem.listing_metadata_complete(entry);
        if let Some(shown) = &lookup {
            let value = if complete {
                None
            } else {
                filesystem.entry_metadata(&entry.path).ok()
            };
            adoption.adopt(shown, entry, value, locale.as_deref());
            continue;
        }
        if complete {
            continue;
        }
        // A file can disappear or become unreadable while the directory is open.
        // Its name remains useful; unknown metadata is not presented as zero.
        if let Ok(mut value) = filesystem.entry_metadata(&entry.path) {
            localize_metadata(&mut value, locale.as_deref());
            entry.metadata = value.clone();
            metadata.push((entry.id, value));
        }
        if metadata.len() == BATCH_SIZE
            && !outbox.blocking_send(
                Event::MetadataBatch {
                    pane,
                    navigation,
                    entries: std::mem::replace(&mut metadata, Vec::with_capacity(BATCH_SIZE)),
                },
                &cancel,
            )
        {
            return;
        }
    }
    if !metadata.is_empty()
        && !outbox.blocking_send(
            Event::MetadataBatch {
                pane,
                navigation,
                entries: metadata,
            },
            &cancel,
        )
    {
        return;
    }
    if cancel.is_cancelled() {
        return;
    }
    drop(lookup);
    let base = shown.filter(|_| adoption.finish(&mut entries));
    if quiet {
        selection_stream.append(pane, navigation, &path, &entries);
    }
    publish_listing(
        &outbox,
        &snapshots,
        locale.as_deref(),
        desktop.as_deref(),
        pane,
        sort,
        &cancel,
        CommittedSnapshot {
            navigation,
            path,
            entries: Arc::from(entries),
            sizes: continued_sizes.unwrap_or_else(|| Arc::new(Mutex::new(HashMap::new()))),
        },
        base,
        hidden,
    );
}

/// Where the folder `path` leads when a link on its way leads elsewhere: its canonical
/// path in the panes' own spelling, or None when that is `path` itself. Windows answers
/// with a verbatim path (`\\?\C:\…`, `\\?\UNC\…`), which loses its prefix where the plain
/// spelling names the same folder, and its names compare without regard to case.
fn link_target(path: &Path) -> Option<PathBuf> {
    let target = plain_spelling(std::fs::canonicalize(path).ok()?);
    (!same_folder_spelling(&target, path)).then_some(target)
}

/// The plain spelling of a verbatim drive or UNC path whose every name Win32 keeps as
/// written; any other path as given.
#[cfg(windows)]
fn plain_spelling(path: PathBuf) -> PathBuf {
    use std::path::{Component, Prefix};
    let mut components = path.components();
    let mut plain = match components.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::VerbatimDisk(letter) => PathBuf::from(format!("{}:\\", char::from(letter))),
            Prefix::VerbatimUNC(server, share) => {
                let mut plain = std::ffi::OsString::from(r"\\");
                plain.push(server);
                plain.push(r"\");
                plain.push(share);
                plain.push(r"\");
                PathBuf::from(plain)
            }
            _ => return path,
        },
        _ => return path,
    };
    for component in components {
        match component {
            Component::RootDir => {}
            Component::Normal(name)
                if name
                    .to_str()
                    .is_some_and(midnight_core::is_windows_file_name) =>
            {
                plain.push(name);
            }
            _ => return path,
        }
    }
    plain
}

#[cfg(not(windows))]
fn plain_spelling(path: PathBuf) -> PathBuf {
    path
}

/// Whether two spellings name the same folder; on Windows, names differing only in case do.
#[cfg(windows)]
fn same_folder_spelling(left: &Path, right: &Path) -> bool {
    let folded = |path: &Path| -> Vec<String> {
        path.components()
            .map(|component| component.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    folded(left) == folded(right)
}

#[cfg(not(windows))]
fn same_folder_spelling(left: &Path, right: &Path) -> bool {
    left == right
}

#[expect(
    clippy::too_many_arguments,
    reason = "the publication context of one listing task"
)]
pub(crate) fn publish_listing(
    outbox: &Outbox,
    snapshots: &Snapshots,
    locale: Option<&dyn midnight_core::LocaleService>,
    desktop: Option<&dyn DesktopServices>,
    pane: PaneId,
    sort: SortSpec,
    cancel: &Cancellation,
    mut snapshot: CommittedSnapshot,
    // The rows the UI shows for this folder, which the listing is described
    // as edits of (`Event::ListingChanges`).
    base: Option<Arc<[Entry]>>,
    // Hidden entries this listing left out (`DirectoryIndex::hidden`).
    hidden: usize,
) {
    if cancel.is_cancelled() {
        return;
    }
    // Folders sort by their finished calculated totals, partial ones included
    // (`FolderSize::sort_bytes`); only exact totals become a folder's shown length.
    let mut folder_sort_sizes = HashMap::new();
    {
        let sizes = snapshot
            .sizes
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for entry in Arc::make_mut(&mut snapshot.entries) {
            if cancel.is_cancelled() {
                return;
            }
            if matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink) {
                let size = sizes.get(&entry.path);
                // Native directory-entry lengths are not recursive totals.
                entry.metadata.size = size
                    .filter(|size| size.finished && size.errors == 0)
                    .map(|size| size.bytes);
                if sort.column == midnight_core::SortColumn::Size
                    && let Some(bytes) = size.and_then(FolderSize::sort_bytes)
                {
                    folder_sort_sizes.insert(entry.id, bytes);
                }
            }
        }
    }
    if let Some(locale) = locale
        && let Err(error) =
            midnight_core::prepare_sort_keys(Arc::make_mut(&mut snapshot.entries), locale, cancel)
    {
        if !cancel.is_cancelled() {
            listing_failed(snapshots, pane, snapshot.navigation);
            outbox.blocking_send(
                Event::ListingFailed {
                    pane,
                    navigation: snapshot.navigation,
                    error,
                },
                cancel,
            );
        }
        return;
    }
    if let Some(desktop) = desktop
        && !read_sort_facts(
            Arc::make_mut(&mut snapshot.entries),
            &snapshot.path,
            sort.column,
            desktop,
            cancel,
        )
    {
        return;
    }
    sort_entries_with_sizes(Arc::make_mut(&mut snapshot.entries), sort, |entry| {
        if matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink) {
            folder_sort_sizes.get(&entry.id).copied()
        } else {
            entry.metadata.size
        }
    });
    if cancel.is_cancelled() {
        return;
    }
    let changes = base.and_then(|base| {
        let edits = listing_refresh::row_edits(&base, &snapshot.entries)?;
        Some((base, edits))
    });
    if let Some((base, edits)) = &changes
        && edits.is_empty()
    {
        // Nothing the UI shows changed: it keeps the very same rows.
        snapshot.entries = base.clone();
    }
    let index = Arc::new(midnight_core::DirectoryIndex {
        hidden,
        ..midnight_core::DirectoryIndex::from_entries(&snapshot.entries)
    });
    let navigation = snapshot.navigation;
    let entries = snapshot.entries.clone();
    let retired_root = {
        let mut cached = snapshots.lock().unwrap_or_else(|error| error.into_inner());
        if cancel.is_cancelled() {
            return;
        }
        let retired = cached[pane.index()].remember_native_tree_root(
            midnight_core::TreeRootSnapshot {
                pane,
                navigation,
                entries: entries.clone(),
                index: index.clone(),
            },
            snapshot.path.clone(),
        );
        cached[pane.index()].archive = None;
        cached[pane.index()].network_navigation = None;
        cached[pane.index()].network = None;
        cached[pane.index()].committed = Some(snapshot);
        cached[pane.index()].committed_hidden = hidden;
        cached[pane.index()].pending = None;
        retired
    };
    drop(retired_root);
    if let Some((base, edits)) = changes
        && !edits.is_empty()
        && !outbox.blocking_send(
            Event::ListingChanges {
                pane,
                navigation,
                base,
                edits: edits.into(),
            },
            cancel,
        )
    {
        return;
    }
    outbox.blocking_send(
        Event::ListingFinished {
            pane,
            navigation,
            entries,
            index,
        },
        cancel,
    );
}

/// Read what a sort by creation time or link target compares, once per native entry:
/// rows cloned from an earlier sort keep what was read for them. Windows lists a folder's
/// creation times in one pass (`folder_creation_times`); elsewhere each entry is asked.
/// A value that cannot be read sorts last. False when cancelled.
pub(crate) fn read_sort_facts(
    entries: &mut [Entry],
    folder: &Path,
    column: midnight_core::SortColumn,
    desktop: &dyn DesktopServices,
    cancel: &Cancellation,
) -> bool {
    use midnight_core::{SortColumn, SortFacts};
    let unread = |entry: &Entry| {
        // A non-link has no target by definition. Leave its shared keys alone.
        (column == SortColumn::Created
            || matches!(entry.kind, EntryKind::DirectoryLink | EntryKind::Symlink))
            && entry.native_path().is_some()
            && entry.sort_facts().is_none_or(|facts| match column {
                SortColumn::Created => facts.created.is_none(),
                _ => facts.link_target.is_none(),
            })
    };
    if !column.needs_sort_facts() || !entries.iter().any(unread) {
        return true;
    }
    let folder_times = if column == SortColumn::Created {
        desktop.folder_creation_times(folder, cancel)
    } else {
        None
    };
    for entry in entries.iter_mut() {
        if cancel.is_cancelled() {
            return false;
        }
        if !unread(entry) {
            continue;
        }
        let Some(path) = entry.native_path() else {
            continue;
        };
        let mut facts = entry
            .sort_facts()
            .cloned()
            .unwrap_or_else(SortFacts::default);
        if column == SortColumn::Created {
            facts.created = Some(match &folder_times {
                Some(times) => times.get(&entry.name).copied(),
                None => desktop.creation_time(path).ok().flatten(),
            });
        } else {
            facts.link_target = Some(desktop.read_link_target(path).ok().flatten());
        }
        entry.set_sort_facts(facts);
    }
    !cancel.is_cancelled()
}

#[cfg(test)]
#[path = "sort_facts_tests.rs"]
mod sort_facts_tests;
