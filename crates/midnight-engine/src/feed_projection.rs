//! Project the virtual search folder into a panel view on a bounded worker.
use crate::search_results::{SearchResults, charge, check, invalid};
use midnight_core::*;
use midnight_platform_common::filter::CompiledPanelFilter;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub(crate) fn project(
    request: &FindFeedProjectionRequest,
    locale: Option<&dyn LocaleService>,
    native: Option<&dyn FindService>,
) -> Result<FindFeedProjection, FsError> {
    check(request)?;
    let limits = FindLimits::default();
    if request.entries.len() > limits.max_results
        || request.visible.len() > request.entries.len()
        || request.visible.len() != request.selected.len()
        || request.removed.len() > 64
    {
        return Err(invalid(
            "Search result projection exceeds its row or selection bounds.",
        ));
    }
    let mut bytes = 0usize;
    let mut source = HashMap::with_capacity(request.entries.len());
    let mut paths = HashSet::with_capacity(request.entries.len());
    for entry in request.entries.iter() {
        check(request)?;
        charge(&mut bytes, entry)?;
        if entry.native_path().is_none()
            || !valid_find_path(&entry.path)
            || !matches!(entry.kind, EntryKind::File | EntryKind::Directory)
            || entry.id.0 == 0
            || source.insert(entry.id, entry).is_some()
            || !paths.insert(&entry.path)
        {
            return Err(invalid(
                "Search results exceed the native identity or retained byte budget.",
            ));
        }
    }
    if let Some((old, new)) = &request.renamed
        && (!paths.contains(old)
            || old.file_name().is_none()
            || new.file_name().is_none()
            || new.as_os_str().as_encoded_bytes().contains(&0)
            || old.parent() != new.parent())
    {
        return Err(invalid(
            "A result can only be renamed within its original folder.",
        ));
    }
    drop(paths);
    let mut selected = HashMap::with_capacity(request.visible.len());
    for (entry, mark) in request.visible.iter().zip(request.selected.iter()) {
        check(request)?;
        if !source
            .get(&entry.id)
            .is_some_and(|source| source.path == entry.path)
            || selected.insert(entry.id, *mark).is_some()
        {
            return Err(invalid(
                "The visible search result snapshot no longer matches its source.",
            ));
        }
    }
    drop(source);
    let filter = CompiledPanelFilter::new(&request.options.filter)
        .map_err(|diagnostic| invalid(&diagnostic.message))?;
    let mask = request
        .mask
        .as_ref()
        .map(|mask| crate::mask_selection::compile(mask).map_err(|message| invalid(&message)))
        .transpose()?;
    let all_entries = SearchResults { native, locale }.read_directory(request)?;
    // Reuse Find's locale ordering and aggregate 16 MiB key budget. These temporary
    // identities are positions for ordering only; output keeps each original EntryId.
    let mut matched = Vec::new();
    let mut ordering = Vec::new();
    for entry in all_entries.iter() {
        check(request)?;
        if (!request.options.show_hidden && crate::hidden_entries::is_hidden(entry))
            || !filter.matches_entry(entry)
        {
            continue;
        }
        matched.push(entry);
        let mut metadata = entry.metadata.clone();
        // A folder orders by its calculated total; a native folder length is none.
        if matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink) {
            metadata.size =
                if request.refresh || request.renamed.is_some() || !request.removed.is_empty() {
                    None
                } else {
                    request.folder_sizes.get(&entry.id).copied()
                };
        }
        ordering.push(Arc::new(FindResult {
            id: FindResultId(ordering.len() as u64 + 1),
            entry: FindEntry {
                path: entry.path.clone(),
                kind: entry.kind,
                metadata,
                identity: TransferIdentity {
                    device: 0,
                    object: [0; 16],
                },
                revision: FindRevision([0; 6]),
            },
            duplicate_group: None,
            duplicate_group_size: 0,
            archive: None,
        }));
    }
    let order = crate::find_sort::order(
        &ordering,
        request.options.sort,
        request.id,
        locale,
        &request.cancel,
        &mut crate::find_sort::KeyCache::default(),
    )?;
    let query = unicase::UniCase::unicode(&request.options.query).to_folded_case();
    let mut matches = Vec::new();
    let mut entries = Vec::with_capacity(matched.len());
    let mut marks = Vec::with_capacity(matched.len());
    let mut selected_count = 0usize;
    let mut selected_bytes = 0u64;
    for id in order.ids.iter() {
        check(request)?;
        let entry = matched[id.0 as usize - 1];
        if !query.is_empty() {
            match crate::search::entry_prefix_end(entry, &query, &|| request.cancel.is_cancelled())
            {
                Ok(Some(end)) => matches.push((entries.len(), end)),
                Ok(None) if request.options.filter_matches => continue,
                Ok(None) => {}
                Err(()) => return Err(invalid("Quick search cancelled.")),
            }
        }
        let mut mark = selected.get(&entry.id).copied().unwrap_or(false);
        if selected.contains_key(&entry.id)
            && let (Some(mask), Some(matcher)) = (&request.mask, &mask)
            && mask.includes(entry.kind == EntryKind::Directory)
            && matcher.selects_entry(entry)
        {
            mark = mask.select;
        }
        if mark {
            selected_count += 1;
            if entry.kind == EntryKind::File {
                selected_bytes = selected_bytes.saturating_add(entry.metadata.size.unwrap_or(0));
            }
        }
        entries.push(entry.clone());
        marks.push(mark);
    }
    check(request)?;
    let index = Arc::new(DirectoryIndex::from_entries(&entries));
    let cursor = request
        .cursor
        .and_then(|id| index.by_id.get(&id).copied())
        .unwrap_or(0);
    Ok(FindFeedProjection {
        all_entries,
        entries: entries.into(),
        index,
        selected: Arc::new(marks),
        selected_count,
        selected_bytes,
        cursor,
        matches: matches.into(),
    })
}

#[cfg(test)]
#[path = "feed_projection_tests.rs"]
mod tests;
