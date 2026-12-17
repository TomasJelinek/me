//! A re-read of the folder whose rows a pane shows: a Refresh after a watch
//! hint, a finished operation or an explicit reload. The UI keeps showing its
//! rows until the listing commits, so no row batches stream to it. Entries of
//! a shown path and kind keep their identity, locale keys and localized
//! metadata, and the new rows are described as edits of the shown rows
//! (`Event::ListingChanges`), so the UI updates only the rows that changed.

use crate::find_worker::localize_metadata;
use midnight_core::{Entry, EntryId, EntryKind, EntryMetadata, LocaleService, RowEdit};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

/// Edits that touch more rows than this replace the rows instead: one model
/// reset is then cheaper than notifying each row, and the change is no longer
/// "a few rows".
const MAX_EDITED_ROWS: usize = 256;

/// The rows a pane shows for the folder that is listed again.
pub(crate) struct Shown<'a> {
    by_path: HashMap<&'a Path, &'a Entry>,
}

impl<'a> Shown<'a> {
    pub(crate) fn new(rows: &'a [Entry]) -> Self {
        let by_path = rows
            .iter()
            .map(|entry| (entry.path.as_path(), entry))
            .collect();
        Self { by_path }
    }

    /// The shown entry that `entry` continues: the same path and kind.
    fn entry(&self, entry: &Entry) -> Option<&Entry> {
        self.by_path
            .get(entry.path.as_path())
            .copied()
            .filter(|shown| shown.kind == entry.kind)
    }
}

/// Gives each entry a re-read finds the identity of the shown entry it
/// continues, and remembers the identities the listing read, which are
/// restored when an adopted identity is not unique (a provider may number
/// entries independently of earlier listings).
#[derive(Default)]
pub(crate) struct Adoption {
    read: Vec<EntryId>,
    adopted: Vec<EntryId>,
    new: HashSet<EntryId>,
}

impl Adoption {
    /// Completes `entry` with `metadata` read now (or keeps what the listing
    /// read when it is `None`). Keep the provider's new row and reuse only the
    /// shown identity, locale keys and, for unchanged metadata, localized time.
    pub(crate) fn adopt(
        &mut self,
        shown: &Shown,
        entry: &mut Entry,
        metadata: Option<EntryMetadata>,
        locale: Option<&dyn LocaleService>,
    ) {
        self.read.push(entry.id);
        if let Some(metadata) = metadata {
            entry.metadata = metadata;
        }
        if let Some(previous) = shown.entry(entry) {
            entry.id = previous.id;
            entry.reuse_name_keys(previous);
            self.adopted.push(entry.id);
            if same_metadata(previous, &entry.metadata) {
                entry.metadata.localized_modified = previous.metadata.localized_modified.clone();
                return;
            }
        } else {
            self.new.insert(entry.id);
        }
        localize_metadata(&mut entry.metadata, locale);
    }

    /// Whether `entries` (adopted in order) keep the adopted identities.
    /// Otherwise every entry gets back the identity the listing read.
    pub(crate) fn finish(self, entries: &mut [Entry]) -> bool {
        if self.new.is_empty() || self.adopted.iter().all(|id| !self.new.contains(id)) {
            return true;
        }
        for (entry, id) in entries.iter_mut().zip(self.read) {
            entry.id = id;
        }
        false
    }
}

/// Whether `metadata` read now shows what `shown` shows. Directory lengths are
/// not compared: a listing replaces them with computed folder totals.
fn same_metadata(shown: &Entry, metadata: &EntryMetadata) -> bool {
    let directory = matches!(shown.kind, EntryKind::Directory | EntryKind::DirectoryLink);
    let old = &shown.metadata;
    (directory || old.size == metadata.size)
        && old.modified == metadata.modified
        && old.compression == metadata.compression
        && old.native_attributes == metadata.native_attributes
        && old.unix_mode == metadata.unix_mode
}

/// The rows `before` and `after` show the same entry the same way.
fn same_row(before: &Entry, after: &Entry) -> bool {
    before.kind == after.kind
        && before.metadata == after.metadata
        && before.display_name == after.display_name
        // Empty edits let the publisher reuse the old rows. Never restore an
        // obsolete sort key when a refresh did not move its row.
        && before.sort_facts() == after.sort_facts()
}

