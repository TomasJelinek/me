//! Bounded presentation geometry. Entries and selection work remain on workers.
use midnight_core::{SelectionRanges, SelectionSpan};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Grid {
    pub mode: i32,
    pub columns: usize,
    pub page_rows: usize,
    /// Display rows, including the optional parent row.
    pub count: usize,
    pub parent: usize,
    pub width: f32,
    /// Right edge of each Brief column. Empty for equal-width grids.
    pub edges: Vec<f32>,
    pub row_height: f32,
}
impl Grid {
    fn bands(&self) -> Result<usize, &'static str> {
        if self.columns == 0
            || (self.mode != 1 && self.columns > SelectionRanges::MAX_SPANS)
            || self.page_rows == 0
            || self.parent > 1
            || self.parent > self.count
            || !self.width.is_finite()
            || self.width <= 0.0
            || !self.row_height.is_finite()
            || self.row_height <= 0.0
        {
            return Err("Selection rectangle layout is unavailable");
        }
        Ok(if self.mode == 1 {
            self.page_rows.min(self.count)
        } else {
            self.count.div_ceil(self.columns)
        })
    }

    fn column_at(&self, x: f32) -> usize {
        if self.edges.is_empty() {
            ((x / self.width * self.columns as f32).floor() as usize).min(self.columns - 1)
        } else {
            self.edges.partition_point(|&edge| edge <= x)
        }
    }

    pub fn empty_at(&self, point: (f32, f32)) -> bool {
        self.hit_at(point).is_ok_and(|row| row.is_none())
    }

    /// Return the displayed row under a point in content coordinates, without scanning entries.
    pub fn row_at(&self, point: (f32, f32)) -> Option<usize> {
        self.hit_at(point).ok().flatten()
    }

    fn hit_at(&self, point: (f32, f32)) -> Result<Option<usize>, &'static str> {
        let bands = self.bands()?;
        if !point.0.is_finite()
            || !point.1.is_finite()
            || point.0 < 0.0
            || point.0 >= self.width
            || point.1 < 0.0
        {
            return Err("Point is outside the list content");
        }
        let column = self.column_at(point.0);
        let band = (point.1 / self.row_height).floor() as usize;
        if band >= bands {
            return Ok(None);
        }
        let row = if self.mode == 1 {
            column
                .checked_mul(self.page_rows)
                .and_then(|base| base.checked_add(band))
        } else {
            band.checked_mul(self.columns)
                .and_then(|p| p.checked_add(column))
        };
        Ok(row.filter(|row| *row < self.count))
    }

    /// Coordinates are in the list's content space. Construction never walks entries.
    pub fn ranges(
        &self,
        from: (f32, f32),
        to: (f32, f32),
    ) -> Result<SelectionRanges, &'static str> {
        let bands = self.bands()?;
        if ![from.0, from.1, to.0, to.1].into_iter().all(f32::is_finite) {
            return Err("Selection rectangle position is unavailable");
        }
        let extent = self.count - self.parent;
        let mut output = Spans {
            values: Vec::new(),
            parent: self.parent,
            count: self.count,
        };
        let left = from.0.min(to.0).clamp(0.0, self.width);
        let right = from.0.max(to.0).clamp(0.0, self.width);
        let bottom = from.1.max(to.1).max(0.0);
        let top = from.1.min(to.1).max(0.0);
        if bands == 0 || left >= right || top >= bottom {
            return SelectionRanges::new(extent, vec![]);
        }
        let first_band = (top / self.row_height).floor() as usize;
        if first_band >= bands {
            return SelectionRanges::new(extent, vec![]);
        }
        let last_band = ((bottom / self.row_height).ceil() as usize)
            .saturating_sub(1)
            .min(bands - 1);
        let first_column = self.column_at(left);
        // A rectangle ending exactly on an edge excludes the next column.
        let last_column = if self.edges.is_empty() {
            ((right / self.width * self.columns as f32).ceil() as usize)
                .saturating_sub(1)
                .min(self.columns - 1)
        } else {
            self.edges.partition_point(|&edge| edge < right)
        };
        let all_columns = first_column == 0 && last_column == self.columns - 1;
        if self.mode != 1 {
            if all_columns {
                output.push(
                    first_band * self.columns,
                    last_band
                        .saturating_add(1)
                        .saturating_mul(self.columns)
                        .saturating_sub(1),
                )?;
            } else {
                for band in first_band..=last_band {
                    output.push(
                        band * self.columns + first_column,
                        band * self.columns + last_column,
                    )?;
                }
            }
        } else if first_band == 0 && last_band + 1 == self.page_rows {
            output.push(
                first_column * self.page_rows,
                (last_column + 1) * self.page_rows - 1,
            )?;
        } else {
            for column in first_column..=last_column {
                let base = column * self.page_rows;
                output.push(base + first_band, base + last_band)?;
            }
        }
        SelectionRanges::new(extent, output.values)
    }
}

struct Spans {
    values: Vec<SelectionSpan>,
    parent: usize,
    count: usize,
}
impl Spans {
    fn push(&mut self, first: usize, last: usize) -> Result<(), &'static str> {
        let first = first.max(self.parent);
        let last = last.min(self.count.saturating_sub(1));
        if first > last {
            return Ok(());
        }
        let first = first - self.parent;
        let last = last - self.parent;
        if let Some(previous) = self.values.last_mut()
            && first <= previous.last.saturating_add(1)
        {
            previous.last = previous.last.max(last);
            return Ok(());
        }
        if self.values.len() == SelectionRanges::MAX_SPANS {
            return Err(
                "Selection rectangle exceeds the range budget; select fewer separated rows",
            );
        }
        self.values.push(SelectionSpan { first, last });
        Ok(())
    }
}

#[cfg(test)]
#[path = "selection_rectangle_tests.rs"]
mod tests;
