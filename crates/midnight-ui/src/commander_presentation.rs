//! Small UI bindings for worker-owned directory comparison and panel filtering.
use super::*;

pub(super) fn bind(
    window: &MainWindow,
    state: &Rc<RefCell<Presenter>>,
    send: &Rc<dyn Fn(Command) -> bool>,
) {
    macro_rules! callback {
        ($name:ident, |$p:ident, $s:ident $(, $arg:ident)*| $body:block) => {{
            let state = state.clone();
            let send = send.clone();
            let weak = window.as_weak();
            window.$name(move |$($arg),*| {
                let Some(window) = weak.upgrade() else { return; };
                {
                    let mut borrow = state.borrow_mut();
                    let $p = &mut *borrow;
                    let $s = send.as_ref();
                    $body
                }
                refresh_properties(&window, &state.borrow(), false);
            });
        }};
    }
    callback!(on_open_comparison, |p, _s| {
        p.open_comparison();
    });
    callback!(on_panel_split_changed, |p, s, ratio| {
        p.change_panel_split(ratio, s);
    });
    callback!(on_cancel_comparison, |p, s| {
        p.cancel_comparison(s);
    });
    callback!(on_submit_comparison, |p, s, choices| {
        match comparison_choices(&choices) {
            Ok(choices) => p.submit_comparison(choices, s),
            Err(error) => p.comparison.error = error.into(),
        }
    });
    // Clear comparison (the button at the end of the result line, the menu and its
    // keys): both panels' marks and the line go; the selection stays.
    {
        let state = state.clone();
        let weak = window.as_weak();
        window.global::<CompareBadges>().on_clear(move || {
            let Some(window) = weak.upgrade() else {
                return false;
            };
            let Ok(mut presenter) = state.try_borrow_mut() else {
                return false;
            };
            let cleared = presenter.clear_comparison();
            drop(presenter);
            if cleared {
                crate::refresh(&window, &state.borrow());
            }
            cleared
        });
    }
    // Select differences below a panel: its selection becomes the rows the
    // comparison found different there.
    {
        let state = state.clone();
        let send = send.clone();
        let weak = window.as_weak();
        window
            .global::<CompareBadges>()
            .on_select_differences(move |id| {
                let Some(window) = weak.upgrade() else {
                    return;
                };
                let pane = match id {
                    0 => PaneId::Left,
                    1 => PaneId::Right,
                    _ => return,
                };
                let Ok(mut presenter) = state.try_borrow_mut() else {
                    return;
                };
                presenter.select_comparison_differences(pane, send.as_ref());
                drop(presenter);
                crate::refresh(&window, &state.borrow());
            });
    }
    callback!(on_open_panel_filter, |p, _s, id| {
        if let Some(pane) = match id {
            0 => Some(PaneId::Left),
            1 => Some(PaneId::Right),
            _ => None,
        } {
            p.open_panel_filter(pane);
        }
    });
    callback!(on_clear_panel_filter, |p, s, id| {
        if let Some(pane) = match id {
            0 => Some(PaneId::Left),
            1 => Some(PaneId::Right),
            _ => None,
        } {
            p.clear_panel_filter(pane, s);
        }
    });
}

/// The dialog's choices, the ignore fields as typed (trimmed).
fn comparison_choices(
    choices: &ComparisonChoices,
) -> Result<CompareDirectoriesPreferences, &'static str> {
    let seconds = choices
        .tolerance_seconds
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|seconds| *seconds <= MAX_COMPARE_TOLERANCE_SECONDS)
        .ok_or("Enter a whole number of seconds from 0 to 86400 for the time tolerance.")?;
    Ok(CompareDirectoriesPreferences {
        by_size: choices.by_size,
        by_modified: choices.by_modified,
        by_attributes: choices.by_attributes,
        by_content: choices.by_content,
        recursive: choices.recursive,
        subfolder_attributes: choices.subfolder_attributes,
        unmatched_directories: choices.unmatched_directories,
        case_sensitive: choices.case_sensitive,
        time_tolerance_seconds: seconds,
        ignore_dst_shifts: choices.ignore_dst,
        ignore_files: choices.ignore_files,
        ignore_files_masks: choices.ignore_files_masks.trim().to_owned(),
        ignore_folders: choices.ignore_folders,
        ignore_folders_masks: choices.ignore_folders_masks.trim().to_owned(),
    })
}

