//! In-memory presentation and a virtualized Slint shell. All I/O lives behind commands.
#![deny(unsafe_code)]
#[cfg(test)]
extern crate self as midnight_ui;
mod about_licenses;
mod about_logo;
#[cfg(feature = "acceptance-seams")]
pub mod acceptance_seams;
mod action_icons;
mod archive_options;
mod argument_rows;
mod brief_layout;
mod checksum_windows;
mod color_options;
pub(crate) mod column_sort;
mod command_line;
mod command_output_windows;
mod commander_presentation;
mod comparator_options_presentation;
mod copy_draft_windows;
mod copy_presentation;
mod detail_attributes;
mod dialog_focus;
mod dialog_host;
mod dialog_native;
mod dialog_presentation;
#[cfg(test)]
#[path = "../tests/support/owned_commands.rs"]
mod owned_command_test_support;
#[cfg(all(test, unix))]
#[path = "../tests/support/unix_raw_paths.rs"]
mod raw_picker_paths;
#[cfg(all(test, windows))]
#[path = "../tests/support/windows_raw_paths.rs"]
mod raw_picker_paths;
mod window_position;
pub use dialog_native::configure_dialog_window_attributes;
pub use window_position::{preferred_main_window_size, restore_window_position};
#[cfg(windows)]
mod window_gpu_windows;
#[cfg(windows)]
pub use window_gpu_windows::windows_gpu_configuration;
#[cfg(test)]
mod allocation_meter;
#[cfg(test)]
mod compact_focus_tests;
#[cfg(test)]
mod compare_badges_tests;
mod decision_windows;
mod drag_bridge;
mod drag_lifecycle;
mod editor_options_presentation;
mod error_presentation;
mod file_key_bridge;
mod file_keys;
mod file_list_windows;
mod filename_colors;
mod find_windows;
#[cfg(test)]
mod fitted_footer_focus_tests;
mod font_model;
mod history_models;
mod host_appearance;
pub use host_appearance::{observe_host_appearance, sync_host_appearance};
mod hot_path_windows;
mod information_windows;
mod installation_notice_bridge;
mod job_presentation;
mod job_row_cache;
mod job_speed;
mod jobs_windows;
pub(crate) mod list_selection;
mod metadata_input;
mod metadata_presentation;
mod metadata_time;
#[cfg(test)]
mod native_operation_tests;
mod native_path_edit;
mod native_shortcuts;
mod navigation_models;
mod operation_detail;
mod operation_presentation;
mod operation_windows;
#[cfg(test)]
mod options_binding_tests;
mod owned_commands;
#[cfg(test)]
mod refresh_churn_tests;
#[cfg(test)]
mod shown_name_tests;
#[cfg(test)]
mod test_harness;
#[cfg(test)]
mod thumbnail_status_tests;
#[cfg(test)]
mod tool_window_shutdown_tests;
#[cfg(test)]
mod watch_status_tests;
pub use owned_commands::{BeginOwned, OwnedCommandScope, with_owned_commands};
mod archive_passwords;
mod network_sign_in;
mod panel_choices;
mod update_presentation;
pub use update_presentation::{
    UpdatePhase, UpdateView, close_update_dialog, open_update_dialog, show_update,
};
mod panel_filter_windows;
mod panel_models;
mod panel_pointer;
mod panel_view_navigation;
mod path_paste;
mod path_paste_input;
mod picker_window;
mod unix_permissions;
pub use picker_window::native_path_picker_owner;
mod plugin_options;
mod presentation_eq;
pub mod preview_fit;
use presentation_eq::SamePresentation;
mod icon_view;
mod image_fit;
mod motion_preference;
mod scroll_glide;
/// Whether the system asks for less motion (Windows: animation effects off), as the panels
/// read it; the viewer windows take it through `ViewerWindows::set_motion_preference`.
pub fn system_reduces_motion() -> bool {
    !motion_preference::animations_enabled()
}
/// The system's wheel setting (Windows: lines per notch), as the panels read it; the
/// comparison windows take it through `ComparatorWindows::set_wheel_setting`.
pub fn system_wheel_setting() -> midnight_ui_input::WheelSetting {
    wheel_setting::system_wheel_setting()
}
mod presenter;
// Without the `acceptance-seams` feature the acceptance seam does not exist.
#[cfg_attr(
    not(feature = "acceptance-seams"),
    doc = "```compile_fail,E0432\nuse midnight_ui::acceptance_seams;\n```"
)]
mod scroll_input;
mod search_input;
mod selection_bridge;
mod selection_rectangle;
mod settings_file_presentation;
mod settings_picker_presentation;
mod shell_bridge;
mod shortcut_bridge;
mod shortcut_editor;
mod shortcut_input;
mod size_presentation;
mod thumbnail_content;
mod wheel_setting;
pub use icon_view::{icon_view, tile_preview_edges};
mod thumbnail_presentation;
mod thumbnail_refresh;
pub use thumbnail_refresh::refresh_thumbnail_rows;
mod directory_link_tooltip;
mod metadata_column_presentation;
mod time_presentation;
mod tool_window_failure;
mod tooltip;
mod transfer_link_option;
mod user_command_presentation;
mod user_command_settings_presentation;
pub use thumbnail_content::ThumbnailContent;
pub use thumbnail_presentation::{THUMBNAIL_CYCLE_STEP, ThumbnailTarget};
mod drive_information_presentation;
mod volume_presentation;
use command_line::{
    appends_a_command, command_directory_text, command_name_text, command_path_text,
    replace_command_selection,
};
use midnight_core::*;
pub(crate) use presenter::IconPlace;
pub use presenter::viewer_save::{ViewerSaveOutcome, ViewerSaveReply};
pub use presenter::{DeferredDrop, IconView, Presenter, TabSummary, ViewerSource};
use slint::{ComponentHandle, Model, ModelNotify, ModelRc, ModelTracker, SharedString, VecModel};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

pub use midnight_ui_bindings::*;

struct Rows {
    presenter: Rc<RefCell<Presenter>>,
    pane: PaneId,
    notify: ModelNotify,
    structure: Cell<RowStructure>,
    brief_sample: RefCell<Option<brief_layout::SampleKey>>,
    /// The visible rows as a refresh last published them, by row index: a refresh
    /// notifies only rows whose presentation changed since. A notified row makes its
    /// delegate read and re-lay out the row, and a row without native artwork never
    /// compares equal in Slint, so notifying unchanged rows re-shaped every visible
    /// name on every refresh (`refresh_notifies_only_changed_rows`).
    shown: RefCell<HashMap<usize, FileRow>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RowStructure {
    navigation: u64,
    displayed: NavigationId,
    entries: usize,
    length: usize,
    parent: usize,
    streaming: bool,
    view: u64,
    tree_layout: Option<(TreeSessionId, TreeLayoutRevision)>,
}

impl RowStructure {
    /// Whether `edits` turn rows of this structure into rows of `next`: the
    /// same view, whose plain rows changed from the edits' base to their result.
    fn edited_into(self, next: Self, edits: &presenter::row_continuity::RowEdits) -> bool {
        self.entries == edits.before
            && next.entries == edits.after
            && Self {
                entries: next.entries,
                length: next.length,
                ..self
            } == next
    }

    fn from_presenter(state: &Presenter, side: PaneId) -> Self {
        if let Some(feed) = state.feed(side) {
            return Self {
                navigation: feed.session_id,
                displayed: NavigationId(feed.rows_serial),
                entries: feed.entries.as_ptr() as usize,
                length: feed.entries.len(),
                parent: 0,
                streaming: false,
                view: feed.projection.view_revision,
                tree_layout: None,
            };
        }
        Self::from_pane(&state.panes[side.index()])
    }

    fn from_pane(pane: &presenter::Pane) -> Self {
        Self {
            navigation: pane.row_generation(),
            displayed: pane.row_displayed_generation(),
            entries: pane.rows().as_ptr() as usize,
            length: pane.display_len(),
            parent: pane.parent_offset(),
            streaming: pane.showing_stream(),
            view: pane.search.view_revision,
            tree_layout: pane
                .tree_view()
                .map(|view| (view.stamp.session, view.layout_revision)),
        }
    }
}

impl Rows {
    fn new(presenter: Rc<RefCell<Presenter>>, pane: PaneId) -> Self {
        let structure = RowStructure::from_presenter(&presenter.borrow(), pane);
        Self {
            presenter,
            pane,
            notify: ModelNotify::default(),
            structure: Cell::new(structure),
            brief_sample: RefCell::default(),
            shown: RefCell::default(),
        }
    }

    fn refresh(&self, pane: &presenter::Pane, first: usize, end: usize, data_changed: bool) {
        self.refresh_structure(
            RowStructure::from_pane(pane),
            pane.row_edits(),
            first,
            end,
            data_changed,
        );
    }

    fn refresh_structure(
        &self,
        structure: RowStructure,
        edits: Option<&presenter::row_continuity::RowEdits>,
        first: usize,
        end: usize,
        data_changed: bool,
    ) {
        let previous = self.structure.replace(structure);
        if previous != structure {
            // Indices now name other rows, or delegates are replaced.
            self.shown.borrow_mut().clear();
            if let Some(edits) = edits.filter(|edits| previous.edited_into(structure, edits)) {
                // A background re-read changed a few rows: the others keep
                // their delegates, so the panel does not refill.
                for edit in edits.edits.iter() {
                    match *edit {
                        RowEdit::Removed { row, count } => {
                            self.notify.row_removed(row + structure.parent, count);
                        }
                        RowEdit::Added { row, count } => {
                            self.notify.row_added(row + structure.parent, count);
                        }
                        RowEdit::Changed { row } => self.notify.row_changed(row + structure.parent),
                    }
                }
                self.notify_visible(structure, first, end);
            } else {
                // New identities or ordering deliberately invalidate an in-flight
                // pointer gesture. Ordinary acknowledgments must keep delegates alive.
                self.notify.reset();
            }
        } else if data_changed {
            self.notify_visible(structure, first, end);
        }
    }

