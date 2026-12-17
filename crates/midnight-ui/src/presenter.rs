use midnight_core::*;
mod archive_password;
mod archive_prompt;
mod archive_sessions;
mod archive_sizes;
mod archives;
mod authorized_listing;
mod bookmarks;
pub(crate) mod checksums;
#[cfg(test)]
mod checksums_tests;
mod choices;
mod clipboard_image;
mod comparator_draft;
mod comparators;
pub(crate) mod comparison;
mod copies;
mod copy_decisions;
mod copy_dialog;
#[cfg(test)]
mod copy_errors_tests;
mod copy_selection;
mod cut_marks;
pub(crate) mod delete_decisions;
mod desktop;
mod detailed_columns;
mod directory_link_tooltip;
pub(crate) mod row_continuity;
pub mod viewer_save;
pub(crate) use copy_dialog::{CopyDialogChoices, LinkChoiceView, proposed_destination_text};
pub(crate) use desktop::IconPlace;
pub use desktop::IconView;
pub(crate) mod drag_drop;
mod drive_information;
mod editor;
mod editor_draft;
mod entry_sizes;
mod file_actions;
mod file_compare;
pub(crate) mod file_list;
mod filename_colors;
mod filter;
pub(crate) mod find;
mod find_feed_build;
mod find_feed_projection;
#[cfg(test)]
mod find_roots_tests;
#[cfg(test)]
mod find_tests;
#[cfg(all(test, unix))]
mod find_unix_tests;
#[cfg(all(test, windows))]
mod find_windows_tests;
mod folder_error_notice;
mod folder_presence;
mod fonts;
mod free_space;
mod history;
mod inline_rename;
pub(crate) mod installation_notice;
mod job_controls;
mod job_history;
pub(crate) mod keyboard;
pub(crate) mod keyboard_editor;
pub(crate) mod mask_selection;
mod metadata;
mod navigation_fallback;
mod network_neighborhood;
mod operations;
mod panel_details;
mod panel_navigation;
pub(crate) mod panel_visibility;
mod panel_warnings;
#[cfg(test)]
mod panel_warnings_tests;
pub(crate) mod path_paste;
mod path_target;
mod preferences;
mod removed_volumes;
mod rename_decisions;
mod search;
mod search_commands;
mod selected_navigation;
mod selection;
mod selection_actions;
mod selection_preview;
pub(crate) mod selection_rectangle;
mod selection_sizes;
pub(crate) mod settings_picker;
mod size_order;

/// File dialogs can be reopened before the user has committed their edited text.
fn picker_field_path(text: &str, previous: &Path) -> PathBuf {
    if text.is_empty() || previous.to_string_lossy() == text {
        return previous.to_owned();
    }
    previous.parent().unwrap_or(previous).join(text)
}
mod shortcuts;
mod tabs;
mod terminal;
mod thumbnailer_associations;
mod tree;
mod tree_capture;
mod tree_checksums;
mod tree_clipboard;
mod tree_copy;
mod tree_delete;
mod tree_drag;
mod tree_editor;
mod tree_metadata;
mod tree_options;
#[cfg(test)]
mod tree_options_tests;
mod tree_refresh;
mod tree_rename;
mod tree_search;
mod tree_selection;
mod tree_shell;
mod tree_sizes;
mod tree_user_commands;
pub(crate) mod user_command_settings;
#[cfg(test)]
mod user_command_settings_tests;
mod user_commands;
mod viewer_associations;
mod viewer_marks;
mod viewer_plugins;
mod volumes;
mod watch_status;
pub(crate) use file_actions::MenuAnchor;
pub(crate) use history::HistoryEntry;
pub(crate) use panel_navigation::path_labels;
use std::{
    collections::{HashMap, HashSet},
    mem,
    path::{Component, Path, PathBuf},
    sync::Arc,
};
pub use tabs::TabSummary;
pub use viewer_marks::ViewerSource;

/// Owned allocations returned to the application's background reclamation queue.
pub type DeferredDrop = Box<dyn Send>;

/// Native back/forward history keeps the same bound as archive and network history.
const MAX_HISTORY: usize = 128;

/// How an accepted directory request treats the committed location.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reload {
    /// A user navigation, including an explicit same-folder refresh (Ctrl+R),
    /// which discards computed folder sizes unless a scan continues across it.
    Navigate,
    /// A re-sort of the committed listing. It does not re-read the folder, so a
    /// retained watch hint survives it.
    Resort,
    /// An automatic re-read of the committed folder after a watch hint or a
    /// finished operation. It keeps computed folder sizes and never reports a
    /// busy queue; callers retain it until it can be sent.
    Background,
    /// A re-sort that calculated folder sizes require (`size_order`): a `Resort`
    /// that never reports a busy queue; the next event retries it.
    SizeResort,
}

struct Request {
    navigation: NavigationId,
    /// At most the original strict ancestors plus one OS-root attempt.
    fallback_remaining: Option<usize>,
    path: PathBuf,
    history: Option<usize>,
    space: Option<SpaceInfo>,
    storage_kind: Option<StorageKind>,
    previous_cursor: Option<EntryId>,
    previous_parent_cursor: bool,
    previous_selected: Arc<SelectionSnapshot>,
    previous_selection_origin: Option<SelectionOrigin>,
    previous_view: Option<folder_presence::Source>,
    wanted_cursor: Option<PathBuf>,
    cursor_touched: bool,
    /// Typed in the path bar: a path that names a file lists its folder instead.
    accepts_file: bool,
    /// Refreshes and cached resorts stage privately behind the committed view.
    keep_rows: bool,
    /// An automatic re-read of the shown folder (`Reload::Background`); it
    /// shows no loading state (`row_continuity`).
    background: bool,
    comparison_listing: Option<u64>,
    /// The authorization helper reads these rows: an authorized retry, or a
    /// re-sort of rows it read (`authorized_listing`).
    authorized: bool,
    /// A Refresh of rows the authorization helper read, sent as a navigation:
    /// its denial is presented as one (Cannot open folder), which offers Retry
    /// with authorization again (`authorized_listing`).
    reopens_authorized: bool,
    /// The backend's row edits from the shown rows to this listing.
    changes: Option<row_continuity::PendingChanges>,
}

/// Page Up and Page Down rows before a view has reported how many rows it shows.
const DEFAULT_PAGE_ROWS: usize = 20;

/// The scan owns its original identities independently of listing/sort generations.
pub(crate) struct SizeScanScope {
    navigation: NavigationId,
    path: PathBuf,
    entries: Arc<[Entry]>,
    index: Arc<DirectoryIndex>,
    selection: Option<Arc<SelectionSnapshot>>,
}

impl SizeScanScope {
    fn contains(&self, path: &Path) -> bool {
        self.index
            .by_path
            .get(path)
            .and_then(|id| self.index.by_id.get(id))
            .and_then(|index| self.entries.get(*index))
            .is_some_and(|entry| {
                matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink)
            })
            && self
                .selection
                .as_ref()
                .is_none_or(|selection| selection.contains_path(path))
    }
}

pub(crate) struct Pane {
    tree: tree::State,
    network: Option<network_neighborhood::NetworkPane>,
    network_request: bool,
    /// Accepted intent supplies presentation only until the provider publishes an address.
    network_pending: Option<NetworkAction>,
    network_return: Option<network_neighborhood::NetworkReturn>,
    archive: Option<archives::ArchivePane>,
    archive_request: bool,
    /// Last successful location. Provisional rows belong to `display_path()`.
    pub(crate) path: PathBuf,
    pub(crate) entries: Arc<[Entry]>,
    pub(crate) cursor: Option<EntryId>,
    pub(crate) parent_cursor: bool,
    pub(crate) folder_sizes: HashMap<PathBuf, FolderSize>,
    pub(crate) folder_column_samples: SizeColumnSamples,
    /// Whether calculated folder sizes changed a Size sort's order (`size_order`).
    pub(crate) size_order: size_order::SizeOrder,
    pub(crate) size_scan: Option<FolderSizeScanId>,
    cancelled_size_scan: Option<FolderSizeScanId>,
    pub(crate) size_scan_scope: Option<SizeScanScope>,
    pub(crate) size_scan_attempted: bool,
    /// Folders that a same-folder re-read first listed after the attempted full
    /// size scan of this location; that scan never covered them.
    size_scan_new_folders: HashSet<PathBuf>,
    selection_sizes: selection_sizes::State,
    entry_size_scans: Vec<entry_sizes::EntrySizeScope>,
    folder_presence: folder_presence::State,
    folder_errors: Option<folder_presence::Retained>,
    pub(crate) preserve_viewport: bool,
    /// Rows Page Up and Page Down move in Detailed view: the rows the list shows, which
    /// the view reports before each key (20 until it has).
    pub(crate) page_rows: usize,
    /// A cursor-navigation key asks to show the cursor row even where the cursor stays
    /// (Home on the first row of a list the wheel scrolled away). The next refresh
    /// reveals it once.
    pub(crate) reveal_cursor: std::cell::Cell<bool>,
    size_scan_generation: u64,
    pub(crate) selected: Arc<SelectionSnapshot>,
    selection_preview: Vec<selection_preview::PendingSelection>,
    rectangle_preview: Option<selection_rectangle::Preview>,
    selection_anchor: Option<PathBuf>,
    selection_anchor_id: Option<EntryId>,
    /// The cursor when the anchor (also a tree's) was set: see [`Pane::anchor_current`].
    selection_anchor_cursor: Option<EntryId>,
    selection_context: NavigationId,
    selection_committed_context: NavigationId,
    selection_revision: SelectionRevision,
    selection_applied: SelectionRevision,
    selection_resolved: SelectionRevision,
    selection_pending_bulk: bool,
    selection_dirty: bool,
    selection_rebase_pending: bool,
    pub(crate) selection_deferred: SelectionDefaults,
    /// Back and Forward: native folders and folders inside archives (`history`).
    pub(crate) history: Vec<HistoryEntry>,
    pub(crate) history_index: Option<usize>,
    /// The history entry that the archive listing in flight returns to.
    archive_history_request: Option<usize>,
    /// A saved archive location still being opened level by level (`resume_archive`).
    archive_resume: Option<history::ArchiveResume>,
    pub(crate) error: String,
    elevation_retry: Option<(NavigationId, PathBuf)>,
    /// The navigation that the last authorized retry started.
    authorized_retry: Option<NavigationId>,
    /// The committed navigation whose rows the authorization helper read: an
    /// authorized retry, or a re-sort of its rows (`authorized_listing`).
    authorized_rows: Option<NavigationId>,
    error_details: Option<panel_warnings::PanelError>,
    error_revision: u64,
    pub(crate) loading: bool,
    pub(crate) sort: SortSpec,
    pub(crate) space: Option<SpaceInfo>,
    /// The shown location's storage classification, `None` until the backend's answer
    /// (`Event::StorageKindUpdated`) arrives, which can be after the listing.
    pub(crate) storage_kind: Option<StorageKind>,
    pub(crate) streaming: Vec<Entry>,
    pub(crate) metadata: HashMap<EntryId, EntryMetadata>,
    pub(crate) index: Arc<DirectoryIndex>,
    pub(crate) volume_paths: HashMap<PathBuf, PathBuf>,
    streaming_index: HashMap<EntryId, usize>,
    pending: Option<Request>,
    /// A current watch hint that waits for a gesture, a comparison or queue capacity.
    refresh_hint: bool,
    /// The newest watch status the backend reported for a view of this pane.
    watch_status: Option<(WatchedView, WatchStatus)>,
    pub(crate) generation: u64,
    successful_generation: Option<NavigationId>,
    /// Row identities kept across background re-reads (`row_continuity`).
    rows_epoch: Option<row_continuity::RowsEpoch>,
    /// The edits the last in-place commit made to the rows.
    row_edits: Option<row_continuity::RowEdits>,
    committed_sort: SortSpec,
    pub(crate) search: search::SearchState,
    /// The last file that the path bar named (`path_target`).
    file_target: Option<path_target::FileTarget>,
}

