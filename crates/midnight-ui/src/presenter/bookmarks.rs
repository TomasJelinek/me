//! Durable native/archive/Network hot paths. Persistence uses the existing settings worker.
//! A Hot Path's number is its place in the list: the first ten have 1–9 and 0
//! (`UserPreferences::number_hot_paths`), so moving a path renumbers it. Hot paths of
//! another operating system stay inactive after this system's: they keep their identity
//! and their place, opening one only explains why, and they can be removed.
use super::*;

impl Presenter {
    pub fn bookmarks(&self) -> &[Bookmark] {
        &self.preferences.values.bookmarks
    }

    pub(crate) fn is_saved_hot_path(&self, pane: PaneId) -> bool {
        let displayed = &self.panes[pane.index()];
        if self.feed(pane).is_some() || displayed.network_request || self.bookmarks().is_empty() {
            return false;
        }
        let archive = displayed
            .archive
            .as_ref()
            .map(archives::ArchivePane::saved_address);
        let network = displayed.network.as_ref().map(|state| &state.address);
        self.bookmarks().iter().any(|bookmark| {
            bookmark.matches_location(displayed.display_path(), archive.as_ref(), network)
        })
    }

    /// Inactive hot paths whose locations belong to another operating system.
    pub fn foreign_hot_paths(&self) -> &[ForeignHotPath] {
        &self.preferences.values.foreign_hot_paths
    }

    fn report_foreign_hot_path(&mut self, path: &ForeignHotPath) {
        let (system, current) = (path.system.name(), PathSystem::CURRENT.name());
        self.desktop.inform(
            "Hot Path not available",
            format!(
                "{}\n\nThis {system} path is kept for {system} and is not available on \
                 {current}. Remove it in Manage Hot Paths when you no longer need it.",
                path.location
            ),
        );
    }

    /// Save the displayed typed location, never parse the visible path text.
    pub fn add_bookmark(
        &mut self,
        pane: PaneId,
        name: String,
        slot: Option<u8>,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        if self.panes[pane.index()].network_request {
            self.desktop.inform(
                "Hot Path",
                "Wait for the network location to finish opening before saving it.".into(),
            );
            return false;
        }
        let Some(mut location) = self.capture_bookmark_location(pane, name) else {
            return false;
        };
        location.slot = slot;
        self.add_bookmark_location(location, send)
    }

    pub(crate) fn capture_bookmark_location(&self, pane: PaneId, name: String) -> Option<Bookmark> {
        if self.feed(pane).is_some() || self.panes[pane.index()].network_request {
            return None;
        }
        let displayed = &self.panes[pane.index()];
        let network = displayed
            .network
            .as_ref()
            .map(|state| state.address.clone());
        let archive = displayed
            .archive
            .as_ref()
            .map(archives::ArchivePane::saved_address);
        let path = displayed.network.as_ref().map_or_else(
            || {
                archive
                    .as_ref()
                    .and_then(|address| address.container.parent())
                    .unwrap_or_else(|| displayed.display_path())
                    .to_owned()
            },
            |network| network.origin.clone(),
        );
        Some(Bookmark {
            id: BookmarkId(1),
            name,
            path,
            archive,
            network,
            slot: None,
        })
    }