/// Edits that turn the sorted rows `before` into the sorted rows `after`,
/// matching rows by identity and path; `None` beyond `MAX_EDITED_ROWS`. A row that
/// moved is removed and added again, so a move costs two edits in either
/// direction.
pub(crate) fn row_edits(before: &[Entry], after: &[Entry]) -> Option<Vec<RowEdit>> {
    fn key(entry: &Entry) -> (EntryId, &Path) {
        (entry.id, entry.path.as_path())
    }
    fn locate(entries: &[Entry], start: usize, target: &Entry) -> Option<usize> {
        entries[start..]
            .iter()
            .position(|entry| key(entry) == key(target))
            .map(|offset| start + offset)
    }
    // Index compact IDs. A provider can recycle an ID across listings, so
    // check the path at the candidate position before treating it as a move.
    fn rows(entries: &[Entry], start: usize) -> HashMap<EntryId, usize> {
        entries[start..]
            .iter()
            .enumerate()
            .map(|(row, entry)| (entry.id, start + row))
            .collect()
    }
    if before.len().abs_diff(after.len()) > MAX_EDITED_ROWS {
        return None;
    }
    // Equal listings, metadata-only changes and edits at the end need no
    // position maps. Once the first keys diverge, only the tails can move.
    let mut positions = None;
    let mut edits = Edits::default();
    let (mut old, mut new) = (0, 0);
    loop {
        match (before.get(old), after.get(new)) {
            (None, None) => break,
            (Some(shown), Some(listed)) if key(shown) == key(listed) => {
                if !same_row(shown, listed) {
                    edits.push(RowEdit::Changed { row: new });
                }
                old += 1;
                new += 1;
            }
            (Some(_), None) => {
                edits.remove(new);
                old += 1;
            }
            (None, Some(_)) => {
                edits.add(new);
                new += 1;
            }
            (Some(shown), Some(listed)) => {
                // A single insertion, deletion or move is cheaper to locate
                // directly. Bound the scans by the four edits of a swap. For
                // further mismatches, index only the still-unmatched tails.
                let (down, up) = if edits.rows < 4 {
                    (locate(after, new, shown), locate(before, old, listed))
                } else {
                    let (before_rows, after_rows) =
                        positions.get_or_insert_with(|| (rows(before, old), rows(after, new)));
                    // Positions behind the cursors have already been consumed.
                    (
                        after_rows
                            .get(&shown.id)
                            .copied()
                            .filter(|&row| row >= new && after[row].path == shown.path),
                        before_rows
                            .get(&listed.id)
                            .copied()
                            .filter(|&row| row >= old && before[row].path == listed.path),
                    )
                };
                // Remove a missing row or add a new one. For a move, edit the
                // row that jumped further. A tie removes the shown row first.
                let remove = match (down, up) {
                    (None, _) => true,
                    (_, None) => false,
                    (Some(down), Some(up)) => down - new >= up - old,
                };
                if remove {
                    edits.remove(new);
                    old += 1;
                } else {
                    edits.add(new);
                    new += 1;
                }
            }
        }
        if edits.rows > MAX_EDITED_ROWS {
            return None;
        }
    }
    Some(edits.edits)
}

/// Edits with consecutive removals and additions merged, and how many rows
/// they touch.
#[derive(Default)]
struct Edits {
    edits: Vec<RowEdit>,
    rows: usize,
}

impl Edits {
    fn push(&mut self, edit: RowEdit) {
        self.rows += 1;
        self.edits.push(edit);
    }

    fn remove(&mut self, at: usize) {
        self.rows += 1;
        if let Some(RowEdit::Removed { row, count }) = self.edits.last_mut()
            && *row == at
        {
            *count += 1;
        } else {
            self.edits.push(RowEdit::Removed { row: at, count: 1 });
        }
    }

    fn add(&mut self, at: usize) {
        self.rows += 1;
        if let Some(RowEdit::Added { row, count }) = self.edits.last_mut()
            && *row + *count == at
        {
            *count += 1;
        } else {
            self.edits.push(RowEdit::Added { row: at, count: 1 });
        }
    }
}

#[cfg(test)]
#[path = "listing_refresh_tests.rs"]
mod tests;