/// In-memory state for two independent panes and their current navigation generations.
pub struct Presenter {
    archive_size_acks: [Option<(u64, u64)>; 2],
    tree_size_acks: [Option<(TreeViewStamp, u64)>; 2],
    archive_size_observer_next: [u64; 2],
    pub(crate) network_available: bool,
    drive_information: Option<drive_information::Pending>,
    archive_formats: Vec<ArchiveFormat>,
    pub(crate) panes: [Pane; 2],
    pub(crate) volumes: Vec<Volume>,
    pub(crate) volumes_revision: i32,
    pub(crate) volume_details: HashMap<String, (PathBuf, VolumeDetails)>,
    pub(crate) volumes_error: String,
    pub(crate) active: PaneId,
    pub(crate) desktop: desktop::DesktopState,
    pub(crate) path_paste: path_paste::State,
    pub(crate) thumbnails: crate::thumbnail_presentation::ThumbnailState,
    pub(crate) preferences: preferences::PreferencesState,
    pub(crate) editor: editor::EditorState,
    pub(crate) comparators: comparators::State,
    pub(crate) settings_picker: settings_picker::State,
    pub(crate) viewer_plugins: viewer_plugins::ViewerPluginsState,
    pub(crate) fonts: fonts::FontsState,
    pub(crate) about_notice: crate::about_licenses::NoticeState,
    pub(crate) installation_notice: installation_notice::InstallationNotice,
    pub(crate) keyboard: keyboard::KeyboardState,
    pub(crate) operations: operations::OperationsState,
    pub(crate) job_charts: crate::job_speed::Charts,
    pub(crate) job_rows: crate::job_row_cache::Rows,
    pub(crate) metadata: metadata::MetadataState,
    detailed_columns: [detailed_columns::State; 2],
    pub(crate) comparison: comparison::ComparisonState,
    pub(crate) filter_dialog: filter::FilterDialogState,
    pub(crate) mask_dialog: mask_selection::MaskDialogState,
    /// The password of a mounted archive that an action needs (`archive_password`).
    pub(crate) archive_password: archive_password::ArchivePasswordState,
    network_sign_in: Option<network_neighborhood::NetworkSignInPrompt>,
    /// Archive sessions held by tabs and viewers, and the ones tabs let go of.
    pub(crate) archive_sessions: archive_sessions::State,
    /// The offer to close an archive when every one that may be open is open.
    pub(crate) archive_prompt: archive_prompt::State,
    pub(crate) hidden_entries: panel_visibility::HiddenEntriesState,
    pub(crate) colors: filename_colors::ColorState,
    pub(crate) copies: copies::CopiesState,
    space_refresh: free_space::State,
    pub(crate) finds: find::FindState,
    pub(crate) checksums: checksums::ChecksumState,
    pub(crate) file_list: file_list::FileListState,
    panel_warnings: panel_warnings::State,
    pub(crate) command_launches: user_commands::CommandLaunches,
    pub(crate) user_command_settings: user_command_settings::State,
    pub(crate) command_toolbar: crate::user_command_presentation::ToolbarState,
    pub(crate) number_locale: NumberLocale,
    tabs: tabs::TabsState,
    choices: choices::ChoicesState,
    selection_actions: [Option<selection_actions::PendingSelectionAction>; 2],
    file_actions: file_actions::FileActionsState,
    pub(crate) drag_drop: drag_drop::DragDropState,
    search_revisions: [SearchRevision; 2],
    search_cancellations: [Option<SearchRevision>; 2],
    retired: Vec<DeferredDrop>,
    owned_scope_required: bool,
    owned_scope_active: bool,
}

impl Presenter {
    /// Create initial pane locations without sending commands or performing filesystem work.
    pub fn new(left: PathBuf, right: PathBuf) -> Self {
        Self {
            drive_information: None,
            network_available: false,
            archive_formats: Vec::new(),
            tabs: tabs::TabsState::new(),
            choices: choices::ChoicesState::default(),
            selection_actions: [None, None],
            file_actions: file_actions::FileActionsState::default(),
            drag_drop: drag_drop::DragDropState::default(),
            search_revisions: [SearchRevision(0); 2],
            search_cancellations: [None, None],
            panes: [Pane::new(left), Pane::new(right)],
            volumes: vec![],
            volumes_revision: 0,
            volume_details: HashMap::new(),
            volumes_error: String::new(),
            active: PaneId::Left,
            desktop: desktop::DesktopState::default(),
            path_paste: path_paste::State::default(),
            thumbnails: crate::thumbnail_presentation::ThumbnailState::default(),
            preferences: preferences::PreferencesState::default(),
            editor: editor::EditorState::default(),
            comparators: comparators::State::default(),
            settings_picker: settings_picker::State::default(),
            viewer_plugins: viewer_plugins::ViewerPluginsState::default(),
            fonts: fonts::FontsState::default(),
            about_notice: Default::default(),
            installation_notice: Default::default(),
            keyboard: keyboard::KeyboardState::default(),
            operations: operations::OperationsState::default(),
            job_charts: crate::job_speed::Charts::default(),
            job_rows: crate::job_row_cache::Rows::default(),
            metadata: metadata::MetadataState::default(),
            detailed_columns: Default::default(),
            comparison: comparison::ComparisonState::default(),
            filter_dialog: filter::FilterDialogState::default(),
            mask_dialog: mask_selection::MaskDialogState::default(),
            archive_password: archive_password::ArchivePasswordState::default(),
            network_sign_in: None,
            archive_sessions: archive_sessions::State::default(),
            archive_prompt: archive_prompt::State::default(),
            hidden_entries: panel_visibility::HiddenEntriesState::default(),
            colors: filename_colors::ColorState::default(),
            copies: copies::CopiesState::default(),
            space_refresh: free_space::State::default(),
            finds: find::FindState::default(),
            checksums: checksums::ChecksumState::default(),
            file_list: file_list::FileListState::default(),
            panel_warnings: panel_warnings::State::default(),
            command_launches: user_commands::CommandLaunches::default(),
            user_command_settings: user_command_settings::State::default(),
            command_toolbar: crate::user_command_presentation::ToolbarState::default(),
            number_locale: NumberLocale::default(),
            retired: vec![],
            owned_scope_required: false,
            owned_scope_active: false,
            archive_size_acks: [None; 2],
            tree_size_acks: [None; 2],
            archive_size_observer_next: [0; 2],
        }
    }

    pub(crate) fn require_owned_command_scope(&mut self) {
        self.owned_scope_required = true;
    }

    pub(crate) fn set_owned_command_scope_active(&mut self, active: bool) -> bool {
        mem::replace(&mut self.owned_scope_active, active)
    }

    pub(crate) fn owned_command_scope_available(&self) -> bool {
        !self.owned_scope_required || self.owned_scope_active
    }

    /// The caller must transfer these values to a background owner before dropping them.
    pub fn take_retired(&mut self) -> Vec<DeferredDrop> {
        let orders = self.finds.take_retired_orders();
        if !orders.is_empty() {
            self.retired.push(Box::new(orders));
        }
        mem::take(&mut self.retired)
    }

    /// Refresh a watch hint only while its exact committed generation is visible.
    /// Returns whether a re-read was sent; adopted trees retain pending work.
    ///
    /// The re-read keeps location-scoped state (computed folder sizes, the Panel
    /// Filter dialog, the viewport). It waits while a drag from this pane or a
    /// directory comparison still needs the committed rows, or while the bounded
    /// sender is full; `flush_selection` retries the retained hint. Once it is sent,
    /// every panel on the folder's volume reads its free space again
    /// (`folder_changed_space`).
    pub fn refresh_if_changed(
        &mut self,
        pane: PaneId,
        navigation: NavigationId,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let p = &mut self.panes[pane.index()];
        if p.loading || !p.native_capabilities() || p.successful_generation != Some(navigation) {
            return false;
        }
        p.refresh_hint = false;
        // This process may not read that folder (`authorized_listing`).
        if p.shows_authorized_rows() {
            return false;
        }
        if self.request_native_tree_refresh(pane, send) {
            return true;
        }
        let path = self.panes[pane.index()].path.clone();
        // A re-read would discard a disclosure whose tree is not published
        // yet; the retained hint refreshes that tree once it is adopted, or
        // re-reads the folder if it is refused.
        if self.background_refresh_blocked(pane)
            || self.panes[pane.index()].tree_enable_pending()
            || !self.navigate_impl(pane, path, None, Reload::Background, send)
        {
            self.panes[pane.index()].refresh_hint = true;
            return false;
        }
        self.folder_changed_space(pane, send);
        true
    }

    /// Automatic re-reads wait while replacing the committed rows would abort a
    /// drag gesture from the pane or a directory comparison that captured them, or
    /// drop an action (Ctrl+F8, F5, Properties, ...) waiting for the selection its
    /// key press asked for: a re-read accepts a new navigation, which cancels that
    /// action without a word (`selection_navigation_accepted`). The wait is short,
    /// the engine answers every selection request, and the kept hint re-reads the
    /// folder in the retry pass that follows.
    fn background_refresh_blocked(&self, pane: PaneId) -> bool {
        self.selection_actions[pane.index()].is_some()
            || self.comparison.in_progress()
            || self
                .drag_drop
                .lifecycle
                .active()
                .is_some_and(|gesture| gesture.source.pane == pane.index())
    }

