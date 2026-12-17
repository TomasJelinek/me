//! Dispatch semantic file actions without holding state across focus changes.
use crate::{
    CompareBadges, MainWindow,
    file_keys::{FileKey, WindowAction},
};
use slint::ComponentHandle;

pub(crate) fn dispatch(window: &MainWindow, pane: i32, action: FileKey) -> i32 {
    // A panel that shows search results (Feed to panel) takes its actions first.
    if let Some(handled) = crate::find_windows::feed::dispatch(window, pane, &action) {
        return handled;
    }
    match action {
        FileKey::Native => return 0,
        FileKey::Consumed => return 1,
        FileKey::FocusPath => return 2,
        FileKey::ClearSearch => return 3,
        FileKey::ErasePrevious => return 4,
        FileKey::ClearAndInsert => return 5,
        FileKey::TryDrive(letter) => {
            // A drive with this letter opens (Windows). Without one, which is always
            // so on Linux, the key is the typed uppercase letter on every platform: it
            // starts or extends the filename search, as any typed character does.
            if window.invoke_drive_letter(pane, letter.to_string().into()) {
                return 1;
            }
            return crate::find_windows::feed::dispatch(window, pane, &FileKey::Native)
                .unwrap_or(0);
        }
        FileKey::Bulk(operation) => window.invoke_bulk_selection(pane, operation),
        FileKey::Sort(column) => window.invoke_sort(pane, column),
        FileKey::Action(action) => window.invoke_action(pane, action),
        FileKey::Panel(key) => window.invoke_key(pane, key),
        FileKey::FolderSizes => window.invoke_folder_sizes(pane),
        FileKey::Properties => window.invoke_properties(pane),
        FileKey::DriveInfo => window.invoke_drive_info(pane),
        FileKey::Metadata(case) => window.invoke_open_metadata(pane, case),
        FileKey::View(basic) => window.invoke_view_file(pane, basic),
        FileKey::CompareFiles => window.invoke_compare_files(pane),
        FileKey::Find => window.invoke_find_files(pane),
        FileKey::Checksums => window.invoke_calculate_checksums(pane),
        FileKey::MakeFileList => window.invoke_make_file_list(pane),
        FileKey::UserCommand(id) => {
            window.invoke_execute_user_command(id.as_str().into(), "".into())
        }
        FileKey::Edit => window.invoke_edit_file(pane),
        FileKey::Compare => window.invoke_open_comparison(),
        // Escape stays unhandled when no comparison is shown.
        FileKey::ClearComparison => {
            return i32::from(window.global::<CompareBadges>().invoke_clear());
        }
        FileKey::Filter => window.invoke_open_panel_filter(pane),
        FileKey::Zoom => window.invoke_toggle_panel_zoom(pane),
        FileKey::Mutation(action) => window.invoke_mutation(pane, action),
        FileKey::Clipboard(operation) => window.invoke_file_clipboard(pane, operation),
        FileKey::Window(action) => dispatch_window(window, pane, action),
    }
    1
}

pub(crate) fn dispatch_window(window: &MainWindow, pane: i32, action: WindowAction) {
    use WindowAction as A;
    let displayed_pane = |pane| {
        if window.get_panels_swapped() {
            1 - pane
        } else {
            pane
        }
    };
    match action {
        A::OtherPanel => {
            if window.get_volume_popup_pane() >= 0 {
                window.invoke_commit_volume_shortcut(pane);
            } else {
                window.invoke_navigation_choice(pane, "other-panel".into());
            }
        }
        A::SwapPanels => window.invoke_swap_panels(),
        A::NewTab => window.invoke_tab_new(pane),
        A::CloseTab => window.invoke_tab_close_active(pane),
        A::ReopenTab => window.invoke_tab_reopen(pane),
        A::PreviousTab => window.invoke_tab_cycle(pane, -1),
        A::Tab(number) => window.invoke_tab_number(pane, number),
        A::BookmarkAdd => window.invoke_bookmark_add(
            pane,
            if pane == 0 {
                window.get_left_bookmark_name()
            } else {
                window.get_right_bookmark_name()
            },
            0,
        ),
        A::BookmarkAssign(slot) => window.invoke_bookmark_slot(pane, slot),
        A::BookmarkOpen(slot, other) => {
            window.invoke_bookmark_jump(if other { 1 - pane } else { pane }, slot)
        }
        A::ToggleCommand => {
            if window.get_command_focused() {
                window.invoke_focus_files();
            } else {
                window.invoke_focus_command();
            }
        }
        A::InsertName => window.invoke_insert_name(),
        A::InsertFullPath => window.invoke_insert_full_path(),
        A::InsertPath(position) => window.invoke_insert_path(if position < 0 {
            window.get_active_pane()
        } else {
            displayed_pane(position)
        }),
        A::ExecuteCommand => window.invoke_execute_command(),
        A::ElevatedTerminal => window.invoke_open_terminal_elevated(),
        A::CommandHistory(older) => window.invoke_command_history_step(older),
        A::FocusFiles => window.invoke_focus_files(),
        A::Volumes(position) => window.invoke_open_volume_menu(displayed_pane(position)),
        A::Help => window.invoke_show_app_menu(0),
        A::UserMenu => window.invoke_show_app_menu(1),
        A::MainMenu => window.invoke_show_app_menu(2),
        A::Options => window.invoke_show_options(),
        A::Jobs => window.invoke_show_operations(),
        A::About => window.invoke_show_about(),
        A::ClipboardImage => window.invoke_view_clipboard_image(),
        A::CustomCommands => {
            window.set_options_topic_index(
                crate::presenter::settings_picker::OPTIONS_TOPIC_CUSTOM_COMMANDS,
            );
            window.invoke_show_options();
        }
        A::Bookmarks => window.invoke_show_bookmarks(pane),
        A::ViewMode(mode) => window.invoke_change_view_mode(pane, mode),
        A::Exit => window.invoke_exit(),
        A::Network(disconnect) => {
            if window.get_network_available() {
                window.invoke_network_connections(disconnect);
            }
        }
    }
}
