//! Visible identities and bounded Slint image handles. No source access or decoding occurs here.
use crate::{
    Presenter, ThumbnailContent,
    presenter::{Pane, find::feed::FeedPane},
};
#[cfg(test)]
use midnight_core::PanelViewMode;
use midnight_core::{Entry, EntryKind, PaneId, StorageKind};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
#[cfg(test)]
use std::path::PathBuf;
use std::{collections::HashMap, time::Duration};
#[path = "thumbnail_availability.rs"]
mod availability;
#[path = "thumbnail_image_cache.rs"]
mod cache;
#[path = "file_icons.rs"]
mod file_icons;
use availability::PanelPreviews;

/// Targets per thumbnail request; the thumbnail host refuses larger views.
pub(crate) const MAX_THUMBNAIL_TARGETS: usize = midnight_core::MAX_THUMBNAIL_VIEW_TARGETS;

/// How long a selected or hovered video tile shows each frame of its cycle.
pub const THUMBNAIL_CYCLE_STEP: Duration = Duration::from_millis(800);
/// Steps a frame stays beyond its own while the next one is still on its way.
const CYCLE_HOLD_STEPS: u32 = 2;
const CYCLE_FRAMES: usize = 6;

/// An animated tile's place in its cycle: the frame shown, and since when.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cycle {
    frame: usize,
    since: Duration,
}

/// Split the request budget between the panes' visible candidates. Each pane is
/// guaranteed half; a pane that needs less leaves the rest to the other, so a
/// single large thumbnail grid can use the whole budget.
fn split_quota(budget: usize, wanted: [usize; 2]) -> [usize; 2] {
    let fair = budget / 2;
    let left = wanted[0].min(fair.max(budget.saturating_sub(wanted[1])));
    [left, wanted[1].min(budget - left)]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThumbnailTarget {
    pub identity: String,
    pub content: ThumbnailContent,
    pub selected: bool,
    pub hovered: bool,
    pub confirmed_ssd: bool,
    /// Desired panel edge in logical pixels: a preview's longest side in its tile, a
    /// program's icon the thumbnail size; command artwork uses its fixed physical edge.
    pub edge: u32,
}
#[derive(Default)]
pub(crate) struct ThumbnailState {
    visible: Vec<ThumbnailTarget>,
    images: HashMap<String, Vec<Option<Image>>>,
    coverage: HashMap<String, [u32; CYCLE_FRAMES]>,
    archive_network_policy: HashMap<String, bool>,
    /// Last use per identity and the same ticks in order: eviction walks the
    /// oldest entries instead of sorting every retained key per upload.
    used: HashMap<String, u64>,
    order: std::collections::BTreeMap<u64, String>,
    bytes: usize,
    tick: u64,
    /// The place of each selected or hovered visible tile in its cycle.
    cycles: HashMap<String, Cycle>,
    file_icons: file_icons::State,
    /// The preview service's latest notice (`report_thumbnail_error`).
    notice: Option<String>,
    /// Each pane's longest preview side in its tiles, in logical pixels
    /// (`tile_preview_edges`); 0 until known, which requests the thumbnail size.
    preview_edges: [u32; 2],
}
/// Whether `entry`'s thumbnail is a preview of its content, which a tile fits to its
/// preview box, rather than a program's own icon (`ThumbnailContent::FileIcon`).
pub(crate) fn is_preview(entry: &Entry) -> bool {
    entry.virtual_node.is_some()
        || !file_icons::carries_own_artwork(
            entry.native_path().and_then(std::path::Path::extension),
        )
}
pub(crate) fn identity(pane: &Pane, entry: &Entry, side: PaneId) -> String {
    if pane.tree_view().is_some() {
        format!("{}:{}", side.index(), pane.row_identity(entry))
    } else {
        // Pixels belong to the displayed listing, which stays in place while a
        // refresh is pending, and to the file's length and modification time:
        // a background re-read that keeps the rows (`row_continuity`) keeps the
        // pixels of unchanged files. Input identities still include the
        // pending intent. Listings carry no change stamp (such as an inode
        // change time), so a rewrite that keeps the length and modification
        // time (`cp -p`, `rsync -t`, a 2 s FAT timestamp) keeps its old pixels
        // until the folder is opened or refreshed explicitly.
        let modified = entry
            .metadata
            .modified
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |time| time.as_nanos());
        format!(
            "{}:{}:entry:{}:{}:{modified}",
            side.index(),
            pane.row_displayed_generation().0,
            entry.id.0,
            entry.metadata.size.unwrap_or(u64::MAX),
        )
    }
}

