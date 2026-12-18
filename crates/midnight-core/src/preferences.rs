//! User-visible preferences; native storage belongs to backend platform services.
use crate::{
    Bookmark, CommandHistoryEntry, FsError, MAX_BOOKMARKS, ShortcutBinding, ShortcutMap,
    validate_command_history,
};
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TabId(pub u64);

pub const MAX_TABS_PER_PANE: usize = 32;

/// Largest legacy bookmark list merged by `deduplicate_bookmarks`; allows
/// hand-edited duplicates while keeping its pairwise comparisons small.
const MAX_MERGED_BOOKMARK_RECORDS: usize = 4 * MAX_BOOKMARKS;

/// Per-record validity and unique identities, slots and locations. Callers bound
/// the list first: the location check compares every pair.
fn validate_bookmarks(bookmarks: &[Bookmark]) -> Result<(), &'static str> {
    let mut ids = HashSet::new();
    let mut slots = HashSet::new();
    for (position, bookmark) in bookmarks.iter().enumerate() {
        bookmark.validate()?;
        if !ids.insert(bookmark.id) {
            return Err("Bookmark identities must be unique.");
        }
        if bookmark.slot.is_some_and(|slot| !slots.insert(slot)) {
            return Err("Bookmark hot path slots must be unique.");
        }
        if bookmarks[..position]
            .iter()
            .any(|old| old.same_location(bookmark))
        {
            return Err("Bookmark paths must be unique.");
        }
    }
    Ok(())
}

/// Native return locations and typed provider addresses survive restart. Provider
/// members are never encoded as native paths; runtime IDs and rows are not saved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PaneTabPreferences {
    pub paths: Vec<PathBuf>,
    pub active: usize,
    pub archives: BTreeMap<usize, crate::ArchiveAddress>,
    pub networks: BTreeMap<usize, crate::NetworkAddress>,
}

