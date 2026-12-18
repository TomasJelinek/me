//! Each pane owns a bounded collection of locations and one live backend slot.
//! Parked tabs keep small navigation state, never directory snapshots or scans.
use super::*;
mod session;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabSummary {
    pub id: TabId,
    pub title: String,
    pub path: PathBuf,
    /// Complete displayed location, including archive members or network addresses.
    pub display_path: String,
    pub active: bool,
}

struct TabLocation {
    network: Option<network_neighborhood::NetworkPane>,
    network_return: Option<network_neighborhood::NetworkReturn>,
    archive: Option<archives::ArchivePane>,
    path: PathBuf,
    history: Vec<HistoryEntry>,
    history_index: Option<usize>,
    navigation_history: Option<usize>,
    sort: SortSpec,
    cursor_path: Option<PathBuf>,
    parent_cursor: bool,
    volume_paths: HashMap<PathBuf, PathBuf>,
}

impl TabLocation {
    fn from_saved(
        path: PathBuf,
        archive: Option<ArchiveAddress>,
        network: Option<NetworkAddress>,
        sort: SortSpec,
    ) -> Self {
        let mut location = Self::new(path.clone(), sort);
        location.archive =
            archive.map(|address| archives::ArchivePane::unavailable(address, path.clone()));
        location.network =
            network.map(|address| network_neighborhood::NetworkPane::restored(address, path));
        location
    }
    /// `replaces`: the archive session that this tab lets go of for the navigation
    /// (`Command::ArchiveNavigate`).
    fn command(&self, pane: PaneId, navigation: NavigationId, replaces: Option<u64>) -> Command {
        if let Some(network) = &self.network {
            return Command::NetworkNavigate {
                pane,
                navigation,
                action: NetworkAction::Browse(network.address.clone()),
                sort: self.sort,
            };
        }
        if let Some(a) = &self.archive {
            Command::ArchiveNavigate {
                pane,
                navigation,
                action: ArchiveAction::List(a.location.clone()),
                sort: self.sort,
                replaces,
            }
        } else {
            Command::Navigate {
                pane,
                navigation,
                path: self.path.clone(),
                sort: self.sort,
            }
        }
    }
    fn new(path: PathBuf, sort: SortSpec) -> Self {
        Self {
            archive: None,
            network: None,
            network_return: None,
            parent_cursor: parent_path(&path).is_some(),
            path,
            history: Vec::new(),
            history_index: None,
            navigation_history: None,
            sort,
            cursor_path: None,
            volume_paths: HashMap::new(),
        }
    }

    /// Whether this parked tab holds archive session `session`.
    fn holds_archive_session(&self, session: u64) -> bool {
        self.archive
            .as_ref()
            .is_some_and(|archive| archive.holds_session(&self.history, session))
    }

    fn park(pane: &mut Pane) -> Self {
        let path = pane.display_path().to_owned();
        let cursor_path = pane
            .cursor
            .and_then(|id| pane.entry_by_id(id))
            .map(|entry| entry.path.clone())
            .or_else(|| pane.pending.as_ref().and_then(|p| p.wanted_cursor.clone()));
        let navigation_history = pane
            .pending
            .as_ref()
            .and_then(|request| request.history)
            .or(pane.history_index)
            .filter(|index| pane.history.get(*index).is_some_and(|entry| *entry == path));
        Self {
            archive: pane.archive.take(),
            network: pane.network.take(),
            network_return: pane.network_return.take(),
            path,
            history: mem::take(&mut pane.history),
            history_index: pane.history_index,
            navigation_history,
            sort: pane.sort,
            cursor_path,
            parent_cursor: pane.parent_cursor,
            volume_paths: mem::take(&mut pane.volume_paths),
        }
    }
}

struct Tab {
    id: TabId,
    /// The active tab's state lives in Presenter::panes instead.
    parked: Option<TabLocation>,
}

/// How many closed tabs each panel remembers for Reopen closed tab, the newest last;
/// they are kept for the run only, never saved with the settings.
const MAX_CLOSED_TABS: usize = 128;

/// A closed tab's place and location, kept for Reopen closed tab: what a saved tab
/// keeps (`session`), with its sort and cursor, never its rows, history or sessions.
struct ClosedTab {
    index: usize,
    path: PathBuf,
    archive: Option<ArchiveAddress>,
    network: Option<NetworkAddress>,
    sort: SortSpec,
    cursor_path: Option<PathBuf>,
}