/// A viewport indexes either the panel's folder (with a possible parent row)
/// or its flat results folder. The same source resolves targets and repaints.
#[derive(Clone, Copy)]
pub(crate) enum PreviewRows<'a> {
    Folder(&'a Pane),
    Results(&'a FeedPane, bool),
}

impl<'a> PreviewRows<'a> {
    pub(crate) fn entry(self, row: usize) -> Option<&'a Entry> {
        match self {
            Self::Folder(pane) => pane.display_entry(row.checked_sub(pane.parent_offset())?),
            Self::Results(feed, _) => feed.entries.get(row),
        }
    }

    pub(crate) fn key(self, side: PaneId, entry: &Entry) -> String {
        match self {
            Self::Folder(pane) => identity(pane, entry, side),
            // Sorting keeps the entry ID. A new search or refresh retires the
            // serial, and a policy change must retire the previous pixels.
            Self::Results(feed, network) => format!(
                "{}:results:{}:{}:{network}",
                side.index(),
                feed.rows_serial,
                entry.id.0
            ),
        }
    }
}

impl Presenter {
    pub(crate) fn preview_rows(&self, side: PaneId) -> PreviewRows<'_> {
        match self.feed(side) {
            Some(feed) => PreviewRows::Results(feed, self.preferences.values.thumbnails_network),
            None => PreviewRows::Folder(&self.panes[side.index()]),
        }
    }

    fn panel_thumbnails_allowed(&self, side: PaneId) -> bool {
        self.panel_previews(side) == PanelPreviews::Allowed
    }
    pub fn clear_thumbnail_images(&mut self) {
        self.thumbnails.clear();
        self.thumbnails.forget_file_icons();
        self.thumbnails.notice = None;
        self.command_toolbar.native.borrow_mut().invalidate();
        self.command_toolbar
            .image_revision
            .set(self.command_toolbar.image_revision.get().wrapping_add(1));
    }
    /// Records each pane's longest preview side, read from the window
    /// ([`crate::tile_preview_edges`]) before [`Self::thumbnail_targets`].
    pub fn set_tile_preview_edges(&mut self, edges: [u32; 2]) {
        self.thumbnails.preview_edges = edges;
    }
    pub fn thumbnail_targets(
        &mut self,
        ranges: [(usize, usize); 2],
        hovered: [&str; 2],
    ) -> Vec<ThumbnailTarget> {
        self.thumbnail_targets_with_conflict(ranges, hovered, "")
    }

    /// Include the visible transfer question even when neither panel is in thumbnail view.
    pub fn thumbnail_targets_with_conflict(
        &mut self,
        ranges: [(usize, usize); 2],
        hovered: [&str; 2],
        conflict: &str,
    ) -> Vec<ThumbnailTarget> {
        for side in [PaneId::Left, PaneId::Right] {
            let slot = side.index();
            let range = if self.feed(side).is_some() {
                (0, 0)
            } else {
                ranges[slot]
            };
            self.panes[slot].set_tree_viewport(range);
        }
        // Explicitly configured command artwork uses the same isolated decoder
        // and disk cache, independently of the panel-thumbnail display option.
        let mut targets = self.command_icon_targets();
        self.add_conflict_targets(conflict, &mut targets);
        let mut candidates: [Vec<ThumbnailTarget>; 2] = Default::default();
        for side in [PaneId::Left, PaneId::Right] {
            let slot = side.index();
            // Classification can arrive after the listing: a pending one must not start a
            // read before a delayed network answer when network previews are disabled.
            // A local disk of unknown media (`StorageKind::Local`) is final and local.
            if !self.panel_thumbnails_allowed(side) {
                continue;
            }
            let rows = self.preview_rows(side);
            let archive_address = match rows {
                PreviewRows::Folder(pane) => pane
                    .thumbnail_archive_location()
                    .map(|location| std::sync::Arc::new(location.address.clone())),
                PreviewRows::Results(..) => None,
            };
            let (first, end) = ranges[slot];
            let icon_edge = u32::from(self.preferences.values.thumbnail_size);
            // A stale smaller edge, while a larger thumbnail size reaches the window,
            // never asks for less than the icons' square.
            let preview_edge = icon_edge.max(self.thumbnails.preview_edges[slot]);
            // Viewport ranges are bounded by visible cells; the request budget is
            // applied below, after both panes' actual candidates are known.
            let targets = &mut candidates[slot];
            for row in first..end {
                let Some(entry) = rows.entry(row) else {
                    continue;
                };
                if entry.kind != EntryKind::File {
                    continue;
                }
                let (content, selected, row_identity, confirmed_ssd) = match rows {
                    PreviewRows::Folder(pane) => {
                        let Some(content) = thumbnail_content(
                            pane,
                            entry,
                            self.preferences.values.thumbnails_network,
                            archive_address.as_ref(),
                        ) else {
                            continue;
                        };
                        let ssd = matches!(content, ThumbnailContent::Native(_))
                            && pane.visible_storage_kind() == StorageKind::LocalSsd;
                        (
                            content,
                            pane.selection_visible(entry),
                            pane.row_identity(entry),
                            ssd,
                        )
                    }
                    PreviewRows::Results(feed, network) => {
                        let Some(content) = result_content(entry, network) else {
                            continue;
                        };
                        (content, feed.selected[row], feed.row_identity(entry), false)
                    }
                };
                let edge = if matches!(content, ThumbnailContent::FileIcon(_)) {
                    icon_edge
                } else {
                    preview_edge
                };
                targets.push(ThumbnailTarget {
                    hovered: row_identity == hovered[slot],
                    identity: rows.key(side, entry),
                    confirmed_ssd,
                    content,
                    selected,
                    edge,
                });
            }
        }
        let budget = MAX_THUMBNAIL_TARGETS.saturating_sub(targets.len());
        let quotas = split_quota(budget, [candidates[0].len(), candidates[1].len()]);
        for (pane, quota) in candidates.into_iter().zip(quotas) {
            // Rows arrive in viewport order: the top of each grid comes first.
            targets.extend(pane.into_iter().take(quota));
        }
        for target in &targets {
            if let ThumbnailContent::Archive {
                network_allowed, ..
            } = &target.content
                && self
                    .thumbnails
                    .archive_network_policy
                    .get(&target.identity)
                    .is_some_and(|old| old != network_allowed)
            {
                self.thumbnails.remove(&target.identity);
            }
            if self.thumbnails.images.contains_key(&target.identity) {
                self.thumbnails.touch(&target.identity);
            }
        }
        self.thumbnails.visible = targets.clone();
        self.thumbnails.trim();
        targets
    }

    fn conflict_image_key(&self, token: &str, source: bool) -> String {
        // A permission change must retire both the capture token and its retained pixels.
        format!(
            "conflict:{token}:{source}:{}",
            self.preferences.values.thumbnails_network
        )
    }

    fn add_conflict_targets(&self, token: &str, targets: &mut Vec<ThumbnailTarget>) {
        if !self.preferences.values.thumbnails_enabled {
            return;
        }
        let Some(conflict) = self.current_file_conflict(token) else {
            return;
        };
        for (source, item) in [(true, &conflict.source), (false, &conflict.target)] {
            // An archive member's basename is never a native file to open.
            if item.kind != EntryKind::File
                || !item.path.is_absolute()
                || file_icons::carries_own_artwork(item.path.extension())
            {
                continue;
            }
            targets.push(ThumbnailTarget {
                identity: self.conflict_image_key(token, source),
                content: if self.preferences.values.thumbnails_network {
                    ThumbnailContent::Native(item.path.clone())
                } else {
                    ThumbnailContent::LocalOnly(item.path.clone())
                },
                selected: false,
                hovered: false,
                confirmed_ssd: false,
                // The card fits this same frame into 64px. Hover needs the full preview.
                edge: 256,
            });
        }
    }

    pub(crate) fn conflict_preview(&self, token: &str, source: bool) -> Image {
        if !self.preferences.values.thumbnails_enabled {
            return Image::default();
        }
        self.thumbnails
            .images
            .get(&self.conflict_image_key(token, source))
            .and_then(|frames| frames.first())
            .and_then(Clone::clone)
            .unwrap_or_default()
    }
    /// Test helper: a 96-pixel request. The thumbnail host uses
    /// [`Self::receive_thumbnail_at_resolution`].
    #[cfg(test)]
    pub(crate) fn receive_thumbnail(
        &mut self,
        identity: &str,
        frame: u8,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> bool {
        if width > 96 || height > 96 {
            return false;
        }
        self.receive_thumbnail_at_resolution(identity, frame, width, height, 96, rgba)
    }
    /// Retained request coverage acknowledges uploads and unchanged tiny-source pixels.
    /// Budget refusals leave the previous coverage intact, so the host can retry later.
    pub fn thumbnail_coverage(&self, identity: &str, frame: u8) -> u32 {
        self.thumbnails
            .coverage
            .get(identity)
            .and_then(|edges| edges.get(usize::from(frame)))
            .copied()
            .unwrap_or(0)
    }
    /// Present a completed requested resolution without discarding a resident fallback.
    /// Coverage records the request edge even when the source itself is smaller.
    pub fn receive_thumbnail_at_resolution(
        &mut self,
        identity: &str,
        frame: u8,
        width: u32,
        height: u32,
        edge: u32,
        rgba: &[u8],
    ) -> bool {
        if usize::from(frame) >= CYCLE_FRAMES
            || width == 0
            || height == 0
            || edge == 0
            || edge > midnight_thumbnail_api::MAX_EDGE
            || width > edge
            || height > edge
            || rgba.len() != width as usize * height as usize * 4
            || !self
                .thumbnails
                .visible
                .iter()
                .any(|target| target.identity == identity)
        {
            return false;
        }
        let archive_policy = self
            .thumbnails
            .visible
            .iter()
            .find(|target| target.identity == identity)
            .and_then(|target| match &target.content {
                ThumbnailContent::Archive {
                    network_allowed, ..
                } => Some(*network_allowed),
                _ => None,
            });
        if archive_policy.is_some_and(|policy| {
            !self.preferences.values.thumbnails_archives
                || policy != self.preferences.values.thumbnails_network
        }) {
            return false;
        }
        let coverage = self.thumbnail_coverage(identity, frame);
        if edge <= coverage {
            return false;
        }
        let previous = self
            .thumbnails
            .images
            .get(identity)
            .and_then(|frames| frames[usize::from(frame)].as_ref())
            .map(Image::size);
        if previous.is_some_and(|size| {
            width < size.width
                || height < size.height
                || (width == size.width && height == size.height)
        }) {
            // A tiny source can satisfy a larger request without producing more pixels.
            self.thumbnails
                .coverage
                .entry(identity.to_owned())
                .or_insert([0; CYCLE_FRAMES])[usize::from(frame)] = edge;
            return false;
        }
        let previous_bytes =
            previous.map_or(0, |size| size.width as usize * size.height as usize * 4);
        if !self
            .thumbnails
            .reserve(identity, previous_bytes, rgba.len())
        {
            return false;
        }
        let frames = self
            .thumbnails
            .images
            .entry(identity.to_owned())
            .or_insert_with(|| vec![None; CYCLE_FRAMES]);
        frames[usize::from(frame)] = Some(Image::from_rgba8(
            SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(rgba, width, height),
        ));
        self.thumbnails.bytes -= previous_bytes;
        self.thumbnails
            .coverage
            .entry(identity.to_owned())
            .or_insert([0; CYCLE_FRAMES])[usize::from(frame)] = edge;
        if let Some(policy) = archive_policy {
            self.thumbnails
                .archive_network_policy
                .insert(identity.to_owned(), policy);
        }
        self.thumbnails.uploaded(identity, rgba.len());
        if identity.starts_with("command-icon:") {
            self.command_toolbar
                .image_revision
                .set(self.command_toolbar.image_revision.get().wrapping_add(1));
        }
        true
    }
    pub(crate) fn custom_command_icon(&self, revision: &str, id: &str) -> Option<Image> {
        if revision.parse::<u64>().ok() != Some(self.command_toolbar.revision.get()) {
            return None;
        }
        self.thumbnails
            .images
            .get(&crate::user_command_presentation::command_icon_identity(
                revision, id,
            ))?
            .first()?
            .clone()
    }
    /// Step every selected or hovered tile's cycle at `now`, a monotonic time, and
    /// return the tiles whose shown frame changed. Each tile starts at its first frame
    /// and moves to the next frame in order once it has shown one for
    /// [`THUMBNAIL_CYCLE_STEP`], however often this runs. A frame still on its way, or
    /// still at a smaller request bucket than the first, holds the current one for up
    /// to [`CYCLE_HOLD_STEPS`] more steps; then the cycle goes on with the next frame
    /// that is there, or starts over.
    pub fn advance_thumbnail_animation(&mut self, now: Duration) -> Vec<String> {
        let state = &mut self.thumbnails;
        let active: Vec<&ThumbnailTarget> = state
            .visible
            .iter()
            .filter(|target| target.selected || target.hovered)
            .collect();
        let kept: std::collections::HashSet<&str> = active
            .iter()
            .map(|target| target.identity.as_str())
            .collect();
        state
            .cycles
            .retain(|identity, _| kept.contains(identity.as_str()));
        let mut changed = Vec::new();
        for target in active {
            let Some(cycle) = state.cycles.get(&target.identity).copied() else {
                state.cycles.insert(
                    target.identity.clone(),
                    Cycle {
                        frame: 0,
                        since: now,
                    },
                );
                continue;
            };
            let waited = now.saturating_sub(cycle.since);
            if waited < THUMBNAIL_CYCLE_STEP {
                continue;
            }
            let ready = |frame: usize| state.cycle_frame_ready(&target.identity, frame);
            let next = cycle.frame + 1;
            let frame = if next < CYCLE_FRAMES && ready(next) {
                next
            } else if next < CYCLE_FRAMES && waited < THUMBNAIL_CYCLE_STEP * (1 + CYCLE_HOLD_STEPS)
            {
                continue;
            } else {
                (next..CYCLE_FRAMES)
                    .find(|frame| ready(*frame))
                    .unwrap_or(0)
            };
            state
                .cycles
                .insert(target.identity.clone(), Cycle { frame, since: now });
            if frame != cycle.frame {
                changed.push(target.identity.clone());
            }
        }
        changed
    }
    /// Selected or hovered tiles with more than one frame: their cycles need passes.
    pub fn animated_thumbnail_identities(&self) -> Vec<String> {
        self.thumbnails
            .visible
            .iter()
            .filter(|target| {
                (target.selected || target.hovered)
                    && self
                        .thumbnails
                        .images
                        .get(&target.identity)
                        .is_some_and(|frames| frames.iter().flatten().count() > 1)
            })
            .map(|target| target.identity.clone())
            .collect()
    }
    pub(crate) fn thumbnail_image(&self, side: PaneId, entry: &Entry) -> Option<Image> {
        if entry.kind != EntryKind::File || !self.panel_thumbnails_allowed(side) {
            return None;
        }
        let key = self.preview_rows(side).key(side, entry);
        if entry.virtual_node.is_some()
            && self.thumbnails.archive_network_policy.get(&key)
                != Some(&self.preferences.values.thumbnails_network)
        {
            return None;
        }
        let target = self
            .thumbnails
            .visible
            .iter()
            .find(|target| target.identity == key);
        let frames = self.thumbnails.images.get(&key)?;
        if target.is_some_and(|target| target.hovered || target.selected)
            && let Some(cycle) = self.thumbnails.cycles.get(&key)
            && self.thumbnails.cycle_frame_ready(&key, cycle.frame)
        {
            return frames[cycle.frame].clone();
        }
        frames.first()?.clone()
    }
}

