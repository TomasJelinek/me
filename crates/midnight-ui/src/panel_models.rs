//! Small shared projections for navigation menus, breadcrumbs and focused-entry details.
use crate::*;

fn bookmark_tooltip(presenter: &Presenter, bookmark: &midnight_core::Bookmark) -> String {
    let mut text = format!("Hot Path\n{}", bookmark.display_text());
    if let Some(slot) = bookmark.slot {
        let action = format!("bookmark.open.{slot}");
        let shortcuts = &presenter.keyboard.snapshot;
        let chords = shortcuts.map.bindings(&action).unwrap_or_default();
        for (chord, key) in chords.iter().zip(shortcuts.chords(&action)) {
            text.push('\n');
            text.push_str(key);
            if shortcuts
                .map
                .resolve(chord, ShortcutContext::Volume)
                .is_some_and(|binding| binding.id == action)
            {
                text.push_str(" in the drives dropdown");
            }
        }
    }
    text
}

pub(super) fn bookmark_choices(presenter: &Presenter) -> Vec<NavigationChoiceRow> {
    // Inactive hot paths of another system are listed too; choosing one explains why
    // it cannot open.
    let mut entries = presenter
        .bookmarks()
        .iter()
        .map(|bookmark| {
            let tooltip = bookmark_tooltip(presenter, bookmark);
            (bookmark.slot, bookmark.id, bookmark.display_text(), tooltip)
        })
        .chain(presenter.foreign_hot_paths().iter().map(|path| {
            let note = crate::settings_file_presentation::unavailable(path.system);
            let text = format!("{} — {}", path.location, path.system.name());
            (
                path.slot,
                path.id,
                text,
                format!("Hot Path\n{}\n{note}", path.location),
            )
        }))
        .collect::<Vec<_>>();
    entries.sort_by_key(|(slot, ..)| slot.unwrap_or(11));
    entries
        .into_iter()
        .map(|(slot, id, text, tooltip)| NavigationChoiceRow {
            identity: format!("bookmark:{}:{}", presenter.preferences.revision.0, id.0).into(),
            label: shown_text(
                &slot.map_or_else(|| text.clone(), |slot| format!("{}  {text}", slot % 10)),
            ),
            compact_label: slot
                .map(|slot| (slot % 10).to_string())
                .unwrap_or_default()
                .into(),
            tooltip: shown_text(&tooltip),
            icon: presenter
                .desktop
                .image(&IconKey::action(ActionIcon::Bookmarks), IconPlace::Location),
            kind: LocationRole::HotPath,
        })
        .collect()
}