    /// Retry retained watch hints and post-operation refreshes once unblocked.
    fn flush_background_refreshes(&mut self, send: &dyn Fn(Command) -> bool) {
        // Actions waiting for a re-read run before another re-read starts.
        self.run_deferred_actions(send);
        // An archive refused for want of a slot opens again once the closed one let go.
        self.flush_archive_retry(send);
        self.flush_hidden_entries(send);
        for pane in [PaneId::Left, PaneId::Right] {
            // An archive panel whose tree session was dropped still owes its re-list,
            // and one whose listing failed its re-open or return to native.
            if self.panes[pane.index()].archive.is_some() {
                self.leave_unavailable_tree(pane, send);
                self.recover_archive(pane, send);
                self.resume_archive(pane, send);
            }
            let p = &self.panes[pane.index()];
            // A hint survives a loading re-sort (it reuses the committed rows) and
            // is retried once that request commits.
            if !p.refresh_hint || p.loading || self.background_refresh_blocked(pane) {
                continue;
            }
            match p.successful_generation.filter(|_| p.native_capabilities()) {
                Some(navigation) => {
                    self.refresh_if_changed(pane, navigation, send);
                }
                // A later archive or network location superseded the hint.
                None => self.panes[pane.index()].refresh_hint = false,
            }
        }
        if !self.operations.refresh.is_empty() {
            self.refresh_operation_paths(send);
        }
    }

    /// Detach live state after the window closes; reclaim `take_retired()` on a worker.
    pub fn retire_all(&mut self) {
        self.release_mutation_settle(None);
        self.retired
            .push(Box::new(mem::take(&mut self.operations.deferred)));
        self.cancel_tree_editor(None);
        self.cancel_tree_rename(None);
        self.cancel_tree_metadata(None);
        self.cancel_tree_delete(None);
        self.retired
            .push(Box::new(mem::take(&mut self.operations.metadata_results)));
        self.cancel_tree_checksums(None);
        self.cancel_tree_user_commands(None);
        self.retire_warning_viewer();
        self.cancel_panel_filter();
        self.retired.push(Box::new(mem::take(&mut self.file_list)));
        self.retired.push(Box::new(mem::take(&mut self.path_paste)));
        self.retired
            .push(Box::new(mem::take(&mut self.command_launches.jobs)));
        for pane in [PaneId::Left, PaneId::Right] {
            self.cancel_feed_build_for_pane(pane, None);
            self.feed_close(pane);
        }
        self.retired
            .push(Box::new(mem::take(&mut self.finds.sessions)));
        if let Some(viewer) = self.take_find_viewer() {
            self.retired.push(Box::new(viewer));
        }
        self.retired
            .push(Box::new(mem::take(&mut self.checksums.sessions)));
        self.force_retire_copy_draft();
        // The password dialog's session and what its action captured (listings, a Copy
        // draft, a viewer launch).
        self.retired
            .push(Box::new(mem::take(&mut self.archive_password)));
        self.retired.push(Box::new(self.network_sign_in.take()));
        self.retire_metadata();
        self.force_retire_drag_owners();
        self.retire_drag_drop();
        self.retired
            .push(Box::new(mem::take(&mut self.choices.items)));
        self.retire_selection_actions();
        self.retire_file_actions();
        self.tabs.retire(&mut self.retired);
        // These hold further references to listing Arcs and per-entry maps; the
        // final drop must not run on the UI thread when the Presenter drops.
        self.colors.retire_sources(&mut self.retired);
        self.comparison.retire_captures(&mut self.retired);
        self.retired
            .push(Box::new(mem::take(&mut self.copies.selection)));
        for pane in [PaneId::Left, PaneId::Right] {
            self.clear_folder_presence(pane);
        }
        for p in &mut self.panes {
            self.retired.push(Box::new(p.archive.take()));
            self.retired.push(Box::new(p.error_details.take()));
            self.retired.push(Box::new(p.folder_errors.take()));
            self.retired.push(Box::new(mem::take(&mut p.tree)));
            self.retired.push(Box::new(p.network.take()));
            self.retired.push(Box::new(p.network_pending.take()));
            p.network_request = false;
            self.retired.push(Box::new(p.network_return.take()));
            self.retired.push(Box::new(p.search.result.take()));
            self.retired.push(Box::new(mem::take(&mut p.search.query)));
            self.retired
                .push(Box::new(mem::replace(&mut p.entries, Arc::from([]))));
            self.retired.push(Box::new(mem::replace(
                &mut p.index,
                Arc::new(DirectoryIndex::from_entries(&[])),
            )));
            self.retired.push(Box::new(mem::take(&mut p.selected)));
            self.retired.push(Box::new(mem::take(&mut p.history)));
            self.retired.push(Box::new(p.archive_resume.take()));
            self.retired.push(Box::new(mem::take(&mut p.volume_paths)));
            self.retired.push(Box::new(p.pending.take()));
            self.retired.push(Box::new(p.file_target.take()));
            p.retire_stream(&mut self.retired);
            p.cursor = None;
            p.parent_cursor = false;
            p.folder_column_samples = SizeColumnSamples::default();
            self.retired.push(Box::new(mem::take(&mut p.folder_sizes)));
            p.size_scan = None;
            self.retired
                .push(Box::new(mem::take(&mut p.entry_size_scans)));
            self.retired.push(Box::new(p.size_scan_scope.take()));
            p.cancelled_size_scan = None;
            p.size_scan_attempted = false;
            self.retired
                .push(Box::new(mem::take(&mut p.size_scan_new_folders)));
            p.history_index = None;
            p.loading = false;
        }
        self.retired.push(Box::new(mem::take(&mut self.volumes)));
        self.retired
            .push(Box::new(mem::take(&mut self.volume_details)));
        self.retired
            .push(Box::new(mem::take(&mut self.fonts.catalog)));
        self.retired
            .push(Box::new(mem::take(&mut self.preferences.values)));
    }

    pub(crate) fn navigate(
        &mut self,
        pane: PaneId,
        path: PathBuf,
        history: Option<usize>,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        self.navigate_impl(pane, path, history, Reload::Navigate, send)
    }

    pub(crate) fn can_retry_directory_elevated(&self, pane: PaneId) -> bool {
        let p = &self.panes[pane.index()];
        !self.operations.closing
            && !p.loading
            && !p.error.is_empty()
            && p.pending.is_none()
            && self.notice_matches_elevation(pane)
    }

    pub(crate) fn retry_directory_elevated(
        &mut self,
        pane: PaneId,
        send: &dyn Fn(Command) -> bool,
    ) {
        if !self.can_retry_directory_elevated(pane) {
            return;
        }
        let (denied_navigation, path) = self.panes[pane.index()]
            .elevation_retry
            .clone()
            .expect("validated receipt");
        let retry = std::cell::Cell::new(None);
        if self.navigate(pane, path, None, &|command| {
            let command = match command {
                Command::Navigate {
                    pane, navigation, ..
                }
                | Command::Refresh {
                    pane, navigation, ..
                }
                | Command::Resort {
                    pane, navigation, ..
                } => {
                    retry.set(Some(navigation));
                    Command::RetryDirectoryWithElevation {
                        pane,
                        denied_navigation,
                        navigation,
                    }
                }
                command => command,
            };
            send(command)
        }) {
            let p = &mut self.panes[pane.index()];
            p.elevation_retry = None;
            p.authorized_retry = retry.get();
            if let Some(request) = &mut p.pending {
                request.authorized = true;
            }
        }
    }

    fn navigate_impl(
        &mut self,
        pane: PaneId,
        path: PathBuf,
        history: Option<usize>,
        mode: Reload,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let p = &mut self.panes[pane.index()];
        let Some(navigation) = p.generation.checked_add(1).map(NavigationId) else {
            p.set_error(
                "Navigation identity exhausted. Restart the application.",
                &mut self.retired,
            );
            return false;
        };
        let command = if matches!(mode, Reload::Resort | Reload::SizeResort) {
            let source = p
                .successful_generation
                .filter(|_| p.path == path)
                .map(|navigation| VisibleDirectory {
                    pane,
                    navigation,
                    path: p.path.clone(),
                    entries: p.entries.clone(),
                });
            Command::Resort {
                pane,
                navigation,
                path: path.clone(),
                sort: p.sort,
                source,
            }
        } else if p.archive.is_none()
            && path == p.path
            && p.successful_generation.is_some()
            // Refresh of rows the authorization helper read asks as a navigation,
            // whose denial offers authorization again (`authorized_listing`).
            && !(mode == Reload::Navigate && p.shows_authorized_rows())
        {
            Command::Refresh {
                pane,
                navigation,
                path: path.clone(),
                sort: p.sort,
                scan: p
                    .size_scan
                    .or_else(|| p.entry_size_scans.last().map(|scope| scope.scan)),
            }
        } else {
            Command::Navigate {
                pane,
                navigation,
                path: path.clone(),
                sort: p.sort,
            }
        };
        if !send(command) {
            if matches!(mode, Reload::Navigate | Reload::Resort) {
                p.set_error("Navigation queue is busy. Try again.", &mut self.retired);
            }
            return false;
        }
        drag_drop::invalidate(&self.drag_drop.targets);
        // Only an accepted request replaces the source rows of a drag. Background
        // re-reads wait for the gesture instead (see `background_refresh_blocked`).
        if self
            .drag_drop
            .lifecycle
            .active()
            .is_some_and(|g| g.source.pane == pane.index())
        {
            self.cancel_file_drag(send);
        }
        let p = &mut self.panes[pane.index()];
        p.archive_request = false;
        p.network_request = false;
        self.retired.push(Box::new(p.network_pending.take()));
        if mode != Reload::Background {
            p.archive_history_request = None;
            self.retired.push(Box::new(p.archive_resume.take()));
        }
        self.navigation_accepted_impl(pane, navigation, path, history, mode, send);
        self.tab_navigation_accepted(pane, send);
        true
    }

    /// Commit a navigation only after its bounded command was accepted.
    fn navigation_accepted(
        &mut self,
        pane: PaneId,
        navigation: NavigationId,
        path: PathBuf,
        history: Option<usize>,
        send: &dyn Fn(Command) -> bool,
    ) {
        self.navigation_accepted_impl(pane, navigation, path, history, Reload::Navigate, send);
    }