impl ThumbnailState {
    /// Whether `frame` of `identity` can be shown in its cycle: present, and decoded for
    /// at least the request bucket of the first frame, so that a cycle never shows a
    /// smaller, enlarged frame beside a sharp first one.
    fn cycle_frame_ready(&self, identity: &str, frame: usize) -> bool {
        let present = self
            .images
            .get(identity)
            .is_some_and(|frames| frames.get(frame).is_some_and(Option::is_some));
        let coverage = self.coverage.get(identity).copied().unwrap_or_default();
        present && (frame == 0 || coverage[frame] >= coverage[0])
    }
}

/// Results have no common storage classification. The worker checks the parent
/// of each LocalOnly capture. FileIcon has no such check, so a program keeps its
/// generic icon unless network reads are allowed.
fn result_content(entry: &Entry, network_allowed: bool) -> Option<ThumbnailContent> {
    let path = entry.native_path()?.to_owned();
    if !path.is_absolute() {
        return None;
    }
    if file_icons::carries_own_artwork(path.extension()) {
        network_allowed.then_some(ThumbnailContent::FileIcon(path))
    } else if network_allowed {
        Some(ThumbnailContent::Native(path))
    } else {
        Some(ThumbnailContent::LocalOnly(path))
    }
}

fn thumbnail_content(
    pane: &Pane,
    entry: &Entry,
    network_allowed: bool,
    archive_address: Option<&std::sync::Arc<midnight_core::ArchiveAddress>>,
) -> Option<ThumbnailContent> {
    if let Some(location) = pane.thumbnail_archive_location() {
        let mount = location.mount.as_ref()?;
        let node = entry.virtual_node.as_deref()?;
        if !node.readable
            || node.kind != EntryKind::File
            || node.size.is_none()
            || node.id.entry < 2
            || node.id.mount == 0
            || node.id.mount != location.mount_id()?
            || node.parent != location.directory
        {
            return None;
        }
        Some(ThumbnailContent::Archive {
            mount: mount.clone(),
            node: node.clone(),
            address: archive_address?.clone(),
            network_allowed,
        })
    } else {
        let path = entry.native_path()?.to_owned();
        // A program's own icon stands in for a preview: no thumbnailer reads programs.
        Some(if file_icons::carries_own_artwork(path.extension()) {
            ThumbnailContent::FileIcon(path)
        } else {
            ThumbnailContent::Native(path)
        })
    }
}