    /// Save `location` at the end of the list, or with `slot` at that number's place
    /// (Ctrl+Shift+digit), moving the paths from there down by one. An already saved
    /// location keeps its identity and moves to that place.
    pub(crate) fn add_bookmark_location(
        &mut self,
        location: Bookmark,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let Bookmark {
            name,
            path,
            archive,
            network,
            slot,
            ..
        } = location;
        if slot.is_some_and(|slot| !(1..=10).contains(&slot)) {
            return false;
        }
        // A number's place among this system's paths, which come first.
        let place = |count: usize| slot.map_or(count, |slot| usize::from(slot - 1).min(count));
        if let Some(index) = self.bookmarks().iter().position(|bookmark| {
            bookmark.matches_location(&path, archive.as_ref(), network.as_ref())
        }) {
            let mut preferences = self.preferences.values.clone();
            let mut saved = preferences.bookmarks.remove(index);
            let label = saved.display_text();
            // Re-adding a freshly opened revision refreshes the locator while keeping its
            // identity and name.
            let refreshed = saved.archive != archive || saved.network != network;
            saved.archive = archive;
            saved.network = network;
            let target = if slot.is_some() {
                place(preferences.bookmarks.len())
            } else {
                index
            };
            preferences.bookmarks.insert(target, saved);
            preferences.number_hot_paths();
            // A path that took another place took that place's number: say which.
            let message = match preferences.bookmarks[target].slot {
                Some(number) if target != index => {
                    format!("Moved to Hot Path {}: {label}", number % 10)
                }
                _ => format!("Already in Hot Paths: {label}"),
            };
            if refreshed || target != index {
                self.update_preferences(preferences, send);
            }
            self.desktop.confirm(message);
            return true;
        }
        if self.bookmarks().len() + self.foreign_hot_paths().len() >= MAX_BOOKMARKS {
            self.desktop.report(
                "Hot Path limit reached",
                format!("Up to {MAX_BOOKMARKS} Hot Paths can be saved."),
            );
            return false;
        }
        let Some(id) = self
            .bookmarks()
            .iter()
            .map(|bookmark| bookmark.id.0)
            .chain(self.foreign_hot_paths().iter().map(|path| path.id.0))
            .max()
            .unwrap_or(0)
            .max(self.preferences.bookmark_generation)
            .checked_add(1)
            .map(BookmarkId)
        else {
            return false;
        };
        let bookmark = Bookmark {
            network,
            archive,
            id,
            name,
            path,
            slot: None,
        };
        if let Err(error) = bookmark.validate() {
            self.desktop.report("Cannot save Hot Path", error.into());
            return false;
        }
        let mut preferences = self.preferences.values.clone();
        let label = bookmark.display_text();
        let target = place(preferences.bookmarks.len());
        preferences.bookmarks.insert(target, bookmark);
        preferences.number_hot_paths();
        self.preferences.bookmark_generation = id.0;
        self.update_preferences(preferences, send);
        self.desktop.confirm(format!("Added to Hot Paths: {label}"));
        true
    }

    pub fn open_bookmark(
        &mut self,
        pane: PaneId,
        id: BookmarkId,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let Some(bookmark) = self.bookmarks().iter().find(|bookmark| bookmark.id == id) else {
            let Some(path) = self
                .foreign_hot_paths()
                .iter()
                .find(|path| path.id == id)
                .cloned()
            else {
                return false;
            };
            self.report_foreign_hot_path(&path);
            return true;
        };
        if let Some(address) = bookmark.network.clone() {
            self.open_network_address(pane, bookmark.path.clone(), address, send)
        } else if let Some(address) = bookmark.archive.clone() {
            self.open_archive_address(pane, address, send)
        } else {
            self.navigate(pane, bookmark.path.clone(), None, send)
        }
    }

    pub fn remove_bookmark(&mut self, id: BookmarkId, send: &dyn Fn(Command) -> bool) -> bool {
        let mut preferences = self.preferences.values.clone();
        if let Some(index) = preferences
            .bookmarks
            .iter()
            .position(|bookmark| bookmark.id == id)
        {
            preferences.bookmarks.remove(index);
        } else if let Some(index) = preferences
            .foreign_hot_paths
            .iter()
            .position(|path| path.id == id)
        {
            preferences.foreign_hot_paths.remove(index);
        } else {
            return false;
        }
        // The paths below it move up a place, and so a number.
        preferences.number_hot_paths();
        self.update_preferences(preferences, send);
        true
    }

    /// Move a saved path one place up (`down` false) or down in its list, which is the
    /// Hot Paths menu's order; the two paths exchange their numbers. At either end of its
    /// list nothing changes.
    pub fn move_bookmark(
        &mut self,
        id: BookmarkId,
        down: bool,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let Some(index) = self.hot_path_place(id) else {
            return false;
        };
        let target = if down {
            index + 1
        } else {
            match index.checked_sub(1) {
                Some(target) => target,
                None => return false,
            }
        };
        self.move_bookmark_to(id, target, send)
    }

