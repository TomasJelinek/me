//! Stable page columns computed from a bounded sample of displayed names.
use crate::{
    BriefLayout, BriefSample, MainWindow, RowStructure, Rows, Theme, isolated_name, presenter,
};
use midnight_core::{PaneId, visible_name};
use slint::{ComponentHandle, Model, ModelRc, SharedString};

#[derive(PartialEq)]
pub(super) struct SampleKey {
    structure: RowStructure,
    family: SharedString,
    size: f32,
    scale: f32,
}

pub(super) fn refresh(window: &MainWindow, rows: &Rows, pane: &presenter::Pane) {
    let theme = window.global::<Theme>();
    let size = theme.get_font_size().max(1.0);
    let key = SampleKey {
        structure: RowStructure::from_pane(pane),
        family: theme.get_effective_font_family(),
        size,
        scale: window.window().scale_factor(),
    };
    if rows.brief_sample.borrow().as_ref() == Some(&key) {
        return;
    }
    rows.brief_sample.replace(Some(key));

    // Cover the beginning of the listing densely, then sample through the
    // last entry. Never request a FileRow or artwork to measure a name.
    let len = pane.display_len();
    let first = len.min(128);
    let rest = len - first;
    let count = rest.min(64);
    let later = (1..=count).map(|i| first + i * rest / count - 1);
    let samples: Vec<_> = (0..first)
        .chain(later)
        .filter_map(|row| {
            let name = &pane.display_entry(row)?.display_name;
            // Only shorten the measuring copy, at a UTF-8 boundary.
            let prefix = &name[..name.floor_char_boundary(192)];
            let shown = isolated_name(&visible_name(prefix));
            Some(BriefSample {
                row: i32::try_from(row + pane.parent_offset()).ok()?,
                width_in_ems: window.invoke_measure_brief_name(shown.into()) / size,
                indent: pane
                    .tree_row(row)
                    .map_or(0.0, |item| item.depth as f32 * 14.0),
            })
        })
        .collect();
    let files_only = !pane.showing_stream()
        && pane.tree_view().is_none()
        && !pane.index.column_samples.has_directory;
    if rows.pane == PaneId::Left {
        window.set_left_brief_samples(ModelRc::from(samples.as_slice()));
        window.set_left_brief_files_only(files_only);
    } else {
        window.set_right_brief_samples(ModelRc::from(samples.as_slice()));
        window.set_right_brief_files_only(files_only);
    }
}

pub(super) fn install(window: &MainWindow) {
    let layout = window.global::<BriefLayout>();
    layout.on_column_at(|edges, x| edges.iter().take_while(|&right| right <= x).count() as i32);
    layout.on_edges(|samples, count, rows, available, gutter, font| {
        let rows = rows.max(1) as usize;
        let blocks = (count.max(0) as usize).div_ceil(rows);
        let widths: Vec<_> = samples
            .iter()
            .map(|sample| {
                let width = gutter + sample.indent + (font * sample.width_in_ems).ceil() + 2.0;
                (sample.row as usize / rows, width.clamp(88.0, 320.0))
            })
            .collect();
        let edges = column_edges(&widths, blocks, available);
        ModelRc::from(edges.as_slice())
    });
}

// Index of the 90th percentile, ignoring at least one outlier when possible.
fn typical_rank(count: usize) -> usize {
    count.saturating_sub(1 + (count / 10).max(1))
}

/// A block fills one column from top to bottom. Later pages reuse those
/// columns, so changing the column count changes which blocks line up.
fn column_edges(samples: &[(usize, f32)], blocks: usize, available: f32) -> Vec<f32> {
    let limit = blocks.min((available / 88.0) as usize).min(samples.len());
    if limit < 2 {
        return vec![available];
    }
    // Sort once. Grouping by visual column preserves the width order.
    let mut sorted = samples.to_vec();
    sorted.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
    let typical = sorted[typical_rank(sorted.len())].1;
    for columns in (2..=limit).rev() {
        let mut groups = vec![Vec::new(); columns];
        for &(block, width) in &sorted {
            groups[block % columns].push(width);
        }
        let mut widths = Vec::with_capacity(columns);
        let mut extra = Vec::new();
        for (index, group) in groups.iter().enumerate() {
            // A sparse column can borrow the listing's estimate. A lone
            // long name in the last column still competes for spare space.
            let mut width = match group.as_slice() {
                [] => typical,
                [only] => only.min(typical),
                many => many[typical_rank(many.len())],
            };
            if columns == 2 && available >= 480.0 {
                width = width.min((available / 2.0).floor());
            }
            widths.push(width);
            extra.push((index, group.last().copied().unwrap_or(width) - width));
        }
        let mut spare = available.floor() - widths.iter().sum::<f32>();
        if spare < 0.0 {
            continue;
        }
        // Satisfy the smallest requests first, sharing what's left equally
        // among columns that still need space. Never stretch a short column.
        extra.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
        for (i, (column, requested)) in extra.into_iter().enumerate() {
            let add = requested.min((spare / (columns - i) as f32).floor());
            widths[column] += add;
            spare -= add;
        }
        let mut right = 0.0;
        for width in &mut widths {
            right += *width;
            *width = right;
        }
        return widths;
    }
    vec![available]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spare_space_goes_to_the_columns_that_need_it() {
        let samples = [(0, 90.0), (0, 320.0), (1, 90.0), (1, 120.0), (2, 90.0)];
        assert_eq!(column_edges(&samples, 3, 600.0), [320.0, 440.0, 530.0]);
        assert_eq!(column_edges(&samples, 3, 400.0), [190.0, 310.0, 400.0]);
        assert_eq!(column_edges(&samples, 3, 280.0), [95.0, 190.0, 280.0]);
        assert_eq!(column_edges(&samples, 3, 150.0), [150.0]);
    }

    #[test]
    fn a_single_file_in_the_last_column_can_use_the_remaining_space() {
        let samples = [(0, 90.0), (1, 90.0), (2, 320.0)];
        assert_eq!(column_edges(&samples, 3, 400.0), [90.0, 180.0, 400.0]);
    }

    #[test]
    fn later_pages_contribute_to_the_same_columns() {
        let samples = [(0, 100.0), (1, 100.0), (2, 100.0), (3, 150.0)];
        assert_eq!(column_edges(&samples, 4, 250.0), [100.0, 250.0]);
    }
}
