//! A session-only filesystem with one flat directory of captured Find results.
//! Entries retain native addresses, so unrelated folders may contribute the same
//! basename. There is no synthetic directory path to pass to native services.
//! Sorting, filtering and changing marks reuse the immutable snapshot without I/O.
use midnight_core::*;
use std::{collections::HashSet, io, path::Path, sync::Arc};

pub(super) struct SearchResults<'a> {
    pub(super) native: Option<&'a dyn FindService>,
    pub(super) locale: Option<&'a dyn LocaleService>,
}

pub(super) fn invalid(message: &str) -> FsError {
    FsError::from_io(
        "project search results",
        Path::new(""),
        io::Error::new(io::ErrorKind::InvalidInput, message),
    )
}

pub(super) fn check(request: &FindFeedProjectionRequest) -> Result<(), FsError> {
    if request.cancel.is_cancelled() {
        return Err(FsError::from_io(
            "project search results",
            Path::new(""),
            io::Error::new(
                io::ErrorKind::Interrupted,
                "Search result projection cancelled.",
            ),
        ));
    }
    Ok(())
}

/// A folder rename may lengthen every descendant. Apply the same retained-byte
/// limit both to the captured directory and to its replacement.
pub(super) fn charge(bytes: &mut usize, entry: &Entry) -> Result<(), FsError> {
    *bytes = bytes
        .saturating_add(std::mem::size_of::<Entry>())
        .saturating_add(entry.path.as_os_str().as_encoded_bytes().len())
        .saturating_add(entry.name.as_encoded_bytes().len())
        .saturating_add(entry.display_name.len());
    if *bytes > FindLimits::default().max_retained_bytes {
        return Err(invalid("Search results exceed the retained byte budget."));
    }
    Ok(())
}

fn removals(request: &FindFeedProjectionRequest) -> Result<HashSet<&Path>, FsError> {
    let limits = FindLimits::default();
    let mut removed = HashSet::new();
    let mut removed_count = 0usize;
    let mut removed_bytes = 0usize;
    for batch in request.removed.iter() {
        removed_count = removed_count.saturating_add(batch.len());
        if removed_count > limits.max_results {
            return Err(invalid("Too many removed search result paths."));
        }
        for path in batch.iter() {
            check(request)?;
            removed_bytes = removed_bytes.saturating_add(path.as_os_str().as_encoded_bytes().len());
            if removed_bytes > limits.max_retained_bytes {
                return Err(invalid("Removed paths exceed the retained byte budget."));
            }
            removed.insert(path.as_path());
        }
    }
    Ok(removed)
}

impl SearchResults<'_> {
    /// Enumerate only the captured set. No search is rerun and no new matching
    /// files are admitted. A provider failure leaves the old snapshot intact.
    pub(super) fn read_directory(
        &self,
        request: &FindFeedProjectionRequest,
    ) -> Result<Arc<[Entry]>, FsError> {
        let mut removed = removals(request)?;
        if !request.refresh && request.renamed.is_none() && removed.is_empty() {
            return Ok(request.entries.clone());
        }
        // Check captured directories before their children. A directory that
        // disappeared or became a link invalidates the entire matching subtree.
        let mut folders: Vec<_> = request
            .entries
            .iter()
            .filter(|entry| entry.kind == EntryKind::Directory)
            .collect();
        if request.refresh || request.renamed.is_some() {
            folders.sort_by_cached_key(|entry| entry.path.components().count());
        }
        let files = request
            .entries
            .iter()
            .filter(|entry| entry.kind == EntryKind::File);
        let mut retained = Vec::with_capacity(request.entries.len());
        let mut bytes = 0;
        for original in folders.into_iter().chain(files) {
            check(request)?;
            if !removed.is_empty() && original.path.ancestors().any(|path| removed.contains(path)) {
                continue;
            }
            let mut moved = None;
            if let Some((old, new)) = &request.renamed {
                if let Ok(tail) = original.path.strip_prefix(old) {
                    let path = if tail.as_os_str().is_empty() {
                        new.clone()
                    } else {
                        new.join(tail)
                    };
                    moved = Some(Entry::new(original.id, path, original.kind));
                } else if original.path.starts_with(new) {
                    // A confirmed overwrite keeps the source row and its marks.
                    continue;
                }
            }
            let read = request.refresh || moved.is_some();
            let mut entry = moved.unwrap_or_else(|| original.clone());
            charge(&mut bytes, &entry)?;
            if read && !self.refresh(&mut entry, request)? {
                if original.kind == EntryKind::Directory {
                    removed.insert(original.path.as_path());
                }
                continue;
            }
            retained.push(entry);
        }
        check(request)?;
        Ok(retained.into())
    }

    /// The native Find provider opens ordinary files and directories without
    /// following final links. A row is a path snapshot, never mutation authority.
    fn refresh(
        &self,
        entry: &mut Entry,
        request: &FindFeedProjectionRequest,
    ) -> Result<bool, FsError> {
        let native = self
            .native
            .ok_or_else(|| invalid("The native search provider is unavailable."))?;
        // Each path may be on different storage. Take one conservative disk
        // share per metadata read, never across the whole directory or sort.
        let gate = midnight_work_budget::shared_io();
        let permit = gate
            .acquire(midnight_work_budget::Admission::Exclusive, || {
                request.cancel.is_cancelled()
            })
            .ok_or_else(|| {
                find_error(
                    &entry.path,
                    io::ErrorKind::Interrupted,
                    "Refreshing search results was cancelled.",
                )
            })?;
        let source = match native.open_find_source(&entry.path, &request.cancel) {
            Ok(source) => source,
            Err(error)
                if matches!(
                    error.kind,
                    io::ErrorKind::NotFound
                        | io::ErrorKind::NotADirectory
                        | io::ErrorKind::Unsupported
                ) =>
            {
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        let current = source.entry();
        if current.path != entry.path {
            return Err(invalid(
                "The native search provider returned an unrelated path.",
            ));
        }
        if current.kind != entry.kind {
            return Ok(false);
        }
        entry.metadata = current.metadata.clone();
        drop(source);
        drop(permit);
        crate::localize_metadata(&mut entry.metadata, self.locale);
        Ok(true)
    }
}
