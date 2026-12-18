//! Stable horizontal columns computed from a bounded sample of displayed names.
use crate::{
    BriefLayout, BriefSample, MainWindow, RowStructure, Rows, Theme, isolated_name, presenter,
};
use midnight_core::{PaneId, visible_name};
use slint::{ComponentHandle, Model, ModelRc, SharedString};
use unicode_segmentation::UnicodeSegmentation;

const SAMPLE_LIMIT: usize = 192;

#[derive(PartialEq)]
pub(super) struct SampleKey {
    structure: RowStructure,
    family: SharedString,
    size: f32,
    scale: f32,
}

pub(super) fn refresh(window: &MainWindow, rows: &Rows, state: &presenter::Presenter) {
    let pane = &state.panes[rows.pane.index()];
    let feed = state.feed(rows.pane);
    let structure = RowStructure::from_presenter(state, rows.pane);
    let theme = window.global::<Theme>();
    let size = theme.get_font_size().max(1.0);
    let key = SampleKey {
        structure,
        family: theme.get_effective_font_family(),
        size,
        scale: window.window().scale_factor(),
    };
    if rows.brief_sample.borrow().as_ref() == Some(&key) {
        return;
    }
    rows.brief_sample.replace(Some(key));

    // Give the whole listing equal weight, even when directories sort first.
    // Never request a FileRow or artwork to measure a name.
    let len = structure.length;
    let count = len.min(SAMPLE_LIMIT);
    let samples: Vec<_> = (0..count)
        .map(|i| i * (len - 1) / (count - 1).max(1))
        .filter_map(|row| {
            let name = &state
                .preview_rows(rows.pane)
                .entry(row + structure.parent)?
                .display_name;
            // Only shorten the measuring copy, at a UTF-8 boundary.
            let prefix = &name[..name.floor_char_boundary(192)];
            let shown = isolated_name(&visible_name(prefix));
            Some(BriefSample {
                row: i32::try_from(row + structure.parent).ok()?,
                width_in_ems: window.invoke_measure_brief_name(shown.into()) / size,
                indent: feed
                    .is_none()
                    .then(|| pane.tree_row(row))
                    .flatten()
                    .map_or(0.0, |item| item.depth as f32 * 14.0),
            })
        })
        .collect();
    let files_only = feed.map_or_else(
        || {
            !pane.showing_stream()
                && pane.tree_view().is_none()
                && !pane.index.column_samples.has_directory
        },
        |feed| !feed.index.column_samples.has_directory,
    );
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
    layout.on_name_tail(|name, count| name_tail(&name, count.max(0) as usize).into());
    layout.on_column_at(|edges, x| {
        let mut start = 0;
        let mut end = edges.row_count();
        while start < end {
            let mid = start + (end - start) / 2;
            if edges.row_data(mid).is_some_and(|right| right <= x) {
                start = mid + 1;
            } else {
                end = mid;
            }
        }
        start as i32
    });
    layout.on_edges(|samples, count, rows, available, gutter, font| {
        let rows = rows.max(1) as usize;
        let blocks = (count.max(0) as usize).div_ceil(rows);
        let widths: Vec<_> = samples
            .iter()
            .map(|sample| {
                let width = gutter + sample.indent + (font * sample.width_in_ems).ceil() + 2.0;
                (sample.row as usize / rows, width)
            })
            .collect();
        let edges = column_edges(&widths, blocks, available);
        ModelRc::from(edges.as_slice())
    });
}

// Only the drawn label is split. Keep combining marks and emoji sequences together.
fn name_tail(name: &str, count: usize) -> &str {
    name.grapheme_indices(true)
        .rev()
        .take(count)
        .last()
        .map_or("", |(start, _)| &name[start..])
}

/// Each column fills down once. A single edge represents a uniform width
/// for listings with more columns than the sample can describe.
fn column_edges(samples: &[(usize, f32)], blocks: usize, available: f32) -> Vec<f32> {
    if samples.is_empty() || available <= 0.0 {
        return vec![144.0_f32.min(available).max(1.0)];
    }
    // Ignore at most the widest 5% across the listing, even if they all land
    // in the same column. Keep small variations above the 95th percentile.
    let mut sorted = samples.to_vec();
    sorted.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
    let typical = sorted[sorted.len() - 1 - sorted.len() / 20].1;
    let regular = &sorted[..sorted.partition_point(|&(_, width)| width <= typical * 1.10)];

    if blocks > SAMPLE_LIMIT {
        return vec![regular[regular.len() - 1].1.min(available)];
    }
    let mut edges = vec![0.0; blocks];
    // Ascending order leaves each column at its widest regular name.
    for &(column, width) in regular {
        if let Some(edge) = edges.get_mut(column) {
            *edge = width;
        }
    }
    let mut right = 0.0;
    for edge in &mut edges {
        let measured = if *edge == 0.0 { typical } else { *edge };
        right += measured.min(available);
        *edge = right;
    }
    edges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partial_column_keeps_its_width_when_its_start_is_visible() {
        let samples = [(0, 410.0), (0, 430.0), (1, 485.0), (1, 490.0)];
        assert_eq!(column_edges(&samples, 2, 430.0), [430.0, 860.0]);
        assert_eq!(column_edges(&samples, 2, 431.0), [430.0, 861.0]);
        assert_eq!(column_edges(&samples, 2, 740.0), [430.0, 920.0]);
        assert_eq!(column_edges(&samples, 2, 900.0), [430.0, 920.0]);
        assert_eq!(column_edges(&samples, 2, 940.0), [430.0, 920.0]);
    }

    #[test]
    fn narrow_names_keep_complete_graphemes_at_the_end() {
        let name = "report-e\u{301}👩‍💻.txt";
        assert_eq!(name_tail(name, 6), "e\u{301}👩‍💻.txt");
        assert_eq!(name_tail(name, 5), "👩‍💻.txt");
        assert_eq!(name_tail(name, 0), "");
    }

    #[test]
    fn clustered_outliers_do_not_stretch_columns_or_reduce_their_count() {
        let mut samples = vec![(0, 100.0); 20];
        samples.extend([(1, 150.0); 18]);
        samples.extend([(1, 400.0), (1, 600.0)]);
        assert_eq!(column_edges(&samples, 2, 260.0), [100.0, 250.0]);
        assert_eq!(column_edges(&samples, 2, 900.0), [100.0, 250.0]);
        assert_eq!(column_edges(&samples, 2, 220.0), [100.0, 250.0]);
        assert_eq!(column_edges(&samples, 2, 120.0), [100.0, 220.0]);
        samples[37].1 = 400.0;
        assert_eq!(column_edges(&samples, 2, 900.0), [100.0, 500.0]);
    }

    #[test]
    fn small_variations_and_short_listings_keep_their_full_width() {
        let mut samples = vec![(0, 100.0); 19];
        samples.push((0, 106.0));
        assert_eq!(column_edges(&samples, 1, 700.0), [106.0]);
        assert_eq!(
            column_edges(&[(0, 68.0), (1, 320.0)], 2, 400.0),
            [68.0, 388.0]
        );
    }

    #[test]
    fn all_columns_extend_to_the_right_with_bounded_large_listing_geometry() {
        let samples = [(0, 100.0), (1, 100.0), (2, 100.0), (3, 150.0)];
        assert_eq!(
            column_edges(&samples, 4, 250.0),
            [100.0, 200.0, 300.0, 450.0]
        );
        assert_eq!(column_edges(&samples, 100_000, 260.0), [150.0]);
    }
}