    fn navigation_accepted_impl(
        &mut self,
        pane: PaneId,
        navigation: NavigationId,
        path: PathBuf,
        history: Option<usize>,
        mode: Reload,
        send: &dyn Fn(Command) -> bool,
    ) {
        self.retire_network_sign_in(pane);
        self.cancel_feed_build_for_pane(pane,Some("The panel navigated before its results were ready. Feed the current results again."));
        let p = &self.panes[pane.index()];
        let previous_view = p
            .pending
            .as_ref()
            .and_then(|request| request.previous_view.as_ref())
            .filter(|source| source.matches(p))
            .cloned()
            .or_else(|| folder_presence::Source::capture(p));
        let same_location = path == p.path && p.successful_generation.is_some();
        // Leaving an archive or network view for its native folder is a change.
        let same_native_view = same_location && p.native_capabilities();
        self.panes[pane.index()].retain_folder_errors(&mut self.retired);
        // A re-read of the committed folder keeps a flat Panel Filter dialog
        // current; any other transition closes it with the tree presentation.
        if same_native_view {
            self.follow_panel_filter_refresh(pane, navigation);
            // A background re-read keeps the flat rows' folder hints on screen
            // and carries them over when it commits (`row_continuity`).
            let kept = (mode == Reload::Background
                && self.panes[pane.index()].tree_view().is_none())
            .then(|| mem::take(&mut self.panes[pane.index()].folder_presence));
            self.clear_tree_presentation(pane, Some(navigation));
            if let Some(kept) = kept {
                let cleared = mem::replace(&mut self.panes[pane.index()].folder_presence, kept);
                self.retired.push(Box::new(cleared));
            }
        } else {
            self.clear_tree(pane, Some(navigation));
        }
        // Returning to an ancestor focuses the immediate child we came through.
        // Keep the raw path, including when a second Up supersedes a loading view.
        let p = &self.panes[pane.index()];
        let return_cursor = p
            .archive
            .is_none()
            .then(|| {
                p.display_path()
                    .ancestors()
                    .find(|child| child.parent() == Some(path.as_path()))
                    .map(Path::to_owned)
            })
            .flatten();
        self.search_navigation_accepted(pane, !same_location, send);
        self.selection_navigation_accepted(pane, navigation, &path);
        if !same_location {
            self.forget_space_refresh(pane);
        }
        let p = &mut self.panes[pane.index()];
        // A re-sort reuses the committed snapshot; a retained hint still needs
        // its re-read once the re-sort commits.
        if !matches!(mode, Reload::Resort | Reload::SizeResort) {
            p.refresh_hint = false;
        }
        if !same_location && let Some(scan) = p.size_scan.take() {
            // Navigate is also a cancellation boundary in the backend; this explicit
            // request keeps intent visible when the navigation queue has room.
            send(Command::CancelFolderSizes { pane, scan });
        }
        if !same_location {
            self.retired.push(Box::new(p.size_scan_scope.take()));
            p.cancelled_size_scan = None;
            self.retired
                .push(Box::new(mem::take(&mut p.entry_size_scans)));
        }
        // An explicit re-read discards computed sizes unless a scan continues
        // across it. Resorts and automatic re-reads keep them; vanished folders
        // are pruned when the listing commits.
        if !same_location
            || (mode == Reload::Navigate && p.size_scan.is_none() && p.entry_size_scans.is_empty())
        {
            p.folder_column_samples = SizeColumnSamples::default();
            self.retired.push(Box::new(mem::take(&mut p.folder_sizes)));
            p.size_scan_attempted = false;
            self.retired
                .push(Box::new(mem::take(&mut p.size_scan_new_folders)));
        }
        let comparison_listing = p.comparison_before_reload(same_native_view, mode);
        if let Some(mut superseded) = p.pending.take() {
            if !superseded.keep_rows {
                self.retired.push(Box::new(mem::replace(
                    &mut p.selected,
                    mem::take(&mut superseded.previous_selected),
                )));
                p.cursor = superseded.previous_cursor;
                p.parent_cursor = superseded.previous_parent_cursor;
            }
            self.retired.push(Box::new(superseded));
        }
        p.retire_stream(&mut self.retired);
        let keep_rows = same_location;
        // A re-sort keeps rows the authorization helper read; a Refresh of them
        // asks again (`authorized_listing`).
        let authorized_rows = keep_rows && p.shows_authorized_rows();
        let previous_cursor = if keep_rows { p.cursor } else { p.cursor.take() };
        let previous_parent_cursor = p.parent_cursor;
        p.parent_cursor =
            parent_path(&path).is_some() && (path != p.path || previous_parent_cursor);
        let wanted_cursor = return_cursor.or_else(|| {
            previous_cursor
                .and_then(|id| p.index.by_id.get(&id))
                .and_then(|i| p.entries.get(*i))
                .map(|e| e.path.clone())
        });
        p.pending = Some(Request {
            navigation,
            fallback_remaining: None,
            path,
            history,
            space: None,
            storage_kind: None,
            previous_cursor,
            previous_parent_cursor,
            previous_selected: if keep_rows {
                Arc::default()
            } else {
                mem::take(&mut p.selected)
            },
            previous_selection_origin: p.successful_generation.map(|_| SelectionOrigin {
                navigation: p.selection_committed_context,
                location: p.path.clone(),
            }),
            previous_view,
            wanted_cursor,
            cursor_touched: false,
            accepts_file: false,
            keep_rows,
            background: mode == Reload::Background && keep_rows,
            comparison_listing,
            authorized: authorized_rows && matches!(mode, Reload::Resort | Reload::SizeResort),
            reopens_authorized: authorized_rows && mode == Reload::Navigate,
            changes: None,
        });
        p.rows_navigation_accepted(navigation, mode == Reload::Background && keep_rows);
        p.generation = navigation.0;
        p.loading = true;
        p.set_error("", &mut self.retired);
        p.preserve_viewport = mode == Reload::Background;
    }

    /// Apply a backend event and dispatch any validated directory-link followup.
    /// The sender must be bounded and nonblocking, like the regular UI callbacks.
    pub fn apply_with_sender(&mut self, event: Event, send: &dyn Fn(Command) -> bool) {
        if let Event::Tree(event) = event {
            self.apply_tree_event(*event, send);
            self.flush_comparison(send);
            return;
        }
        let network_session_changed = match &event {
            Event::NetworkUpdated {
                pane,
                navigation,
                update,
            } if self.panes[pane.index()].generation == navigation.0
                && matches!(update.as_ref(), NetworkUpdate::Listing { done: true, .. }) =>
            {
                Some(*pane)
            }
            Event::ListingFinished {
                pane, navigation, ..
            }
            | Event::ListingFailed {
                pane, navigation, ..
            } if self.panes[pane.index()].generation == navigation.0
                && self.panes[pane.index()].network.is_some() =>
            {
                Some(*pane)
            }
            _ => None,
        };
        if let Event::NetworkUpdated {
            pane,
            navigation,
            update,
        } = &event
            && let NetworkUpdate::Native(path) = update.as_ref()
        {
            if self.panes[pane.index()].generation == navigation.0
                && self.panes[pane.index()].network_request
            {
                let previous = self.panes[pane.index()].network.clone();
                if self.navigate(*pane, path.clone(), None, send) {
                    let return_context =
                        previous.map(|context| network_neighborhood::NetworkReturn {
                            root: path.clone(),
                            context,
                        });
                    self.retired.push(Box::new(mem::replace(
                        &mut self.panes[pane.index()].network_return,
                        return_context,
                    )));
                    if let Some(request) = &mut self.panes[pane.index()].pending {
                        // A share handoff must stay in Network on failure, never
                        // silently recover to another share or the OS drive.
                        request.fallback_remaining = Some(0);
                    }
                    // The share is mounted now (on Linux a GVfs location, which the
                    // drive list names); list the drives without waiting for the
                    // periodic refresh. A full queue leaves that refresh to do it.
                    let _ = send(Command::ListVolumes);
                } else {
                    // Activation has completed; a refused native enqueue will
                    // not produce a later listing event to settle this request.
                    let p = &mut self.panes[pane.index()];
                    p.network_request = false;
                    p.loading = false;
                    self.retired.push(Box::new(p.network_pending.take()));
                }
            }
            self.retired.push(Box::new(event));
            return;
        }
        if let Event::ListingFallback {
            pane,
            navigation,
            path,
            error,
        } = event
        {
            self.apply_navigation_fallback(pane, navigation, path, error, send);
            return;
        }
        if let Event::ListingNotAFolder {
            pane,
            navigation,
            parent,
            entry,
            hidden,
        } = event
        {
            self.apply_not_a_folder((pane, navigation), parent, entry, hidden, send);
            return;
        }
        if let Event::FindFileCaptured(result) = event {
            self.find_file_captured(*result, send);
            return;
        }
        if let Event::FindResultValidated(result) = event {
            self.find_validated(*result, send);
            return;
        }
        if let Event::ArchiveUnlocked { request, result } = event {
            self.apply_archive_unlocked(request, result, send);
            return;
        }
        if let Event::TransferDestinationChecked(checked) = event {
            self.transfer_destination_checked(*checked, send);
            return;
        }
        let Some(event) = self.dispatch_drag_event(event, send) else {
            return;
        };
        let Some(event) = self.dispatch_file_action_event(event, send) else {
            return;
        };
        if matches!(&event, Event::NetworkConnectionsFinished(Ok(()))) {
            let _ = send(Command::ListVolumes);
        }
        let committed = match &event {
            Event::ListingFinished {
                pane, navigation, ..
            }
            | Event::ListingFailed {
                pane, navigation, ..
            } if self.panes[pane.index()].generation == navigation.0
                && self.panes[pane.index()].pending.is_some() =>
            {
                Some(*pane)
            }
            _ => None,
        };
        self.dispatch_selection_actions(&event, send);
        let removed_volume_panes = self.panes_on_removed_volumes(&event);
        self.apply(event);
        self.refresh_removed_volumes(removed_volume_panes, send);
        if let Some(pane) = network_session_changed {
            self.tab_session_changed(pane, send);
        }
        self.refresh_operation_paths(send);
        self.flush_space_refreshes(send);
        if let Some(pane) = committed {
            self.panes[pane.index()].selection_rebase_pending = true;
        }
        self.flush_filters(send);
        self.flush_mask_selection(send);
        self.flush_filename_colors(send);
        self.flush_options_acceptance(send);
        self.flush_settings_picker(send);
        self.flush_search(send);
        self.flush_selection(send);
        self.flush_drag_commands(send);
        // A draft opened without a sender (a tree or Find capture) asks about its links.
        self.inspect_copy_draft_links(None, send);
        self.flush_comparison(send);
        self.flush_find_panels();
        self.flush_find_feed_builds(send);
        self.flush_feed_projections(send);
        self.flush_size_order(send);
        self.flush_waiting_folder_sizes(send);
        // A manifest destination was just chosen: save to it now.
        self.begin_pending_checksum_saves(send);
        self.flush_settings_file(send);
        self.flush_output_saves(send);
        self.flush_viewer_saves(send);
        self.dispatch_open_directories(send);
        self.flush_loaded_preferences(send);
    }