impl ClosedTab {
    fn new(index: usize, location: &TabLocation) -> Self {
        Self {
            index,
            path: location
                .network
                .as_ref()
                .map_or_else(|| location.path.clone(), |network| network.origin.clone()),
            archive: location
                .archive
                .as_ref()
                .map(archives::ArchivePane::saved_address),
            network: location
                .network
                .as_ref()
                .map(|network| network.address.clone()),
            sort: location.sort,
            cursor_path: location.cursor_path.clone(),
        }
    }

    fn location(&self) -> TabLocation {
        let mut location = TabLocation::from_saved(
            self.path.clone(),
            self.archive.clone(),
            self.network.clone(),
            self.sort,
        );
        location.cursor_path = self.cursor_path.clone();
        location
    }
}

struct PaneTabs {
    tabs: Vec<Tab>,
    active: usize,
}

pub(super) struct TabsState {
    panes: [PaneTabs; 2],
    /// Each panel's recently closed tabs, the newest last, for this run only.
    closed: [Vec<ClosedTab>; 2],
    next_id: u64,
    edited: [bool; 2],
    restore: [Option<PaneTabPreferences>; 2],
    capture_initial: bool,
}

impl TabsState {
    pub(super) fn new() -> Self {
        let pane = |id| PaneTabs {
            tabs: vec![Tab {
                id: TabId(id),
                parked: None,
            }],
            active: 0,
        };
        Self {
            panes: [pane(1), pane(2)],
            closed: [Vec::new(), Vec::new()],
            next_id: 3,
            edited: [false; 2],
            restore: [None, None],
            capture_initial: false,
        }
    }

    pub(super) fn retire(&mut self, retired: &mut Vec<DeferredDrop>) {
        for pane in &mut self.panes {
            retired.push(Box::new(mem::take(&mut pane.tabs)));
        }
    }
}