#[cfg(test)]
#[path = "thumbnail_retention_tests.rs"]
mod retention_tests;
#[cfg(test)]
mod tests {
    use super::*;
    fn presenter() -> Presenter {
        let mut presenter = Presenter::new(PathBuf::new(), PathBuf::new());
        presenter.preferences.values.panel_view_modes = [PanelViewMode::Thumbnails; 2];
        // These synthetic visible rows have no native storage classification.
        // Their admission is simulated directly below; permit unknown storage
        // explicitly instead of bypassing the real cached-image policy.
        presenter.preferences.values.thumbnails_network = true;
        presenter
    }

    #[test]
    fn conflict_previews_follow_permissions_and_never_resolve_archive_basenames() {
        use midnight_core::{CopyConflict, EntryMetadata, MutationItem, OperationId};
        let mut p = presenter();
        let file = |path| MutationItem {
            path,
            kind: EntryKind::File,
            metadata: EntryMetadata::default(),
        };
        let destination = std::env::temp_dir().join("photo.png");
        p.copies.conflicts.push(std::sync::Arc::new(CopyConflict {
            id: OperationId(4),
            version: 3,
            source: file("photo.png".into()),
            target: file(destination.clone()),
            destination: destination.clone(),
            can_replace: true,
            can_merge: false,
        }));
        let targets = |p: &mut Presenter, token: &str| {
            p.thumbnail_targets_with_conflict([(0, 0); 2], ["", ""], token)
        };
        assert!(targets(&mut p, "copy:4:2").is_empty());
        let token = "copy:4:3";
        let rows = targets(&mut p, token);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].content,
            ThumbnailContent::Native(destination.clone())
        );
        p.preferences.values.thumbnails_network = false;
        let local = targets(&mut p, token);
        assert_ne!(local[0].identity, rows[0].identity);
        assert_eq!(local[0].content, ThumbnailContent::LocalOnly(destination));
        p.preferences.values.thumbnails_enabled = false;
        assert!(targets(&mut p, token).is_empty());
        p.preferences.values.thumbnails_enabled = true;
        p.defer_copy_decision(token);
        assert!(targets(&mut p, token).is_empty());
    }
    fn target(key: String, selected: bool) -> ThumbnailTarget {
        ThumbnailTarget {
            identity: key,
            content: ThumbnailContent::Native(PathBuf::from("sample.avi")),
            selected,
            hovered: false,
            confirmed_ssd: false,
            edge: 72,
        }
    }
    #[test]
    fn request_budget_is_shared_only_by_panes_with_candidates() {
        assert_eq!(split_quota(256, [187, 0]), [187, 0]);
        assert_eq!(split_quota(256, [0, 187]), [0, 187]);
        assert_eq!(split_quota(256, [187, 187]), [128, 128]);
        assert_eq!(split_quota(256, [50, 300]), [50, 206]);
        assert_eq!(split_quota(256, [300, 50]), [206, 50]);
        assert_eq!(split_quota(255, [300, 300]), [127, 128]);
        assert_eq!(split_quota(0, [10, 10]), [0, 0]);
    }
    #[test]
    fn one_large_thumbnail_grid_uses_the_whole_request_budget() {
        let root = std::env::current_dir().unwrap();
        let mut p = Presenter::new(root.clone(), root.clone());
        p.preferences.values.thumbnails_network = true;
        p.preferences.values.panel_view_modes =
            [PanelViewMode::Thumbnails, PanelViewMode::Detailed];
        let entries: std::sync::Arc<[Entry]> = (0..300)
            .map(|id| {
                Entry::new(
                    midnight_core::EntryId(id),
                    root.join(format!("{id}.png")),
                    EntryKind::File,
                )
            })
            .collect();
        p.panes[0].index =
            std::sync::Arc::new(midnight_core::DirectoryIndex::from_entries(&entries));
        p.panes[0].entries = entries;
        let offset = p.panes[0].parent_offset();
        let targets = p.thumbnail_targets([(offset, offset + 200), (0, 40)], ["", ""]);
        assert_eq!(
            targets.len(),
            200,
            "a Detailed right pane must not reserve half of the request"
        );
        let targets = p.thumbnail_targets([(offset, offset + 300), (0, 40)], ["", ""]);
        assert_eq!(targets.len(), MAX_THUMBNAIL_TARGETS);
        assert!(
            targets[0].identity.contains(":entry:0:"),
            "the top of the grid keeps priority"
        );
    }
    #[test]
    fn previews_follow_their_tiles_edge_and_program_icons_the_thumbnail_size() {
        let root = std::env::current_dir().unwrap();
        let mut p = Presenter::new(root.clone(), root.clone());
        p.preferences.values.thumbnails_network = true;
        p.preferences.values.panel_view_modes = [PanelViewMode::Thumbnails; 2];
        let names = ["clip.mp4", "photo.jpg", "tool.exe"];
        let entries: std::sync::Arc<[Entry]> = names
            .iter()
            .zip(0..)
            .map(|(name, id)| {
                Entry::new(midnight_core::EntryId(id), root.join(name), EntryKind::File)
            })
            .collect();
        for pane in &mut p.panes {
            pane.index = std::sync::Arc::new(midnight_core::DirectoryIndex::from_entries(&entries));
            pane.entries = entries.clone();
        }
        let edges = |p: &mut Presenter| -> Vec<(usize, u32)> {
            let ranges = [0, 1].map(|slot| {
                let offset = p.panes[slot].parent_offset();
                (offset, offset + names.len())
            });
            p.thumbnail_targets(ranges, ["", ""])
                .iter()
                .filter(|target| !target.identity.starts_with("command-icon:"))
                .map(|target| (usize::from(!target.identity.starts_with("0:")), target.edge))
                .collect()
        };
        // Before the window reports its tiles, every request asks for the thumbnail size.
        assert!(edges(&mut p).iter().all(|(_, edge)| *edge == 96));
        // The left tiles draw previews 150 px wide; the right report a stale smaller edge.
        p.set_tile_preview_edges([150, 40]);
        let program_icon = cfg!(windows);
        let expected: Vec<(usize, u32)> = [0, 1]
            .into_iter()
            .flat_map(|pane| {
                names.iter().map(move |name| {
                    let own_artwork = program_icon && name.ends_with(".exe");
                    (pane, if pane == 0 && !own_artwork { 150 } else { 96 })
                })
            })
            .collect();
        assert_eq!(edges(&mut p), expected);
        for (name, entry) in names.iter().zip(entries.iter()) {
            assert_eq!(
                is_preview(entry),
                !(program_icon && name.ends_with(".exe")),
                "{name}"
            );
        }
    }
    #[test]
    fn stale_offscreen_and_oversized_pixels_never_enter_presentation() {
        let mut p = presenter();
        p.thumbnails.visible.push(target("current".into(), false));
        assert!(!p.receive_thumbnail("old-generation", 0, 1, 1, &[0; 4]));
        assert!(!p.receive_thumbnail("current", 6, 1, 1, &[0; 4]));
        assert!(!p.receive_thumbnail("current", 0, 97, 1, &[0; 388]));
        assert!(!p.receive_thumbnail("current", 0, 1, 1, &[0; 3]));
        assert!(p.receive_thumbnail("current", 0, 1, 1, &[0; 4]));
        p.thumbnail_targets([(0, 0); 2], ["", ""]);
        assert_eq!(p.thumbnails.images.len(), 1);
        assert!(!p.receive_thumbnail("current", 1, 1, 1, &[0; 4]));
    }
    #[test]
    fn every_visible_selected_video_animates_and_ordinary_video_stays_static() {
        let mut p = presenter();
        let entries: Vec<_> = (0..3)
            .map(|id| {
                Entry::new(
                    midnight_core::EntryId(id),
                    PathBuf::from(format!("{id}.avi")),
                    EntryKind::File,
                )
            })
            .collect();
        for (index, entry) in entries.iter().enumerate() {
            let key = identity(&p.panes[0], entry, PaneId::Left);
            p.thumbnails.visible.push(target(key.clone(), index < 2));
            assert!(p.receive_thumbnail(&key, 0, 1, 1, &[0; 4]));
            assert!(p.receive_thumbnail(&key, 1, 2, 1, &[0; 8]));
        }
        assert!(p.advance_thumbnail_animation(Duration::ZERO).is_empty());
        assert_eq!(p.advance_thumbnail_animation(THUMBNAIL_CYCLE_STEP).len(), 2);
        for (index, entry) in entries.iter().enumerate() {
            assert_eq!(
                p.thumbnail_image(PaneId::Left, entry).unwrap().size().width,
                if index < 2 { 2 } else { 1 }
            );
        }
        p.clear_thumbnail_images();
        assert!(
            entries
                .iter()
                .all(|entry| p.thumbnail_image(PaneId::Left, entry).is_none())
        );
        assert!(p.thumbnails.cycles.is_empty());
    }

    /// One selected video tile; frame `n` is told apart by its width, `n + 1`.
    fn cycling(frames: &[u8]) -> (Presenter, Entry, String) {
        let mut p = presenter();
        let entry = Entry::new(
            midnight_core::EntryId(0),
            PathBuf::from("clip.mp4"),
            EntryKind::File,
        );
        let key = identity(&p.panes[0], &entry, PaneId::Left);
        p.thumbnails.visible.push(target(key.clone(), true));
        for frame in frames {
            receive_frame(&mut p, &key, *frame);
        }
        (p, entry, key)
    }

    fn receive_frame(p: &mut Presenter, key: &str, frame: u8) {
        let width = u32::from(frame) + 1;
        assert!(p.receive_thumbnail(key, frame, width, 1, &vec![0; width as usize * 4]));
    }

    fn shown(p: &Presenter, entry: &Entry) -> u32 {
        p.thumbnail_image(PaneId::Left, entry).unwrap().size().width - 1
    }

    /// Advance in 100 ms passes, as the thumbnail pulse does, from `from` through
    /// `until`; return each change of the shown frame with its time in milliseconds.
    fn run(p: &mut Presenter, entry: &Entry, from: u64, until: u64) -> Vec<(u64, u32)> {
        let mut changes = Vec::new();
        for now in (from..=until).step_by(100) {
            let before = shown(p, entry);
            let changed = p.advance_thumbnail_animation(Duration::from_millis(now));
            let after = shown(p, entry);
            assert_eq!(changed.is_empty(), before == after, "{now} ms");
            if before != after {
                changes.push((now, after));
            }
        }
        changes
    }

    #[test]
    fn a_cycle_starts_at_its_first_frame_and_steps_in_order_once_per_step() {
        let (mut p, entry, key) = cycling(&[0, 1, 2, 3, 4, 5]);
        // A tile selected late in a session starts at its first frame all the same.
        let changes = run(&mut p, &entry, 10_000, 15_600);
        assert_eq!(
            changes,
            [
                (10_800, 1),
                (11_600, 2),
                (12_400, 3),
                (13_200, 4),
                (14_000, 5),
                (14_800, 0),
                (15_600, 1)
            ]
        );
        // However often passes run, a step never comes early.
        for now in 15_601..16_400 {
            assert!(
                p.advance_thumbnail_animation(Duration::from_millis(now))
                    .is_empty()
            );
        }
        assert_eq!(
            p.advance_thumbnail_animation(Duration::from_millis(16_400)),
            [key]
        );
        // Leaving the tile shows its first frame; coming back starts over.
        p.thumbnails.visible[0].selected = false;
        assert!(
            p.advance_thumbnail_animation(Duration::from_millis(16_500))
                .is_empty()
        );
        assert_eq!(shown(&p, &entry), 0);
        p.thumbnails.visible[0].hovered = true;
        assert_eq!(run(&mut p, &entry, 16_550, 17_400), [(17_350, 1)]);
    }

    #[test]
    fn frames_arriving_late_and_out_of_order_take_their_turn() {
        let (mut p, entry, key) = cycling(&[0, 3]);
        // Frame 1 is on its way: frame 0 holds two more steps, then frame 3 follows.
        assert_eq!(run(&mut p, &entry, 0, 2_400), [(2_400, 3)]);
        receive_frame(&mut p, &key, 1);
        receive_frame(&mut p, &key, 5);
        // Frame 4 is missing: frame 3 holds, then 5 follows in order, then a new round,
        // in which frame 2 is missing.
        assert_eq!(
            run(&mut p, &entry, 2_500, 8_800),
            [(4_800, 5), (5_600, 0), (6_400, 1), (8_800, 3)]
        );
        receive_frame(&mut p, &key, 2);
        receive_frame(&mut p, &key, 4);
        // Late frames never jump in; the next round plays every frame in order.
        assert_eq!(shown(&p, &entry), 3);
        assert_eq!(
            run(&mut p, &entry, 8_900, 13_600),
            [
                (9_600, 4),
                (10_400, 5),
                (11_200, 0),
                (12_000, 1),
                (12_800, 2),
                (13_600, 3)
            ]
        );
    }

    #[test]
    fn a_frame_below_the_first_frames_bucket_waits_for_its_upgrade() {
        let (mut p, entry, key) = cycling(&[]);
        // The first frame comes from a 192 px request, the second still from a 96 px one.
        assert!(p.receive_thumbnail_at_resolution(&key, 0, 1, 1, 192, &[0; 4]));
        assert!(p.receive_thumbnail_at_resolution(&key, 1, 2, 1, 96, &[0; 8]));
        assert!(p.receive_thumbnail_at_resolution(&key, 2, 3, 1, 192, &[0; 12]));
        assert_eq!(run(&mut p, &entry, 0, 2_300), []);
        assert_eq!(
            run(&mut p, &entry, 2_400, 2_400),
            [(2_400, 2)],
            "passed over after a hold"
        );
        // The upgrade brings no more pixels (a small source): it is accepted as coverage.
        assert!(!p.receive_thumbnail_at_resolution(&key, 1, 2, 1, 192, &[0; 8]));
        assert_eq!(p.thumbnail_coverage(&key, 1), 192);
        // The upgraded frame takes its turn in the next round.
        assert_eq!(run(&mut p, &entry, 2_500, 5_600), [(4_800, 0), (5_600, 1)]);
    }

    #[test]
    fn tiles_cycle_on_their_own_clocks() {
        let (mut p, first, _) = cycling(&[0, 1, 2]);
        let second = Entry::new(
            midnight_core::EntryId(1),
            PathBuf::from("other.mp4"),
            EntryKind::File,
        );
        let key = identity(&p.panes[0], &second, PaneId::Left);
        p.thumbnails.visible.push(target(key.clone(), false));
        receive_frame(&mut p, &key, 0);
        receive_frame(&mut p, &key, 1);
        p.advance_thumbnail_animation(Duration::ZERO);
        // The second tile is selected 300 ms after the first.
        p.thumbnails.visible[1].selected = true;
        p.advance_thumbnail_animation(Duration::from_millis(300));
        p.advance_thumbnail_animation(Duration::from_millis(800));
        assert_eq!((shown(&p, &first), shown(&p, &second)), (1, 0));
        p.advance_thumbnail_animation(Duration::from_millis(1_100));
        assert_eq!((shown(&p, &first), shown(&p, &second)), (1, 1));
        assert_eq!(p.animated_thumbnail_identities().len(), 2);
    }
}