    fn notify_visible(&self, structure: RowStructure, first: usize, end: usize) {
        let length = structure.length + structure.parent;
        // Rows are virtualized: offscreen delegates obtain fresh row_data
        // when they enter the viewport. Never scan a complete listing here.
        let visible = first.min(length)..end.min(length);
        let changed: Vec<usize> = match self.presenter.try_borrow() {
            Ok(state) => {
                let mut shown = self.shown.borrow_mut();
                shown.retain(|row, _| visible.contains(row));
                visible
                    .filter(|&row| {
                        let current = self.presentation(&state, row);
                        if current
                            .as_ref()
                            .zip(shown.get(&row))
                            .is_some_and(|(current, shown)| current.same_presentation(shown))
                        {
                            return false;
                        }
                        match current {
                            Some(current) => shown.insert(row, current),
                            None => shown.remove(&row),
                        };
                        true
                    })
                    .collect()
            }
            // Not comparable now: every visible row reads its data again.
            Err(_) => {
                self.shown.borrow_mut().clear();
                visible.collect()
            }
        };
        // Listeners may read rows and the presenter: no borrow is held here.
        for row in changed {
            self.notify.row_changed(row);
        }
    }
}
impl Model for Rows {
    type Data = FileRow;
    fn row_count(&self) -> usize {
        let state = self.presenter.borrow();
        state.feed(self.pane).map_or_else(
            || {
                let pane = &state.panes[self.pane.index()];
                pane.display_len() + pane.parent_offset()
            },
            |feed| feed.entries.len(),
        )
    }
    fn row_data(&self, index: usize) -> Option<FileRow> {
        let row = self.presentation(&self.presenter.borrow(), index);
        // A delegate that read other data than the last refresh published must be
        // notified by the next one, whatever that refresh compares against.
        let mut shown = self.shown.borrow_mut();
        if shown
            .get(&index)
            .is_some_and(|shown| row.as_ref().is_none_or(|row| !row.same_presentation(shown)))
        {
            shown.remove(&index);
        }
        row
    }
    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl Rows {
    /// Row `index` as the panel shows it.
    fn presentation(&self, state: &Presenter, index: usize) -> Option<FileRow> {
        let pane = &state.panes[self.pane.index()];
        let feed = state.feed(self.pane);
        if feed.is_none() && pane.has_parent() && index == 0 {
            return Some(FileRow {
                identity: format!(
                    "{}:{}:parent",
                    pane.row_generation(),
                    pane.row_displayed_generation().0
                )
                .into(),
                name: "..".into(),
                parent_entry: true,
                prefix_end: 0,
                compressed: false,
                encrypted: false,
                browsable_archive: false,
                size: "".into(),
                size_state: 0,
                size_hint: "Parent folder".into(),
                icon: state.desktop.image(
                    &IconKey::action(ActionIcon::Parent),
                    IconPlace::Entry(self.pane),
                ),
                directory: true,
                selected: false,
                cursor: pane.parent_cursor,
                ..Default::default()
            });
        }
        let entry = state.preview_rows(self.pane).entry(index)?;
        let index = if feed.is_some() {
            index
        } else {
            index.checked_sub(pane.parent_offset())?
        };
        let metadata = if feed.is_none() && pane.showing_stream() {
            pane.metadata.get(&entry.id).unwrap_or(&entry.metadata)
        } else {
            &entry.metadata
        };
        let directory = matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink);
        let (size, size_state, size_running, size_hint) =
            if let Some(feed) = feed.filter(|_| directory) {
                feed.sizes.presentation(entry, state)
            } else if directory {
                size_presentation::folder_size(
                    pane.folder_size(entry),
                    pane.folder_size_running(entry),
                    pane.size_scan_covers(entry) && pane.tree_view().is_none(),
                    state.preferences.values.size_display,
                    &state.number_locale,
                )
            } else {
                (
                    metadata
                        .size
                        .map(|bytes| {
                            size_presentation::file_size(
                                bytes,
                                state.preferences.values.size_display,
                                &state.number_locale,
                            )
                        })
                        .unwrap_or_else(|| "—".into()),
                    0,
                    false,
                    "File length from backend metadata.".into(),
                )
            };
        let (modified_date, modified_time) = time_presentation::modified_columns(metadata);
        let preferences = &state.preferences.values;
        let detailed = state.panel_view_mode(self.pane) == PanelViewMode::Detailed;
        let extra = if detailed && feed.is_none() {
            state.detailed_column_metadata(self.pane, entry.id)
        } else {
            None
        };
        // The comparison's verdict, worded only for the rows Slint asks for.
        let (compare_mark, compare_detail) = if feed.is_some() {
            Default::default()
        } else {
            state.comparison_badge(self.pane, entry, metadata)
        };
        let filename_style = feed
            .is_none()
            .then(|| state.filename_style(self.pane, entry))
            .flatten();
        let folder = feed
            .and_then(|_| entry.path.parent())
            .map(|path| shown_text(&path.to_string_lossy()))
            .unwrap_or_default();
        let tree_row = feed.is_none().then(|| pane.tree_row(index)).flatten();
        let thumbnail = state.thumbnail_image(self.pane, entry);
        let preview = thumbnail.is_some() && thumbnail_presentation::is_preview(entry);
        let name = shown_text(&entry.display_name);
        let (thumbnail_stem, thumbnail_extension, thumbnail_stem_end) =
            thumbnail_name_parts(&name, directory);
        Some(FileRow {
            // Include intent and committed generations: a pending refresh may keep
            // the old rows visible, and a provider may recycle IDs at its commit.
            identity: feed
                .map_or_else(|| pane.row_identity(entry), |feed| feed.row_identity(entry))
                .into(),
            folder_tail: crate::path_tail(&folder),
            folder,
            name,
            thumbnail_stem,
            thumbnail_extension,
            thumbnail_stem_end,
            parent_entry: false,
            tree_depth: tree_row.map_or(0, |row| row.depth as i32),
            tree_disclosure: tree_row.map_or_else(
                || {
                    if feed.is_some() {
                        0
                    } else {
                        pane.root_presence_disclosure(entry)
                    }
                },
                |row| match row.disclosure {
                    TreeDisclosure::None => 0,
                    TreeDisclosure::Unknown => 1,
                    TreeDisclosure::Loading => 2,
                    TreeDisclosure::Collapsed => 3,
                    TreeDisclosure::Expanded => 4,
                    TreeDisclosure::Empty => 5,
                    TreeDisclosure::Failed => 6,
                },
            ),
            tree_error: shown_text(tree_row.map_or_else(
                || {
                    if feed.is_some() {
                        ""
                    } else {
                        pane.root_presence_error(entry.id)
                    }
                },
                |row| row.error.as_deref().unwrap_or_default(),
            )),
            tree_expanded: tree_row.is_some_and(|row| row.expanded),
            // The search highlight ends at a byte of the raw name; the shown name escapes
            // explicit bidirectional controls before it.
            prefix_end: i32::try_from(visible_name_offset(
                &entry.display_name,
                feed.map_or_else(
                    || pane.search_prefix_end(index),
                    |feed| feed.projection.prefix_end(index),
                ),
            ))
            .unwrap_or(0),
            compressed: metadata.compression == CompressionStatus::Compressed,
            encrypted: entry.virtual_node.as_ref().is_some_and(|node| {
                node.access.encryption != midnight_core::ArchiveEncryption::None
            }),
            browsable_archive: feed.is_none() && state.can_browse_archive(entry),
            // Hidden items, and files cut to the clipboard until a Paste moves them.
            dim_icon: detail_attributes::dim_icon(metadata) || state.is_cut(&entry.path),
            size: size.into(),
            size_state,
            size_running,
            size_hint: size_hint.into(),
            warning_revision: if size_state == 3 {
                feed.map_or_else(
                    || pane.folder_warning_revision(entry),
                    |feed| format!("results:{}:{}", feed.rows_serial, feed.revision),
                )
                .into()
            } else {
                Default::default()
            },
            modified_date,
            modified_time,
            attributes: if detailed && preferences.show_attributes_column {
                detail_attributes::column_value(entry, metadata).into()
            } else {
                SharedString::default()
            },
            creation_time: if detailed && preferences.show_creation_time_column {
                time_presentation::creation_time(extra)
            } else {
                SharedString::default()
            },
            file_type: if detailed && preferences.show_file_type_column {
                file_type_label(entry)
            } else {
                SharedString::default()
            },
            link_target: extra
                .filter(|_| preferences.show_link_target_column)
                .and_then(|metadata| metadata.link_target.as_ref())
                .map_or_else(SharedString::default, |path| {
                    shown_text(&path.to_string_lossy())
                }),
            folder_link: entry.kind == EntryKind::DirectoryLink,
            link: matches!(entry.kind, EntryKind::DirectoryLink | EntryKind::Symlink),
            icon: thumbnail.unwrap_or_else(|| {
                state.desktop.entry_image(
                    &IconKey::for_entry(entry),
                    IconPlace::Entry(self.pane),
                    feed.is_none() && state.can_browse_archive(entry),
                )
            }),
            preview,
            directory,
            selected: feed.map_or_else(|| pane.selection_visible(entry), |feed| feed.marked(index)),
            cursor: feed.map_or_else(
                || pane.cursor == Some(entry.id),
                |feed| feed.cursor == index,
            ),
            compare_mark,
            compare_detail: compare_detail.into(),
            color_rule: filename_style.is_some(),
            custom_foreground: filename_style.is_some_and(|style| style.foreground.is_some()),
            foreground: color_options::color(
                filename_style
                    .and_then(|style| style.foreground)
                    .unwrap_or_default(),
            ),
            custom_background: filename_style.is_some_and(|style| style.background.is_some()),
            background: color_options::color(
                filename_style
                    .and_then(|style| style.background)
                    .unwrap_or_default(),
            ),
        })
    }
}

fn file_type_label(entry: &Entry) -> SharedString {
    shown_text(&entry.file_type_label())
}

fn thumbnail_name_parts(name: &str, directory: bool) -> (SharedString, SharedString, i32) {
    if !directory
        && let Some((stem, extension)) = name.rsplit_once('.')
        && !stem.is_empty()
        && !extension.is_empty()
        && let Ok(stem_end) = i32::try_from(stem.len())
    {
        return (stem.into(), name[stem.len()..].into(), stem_end);
    }
    Default::default()
}

/// A file or folder name, a path, or text that embeds them, as a window shows it: explicit
/// bidirectional controls become visible escapes (`midnight_core::visible_name`). Raw names
/// and paths stay the identities that operations, search and the clipboard use.
pub(crate) fn shown_text(text: &str) -> SharedString {
    visible_name(text).as_ref().into()
}

/// The end of a shown path that a shortened path label keeps in view: its last component
/// with the separator before it (`/home/user/report` → `/report`). The label then omits
/// the middle, so saved folders with a common parent stay distinct. Empty when there is
/// no separator before a last component; such a label omits its end.
pub(crate) fn path_tail(shown: &str) -> SharedString {
    let trimmed = shown.trim_end_matches(['/', '\\']);
    trimmed
        .rfind(['/', '\\'])
        .map(|separator| SharedString::from(&shown[separator..]))
        .unwrap_or_default()
}

/// A shown name on a line of its own, kept left to right as the rest of the window:
/// without the isolation marks, `עברית.txt` would show as `txt.עברית` because its first
/// strong character is right-to-left. `shown` is already [`shown_text`]; the marks are
/// added after it, so they are never escaped, and only to displayed text.
pub(crate) fn isolated_name(shown: &str) -> String {
    format!("\u{2066}{shown}\u{2069}")
}

/// [`shown_text`] in place; text without such controls keeps its allocation.
pub(crate) fn make_shown(text: &mut SharedString) {
    let shown = match visible_name(text) {
        std::borrow::Cow::Owned(shown) => shown,
        std::borrow::Cow::Borrowed(_) => return,
    };
    *text = shown.into();
}

fn format_size(bytes: u64, locale: &NumberLocale) -> String {
    const UNITS: [(&str, u64); 4] = [
        ("TiB", 1 << 40),
        ("GiB", 1 << 30),
        ("MiB", 1 << 20),
        ("KiB", 1 << 10),
    ];
    for (position, (unit, divisor)) in UNITS.into_iter().enumerate() {
        if bytes >= divisor {
            let tenths = (u128::from(bytes) * 10 + u128::from(divisor) / 2) / u128::from(divisor);
            // Rounding can reach the next unit: 1,048,575 B is "1.0 MiB",
            // never "1024.0 KiB".
            let (unit, tenths) = match position.checked_sub(1).map(|larger| UNITS[larger]) {
                Some((larger, _)) if tenths >= 10_240 => (larger, 10),
                _ => (unit, tenths),
            };
            return format!(
                "{}{}{} {unit}",
                locale.format_u64((tenths / 10) as u64),
                locale.decimal_separator,
                tenths % 10
            );
        }
    }
    format!("{} B", locale.format_u64(bytes))
}
fn pane(id: i32) -> PaneId {
    if id == 0 { PaneId::Left } else { PaneId::Right }
}
fn column(id: i32) -> SortColumn {
    match id {
        1 => SortColumn::Size,
        2 => SortColumn::Modified,
        3 => SortColumn::Type,
        4 => SortColumn::Attributes,
        5 => SortColumn::Created,
        6 => SortColumn::FileType,
        7 => SortColumn::LinkTarget,
        _ => SortColumn::Name,
    }
}
fn column_index(column: SortColumn) -> i32 {
    match column {
        SortColumn::Name => 0,
        SortColumn::Size => 1,
        SortColumn::Modified => 2,
        SortColumn::Type => 3,
        SortColumn::Attributes => 4,
        SortColumn::Created => 5,
        SortColumn::FileType => 6,
        SortColumn::LinkTarget => 7,
    }
}

/// Refresh visible properties and lazy model notifications from current presenter state.
/// Release mutable presenter borrows first: Slint can synchronously read its row models.
pub fn refresh(window: &MainWindow, presenter: &Presenter) {
    user_command_presentation::refresh(window, presenter);
    refresh_properties(window, presenter, true);
}

fn refresh_properties(window: &MainWindow, presenter: &Presenter, reset_rows: bool) {
    update_presentation::remember_number_locale(&presenter.number_locale);
    // Native tools copy the owner appearance below; publish this revision first.
    if presenter.window_geometry_ready() {
        window.set_app_icon_index(presenter.preferences.values.app_icon.index());
    }
    window.invoke_apply_fonts(
        presenter.preferences.values.font_family.as_str().into(),
        i32::from(presenter.preferences.values.desktop_font_size),
        i32::from(presenter.preferences.values.touch_font_size),
    );
    window.invoke_apply_preferences(
        presenter.preferences.theme_index(),
        presenter.preferences.density_index(),
    );
    window.set_dark_theme_index(presenter.preferences.values.dark_theme.index());
    window.set_light_theme_index(presenter.preferences.values.light_theme.index());
    window.invoke_refresh_content_appearance();
    window.set_left_native_filesystem(presenter.panes[0].native_capabilities());
    window.set_right_native_filesystem(presenter.panes[1].native_capabilities());
    window.set_left_can_measure_folders(presenter.panes[0].can_measure_folders());
    window.set_right_can_measure_folders(presenter.panes[1].can_measure_folders());
    user_command_settings_presentation::refresh(window, presenter);
    editor_options_presentation::refresh(window, presenter);
    settings_file_presentation::refresh(window, presenter);
    comparator_options_presentation::refresh(window, presenter);
    window.invoke_refresh_find_windows();
    window.invoke_refresh_checksum_windows();
    window.global::<CommandOutputHub>().invoke_refresh();
    window.invoke_refresh_file_list_window();
    window.invoke_refresh_file_list_viewer();
    window.invoke_refresh_warning_viewer();
    window.invoke_refresh_find_viewer();
    window.invoke_refresh_clipboard_viewer();
    archive_options::refresh(window, presenter);
    color_options::refresh(window, presenter);
    plugin_options::refresh(window, presenter);
    drag_bridge::refresh(window, presenter);
    commander_presentation::refresh(window, presenter);
    metadata_presentation::refresh(window, presenter);
    about_licenses::refresh(window, presenter);
    installation_notice_bridge::refresh(window, presenter);
    shortcut_bridge::refresh_bindings(window, presenter);
    shell_bridge::update(window, presenter);
    operation_presentation::refresh(window, presenter);
    window.invoke_refresh_operation_windows();
    let action_icons = action_icons::palette(presenter);
    if !window.get_action_icons().same_presentation(&action_icons) {
        // Every toolbar, pane and dialog binds this palette; republishing an
        // unchanged one (any absent icon compares unequal) repaints them all.
        window.set_action_icons(action_icons);
    }
    panel_models::refresh(window, presenter);
    let mut choices = navigation_models::ordered_choices(presenter);
    window.set_network_discovery_available(presenter.network_available);
    let locations = navigation_models::toolbar_choices(presenter, &choices);
    let selected_key = |pane: PaneId| {
        if presenter.panes[pane.index()].visible_storage_kind() == StorageKind::Network {
            return Some(SharedString::from(presenter.network_choice_token()));
        }
        usize::try_from(presenter.navigation_choice_index(pane))
            .ok()
            .map(|index| SharedString::from(presenter.navigation_choice_token(index)))
    };
    let left_key = selected_key(PaneId::Left);
    let right_key = selected_key(PaneId::Right);
    let hot_paths = panel_models::bookmark_choices(presenter);
    choices.extend(hot_paths.iter().cloned());
    // Hot Paths retain their explicit numbering and order after system locations.
    let as_other_key = presenter.shortcut_key("panel.as-other");
    choices.push(NavigationChoiceRow {
        identity: "other-panel".into(),
        label: if as_other_key.is_empty() {
            "As Other Panel".into()
        } else {
            format!("{as_other_key} As Other Panel").into()
        },
        compact_label: "As Other Panel".into(),
        tooltip: if as_other_key.is_empty() {
            "Open the other panel's current folder.".into()
        } else {
            format!(
                "Open the other panel's current folder ({}).",
                presenter.shortcut_hint("panel.as-other")
            )
            .into()
        },
        icon: presenter
            .desktop
            .image(&IconKey::action(ActionIcon::OpenPath), IconPlace::Location),
        kind: LocationRole::Documents,
    });
    let position = |key: Option<SharedString>| {
        key.and_then(|key| choices.iter().position(|choice| choice.identity == key))
            .map_or(-1, |index| index as i32)
    };
    let left_choice = position(left_key);
    let right_choice = position(right_key);
    navigation_models::update(
        window.get_navigation_choices(),
        choices.clone(),
        |choice| choice.identity.clone(),
        |model| window.set_navigation_choices(model),
    );
    window.set_navigation_revision(presenter.navigation_choices_revision() as i32);
    window.set_left_navigation_index(left_choice);
    window.set_right_navigation_index(right_choice);
    let tab_rows = |pane| {
        presenter
            .tabs(pane)
            .into_iter()
            .map(|tab| TabRow {
                identity: tab.id.0.to_string().into(),
                label: shown_text(&tab.title),
                path: shown_text(&tab.display_path),
                active: tab.active,
            })
            .collect::<Vec<_>>()
    };
    update_model(window.get_left_tabs(), tab_rows(PaneId::Left), |model| {
        window.set_left_tabs(model)
    });
    update_model(window.get_right_tabs(), tab_rows(PaneId::Right), |model| {
        window.set_right_tabs(model)
    });
    update_model(
        window.get_bookmarks(),
        presenter
            .bookmarks()
            .iter()
            .map(|bookmark| {
                let path = shown_text(&bookmark.display_text());
                BookmarkRow {
                    identity: bookmark.id.0.to_string().into(),
                    label: shown_text(&bookmark.name),
                    path_tail: path_tail(&path),
                    path,
                    slot: i32::from(bookmark.slot.unwrap_or(0)),
                    note: SharedString::new(),
                }
            })
            // Inactive hot paths of another system can be renumbered or removed.
            .chain(presenter.foreign_hot_paths().iter().map(|hot_path| {
                let path = shown_text(&hot_path.location);
                BookmarkRow {
                    identity: hot_path.id.0.to_string().into(),
                    label: path.clone(),
                    path_tail: path_tail(&path),
                    path,
                    slot: i32::from(hot_path.slot.unwrap_or(0)),
                    note: shown_text(&settings_file_presentation::unavailable(hot_path.system)),
                }
            }))
            .collect(),
        |model| window.set_bookmarks(model),
    );
    let bookmark_name = |pane: PaneId| {
        let path = presenter.panes[pane.index()].display_path();
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        if name.len() > midnight_core::MAX_BOOKMARK_NAME_BYTES
            || name.trim().is_empty()
            || name.chars().any(char::is_control)
        {
            SharedString::from("Hot Path")
        } else {
            SharedString::from(name.as_ref())
        }
    };
    window.set_left_bookmark_name(bookmark_name(PaneId::Left));
    window.set_right_bookmark_name(bookmark_name(PaneId::Right));
    window.invoke_refresh_panel_filter_window();
    panel_choices::refresh(window, presenter);
    update_presentation::refresh(window, presenter);
    archive_passwords::refresh(window, presenter);
    network_sign_in::refresh(window, presenter);
    window.invoke_refresh_hot_paths_window();
    let volume_icons = presenter
        .volumes
        .iter()
        .map(|volume| {
            presenter.desktop.image(
                &if volume.id == "home" {
                    IconKey::folder()
                } else {
                    IconKey::for_drive(&volume.root)
                },
                IconPlace::Location,
            )
        })
        .collect();
    update_model_by(
        window.get_volume_icons(),
        volume_icons,
        slint::Image::same_presentation,
        |model| window.set_volume_icons(model),
    );
    if let Some(fonts) = window
        .get_font_choices()
        .as_any()
        .downcast_ref::<font_model::FontRows>()
    {
        window.set_font_index(fonts.refresh(presenter));
    }
    window.set_font_list_ready(presenter.fonts_ready());
    window.set_restored_panel_ratio(
        f32::from(presenter.preferences.values.panel_split_basis_points) / 10_000.0,
    );
    // A failure of background work nobody asked for also uses this line
    // (`DesktopState::report_background`). A directory comparison does not: its
    // progress is in its dialog and its result below the panel that was active.
    window.set_desktop_feedback_important(
        !presenter.desktop.error.is_empty() || presenter.desktop.background.is_some(),
    );
    window.set_preferences_unsaved(presenter.preferences.unsaved);
    window.set_preferences_saving(presenter.preferences.saving);
    window.set_preferences_ready(presenter.window_geometry_ready());
    window.set_preferences_save_status(shown_text(&presenter.preferences_save_status()));
    window.set_preferences_save_failed(!presenter.preferences.save_error.is_empty());
    let options = &presenter.preferences.options;
    window.set_options_busy(options.accepting || options.saving);
    window.set_options_committing(options.saving);
    let feedback = options.feedback_revision.to_string();
    if window.get_options_feedback_revision() != feedback {
        window.set_options_feedback_revision(feedback.into());
        if let Some(topic) = options.error_topic {
            window.set_options_topic_index(topic);
        }
    }
    window.set_options_open(options.open);
    let mode_index = |mode| match mode {
        PanelViewMode::Detailed => 0,
        PanelViewMode::Brief => 1,
        PanelViewMode::Thumbnails => 2,
    };
    window.set_left_view_mode(mode_index(presenter.panel_view_mode(PaneId::Left)));
    window.set_right_view_mode(mode_index(presenter.panel_view_mode(PaneId::Right)));
    window.set_thumbnails_enabled(presenter.preferences.values.thumbnails_enabled);
    window.set_thumbnails_network(presenter.preferences.values.thumbnails_network);
    window.set_thumbnails_archives(presenter.preferences.values.thumbnails_archives);
    window.set_thumbnail_size(i32::from(presenter.preferences.values.thumbnail_size));
    window.set_quick_search_filter(presenter.preferences.values.quick_search_filter);
    window.set_show_system_folders(presenter.preferences.values.show_system_folders);
    window.set_keep_replaced_files(presenter.preferences.values.keep_replaced_files);
    window.set_drop_confirmation_index(match presenter.preferences.values.drop_confirmation {
        DropConfirmation::Never => 0,
        DropConfirmation::WhenAdvisable => 1,
        DropConfirmation::Always => 2,
    });
    window.set_active_pane(presenter.active.index() as i32);
    window.set_volumes_revision(presenter.volumes_revision);
    // Capture presentation before a pending listing can shrink the virtualized model.
    // Only a terminal backend result for this pane can finish this snapshot.
    let was_loading = [window.get_left_loading(), window.get_right_loading()];
    for (index, loading) in was_loading.into_iter().enumerate() {
        if !loading && presenter.panes[index].loading_shown() {
            window.invoke_remember_navigation_viewport(index as i32);
        }
    }
    let mut reveal = [false; 2];
    for (index, model) in [window.get_left_rows(), window.get_right_rows()]
        .iter()
        .enumerate()
    {
        let p = &presenter.panes[index];
        let side = pane(index as i32);
        let feed = presenter.feed(side);
        let context = feed
            .map_or_else(
                || p.search.input_context.0.to_string(),
                |feed| format!("results:{}", feed.session_id),
            )
            .into();
        let (query, pending, matches) = if let Some(feed) = feed {
            let view = &feed.projection;
            (
                view.desired.query.as_str().into(),
                view.search_pending(),
                view.matches.len(),
            )
        } else {
            (
                p.search.query.as_str().into(),
                p.search.pending,
                p.search_match_count(),
            )
        };
        let matches = i32::try_from(matches).unwrap_or(i32::MAX);
        if index == 0 {
            if window.get_left_search_context() != context {
                window.invoke_reset_files_input(0);
            }
            window.set_left_search_context(context);
            window.set_left_search_query(query);
            window.set_left_search_pending(pending);
            window.set_left_search_count(matches);
        } else {
            if window.get_right_search_context() != context {
                window.invoke_reset_files_input(1);
            }
            window.set_right_search_context(context);
            window.set_right_search_query(query);
            window.set_right_search_pending(pending);
            window.set_right_search_count(matches);
        }
        if let Some(rows) = model.as_any().downcast_ref::<Rows>() {
            if presenter.panel_view_mode(side) == PanelViewMode::Brief {
                brief_layout::refresh(window, rows, presenter);
            }
            let (first, end) = if index == 0 {
                (
                    window.get_left_visible_row_start(),
                    window.get_left_visible_row_end(),
                )
            } else {
                (
                    window.get_right_visible_row_start(),
                    window.get_right_visible_row_end(),
                )
            };
            if feed.is_some() {
                rows.refresh_structure(
                    RowStructure::from_presenter(presenter, side),
                    None,
                    first.max(0) as usize,
                    end.max(0) as usize,
                    true,
                );
            } else {
                rows.refresh(p, first.max(0) as usize, end.max(0) as usize, reset_rows);
            }
        }
        // The path editor starts from this text; `Presenter::navigate_text` maps it back.
        let location = shown_text(&p.display_location_text());
        let view = if index == 0 {
            window.global::<FeedPresentation>().get_left()
        } else {
            window.global::<FeedPresentation>().get_right()
        };
        let cursor = if view.open {
            view.cursor
        } else {
            p.cursor_index().map_or(-1, |i| i as i32)
        };
        let sort = if view.open {
            view.sort_column
        } else {
            column_index(p.sort.column)
        };
        let descending = if view.open {
            view.descending
        } else {
            p.sort.descending
        };
        // A navigation key shows the cursor row even when the cursor stays.
        let requested = p.reveal_cursor.take();
        reveal[index] = (view.open || !p.preserve_viewport)
            && (requested
                || if index == 0 {
                    window.get_left_path() != location || window.get_left_cursor() != cursor
                } else {
                    window.get_right_path() != location || window.get_right_cursor() != cursor
                });
        let volume = presenter
            .volumes
            .iter()
            .enumerate()
            .filter(|(_, v)| p.display_path().starts_with(&v.root))
            .max_by_key(|(_, v)| v.root.components().count())
            .map_or(-1, |(i, _)| i as i32);
        let items = p
            .tree_view()
            .map_or_else(|| p.rows().len(), |view| view.rows.len());
        let count = |count: usize| presenter.number_locale.format_u64(count as u64);
        let mut status = format!(
            "{} {}  ·  {} selected",
            count(items),
            if items == 1 { "item" } else { "items" },
            count(p.selected_count())
        );
        let hidden = p.hidden_count();
        if hidden > 0 {
            status.push_str(&format!("  ·  {} hidden", count(hidden)));
        }
        if p.size_scan.is_some() {
            status.push_str("  ·  Measuring folders…");
            let keys = presenter.shortcut_hint("panel.folder-sizes");
            if !keys.is_empty() {
                status.push_str(&format!(" ({keys} cancels)"));
            }
        }
        if let Some(space) = p.visible_space() {
            status.push_str(&format!(
                "  ·  {} free / {}",
                format_size(space.available, &presenter.number_locale),
                format_size(space.total, &presenter.number_locale)
            ));
        }
        let pane_id = if index == 0 {
            PaneId::Left
        } else {
            PaneId::Right
        };
        // Copying or inspecting the shown error maps it back (`Presenter::copy_panel_error`).
        if view.open {
            status = view.status.to_string();
        }
        let error = if view.open {
            SharedString::default()
        } else {
            shown_text(presenter.panel_error_text(pane_id))
        };
        // What Enter or a command did not do takes the pane's status row while it applies;
        // then the result of a directory comparison started from this pane, why a
        // Thumbnails view shows no previews, a failed filename-color match and the watch
        // status. None of them is a dialog or takes the keyboard.
        let (watch, watch_details): (SharedString, String) = if view.open {
            presenter
                .thumbnail_status(side)
                .map_or_else(Default::default, |info| {
                    (shown_text(&info.text), info.details)
                })
        } else if let Some(note) = presenter.search_note(pane_id) {
            (note.into(), String::new())
        } else if let Some((line, details)) = presenter.comparison_note(pane_id) {
            (shown_text(line), details.to_owned())
        } else if let Some(previews) = presenter.thumbnail_status(pane_id) {
            (shown_text(&previews.text), previews.details)
        } else if let Some(failure) = presenter.filename_colors_failure(pane_id) {
            (shown_text(&failure), String::new())
        } else {
            presenter
                .watch_notice(pane_id)
                .map_or((SharedString::new(), String::new()), |notice| {
                    (notice.text.into(), notice.details)
                })
        };
        if index == 0 {
            window.set_left_watch_status(watch);
            window.set_left_watch_details(shown_text(&watch_details));
            window.set_left_path(location);
            window.set_left_volume(volume);
            window.set_left_status(status.into());
            window.set_left_can_elevate(presenter.can_retry_directory_elevated(PaneId::Left));
            window.set_left_error(error);
            window.set_left_error_revision(p.error_revision().into());
            window.set_left_loading(!view.open && p.loading_shown());
            window.set_left_cursor(cursor);
            window.set_left_sort(sort);
            window.set_left_descending(descending);
        } else {
            window.set_right_watch_status(watch);
            window.set_right_watch_details(shown_text(&watch_details));
            window.set_right_path(location);
            window.set_right_volume(volume);
            window.set_right_status(status.into());
            window.set_right_can_elevate(presenter.can_retry_directory_elevated(PaneId::Right));
            window.set_right_error(error);
            window.set_right_error_revision(p.error_revision().into());
            window.set_right_loading(!view.open && p.loading_shown());
            window.set_right_cursor(cursor);
            window.set_right_sort(sort);
            window.set_right_descending(descending);
        }
    }
    let [left_hold, right_hold] = presenter.mutation_holds();
    window.set_left_mutation_hold(left_hold.code());
    window.set_right_mutation_hold(right_hold.code());
    window.set_mutation_job_text(presenter.mutation_job_text().into());
    navigation_models::update(
        window.get_left_locations(),
        navigation_models::locations(
            &locations,
            usize::try_from(left_choice)
                .ok()
                .and_then(|index| choices.get(index))
                .map(|row| row.identity.as_str()),
        ),
        |location| location.identity.clone(),
        |model| window.set_left_locations(model),
    );
    navigation_models::update(
        window.get_right_locations(),
        navigation_models::locations(
            &locations,
            usize::try_from(right_choice)
                .ok()
                .and_then(|index| choices.get(index))
                .map(|row| row.identity.as_str()),
        ),
        |location| location.identity.clone(),
        |model| window.set_right_locations(model),
    );
    let active = &presenter.panes[presenter.active.index()];
    let directory = active.terminal_directory();
    if !active.native_capabilities() {
        window.set_archive_command_directory(directory.map_or_else(SharedString::new, |folder| {
            shown_text(&folder.to_string_lossy())
        }));
    }
    window.set_terminal_ready(
        presenter.desktop.shell.is_some()
            && presenter.desktop.terminal_pending.is_none()
            && directory.is_some(),
    );
    window.set_terminal_available(presenter.desktop.shell.is_some());
    window.set_windows_shells(matches!(
        presenter.desktop.shell,
        Some(ShellFlavor::PowerShell | ShellFlavor::Cmd)
    ));
    let terminal_choices = presenter.terminal_choices();
    let previous_choices = window.get_terminal_choices();
    if previous_choices.row_count() != terminal_choices.len()
        || terminal_choices
            .iter()
            .enumerate()
            .any(|(index, label)| previous_choices.row_data(index).as_deref() != Some(*label))
    {
        window.set_terminal_choices(
            Rc::new(VecModel::from(
                terminal_choices
                    .iter()
                    .map(|label| SharedString::from(*label))
                    .collect::<Vec<_>>(),
            ))
            .into(),
        );
    }
    window.set_terminal_index(presenter.terminal_index());
    window.set_command_hint(presenter.terminal_hint().into());
    window.set_desktop_status(shown_text(if !presenter.desktop.error.is_empty() {
        &presenter.desktop.error
    } else if let Some(background) = &presenter.desktop.background {
        background
    } else {
        &presenter.desktop.status
    }));
    // Notice windows copy these; Copy details reads the presenter's own text.
    if let Some((title, body)) = &presenter.desktop.notice {
        window.set_message_title(shown_text(title));
        window.set_message_body(shown_text(body));
        window.set_message_path(shown_text(&presenter.desktop.notice_path));
        window.set_message_details(shown_text(&presenter.desktop.notice_details));
        window.set_message_can_authorize(presenter.notice_can_authorize());
        update_strings(
            window.get_message_choices(),
            presenter
                .desktop
                .notice_choices
                .iter()
                .map(|choice| shown_text(choice))
                .collect(),
            |choices| window.set_message_choices(choices),
        );
        update_strings(
            window.get_message_choice_hints(),
            presenter
                .desktop
                .notice_choice_hints
                .iter()
                .map(|hint| shown_text(hint))
                .collect(),
            |hints| window.set_message_choice_hints(hints),
        );
        window.set_message_cancel(presenter.desktop.notice_cancel);
        window.set_message_error(presenter.desktop.notice_error);
        window.set_message_generation(presenter.desktop.notice_generation);
    }
    if window.get_toast_generation() != presenter.desktop.toast_generation {
        window.set_toast_text(shown_text(&presenter.desktop.toast));
        window.set_toast_generation(presenter.desktop.toast_generation);
    }
    window.invoke_refresh_information_windows();
    window.invoke_refresh_jobs_window(false);
    window.invoke_refresh_decision_windows();
    let labels: Vec<SharedString> = presenter
        .volumes
        .iter()
        .map(|v| {
            shown_text(&volume_presentation::menu_label(
                v,
                volume_presentation::details(presenter, v),
                &presenter.number_locale,
            ))
        })
        .collect();
    update_strings(window.get_volumes(), labels, |model| {
        window.set_volumes(model)
    });
    update_strings(
        window.get_volume_short_labels(),
        presenter
            .volumes
            .iter()
            .map(|v| shown_text(&v.label))
            .collect(),
        |model| window.set_volume_short_labels(model),
    );
    update_strings(
        window.get_volume_tooltips(),
        presenter
            .volumes
            .iter()
            .map(|v| {
                shown_text(&volume_presentation::volume_tooltip(
                    v,
                    volume_presentation::details(presenter, v),
                    &presenter.number_locale,
                ))
            })
            .collect(),
        |model| window.set_volume_tooltips(model),
    );
    if reveal[0] {
        window.invoke_reveal_left();
    }
    if reveal[1] {
        window.invoke_reveal_right();
    }
    for (index, loading) in was_loading.into_iter().enumerate() {
        let pane = &presenter.panes[index];
        if loading && !pane.loading_shown() {
            window.invoke_finish_navigation_viewport(index as i32, !pane.error.is_empty());
        }
    }
    directory_link_tooltip::refresh(window, presenter);
    tooltip::synchronize(window);
    // Every refresh path ends here, including callback handlers; hosts only wake work.
    window.invoke_presentation_changed();
}

fn update_strings(
    current: ModelRc<SharedString>,
    values: Vec<SharedString>,
    set: impl FnOnce(ModelRc<SharedString>),
) {
    if current.row_count() != values.len()
        || values
            .iter()
            .enumerate()
            .any(|(index, value)| current.row_data(index).as_ref() != Some(value))
    {
        set(Rc::new(VecModel::from(values)).into());
    }
}

fn update_model<T: Clone + PartialEq + 'static>(
    current: ModelRc<T>,
    values: Vec<T>,
    set: impl FnOnce(ModelRc<T>),
) {
    update_model_by(current, values, T::eq, set);
}

