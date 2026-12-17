//! The result list's sort by a column heading: File / folder (0), Bytes read (1), Status (2)
//! or the shown checksum (3). Until the user sorts, rows show in the order found. Sorted,
//! the finished rows show in the order of the sort and the listed files still waiting for
//! their rows after them, in reading order. Rows stream in during a calculation: each
//! batch is sorted on its own and merged into the order, so a batch costs one pass over
//! the rows instead of a sort of all of them. The selection keeps rows by identity
//! (`selection`), so it follows its rows wherever the sort moves them.
use super::*;
use crate::column_sort::{self, ColumnSort};
use std::cmp::Ordering;

#[derive(Default)]
pub(crate) struct Sorted {
    sort: Option<ColumnSort>,
    /// The algorithm of the checksum column, when sorted by it.
    algorithm: Option<ChecksumAlgorithm>,
    /// Sorted: the finished rows' places in the order found, in the order shown.
    order: Vec<usize>,
    /// Sorted: where the finished row of each place found is shown.
    rank: Vec<usize>,
    /// Changes whenever finished rows move other than by rows appended at the end.
    serial: u64,
}

impl Sorted {
    /// The place found of the finished row shown at `index`.
    pub(crate) fn place(&self, index: usize) -> Option<usize> {
        match self.sort {
            Some(_) => self.order.get(index).copied(),
            None => Some(index),
        }
    }

    /// Where the finished row found at `place` is shown.
    pub(crate) fn index(&self, place: usize) -> Option<usize> {
        match self.sort {
            Some(_) => self.rank.get(place).copied(),
            None => Some(place),
        }
    }

    pub(crate) fn is_sorted(&self) -> bool {
        self.sort.is_some()
    }

    /// The heading shown as sorted (-1: none) and its direction.
    pub(crate) fn shown(&self) -> (i32, bool) {
        ColumnSort::shown(self.sort)
    }

    /// Changes whenever the shown rows move (see `serial`).
    pub(crate) fn serial(&self) -> u64 {
        self.serial
    }

    /// The rows of a new run: none yet. The sort stays.
    pub(super) fn clear(&mut self) {
        self.order.clear();
        self.rank.clear();
        self.serial = self.serial.wrapping_add(1);
    }

    /// Bring the order up to `rows`: rows that arrived are merged in, or all are sorted
    /// again when the rows are not the ones ordered with new ones after them.
    pub(super) fn update(&mut self, rows: &ChecksumRows, again: bool) {
        let Some(sort) = self.sort else {
            return;
        };
        let algorithm = self.algorithm;
        let order_of = |a: usize, b: usize| compare(rows, sort, algorithm, a, b);
        let old = self.order.len();
        if again || old > rows.len() {
            let mut order: Vec<usize> = (0..rows.len()).collect();
            order.sort_by(|&a, &b| order_of(a, b));
            self.order = order;
        } else if old < rows.len() {
            let mut added: Vec<usize> = (old..rows.len()).collect();
            added.sort_by(|&a, &b| order_of(a, b));
            let shown = &self.order;
            let mut merged = Vec::with_capacity(rows.len());
            let (mut i, mut j) = (0, 0);
            while i < shown.len() && j < added.len() {
                if order_of(shown[i], added[j]) == Ordering::Greater {
                    merged.push(added[j]);
                    j += 1;
                } else {
                    merged.push(shown[i]);
                    i += 1;
                }
            }
            merged.extend_from_slice(&shown[i..]);
            merged.extend_from_slice(&added[j..]);
            self.order = merged;
        } else {
            return;
        }
        self.rank.clear();
        self.rank.resize(self.order.len(), 0);
        for (index, &place) in self.order.iter().enumerate() {
            self.rank[place] = index;
        }
        self.serial = self.serial.wrapping_add(1);
    }
}

/// What the Status column says of a row, before its error.
pub(crate) fn state_label(state: ChecksumRowState) -> &'static str {
    match state {
        ChecksumRowState::Calculated => "Calculated",
        ChecksumRowState::SourceChanged => "Source changed",
        ChecksumRowState::ReadError => "Read error",
        ChecksumRowState::Skipped => "Skipped",
        ChecksumRowState::Cancelled => "Cancelled",
        ChecksumRowState::Verified => "Verified",
        ChecksumRowState::Mismatch => "Mismatch",
        ChecksumRowState::Missing => "Missing",
    }
}

/// Two finished rows, by their places found, in the order of `sort`: by the column, then
/// by name and by the order found. Rows without the sorted checksum come last in either
/// direction.
fn compare(
    rows: &ChecksumRows,
    sort: ColumnSort,
    algorithm: Option<ChecksumAlgorithm>,
    a: usize,
    b: usize,
) -> Ordering {
    let (Some(x), Some(y)) = (rows.get(a), rows.get(b)) else {
        return a.cmp(&b);
    };
    // Borrowed, not copied: a sort of many rows compares them many times.
    fn file_name(name: &Path) -> std::borrow::Cow<'_, str> {
        name.file_name()
            .unwrap_or(name.as_os_str())
            .to_string_lossy()
    }
    fn error(row: &ChecksumRow) -> Option<&str> {
        row.error.as_ref().map(|error| error.message.as_str())
    }
    let by_name = || {
        column_sort::text(&file_name(&x.name), &file_name(&y.name))
            .then_with(|| column_sort::text(&x.name.to_string_lossy(), &y.name.to_string_lossy()))
            .then(a.cmp(&b))
    };
    let order = match sort.column {
        0 => by_name(),
        1 => x.bytes_read.cmp(&y.bytes_read).then_with(by_name),
        2 => column_sort::text(state_label(x.state), state_label(y.state))
            .then_with(|| error(&x).cmp(&error(&y)))
            .then_with(by_name),
        _ => {
            let digest = algorithm.map(|algorithm| (x.digest(algorithm), y.digest(algorithm)));
            match digest.unwrap_or((None, None)) {
                (Some(x), Some(y)) => x.bytes.cmp(y.bytes).then_with(by_name),
                (Some(_), None) => return Ordering::Less,
                (None, Some(_)) => return Ordering::Greater,
                (None, None) => return by_name(),
            }
        }
    };
    sort.direct(order)
}

impl ChecksumSession {
    /// A click on a heading of the results (`turn`: sort by it, or turn the direction), or
    /// another checksum shown while the list is sorted by the checksum column (`turn`
    /// false: sort by the shown `algorithm` in the same direction).
    pub(crate) fn sort_rows(&mut self, column: usize, algorithm: ChecksumAlgorithm, turn: bool) {
        let sorted = &mut self.sorted;
        if turn {
            sorted.sort = Some(ColumnSort::clicked(sorted.sort, column.min(3)));
        } else if sorted.sort.is_none_or(|sort| sort.column != 3)
            || sorted.algorithm == Some(algorithm)
        {
            return;
        }
        sorted.algorithm = Some(algorithm);
        let rows = self.run.as_ref().map_or(&self.streamed, |run| &run.rows);
        sorted.update(rows, true);
        self.revision = self.revision.wrapping_add(1);
    }

    /// The finished row shown at `index`.
    pub(crate) fn shown_row(&self, index: usize) -> Option<ChecksumRowRef<'_>> {
        self.rows().get(self.sorted.place(index)?)
    }
}