    /// Apply a backend event, retiring stale payloads and preserving the last usable location.
    pub fn apply(&mut self, event: Event) {
        if let Event::TransferLinksInspected(result) = event {
            self.transfer_links_inspected(*result);
            return;
        }
        if let Event::DirectoryElevationAvailable {
            pane,
            navigation,
            path,
            availability,
        } = event
        {
            let p = &mut self.panes[pane.index()];
            if p.generation == navigation.0
                && !p.loading
                && !p.error.is_empty()
                && p.pending.is_none()
                && path.is_absolute()
            {
                match availability {
                    midnight_core::ElevationAvailability::Available => {
                        p.elevation_retry = Some((navigation, path));
                    }
                    midnight_core::ElevationAvailability::Unavailable { reason, details } => {
                        self.explain_unavailable_elevation(
                            pane, navigation, &path, &reason, &details,
                        );
                    }
                }
            }
            return;
        }
        if let Event::DirectoryElevationTarget {
            pane,
            navigation,
            path,
            target,
        } = event
        {
            if self.panes[pane.index()]
                .elevation_retry
                .as_ref()
                .is_some_and(|(retry, retried)| *retry == navigation && *retried == path)
            {
                let reason = format!(
                    "This folder is a link to {}: Retry with authorization authorizes that \
                     folder. Its folders are listed, but its files are not opened with the \
                     authorization.",
                    target.display()
                );
                self.explain_unavailable_elevation(pane, navigation, &path, &reason, "");
            }
            return;
        }
        let Some(event) = self.apply_authorized_listing(event) else {
            return;
        };
        if let Event::FolderPresence(result) = event {
            self.apply_folder_presence(result);
            return;
        }
        if let Event::WatchStatus { view, status } = event {
            self.apply_watch_status(view, status);
            return;
        }
        if let Event::RectangleSummary {
            pane,
            token,
            totals,
        } = event
        {
            self.apply_rectangle_summary(pane, token, totals);
            return;
        }
        let Some(event) = self.about_notice.apply(event) else {
            return;
        };
        if let Event::Installation(event) = event {
            self.installation_notice_event(*event);
            return;
        }
        if let Event::ArchiveUnlocked { request, result } = event {
            // Without a sender an action that needs one waits for none.
            self.apply_archive_unlocked(request, result, &|_| false);
            return;
        }
        if let Event::DiagnosticTextReady { request, result } = event {
            self.apply_diagnostic_text(request, result);
            return;
        }
        if let Event::SizeWarningsReady { request, result } = event {
            self.apply_size_warning_report(request, result);
            return;
        }
        if let Event::ArchiveSizes(event) = event {
            self.apply_archive_sizes(*event);
            return;
        }
        if let Event::Tree(event) = event {
            // Adoption requires a sender for the exact Commit acknowledgment.
            self.retired.push(Box::new(event));
            return;
        }
        if let Event::ListingFallback {
            pane,
            navigation,
            error,
            ..
        } = event
        {
            // Embedders without a sender still receive an honest terminal failure.
            self.apply(Event::ListingFailed {
                pane,
                navigation,
                error,
            });
            return;
        }
        if let Event::ListingNotAFolder { parent, entry, .. } = event {
            // Without a sender, the failure that follows is the outcome.
            self.retired.push(Box::new((parent, entry)));
            return;
        }
        let Some(event) = self.apply_clipboard_reads(event) else {
            return;
        };
        if let Event::PathPicked { request, result } = event {
            if self.copies.destination_picker == Some(request) {
                self.copy_destination_picked(request, result);
            } else if self.owns_file_list_picker(request) {
                self.file_list_path_picked(request, result);
            } else if self.owns_checksum_picker(request) {
                self.checksum_path_picked(request, result);
            } else if self.owns_find_picker(request) {
                self.find_path_picked(request, result);
            } else if self.owns_output_picker(request) {
                self.output_path_picked(request, result);
            } else {
                self.settings_path_picked(request, result);
            }
            return;
        }
        if let Event::Checksum(event) = event {
            self.apply_checksum(*event);
            return;
        }
        if let Event::FileList(event) = event {
            self.apply_file_list(*event);
            return;
        }
        if let Event::DesktopActionFinished { request, result } = &event
            && self.owns_file_list_clipboard(*request)
        {
            self.file_list_clipboard_finished(*request, result.clone());
            return;
        }
        if let Event::DesktopActionFinished { request, result } = &event
            && self.owns_checksum_copy(*request)
        {
            self.checksum_copy_finished(*request, result.clone());
            return;
        }
        if let Event::ChecksumRejected(event) = event {
            self.reject_checksum(*event);
            return;
        }
        if let Event::ChecksumManifest(event) = event {
            self.apply_checksum_manifest(*event);
            return;
        }
        if let Event::Find(event) = event {
            self.apply_find(*event);
            return;
        }
        if let Event::FindRejected(rejection) = event {
            self.reject_find(*rejection);
            return;
        }
        if matches!(
            &event,
            Event::FindResultValidated(_)
                | Event::FindFileCaptured(_)
                | Event::TransferDestinationChecked(_)
        ) {
            // A validated navigation or a checked transfer destination needs the
            // sender; retire unhandled payloads.
            self.retired.push(Box::new(event));
            return;
        }
        if matches!(
            event,
            Event::ClipboardFilesRead { .. } | Event::ShellMenuFinished { .. } | Event::DragDrop(_)
        ) {
            // These actions require the sender; a plain apply must neither
            // dispatch an action nor destroy an owned clipboard list on UI.
            self.retired.push(Box::new(event));
            return;
        }
        if let Event::LocaleLoaded(result) = event {
            // Startup loads the locale on its own: a failure is no answer to a gesture.
            match result {
                Ok(locale) => self.number_locale = locale,
                Err(error) => self.desktop.report_background(
                    "Regional format unavailable",
                    &crate::error_presentation::describe(&error),
                ),
            }
            return;
        }
        if let Event::NetworkConnectionsFinished(result) = event {
            if let Err(error) = result {
                self.desktop.report(
                    "Network connections",
                    crate::error_presentation::describe(&error),
                );
            }
            return;
        }
        let Some(event) = self.apply_comparison_event(event) else {
            return;
        };
        let Some(event) = self.apply_colors_event(event) else {
            return;
        };
        let Some(event) = self.apply_feed_build_event(event) else {
            return;
        };
        let Some(event) = self.apply_feed_projection_event(event) else {
            return;
        };
        let Some(event) = self.apply_filter_event(event) else {
            return;
        };
        let Some(event) = self.apply_mask_event(event) else {
            return;
        };
        let Some(event) = self.apply_copy_event(event) else {
            return;
        };
        let Some(event) = self.apply_user_command_event(event) else {
            return;
        };
        let Some(event) = self.apply_operation(event) else {
            return;
        };
        let Some(event) = self.apply_entry_size_event(event) else {
            return;
        };
        let Some(event) = self.apply_search_event(event) else {
            return;
        };
        let Some(event) = self.apply_selection_event(event) else {
            return;
        };
        let Some(event) = self.apply_selection_sizes(event) else {
            return;
        };
        let Some(event) = self.apply_desktop(event) else {
            return;
        };
        let Some(event) = self.apply_network_event(event) else {
            return;
        };
        let Some(event) = self.apply_archive_event(event) else {
            return;
        };
        let event =
            match event {
                Event::VolumesUpdated(volumes) => {
                    if self.volumes.len() != volumes.len()
                        || self.volumes.iter().zip(&volumes).any(|(before, after)| {
                            before.id != after.id || before.root != after.root
                        })
                    {
                        self.volumes_revision = self.volumes_revision.wrapping_add(1);
                    }
                    self.retain_volume_details(&volumes);
                    self.retired
                        .push(Box::new(mem::replace(&mut self.volumes, volumes)));
                    for p in &mut self.panes {
                        if p.history_index.is_some()
                            && let Some(volume) = self
                                .volumes
                                .iter()
                                .filter(|v| p.path.starts_with(&v.root))
                                .max_by_key(|v| v.root.components().count())
                        {
                            p.volume_paths.insert(volume.root.clone(), p.path.clone());
                        }
                    }
                    self.volumes_error.clear();
                    self.choices.authoritative_volumes = true;
                    self.sync_navigation_choices();
                    return;
                }
                Event::VolumesFailed(error) => {
                    self.volumes_error = crate::error_presentation::describe(&error);
                    return;
                }
                Event::VolumeDetailsUpdated {
                    volume_id,
                    root,
                    details,
                } => {
                    self.volume_details_updated(volume_id, root, details);
                    return;
                }
                event => event,
            };
        let (pane, navigation) = match &event {
            Event::ListingStarted {
                pane, navigation, ..
            }
            | Event::EntriesBatch {
                pane, navigation, ..
            }
            | Event::MetadataBatch {
                pane, navigation, ..
            }
            | Event::ListingChanges {
                pane, navigation, ..
            }
            | Event::ListingFinished {
                pane, navigation, ..
            }
            | Event::ListingFailed {
                pane, navigation, ..
            }
            | Event::SpaceUpdated {
                pane, navigation, ..
            }
            | Event::StorageKindUpdated {
                pane, navigation, ..
            } => (*pane, *navigation),
            _ => {
                // Every variant has a dispatcher above. A future unrouted variant must
                // not unwind the UI event loop in release builds.
                debug_assert!(false, "unrouted backend event");
                self.retired.push(Box::new(event));
                return;
            }
        };
        if matches!(&event, Event::ListingFailed { .. })
            && self.panes[pane.index()].generation == navigation.0
            && self.panes[pane.index()]
                .pending
                .as_ref()
                .is_some_and(|request| !request.keep_rows)
        {
            self.cancel_selection_actions(pane);
        }
        let p = &mut self.panes[pane.index()];
        if navigation.0 != p.generation
            || (!matches!(
                &event,
                Event::SpaceUpdated { .. } | Event::StorageKindUpdated { .. }
            ) && p.pending.is_none())
        {
            self.retired.push(Box::new(event));
            return;
        }
        match event {
            Event::ListingStarted { .. } => {}
            // A same-folder re-read keeps the committed rows visible and commits the
            // complete ListingFinished payload; nothing reads its stream.
            Event::EntriesBatch { entries, .. } if p.keeps_rows() => {
                self.retired.push(Box::new(entries));
            }
            Event::MetadataBatch { entries, .. } if p.keeps_rows() => {
                self.retired.push(Box::new(entries));
            }
            Event::EntriesBatch { entries, .. } => {
                let request = p.pending.as_ref().expect("validated pending generation");
                let same_location = request.path == p.path;
                for (offset, entry) in entries.iter().enumerate() {
                    p.streaming_index
                        .insert(entry.id, p.streaming.len() + offset);
                    if !request.keep_rows
                        && !request.cursor_touched
                        && request.wanted_cursor.as_ref() == Some(&entry.path)
                    {
                        p.cursor = Some(entry.id);
                        p.parent_cursor = false;
                    }
                }
                if !request.keep_rows && same_location && !p.selection_dirty {
                    self.retired.push(Box::new(mem::replace(
                        &mut p.selected,
                        request.previous_selected.clone(),
                    )));
                }
                if !request.keep_rows && p.cursor.is_none() && !p.parent_cursor {
                    p.cursor = entries.first().map(|e| e.id);
                }
                p.streaming.extend(entries);
            }
            Event::MetadataBatch { entries, .. } => {
                p.metadata.extend(entries);
            }
            Event::ListingChanges { base, edits, .. } => {
                // Reclaimed off the UI thread like the rows it may hold last.
                if let Some(replaced) = p.listing_changes(base, edits) {
                    self.retired.push(Box::new(replaced));
                }
            }
            Event::ListingFinished { entries, index, .. } => {
                self.retired.push(Box::new(p.network.take()));
                let left = p.archive.take();
                if let Some(session) = left.as_ref().and_then(|a| a.native_session(&p.history)) {
                    self.archive_sessions.released(pane, session);
                }
                self.retired.push(Box::new(left));
                // History keeps the archive's folders by their saved addresses.
                history::release_sessions(&mut p.history, &mut self.retired);
                let mut request = p.pending.take().expect("validated pending generation");
                debug_assert_eq!(request.navigation, navigation);
                let same_location = p.path == request.path;
                let (source_entries, source_index, source_cursor) = if request.keep_rows {
                    (p.entries.as_ref(), &p.index.by_id, p.cursor)
                } else if !p.streaming.is_empty() {
                    (p.streaming.as_slice(), &p.streaming_index, p.cursor)
                } else if same_location {
                    (p.entries.as_ref(), &p.index.by_id, request.previous_cursor)
                } else {
                    (p.streaming.as_slice(), &p.streaming_index, p.cursor)
                };
                let raw_path = |id: &EntryId| {
                    source_index
                        .get(id)
                        .and_then(|i| source_entries.get(*i))
                        .map(|e| &e.path)
                };
                let wanted_cursor = (!request.cursor_touched)
                    .then_some(request.wanted_cursor.as_ref())
                    .flatten()
                    .and_then(|path| index.by_path.get(path))
                    .copied()
                    .or_else(|| {
                        path_target::listed_file_target(&mut p.file_target, &request, &entries)
                    });
                let cursor = wanted_cursor
                    .or_else(|| {
                        source_cursor
                            .as_ref()
                            .and_then(raw_path)
                            .and_then(|path| index.by_path.get(path))
                            .copied()
                    })
                    .or_else(|| {
                        // The focused entry vanished from a same-folder re-read
                        // (delete, move, external removal): stay near its row.
                        let position = source_cursor.and_then(|id| source_index.get(&id))?;
                        request
                            .keep_rows
                            .then(|| {
                                surviving_neighbour(source_entries, *position, &entries, &index)
                            })
                            .flatten()
                    });
                if !request.keep_rows
                    && p.streaming.is_empty()
                    && same_location
                    && !p.selection_dirty
                {
                    self.retired.push(Box::new(mem::replace(
                        &mut p.selected,
                        request.previous_selected.clone(),
                    )));
                }
                p.parent_cursor = parent_path(&request.path).is_some()
                    && p.parent_cursor
                    && wanted_cursor.is_none();
                p.cursor = if p.parent_cursor {
                    None
                } else {
                    cursor.or_else(|| entries.first().map(|e| e.id))
                };
                p.space = request.space.or(if same_location { p.space } else { None });
                // Another location stays unclassified until its own answer arrives.
                p.storage_kind =
                    request
                        .storage_kind
                        .or(if same_location { p.storage_kind } else { None });
                p.path = mem::take(&mut request.path);
                if let Some(volume) = self
                    .volumes
                    .iter()
                    .filter(|v| p.path.starts_with(&v.root))
                    .max_by_key(|v| v.root.components().count())
                {
                    p.volume_paths.insert(volume.root.clone(), p.path.clone());
                }
                if let Some(location) = self
                    .desktop
                    .locations
                    .iter()
                    .filter(|location| {
                        location.kind == LocationKind::Volume && p.path.starts_with(&location.path)
                    })
                    .max_by_key(|location| location.path.components().count())
                {
                    p.volume_paths.insert(location.path.clone(), p.path.clone());
                }
                p.record_history(
                    HistoryEntry::Native(p.path.clone()),
                    request.history,
                    &mut self.retired,
                );
                if request.keep_rows {
                    retain_listed_folder_sizes(&mut p.folder_sizes, &index, &mut self.retired);
                    // A folder the attempted scan never covered (created after it)
                    // is not calculated rather than unfinished; the others keep
                    // their own state.
                    if p.size_scan_attempted {
                        note_new_folders(&mut p.size_scan_new_folders, &p.index, &entries, &index);
                    }
                }
                self.comparison
                    .follow_listing(pane, &request, Some((&p.entries, &entries)));
                p.rows_committing(&request, &entries, &index, &mut self.retired);
                self.retired
                    .push(Box::new(mem::replace(&mut p.entries, entries)));
                self.retired
                    .push(Box::new(mem::replace(&mut p.index, index)));
                self.retired.push(Box::new(p.folder_errors.take()));
                p.authorized_rows = request.authorized.then_some(navigation);
                self.retired.push(Box::new(request));
                p.retire_stream(&mut self.retired);
                p.successful_generation = Some(navigation);
                p.selection_committed_context = p.selection_context;
                p.committed_sort = p.sort;
                p.loading = false;
                p.set_error("", &mut self.retired);
            }
            Event::ListingFailed { error, .. } => {
                let mut request = p.pending.take().expect("validated pending generation");
                self.comparison.follow_listing(pane, &request, None);
                let show_modal = !request.keep_rows || request.reopens_authorized;
                let requested_path = request.path.clone();
                if !request.keep_rows {
                    // The failed destination still shares this navigation ID
                    // with the restored view. Retire its pending selection
                    // acknowledgments before scheduling the source rebase.
                    p.selection_applied = p.selection_revision;
                    p.selection_resolved = p.selection_revision;
                    p.selection_preview.clear();
                    p.selection_deferred = SelectionDefaults::NONE;
                    p.selection_context = request
                        .previous_selection_origin
                        .take()
                        .map_or(NavigationId(0), |origin| origin.navigation);
                    self.retired.push(Box::new(mem::replace(
                        &mut p.selected,
                        mem::take(&mut request.previous_selected),
                    )));
                    p.cursor = request.previous_cursor;
                    p.parent_cursor = request.previous_parent_cursor;
                    if let Some(source) = request
                        .previous_view
                        .as_ref()
                        .filter(|source| source.matches(p))
                    {
                        p.tree.viewport = source.viewport;
                        p.preserve_viewport = true;
                    }
                }
                p.sort = p.committed_sort;
                self.retired.push(Box::new(request));
                p.retire_stream(&mut self.retired);
                p.loading = false;
                p.set_error(
                    crate::error_presentation::describe(&error),
                    &mut self.retired,
                );
                if show_modal {
                    self.show_navigation_error(pane, navigation, &requested_path, &error);
                }
            }
            Event::SpaceUpdated { space, .. } => {
                if let Some(request) = &mut p.pending {
                    request.space = Some(space);
                } else if p.successful_generation == Some(navigation) {
                    p.space = Some(space);
                }
            }
            Event::StorageKindUpdated { kind, .. } => {
                if let Some(request) = &mut p.pending {
                    request.storage_kind = Some(kind);
                } else if p.successful_generation == Some(navigation) {
                    p.storage_kind = Some(kind);
                }
            }
            // The listing variants were selected above; retire anything else.
            event => self.retired.push(Box::new(event)),
        }
    }