/// Replace a model only when a row differs under `same`. Rows holding Slint
/// images use [`SamePresentation`]: an absent image never equals itself.
fn update_model_by<T: Clone + 'static>(
    current: ModelRc<T>,
    values: Vec<T>,
    same: impl Fn(&T, &T) -> bool,
    set: impl FnOnce(ModelRc<T>),
) {
    if current.row_count() != values.len()
        || values
            .iter()
            .enumerate()
            .any(|(index, value)| !current.row_data(index).is_some_and(|old| same(&old, value)))
    {
        set(Rc::new(VecModel::from(values)).into());
    }
}

/// Close every tool window family owned by `window` before the application
/// hides it to exit. A visible owned window would otherwise keep Slint's event
/// loop running after the main window is gone. Each family retires its own
/// records and ignores late callbacks; calling this again is harmless.
pub fn close_tool_windows(window: &MainWindow) {
    window.invoke_close_find_windows();
    window.invoke_close_checksum_windows();
    window.global::<CommandOutputHub>().invoke_close_all();
    window.invoke_close_file_list_window();
    window.invoke_close_operation_windows();
    // A job's question is a dialog of its progress window: close it first.
    window.invoke_close_decision_windows();
    window.invoke_close_jobs_window();
    window.invoke_close_panel_filter_window();
    window.invoke_close_hot_paths_window();
    window.invoke_close_information_windows();
}