    /// The place of a saved path in the list: this system's paths, then another system's.
    fn hot_path_place(&self, id: BookmarkId) -> Option<usize> {
        self.bookmarks()
            .iter()
            .map(|bookmark| bookmark.id)
            .chain(self.foreign_hot_paths().iter().map(|path| path.id))
            .position(|saved| saved == id)
    }

    /// Move a saved path to `place` in the list (dropped there, or one place up or down),
    /// moving the paths between down or up by one; numbers follow the places. This
    /// system's paths and another system's inactive ones are stored apart, so each moves
    /// among its own: a place beyond them is their first or last. True when it moved.
    pub fn move_bookmark_to(
        &mut self,
        id: BookmarkId,
        place: usize,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        fn shift<T>(items: &mut Vec<T>, from: usize, to: usize) -> bool {
            let to = to.min(items.len().saturating_sub(1));
            if from == to {
                return false;
            }
            let item = items.remove(from);
            items.insert(to, item);
            true
        }
        let mut preferences = self.preferences.values.clone();
        let natives = preferences.bookmarks.len();
        let moved = if let Some(index) = preferences
            .bookmarks
            .iter()
            .position(|bookmark| bookmark.id == id)
        {
            shift(&mut preferences.bookmarks, index, place)
        } else if let Some(index) = preferences
            .foreign_hot_paths
            .iter()
            .position(|path| path.id == id)
        {
            shift(
                &mut preferences.foreign_hot_paths,
                index,
                place.saturating_sub(natives),
            )
        } else {
            return false;
        };
        if moved {
            preferences.number_hot_paths();
            self.update_preferences(preferences, send);
        }
        moved
    }

    /// Rename a saved path. The application binds no rename gesture yet; preference
    /// loading and the keyboard options tests exercise this presenter contract.
    pub fn rename_bookmark(
        &mut self,
        id: BookmarkId,
        name: String,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let mut preferences = self.preferences.values.clone();
        let Some(bookmark) = preferences
            .bookmarks
            .iter_mut()
            .find(|bookmark| bookmark.id == id)
        else {
            return false;
        };
        bookmark.name = name;
        if let Err(error) = bookmark.validate() {
            self.desktop.report("Cannot rename Hot Path", error.into());
            return false;
        }
        self.update_preferences(preferences, send);
        true
    }

    /// Ctrl+Shift+digit: put the current location at that number's place, moving the
    /// paths from there down by one; every saved path is kept.
    pub fn assign_bookmark_slot(
        &mut self,
        pane: PaneId,
        slot: u8,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        if !(1..=10).contains(&slot) {
            return false;
        }
        // Named after the folder the panel shows: inside an archive that is the archive
        // folder, not the native folder the archive was opened from.
        let mut name = match self.panes[pane.index()].network.as_ref() {
            Some(network) => network.address.display.clone(),
            None => {
                let shown = self
                    .capture_bookmark_location(pane, String::new())
                    .map_or_else(
                        || self.panes[pane.index()].display_path().to_owned(),
                        |location| PathBuf::from(location.display_text()),
                    );
                shown
                    .file_name()
                    .unwrap_or(shown.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            }
        };
        if name.len() > MAX_BOOKMARK_NAME_BYTES
            || name.trim().is_empty()
            || name.chars().any(char::is_control)
        {
            // A valid native basename can contain controls or expand beyond the
            // Unicode label bound when malformed bytes need replacement glyphs.
            name = format!("Hot Path {}", if slot == 10 { 0 } else { slot });
        }
        self.add_bookmark(pane, name, Some(slot), send)
    }

    pub fn jump_bookmark(
        &mut self,
        pane: PaneId,
        slot: u8,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let id = self
            .bookmarks()
            .iter()
            .find(|bookmark| bookmark.slot == Some(slot))
            .map(|bookmark| bookmark.id)
            .or_else(|| {
                self.foreign_hot_paths()
                    .iter()
                    .find(|path| path.slot == Some(slot))
                    .map(|path| path.id)
            });
        id.is_some_and(|id| self.open_bookmark(pane, id, send))
    }
}
#[cfg(test)]
#[path = "bookmark_capture_tests.rs"]
mod capture_tests;
