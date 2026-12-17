//! The result list's selection (`crate::list_selection`), kept by row identity: a finished
//! row by its ID, a listed file by its place in the listing while it waits for its row
//! (its mark then follows it to the row). A new calculation of the same files selects
//! the same files again; any other new run starts with no selection.
use super::*;
use crate::list_selection::{Changed, ListOrder, ListSelection};

/// A finished row's slot: twice its place in the order found (its ID less one).
pub(crate) fn row_slot(id: u64) -> Option<usize> {
    usize::try_from(id.checked_sub(1)?).ok()?.checked_mul(2)
}
/// A listed file's slot while it waits: odd, beside the finished rows' even slots.
pub(crate) fn listed_slot(index: usize) -> Option<usize> {
    index.checked_mul(2)?.checked_add(1)
}

/// Rows a copy can take, by slot: those with a checksum-file line (calculated) and those
/// with a checksum (calculated or verified). A row never changes once it arrives, so it is
/// marked once; how many selected rows a copy takes is then a count of the bits both the
/// selection and these have (`ListSelection::count_in`), not a pass over the rows.
#[derive(Default)]
pub(crate) struct Copyable {
    lines: Vec<u64>,
    hashes: Vec<u64>,
    /// Rows marked so far.
    rows: usize,
}
impl Copyable {
    fn mark(&mut self, row: &ChecksumRow) {
        self.rows += 1;
        let Some(slot) = row_slot(row.id.0) else {
            return;
        };
        let digests = !row.digests.is_empty();
        let line = digests && row.state == ChecksumRowState::Calculated;
        let hash = line
            || digests
                && matches!(
                    row.state,
                    ChecksumRowState::Verified | ChecksumRowState::Mismatch
                );
        for (words, marked) in [(&mut self.lines, line), (&mut self.hashes, hash)] {
            if marked {
                let word = slot / 64;
                if words.len() <= word {
                    words.resize(word + 1, 0);
                }
                words[word] |= 1 << (slot % 64);
            }
        }
    }
}

/// The previous run's selected files, cursor and anchor, by name below its base folder,
/// while a run of the same files lists and reads them again.
pub(crate) struct Carried {
    base: Arc<Path>,
    names: HashSet<Box<Path>>,
    cursor: Option<Box<Path>>,
    anchor: Option<Box<Path>>,
}