impl Presenter {
    pub fn tabs(&self, pane: PaneId) -> Vec<TabSummary> {
        let tabs = &self.tabs.panes[pane.index()];
        tabs.tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let active = index == tabs.active;
                let path = if active {
                    self.panes[pane.index()].display_path()
                } else {
                    tab.parked
                        .as_ref()
                        .expect("inactive tab owns its location")
                        .path
                        .as_path()
                };
                let native_title = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .to_string();
                let archive = if active {
                    self.panes[pane.index()].archive.as_ref()
                } else {
                    tab.parked.as_ref().and_then(|p| p.archive.as_ref())
                };
                let network = if active {
                    self.panes[pane.index()].network.as_ref()
                } else {
                    tab.parked.as_ref().and_then(|p| p.network.as_ref())
                };
                let title = network
                    .map(|network| network.address.display.clone())
                    .or_else(|| {
                        archive.and_then(|a| a.location.trail.last().map(|(_, name)| name.clone()))
                    })
                    .unwrap_or(native_title);
                let results = self.feed(pane).filter(|_| active);
                let title = if results.is_some() {
                    "Search results".to_owned()
                } else if active {
                    self.panes[pane.index()]
                        .pending_network_text()
                        .map_or(title, str::to_owned)
                } else {
                    title
                };
                let display_path = if let Some(results) = results {
                    results.title(self)
                } else if active {
                    self.panes[pane.index()].display_location_text()
                } else if let Some(network) = network {
                    network.address.display.clone()
                } else if let Some(archive) = archive {
                    archive.location.display_text()
                } else {
                    path.to_string_lossy().into_owned()
                };
                TabSummary {
                    id: tab.id,
                    title,
                    path: path.to_owned(),
                    display_path,
                    active,
                }
            })
            .collect()
    }

    /// Duplicate the displayed location and activate it after enqueue succeeds.
    pub fn new_tab(&mut self, pane: PaneId, send: &dyn Fn(Command) -> bool) -> bool {
        let slot = pane.index();
        if self.tabs.panes[slot].tabs.len() == MAX_TABS_PER_PANE {
            self.desktop.report(
                "Tab limit reached",
                "Each panel supports up to 32 tabs.".into(),
            );
            return false;
        }
        let Some(next_id) = self.tabs.next_id.checked_add(1) else {
            return false;
        };
        let p = &self.panes[slot];
        let mut location = TabLocation::new(p.display_path().to_owned(), p.sort);
        location.archive = p.archive.as_ref().map(archives::ArchivePane::location_copy);
        location.network = p.network.clone();
        location.network_return = p.network_return.clone();
        let Some(navigation) = p.generation.checked_add(1).map(NavigationId) else {
            return false;
        };
        if !send(location.command(pane, navigation, None)) {
            self.panes[slot].set_error("Navigation queue is busy. Try again.", &mut self.retired);
            return false;
        }
        let target = self.tabs.panes[slot].tabs.len();
        self.tabs.panes[slot].tabs.push(Tab {
            id: TabId(self.tabs.next_id),
            parked: None,
        });
        self.tabs.next_id = next_id;
        self.activate_tab(pane, target, location, navigation, send);
        self.tab_session_changed(pane, send);
        true
    }

    /// Requery a parked location using a generation newer than every tab in this pane.
    pub fn select_tab(&mut self, pane: PaneId, id: TabId, send: &dyn Fn(Command) -> bool) -> bool {
        if !self.select_tab_impl(pane, id, send) {
            return false;
        }
        self.tab_session_changed(pane, send);
        true
    }

    fn select_tab_impl(&mut self, pane: PaneId, id: TabId, send: &dyn Fn(Command) -> bool) -> bool {
        let slot = pane.index();
        let tabs = &self.tabs.panes[slot];
        let Some(target) = tabs.tabs.iter().position(|tab| tab.id == id) else {
            return false;
        };
        if target == tabs.active {
            return false;
        }
        let location = tabs.tabs[target]
            .parked
            .as_ref()
            .expect("inactive tab owns its location");
        let Some(navigation) = self.panes[slot].generation.checked_add(1).map(NavigationId) else {
            return false;
        };
        if !send(location.command(pane, navigation, None)) {
            self.panes[slot].set_error("Navigation queue is busy. Try again.", &mut self.retired);
            return false;
        }
        let location = self.tabs.panes[slot].tabs[target]
            .parked
            .take()
            .expect("validated inactive tab");
        self.activate_tab(pane, target, location, navigation, send);
        true
    }

    fn activate_tab(
        &mut self,
        pane: PaneId,
        target: usize,
        mut location: TabLocation,
        navigation: NavigationId,
        send: &dyn Fn(Command) -> bool,
    ) {
        let mut outgoing = self.replace_pane_location(pane, &mut location, send);
        outgoing.forget_results(&mut self.retired);
        let tabs = &mut self.tabs.panes[pane.index()];
        tabs.tabs[tabs.active].parked = Some(TabLocation::park(&mut outgoing));
        tabs.active = target;
        self.retired.push(Box::new(outgoing));
        self.navigation_accepted(
            pane,
            navigation,
            location.path,
            location.navigation_history,
            send,
        );
        self.panes[pane.index()].network_request = self.panes[pane.index()].network.is_some();
        self.panes[pane.index()].network_pending = self.panes[pane.index()]
            .network
            .as_ref()
            .map(|network| NetworkAction::Browse(network.address.clone()));
        let p = &mut self.panes[pane.index()];
        p.archive_request = p.archive.is_some();
        // A restored tab inside archives that need a password opens the rest here.
        p.archive_resume = p
            .archive
            .as_ref()
            .filter(|archive| archive.location.mount.is_none())
            .map(|archive| history::ArchiveResume::new(archive.location.address.clone()));
        if let Some(request) = &mut self.panes[pane.index()].pending {
            request.wanted_cursor = location.cursor_path;
        }
    }

    /// Reopen a durable archive address in this tab, without reviving old rows
    /// or interpreting its display string as a native filesystem path.
    pub(super) fn open_archive_address(
        &mut self,
        pane: PaneId,
        address: ArchiveAddress,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        if address.validate().is_err() {
            return false;
        }
        let Some(parent) = address.container.parent().map(Path::to_owned) else {
            return false;
        };
        let current = &self.panes[pane.index()];
        let Some(navigation) = current.generation.checked_add(1).map(NavigationId) else {
            return false;
        };
        let mut location = TabLocation::from_saved(parent, Some(address), None, current.sort);
        // The outgoing location of this tab goes with this navigation.
        let replaces = self.replaceable_session(pane);
        if !send(location.command(pane, navigation, replaces)) {
            self.panes[pane.index()]
                .set_error("Archive navigation queue is busy", &mut self.retired);
            return false;
        }
        self.replacement_sent(pane);
        // The tab keeps its history, without the sessions it let go of: the archive
        // location is recorded once it is listed.
        let p = &mut self.panes[pane.index()];
        location.history = mem::take(&mut p.history);
        location.history_index = p.history_index;
        history::release_sessions(&mut location.history, &mut self.retired);
        let outgoing = self.replace_pane_location(pane, &mut location, send);
        self.retired.push(Box::new(outgoing));
        self.navigation_accepted(pane, navigation, location.path, None, send);
        let p = &mut self.panes[pane.index()];
        p.archive_request = true;
        // A saved location inside archives that need a password opens the rest here.
        p.archive_resume = p
            .archive
            .as_ref()
            .map(|archive| history::ArchiveResume::new(archive.location.address.clone()));
        self.tab_session_changed(pane, send);
        drag_drop::invalidate(&self.drag_drop.targets);
        true
    }

    /// Reopen a discovery address without activation or caption-to-path conversion.
    /// Missing providers retain this typed unavailable location, as restored tabs do.
    pub(super) fn open_network_address(
        &mut self,
        pane: PaneId,
        origin: PathBuf,
        address: NetworkAddress,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        if address.validate().is_err()
            || !origin.is_absolute()
            || origin.as_os_str().as_encoded_bytes().contains(&0)
        {
            return false;
        }
        let current = &self.panes[pane.index()];
        let Some(navigation) = current.generation.checked_add(1).map(NavigationId) else {
            return false;
        };
        let mut location =
            TabLocation::from_saved(origin, None, Some(address.clone()), current.sort);
        if !send(location.command(pane, navigation, None)) {
            self.panes[pane.index()].set_error(
                "The network location is still opening. Try again.",
                &mut self.retired,
            );
            return false;
        }
        let outgoing = self.replace_pane_location(pane, &mut location, send);
        self.retired.push(Box::new(outgoing));
        self.navigation_accepted(pane, navigation, location.path, None, send);
        self.panes[pane.index()].network_request = true;
        self.panes[pane.index()].network_pending = Some(NetworkAction::Browse(address));
        self.tab_session_changed(pane, send);
        drag_drop::invalidate(&self.drag_drop.targets);
        true
    }

    fn replace_pane_location(
        &mut self,
        pane: PaneId,
        location: &mut TabLocation,
        send: &dyn Fn(Command) -> bool,
    ) -> Pane {
        let slot = pane.index();
        let mut incoming = Pane::new(location.path.clone());
        incoming.archive = location.archive.take();
        incoming.network = location.network.take();
        incoming.network_return = location.network_return.take();
        incoming.history = mem::take(&mut location.history);
        incoming.history_index = location.history_index;
        incoming.sort = location.sort;
        incoming.committed_sort = location.sort;
        incoming.parent_cursor = location.parent_cursor;
        incoming.volume_paths = mem::take(&mut location.volume_paths);
        incoming.generation = self.panes[slot].generation;
        incoming.size_scan_generation = self.panes[slot].size_scan_generation;
        incoming.selection_sizes = mem::take(&mut self.panes[slot].selection_sizes);
        let mut outgoing = mem::replace(&mut self.panes[slot], incoming);
        if let Some(scan) = outgoing.size_scan.take() {
            send(Command::CancelFolderSizes { pane, scan });
        }
        if let Some(archive) = outgoing.archive.as_mut() {
            for scan in archive.sizes.take_scans(&mut self.retired) {
                send(Command::ArchiveSizes(ArchiveSizeCommand::Cancel {
                    pane,
                    scan,
                }));
            }
        }
        outgoing
    }

    /// The shown tab of `pane`.
    pub(super) fn active_tab(&self, pane: PaneId) -> TabId {
        let tabs = &self.tabs.panes[pane.index()];
        tabs.tabs[tabs.active].id
    }

    /// How many tabs `pane` has.
    pub(super) fn tab_count(&self, pane: PaneId) -> usize {
        self.tabs.panes[pane.index()].tabs.len()
    }

    /// The tabs that hold archive session `session`, shown ones included: their panel,
    /// their number counted from 1 and their identity.
    pub(super) fn archive_tabs(&self, session: u64) -> Vec<(PaneId, usize, TabId)> {
        let mut found = Vec::new();
        for pane in [PaneId::Left, PaneId::Right] {
            let tabs = &self.tabs.panes[pane.index()];
            for (index, tab) in tabs.tabs.iter().enumerate() {
                let holds = if index == tabs.active {
                    self.panes[pane.index()].holds_archive_session(session)
                } else {
                    tab.parked
                        .as_ref()
                        .is_some_and(|location| location.holds_archive_session(session))
                };
                if holds {
                    found.push((pane, index + 1, tab.id));
                }
            }
        }
        found
    }

    /// A tab in the background leaves its archive for the folder that contains
    /// `container`, with the cursor on the archive file once the tab is shown.
    pub(super) fn leave_parked_archive(&mut self, pane: PaneId, tab: TabId, container: &Path) {
        let Some(folder) = container.parent() else {
            return;
        };
        let Some(location) = self.tabs.panes[pane.index()]
            .tabs
            .iter_mut()
            .find(|candidate| candidate.id == tab)
            .and_then(|candidate| candidate.parked.as_mut())
        else {
            return;
        };
        self.retired.push(Box::new(location.archive.take()));
        history::release_sessions(&mut location.history, &mut self.retired);
        location.path = folder.to_owned();
        location.cursor_path = Some(container.to_owned());
        location.parent_cursor = false;
        location.navigation_history = None;
    }

    /// Whether a tab in the background holds archive session `session`.
    pub(super) fn parked_tabs_hold(&self, session: u64) -> bool {
        self.tabs.panes.iter().any(|tabs| {
            tabs.tabs.iter().any(|tab| {
                tab.parked
                    .as_ref()
                    .is_some_and(|location| location.holds_archive_session(session))
            })
        })
    }

    /// Close an inactive tab immediately; an active close commits only when its
    /// replacement navigation was accepted. The final tab always remains open.
    pub fn close_tab(&mut self, pane: PaneId, id: TabId, send: &dyn Fn(Command) -> bool) -> bool {
        let slot = pane.index();
        let tabs = &self.tabs.panes[slot];
        if tabs.tabs.len() == 1 {
            return false;
        }
        let Some(target) = tabs.tabs.iter().position(|tab| tab.id == id) else {
            return false;
        };
        if target == tabs.active {
            let replacement = if target == 0 { 1 } else { target - 1 };
            let replacement_id = tabs.tabs[replacement].id;
            if !self.select_tab_impl(pane, replacement_id, send) {
                return false;
            }
        }
        let tabs = &mut self.tabs.panes[slot];
        let removed = tabs.tabs.remove(target);
        if tabs.active > target {
            tabs.active -= 1;
        }
        // An active tab was parked by the switch to its neighbor above.
        if let Some(location) = &removed.parked {
            let closed = &mut self.tabs.closed[slot];
            if closed.len() == MAX_CLOSED_TABS {
                closed.remove(0);
            }
            closed.push(ClosedTab::new(target, location));
        }
        self.retired.push(Box::new(removed));
        self.tab_session_changed(pane, send);
        true
    }

    /// Reopen the tab most recently closed in this panel, at its former place (or last,
    /// when fewer tabs are left) and shown, at its location, sort and cursor. Nothing
    /// happens when no tab was closed in this panel since the start.
    pub fn reopen_closed_tab(&mut self, pane: PaneId, send: &dyn Fn(Command) -> bool) -> bool {
        let slot = pane.index();
        let Some(closed) = self.tabs.closed[slot].last() else {
            return false;
        };
        if self.tabs.panes[slot].tabs.len() == MAX_TABS_PER_PANE {
            self.desktop.report(
                "Tab limit reached",
                "Each panel supports up to 32 tabs.".into(),
            );
            return false;
        }
        let Some(next_id) = self.tabs.next_id.checked_add(1) else {
            return false;
        };
        let Some(navigation) = self.panes[slot].generation.checked_add(1).map(NavigationId) else {
            return false;
        };
        let location = closed.location();
        if !send(location.command(pane, navigation, None)) {
            self.panes[slot].set_error("Navigation queue is busy. Try again.", &mut self.retired);
            return false;
        }
        let closed = self.tabs.closed[slot].pop().expect("checked closed tab");
        let tabs = &mut self.tabs.panes[slot];
        let target = closed.index.min(tabs.tabs.len());
        tabs.tabs.insert(
            target,
            Tab {
                id: TabId(self.tabs.next_id),
                parked: None,
            },
        );
        if tabs.active >= target {
            tabs.active += 1;
        }
        self.tabs.next_id = next_id;
        self.activate_tab(pane, target, location, navigation, send);
        self.tab_session_changed(pane, send);
        true
    }

    /// The locations of `pane`'s remembered closed tabs, the oldest first.
    #[cfg(test)]
    pub(super) fn closed_tabs(&self, pane: PaneId) -> Vec<PathBuf> {
        self.tabs.closed[pane.index()]
            .iter()
            .map(|closed| closed.path.clone())
            .collect()
    }

    pub fn close_active_tab(&mut self, pane: PaneId, send: &dyn Fn(Command) -> bool) -> bool {
        let tabs = &self.tabs.panes[pane.index()];
        self.close_tab(pane, tabs.tabs[tabs.active].id, send)
    }

    pub fn cycle_tab(
        &mut self,
        pane: PaneId,
        delta: isize,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let tabs = &self.tabs.panes[pane.index()];
        let target = (tabs.active as isize + delta.rem_euclid(tabs.tabs.len() as isize))
            .rem_euclid(tabs.tabs.len() as isize) as usize;
        self.select_tab(pane, tabs.tabs[target].id, send)
    }
}
