//! Viewer messages contain immutable snapshots; all file work belongs to the backend.
use crate::{DirectoryIndex, Entry};
use std::{path::PathBuf, sync::Arc, time::Duration};
#[path = "viewer_document.rs"]
mod document;
pub use document::DocumentLayout;
#[path = "viewer_tiles.rs"]
mod tiles;
pub use tiles::*;
#[path = "viewer_raster.rs"]
mod raster;
pub use raster::*;
#[path = "viewer_scroll_map.rs"]
mod scroll_map;
pub use scroll_map::*;
#[path = "viewer_associations.rs"]
mod associations;
pub use associations::ViewerAssociations;
#[path = "viewer_names.rs"]
mod names;
pub use names::viewer_plugin_name;
#[path = "viewer_photo.rs"]
mod photo;
pub use photo::*;

/// The text a viewer's Find bar starts with: the last search of this application
/// session in any viewer, or the containing text of the Find window a result was viewed
/// from. Held in memory only; it is never saved with the settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewerQuery {
    pub query: String,
    /// Overrides the saved "Aa" choice in the windows that start with this query (Find's
    /// "Case sensitive"); `None` follows the viewer preference.
    pub case_sensitive: Option<bool>,
    pub whole_words: bool,
}

/// The focused capability and the Find window's visible order at launch. IDs
/// describe order only. The backend resolves each file through the capability.
#[derive(Clone, Debug)]
pub struct FindViewer {
    pub source: Arc<dyn crate::CapturedFindFile>,
    pub navigation: Arc<[crate::FindResultId]>,
}

#[derive(Clone, Debug)]
pub struct ViewerLaunch {
    /// Startup-captured routing overrides; manifests and capabilities remain authoritative.
    pub associations: Arc<ViewerAssociations>,
    /// Host-generated immutable text; never reopened by a display pathname.
    pub generated: Option<Arc<dyn crate::GeneratedTextSource>>,
    /// Accepted choices captured before the first content frame.
    pub preferences: Arc<crate::ViewerPreferences>,
    /// Provider-scoped focus for virtual content; `focused` is unused when present.
    pub archive: Option<ArchiveViewer>,
    /// Exact adopted inline tree; normalized only by the viewer backend.
    pub tree: Option<TreeViewer>,
    /// Guarded native Find result. Backend validates generation and native revision before capture.
    pub find: Option<FindViewer>,
    pub entries: Arc<[Entry]>,
    pub view: Arc<DirectoryIndex>,
    pub focused: PathBuf,
    pub basic: bool,
    /// Preferences captured at application startup. Changes take effect after restart.
    pub disabled_plugins: Arc<[String]>,
}

/// Immutable viewer scope for an adopted tree. Only visible regular root aliases are eligible.
/// The launch entries/index must be the exact allocations in this projection's root.
#[derive(Clone, Debug)]
pub struct TreeViewer {
    pub view: Arc<crate::TreeProjection>,
    pub focused: crate::TreeRowId,
}

#[derive(Clone, Debug)]
pub struct ArchiveViewer {
    pub mount: Arc<dyn crate::ArchiveMount>,
    pub source_version: Vec<u8>,
    pub focused: crate::VirtualEntryId,
}

#[derive(Clone, Debug)]
pub struct ViewerPluginInfo {
    pub extensions: Vec<String>,
    /// The original manifest declares a catch-all plain text viewer.
    pub fallback: bool,
    pub id: String,
    pub name: String,
    /// Functional details from metadata, separate from the short list title.
    pub description: String,
    pub version: String,
    pub status: String,
    pub location: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilesystemPluginKind {
    Native,
    Archive,
    Network,
}

/// A manifest-only catalog record. Installed means metadata/artifacts were
/// validated; it does not assert that a library or worker has been loaded.
#[derive(Clone, Debug)]
pub struct FilesystemPluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    /// Diagnostics have no configurable provider identity or declared kind.
    pub kind: Option<FilesystemPluginKind>,
    /// Validated formats advertised by this archive package; empty for other kinds/diagnostics.
    pub formats: Vec<crate::ArchiveFormat>,
    pub location: Option<PathBuf>,
    pub status: String,
}

/// A thumbnail helper discovered from trusted metadata without starting its worker.
/// Installed means metadata/artifacts were validated, not that decoding succeeded.
#[derive(Clone, Debug)]
pub struct ThumbnailerPluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    /// Manifest routing hints; each worker still validates the source content.
    pub extensions: Vec<String>,
    /// Supports additional sampled frames for selected or hovered video previews.
    pub video: bool,
    /// The validated helper executable in the installation's thumbnailers directory.
    pub location: PathBuf,
    pub status: String,
}