/// How a session shows its rows: the rows so far in the order found or of the sort
/// (`sorting`), then the listed files without a row yet.
pub(crate) struct Shown<'a> {
    session: &'a ChecksumSession,
    finished: usize,
    /// Rows numbered from one in the order found (as the worker numbers them): a row's
    /// slot is then found from its place alone.
    dense: bool,
}
impl<'a> Shown<'a> {
    pub(crate) fn new(session: &'a ChecksumSession) -> Self {
        let rows = session.rows();
        let finished = rows.len();
        let dense = finished == 0
            || rows
                .get(finished - 1)
                .is_some_and(|row| row.id.0 == finished as u64);
        Self {
            session,
            finished,
            dense,
        }
    }
}
impl ListOrder for Shown<'_> {
    fn len(&self) -> usize {
        self.finished + self.session.pending_count()
    }
    fn slot_at(&self, index: usize) -> Option<usize> {
        if index < self.finished {
            let place = self.session.sorted.place(index)?;
            if self.dense {
                return place.checked_mul(2);
            }
            return row_slot(self.session.rows().get(place)?.id.0);
        }
        listed_slot(self.session.planned.waiting_index(index - self.finished)?)
    }
    fn index_of(&self, slot: usize) -> Option<usize> {
        let place = slot / 2;
        if slot % 2 == 1 {
            return Some(self.finished + self.session.planned.waiting_position(place)?);
        }
        if self.dense {
            return (place < self.finished)
                .then_some(place)
                .and_then(|place| self.session.sorted.index(place));
        }
        // IDs grow in the order found: search for this one.
        let rows = self.session.rows();
        let id = place as u64 + 1;
        let (mut low, mut high) = (0, self.finished);
        while low < high {
            let middle = low + (high - low) / 2;
            if rows.get(middle)?.id.0 < id {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        rows.get(low)
            .filter(|row| row.id.0 == id)
            .and_then(|_| self.session.sorted.index(low))
    }
    fn slots_in(&self, range: std::ops::Range<usize>, each: &mut dyn FnMut(usize)) {
        let finished_end = range.end.min(self.finished);
        let sorted = self.session.sorted.is_sorted();
        for index in range.start..finished_end {
            let slot = if self.dense && !sorted {
                Some(index * 2)
            } else {
                self.slot_at(index)
            };
            if let Some(slot) = slot {
                each(slot);
            }
        }
        if range.end > self.finished {
            let from = range.start.saturating_sub(self.finished);
            let count = range.end - range.start.max(self.finished);
            for index in self.session.planned.waiting_from(from).take(count) {
                if let Some(slot) = listed_slot(index) {
                    each(slot);
                }
            }
        }
    }
}

impl ChecksumSession {
    pub(crate) fn shown(&self) -> Shown<'_> {
        Shown::new(self)
    }

    /// Change the selection against the rows shown now.
    fn select<T>(&mut self, change: impl FnOnce(&mut ListSelection, &Shown<'_>) -> T) -> T {
        let mut selection = mem::take(&mut self.selection);
        let changed = change(&mut selection, &Shown::new(self));
        self.selection = selection;
        changed
    }
    /// A click on the row shown at `index` (Ctrl `toggle`, Shift `range`).
    pub(crate) fn click_row(&mut self, index: usize, toggle: bool, range: bool) -> Option<Changed> {
        self.select(|selection, shown| selection.click(shown, index, toggle, range))
    }
    /// A cursor key reached the row shown at `index` (Shift `extend`, Ctrl `keep`).
    pub(crate) fn move_cursor(
        &mut self,
        index: usize,
        extend: bool,
        keep: bool,
    ) -> Option<Changed> {
        self.select(|selection, shown| selection.move_to(shown, index, extend, keep))
    }
    /// Space (`advance` false) or Insert (`advance` true).
    pub(crate) fn toggle_cursor(&mut self, advance: bool) -> Option<Changed> {
        self.select(|selection, shown| selection.toggle_cursor(shown, advance))
    }
    /// Ctrl+A.
    pub(crate) fn select_all_rows(&mut self) -> Changed {
        self.select(|selection, shown| selection.select_all(shown))
    }
    /// Ctrl+D.
    pub(crate) fn deselect_all_rows(&mut self) -> Changed {
        self.select(|selection, shown| selection.clear(shown))
    }
    /// Where the cursor's row is shown now.
    pub(crate) fn cursor_row(&self) -> Option<usize> {
        self.selection.cursor_index(&self.shown())
    }
    /// The slot of the row a list callback names by its token: a finished row
    /// ("generation:id") or a listed file ("generation:listed:place") of the shown run.
    pub(crate) fn token_slot(&self, token: &str) -> Option<usize> {
        let (generation, rest) = token.split_once(':')?;
        if generation.parse::<u64>().ok()? != self.generation.0 {
            return None;
        }
        if let Some(place) = rest.strip_prefix("listed:") {
            let place = place.parse::<usize>().ok()?;
            self.planned.waiting_position(place)?;
            return listed_slot(place);
        }
        let id = rest.parse::<u64>().ok()?;
        self.rows().by_id(id)?;
        row_slot(id)
    }
    /// How many selected rows a checksum file takes (calculated ones), and how many have
    /// a checksum to copy (calculated or verified ones): a few word operations over the
    /// selection and the copyable rows' bits, however many rows are selected.
    pub(crate) fn selection_counts(&self) -> (u64, u64) {
        (
            self.selection.count_in(&self.copyable.lines) as u64,
            self.selection.count_in(&self.copyable.hashes) as u64,
        )
    }
    /// The run's rows replaced the streamed ones: mark them unless they are the same.
    pub(super) fn mark_copyable(&mut self) {
        if self.copyable.rows == self.rows().len() {
            return;
        }
        let mut copyable = Copyable::default();
        for row in self.rows().iter() {
            copyable.mark(&row);
        }
        self.copyable = copyable;
    }
    /// A new run starts. Of the same files it selects the same files again, by name, as
    /// it lists and reads them; otherwise the selection, cursor and anchor go.
    pub(super) fn restart_selection(&mut self, same_files: bool) {
        self.carried = same_files.then(|| self.carry()).flatten();
        self.selection.reset();
        self.sorted.clear();
        self.copyable = Copyable::default();
    }
    fn carry(&self) -> Option<Carried> {
        let rows = self.rows();
        let base: Arc<Path> = rows
            .chunks()
            .first()
            .map(|chunk| chunk.base.clone())
            .or_else(|| self.planned.base().map(Arc::from))?;
        let name_of = |slot: usize| -> Option<Box<Path>> {
            if slot.is_multiple_of(2) {
                let row = rows.by_id(slot as u64 / 2 + 1)?;
                (*row.base == *base).then(|| row.name.clone())
            } else {
                self.planned.file(slot / 2).map(|file| file.name.clone())
            }
        };
        let names: HashSet<_> = self.selection.slots().filter_map(name_of).collect();
        let cursor = self.selection.cursor().and_then(name_of);
        let anchor = self.selection.anchor().and_then(name_of);
        (!names.is_empty() || cursor.is_some()).then_some(Carried {
            base,
            names,
            cursor,
            anchor,
        })
    }
    /// Files just listed: those the previous run had selected are selected again.
    pub(super) fn select_carried_listed(&mut self, added: std::ops::Range<usize>) {
        let Some(carried) = self.carried.as_mut() else {
            return;
        };
        if self.planned.base() != Some(&*carried.base) {
            return;
        }
        for index in added {
            let (Some(file), Some(slot)) = (self.planned.file(index), listed_slot(index)) else {
                continue;
            };
            if carried.names.remove(&file.name) {
                self.selection.set(slot, true);
            }
            if carried.cursor.as_ref() == Some(&file.name) {
                self.selection.set_cursor(Some(slot));
            }
            if carried.anchor.as_ref() == Some(&file.name) {
                self.selection.set_anchor(Some(slot));
            }
        }
    }
    /// A row arrived: a listed file's mark, cursor and anchor follow it to its row; a
    /// row for an entry the listing left out is selected again if it was before.
    pub(super) fn row_arrived(&mut self, base: &Path, row: &ChecksumRow, listed: Option<usize>) {
        self.copyable.mark(row);
        let Some(slot) = row_slot(row.id.0) else {
            return;
        };
        if let Some(from) = listed.and_then(listed_slot) {
            self.selection.rename(from, slot);
            return;
        }
        let Some(carried) = self
            .carried
            .as_mut()
            .filter(|carried| *carried.base == *base)
        else {
            return;
        };
        if carried.names.remove(&row.name) {
            self.selection.set(slot, true);
        }
        if carried.cursor.as_ref() == Some(&row.name) {
            self.selection.set_cursor(Some(slot));
        }
        if carried.anchor.as_ref() == Some(&row.name) {
            self.selection.set_anchor(Some(slot));
        }
    }
    /// The run finished: listed files that got no row leave the selection, and what the
    /// previous run had selected is no longer looked for.
    pub(super) fn finish_selection(&mut self) -> Option<Carried> {
        let waiting: Vec<_> = self
            .selection
            .slots()
            .filter(|slot| slot % 2 == 1)
            .collect();
        for slot in waiting {
            self.selection.set(slot, false);
        }
        self.carried.take()
    }
}

#[cfg(test)]
#[path = "selection_tests.rs"]
mod tests;