/// Register default application keys and cached hints on a standalone Slint window.
///
/// [`install`] includes this initializer. UI-only hosts that attach individual
/// callbacks can use it without a presenter or backend; native editors retain focus.
pub fn install_file_keys(window: &MainWindow) {
    brief_layout::install(window);
    panel_pointer::install(window);
    dialog_focus::install_key_focus(window);
    metadata_presentation::install_permissions(window);
    filename_colors::install(window);
    shortcut_bridge::install_default(window);
    tooltip::install(window).expect("install UI event observer after Slint initialization");
}

/// Install provider-free controls without enabling captured-owner actions.
/// Production hosts must use [`install_with_owned`] to enable Copy/Move,
/// captured clipboard actions and dragging with bounded reclamation.
pub fn install(
    window: &MainWindow,
    presenter: Rc<RefCell<Presenter>>,
    send: Rc<dyn Fn(Command) -> bool>,
) {
    install_with_owned(window, presenter, send, Rc::new(|| None));
}

/// Register callbacks with a nonblocking control sender and bounded owned-action factory.
/// Both send paths must refer to the same Engine command channel. The
/// control sender is only used for provider-free commands; all captured
/// owner construction/forwarding requires `begin_owned` to succeed first.
pub fn install_with_owned(
    window: &MainWindow,
    presenter: Rc<RefCell<Presenter>>,
    send: Rc<dyn Fn(Command) -> bool>,
    begin_owned: BeginOwned,
) {
    presenter.borrow_mut().require_owned_command_scope();
    brief_layout::install(window);
    panel_pointer::install(window);
    {
        let state = presenter.clone();
        let weak = window.as_weak();
        window
            .global::<InlineRename>()
            .on_draft(move |id, identity| {
                let Some(window) = weak.upgrade() else {
                    return InlineRenameDraft::default();
                };
                if window.get_focused_pane() != id {
                    return InlineRenameDraft::default();
                }
                state
                    .try_borrow()
                    .ok()
                    .and_then(|state| state.inline_rename_name(pane(id), identity.as_str()))
                    .map_or_else(InlineRenameDraft::default, |(name, kind)| {
                        InlineRenameDraft {
                            selection_end: operation_presentation::rename_selection_end(
                                &name,
                                Some(kind),
                            ) as i32,
                            name: name.into(),
                        }
                    })
            });
        let (state, weak, sender, begin) = (
            presenter.clone(),
            window.as_weak(),
            send.clone(),
            begin_owned.clone(),
        );
        window
            .global::<InlineRename>()
            .on_submit(move |id, identity, name| {
                let accepted = owned_commands::with_control_commands(
                    &state,
                    &begin,
                    sender.as_ref(),
                    |p, s| p.commit_inline_rename(pane(id), identity.as_str(), name.to_string(), s),
                )
                .unwrap_or(false);
                if let (Some(window), Ok(state)) = (weak.upgrade(), state.try_borrow()) {
                    refresh_properties(&window, &state, false);
                }
                accepted
            });
    }
    let owner = dialog_host::DialogOwner::new(window);
    let weak = window.as_weak();
    owner.set_input_gate(move |blocked| {
        if let Some(window) = weak.upgrade() {
            window.set_dialog_input_blocked(blocked);
            if blocked {
                window.global::<InlineRename>().invoke_cancel();
                window.invoke_cancel_function_press();
                window.invoke_release_function_press();
                window.set_scroll_interaction_active(false);
            }
        }
    });
    let weak = window.as_weak();
    owner.set_focus_fallback(move || {
        if let Some(window) = weak.upgrade() {
            window.invoke_focus_files();
        }
    });
    dialog_focus::install(window);
    about_licenses::install(window, presenter.clone(), send.clone());
    about_logo::install(window);
    preview_fit::install(window);
    information_windows::install(window, presenter.clone(), send.clone());
    installation_notice_bridge::install(window, presenter.clone(), send.clone());
    shortcut_bridge::install(window, presenter.clone(), send.clone());
    path_paste::install(window, presenter.clone(), send.clone());
    {
        let (state, send, weak) = (presenter.clone(), send.clone(), window.as_weak());
        window.on_view_clipboard_image(move || {
            state.borrow_mut().request_clipboard_image(send.as_ref());
            if let Some(window) = weak.upgrade() {
                refresh(&window, &state.borrow());
            }
        });
    }
    find_windows::install(window, presenter.clone(), send.clone(), begin_owned.clone());
    checksum_windows::install(window, presenter.clone(), send.clone());
    command_output_windows::install(window, presenter.clone(), send.clone());
    file_list_windows::install(window, presenter.clone(), send.clone());
    user_command_presentation::install(window, presenter.clone(), send.clone());
    user_command_settings_presentation::install(window, presenter.clone(), send.clone());
    editor_options_presentation::install(window, presenter.clone(), send.clone());
    settings_file_presentation::install(window, presenter.clone(), send.clone());
    comparator_options_presentation::install(window, presenter.clone(), send.clone());
    plugin_options::install(window, presenter.clone(), send.clone());
    archive_options::install(window, presenter.clone(), send.clone());
    color_options::install(window, presenter.clone(), send.clone());
    commander_presentation::bind(window, &presenter, &send);
    panel_filter_windows::install(window, presenter.clone(), send.clone());
    panel_choices::install(window, presenter.clone(), send.clone());
    update_presentation::install(window, presenter.clone(), send.clone());
    archive_passwords::install(window, presenter.clone(), send.clone());
    network_sign_in::install(window, presenter.clone(), send.clone());
    hot_path_windows::install(window, presenter.clone(), send.clone());
    metadata_presentation::bind(window, &presenter, &send);
    tooltip::install(window).expect("install tooltip event observer after Slint initialization");
    directory_link_tooltip::install(window, presenter.clone(), send.clone());
    {
        let (state, sender, begin) = (presenter.clone(), send.clone(), begin_owned.clone());
        scroll_input::install(window, move |visible, focused| {
            let _ =
                owned_commands::with_control_commands(&state, &begin, sender.as_ref(), |p, s| {
                    p.window_presence(visible, focused, s)
                });
        });
    }
    shell_bridge::install(window, presenter.clone(), send.clone(), begin_owned.clone());
    operation_windows::install(window, presenter.clone(), send.clone(), begin_owned.clone());
    let job_windows = jobs_windows::install(window, presenter.clone(), send.clone());
    decision_windows::install(window, presenter.clone(), send.clone(), job_windows);
    drag_bridge::install(window, presenter.clone(), send.clone(), begin_owned.clone());
    selection_bridge::install(window, presenter.clone(), send.clone());
    window.set_font_choices(Rc::new(font_model::FontRows::new(presenter.clone())).into());
    window.set_left_rows(ModelRc::new(Rows::new(presenter.clone(), PaneId::Left)));
    window.set_right_rows(ModelRc::new(Rows::new(presenter.clone(), PaneId::Right)));

    macro_rules! callback {
        ($name:ident, |$w:ident, $p:ident, $s:ident $(, $arg:ident)*| $body:block) => {
            callback!($name, true, |$w, $p, $s $(, $arg)*| $body);
        };
        ($name:ident, $reset:expr, |$w:ident, $p:ident, $s:ident $(, $arg:ident)*|
            $body:block) => {{
            let weak = window.as_weak(); let state = presenter.clone(); let sender = send.clone();
            let begin = begin_owned.clone();
            window.$name(move |$($arg),*| {
                let Some($w) = weak.upgrade() else { return; };
                if owned_commands::with_control_commands(
                    &state, &begin, sender.as_ref(), |$p, $s| $body,
                ).is_none() { return; }
                refresh_properties(&$w, &state.borrow(), $reset);
            });
        }};
    }
    callback!(on_activate, false, |w, p, _s, id| {
        p.active = pane(id);
        let _ = w;
    });
    callback!(on_authorize_message, false, |_w, p, s, generation| {
        p.retry_notice_authorized(generation, s);
    });
    callback!(on_choose_message, false, |_w, p, s, generation, index| {
        if let Ok(index) = usize::try_from(index) {
            p.choose_notice(generation, index, s);
        }
    });
    callback!(on_copy_message, false, |_w, p, s| {
        p.copy_notice_details(s);
    });
    callback!(
        on_diagnostic_notice_closed,
        false,
        |_w, p, _s, generation| {
            p.dismiss_diagnostic_notice(generation);
        }
    );
    callback!(on_retry_directory_elevated, |_w, p, s, id| {
        p.retry_directory_elevated(pane(id), s);
    });
    callback!(on_copy_panel_error, false, |_w, p, s, id, text| {
        p.copy_panel_error(pane(id), text.as_str(), s);
    });
    callback!(on_mutation, |w, p, s, id, action| {
        let kind = match action {
            0 => MutationKind::Rename,
            1 => MutationKind::Delete(DeleteMode::Trash),
            2 => MutationKind::Delete(DeleteMode::Permanent),
            3 => MutationKind::CreateDirectory,
            4 => MutationKind::CreateFile,
            _ => return,
        };
        p.panel_command(pane(id), s, |p| p.start_operation(pane(id), kind, s));
        let _ = w;
    });
    callback!(on_network_connections, |_w, p, s, disconnect| {
        if !s(Command::ManageNetworkConnections { disconnect }) {
            p.desktop.report(
                "Network connections",
                "Request queue is busy. Try again.".into(),
            );
        }
    });
    callback!(on_cancel_job, |_w, p, s, token| {
        if token.starts_with("command-job:") {
            p.cancel_user_command(token.as_str(), s);
        } else if token.starts_with("copy-job:") {
            p.cancel_copy(token.as_str(), s);
        } else {
            p.cancel_operation(
                token
                    .strip_prefix("metadata-job:")
                    .unwrap_or(token.as_str()),
                s,
            );
        }
    });
    callback!(on_pause_job, false, |_w, p, s, token, paused| {
        p.set_job_paused(token.as_str(), paused, s);
    });
    callback!(on_clear_finished_jobs, |_w, p, _s, without_errors| {
        p.clear_finished_jobs(without_errors);
    });
    callback!(on_copy_job_details, false, |_w, p, s, token| {
        if let Some(row) = job_presentation::rows(p)
            .into_iter()
            .find(|row| row.identity == token)
        {
            p.copy_viewer_text(row.detail.to_string(), s);
        }
    });
    {
        let weak = window.as_weak();
        let state = presenter.clone();
        window.on_resolve_copy(move |token| {
            let Some(window) = weak.upgrade() else {
                return;
            };
            let (metadata, copy_selected) = {
                let mut p = state.borrow_mut();
                let metadata = p
                    .operations
                    .metadata_conflicts
                    .iter()
                    .find(|conflict| token == format!("metadata-job:{}", conflict.id.0))
                    .cloned();
                let copy_selected = if metadata.is_none() {
                    p.resolve_copy_decision(token.as_str());
                    p.active_copy_decision()
                        .is_some_and(|(id, _)| token == format!("copy-job:{}", id.0))
                        || p.active_rename_decision()
                            .is_some_and(|(id, _)| token == format!("rename-job:{}", id.0))
                        || p.active_delete_decision().is_some_and(|(id, _)| {
                            token == id.0.to_string() || token == format!("delete-job:{}", id.0)
                        })
                } else {
                    false
                };
                (metadata, copy_selected)
            };
            // Native creation can query Presenter synchronously. Never hold its
            // mutable borrow across show/activation, including metadata Resolve.
            if let Some(conflict) = &metadata {
                metadata_presentation::show_conflict(&window, conflict, true);
            }
            refresh_properties(&window, &state.borrow(), true);
            if metadata.is_some() || copy_selected {
                window.invoke_open_decision_window(metadata.is_some(), true);
            }
        });
    }
    callback!(on_navigate, |w, p, s, id, text| {
        p.navigate_text(pane(id), text.as_str(), s);
        let _ = w;
    });
    callback!(on_navigation_choice, |w, p, s, id, token| {
        let navigated = if token.starts_with("system-location:") {
            p.choose_system_location(token.as_str(), s);
            false
        } else if token == "other-panel" {
            p.navigate_as_other_panel(pane(id), s)
        } else if token.starts_with("network:") {
            p.choose_network_choice(pane(id), token.as_str(), s)
        } else if let Some(bookmark) = panel_models::bookmark_id(p, token.as_str()) {
            p.open_bookmark(pane(id), bookmark, s)
        } else {
            p.choose_navigation_choice(pane(id), token.as_str(), s)
        };
        if navigated {
            p.active = pane(id);
            w.set_active_pane(id);
            w.invoke_focus_files();
        }
    });
    callback!(on_path_part, |w, p, s, id, token| {
        if p.navigate_path_part(pane(id), token.as_str(), s) {
            p.active = pane(id);
            w.set_active_pane(id);
            w.invoke_focus_files();
        }
    });
    callback!(on_path_copy, |_w, p, s, id, token| {
        p.copy_path_part(pane(id), token.as_str(), s);
    });
    callback!(on_open_terminal, |_w, p, s| {
        p.open_terminal(s);
    });
    callback!(on_open_terminal_elevated, |_w, p, s| {
        p.open_terminal_elevated(s);
    });
    callback!(on_history_choice, |w, p, s, id, forward, token| {
        if p.choose_history_entry(pane(id), forward, token.as_str(), s) {
            p.active = pane(id);
            w.set_active_pane(id);
            w.invoke_focus_files();
        }
    });
    callback!(on_detail_copy, |w, p, s, id, token| {
        p.copy_panel_detail(pane(id), token.as_str(), s);
        let _ = w;
    });
    callback!(on_glyph_fitting_changed, |w, p, s, index| {
        p.change_glyph_fitting(index, s);
        let _ = w;
    });
    callback!(on_wheel_speed_changed, |w, p, s, index| {
        p.change_wheel_speed(index, s);
        let _ = w;
    });
    callback!(on_scroll_glide_changed, |w, p, s, index| {
        p.change_scroll_glide(index, s);
        let _ = w;
    });
    callback!(on_sizes_format_changed, |w, p, s, bytes| {
        p.change_size_display(bytes, s);
        let _ = w;
    });
    callback!(on_remember_command_history_changed, |w, p, s, remember| {
        p.change_remember_command_history(remember, s);
        let _ = w;
    });
    callback!(
        on_disk_io_concurrency_changed,
        |w, p, s, automatic, maximum| {
            p.change_disk_io_concurrency(automatic, maximum, s);
            let _ = w;
        }
    );
    callback!(on_command_history_clear, |w, p, s| {
        p.clear_command_history(s);
        let _ = w;
    });
    callback!(on_command_history_choice, |w, p, _s, token| {
        if let Some(command) = p.recall_command(token.as_str()) {
            let cursor = i32::try_from(command.len()).unwrap_or(i32::MAX);
            w.invoke_set_command(command.into(), cursor);
            w.invoke_focus_command();
        }
    });
    callback!(on_command_history_step, |w, p, _s, older| {
        if let Some(command) = p.rotate_command_history(older, w.get_command_text().as_str()) {
            let cursor = i32::try_from(command.len()).unwrap_or(i32::MAX);
            w.invoke_set_history_command(command.into(), cursor);
        }
    });
    {
        let state = presenter.clone();
        window.on_command_history_reset(move || {
            if let Ok(mut presenter) = state.try_borrow_mut() {
                presenter.reset_command_history_cursor();
            }
        });
    }
    callback!(on_tab_number, |w, p, s, id, number| {
        if p.select_tab_number(pane(id), number, s) {
            p.active = pane(id);
            w.set_active_pane(id);
            w.invoke_focus_files();
        }
    });
    callback!(on_volume, |w, p, s, id, volume| {
        p.choose_volume(pane(id), volume as usize, s);
        let _ = w;
    });
    callback!(on_action, |w, p, s, id, action| {
        let id = pane(id);
        p.active = id;
        w.set_active_pane(id.index() as i32);
        w.invoke_focus_files();
        match action {
            0 | 2 | 4 if p.feed(id).is_some() => p.feed_close(id),
            0 => {
                p.history(id, -1, s);
            }
            1 => {
                p.history(id, 1, s);
            }
            2 => {
                p.up(id, s);
            }
            4 => {
                p.go_root(id, s);
            }
            5 => p.toggle_hidden_files(s),
            6 => {
                if p.show_feed_location(id, id.other(), s) {
                    w.set_panel_zoomed(false);
                    if w.get_compact_window() {
                        p.active = id.other();
                        w.set_active_pane(p.active.index() as i32);
                        w.invoke_focus_files();
                    }
                }
            }
            _ => p.refresh_all(s),
        }
    });
    callback!(on_sort, |w, p, s, id, col| {
        let id = pane(id);
        p.active = id;
        w.set_active_pane(id.index() as i32);
        w.invoke_focus_files();
        if col == 8 {
            if let Some(feed) = p.feed(id) {
                let current = feed.projection.desired.sort;
                p.request_feed_sort(
                    id,
                    FindSortSpec {
                        column: FindSortColumn::Path,
                        descending: current.column == FindSortColumn::Path && !current.descending,
                    },
                    s,
                );
            }
        } else {
            p.sort(id, column(col), s);
        }
    });
    callback!(on_bulk_selection, |w, p, s, id, operation| {
        let operation = match operation {
            0 => SelectionOperation::All,
            1 => SelectionOperation::Clear,
            2 => SelectionOperation::Invert,
            3 => SelectionOperation::FilesOnly,
            4 => SelectionOperation::InvertAll,
            5 => SelectionOperation::ClearFilesOnly,
            // Keypad + and −: Select/Deselect by mask; * inverts like the dialog.
            6 | 7 => {
                p.active = pane(id);
                w.set_active_pane(id);
                p.open_mask_selection(pane(id), operation == 6);
                return;
            }
            8 => p.mask_invert_operation(),
            _ => return,
        };
        let id = pane(id);
        p.active = id;
        w.set_active_pane(id.index() as i32);
        if p.feed(id).is_some() {
            p.feed_action(id, presenter::find::feed::FeedAction::Bulk(operation), s);
        } else {
            p.bulk_selection(id, operation, s);
        }
    });
    callback!(on_search_edited, |w, p, s, id, query| {
        p.change_search_query(pane(id), query.as_str(), s);
        let _ = w;
    });
    window.on_search_backspace(|text, anchor, cursor| {
        let (text, cursor) = search_input::erase_previous_grapheme(text.as_str(), anchor, cursor);
        SearchTextEdit {
            text: text.into(),
            cursor: i32::try_from(cursor).unwrap_or(i32::MAX),
        }
    });
    callback!(on_search_filter_changed, |w, p, s, enabled| {
        p.change_search_filter(enabled, s);
        p.flush_selection(s);
        let _ = w;
    });
    callback!(on_show_system_folders_changed, false, |_w, p, s, show| {
        p.preview_show_system_folders(show, s);
    });
    callback!(on_keep_replaced_files_changed, false, |_w, p, s, keep| {
        p.change_keep_replaced_files(keep, s);
    });
    callback!(on_drop_confirmation_changed, false, |_w, p, s, index| {
        p.change_drop_confirmation(index, s);
    });
    {
        let weak = window.as_weak();
        let state = presenter.clone();
        let sender = send.clone();
        window.on_row_click(move |id, row, toggle, shift| {
            let Some(window) = weak.upgrade() else {
                return;
            };
            let id = pane(id);
            if state.borrow().feed(id).is_some() {
                if let Ok(row) = usize::try_from(row) {
                    state.borrow_mut().feed_click(id, row, toggle, shift);
                    refresh_properties(&window, &state.borrow(), true);
                }
                return;
            }
            let old = {
                let mut presenter = state.borrow_mut();
                let old = presenter.panes[id.index()].cursor_index();
                if row < 0 {
                    return;
                }
                presenter.select_row_modified(id, row as usize, toggle, shift, sender.as_ref());
                old
            };
            let model = if id == PaneId::Left {
                window.get_left_rows()
            } else {
                window.get_right_rows()
            };
            if let Some(rows) = model.as_any().downcast_ref::<Rows>() {
                // Row notifications may synchronously read the model, so release the
                // mutable presenter borrow first. Reset would replace click targets.
                if let Some(old) = old {
                    rows.notify.row_changed(old);
                }
                if row >= 0 && (row as usize) < model.row_count() {
                    rows.notify.row_changed(row as usize);
                }
                if shift {
                    let (first, end) = if id == PaneId::Left {
                        (
                            window.get_left_visible_row_start(),
                            window.get_left_visible_row_end(),
                        )
                    } else {
                        (
                            window.get_right_visible_row_start(),
                            window.get_right_visible_row_end(),
                        )
                    };
                    rows.refresh(
                        &state.borrow().panes[id.index()],
                        first.max(0) as usize,
                        end.max(0) as usize,
                        true,
                    );
                }
            }
            refresh_properties(&window, &state.borrow(), false);
        });
    }
    callback!(
        on_panel_warning_details,
        false,
        |_w, p, s, id, identity, tree| {
            p.inspect_panel_warning(pane(id), identity.as_str(), tree, s);
        }
    );
    callback!(on_panel_error_details, false, |_w, p, s, id, text| {
        p.inspect_panel_error(pane(id), text.as_str(), s);
    });
    callback!(on_tree_disclosure, |w, p, s, id, identity| {
        p.disclose_tree(pane(id), identity.as_str(), s);
        let _ = w;
    });
    callback!(on_tree_disclosure_recursive, |w, p, s, id, identity| {
        p.disclose_tree_recursive(pane(id), identity.as_str(), s);
        let _ = w;
    });
    callback!(on_open, |w, p, s, id, row| {
        let id = pane(id);
        p.active = id;
        w.set_active_pane(id.index() as i32);
        w.invoke_focus_files();
        if p.feed(id).is_some() {
            p.open_feed_row(id, row as usize, s);
            return;
        }
        // A double-click opens the clicked row, matching the quick search or not.
        p.panel_row_command(id, s, |p| p.open(id, row as usize, s));
    });
    callback!(on_key, |w, p, s, id, key| {
        let id = pane(id);
        if key == 0 {
            p.active = id.other();
            w.set_active_pane(p.active.index() as i32);
            w.invoke_focus_files();
        } else if let Some(feed) = p.feed(id) {
            let (mode, columns, rows) = if id == PaneId::Left {
                (
                    w.get_left_view_mode(),
                    w.get_left_page_columns(),
                    w.get_left_view_rows(),
                )
            } else {
                (
                    w.get_right_view_mode(),
                    w.get_right_page_columns(),
                    w.get_right_view_rows(),
                )
            };
            let current = feed.cursor;
            if key == 1 {
                if feed.focus_matches_search() {
                    p.open_feed_row(id, current, s);
                }
            } else if (2..=7).contains(&key) && !feed.projection.desired.query.is_empty() {
                p.move_feed_match(id, key, rows.max(1) as usize);
            } else if let Some(row) = panel_view_navigation::destination(
                mode,
                key,
                current,
                feed.entries.len(),
                columns.max(1) as usize,
                rows.max(1) as usize,
            ) {
                p.feed_click(id, row, false, false);
            } else {
                use presenter::find::feed::{FeedAction as A, FeedMove as M};
                p.feed_page_rows(id, rows.max(1) as usize);
                let action = match key {
                    2 => A::Move(M::Up),
                    3 => A::Move(M::Down),
                    4 => A::Move(M::PageUp),
                    5 => A::Move(M::PageDown),
                    6 => A::Move(M::First),
                    7 => A::Move(M::Last),
                    8 | 9 => A::Toggle { advance: key == 9 },
                    10 => A::GoTo,
                    _ => return,
                };
                p.feed_action(id, action, s);
            }
            p.panes[id.index()].reveal_cursor.set(true);
        } else if key == 1 {
            p.activate_focused(id, s);
        } else if key == 10 {
            p.enter_focused_folder(id, s);
        } else if (2..=7).contains(&key) && !p.panes[id.index()].search.query.is_empty() {
            p.move_search_cursor(id, key);
            p.panes[id.index()].reveal_cursor.set(true);
        } else {
            let (mode, columns, rows) = if id == PaneId::Left {
                (
                    w.get_left_view_mode(),
                    w.get_left_page_columns(),
                    w.get_left_view_rows(),
                )
            } else {
                (
                    w.get_right_view_mode(),
                    w.get_right_page_columns(),
                    w.get_right_view_rows(),
                )
            };
            // Detailed view pages by the rows its list shows.
            p.panes[id.index()].page_rows = rows.max(1) as usize;
            let panel = &p.panes[id.index()];
            // In Brief and Thumbnails too, a key waits while a re-read recomputes a
            // filtered view (`move_cursor` then ignores it as well).
            if let Some(row) =
                panel_view_navigation::origin(panel.cursor_index(), panel.search_view_waiting())
                    .and_then(|current| {
                        panel_view_navigation::destination(
                            mode,
                            key,
                            current,
                            panel.display_len() + panel.parent_offset(),
                            columns.max(1) as usize,
                            rows.max(1) as usize,
                        )
                    })
            {
                p.focus_display_row(id, row);
            } else {
                p.move_cursor(id, key, s);
            }
            // Every cursor-navigation key shows the cursor row, also where the cursor
            // stays (Home on the first row of a list the wheel scrolled away). Left and
            // Right navigate in Brief and Thumbnails only; Insert and Space toggle.
            if (2..=7).contains(&key) || (matches!(key, 11 | 12) && matches!(mode, 1 | 2)) {
                p.panes[id.index()].reveal_cursor.set(true);
            }
        }
    });
    callback!(on_view_mode, |w, p, s, id, mode| {
        p.change_panel_view_mode(pane(id), mode, s);
        let _ = w;
    });
    callback!(on_location, |w, p, s, id, index| {
        let id = pane(id);
        p.active = id;
        p.choose_location(id, index as usize, s);
        w.set_active_pane(id.index() as i32);
        w.invoke_focus_files();
    });
    {
        let weak = window.as_weak();
        let state = presenter.clone();
        let sender = send.clone();
        window.on_drive_letter(move |id, letter| {
            let Some(window) = weak.upgrade() else {
                return false;
            };
            let handled = {
                let mut presenter = state.borrow_mut();
                presenter.drive_letter(pane(id), letter.as_str(), sender.as_ref())
            };
            if handled {
                refresh(&window, &state.borrow());
            }
            handled
        });
    }
    callback!(on_properties, |w, p, s, id| {
        p.panel_command(pane(id), s, |p| p.properties(pane(id), s));
        let _ = w;
    });
    callback!(on_folder_sizes, |w, p, s, id| {
        p.panel_command(pane(id), s, |p| p.folder_sizes(pane(id), s));
        let _ = w;
    });
    callback!(on_preferences_changed, |w, p, s, theme, density, field| {
        p.change_preferences(theme, density, field, s);
        let _ = w;
    });
    callback!(on_app_icon_changed, false, |_w, p, s, index| {
        p.preview_app_icon(index, s);
    });
    callback!(on_terminal_changed, |w, p, s, index| {
        p.change_terminal(index, !w.get_command_text().is_empty(), s);
    });
    callback!(on_insert_path, |w, p, _s, id| {
        if let Some(path) = p
            .feed(pane(id))
            .and_then(|feed| feed.focused())
            .and_then(|entry| entry.path.parent())
            .map(std::path::Path::to_owned)
        {
            insert_literal(&w, p, &path, CommandInsertion::Directory);
            return;
        }
        if !p.native_action_allowed(pane(id)) {
            return;
        }
        let path = p.panes[pane(id).index()].display_path().to_owned();
        insert_literal(&w, p, &path, CommandInsertion::Directory);
    });
    callback!(on_insert_name, |w, p, s| {
        // Mixed-folder results need an absolute path to name the focused file
        // correctly from the command bar's current working directory.
        if p.feed(p.active).is_some() {
            if let Some(path) = p.focused_full_path(p.active) {
                insert_literal(&w, p, &path, CommandInsertion::FullPath);
            }
            return;
        }
        let active = p.active;
        let focused = p.panel_command(active, s, |p| {
            p.focused_name(active)
                .map(|name| (name, p.focused_is_file(active)))
        });
        if let Some((name, file)) = focused {
            insert_literal(&w, p, &name, CommandInsertion::Basename { file });
        }
    });
    callback!(on_insert_full_path, |w, p, s| {
        let active = p.active;
        if let Some(path) = p.panel_command(active, s, |p| p.focused_full_path(active)) {
            insert_literal(&w, p, &path, CommandInsertion::FullPath);
        }
    });
    callback!(on_drive_info, |w, p, s, id| {
        p.drive_info(pane(id), s);
        let _ = w;
    });
    callback!(on_options_opened, |w, p, s| {
        p.begin_options();
        p.settings_picker_context(w.get_options_topic_index(), s);
        p.request_fonts(s);
        p.request_default_editor(s);
        p.request_viewer_plugins(s);
        let _ = w;
    });
    callback!(on_options_reset, |_w, p, s| {
        p.reset_options(s);
    });
    callback!(on_options_accepted, |w, p, s| {
        p.accept_options(s);
        let _ = w;
    });
    {
        let weak = window.as_weak();
        let state = presenter.clone();
        let sender = send.clone();
        let begin = begin_owned.clone();
        window.on_options_cancelled(move || {
            let Some(w) = weak.upgrade() else {
                return;
            };
            let cancelled =
                owned_commands::with_control_commands(&state, &begin, sender.as_ref(), |p, s| {
                    p.cancel_options(s)
                });
            if cancelled.is_none() {
                return;
            }
            refresh_properties(&w, &state.borrow(), true);
            // Cancel also cancels an open picker; a refused cancellation retries promptly.
            settings_picker_presentation::wake(&w, &state, sender.clone());
        });
    }
    callback!(
        on_thumbnail_options_changed,
        |w, p, s, enabled, network, archives, field| {
            p.change_thumbnail_options(enabled, network, archives, field, s);
            let _ = w;
        }
    );
    callback!(on_thumbnail_size_changed, |_w, p, s, size| {
        p.change_thumbnail_size(size, s);
    });
    callback!(on_edit_file, |w, p, s, id| {
        p.panel_command(pane(id), s, |p| p.edit_file(pane(id), s));
        let _ = w;
    });
    callback!(
        on_font_options_changed,
        |w, p, s, index, desktop, touch, field| {
            p.change_fonts(index, desktop, touch, field, s);
            let _ = w;
        }
    );
    callback!(on_tab_new, |w, p, s, id| {
        p.active = pane(id);
        w.set_active_pane(id);
        p.new_tab(pane(id), s);
        w.invoke_focus_files();
    });
    callback!(on_tab_select, |w, p, s, id, token| {
        if let Ok(tab) = token.parse::<u64>() {
            p.active = pane(id);
            w.set_active_pane(id);
            p.select_tab(pane(id), TabId(tab), s);
            w.invoke_focus_files();
        }
    });
    callback!(on_tab_close, |w, p, s, id, token| {
        if let Ok(tab) = token.parse::<u64>() {
            p.active = pane(id);
            w.set_active_pane(id);
            p.close_tab(pane(id), TabId(tab), s);
            w.invoke_focus_files();
        }
    });
    callback!(on_tab_close_active, |w, p, s, id| {
        p.active = pane(id);
        w.set_active_pane(id);
        p.close_active_tab(pane(id), s);
        w.invoke_focus_files();
    });
    callback!(on_tab_reopen, |w, p, s, id| {
        p.active = pane(id);
        w.set_active_pane(id);
        p.reopen_closed_tab(pane(id), s);
        w.invoke_focus_files();
    });
    callback!(on_tab_cycle, |w, p, s, id, delta| {
        p.active = pane(id);
        w.set_active_pane(id);
        p.cycle_tab(pane(id), delta as isize, s);
        w.invoke_focus_files();
    });
    callback!(on_bookmark_add, |w, p, s, id, name, slot| {
        let slot = u8::try_from(slot).ok().filter(|value| *value != 0);
        p.add_bookmark(pane(id), name.to_string(), slot, s);
        let _ = w;
    });
    callback!(on_bookmark_open, |w, p, s, id, token| {
        if let Some(bookmark) = panel_models::bookmark_id(p, token.as_str())
            .or_else(|| token.parse::<u64>().ok().map(BookmarkId))
        {
            p.active = pane(id);
            w.set_active_pane(id);
            p.open_bookmark(pane(id), bookmark, s);
            w.invoke_focus_files();
        }
    });
    callback!(on_bookmark_remove, |w, p, s, token| {
        if let Ok(bookmark) = token.parse::<u64>() {
            p.remove_bookmark(BookmarkId(bookmark), s);
        }
        let _ = w;
    });
    callback!(on_bookmark_slot, |w, p, s, id, slot| {
        if let Ok(slot) = u8::try_from(slot) {
            p.assign_bookmark_slot(pane(id), slot, s);
        }
        let _ = w;
    });
    callback!(on_bookmark_jump, |w, p, s, id, slot| {
        if let Ok(slot) = u8::try_from(slot) {
            p.jump_bookmark(pane(id), slot, s);
        }
        let _ = w;
    });
    {
        let weak = window.as_weak();
        let state = presenter.clone();
        window.on_command_edited(move |nonempty| {
            let changed = {
                // A Rust path insertion binds before setting text. If its text
                // update reenters this observer, that callback already owns state.
                let Ok(mut presenter) = state.try_borrow_mut() else {
                    return;
                };
                presenter.track_draft(nonempty)
            };
            if changed && let Some(window) = weak.upgrade() {
                refresh(&window, &state.borrow());
            }
        });
    }
    {
        let weak = window.as_weak();
        let state = presenter.clone();
        let sender = send.clone();
        window.on_submit_command(move |text| {
            let Some(window) = weak.upgrade() else {
                return false;
            };
            let submitted = state
                .borrow_mut()
                .submit_command(text.as_str(), sender.as_ref());
            refresh(&window, &state.borrow());
            submitted
        });
    }
    {
        let weak = window.as_weak();
        let state = presenter.clone();
        let sender = send.clone();
        window.on_exit(move || {
            if let Some(window) = weak.upgrade() {
                if state.borrow().has_live_operations() {
                    state
                        .borrow_mut()
                        .request_operation_shutdown(sender.as_ref());
                    window.invoke_show_operations();
                    refresh(&window, &state.borrow());
                } else {
                    state.borrow_mut().shutdown_drag_drop(sender.as_ref());
                    close_tool_windows(&window);
                    let _ = window.hide();
                }
            }
        });
    }
    {
        let weak = window.as_weak();
        // The owner registry holds owners weakly. Keep the configured owner (its
        // input gate and focus fallback) alive as long as this window, rather
        // than relying on dialog adapters that happen to hold a clone.
        let owner = owner.clone();
        window.window().on_close_requested(move || {
            let _ = &owner;
            if let Some(window) = weak.upgrade() {
                if window.get_embedded_modal_open() {
                    window.global::<PopupFocus>().invoke_update();
                    let text = slint::SharedString::from(slint::platform::Key::Escape);
                    window
                        .window()
                        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                            text: text.clone(),
                        });
                    window
                        .window()
                        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
                } else {
                    window.invoke_exit();
                }
            }
            slint::CloseRequestResponse::KeepWindowShown
        });
    }
    // Startup's own requests: a refusal is a background failure on the status line,
    // never a notice that takes the keyboard from the first panel.
    if !send(Command::LoadLocale) {
        presenter.borrow_mut().desktop.report_background(
            "Regional format unavailable",
            "Request queue is busy; invariant format is used.",
        );
    }
    if !send(Command::ListVolumes) {
        presenter.borrow_mut().volumes_error = "Volume request queue is busy.".into();
    }
    if !send(Command::ListDesktopContext) {
        presenter.borrow_mut().desktop.error = "Desktop context queue is busy.".into();
    }
    if !send(Command::LoadPreferences) {
        presenter.borrow_mut().desktop.report_background(
            "Options queue busy",
            "Default appearance is active; saved options could not be requested.",
        );
    }
    for id in [PaneId::Left, PaneId::Right] {
        let path = presenter.borrow().panes[id.index()].path.clone();
        presenter
            .borrow_mut()
            .navigate(id, path, None, send.as_ref());
    }
    refresh(window, &presenter.borrow());
    window.invoke_focus_files();
}