pub fn validate_disabled_viewers(ids: &[String]) -> Result<(), &'static str> {
    if ids.len() > 64 {
        return Err("At most 64 disabled viewer IDs can be stored.");
    }
    let mut seen = std::collections::HashSet::new();
    for id in ids {
        if id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
        {
            return Err("Invalid viewer plugin ID.");
        }
        if !seen.insert(id) {
            return Err("Viewer plugin IDs must be unique.");
        }
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct ViewerAppearance {
    pub family: String,
    pub font_size: f32,
    pub foreground: [u8; 4],
    pub background: [u8; 4],
    /// Fill behind selected text.
    pub selection: [u8; 4],
    /// Color of all selected text on `selection`. Fully transparent keeps each
    /// glyph's own color; renderers keep either readable on the fill.
    pub selection_text: [u8; 4],
    pub accent: [u8; 4],
}

#[derive(Clone, Copy, Debug)]
pub struct ViewerGeometry {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

/// The largest view a viewer or the file comparison paints at the window's own scale,
/// one raster pixel per physical pixel: 16 megapixels, which a maximized window on a
/// 4K or 5K display fits, and 8,192 pixels a side.
pub const VIEWER_MAX_VIEW_PIXELS: u32 = 16 * 1024 * 1024;
/// See [`VIEWER_MAX_VIEW_PIXELS`].
pub const VIEWER_MAX_VIEW_EDGE: u32 = 8192;

impl ViewerGeometry {
    /// This geometry within [`VIEWER_MAX_VIEW_PIXELS`] and [`VIEWER_MAX_VIEW_EDGE`], at
    /// least `minimum` pixels a side. Only a larger view is painted smaller, at a scale
    /// reduced in the same proportion on both axes, which the window stretches over its
    /// area (stretched text looks blurred and bolder); every other view keeps its size
    /// and scale exactly.
    #[must_use]
    pub fn within_view_bounds(mut self, minimum: [u32; 2]) -> Self {
        self.width = self.width.max(minimum[0]);
        self.height = self.height.max(minimum[1]);
        let (width, height) = (f64::from(self.width), f64::from(self.height));
        let edge = f64::from(VIEWER_MAX_VIEW_EDGE);
        let reduction = (f64::from(VIEWER_MAX_VIEW_PIXELS) / (width * height))
            .sqrt()
            .min(edge / width)
            .min(edge / height);
        if reduction < 1.0 {
            self.width = ((width * reduction) as u32).max(minimum[0]);
            self.height = ((height * reduction) as u32).max(minimum[1]);
            self.scale *= reduction as f32;
        }
        self
    }
}

/// Host-owned process image mode; independent from the native plugin ABI modes.
pub const VIEWER_MODE_IMAGE: u16 = 5;
/// Interactive browser surface; independent of semantic plugin ABI modes.
pub const VIEWER_MODE_HTML: u16 = 6;

// Memory bounds shared by the viewer backend, which produces within them, and the
// viewer UI, which refuses anything larger; one definition keeps them equal.
/// Pixels of one retained text raster, body and source gutter together (96 MiB of
/// premultiplied RGBA): room for the largest view ([`VIEWER_MAX_VIEW_PIXELS`]) with
/// scroll guards.
pub const VIEWER_RETAINED_RASTER_PIXELS: usize = 24 * 1024 * 1024;
/// Bytes of prepared text strips one viewer keeps (body and gutter, premultiplied RGBA):
/// the screens around the camera that scroll without new pixels. The window keeps a copy
/// of the same strips for presentation. The strips under any view up to the largest
/// ([`VIEWER_MAX_VIEW_PIXELS`]) at any scale, with their horizontal guards and a strip of
/// margin above and below, fit in it (`the_largest_views_strips_fit_one_viewers_budget`);
/// a smaller view keeps the rest for strips ahead of it.
pub const VIEWER_PREPARED_TEXT_BYTES: usize = 256 * 1024 * 1024;
/// Bytes of prepared text strips all viewers of one application keep together before
/// any more are painted ahead of a window. Strips under a viewer's window are bounded only
/// by that viewer's own budget, so every open viewer can show its text.
pub const VIEWER_PREPARED_TEXT_TOTAL_BYTES: usize = 256 * 1024 * 1024;
/// Bytes of image and PDF tiles that the backend tile cache and the UI texture
/// cache each keep for reuse.
pub const VIEWER_TILE_CACHE_BYTES: usize = 32 * 1024 * 1024;
/// Tiles that the backend tile cache and the UI texture cache each keep.
pub const VIEWER_TILE_CACHE_ENTRIES: usize = 128;
/// Edge in pixels of one retained raster tile.
pub const VIEWER_TILE_EDGE: u32 = 256;
/// Bytes of one retained raster tile (premultiplied RGBA).
pub const VIEWER_TILE_BYTES: usize = 256 * 256 * 4;
/// Document tiles retained for reuse beyond the shown and prefetched ones stay within
/// this many bytes (`viewer_document_tile_cache_bytes`).
pub const VIEWER_DOCUMENT_TILE_CACHE_MAX_BYTES: usize = 96 * 1024 * 1024;

/// Guard rows of document tiles prefetched in the direction of motion for a raster view
/// `view_height` pixels tall: half a view and one row more, at most six rows (1536 pixels).
pub fn viewer_document_guard_rows(view_height: u32) -> u32 {
    (view_height.div_ceil(VIEWER_TILE_EDGE) / 2 + 1).min(6)
}

/// Bytes of document tiles that the backend tile cache and the UI texture cache each keep
/// for a raster view of `view` pixels. Documents are rendered at exact physical resolution
/// whatever the view's size, so the budget always holds the shown tiles and the guard tiles
/// prefetched ahead, with half again (at most 64 MiB more) for scrolling back; recently
/// shown tiles are kept up to three views, at least the image tile budget and at most
/// `VIEWER_DOCUMENT_TILE_CACHE_MAX_BYTES`, when that is more.
pub fn viewer_document_tile_cache_bytes(view: [u32; 2]) -> usize {
    // A view's tiles across an edge when the camera is not aligned to the tile grid.
    let span = |edge: u32| (edge as usize + 1).div_ceil(VIEWER_TILE_EDGE as usize) + 1;
    let (columns, rows) = (span(view[0]), span(view[1]));
    let guards = viewer_document_guard_rows(view[1]) as usize;
    let working = (columns + 1)
        .saturating_mul(rows + guards)
        .saturating_mul(VIEWER_TILE_BYTES);
    let views = usize::try_from(
        u64::from(view[0])
            .saturating_mul(u64::from(view[1]))
            .saturating_mul(4 * 3),
    )
    .unwrap_or(usize::MAX)
    .clamp(
        VIEWER_TILE_CACHE_BYTES,
        VIEWER_DOCUMENT_TILE_CACHE_MAX_BYTES,
    );
    working
        .saturating_add((working / 2).min(64 * 1024 * 1024))
        .max(views)
        / VIEWER_TILE_BYTES
        * VIEWER_TILE_BYTES
}

/// Platform-neutral interactive surface contract shared by backend and presentation.
pub use midnight_web_viewer_api as viewer_web;

#[derive(Clone, Debug)]
pub enum ViewerImageInput {
    /// One atomic gesture anchored in the actually displayed source, independent
    /// of a prefetched backend camera. The enclosing frame scopes its coordinates.
    ViewZoom {
        zoom: crate::ViewerZoomPreference,
        source_anchor: [f64; 2],
        viewport_anchor: [f32; 2],
    },
    Fit,
    ActualPixels,
    Zoom {
        factor: f64,
        anchor: Option<[f32; 2]>,
    },
    Drag {
        x: f32,
        y: f32,
    },
    /// Latest absolute camera; older sequences and replaced surfaces are refused.
    PanTo {
        surface: ViewerSurfaceId,
        sequence: u64,
        origin: [f64; 2],
    },
}

#[derive(Clone, Debug)]
pub struct ViewerImageInfo {
    pub surface: ViewerSurfaceId,
    pub origin: [f64; 2],
    pub visible_source: [f64; 2],
    /// Scrollable source extent that the camera clamps to and the scrollbars measure: the
    /// image or the current page, or the column of every page in the Continuous layout.
    pub extent: [f64; 2],
    pub raster_scale: f64,
    pub pan_sequence: u64,
    pub width: u32,
    pub height: u32,
    pub zoom: f64,
    pub fitted: bool,
    /// One-based document page; zero for ordinary images.
    pub page: u32,
    pub page_count: u32,
    /// Session-only document layout; None for ordinary images. New documents use Paged + Fit.
    pub document_layout: Option<DocumentLayout>,
    /// The image's photo details from its EXIF block; None without any and for documents.
    /// Shared: every frame of one image carries the same details.
    pub photo: Option<Arc<ViewerPhotoDetails>>,
}

/// App-private mode of the installed FFmpeg video viewer.
pub const VIEWER_MODE_VIDEO: u16 = 0xff00;

/// Identifier of a viewer media session. IDs increase within its viewer window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct MediaSessionId(pub u64);

/// Correlation of one accepted control. Zero identifies initial session updates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MediaControlId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaAction {
    SetPlaying(bool),
    Seek(Duration),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaControl {
    pub session: MediaSessionId,
    pub id: MediaControlId,
    pub action: MediaAction,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MediaPhase {
    Opening,
    Paused,
    Playing,
    Buffering,
    Seeking,
    Ended,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaSnapshot {
    pub session: MediaSessionId,
    /// Latest settled control. A seek settles on the matching decoder
    /// acknowledgement or when the current session reports terminal failure.
    pub control: MediaControlId,
    /// Monotonic publication order within this session.
    pub revision: u64,
    pub position: Duration,
    pub duration: Option<Duration>,
    pub seekable: bool,
    /// Intended playback after the current seek or buffering interval.
    pub playing: bool,
    /// The video plays sound: it has an audio track that the viewer decodes and an
    /// output device opened for it. Volume and mute apply only then.
    pub audio: bool,
    pub phase: MediaPhase,
}

impl ViewerInput {
    /// Space, Backspace and their selected-file forms: another file of the order opens.
    pub fn opens_file(&self) -> bool {
        matches!(
            self,
            Self::NextFile | Self::PreviousFile | Self::SelectedFile { .. }
        )
    }
}

#[derive(Clone, Debug)]
pub enum ViewerInput {
    MediaControl(MediaControl),
    /// Opt in to app-owned retained text pixels; legacy CPU consumers stay viewport-only.
    RetainedRaster(bool),
    Raster {
        surface: ViewerSurfaceId,
        input: ViewerRasterInput,
    },
    /// Reply to an automatic retained-context handoff with the camera actually
    /// displayed in the old surface's effective raster pixel coordinates.
    RasterRebase {
        transition: u64,
        origin: [f64; 2],
    },
    /// Browser input only; host validates authority-bearing commands separately.
    Web {
        frame: u64,
        input: viewer_web::CommandKind,
    },
    /// Acknowledge the current backend-selected layout after measuring its canvas.
    /// This token is independent of ordinary Resize and grants no input authority.
    LayoutReady {
        token: u64,
        geometry: ViewerGeometry,
    },
    Resize(ViewerGeometry),
    Scroll {
        x: f32,
        y: f32,
    },
    /// Normalized file position. Actual anchors and offsets remain u64 on the backend.
    Seek(f64),
    Pan(f64),
    /// Absolute scrollbar intent scoped to the currently displayed text context.
    Position {
        generation: u64,
        sequence: u64,
        horizontal: bool,
        position: f64,
    },
    /// Advance within the captured regular-file order, wrapping at the end.
    NextFile,
    /// Move backwards within the same captured order, wrapping at the beginning.
    PreviousFile,
    /// Ctrl+Space, Ctrl+Backspace: the next (previous) file of the captured order that is
    /// `selected` in the panel or Find window the viewer came from, wrapping as
    /// `NextFile` does. The host's snapshot of the selected paths, taken at the key.
    SelectedFile {
        backwards: bool,
        selected: std::sync::Arc<std::collections::HashSet<std::path::PathBuf>>,
    },
    Mode(u16),
    Image {
        frame: u64,
        input: ViewerImageInput,
    },
    DocumentPage {
        frame: u64,
        delta: i32,
    },
    /// Change layout against the actually published document camera, never stale coordinates.
    DocumentLayout {
        frame: u64,
        layout: DocumentLayout,
    },
    Search {
        query: String,
        backwards: bool,
        case_sensitive: bool,
        whole_words: bool,
    },
    Select {
        frame: u64,
        x: f32,
        y: f32,
        extend: bool,
    },
    /// Ctrl+A: the whole file in Text, Source and Markdown views, the shown rows in the
    /// hex view.
    SelectPage {
        frame: u64,
    },
    /// Copy the selection. A whole-file selection is read on the backend first, in
    /// bounded pages, while [`ViewerOutput::Copying`] says so.
    Copy {
        frame: u64,
    },
    /// Stop a whole-file Copy in progress (Escape while it runs); the clipboard stays as
    /// it was. Always answered with `ViewerOutput::Copying(false)`.
    CancelCopy,
    /// Save as (Ctrl+S): the worker answers with [`ViewerOutput::Save`], the shown file's
    /// content for the host to save, or a status line saying why there is none.
    SaveAs,
    /// Install the permission that the shown `ViewerSandboxNotice` offers, with
    /// administrator authorization, then open the document again.
    InstallSandboxPermission,
    /// Keyboard focus over the shown page's links, following one, and link history.
    Link(ViewerLinkInput),
    /// How a request this window made outside the viewer ended
    /// ([`ViewerLinkRequest::OpenExternal`]), for its status line.
    LinkOutcome(String),
    Close,
}

/// Links in a viewed document, from the keyboard or the mouse's Back and Forward buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewerLinkInput {
    /// Move the keyboard focus to the next link (Tab) or the previous one (Shift+Tab);
    /// before the first link it leaves the links.
    Next,
    Previous,
    /// Follow the focused link (Enter).
    Follow,
    /// The document a link was followed from, and back again.
    Back,
    Forward,
    /// Read the shown document again from its file, where it was (F5, Ctrl+R). An HTML
    /// page keeps its Online and JavaScript choices.
    Reload,
}

/// What following a link asks outside the viewer window. The viewer itself shows files,
/// scrolls to fragments and refuses what the link policy refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewerLinkRequest {
    /// Open this folder in the active panel.
    OpenFolder(PathBuf),
    /// Show this file in the active panel, with the cursor on it.
    Reveal(PathBuf),
    /// Hand this address to the system's default handler, through the desktop service.
    OpenExternal(crate::ExternalUrl),
}

/// What Save as saves: the bytes of the file a viewer shows, read from the identity the
/// viewer captured when it opened it (a changed file fails the read), and its name.
#[derive(Clone)]
pub struct ViewedFile {
    /// The file's name, without its folder: the name Save as suggests.
    pub name: String,
    pub content: Arc<dyn crate::GeneratedTextSource>,
    /// An image viewer's image, decoded at its own size: Save as then offers the image
    /// formats ([`crate::IMAGE_SAVE_FORMATS`]) and writes this image in the chosen one,
    /// or `content` unchanged when the chosen format is the file's own.
    pub image: Option<crate::ClipboardPixels>,
}

impl std::fmt::Debug for ViewedFile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ViewedFile")
            .field("name", &self.name)
            .field("length", &self.content.length())
            .field(
                "image",
                &self.image.as_ref().map(|image| (image.width, image.height)),
            )
            .finish()
    }
}