pub(super) fn refresh(window: &MainWindow, presenter: &Presenter) {
    let state = &presenter.comparison;
    // The dialog shows the last choices, as the settings keep them.
    let choices = &presenter.preferences.values.compare_directories;
    let running = state.running();
    let (progress_counts, progress_detail, fraction) = if running {
        crate::presenter::comparison::progress_texts(
            state.progress.as_ref(),
            &presenter.number_locale,
        )
    } else {
        (String::new(), String::new(), -1.0)
    };
    let current = state
        .progress
        .as_ref()
        .and_then(|progress| progress.current.clone())
        .filter(|_| running);
    let shown = |path: Option<&std::path::Path>| -> (SharedString, SharedString) {
        let text = path.map(|path| path.to_string_lossy()).unwrap_or_default();
        (shown_text(&text), crate::path_tail(&text))
    };
    let (left_path, left_tail) = shown(Some(presenter.panes[0].display_path()));
    let (right_path, right_tail) = shown(Some(presenter.panes[1].display_path()));
    let (current_left, current_left_tail) = shown(current.as_ref().map(|pair| pair[0].as_path()));
    let (current_right, current_right_tail) = shown(current.as_ref().map(|pair| pair[1].as_path()));
    window.set_comparison_view(ComparisonView {
        open: state.open,
        busy: state.busy,
        running,
        // A failed comparison names the path it could not read.
        error: shown_text(&state.error),
        summary: shown_text(&state.summary),
        left_path,
        left_tail,
        right_path,
        right_tail,
        choices: ComparisonChoices {
            by_size: choices.by_size,
            by_modified: choices.by_modified,
            by_attributes: choices.by_attributes,
            by_content: choices.by_content,
            recursive: choices.recursive,
            subfolder_attributes: choices.subfolder_attributes,
            unmatched_directories: choices.unmatched_directories,
            case_sensitive: choices.case_sensitive,
            tolerance_seconds: choices.time_tolerance_seconds.to_string().into(),
            ignore_dst: choices.ignore_dst_shifts,
            ignore_files: choices.ignore_files,
            ignore_files_masks: choices.ignore_files_masks.as_str().into(),
            ignore_folders: choices.ignore_folders,
            ignore_folders_masks: choices.ignore_folders_masks.as_str().into(),
        },
        current_left,
        current_left_tail,
        current_right,
        current_right_tail,
        progress_counts: progress_counts.into(),
        progress_detail: progress_detail.into(),
        fraction,
    });
    let badges = window.global::<CompareBadges>();
    let note = |pane| {
        presenter
            .comparison_note(pane)
            .map_or_else(SharedString::new, |(line, _)| shown_text(line))
    };
    badges.set_left_note(note(PaneId::Left));
    badges.set_right_note(note(PaneId::Right));
    let differences = |pane| {
        presenter.shown_comparison().map_or(0, |reported| {
            i32::try_from(reported.differences(pane)).unwrap_or(i32::MAX)
        })
    };
    badges.set_left_differences(differences(PaneId::Left));
    badges.set_right_differences(differences(PaneId::Right));
    badges.set_shown(presenter.comparison_shown());
    let keys = presenter.shortcut_hint("panel.compare-clear");
    badges.set_clear_hint(
        format!(
            "Close comparison result and clear marks{}\nThe line below both panels closes and the =, ≠, + and ? marks leave them; the selection stays.",
            if keys.is_empty() {
                String::new()
            } else {
                format!(" ({keys})")
            }
        )
        .into(),
    );
    let state = &presenter.filter_dialog;
    let (history, history_labels) = filter_history(window, presenter);
    window.set_panel_filter_view(PanelFilterView {
        history,
        history_labels,
        open: state.open,
        pane: state.pane.index() as i32,
        enabled: state.draft.enabled,
        mode: mode_index(state.draft.mode),
        expression: state.draft.expression.as_str().into(),
        case_sensitive: state.draft.case_sensitive,
        busy: state.busy,
        error: shown_text(&state.error),
    });
    let label = |slot: usize| -> SharedString {
        let filter = presenter
            .feed(crate::pane(slot as i32))
            .map_or(&presenter.preferences.values.panel_filters[slot], |feed| {
                &feed.projection.desired.filter
            });
        if !filter.enabled {
            return "".into();
        }
        format!(
            "Filter: {}{}",
            match filter.mode {
                FilterMode::Masks => "",
                FilterMode::Regex => "regex ",
                FilterMode::Expression => "expression ",
            },
            filter.expression
        )
        .into()
    };
    window.set_left_filter_label(label(0));
    window.set_right_filter_label(label(1));
}