impl PaneTabPreferences {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.paths.len() > MAX_TABS_PER_PANE {
            return Err("At most 32 tabs can be saved in each panel.");
        }
        for (index, address) in &self.archives {
            if *index >= self.paths.len() {
                return Err("Archive tab address must refer to a saved tab.");
            }
            address.validate()?;
        }
        for (index, address) in &self.networks {
            if *index >= self.paths.len() || self.archives.contains_key(index) {
                return Err("Network tab address must refer to one saved non-archive tab.");
            }
            address.validate()?;
        }
        if (self.paths.is_empty() && self.active != 0)
            || (!self.paths.is_empty() && self.active >= self.paths.len())
        {
            return Err("The active tab must refer to a saved location.");
        }
        if self
            .paths
            .iter()
            .any(|path| !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0))
        {
            return Err("Tab paths must be absolute native paths without NUL.");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum PreferenceTheme {
    Blue = 0,
    #[default]
    Dark = 1,
    Light = 2,
    Dracula = 3,
    Nord = 4,
    GruvboxDark = 5,
    CatppuccinMocha = 6,
    SolarizedLight = 7,
    CarbonGreen = 8,
    TokyoNight = 9,
    OneDark = 10,
    RosePine = 11,
    NortonCommander = 12,
    AmberTerminal = 13,
    VerdantLight = 14,
    CatppuccinLatte = 15,
    RosePineDawn = 16,
    PaperContrast = 17,
    SandstoneContrast = 18,
    DeepOcean = 19,
    GraphiteContrast = 20,
    HighContrastDark = 21,
    HighContrastLight = 22,
    SlateBlue = 23,
    SlateTeal = 24,
    SlateViolet = 25,
    RedLacquer = 26,
    Overprint = 27,
    Faience = 28,
    Afterimage = 29,
    LastTrain = 30,
    DrawingOffice = 31,
    Letterhead = 32,
    FieldSurvey = 33,
    MasteringRoom = 34,
    Titanium = 35,
    BankersLamp = 36,
    Bindery = 37,
    Chronometer = 38,
    Iris = 39,
    CanaryCopy = 40,
    PencilLead = 41,
    CarbonBlack = 42,
    WarmAsh = 43,
    Pewter = 44,
    PlumSmoke = 45,
    NightSignal = 46,
    Malachite = 47,
}

impl PreferenceTheme {
    /// Stable ID order. Replaced names retain a storage migration alias.
    pub const ALL: [Self; 48] = [
        Self::Blue,
        Self::Dark,
        Self::Light,
        Self::Dracula,
        Self::Nord,
        Self::GruvboxDark,
        Self::CatppuccinMocha,
        Self::SolarizedLight,
        Self::CarbonGreen,
        Self::TokyoNight,
        Self::OneDark,
        Self::RosePine,
        Self::NortonCommander,
        Self::AmberTerminal,
        Self::VerdantLight,
        Self::CatppuccinLatte,
        Self::RosePineDawn,
        Self::PaperContrast,
        Self::SandstoneContrast,
        Self::DeepOcean,
        Self::GraphiteContrast,
        Self::HighContrastDark,
        Self::HighContrastLight,
        Self::SlateBlue,
        Self::SlateTeal,
        Self::SlateViolet,
        Self::RedLacquer,
        Self::Overprint,
        Self::Faience,
        Self::Afterimage,
        Self::LastTrain,
        Self::DrawingOffice,
        Self::Letterhead,
        Self::FieldSurvey,
        Self::MasteringRoom,
        Self::Titanium,
        Self::BankersLamp,
        Self::Bindery,
        Self::Chronometer,
        Self::Iris,
        Self::CanaryCopy,
        Self::PencilLead,
        Self::CarbonBlack,
        Self::WarmAsh,
        Self::Pewter,
        Self::PlumSmoke,
        Self::NightSignal,
        Self::Malachite,
    ];

    pub const DEFAULT_DARK: Self = Self::Dark;
    pub const DEFAULT_LIGHT: Self = Self::Light;

    pub const fn is_light(self) -> bool {
        matches!(
            self,
            Self::Light
                | Self::SolarizedLight
                | Self::VerdantLight
                | Self::CatppuccinLatte
                | Self::RosePineDawn
                | Self::PaperContrast
                | Self::SandstoneContrast
                | Self::HighContrastLight
                | Self::Overprint
                | Self::Faience
                | Self::LastTrain
                | Self::Letterhead
                | Self::FieldSurvey
                | Self::Titanium
                | Self::Iris
                | Self::CanaryCopy
        )
    }

    pub const fn index(self) -> i32 {
        self as i32
    }

    pub fn from_index(index: i32) -> Option<Self> {
        usize::try_from(index)
            .ok()
            .and_then(|index| Self::ALL.get(index).copied())
    }

    pub const fn storage_name(self) -> &'static str {
        match self {
            Self::Blue => "blue",
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Dracula => "dracula",
            Self::Nord => "nord",
            Self::GruvboxDark => "gruvbox-dark",
            Self::CatppuccinMocha => "catppuccin-mocha",
            Self::SolarizedLight => "solarized-light",
            Self::CarbonGreen => "carbon-green",
            Self::TokyoNight => "tokyo-night",
            Self::OneDark => "one-dark",
            Self::RosePine => "rose-pine",
            Self::NortonCommander => "norton-commander",
            Self::AmberTerminal => "amber-terminal",
            Self::VerdantLight => "verdant-light",
            Self::CatppuccinLatte => "catppuccin-latte",
            Self::RosePineDawn => "rose-pine-dawn",
            Self::PaperContrast => "paper-contrast",
            Self::SandstoneContrast => "sandstone-contrast",
            Self::DeepOcean => "deep-ocean",
            Self::GraphiteContrast => "graphite-contrast",
            Self::HighContrastDark => "high-contrast-dark",
            Self::HighContrastLight => "high-contrast-light",
            Self::SlateBlue => "slate-blue",
            Self::SlateTeal => "slate-teal",
            Self::SlateViolet => "slate-violet",
            Self::RedLacquer => "red-lacquer",
            Self::Overprint => "overprint",
            Self::Faience => "faience",
            Self::Afterimage => "afterimage",
            Self::LastTrain => "last-train",
            Self::DrawingOffice => "drawing-office",
            Self::Letterhead => "letterhead",
            Self::FieldSurvey => "field-survey",
            Self::MasteringRoom => "mastering-room",
            Self::Titanium => "titanium",
            Self::BankersLamp => "bankers-lamp",
            Self::Bindery => "bindery",
            Self::Chronometer => "chronometer",
            Self::Iris => "iris",
            Self::CanaryCopy => "canary-copy",
            Self::PencilLead => "pencil-lead",
            Self::CarbonBlack => "carbon-black",
            Self::WarmAsh => "warm-ash",
            Self::Pewter => "pewter",
            Self::PlumSmoke => "plum-smoke",
            Self::NightSignal => "night-signal",
            Self::Malachite => "malachite",
        }
    }

    pub fn from_storage_name(name: &str) -> Option<Self> {
        if name == "dos-commander" {
            return Some(Self::AmberTerminal);
        }
        Self::ALL
            .into_iter()
            .find(|theme| theme.storage_name() == name)
    }
}

/// Artwork selected for the application's window icon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum AppIcon {
    #[default]
    HarvestNavigator = 0,
    OrigamiTrail = 1,
    Interleave = 2,
    Charcoal = 3,
    Porcelain = 4,
}

impl AppIcon {
    /// Every design in Options picker order; the Windows executable embeds them in the
    /// same order.
    pub const ALL: [Self; 5] = [
        Self::HarvestNavigator,
        Self::OrigamiTrail,
        Self::Interleave,
        Self::Charcoal,
        Self::Porcelain,
    ];

    /// Position in the Options picker.
    pub const fn index(self) -> i32 {
        self as i32
    }