/// Save as of a viewer: `file`'s bytes written to `destination`. An existing file is
/// replaced only when `overwrite` carries the user's consent.
#[derive(Clone, Debug)]
pub struct ViewedFileSaveRequest {
    pub request: crate::DesktopRequestId,
    pub file: ViewedFile,
    pub destination: PathBuf,
    pub overwrite: crate::FileOverwrite,
}

/// Shown instead of the page. For an HTML page whose browser the system refused Chromium's
/// sandbox (Linux: AppArmor restricts unprivileged user namespaces): why, or how the latest
/// installation of the one-time permission that allows it ended. For a document that
/// failed with diagnostic details: its message, with Copy details.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewerSandboxNotice {
    pub message: String,
    /// The viewer offers Install…, which sends `ViewerInput::InstallSandboxPermission`.
    pub installable: bool,
    /// An installation waits for authorization or runs; Install… is unavailable meanwhile.
    pub installing: bool,
    /// A failure's diagnostic details, which Copy details puts after the message. Never
    /// file content, nor a path the message does not show. None for the sandbox.
    pub details: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ViewerFrame {
    pub generation: u64,
    /// Applied media control when these pixels were produced; present only for video.
    /// Generation identifies the media session. Accepted seek intent fences this
    /// acknowledgement independently of the ordinary frame revision.
    pub media_control: Option<MediaControlId>,
    /// Vertical, horizontal; advanced only when matching content has been prepared.
    pub position_sequence: [u64; 2],
    pub revision: u64,
    pub mode: u16,
    pub modes: Vec<u16>,
    pub wrap_enabled: bool,
    pub wrap_available: bool,
    pub image: Option<ViewerImageInfo>,
    /// Text/source/Markdown retained camera; never changes image-mode UI semantics.
    pub raster: Option<ViewerRasterInfo>,
    /// Sticky acknowledgement of a completed displayed-camera handoff. Retained
    /// until accepted subsequent input or an explicit context invalidation.
    pub raster_rebase: Option<u64>,
    pub width: u32,
    pub height: u32,
    /// Bounded premultiplied RGBA prepared by backend text or image workers.
    pub pixels: Arc<[u8]>,
    /// Reusable immutable tiles; single-raster pixels is empty when present.
    pub tiles: Option<Arc<[ViewerTile]>>,
    pub accessible_text: Arc<str>,
    pub position: f64,
    pub vertical_extent: f64,
    pub horizontal_position: f64,
    pub horizontal_extent: f64,
    pub caption: String,
    pub status: String,
}