enum CommandInsertion {
    Directory,
    /// The focused name; `file` says it is a file, which on Linux decides whether
    /// it is written `./name` at the start of a command.
    Basename {
        file: bool,
    },
    FullPath,
}

fn insert_literal(
    window: &MainWindow,
    presenter: &mut Presenter,
    path: &std::path::Path,
    insertion: CommandInsertion,
) {
    window.invoke_focus_command();
    presenter.track_draft(!window.get_command_text().is_empty());
    let draft = window.get_command_text().to_string();
    let (anchor, cursor) = if matches!(insertion, CommandInsertion::Directory) {
        (window.get_command_anchor(), window.get_command_cursor())
    } else {
        let Ok(end) = i32::try_from(draft.len()) else {
            presenter
                .desktop
                .report("Cannot insert name", "Command text is too large.".into());
            return;
        };
        (end, end)
    };
    let token = match insertion {
        CommandInsertion::Directory => command_directory_text(path),
        // A name is appended, so the draft before it decides whether it starts a
        // command. A full path is inserted as it is.
        CommandInsertion::Basename { file } => command_path_text(path).map(|name| {
            std::borrow::Cow::Owned(command_name_text(
                name,
                file,
                appends_a_command(&draft),
                cfg!(target_os = "linux"),
            ))
        }),
        CommandInsertion::FullPath => command_path_text(path).map(std::borrow::Cow::Borrowed),
    };
    match token {
        Ok(token) => {
            let (text, offset) = replace_command_selection(&draft, anchor, cursor, &token);
            presenter.track_draft(!text.is_empty());
            window.invoke_set_command(text.into(), offset);
        }
        Err(error) => presenter.desktop.report("Cannot insert path", error.into()),
    }
}

#[cfg(test)]
mod model_tests;