    pub(crate) fn up(&mut self, pane: PaneId, send: &dyn Fn(Command) -> bool) -> bool {
        if self.panes[pane.index()].network.is_some()
            || self.panes[pane.index()].network_pending.is_some()
        {
            return self.network_up(pane, send);
        }
        if let Some(previous) = &self.panes[pane.index()].network_return
            && previous.root == self.panes[pane.index()].display_path()
        {
            return self.network_navigate(
                pane,
                NetworkAction::Browse(previous.context.address.clone()),
                send,
            );
        }
        if self.panes[pane.index()].archive.is_some() {
            return self.archive_up(pane, send);
        }
        let Some(path) = self.panes[pane.index()]
            .display_path()
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_owned)
        else {
            return false;
        };
        self.navigate(pane, path, None, send)
    }
    /// Whether either pane has an accepted navigation that has not completed.
    #[cfg(test)]
    pub(crate) fn is_loading(&self) -> bool {
        self.panes.iter().any(|p| p.loading)
    }
    /// Whether volume discovery or either pane currently has a displayed error.
    pub fn has_errors(&self) -> bool {
        !self.desktop.error.is_empty()
            || !self.volumes_error.is_empty()
            || self.panes.iter().any(|p| !p.error.is_empty())
    }
    pub(crate) fn navigate_text(
        &mut self,
        pane: PaneId,
        text: &str,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let p = &self.panes[pane.index()];
        // The editor starts from the shown location, whose explicit bidirectional controls
        // are escaped (`shown_text`). That unchanged text names the location itself, and
        // that text followed by a separator and more path names a path below it. Any other
        // edit is taken as typed, without the quotes and whitespace of a pasted path.
        let location = p.display_location_text();
        let shown = visible_name(&location);
        let edited = text != shown;
        let text = if edited {
            path_target::typed_path(text)
        } else {
            text
        };
        let below;
        let text = match shown {
            std::borrow::Cow::Owned(shown) => match text.strip_prefix(shown.as_str()) {
                Some("") => location.as_str(),
                Some(rest)
                    if rest.starts_with(std::path::is_separator)
                        || shown.ends_with(std::path::is_separator) =>
                {
                    below = format!("{location}{rest}");
                    below.as_str()
                }
                _ => text,
            },
            std::borrow::Cow::Borrowed(_) => text,
        };
        if p.pending_network_text() == Some(text)
            && let Some(action) = p.network_pending.clone()
        {
            // Enter reuses the captured intent; a caption is not a provider identity.
            return self.network_navigate(pane, action, send);
        }
        if text == "Network" {
            return self.network_navigate(pane, NetworkAction::OpenRoot, send);
        }
        if text.starts_with("smb://")
            || text.starts_with("network://")
            || text.starts_with("dns-sd://")
            || text.starts_with("wsdd://")
            || (self.network_available
                && text.starts_with("\\\\")
                && !Path::new(text).is_absolute())
        {
            return self.network_navigate(pane, NetworkAction::Parse(text.into()), send);
        }
        if self.panes[pane.index()].network.is_some()
            || self.panes[pane.index()].network_pending.is_some()
        {
            if text == ".." {
                return self.network_up(pane, send);
            }
            if Path::new(text).is_absolute() {
                return self.navigate_typed_path(pane, logical_path(text.into()), send);
            }
            return self.network_navigate(pane, NetworkAction::Parse(text.into()), send);
        }
        if self.panes[pane.index()].archive.is_some() {
            if text == ".." {
                return self.archive_up(pane, send);
            }
            let path = PathBuf::from(text);
            // The unchanged text of an archive folder keeps its former route.
            if path.is_absolute() && !edited {
                return self.navigate(pane, path, None, send);
            }
            if path.is_absolute() {
                return self.navigate_typed_path(pane, logical_path(path), send);
            }
            self.desktop.report("Archive path", "Navigate archive folders through their rows or parent entry; display text is not a native path.".into());
            return false;
        }
        let current = self.panes[pane.index()].display_path();
        if text == current.to_string_lossy() {
            return self.navigate(pane, current.to_owned(), None, send);
        }
        let input = PathBuf::from(text);
        let path = logical_path(if input.is_absolute() {
            input
        } else {
            current.join(input)
        });
        self.navigate_typed_path(pane, path, send)
    }
    pub(crate) fn open(
        &mut self,
        pane: PaneId,
        row: usize,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        if self.panes[pane.index()].network_hides_rows() {
            return false;
        }
        if self.panes[pane.index()].network.is_some() {
            return self.network_open(pane, row, send);
        }
        // A background re-read keeps the committed rows on screen; opening one
        // of them navigates or launches it as before the re-read began.
        let p = &self.panes[pane.index()];
        if p.loading && !p.keeps_rows_in_background() {
            return false;
        }
        if self.panes[pane.index()].tree_view().is_some()
            && !(self.panes[pane.index()].has_parent() && row == 0)
        {
            return self.open_tree_row(pane, row, send);
        }
        if self.panes[pane.index()].archive.is_some() {
            return self.archive_open(pane, row, send);
        }
        if self.panes[pane.index()].has_parent() && row == 0 {
            return self.up(pane, send);
        }
        let Some(row) = row.checked_sub(self.panes[pane.index()].parent_offset()) else {
            return false;
        };
        let entry = self.panes[pane.index()].display_entry(row).map(|entry| {
            (
                entry.kind,
                entry.path.clone(),
                self.configured_archive_format(entry),
            )
        });
        match entry {
            Some((EntryKind::Directory, path, _)) => self.navigate(pane, path, None, send),
            Some((EntryKind::DirectoryLink, path, _)) => {
                self.open_native_directory(pane, path, send)
            }
            Some((EntryKind::File | EntryKind::Symlink, path, archive)) => {
                if let Some(format) = archive {
                    return self.archive_navigate(pane, ArchiveAction::Open { path, format }, send);
                }
                self.open_native_entry(pane, path, send)
            }
            Some((EntryKind::Other, _, _)) => {
                self.desktop.report(
                    "Cannot open this entry",
                    "Only folders, regular files and links to them can be opened.".into(),
                );
                false
            }
            None => false,
        }
    }
    /// Test shorthand for an unshifted [`Self::select_row_modified`].
    #[cfg(test)]
    pub(crate) fn select_row(
        &mut self,
        pane: PaneId,
        row: usize,
        toggle: bool,
        send: &dyn Fn(Command) -> bool,
    ) {
        self.select_row_modified(pane, row, toggle, false, send);
    }
    pub(crate) fn move_cursor(&mut self, pane: PaneId, key: i32, send: &dyn Fn(Command) -> bool) {
        if matches!(key, 13 | 14) {
            self.move_to_selected(pane, key == 13);
            return;
        }
        if key == 9 && self.defer_tree_search_insert(pane) {
            return;
        }
        if self.panes[pane.index()].tree_view().is_some() && matches!(key, 8 | 9) {
            let row = self.panes[pane.index()].cursor_index().unwrap_or(0);
            if key == 8 {
                self.measure_tree_row(pane, row, send);
            }
            if !self.select_tree_row(pane, row, true, false, send) {
                return;
            }
            self.focus_display_row(pane, row.saturating_add(1));
            return;
        }
        if self.panes[pane.index()].archive.is_some() && matches!(key, 8 | 9) {
            // As in a folder, the toggled row must be shown in settled rows.
            if !self.panes[pane.index()].focus_actionable() {
                return;
            }
            let row = self.panes[pane.index()].cursor_index().unwrap_or(0);
            let measured = self.panes[pane.index()].cursor;
            self.archive_select_row(pane, row, true, false, send);
            if key == 8
                && let Some(entry) = measured
            {
                self.measure_archive_entry(pane, entry, send);
            }
            let last = self.panes[pane.index()].display_len();
            self.focus_display_row(pane, row.saturating_add(1).min(last));
            return;
        }
        let p = &self.panes[pane.index()];
        // The toggled row must be shown: neither a filtered view being computed nor a
        // filter that hides the focused row. Insert clears the query before its toggle
        // arrives; while searching, Space is query text.
        if matches!(key, 8 | 9) && !p.focus_actionable() {
            return;
        }
        let count = p.display_len() + p.parent_offset();
        if count == 0 {
            return;
        }
        // A filtered view being computed (a re-read of a filtered panel) shows no cursor
        // row: moving from the first row would lose the cursor's place.
        let current = match p.cursor_index() {
            Some(current) => current,
            None if p.search_view_waiting() => return,
            None => 0,
        };
        let toggle = ((key == 8 || key == 9) && !p.parent_cursor)
            .then(|| {
                p.cursor
                    .and_then(|id| p.entry_by_id(id))
                    .map(|entry| (entry.path.clone(), entry.id))
            })
            .flatten();
        if let Some((path, entry)) = toggle {
            if !self.send_selection(pane, SelectionAction::Toggle(path), send) {
                return;
            }
            if key == 8 {
                self.measure_entry(pane, entry, send);
            }
        }
        let page = self.panes[pane.index()].page_rows.max(1);
        let row = match key {
            2 => current.saturating_sub(1),
            3 | 8 | 9 => (current + 1).min(count - 1),
            4 => current.saturating_sub(page),
            5 => current.saturating_add(page).min(count - 1),
            6 => 0,
            7 => count - 1,
            _ => current,
        };
        self.focus_display_row(pane, row);
    }

    pub(crate) fn focus_display_row(&mut self, pane: PaneId, row: usize) {
        let p = &mut self.panes[pane.index()];
        let count = p.display_len() + p.parent_offset();
        if count == 0 {
            return;
        }
        let row = row.min(count - 1);
        p.preserve_viewport = false;
        if let Some(request) = &mut p.pending {
            request.cursor_touched = true;
        }
        if let Some(archive) = &mut p.archive {
            archive.wanted_cursor = None;
        }
        if p.has_parent() && row == 0 {
            p.cursor = None;
            p.parent_cursor = true;
        } else {
            p.cursor = p
                .display_entry(row - p.parent_offset())
                .map(|entry| entry.id);
            p.parent_cursor = false;
        }
    }
    pub(crate) fn sort(
        &mut self,
        pane: PaneId,
        column: SortColumn,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        if let Some(feed) = self.feed(pane) {
            // Find results keep their own orders: a file's type follows its extension,
            // and the columns read only for shown rows do not order them.
            let column = match column {
                SortColumn::Name => FindSortColumn::Name,
                SortColumn::Type | SortColumn::FileType => FindSortColumn::Extension,
                SortColumn::Size => FindSortColumn::Size,
                SortColumn::Modified => FindSortColumn::Modified,
                SortColumn::Attributes | SortColumn::Created | SortColumn::LinkTarget => {
                    return false;
                }
            };
            let sort = FindSortSpec {
                column,
                descending: feed.projection.desired.sort.column == column
                    && !feed.projection.desired.sort.descending,
            };
            return self.request_feed_sort(pane, sort, send);
        }
        let p = &self.panes[pane.index()];
        if p.tree_view().is_some() {
            let options = TreeProjectionOptions {
                sort: SortSpec {
                    column,
                    descending: p.sort.column == column && !p.sort.descending,
                },
                filter: p.search.panel_filter.clone(),
                search: p.tree_search_options(),
            };
            return self.request_tree_options(pane, options, tree_options::Origin::Sort, send);
        }
        let p = &mut self.panes[pane.index()];
        let old = p.sort;
        p.sort = SortSpec {
            column,
            descending: p.sort.column == column && !p.sort.descending,
        };
        if p.network_pending.is_some() {
            let Some(action) = p.pending_network_browse() else {
                p.sort = old;
                return false;
            };
            if self.network_navigate(pane, action, send) {
                return true;
            }
            self.panes[pane.index()].sort = old;
            return false;
        }
        if let Some(network) = &p.network {
            let address = network.address.clone();
            if self.network_navigate(pane, NetworkAction::Browse(address), send) {
                return true;
            }
            self.panes[pane.index()].sort = old;
            return false;
        }
        if let Some(archive) = &p.archive {
            let location = archive.location.clone();
            if self.archive_navigate(pane, ArchiveAction::List(location), send) {
                return true;
            }
            self.panes[pane.index()].sort = old;
            return false;
        }
        let path = p.display_path().to_owned();
        if self.navigate_impl(pane, path, None, Reload::Resort, send) {
            true
        } else {
            self.panes[pane.index()].sort = old;
            false
        }
    }
    pub(crate) fn choose_volume(
        &mut self,
        pane: PaneId,
        volume: usize,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let Some(volume) = self.volumes.get(volume) else {
            return false;
        };
        let path = self.panes[pane.index()]
            .volume_paths
            .get(&volume.root)
            .unwrap_or(&volume.root)
            .clone();
        self.navigate(pane, path, None, send)
    }
}