pub(super) fn refresh(window: &MainWindow, presenter: &Presenter) {
    crate::metadata_column_presentation::refresh(window, presenter);
    window.set_left_path_saved(presenter.is_saved_hot_path(PaneId::Left));
    window.set_right_path_saved(presenter.is_saved_hot_path(PaneId::Right));
    window.set_left_can_target_cursor(presenter.can_target_cursor(PaneId::Left));
    window.set_right_can_target_cursor(presenter.can_target_cursor(PaneId::Right));
    window.set_left_can_target_selection(presenter.can_target_selection(PaneId::Left));
    window.set_right_can_target_selection(presenter.can_target_selection(PaneId::Right));
    let space = |pane| {
        if presenter.feed(pane).is_some() {
            SharedString::default()
        } else {
            volume_presentation::panel_space(presenter, pane).into()
        }
    };
    window.set_left_free_space(space(PaneId::Left));
    window.set_right_free_space(space(PaneId::Right));
    window.set_glyph_fitting_index(presenter.preferences.values.glyph_fitting.index());
    crate::scroll_glide::apply(window, presenter.preferences.values.scroll_glide);
    crate::scroll_glide::apply_wheel_speed(window, presenter.preferences.values.wheel_speed);
    window.set_sizes_in_bytes(presenter.preferences.values.size_display == SizeDisplay::Bytes);
    window.set_remember_command_history(presenter.preferences.values.remember_command_history);
    window.set_disk_io_concurrency_index(match presenter.preferences.values.disk_io_concurrency {
        DiskIoConcurrency::Automatic => 0,
        DiskIoConcurrency::Manual(maximum @ 1..=32) => i32::from(maximum),
        DiskIoConcurrency::Manual(_) => -1,
    });
    let mut hot_paths = bookmark_choices(presenter);
    hot_paths.push(NavigationChoiceRow {
        identity: "add-hot-path".into(),
        label: "Add path".into(),
        compact_label: "Add path".into(),
        tooltip: "Save the active panel's current folder".into(),
        icon: presenter.desktop.image(
            &IconKey::action(ActionIcon::AddBookmark),
            IconPlace::Location,
        ),
        kind: LocationRole::HotPath,
    });
    hot_paths.push(NavigationChoiceRow {
        identity: "manage-hot-paths".into(),
        label: "Manage Hot Paths…".into(),
        compact_label: "Hot Paths".into(),
        tooltip: "Add or remove saved paths and assign numbered shortcuts".into(),
        icon: presenter
            .desktop
            .image(&IconKey::action(ActionIcon::Bookmarks), IconPlace::Location),
        kind: LocationRole::HotPath,
    });
    navigation_models::update(
        window.get_hot_path_choices(),
        hot_paths,
        |row| row.identity.clone(),
        |model| window.set_hot_path_choices(model),
    );
    history_models::refresh(window, presenter);
    window.set_command_history_revision(presenter.preferences.revision.0 as i32);
    window.set_history_revision(
        presenter.panes[0]
            .generation
            .wrapping_add(presenter.panes[1].generation) as i32,
    );
    for pane in [PaneId::Left, PaneId::Right] {
        let parts = presenter.path_parts(pane);
        let anchor = parts
            .iter()
            .position(|part| part.keep_whole)
            .and_then(|index| i32::try_from(index).ok())
            .unwrap_or(-1);
        let paths = parts
            .into_iter()
            .map(|part| PathPartRow {
                identity: part.identity.into(),
                label: shown_text(&part.label),
                prefix: shown_text(&part.prefix),
            })
            .collect();
        refresh_details(window, details_rows(presenter, pane), pane);
        let empty = if let Some(feed) = presenter.feed(pane) {
            if feed.entries.is_empty() {
                "No results to show".into()
            } else {
                SharedString::default()
            }
        } else {
            presenter.panes[pane.index()]
                .empty_message(&presenter.number_locale)
                .into()
        };
        if pane == PaneId::Left {
            navigation_models::update(
                window.get_left_path_parts(),
                paths,
                |row| row.identity.clone(),
                |model| window.set_left_path_parts(model),
            );
            window.set_left_path_anchor(anchor);
            window.set_left_empty_message(empty);
        } else {
            navigation_models::update(
                window.get_right_path_parts(),
                paths,
                |row| row.identity.clone(),
                |model| window.set_right_path_parts(model),
            );
            window.set_right_path_anchor(anchor);
            window.set_right_empty_message(empty);
        }
    }
}

pub(super) fn bookmark_id(presenter: &Presenter, token: &str) -> Option<BookmarkId> {
    let (revision, id) = token.strip_prefix("bookmark:")?.split_once(':')?;
    (revision.parse::<u64>().ok()? == presenter.preferences.revision.0)
        .then_some(BookmarkId(id.parse::<u64>().ok()?))
}

/// Capture the bounded status projection before Slint can notify model observers. A copied
/// field is read from the presenter again, so it keeps the raw name.
pub(crate) fn details_rows(presenter: &Presenter, pane: PaneId) -> Vec<DetailRow> {
    presenter
        .panel_details(pane)
        .into_iter()
        .map(|field| DetailRow {
            identity: field.identity.into(),
            label: field.label.into(),
            value: shown_text(&field.value),
            explanation: field.explanation.into(),
        })
        .collect()
}

/// Publish the status snapshot without retaining a presenter borrow.
pub(crate) fn refresh_details(window: &MainWindow, details: Vec<DetailRow>, pane: PaneId) {
    if pane == PaneId::Left {
        navigation_models::update(
            window.get_left_details(),
            details,
            |row| row.identity.clone(),
            |model| window.set_left_details(model),
        );
    } else {
        navigation_models::update(
            window.get_right_details(),
            details,
            |row| row.identity.clone(),
            |model| window.set_right_details(model),
        );
    }
}