    /// Resolve a picker position, rejecting values outside its choices.
    pub fn from_index(index: i32) -> Option<Self> {
        Self::ALL.get(usize::try_from(index).ok()?).copied()
    }

    /// Portable identifier used in saved and exported preferences.
    pub const fn storage_name(self) -> &'static str {
        match self {
            Self::HarvestNavigator => "harvest-navigator",
            Self::OrigamiTrail => "origami-trail",
            Self::Interleave => "interleave",
            Self::Charcoal => "charcoal",
            Self::Porcelain => "porcelain",
        }
    }

    pub fn from_storage_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|icon| icon.storage_name() == name)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UiDensity {
    #[default]
    Desktop,
    Touch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WindowsShell {
    #[default]
    PowerShell,
    Cmd,
}

/// How text is fitted to the pixel grid. The renderer reads it when its window
/// is created, so a change applies after the next start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlyphFitting {
    /// Stems on whole pixel columns: the sharpest text.
    #[default]
    Fitted,
    /// Whole-pixel glyphs without horizontal fitting: slightly softer.
    Snapped,
    /// Fractional glyph positions: the smoothest, softest text.
    Subpixel,
}

impl GlyphFitting {
    pub const ALL: [Self; 3] = [Self::Fitted, Self::Snapped, Self::Subpixel];

    pub fn index(self) -> i32 {
        Self::ALL
            .iter()
            .position(|choice| *choice == self)
            .unwrap_or(0) as i32
    }

    pub fn from_index(index: i32) -> Self {
        usize::try_from(index)
            .ok()
            .and_then(|index| Self::ALL.get(index).copied())
            .unwrap_or_default()
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Fitted => "fitted",
            Self::Snapped => "snapped",
            Self::Subpixel => "subpixel",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.name() == name)
    }
}

/// How long scrolling glides: wheel notches ease to their target over the base
/// glide times this scale, and synthesised touchpad momentum decays with its time
/// constant times this scale. `Off` moves every scroll at once and adds no momentum,
/// as the system's request for less motion does. Applies at once everywhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollGlide {
    Off,
    VeryShort,
    Short,
    #[default]
    Default,
    Long,
    VeryLong,
}

impl ScrollGlide {
    /// Slider order, from no glide to the longest.
    pub const ALL: [Self; 6] = [
        Self::Off,
        Self::VeryShort,
        Self::Short,
        Self::Default,
        Self::Long,
        Self::VeryLong,
    ];

    pub fn index(self) -> i32 {
        Self::ALL
            .iter()
            .position(|choice| *choice == self)
            .unwrap_or(3) as i32
    }

    /// Out-of-range slider positions clamp to the nearest end.
    pub fn from_index(index: i32) -> Self {
        let last = Self::ALL.len() as i32 - 1;
        Self::ALL[index.clamp(0, last) as usize]
    }

    /// The stored value: the glide's length in percent of the default glide. Each
    /// step doubles it, so the range feels even.
    pub fn percent(self) -> u16 {
        match self {
            Self::Off => 0,
            Self::VeryShort => 25,
            Self::Short => 50,
            Self::Default => 100,
            Self::Long => 200,
            Self::VeryLong => 400,
        }
    }

    pub fn from_percent(percent: u16) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|choice| choice.percent() == percent)
    }

    /// Multiplier on the base glide duration and momentum time constant; 0 is off.
    pub fn scale(self) -> f32 {
        f32::from(self.percent()) / 100.0
    }
}

/// How far one mouse-wheel notch scrolls, as a share of the system's notch distance
/// (Windows: lines per notch × 100/3 px; Linux: 120 px). Only wheel notches scale:
/// one screen per notch, touchpad finger motion and keyboard scrolling keep their
/// distances. Applies at once everywhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WheelSpeed {
    VerySlow,
    Slow,
    #[default]
    Medium,
    Fast,
    VeryFast,
}

impl WheelSpeed {
    /// Slider order, from the slowest to the fastest.
    pub const ALL: [Self; 5] = [
        Self::VerySlow,
        Self::Slow,
        Self::Medium,
        Self::Fast,
        Self::VeryFast,
    ];

    pub fn index(self) -> i32 {
        Self::ALL
            .iter()
            .position(|choice| *choice == self)
            .unwrap_or(2) as i32
    }

    /// Out-of-range slider positions clamp to the nearest end.
    pub fn from_index(index: i32) -> Self {
        let last = Self::ALL.len() as i32 - 1;
        Self::ALL[index.clamp(0, last) as usize]
    }

    /// The stored value: the notch distance in percent of the system's.
    pub fn percent(self) -> u16 {
        match self {
            Self::VerySlow => 50,
            Self::Slow => 75,
            Self::Medium => 100,
            Self::Fast => 150,
            Self::VeryFast => 200,
        }
    }