#[derive(Clone, Debug)]
pub enum ViewerOutput {
    MediaSnapshot(MediaSnapshot),
    /// The worker has retired this exact media actor, even if opening its
    /// replacement fails before another layout can be selected.
    MediaRetired {
        session: MediaSessionId,
    },
    /// App-private layout selection before opening content on opted-in sessions.
    /// The content generation is a floor for ViewerFrame::generation. This is
    /// neither a pixel-ready acknowledgement nor a permission grant.
    LayoutSelected {
        token: u64,
        mode: u16,
        content_generation: u64,
    },
    /// App-private palette acceptance fenced to the matching ViewerFrame generation.
    /// This is neither plugin/session identity nor layout/content authority. A text
    /// fence follows successful construction of the real frame at the stated floor.
    /// None applies only to that generation's author-painted image/PDF/web route.
    PaletteApplied {
        revision: u64,
        generation: u64,
        minimum_frame_revision: Option<u64>,
    },
    WebState {
        generation: u64,
        policy: viewer_web::Policy,
        /// Whether this session permits user policy changes. Ordinary HTML is true;
        /// fixed offline previews are false. The backend enforces the ceiling.
        policy_change_allowed: bool,
        zoom: f64,
        /// The page is loading (its browser's own report).
        loading: bool,
    },
    /// The pointer cursor an HTML page asks for while the pointer is over it.
    WebCursor(viewer_web::Cursor),
    /// Host-owned commands from an interactive viewer, after browser arbitration.
    WebShortcut(viewer_web::HostShortcut),
    Frame(Box<ViewerFrame>),
    /// A Source seek ended at this sequence while the last displayed camera remained valid.
    VerticalPositionUnavailable {
        generation: u64,
        sequence: u64,
    },
    /// Keep the current picture until the UI replies with its displayed camera.
    RasterRebase {
        surface: ViewerSurfaceId,
        transition: u64,
    },
    RasterUnavailable {
        surface: ViewerSurfaceId,
        message: String,
    },
    ImageUnavailable {
        generation: u64,
        surface: ViewerSurfaceId,
        message: String,
    },
    /// Show this notice instead of the page; `None` removes it when another document
    /// opens. The latest one replaces any earlier one that is still queued.
    SandboxNotice(Option<ViewerSandboxNotice>),
    /// While the pointer is on a link: where it leads, for the status line and the
    /// pointer cursor; None once it left the link. Each hover input gets one reply.
    LinkHover(Option<String>),
    /// The shown page's links and which one has the keyboard focus, so Tab, Shift+Tab
    /// and Enter stay with the links only while there is one to move to or follow.
    LinkFocus {
        count: u32,
        focused: Option<u32>,
    },
    /// Whether Back and Forward have a document to go to; sent when either changes.
    LinkHistory {
        back: bool,
        forward: bool,
    },
    /// Something only the main window or the system can do for a followed link.
    LinkRequest(ViewerLinkRequest),
    /// The shown file's content, which Save as hands to the host (`ViewerInput::SaveAs`).
    Save(ViewedFile),
    /// The file this window shows now: its native path, an archive member's label or a
    /// followed link's target. Sent when a file opens; the host looks it up in the
    /// panel or Find window the viewer came from to show and toggle its mark (Insert).
    Viewing {
        path: std::path::PathBuf,
        /// The order holds another file: Space and Backspace, and the window's previous
        /// and next file buttons, open one.
        others: bool,
    },
    Status(String),
    CopyText(String),
    /// The shown image's pixels at their original size, for the clipboard: the image
    /// viewer's answer to [`ViewerInput::Copy`].
    CopyImage(crate::ClipboardPixels),
    /// A whole-file Copy started (true) or ended (false). While one runs, Escape stops it
    /// (`ViewerInput::CancelCopy`) instead of closing the window.
    Copying(bool),
    Closed,
}