impl Pane {
    fn new(path: PathBuf) -> Self {
        Self {
            tree: tree::State::default(),
            archive: None,
            archive_request: false,
            network: None,
            network_request: false,
            network_pending: None,
            network_return: None,
            parent_cursor: parent_path(&path).is_some(),
            path,
            entries: Arc::from([]),
            cursor: None,
            folder_sizes: HashMap::new(),
            folder_column_samples: SizeColumnSamples::default(),
            size_order: Default::default(),
            size_scan: None,
            cancelled_size_scan: None,
            size_scan_scope: None,
            size_scan_attempted: false,
            size_scan_new_folders: HashSet::new(),
            entry_size_scans: Vec::new(),
            folder_presence: folder_presence::State::default(),
            folder_errors: None,
            preserve_viewport: false,
            page_rows: DEFAULT_PAGE_ROWS,
            reveal_cursor: std::cell::Cell::new(false),
            size_scan_generation: 0,
            selection_sizes: selection_sizes::State::default(),
            selected: Arc::default(),
            selection_preview: Vec::new(),
            rectangle_preview: None,
            selection_anchor: None,
            selection_anchor_id: None,
            selection_anchor_cursor: None,
            selection_context: NavigationId(0),
            selection_committed_context: NavigationId(0),
            selection_revision: SelectionRevision(0),
            selection_applied: SelectionRevision(0),
            selection_resolved: SelectionRevision(0),
            selection_pending_bulk: false,
            selection_dirty: false,
            selection_rebase_pending: false,
            selection_deferred: SelectionDefaults::NONE,
            history: vec![],
            history_index: None,
            archive_history_request: None,
            archive_resume: None,
            error: String::new(),
            elevation_retry: None,
            authorized_retry: None,
            authorized_rows: None,
            error_details: None,
            error_revision: 0,
            loading: false,
            sort: SortSpec::default(),
            space: None,
            storage_kind: None,
            streaming: vec![],
            metadata: HashMap::new(),
            pending: None,
            refresh_hint: false,
            watch_status: None,
            generation: 0,
            successful_generation: None,
            rows_epoch: None,
            row_edits: None,
            index: Arc::new(DirectoryIndex::from_entries(&[])),
            volume_paths: HashMap::new(),
            streaming_index: HashMap::new(),
            committed_sort: SortSpec::default(),
            search: search::SearchState::default(),
            file_target: None,
        }
    }