fn mode_index(mode: FilterMode) -> i32 {
    match mode {
        FilterMode::Masks => 0,
        FilterMode::Regex => 1,
        FilterMode::Expression => 2,
    }
}

type HistoryModels = (
    slint::ModelRc<PanelFilterHistoryItem>,
    slint::ModelRc<SharedString>,
);

/// Reuse the published history models while the history is unchanged. This
/// runs on every refresh (up to 100 entries of 4 KiB); new models would also
/// close the open filter form's history list, since models compare by identity.
fn filter_history(window: &MainWindow, presenter: &Presenter) -> HistoryModels {
    let source = &presenter.preferences.values.panel_filter_history;
    let previous = window.get_panel_filter_view();
    let unchanged = previous.history_labels.row_count() == source.len()
        && previous.history.row_count() == source.len()
        && source.iter().enumerate().all(|(index, filter)| {
            previous.history.row_data(index).is_some_and(|row| {
                row.mode == mode_index(filter.mode)
                    && row.case_sensitive == filter.case_sensitive
                    && row.expression.as_str() == filter.expression
            })
        });
    if unchanged {
        return (previous.history, previous.history_labels);
    }
    let history = source
        .iter()
        .map(|filter| PanelFilterHistoryItem {
            label: format!(
                "{}{}: {}",
                match filter.mode {
                    FilterMode::Masks => "Masks",
                    FilterMode::Regex => "Regex",
                    FilterMode::Expression => "Expression",
                },
                if filter.case_sensitive {
                    " (case sensitive)"
                } else {
                    ""
                },
                filter.expression
            )
            .into(),
            mode: mode_index(filter.mode),
            expression: filter.expression.as_str().into(),
            case_sensitive: filter.case_sensitive,
        })
        .collect::<Vec<_>>();
    // The rows of the expression line's history list, newest first.
    let labels = history
        .iter()
        .map(|item| item.label.clone())
        .collect::<Vec<SharedString>>();
    (
        slint::ModelRc::new(slint::VecModel::from(history)),
        slint::ModelRc::new(slint::VecModel::from(labels)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_keeps_filter_history_models_until_the_history_changes() {
        let filter = |expression: &str| PanelFilter {
            enabled: true,
            mode: FilterMode::Masks,
            expression: expression.into(),
            case_sensitive: false,
        };
        let mut h = crate::test_harness::Harness::new(UserPreferences {
            panel_filter_history: vec![filter("*.rs"), filter("*.md")],
            ..Default::default()
        });
        let before = h.window.get_panel_filter_view();
        assert_eq!(before.history_labels.row_count(), 2);
        h.refresh();
        let after = h.window.get_panel_filter_view();
        assert!(
            before.history == after.history && before.history_labels == after.history_labels,
            "an unchanged history keeps its models (they compare by identity)"
        );
        let mut values = h.presenter.borrow().preferences.values.clone();
        values.panel_filter_history[1] = filter("*.toml");
        h.presenter.borrow_mut().preferences.values = values;
        h.refresh();
        let changed = h.window.get_panel_filter_view();
        assert!(changed.history != after.history);
        assert_eq!(
            changed.history.row_data(1).unwrap().expression.as_str(),
            "*.toml"
        );
    }
}