    pub fn from_percent(percent: u16) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|choice| choice.percent() == percent)
    }

    /// Multiplier on the system's notch distance.
    pub fn scale(self) -> f32 {
        f32::from(self.percent()) / 100.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SizeDisplay {
    #[default]
    Readable,
    Bytes,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PanelViewMode {
    #[default]
    Detailed,
    Brief,
    Thumbnails,
}

/// When a drop opens the Copy or Move dialog before starting a transfer.
/// Overwrite and error decisions are independent of this preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DropConfirmation {
    Never,
    #[default]
    WhenAdvisable,
    Always,
}

/// Maximum admitted disk I/O in the shared backend gate. Other resource limits
/// and conservative exclusive admission can make an operation use fewer workers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiskIoConcurrency {
    #[default]
    Automatic,
    Manual(u8),
}

impl DiskIoConcurrency {
    pub const AUTOMATIC_LIMIT: u8 = 4;
    pub const MINIMUM: u8 = 1;
    pub const MAXIMUM: u8 = 32;

    pub fn validate(self) -> Result<(), &'static str> {
        match self {
            Self::Automatic => Ok(()),
            Self::Manual(limit) if (Self::MINIMUM..=Self::MAXIMUM).contains(&limit) => Ok(()),
            Self::Manual(_) => Err("Disk I/O concurrency must be between 1 and 32."),
        }
    }

    /// Resolve Automatic without clamping or accepting an invalid API value.
    pub fn effective_limit(self) -> Result<u8, &'static str> {
        self.validate()?;
        Ok(match self {
            Self::Automatic => Self::AUTOMATIC_LIMIT,
            Self::Manual(limit) => limit,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserPreferences {
    pub user_commands: Arc<Vec<crate::UserCommand>>,
    /// Accepted Make File List templates and output choices; draft edits are not saved.
    pub file_list: crate::FileListPreferences,
    /// Algorithm choices for new checksum windows; recursion is deliberately not persisted.
    pub checksum_algorithms: crate::ChecksumAlgorithms,
    pub window_geometry: Option<crate::WindowGeometry>,
    pub find: crate::FindPreferences,
    /// Normal left panel width as 1..=9999 basis points; panel zoom is transient.
    pub panel_split_basis_points: u16,
    /// Per-extension archive browsing choices; absent keys use the catalog default.
    pub archive_association_overrides: BTreeMap<String, bool>,
    /// User-defined literal suffixes mapped to an installed archive decoder format.
    pub archive_custom_extensions: BTreeMap<String, crate::ArchiveFormat>,
    pub disabled_viewer_plugins: Vec<String>,
    pub viewer_associations: Arc<crate::ViewerAssociations>,
    pub viewer: crate::ViewerPreferences,
    pub editor: crate::EditorPreferences,
    /// Accepted filename routing; Options drafts are isolated until successful persistence.
    pub file_comparators: crate::FileComparatorPreferences,
    pub dark_theme: PreferenceTheme,
    pub light_theme: PreferenceTheme,
    pub app_icon: AppIcon,
    pub density: UiDensity,
    pub windows_shell: WindowsShell,
    /// Empty selects the system default. This is a Unicode name, never a path.
    pub font_family: String,
    pub desktop_font_size: u16,
    pub touch_font_size: u16,
    pub glyph_fitting: GlyphFitting,
    /// Scrolling glide and momentum length everywhere; the system's request for
    /// less motion still turns it off.
    pub scroll_glide: ScrollGlide,
    /// How far a mouse-wheel notch scrolls, relative to the system's notch.
    pub wheel_speed: WheelSpeed,
    /// The update check: at startup or not, and whether previews are offered.
    pub updates: UpdatePreferences,
    /// Show only matching names during panel type-to-search instead of jumping.
    pub quick_search_filter: bool,
    /// List hidden entries (dot-names on Unix, the hidden attribute on Windows)
    /// in both panels and inline trees. Shown by default.
    pub show_hidden_files: bool,
    /// Show file attributes in both panels when they use Detailed view.
    pub show_attributes_column: bool,
    /// Show creation date and time in Detailed view when reported by the provider.
    pub show_creation_time_column: bool,
    /// Show the entry's file type in Detailed view.
    pub show_file_type_column: bool,
    /// Show a link's target in Detailed view when reported by the provider.
    pub show_link_target_column: bool,
    /// Show system folder shortcuts in the drives panel. Shown by default.
    pub show_system_folders: bool,
    /// Shade every other row of the panels' lists (Brief and Detailed), so that a wide
    /// row is easy to follow from its name to its size and date. On by default.
    pub striped_rows: bool,
    /// The last Select/Deselect by mask choices, reused by the next dialog.
    pub mask_selection: crate::MaskSelectionPreferences,
    /// The Compare directories dialog's last choices, reused by the next comparison.
    pub compare_directories: crate::CompareDirectoriesPreferences,
    pub size_display: SizeDisplay,
    pub disk_io_concurrency: DiskIoConcurrency,
    pub remember_command_history: bool,
    /// Verification choice from the last confirmed transfer dialog. Full SHA-256 when
    /// true (the default), or length and three 64 KiB samples otherwise.
    pub copy_checksum_verification: bool,
    /// "Preserve times and attributes" from the last confirmed transfer dialog.
    /// On by default (`TransferMetadataPolicy::PreserveTimesAndAttributes`).
    pub copy_preserve_metadata: bool,
    /// Keep the previous destination for recovery after a successful replacement.
    pub keep_replaced_files: bool,
    pub drop_confirmation: DropConfirmation,
    /// Show the review page before applying Attributes, Times and Case edits.
    pub review_metadata_changes: bool,
    /// Newest first; exact command text is unique even across different shells.
    pub command_history: Vec<CommandHistoryEntry>,
    pub bookmarks: Vec<Bookmark>,
    /// Left and right panel locations, in their displayed order.
    pub tabs: [PaneTabPreferences; 2],
    pub panel_view_modes: [PanelViewMode; 2],
    /// Preview decoding is restricted to installed helper processes; disabling cancels visible work.
    pub thumbnails_enabled: bool,
    /// Network sources require an explicit user choice independently of the master enable switch.
    pub thumbnails_network: bool,
    /// Allow previews for archive entries when preview decoding is enabled.
    pub thumbnails_archives: bool,
    /// Provider-keyed overrides shared by panel previews and custom artwork.
    pub thumbnailer_associations: Arc<crate::ThumbnailerAssociations>,
    /// Square thumbnail artwork edge in logical pixels; decoding resolves physical pixels separately.
    pub thumbnail_size: u16,
    /// Only deviations from the application shortcut catalog are persisted.
    pub shortcuts: Vec<ShortcutBinding>,
    pub panel_filters: [crate::PanelFilter; 2],
    /// Up to 100 unique, successfully applied filters, newest first.
    pub panel_filter_history: Vec<crate::PanelFilter>,
    /// Accepted edits replace this bounded shared collection atomically.
    pub filename_colors: Arc<Vec<crate::FilenameColorRule>>,
    /// Inactive Hot Paths whose locations belong to another operating system.
    /// They share identities, numbered slots and the limit with `bookmarks`.
    pub foreign_hot_paths: Vec<crate::ForeignHotPath>,
    /// Editors, custom commands, comparators and an output file whose paths belong
    /// to another operating system; kept inactive and exported unchanged.
    pub foreign_settings: Arc<Vec<crate::ForeignSetting>>,
}

/// Options › General › Updates. Both are on by default; settings from before schema 40
/// read as the defaults, so existing users get the startup check too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UpdatePreferences {
    /// Ask GitHub for a newer version shortly after startup, about once a day: at most
    /// once every 20 hours (`midnight_update::controller::STARTUP_INTERVAL`), and not
    /// while a failed check backs off or GitHub's rate limit asks to wait.
    pub check_at_startup: bool,
    /// Offer preview (pre-)releases; every release so far is a preview.
    pub previews: bool,
}

impl Default for UpdatePreferences {
    fn default() -> Self {
        Self {
            check_at_startup: true,
            previews: true,
        }
    }
}

pub const MAX_PANEL_FILTER_HISTORY: usize = 100;

pub const FONT_SIZE_MIN: u16 = 8;
pub const FONT_SIZE_MAX: u16 = 32;
pub const MAX_FONT_FAMILY_BYTES: usize = 512;
pub const DEFAULT_PANEL_SPLIT_BASIS_POINTS: u16 = 5000;
pub const DEFAULT_THUMBNAIL_SIZE: u16 = 96;
/// The Thumbnails view's size range and step (Options › Previews slider), in logical
/// pixels. A preview is decoded at up to `midnight_thumbnail_api::MAX_EDGE` device
/// pixels, which 512 reaches at a scale of 200 %.
pub const MIN_THUMBNAIL_SIZE: u16 = 48;
pub const MAX_THUMBNAIL_SIZE: u16 = 512;
pub const THUMBNAIL_SIZE_STEP: u16 = 8;
/// The sizes that settings schema 52 and earlier can hold (the former drop-down); any
/// other size is saved with schema 53.
pub const LEGACY_THUMBNAIL_SIZES: [u16; 7] = [48, 64, 72, 96, 128, 192, 256];

/// Whether `size` is a thumbnail size the slider can choose.
pub const fn valid_thumbnail_size(size: u16) -> bool {
    size >= MIN_THUMBNAIL_SIZE
        && size <= MAX_THUMBNAIL_SIZE
        && (size - MIN_THUMBNAIL_SIZE).is_multiple_of(THUMBNAIL_SIZE_STEP)
}
/// Targets in one thumbnail view request. The thumbnail host refuses a larger
/// view; the UI shares this budget between both panes.
pub const MAX_THUMBNAIL_VIEW_TARGETS: usize = 256;

impl Default for UserPreferences {
    fn default() -> Self {
        Self {
            user_commands: Arc::new(Vec::new()),
            file_list: crate::FileListPreferences::default(),
            checksum_algorithms: crate::ChecksumAlgorithms::default(),
            window_geometry: None,
            find: crate::FindPreferences::default(),
            panel_split_basis_points: DEFAULT_PANEL_SPLIT_BASIS_POINTS,
            archive_association_overrides: BTreeMap::new(),
            archive_custom_extensions: BTreeMap::new(),
            disabled_viewer_plugins: Vec::new(),
            viewer_associations: Arc::default(),
            viewer: crate::ViewerPreferences::default(),
            editor: crate::EditorPreferences::default(),
            file_comparators: crate::FileComparatorPreferences::default(),
            dark_theme: PreferenceTheme::DEFAULT_DARK,
            light_theme: PreferenceTheme::DEFAULT_LIGHT,
            app_icon: AppIcon::default(),
            density: UiDensity::default(),
            windows_shell: WindowsShell::default(),
            font_family: String::new(),
            desktop_font_size: 12,
            touch_font_size: 15,
            glyph_fitting: GlyphFitting::default(),
            scroll_glide: ScrollGlide::default(),
            wheel_speed: WheelSpeed::default(),
            updates: UpdatePreferences::default(),
            quick_search_filter: false,
            show_hidden_files: true,
            show_attributes_column: false,
            show_creation_time_column: false,
            show_file_type_column: false,
            show_link_target_column: false,
            show_system_folders: true,
            striped_rows: true,
            mask_selection: crate::MaskSelectionPreferences::default(),
            compare_directories: crate::CompareDirectoriesPreferences::default(),
            size_display: SizeDisplay::default(),
            disk_io_concurrency: DiskIoConcurrency::default(),
            remember_command_history: true,
            copy_checksum_verification: true,
            copy_preserve_metadata: true,
            keep_replaced_files: false,
            drop_confirmation: DropConfirmation::default(),
            review_metadata_changes: true,
            command_history: Vec::new(),
            bookmarks: Vec::new(),
            tabs: Default::default(),
            panel_view_modes: Default::default(),
            thumbnails_enabled: true,
            thumbnails_network: false,
            thumbnails_archives: true,
            thumbnailer_associations: Arc::default(),
            thumbnail_size: DEFAULT_THUMBNAIL_SIZE,
            shortcuts: Vec::new(),
            panel_filters: Default::default(),
            panel_filter_history: Vec::new(),
            filename_colors: crate::default_filename_colors().into(),
            foreign_hot_paths: Vec::new(),
            foreign_settings: Arc::default(),
        }
    }
}

impl UserPreferences {
    /// Whether a known canonical extension opens inside the file manager.
    pub fn archive_association_enabled(&self, extension: &str) -> bool {
        crate::ARCHIVE_ASSOCIATIONS
            .iter()
            .find(|association| association.extension == extension)
            .is_some_and(|association| {
                self.archive_association_overrides
                    .get(extension)
                    .copied()
                    .unwrap_or(association.enabled_by_default)
            })
    }

    /// Merge legacy duplicate native paths in saved order without filesystem IO.
    /// Keep the first raw path, identity and name, recovering a later slot only
    /// when the retained entry has none. Path equality never folds case or text.
    /// Saved files never held more than `MAX_BOOKMARKS` records. A larger (damaged
    /// or hand-edited) list beyond a small duplicate allowance is left unchanged for
    /// `validate` to reject, instead of being merged with pairwise comparisons.
    pub fn deduplicate_bookmarks(&mut self) -> bool {
        if self.bookmarks.len() > MAX_MERGED_BOOKMARK_RECORDS {
            return false;
        }
        let mut unique: Vec<Bookmark> = Vec::with_capacity(self.bookmarks.len());
        let mut changed = false;
        for bookmark in self.bookmarks.drain(..) {
            if let Some(existing) = unique.iter_mut().find(|old| old.same_location(&bookmark)) {
                if existing.slot.is_none() {
                    existing.slot = bookmark.slot;
                }
                changed = true;
            } else {
                unique.push(bookmark);
            }
        }
        self.bookmarks = unique;
        changed
    }

    /// Hot Paths are numbered by their place: the first ten, this system's paths before
    /// another system's inactive ones, have 1–9 and 0 (slot 10), the rest none. True when
    /// a number changed.
    pub fn number_hot_paths(&mut self) -> bool {
        let mut changed = false;
        let slots = self
            .bookmarks
            .iter_mut()
            .map(|bookmark| &mut bookmark.slot)
            .chain(self.foreign_hot_paths.iter_mut().map(|path| &mut path.slot));
        for (index, slot) in slots.enumerate() {
            let numbered = u8::try_from(index + 1).ok().filter(|number| *number <= 10);
            if *slot != numbered {
                *slot = numbered;
                changed = true;
            }
        }
        changed
    }

    /// Settings saved before numbers followed the place, or written by hand, keep each
    /// path's number where they can: the paths are put in the order of their numbers
    /// (unnumbered ones after, in their saved order), then numbered by place. A file
    /// whose numbers already follow the order is left unchanged. True when it changed.
    pub fn order_hot_paths_by_number(&mut self) -> bool {
        let key = |slot: Option<u8>| slot.unwrap_or(u8::MAX);
        let before: Vec<_> = self
            .bookmarks
            .iter()
            .map(|bookmark| bookmark.id)
            .chain(self.foreign_hot_paths.iter().map(|path| path.id))
            .collect();
        self.bookmarks.sort_by_key(|bookmark| key(bookmark.slot));
        self.foreign_hot_paths.sort_by_key(|path| key(path.slot));
        let after = self
            .bookmarks
            .iter()
            .map(|bookmark| bookmark.id)
            .chain(self.foreign_hot_paths.iter().map(|path| path.id));
        let reordered = before.into_iter().ne(after);
        self.number_hot_paths() || reordered
    }

    pub fn validate(&self) -> Result<(), FsError> {
        self.file_comparators.validate().map_err(FsError::from)?;
        ShortcutMap::with_user_commands(&self.shortcuts, &self.user_commands).map_err(
            |message| {
                FsError::from_io(
                    "validate preferences",
                    std::path::Path::new(""),
                    std::io::Error::new(std::io::ErrorKind::InvalidInput, message),
                )
            },
        )?;
        let message = if self.font_family.len() > MAX_FONT_FAMILY_BYTES {
            Some("Font family exceeds 512 UTF-8 bytes.")
        } else if self.font_family.chars().any(char::is_control) {
            Some("Font family cannot contain control characters.")
        } else if !(FONT_SIZE_MIN..=FONT_SIZE_MAX).contains(&self.desktop_font_size)
            || !(FONT_SIZE_MIN..=FONT_SIZE_MAX).contains(&self.touch_font_size)
        {
            Some("Font size must be between 8 and 32 logical pixels.")
        } else {
            None
        };
        let mut message = message;
        if self.dark_theme.is_light() || !self.light_theme.is_light() {
            message = Some("Dark and light themes must match their respective OS appearances.");
        }

        if let Err(error) = self.disk_io_concurrency.validate() {
            message = Some(error);
        }
        if let Err(error) = self.file_list.validate() {
            message = Some(error);
        }
        if let Err(error) = self.find.validate() {
            message = Some(error);
        }
        if !valid_thumbnail_size(self.thumbnail_size) {
            message =
                Some("Thumbnail size must be 48 to 512 logical pixels, in steps of 8 pixels.");
        }
        if !(1..10_000).contains(&self.panel_split_basis_points) {
            message = Some("Panel split must be between 1 and 9999 basis points.");
        }
        if let Err(error) = self.viewer.validate() {
            message = Some(error);
        }
        if let Err(error) =
            crate::validate_archive_custom_extensions(&self.archive_custom_extensions)
        {
            message = Some(error);
        }
        if let Some(geometry) = &self.window_geometry
            && let Err(error) = geometry.validate()
        {
            message = Some(error);
        }
        if self.archive_association_overrides.keys().any(|extension| {
            !crate::ARCHIVE_ASSOCIATIONS
                .iter()
                .any(|association| association.extension == extension)
        }) {
            message = Some(
                "Archive associations must use known lowercase extensions without a leading dot.",
            );
        }
        if let Err(error) = self.viewer_associations.validate() {
            message = Some(error);
        }
        if let Err(error) = self.thumbnailer_associations.validate() {
            message = Some(error);
        }
        if let Err(error) = crate::validate_disabled_viewers(&self.disabled_viewer_plugins) {
            message = Some(error);
        }
        if let Err(error) = self.editor.validate() {
            message = Some(error);
        }
        if self.panel_filter_history.len() > MAX_PANEL_FILTER_HISTORY {
            message = Some("At most 100 filter history entries can be saved.");
        }
        for (index, filter) in self.panel_filter_history.iter().enumerate() {
            if !filter.enabled
                || filter.expression.trim().is_empty()
                || self.panel_filter_history[..index].contains(filter)
            {
                message = Some("Filter history entries must be nonempty, enabled and unique.");
            }
        }
        for filter in self.panel_filters.iter().chain(&self.panel_filter_history) {
            if let Err(error) = filter.validate_bounds() {
                message = Some(error);
            }
        }
        if let Err(error) = self.mask_selection.validate() {
            message = Some(error);
        }
        if let Err(error) = self.compare_directories.validate() {
            message = Some(error);
        }
        if let Err(error) = crate::validate_filename_colors(&self.filename_colors) {
            message = Some(error);
        }
        for tabs in &self.tabs {
            if let Err(error) = tabs.validate() {
                message = Some(error);
                break;
            }
        }
        if let Err(error) = validate_command_history(&self.command_history) {
            message = Some(error);
        }
        if self.bookmarks.len() > MAX_BOOKMARKS {
            // Report the bound before the pairwise location checks below.
            message = Some("At most 64 bookmarks can be saved.");
        } else if let Err(error) = validate_bookmarks(&self.bookmarks) {
            message = Some(error);
        } else if let Err(error) = crate::foreign_settings::validate_foreign(self) {
            message = Some(error);
        }
        match message {
            Some(message) => Err(FsError::from_io(
                "validate preferences",
                std::path::Path::new(""),
                std::io::Error::new(std::io::ErrorKind::InvalidInput, message),
            )),
            None => Ok(()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct PreferencesRevision(pub u64);

pub trait SettingsService: Send + Sync + 'static {
    /// Enumerate installed family names on a backend worker, never on the UI.
    fn font_families(&self) -> Result<Vec<String>, FsError> {
        Ok(Vec::new())
    }
    /// Load bounded, versioned settings; absence means the defaults.
    fn load_preferences(&self) -> Result<UserPreferences, FsError>;
    /// Publish settings atomically; no truncation of the existing file on failure.
    fn save_preferences(&self, preferences: UserPreferences) -> Result<(), FsError>;
    /// Load structurally valid raw settings for the serialized backend acceptance worker.
    /// Comparator pattern semantics are not accepted until that worker compiles changed rules.
    fn load_preferences_for_acceptance(&self) -> Result<UserPreferences, FsError>;
    /// Persist with borrowed comparator validation evidence; reject mismatched raw values
    /// before writing. Production adapters must not recompile unchanged comparator patterns.
    fn save_preferences_prepared(
        &self,
        preferences: UserPreferences,
        comparators: crate::ComparatorValidationProof<'_>,
    ) -> Result<(), FsError>;
    /// Keys of notices dismissed for good, stored beside the preferences but outside their
    /// versioned schema. Adapters without such a store remember nothing.
    fn load_dismissed_notices(&self) -> Result<Vec<String>, FsError> {
        Ok(Vec::new())
    }
    /// Replace the dismissed notice keys.
    fn save_dismissed_notices(&self, _keys: &[String]) -> Result<(), FsError> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "hot_path_number_tests.rs"]
mod hot_path_number_tests;

#[cfg(test)]
mod scroll_glide_tests {
    use super::{ScrollGlide, UserPreferences};

    #[test]
    fn the_default_glide_is_todays_and_each_step_doubles_it() {
        assert_eq!(
            UserPreferences::default().scroll_glide,
            ScrollGlide::Default
        );
        assert_eq!(ScrollGlide::default().scale(), 1.0);
        assert_eq!(ScrollGlide::Off.scale(), 0.0);
        let scales: Vec<f32> = ScrollGlide::ALL[1..]
            .iter()
            .map(|glide| glide.scale())
            .collect();
        assert_eq!(scales, [0.25, 0.5, 1.0, 2.0, 4.0]);
    }

    #[test]
    fn slider_positions_and_stored_percentages_round_trip() {
        for (index, glide) in ScrollGlide::ALL.into_iter().enumerate() {
            assert_eq!(glide.index(), index as i32);
            assert_eq!(ScrollGlide::from_index(index as i32), glide);
            assert_eq!(ScrollGlide::from_percent(glide.percent()), Some(glide));
        }
        assert_eq!(ScrollGlide::from_index(-1), ScrollGlide::Off);
        assert_eq!(ScrollGlide::from_index(99), ScrollGlide::VeryLong);
        for percent in [1, 99, 101, 150, 401, u16::MAX] {
            assert_eq!(ScrollGlide::from_percent(percent), None, "{percent}");
        }
    }
}

#[cfg(test)]
mod wheel_speed_tests {
    use super::{UserPreferences, WheelSpeed};

    #[test]
    fn the_default_speed_is_the_systems_notch() {
        assert_eq!(UserPreferences::default().wheel_speed, WheelSpeed::Medium);
        assert_eq!(WheelSpeed::default().scale(), 1.0);
        let scales: Vec<f32> = WheelSpeed::ALL.iter().map(|speed| speed.scale()).collect();
        assert_eq!(scales, [0.5, 0.75, 1.0, 1.5, 2.0]);
    }

    #[test]
    fn slider_positions_and_stored_percentages_round_trip() {
        for (index, speed) in WheelSpeed::ALL.into_iter().enumerate() {
            assert_eq!(speed.index(), index as i32);
            assert_eq!(WheelSpeed::from_index(index as i32), speed);
            assert_eq!(WheelSpeed::from_percent(speed.percent()), Some(speed));
        }
        assert_eq!(WheelSpeed::from_index(-1), WheelSpeed::VerySlow);
        assert_eq!(WheelSpeed::from_index(99), WheelSpeed::VeryFast);
        for percent in [0, 25, 49, 101, 125, 400, u16::MAX] {
            assert_eq!(WheelSpeed::from_percent(percent), None, "{percent}");
        }
    }
}