    pub(crate) fn displayed_generation(&self) -> NavigationId {
        if self.showing_stream() {
            NavigationId(self.generation)
        } else {
            self.successful_generation
                .unwrap_or(NavigationId(self.generation))
        }
    }

    pub(crate) fn entry_by_id(&self, id: EntryId) -> Option<&Entry> {
        if self.network_hides_rows() {
            return None;
        }
        if let Some(view) = self.tree_view() {
            return view
                .index
                .directory
                .by_id
                .get(&id)
                .and_then(|position| view.rows.get(*position))
                .map(|row| &row.entry);
        }
        let index = if self.showing_stream() {
            self.streaming_index.get(&id)
        } else {
            self.index.by_id.get(&id)
        }?;
        self.rows().get(*index)
    }
    pub(crate) fn has_parent(&self) -> bool {
        if self.network_hides_rows() {
            return false;
        }
        if self.network.is_some() {
            return true;
        }
        self.archive.is_some() || parent_path(self.display_path()).is_some()
    }
    pub(crate) fn parent_offset(&self) -> usize {
        usize::from(self.has_parent())
    }
    pub(crate) fn display_path(&self) -> &Path {
        self.pending
            .as_ref()
            .map_or(self.path.as_path(), |request| request.path.as_path())
    }
    pub(crate) fn visible_space(&self) -> Option<SpaceInfo> {
        if self.network_request || (self.network.is_some() && self.pending.is_none()) {
            return None;
        }
        // A re-read of the shown folder keeps showing its free space until it answers.
        self.pending.as_ref().map_or(self.space, |request| {
            request.space.or(if request.path == self.path {
                self.space
            } else {
                None
            })
        })
    }
    /// The visible location's storage, `Unknown` while it is not classified yet.
    pub(crate) fn visible_storage_kind(&self) -> StorageKind {
        self.visible_storage_classification().unwrap_or_default()
    }
    /// The visible location's storage classification, `None` while the backend's
    /// answer for it is pending. A same-folder re-read keeps the shown classification.
    pub(crate) fn visible_storage_classification(&self) -> Option<StorageKind> {
        if self.network_request || (self.network.is_some() && self.pending.is_none()) {
            return Some(StorageKind::Network);
        }
        self.pending.as_ref().map_or(self.storage_kind, |request| {
            request.storage_kind.or(if request.path == self.path {
                self.storage_kind
            } else {
                None
            })
        })
    }
    pub(crate) fn rows(&self) -> &[Entry] {
        if self.network_hides_rows() {
            return &[];
        }
        if self.showing_stream() {
            &self.streaming
        } else {
            &self.entries
        }
    }
    /// Whether the selection anchor still starts the next Shift range: only while the
    /// cursor stays where the anchor left it. A cursor moved without Shift (keys in
    /// every view, search, a jump) or a bulk selection change makes the range start at
    /// the cursor's row instead. One comparison, whatever the folder's size.
    pub(crate) fn anchor_current(&self) -> bool {
        self.cursor.is_some() && self.selection_anchor_cursor == self.cursor
    }
    /// The anchor was set or kept with the cursor where it is now.
    pub(crate) fn keep_anchor(&mut self) {
        self.selection_anchor_cursor = self.cursor;
    }
    /// Forget the anchor: the next Shift range starts at the cursor.
    pub(crate) fn forget_anchor(&mut self) {
        self.selection_anchor_cursor = None;
    }
    pub(crate) fn cursor_index(&self) -> Option<usize> {
        if self.network_hides_rows() {
            return None;
        }
        if self.parent_cursor && self.has_parent() {
            return Some(0);
        }
        if self.search_view_waiting() {
            return None;
        }
        self.cursor
            .and_then(|id| {
                if self.showing_stream() {
                    self.streaming_index.get(&id)
                } else {
                    self.display_index().by_id.get(&id)
                }
            })
            .map(|i| *i + self.parent_offset())
    }
    pub(crate) fn showing_stream(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|request| !request.keep_rows)
    }
    /// A pending same-folder re-read stages privately behind the committed rows.
    fn keeps_rows(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|request| request.keep_rows)
    }
    fn retire_stream(&mut self, retired: &mut Vec<DeferredDrop>) {
        retired.push(Box::new(mem::take(&mut self.streaming)));
        retired.push(Box::new(mem::take(&mut self.streaming_index)));
        retired.push(Box::new(mem::take(&mut self.metadata)));
    }
}

fn parent_path(path: &Path) -> Option<&Path> {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
}

/// The caret's replacement after its entry vanished from a same-folder re-read:
/// the nearest surviving neighbour in the old order (later rows first), within a
/// bounded reach, else the same position in the new listing.
fn surviving_neighbour(
    old: &[Entry],
    position: usize,
    new: &[Entry],
    index: &DirectoryIndex,
) -> Option<EntryId> {
    const REACH: usize = 1024;
    let later = position.saturating_add(1)..old.len().min(position.saturating_add(REACH + 1));
    let earlier = (position.saturating_sub(REACH)..position.min(old.len())).rev();
    later
        .chain(earlier)
        .find_map(|row| {
            old.get(row)
                .and_then(|entry| index.by_path.get(&entry.path))
                .copied()
        })
        .or_else(|| {
            new.get(position.min(new.len().checked_sub(1)?))
                .map(|entry| entry.id)
        })
}

/// Computed sizes survive a same-folder re-read only for folders it still lists.
fn retain_listed_folder_sizes(
    sizes: &mut HashMap<PathBuf, FolderSize>,
    index: &DirectoryIndex,
    retired: &mut Vec<DeferredDrop>,
) {
    if sizes.is_empty() {
        return;
    }
    let vanished: Vec<_> = sizes
        .extract_if(|path, _| {
            !index
                .by_path
                .get(path)
                .is_some_and(|id| index.is_directory(*id))
        })
        .collect();
    if !vanished.is_empty() {
        retired.push(Box::new(vanished));
    }
}

/// Folders a same-folder re-read lists for the first time since the attempted full
/// size scan: new ones stay new while listed, and folders that the previous listing
/// did not have become new. Only the directory rows are visited, 64 rows per bit word,
/// so a re-read of a large folder of files costs no per-entry hash lookups here.
fn note_new_folders(
    new: &mut HashSet<PathBuf>,
    previous: &DirectoryIndex,
    entries: &[Entry],
    index: &DirectoryIndex,
) {
    let lists = |index: &DirectoryIndex, path: &Path| {
        index
            .by_path
            .get(path)
            .is_some_and(|id| index.is_directory(*id))
    };
    new.retain(|path| lists(index, path));
    for (word, bits) in index.directory_bits.iter().enumerate() {
        let mut remaining = *bits;
        while remaining != 0 {
            let row = word * 64 + remaining.trailing_zeros() as usize;
            remaining &= remaining - 1;
            let Some(entry) = entries.get(row) else {
                continue;
            };
            let Some(path) = entry.native_path() else {
                continue;
            };
            // A path listed twice names its later row, as in `by_path`.
            if index.by_path.get(path) == Some(&entry.id)
                && !lists(previous, path)
                && !new.contains(path)
            {
                new.insert(path.to_owned());
            }
        }
    }
}

/// Navigation uses logical parents: `link/..` goes to the link's lexical parent,
/// without resolving filesystem targets. Raw OsStr components remain lossless.
fn logical_path(path: PathBuf) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(result.components().next_back(), Some(Component::Normal(_))) {
                    result.pop();
                } else if !result.has_root() {
                    result.push(component.as_os_str());
                }
            }
            component => result.push(component.as_os_str()),
        }
    }
    if result.as_os_str().is_empty() {
        result.push(".");
    }
    result
}

#[cfg(test)]
#[path = "presenter/tests/mod.rs"]
mod tests;
