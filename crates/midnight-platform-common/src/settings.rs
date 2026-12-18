//! Portable preferences codec and atomic publication; native adapters own path/security policy.
use midnight_core::{
    AppIcon, Bookmark, BookmarkId, CommandHistoryEntry, DiskIoConcurrency, DropConfirmation,
    PaneTabPreferences, PanelViewMode, PreferenceTheme, ShellFlavor, ShortcutBinding, SizeDisplay,
    UiDensity, UserPreferences, WindowsShell,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read},
};

mod archive_associations;
mod archive_extensions;
mod checksums;
mod editor_rules;
mod exchange;
pub use exchange::{decode_settings_file, encode_settings_file};
mod file_comparators;
mod file_list;
mod find;
mod foreign;
mod strict_map;
mod thumbnailer_associations;
mod updates;
mod user_commands;
mod viewer_associations;
mod viewers;
use user_commands::StoredUserCommand;
mod filename_colors;
use archive_associations::StoredArchiveAssociations;
use archive_extensions::StoredArchiveExtensions;
use filename_colors::StoredFilenameColor;
pub mod dismissed_notices;
mod window_geometry;
use window_geometry::StoredWindowGeometry;
mod native_path;
use native_path::NativePath;
mod publication;
pub use publication::publish_atomic;
#[cfg(test)]
mod app_icon_tests;
#[cfg(test)]
mod archives_tests;
#[cfg(test)]
mod attributes_column_tests;
#[cfg(test)]
mod compare_directories_tests;
#[cfg(test)]
mod comparison_text_tests;
#[cfg(test)]
mod copy_metadata_tests;
#[cfg(test)]
mod detailed_columns_tests;
#[cfg(test)]
mod document_layout_tests;
#[cfg(test)]
mod file_list_tests;
#[cfg(test)]
mod find_tests;
#[cfg(test)]
mod markdown_width_tests;
#[cfg(test)]
mod metadata_review_tests;
#[cfg(test)]
mod panel_rows_tests;
#[cfg(test)]
mod panel_visibility_tests;
#[cfg(test)]
mod previews_tests;
#[cfg(test)]
mod recovery_tests;
#[cfg(test)]
mod scroll_glide_tests;
#[cfg(test)]
mod shortcuts_tests;
#[cfg(test)]
mod updates_tests;
#[cfg(test)]
mod user_command_output_tests;
#[cfg(test)]
mod wheel_speed_tests;

/// An aggregate storage bound, never a native path length restriction.
pub const MAX_PREFERENCES_BYTES: usize = 4 * 1024 * 1024;
const CURRENT_PREFERENCES_VERSION: u32 = 56;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredPreferences {
    version: u32,
    /// Schema 46: the Compare directories dialog's last choices, written only when
    /// they differ from the defaults.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    compare_directories: Option<StoredCompareDirectories>,
    /// Schema 44: application icon, omitted for the default Harvest Navigator artwork.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    app_icon: Option<String>,
    /// Schema 37: the scrolling glide in percent of the default glide.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    scroll_glide: Option<u16>,
    /// Schema 38: the mouse-wheel notch distance in percent of the system's.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    wheel_speed: Option<u16>,
    /// Schema 40: the update check choices, written only when one of them is off.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    updates: Option<updates::StoredUpdates>,
    /// Schema 41: Find's accepted mask history and modeless window placement.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    find: Option<find::StoredFindPreferences>,
    /// Schema 43: Remembered choice for Preserve times and attributes,
    /// written only when it is off (the default is on).
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    copy_preserve_metadata: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    show_hidden_files: Option<bool>,
    /// Schema 50: the Detailed view's Attributes column, written only when shown.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    show_attributes_column: Option<bool>,
    /// Schema 51: system folders in the drives panel, written only when hidden.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    show_system_folders: Option<bool>,
    /// Schema 52: additional Detailed view columns, written only when shown.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    show_creation_time_column: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    show_file_type_column: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    show_link_target_column: Option<bool>,
    /// Schema 53: plain panel rows, written only when every other row is not shaded.
    /// Schema 53 also holds a thumbnail size outside `LEGACY_THUMBNAIL_SIZES`.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    striped_rows: Option<bool>,
    /// Schema 54 stores the review preference only when disabled.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    review_metadata_changes: Option<bool>,
    /// Schema 55 stores recovery of replaced files only when enabled.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    keep_replaced_files: Option<bool>,
    /// Schema 56 omits the default confirmation policy.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    drop_confirmation: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    mask_selection: Option<StoredMaskSelection>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    file_comparators: Option<file_comparators::StoredFileComparators>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    thumbnailer_associations: Option<thumbnailer_associations::StoredAssociations>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    disk_io_concurrency: Option<StoredDiskIoConcurrency>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    viewer_associations: Option<viewer_associations::StoredAssociations>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    file_list: Option<file_list::StoredFileListPreferences>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    thumbnail_size: Option<u16>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    glyph_fitting: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    user_commands: Option<Vec<StoredUserCommand>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    checksum_algorithms: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    window_geometry: Option<StoredWindowGeometry>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    panel_split_basis_points: Option<u16>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    filename_colors: Option<Vec<StoredFilenameColor>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    archive_association_overrides: Option<StoredArchiveAssociations>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    archive_custom_extensions: Option<StoredArchiveExtensions>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    previews: Option<StoredPreviews>,
    #[serde(default, deserialize_with = "present")]
    disabled_viewer_plugins: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    viewer: Option<viewers::StoredViewerPreferences>,
    #[serde(default, deserialize_with = "present")]
    editor: Option<StoredEditor>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    theme: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    dark_theme: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    light_theme: Option<String>,
    density: String,
    #[serde(default = "default_windows_shell")]
    windows_shell: String,
    #[serde(default, deserialize_with = "present")]
    font_family: Option<String>,
    #[serde(default, deserialize_with = "present")]
    desktop_font_size: Option<u16>,
    #[serde(default, deserialize_with = "present")]
    touch_font_size: Option<u16>,
    #[serde(default, deserialize_with = "present")]
    bookmarks: Option<Vec<StoredBookmark>>,
    #[serde(default, deserialize_with = "present")]
    quick_search_filter: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    size_display: Option<String>,
    #[serde(default, deserialize_with = "present")]
    remember_command_history: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    copy_checksum_verification: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    command_history: Option<Vec<StoredCommandHistory>>,
    #[serde(default, deserialize_with = "present")]
    tabs: Option<[StoredPaneTabs; 2]>,
    #[serde(default, deserialize_with = "present")]
    panel_view_modes: Option<[String; 2]>,
    #[serde(default, deserialize_with = "present")]
    shortcuts: Option<Vec<StoredShortcut>>,
    #[serde(default, deserialize_with = "present")]
    panel_filters: Option<[StoredPanelFilter; 2]>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    panel_filter_history: Option<Vec<StoredPanelFilter>>,
}

/// Schema 46: the Compare directories dialog's choices, by the dialog's names.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredCompareDirectories {
    size: bool,
    time: bool,
    tolerance_seconds: u32,
    ignore_daylight_saving: bool,
    attributes: bool,
    content: bool,
    subfolders: bool,
    folder_attributes: bool,
    one_sided_folders: bool,
    exact_case: bool,
    ignore_files: bool,
    ignore_files_masks: String,
    ignore_folders: bool,
    ignore_folders_masks: String,
}

impl From<&midnight_core::CompareDirectoriesPreferences> for StoredCompareDirectories {
    fn from(choices: &midnight_core::CompareDirectoriesPreferences) -> Self {
        Self {
            size: choices.by_size,
            time: choices.by_modified,
            tolerance_seconds: choices.time_tolerance_seconds,
            ignore_daylight_saving: choices.ignore_dst_shifts,
            attributes: choices.by_attributes,
            content: choices.by_content,
            subfolders: choices.recursive,
            folder_attributes: choices.subfolder_attributes,
            one_sided_folders: choices.unmatched_directories,
            exact_case: choices.case_sensitive,
            ignore_files: choices.ignore_files,
            ignore_files_masks: choices.ignore_files_masks.clone(),
            ignore_folders: choices.ignore_folders,
            ignore_folders_masks: choices.ignore_folders_masks.clone(),
        }
    }
}

impl From<StoredCompareDirectories> for midnight_core::CompareDirectoriesPreferences {
    fn from(stored: StoredCompareDirectories) -> Self {
        Self {
            by_size: stored.size,
            by_modified: stored.time,
            time_tolerance_seconds: stored.tolerance_seconds,
            ignore_dst_shifts: stored.ignore_daylight_saving,
            by_attributes: stored.attributes,
            by_content: stored.content,
            recursive: stored.subfolders,
            subfolder_attributes: stored.folder_attributes,
            unmatched_directories: stored.one_sided_folders,
            case_sensitive: stored.exact_case,
            ignore_files: stored.ignore_files,
            ignore_files_masks: stored.ignore_files_masks,
            ignore_folders: stored.ignore_folders,
            ignore_folders_masks: stored.ignore_folders_masks,
        }
    }
}

/// Schema 35: the last Select/Deselect by mask choices.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredMaskSelection {
    pattern: String,
    folders: bool,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    mode: Option<StoredFilterMode>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    case_sensitive: Option<bool>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum StoredFilterMode {
    Masks,
    Regex,
    Expression,
}

impl From<StoredFilterMode> for midnight_core::FilterMode {
    fn from(mode: StoredFilterMode) -> Self {
        match mode {
            StoredFilterMode::Masks => Self::Masks,
            StoredFilterMode::Regex => Self::Regex,
            StoredFilterMode::Expression => Self::Expression,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
enum StoredDiskIoConcurrency {
    Automatic {},
    Manual { limit: u8 },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredPreviews {
    enabled: bool,
    network: bool,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    archives: Option<bool>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredEditor {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    rules: Option<Vec<editor_rules::StoredEditorRule>>,
    executable: Option<NativePath>,
    arguments: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredPanelFilter {
    enabled: bool,
    mode: String,
    expression: String,
    case_sensitive: bool,
}

impl From<midnight_core::PanelFilter> for StoredPanelFilter {
    fn from(filter: midnight_core::PanelFilter) -> Self {
        Self {
            enabled: filter.enabled,
            mode: match filter.mode {
                midnight_core::FilterMode::Masks => "masks",
                midnight_core::FilterMode::Regex => "regex",
                midnight_core::FilterMode::Expression => "expression",
            }
            .into(),
            expression: filter.expression,
            case_sensitive: filter.case_sensitive,
        }
    }
}

impl StoredPanelFilter {
    fn into_filter(self, version: u32) -> io::Result<midnight_core::PanelFilter> {
        let filter = midnight_core::PanelFilter {
            enabled: self.enabled,
            mode: match self.mode.as_str() {
                "masks" => midnight_core::FilterMode::Masks,
                "regex" => midnight_core::FilterMode::Regex,
                "expression" if version >= 18 => midnight_core::FilterMode::Expression,
                _ => return Err(invalid("unknown panel filter mode")),
            },
            expression: self.expression,
            case_sensitive: self.case_sensitive,
        };
        crate::filter::CompiledPanelFilter::new(&filter).map_err(|error| invalid(error.message))?;
        Ok(filter)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredShortcut {
    action: String,
    keys: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredPaneTabs {
    paths: Vec<NativePath>,
    active: usize,
    #[serde(
        default,
        deserialize_with = "strict_map::unique",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    archives: std::collections::BTreeMap<usize, StoredArchiveAddress>,
    #[serde(
        default,
        deserialize_with = "strict_map::unique",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    networks: std::collections::BTreeMap<usize, StoredNetworkAddress>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredNetworkAddress {
    version: u32,
    provider: String,
    opaque: Vec<u8>,
    display: String,
}
impl StoredNetworkAddress {
    fn into_address(self) -> io::Result<midnight_core::NetworkAddress> {
        if self.version != 1 {
            return Err(invalid("Unsupported network address version"));
        }
        let address = midnight_core::NetworkAddress {
            provider: self.provider,
            opaque: self.opaque.into(),
            display: self.display,
        };
        address.validate().map_err(invalid)?;
        Ok(address)
    }
    fn from_address(address: midnight_core::NetworkAddress) -> Self {
        Self {
            version: 1,
            provider: address.provider,
            opaque: address.opaque.to_vec(),
            display: address.display,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredArchiveAddress {
    version: u32,
    provider: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    format: Option<String>,
    container: NativePath,
    source_version: Vec<u8>,
    components: Vec<Vec<u8>>,
    /// Address version 3 (schema 42): archives inside the archive, the outermost first.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    nested: Option<Vec<StoredNestedArchive>>,
}

/// An archive opened from a member of the enclosing archive's folder: the member's raw
/// name, its decoder and the folders inside it. Display text is never stored.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredNestedArchive {
    member: Vec<u8>,
    format: String,
    components: Vec<Vec<u8>>,
}

impl StoredArchiveAddress {
    /// Whether this address names archives inside the archive (schema 42).
    fn nested(&self) -> bool {
        self.nested.is_some()
    }
    fn into_address(self) -> io::Result<midnight_core::ArchiveAddress> {
        let decoder = |id: &str| {
            midnight_core::ArchiveFormat::from_id(id)
                .ok_or_else(|| invalid("unknown archive address decoder"))
        };
        let (format, nested) = match (self.version, self.format, self.nested) {
            (1, None, None) => (None, Vec::new()),
            (2, Some(id), None) => (Some(decoder(&id)?), Vec::new()),
            (3, Some(id), Some(nested)) if !nested.is_empty() => (
                Some(decoder(&id)?),
                nested
                    .into_iter()
                    .map(|level| {
                        Ok(midnight_core::NestedArchiveAddress {
                            member: level.member,
                            format: decoder(&level.format)?,
                            components: level.components,
                        })
                    })
                    .collect::<io::Result<_>>()?,
            ),
            _ => return Err(invalid("unsupported archive address version or decoder")),
        };
        let address = midnight_core::ArchiveAddress {
            provider: self.provider,
            format,
            container: self.container.into_path()?,
            source_version: self.source_version,
            components: self.components,
            nested,
        };
        address.validate().map_err(invalid)?;
        Ok(address)
    }
    fn from_address(address: midnight_core::ArchiveAddress) -> Self {
        // A legacy address without a decoder never names archives inside it.
        let nested = (!address.nested.is_empty() && address.format.is_some()).then(|| {
            address
                .nested
                .into_iter()
                .map(|level| StoredNestedArchive {
                    member: level.member,
                    format: level.format.id().to_owned(),
                    components: level.components,
                })
                .collect()
        });
        Self {
            version: match (&nested, address.format) {
                (Some(_), _) => 3,
                (None, Some(_)) => 2,
                (None, None) => 1,
            },
            provider: address.provider,
            format: address.format.map(|format| format.id().to_owned()),
            container: NativePath::from_path(address.container),
            source_version: address.source_version,
            components: address.components,
            nested,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredCommandHistory {
    command: String,
    shell: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredBookmark {
    id: u64,
    name: String,
    path: NativePath,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    archive: Option<StoredArchiveAddress>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    network: Option<StoredNetworkAddress>,
    slot: Option<u8>,
}

fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

fn default_windows_shell() -> String {
    "powershell".into()
}

fn invalid(message: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub fn decode_preferences(bytes: &[u8]) -> io::Result<UserPreferences> {
    decode_preferences_impl(bytes, true).map(|decoded| decoded.preferences)
}

/// Decode bounded settings without compiling comparator rules, for a caller that compiles
/// changed rules itself before publishing or acknowledging them (today the comparator
/// persistence tests' serialized settings worker). All structural/raw validation and
/// existing unrelated validation still run here.
pub fn decode_preferences_for_acceptance(bytes: &[u8]) -> io::Result<UserPreferences> {
    decode_preferences_impl(bytes, false).map(|decoded| decoded.preferences)
}

/// Settings of another system are kept inactive or, for tabs, left out; the
/// result says how many tabs and command key bindings were left out.
fn decode_preferences_impl(
    bytes: &[u8],
    compile_comparators: bool,
) -> io::Result<midnight_core::ImportedPreferences> {
    if bytes.len() > MAX_PREFERENCES_BYTES {
        return Err(invalid("preferences exceed 4 MiB"));
    }
    let stored: StoredPreferences = serde_json::from_slice(bytes).map_err(invalid)?;
    if !(1..=CURRENT_PREFERENCES_VERSION).contains(&stored.version) {
        return Err(invalid("unsupported preferences version"));
    }
    // Two independently published version-31 schemas added different fields.
    // Their shapes identify the legacy branch. Versions 32 and later require both.
    let archive_preview_present = stored
        .previews
        .as_ref()
        .is_some_and(|previews| previews.archives.is_some());
    match (
        stored.version,
        stored.disk_io_concurrency.is_some(),
        archive_preview_present,
    ) {
        (1..=30, false, false)
        | (31, true, false)
        | (31, false, true)
        | (32..=CURRENT_PREFERENCES_VERSION, true, true) => {}
        _ => {
            return Err(invalid(
                "missing or unexpected versioned preference extensions",
            ));
        }
    }
    if stored.version == 34
        && stored.glyph_fitting.is_none()
        && stored.thumbnailer_associations.is_none()
    {
        return Err(invalid("missing schema 34 preferences"));
    }
    // Version 35 is written only for a hidden-files or mask choice; schema 34
    // fields stay optional in it.
    if stored.version == 35 && stored.show_hidden_files.is_none() && stored.mask_selection.is_none()
    {
        return Err(invalid("missing schema 35 preferences"));
    }
    // Version 36 is written only for a PDF layout choice; schema 35 fields stay optional.
    if stored.version == 36
        && !stored
            .viewer
            .as_ref()
            .is_some_and(viewers::StoredViewerPreferences::has_document_layout)
    {
        return Err(invalid("missing schema 36 preferences"));
    }
    // Version 47 is written only for the text comparator's size, line endings or syntax
    // colours; schema 46 fields stay optional in it.
    if stored.version == 47
        && !stored
            .viewer
            .as_ref()
            .is_some_and(viewers::StoredViewerPreferences::has_comparison_text)
    {
        return Err(invalid("missing schema 47 preferences"));
    }
    // Version 48 is written only for Markdown's full width; schema 47 fields stay
    // optional in it.
    if stored.version == 48
        && !stored
            .viewer
            .as_ref()
            .is_some_and(viewers::StoredViewerPreferences::has_markdown_full_width)
    {
        return Err(invalid("missing schema 48 preferences"));
    }
    // Version 37 is written only for a scrolling glide choice; schema 36 fields stay
    // optional in it.
    if stored.version == 37 && stored.scroll_glide.is_none() {
        return Err(invalid("missing schema 37 preferences"));
    }
    // Version 38 is written only for a wheel speed choice; schema 37 fields stay optional.
    if stored.version == 38 && stored.wheel_speed.is_none() {
        return Err(invalid("missing schema 38 preferences"));
    }
    let updates = updates::decode(stored.version, stored.updates)?;
    let wheel_speed = match (stored.version, stored.wheel_speed) {
        (1..=CURRENT_PREFERENCES_VERSION, None) => midnight_core::WheelSpeed::default(),
        (38..=CURRENT_PREFERENCES_VERSION, Some(percent)) => {
            midnight_core::WheelSpeed::from_percent(percent)
                .ok_or_else(|| invalid("unknown wheel speed"))?
        }
        _ => return Err(invalid("unexpected wheel speed")),
    };
    let scroll_glide = match (stored.version, stored.scroll_glide) {
        (1..=CURRENT_PREFERENCES_VERSION, None) => midnight_core::ScrollGlide::default(),
        (37..=CURRENT_PREFERENCES_VERSION, Some(percent)) => {
            midnight_core::ScrollGlide::from_percent(percent)
                .ok_or_else(|| invalid("unknown scrolling glide"))?
        }
        _ => return Err(invalid("unexpected scrolling glide")),
    };
    let glyph_fitting = match (stored.version, stored.glyph_fitting.as_deref()) {
        (1..=CURRENT_PREFERENCES_VERSION, None) => midnight_core::GlyphFitting::default(),
        (34..=CURRENT_PREFERENCES_VERSION, Some(name)) => {
            midnight_core::GlyphFitting::from_name(name)
                .ok_or_else(|| invalid("unknown glyph fitting"))?
        }
        _ => return Err(invalid("unexpected glyph fitting")),
    };
    let show_hidden_files = match (stored.version, stored.show_hidden_files) {
        (1..=CURRENT_PREFERENCES_VERSION, None) => true,
        (35..=CURRENT_PREFERENCES_VERSION, Some(show)) => show,
        _ => return Err(invalid("unexpected hidden files preference")),
    };
    let extended_selection = stored
        .mask_selection
        .as_ref()
        .is_some_and(|selection| selection.mode.is_some() || selection.case_sensitive.is_some());
    if matches!(
        (stored.version, extended_selection),
        (..=48, true) | (49, false)
    ) {
        return Err(invalid(
            "missing or unexpected schema 49 selection preferences",
        ));
    }
    let show_attributes_column = match (stored.version, stored.show_attributes_column) {
        (50, None) => return Err(invalid("missing schema 50 preferences")),
        (_, None) => false,
        (50.., Some(true)) => true,
        _ => return Err(invalid("unexpected Attributes column preference")),
    };
    let show_system_folders = match (stored.version, stored.show_system_folders) {
        (51, None) => return Err(invalid("missing schema 51 preferences")),
        (_, None) => true,
        (51.., Some(false)) => false,
        _ => return Err(invalid("unexpected system folders preference")),
    };
    let extra_columns = [
        stored.show_creation_time_column,
        stored.show_file_type_column,
        stored.show_link_target_column,
    ];
    if extra_columns.contains(&Some(false))
        || matches!(
            (stored.version, extra_columns.contains(&Some(true))),
            (..=51, true) | (52, false)
        )
    {
        return Err(invalid(
            "missing or unexpected Detailed view column preferences",
        ));
    }
    let [
        show_creation_time_column,
        show_file_type_column,
        show_link_target_column,
    ] = extra_columns.map(Option::unwrap_or_default);
    let striped_rows = match (stored.version, stored.striped_rows) {
        (_, None) => true,
        (53.., Some(false)) => false,
        _ => return Err(invalid("unexpected striped rows preference")),
    };
    let review_metadata_changes = match (stored.version, stored.review_metadata_changes) {
        (54, None) => return Err(invalid("missing schema 54 preferences")),
        (_, None) => true,
        (54.., Some(false)) => false,
        _ => return Err(invalid("unexpected metadata review preference")),
    };
    let keep_replaced_files = match (stored.version, stored.keep_replaced_files) {
        (55, None) => return Err(invalid("missing schema 55 preferences")),
        (_, None) => false,
        (55.., Some(true)) => true,
        _ => return Err(invalid("unexpected file recovery preference")),
    };
    let drop_confirmation = match (stored.version, stored.drop_confirmation.as_deref()) {
        (56, None) => return Err(invalid("missing schema 56 preferences")),
        (_, None) => DropConfirmation::WhenAdvisable,
        (56.., Some("always")) => DropConfirmation::Always,
        (56.., Some("never")) => DropConfirmation::Never,
        _ => return Err(invalid("unexpected drop confirmation preference")),
    };
    let mask_selection = match (stored.version, stored.mask_selection) {
        (1..=CURRENT_PREFERENCES_VERSION, None) => {
            midnight_core::MaskSelectionPreferences::default()
        }
        (35..=CURRENT_PREFERENCES_VERSION, Some(mask)) => midnight_core::MaskSelectionPreferences {
            mode: mask.mode.map(Into::into).unwrap_or_default(),
            case_sensitive: mask.case_sensitive.unwrap_or(false),
            pattern: mask.pattern,
            folders: mask.folders,
        },
        _ => return Err(invalid("unexpected selection mask preference")),
    };
    // Older files read as the dialog's defaults. Version 46 is written only for
    // these choices.
    let compare_directories = match (stored.version, stored.compare_directories) {
        (46, None) => return Err(invalid("missing schema 46 preferences")),
        (1..=CURRENT_PREFERENCES_VERSION, None) => {
            midnight_core::CompareDirectoriesPreferences::default()
        }
        (46..=CURRENT_PREFERENCES_VERSION, Some(choices)) => choices.into(),
        _ => return Err(invalid("unexpected Compare directories preference")),
    };
    let thumbnail_size = match (stored.version, stored.thumbnail_size) {
        (1..=24, None) => midnight_core::DEFAULT_THUMBNAIL_SIZE,
        (25..=CURRENT_PREFERENCES_VERSION, Some(size)) => size,
        _ => return Err(invalid("missing or unexpected thumbnail size")),
    };
    // Schema 53 holds plain rows or a thumbnail size the former drop-down did not offer;
    // an earlier schema holds neither. A size off the slider's grid is left to
    // `validate`, which names the allowed sizes.
    let schema_53 = !striped_rows
        || (midnight_core::valid_thumbnail_size(thumbnail_size)
            && !midnight_core::LEGACY_THUMBNAIL_SIZES.contains(&thumbnail_size));
    match (stored.version, schema_53) {
        (53, false) => return Err(invalid("missing schema 53 preferences")),
        (..=52, true) => return Err(invalid("unexpected thumbnail size")),
        _ => {}
    }
    if stored.version < 20
        && (stored
            .tabs
            .iter()
            .flatten()
            .flat_map(|tabs| tabs.archives.values())
            .any(|address| address.format.is_some())
            || stored
                .bookmarks
                .iter()
                .flatten()
                .filter_map(|bookmark| bookmark.archive.as_ref())
                .any(|address| address.format.is_some()))
    {
        return Err(invalid(
            "explicit archive decoders require preferences version 20",
        ));
    }
    // Schema 42 is written only for a saved location inside archives inside an archive.
    let nested_addresses = stored
        .tabs
        .iter()
        .flatten()
        .flat_map(|tabs| tabs.archives.values())
        .chain(
            stored
                .bookmarks
                .iter()
                .flatten()
                .filter_map(|bookmark| bookmark.archive.as_ref()),
        )
        .any(StoredArchiveAddress::nested);
    match (stored.version, nested_addresses) {
        (42, false) => return Err(invalid("missing schema 42 preferences")),
        (1..=41, true) => {
            return Err(invalid(
                "archives inside archives in saved locations require preferences version 42",
            ));
        }
        _ => {}
    }
    if stored.version < 11
        && stored
            .tabs
            .as_ref()
            .is_some_and(|tabs| tabs.iter().any(|tab| !tab.archives.is_empty()))
    {
        return Err(invalid("archive addresses require preferences version 11"));
    }
    let (thumbnails_enabled, thumbnails_network, thumbnails_archives) =
        match (stored.version, stored.previews) {
            (1..=11, None) => (true, false, true),
            (12..=CURRENT_PREFERENCES_VERSION, Some(previews)) => {
                let archives = match (stored.version, previews.archives) {
                    (12..=31, None) => true,
                    (31..=CURRENT_PREFERENCES_VERSION, Some(enabled)) => enabled,
                    _ => return Err(invalid("missing or unexpected archive preview preference")),
                };
                (previews.enabled, previews.network, archives)
            }
            _ => return Err(invalid("missing or unexpected preview preferences")),
        };
    let parse_theme = |name: &str| {
        PreferenceTheme::from_storage_name(name).ok_or_else(|| invalid("unknown preferences theme"))
    };
    let (dark_theme, light_theme) = match (
        stored.version,
        stored.theme.as_deref(),
        stored.dark_theme.as_deref(),
        stored.light_theme.as_deref(),
    ) {
        (1..=44, Some(name), None, None) => {
            // Earlier formats have a single palette and no independent appearance choices.
            if parse_theme(name)?.index() > PreferenceTheme::SlateViolet.index() {
                return Err(invalid("unknown preferences theme"));
            }
            (
                PreferenceTheme::DEFAULT_DARK,
                PreferenceTheme::DEFAULT_LIGHT,
            )
        }
        (45.., None, Some(dark), Some(light)) => (parse_theme(dark)?, parse_theme(light)?),
        _ => return Err(invalid("missing or unexpected appearance theme fields")),
    };
    let app_icon = match (stored.version, stored.app_icon.as_deref()) {
        (44, None) => return Err(invalid("missing schema 44 app icon")),
        (_, None) => AppIcon::default(),
        // The retired Moon artwork, the default before Harvest Navigator replaced it.
        (44.., Some("moon")) => AppIcon::HarvestNavigator,
        (44.., Some(name)) => {
            AppIcon::from_storage_name(name).ok_or_else(|| invalid("unknown app icon"))?
        }
        _ => return Err(invalid("unexpected app icon")),
    };
    let density = match stored.density.as_str() {
        "desktop" => UiDensity::Desktop,
        "touch" => UiDensity::Touch,
        _ => return Err(invalid("unknown preferences density")),
    };
    let windows_shell = match stored.windows_shell.as_str() {
        "powershell" => WindowsShell::PowerShell,
        "cmd" => WindowsShell::Cmd,
        _ => return Err(invalid("unknown Windows shell preference")),
    };
    let defaults = UserPreferences::default();
    let (font_family, desktop_font_size, touch_font_size) = match stored.version {
        1 if stored.font_family.is_none()
            && stored.desktop_font_size.is_none()
            && stored.touch_font_size.is_none() =>
        {
            (
                defaults.font_family,
                defaults.desktop_font_size,
                defaults.touch_font_size,
            )
        }
        2..=CURRENT_PREFERENCES_VERSION => (
            stored
                .font_family
                .ok_or_else(|| invalid("missing font family"))?,
            stored
                .desktop_font_size
                .ok_or_else(|| invalid("missing desktop font size"))?,
            stored
                .touch_font_size
                .ok_or_else(|| invalid("missing touch font size"))?,
        ),
        _ => return Err(invalid("font preferences require version 2")),
    };
    // Hot paths of another system are kept inactive as their stored records.
    let mut foreign_hot_paths = Vec::new();
    let bookmarks = match (stored.version, stored.bookmarks) {
        (1 | 2, None) => Vec::new(),
        (3..=CURRENT_PREFERENCES_VERSION, Some(bookmarks)) => {
            let mut native = Vec::new();
            for bookmark in bookmarks {
                if stored.version < 29 && bookmark.network.is_some() {
                    return Err(invalid("Network bookmarks require preferences version 29"));
                }
                if stored.version < 19 && bookmark.archive.is_some() {
                    return Err(invalid("archive bookmarks require preferences version 19"));
                }
                if let Some(foreign) = foreign::hot_path(&bookmark)? {
                    foreign_hot_paths.push(foreign);
                    continue;
                }
                native.push(Bookmark {
                    network: bookmark
                        .network
                        .map(StoredNetworkAddress::into_address)
                        .transpose()?,
                    id: BookmarkId(bookmark.id),
                    name: bookmark.name,
                    path: bookmark.path.into_path()?,
                    archive: bookmark
                        .archive
                        .map(StoredArchiveAddress::into_address)
                        .transpose()?,
                    slot: bookmark.slot,
                });
            }
            native
        }
        (3..=CURRENT_PREFERENCES_VERSION, None) => return Err(invalid("missing bookmarks")),
        _ => return Err(invalid("bookmarks require preferences version 3")),
    };
    // Validate legacy records before merging duplicate paths so migration cannot
    // hide malformed entries, repeated identities or conflicting slot owners.
    let mut ids = std::collections::HashSet::new();
    let mut slots = std::collections::HashSet::new();
    for bookmark in &bookmarks {
        bookmark.validate().map_err(invalid)?;
        if !ids.insert(bookmark.id) || bookmark.slot.is_some_and(|slot| !slots.insert(slot)) {
            return Err(invalid("bookmark identities and slots must be unique"));
        }
    }
    for path in &foreign_hot_paths {
        if !ids.insert(path.id) || path.slot.is_some_and(|slot| !slots.insert(slot)) {
            return Err(invalid("bookmark identities and slots must be unique"));
        }
    }
    let quick_search_filter = match (stored.version, stored.quick_search_filter) {
        (1..=3, None) => false,
        (4..=CURRENT_PREFERENCES_VERSION, Some(enabled)) => enabled,
        (4..=CURRENT_PREFERENCES_VERSION, None) => {
            return Err(invalid("missing quick search filter preference"));
        }
        _ => {
            return Err(invalid(
                "quick search filter requires preferences version 4",
            ));
        }
    };
    let (size_display, remember_command_history, command_history) = match (
        stored.version,
        stored.size_display,
        stored.remember_command_history,
        stored.command_history,
    ) {
        (1..=4, None, None, None) => (SizeDisplay::Readable, true, Vec::new()),
        (5..=CURRENT_PREFERENCES_VERSION, Some(size), Some(remember), Some(history)) => {
            let size = match size.as_str() {
                "readable" => SizeDisplay::Readable,
                "bytes" => SizeDisplay::Bytes,
                _ => return Err(invalid("unknown file size display preference")),
            };
            let history = history
                .into_iter()
                .map(|entry| {
                    let shell = match entry.shell.as_str() {
                        "powershell" => ShellFlavor::PowerShell,
                        "cmd" => ShellFlavor::Cmd,
                        "posix" => ShellFlavor::Posix,
                        _ => return Err(invalid("unknown command history shell")),
                    };
                    Ok(CommandHistoryEntry {
                        command: entry.command,
                        shell,
                    })
                })
                .collect::<io::Result<Vec<_>>>()?;
            (size, remember, history)
        }
        (5..=CURRENT_PREFERENCES_VERSION, _, _, _) => {
            return Err(invalid("missing panel or command history preferences"));
        }
        _ => {
            return Err(invalid(
                "panel and command history preferences require version 5",
            ));
        }
    };
    // Tabs at another system's folders are not opened; the import reports them.
    let mut skipped_tabs = 0;
    let tabs = match (stored.version, stored.tabs) {
        (1..=5, None) => Default::default(),
        (6..=CURRENT_PREFERENCES_VERSION, Some(tabs)) => {
            let mut convert = |tabs: StoredPaneTabs| -> io::Result<PaneTabPreferences> {
                if stored.version < 24 && !tabs.networks.is_empty() {
                    return Err(invalid("Network tabs require preferences version 24"));
                }
                let (tabs, skipped) = foreign::split_tabs(tabs)?;
                skipped_tabs += skipped;
                Ok(PaneTabPreferences {
                    networks: tabs
                        .networks
                        .into_iter()
                        .map(|(index, address)| Ok((index, address.into_address()?)))
                        .collect::<io::Result<_>>()?,
                    archives: tabs
                        .archives
                        .into_iter()
                        .map(|(index, address)| Ok((index, address.into_address()?)))
                        .collect::<io::Result<_>>()?,
                    paths: tabs
                        .paths
                        .into_iter()
                        .map(NativePath::into_path)
                        .collect::<io::Result<Vec<_>>>()?,
                    active: tabs.active,
                })
            };
            let [left, right] = tabs;
            [convert(left)?, convert(right)?]
        }
        (6..=CURRENT_PREFERENCES_VERSION, None) => return Err(invalid("missing tab sessions")),
        _ => return Err(invalid("tab sessions require preferences version 6")),
    };
    let panel_view_modes = match (stored.version, stored.panel_view_modes) {
        (1..=5, None) => Default::default(),
        (6..=CURRENT_PREFERENCES_VERSION, Some(modes)) => {
            let parse = |mode: String| match mode.as_str() {
                "detailed" => Ok(PanelViewMode::Detailed),
                "brief" => Ok(PanelViewMode::Brief),
                "thumbnails" => Ok(PanelViewMode::Thumbnails),
                _ => Err(invalid("unknown panel view mode")),
            };
            let [left, right] = modes;
            [parse(left)?, parse(right)?]
        }
        (6..=CURRENT_PREFERENCES_VERSION, None) => return Err(invalid("missing panel view modes")),
        _ => return Err(invalid("panel view modes require preferences version 6")),
    };
    let shortcuts = match (stored.version, stored.shortcuts) {
        (1..=6, None) => Vec::new(),
        (7..=CURRENT_PREFERENCES_VERSION, Some(bindings)) => bindings
            .into_iter()
            // The Detailed view's header menu replaced this former action.
            .filter(|binding| binding.action != "panel.attributes-column")
            .map(|binding| ShortcutBinding {
                action: binding.action,
                keys: binding.keys,
            })
            .collect(),
        (7..=CURRENT_PREFERENCES_VERSION, None) => {
            return Err(invalid("missing shortcut overrides"));
        }
        _ => return Err(invalid("shortcut overrides require preferences version 7")),
    };
    let panel_filters = match (stored.version, stored.panel_filters) {
        (1..=7, None) => Default::default(),
        (8..=CURRENT_PREFERENCES_VERSION, Some([left, right])) => [
            left.into_filter(stored.version)?,
            right.into_filter(stored.version)?,
        ],
        (8..=CURRENT_PREFERENCES_VERSION, None) => return Err(invalid("missing panel filters")),
        _ => return Err(invalid("panel filters require preferences version 8")),
    };
    // Editors, commands, comparators and an output file of another system are kept
    // inactive, in this order, as their stored records.
    let mut foreign_settings = Vec::new();
    let editor = match (stored.version, stored.editor) {
        (1..=8, None) => Default::default(),
        (9..=CURRENT_PREFERENCES_VERSION, Some(mut editor)) => {
            foreign_settings.extend(foreign::take_editor_program(&mut editor)?);
            let (rules, foreign_rules) = editor_rules::decode(stored.version, editor.rules)?;
            foreign_settings.extend(foreign_rules);
            midnight_core::EditorPreferences {
                executable: editor.executable.map(NativePath::into_path).transpose()?,
                arguments: editor.arguments,
                rules,
            }
        }
        (9..=CURRENT_PREFERENCES_VERSION, None) => {
            return Err(invalid("missing editor preferences"));
        }
        _ => return Err(invalid("editor preferences require version 9")),
    };
    let window_geometry = match (stored.version, stored.window_geometry) {
        (1..=14 | 16..=CURRENT_PREFERENCES_VERSION, None) => None,
        (15..=CURRENT_PREFERENCES_VERSION, Some(geometry)) => Some(geometry.into()),
        _ => return Err(invalid("missing or unexpected window geometry")),
    };
    let (file_list, foreign_output) = file_list::decode(stored.version, stored.file_list)?;
    let (user_commands, mut foreign_commands) =
        user_commands::decode(stored.version, stored.user_commands)?;
    let (file_comparators, foreign_comparators) =
        file_comparators::decode(stored.version, stored.file_comparators)?;
    // Bindings of commands kept from another system would name no command here: they
    // wait, inactive, in those commands' records and return to the file with them.
    let mut shortcuts = shortcuts;
    let removed_bindings = user_commands::keep_bindings(&mut foreign_commands, &mut shortcuts)?;
    foreign_settings.extend(foreign_commands);
    foreign_settings.extend(foreign_comparators);
    foreign_settings.extend(foreign_output);
    let mut preferences = UserPreferences {
        foreign_hot_paths,
        foreign_settings: foreign_settings.into(),
        disk_io_concurrency: match (stored.version, stored.disk_io_concurrency) {
            (1..=31, None) => DiskIoConcurrency::Automatic,
            (31..=CURRENT_PREFERENCES_VERSION, Some(StoredDiskIoConcurrency::Automatic {})) => {
                DiskIoConcurrency::Automatic
            }
            (31..=CURRENT_PREFERENCES_VERSION, Some(StoredDiskIoConcurrency::Manual { limit })) => {
                DiskIoConcurrency::Manual(limit)
            }
            _ => {
                return Err(invalid(
                    "missing or unexpected disk I/O concurrency preference",
                ));
            }
        },
        copy_checksum_verification: match (stored.version, stored.copy_checksum_verification) {
            (1..=27, None) => true,
            (28..=CURRENT_PREFERENCES_VERSION, Some(enabled)) => enabled,
            _ => {
                return Err(invalid(
                    "missing or unexpected copy verification preference",
                ));
            }
        },
        copy_preserve_metadata: match (stored.version, stored.copy_preserve_metadata) {
            // Version 43 is written only for this choice.
            (43, None) => return Err(invalid("missing schema 43 preferences")),
            // Earlier files had no saved choice: the dialog's former "Preserve exact
            // modified time" was never saved, so they read as on, the default.
            (1..=CURRENT_PREFERENCES_VERSION, None) => true,
            (43..=CURRENT_PREFERENCES_VERSION, Some(enabled)) => enabled,
            _ => return Err(invalid("unexpected copy metadata preference")),
        },
        file_list,
        viewer_associations: viewer_associations::decode(
            stored.version,
            stored.viewer_associations,
        )?,
        user_commands: user_commands.into(),
        checksum_algorithms: checksums::decode(stored.version, stored.checksum_algorithms)?,
        window_geometry,
        find: find::decode(stored.version, stored.find)?,
        panel_split_basis_points: match (stored.version, stored.panel_split_basis_points) {
            (1..=22, None) => midnight_core::DEFAULT_PANEL_SPLIT_BASIS_POINTS,
            (23..=CURRENT_PREFERENCES_VERSION, Some(ratio)) => ratio,
            _ => return Err(invalid("missing or unexpected panel split ratio")),
        },
        filename_colors: match (stored.version, stored.filename_colors) {
            (1..=13, None) => midnight_core::default_filename_colors(),
            (14..=CURRENT_PREFERENCES_VERSION, Some(rules))
                if rules.len() <= midnight_core::MAX_FILENAME_COLOR_RULES =>
            {
                filename_colors::migrate_presets(
                    rules
                        .into_iter()
                        .map(StoredFilenameColor::into_rule)
                        .collect::<io::Result<Vec<_>>>()?,
                )
            }
            _ => {
                return Err(invalid(
                    "missing, unexpected or excessive filename color rules",
                ));
            }
        }
        .into(),
        archive_association_overrides: match (stored.version, stored.archive_association_overrides)
        {
            (1..=12, None) => Default::default(),
            (13..=CURRENT_PREFERENCES_VERSION, Some(associations)) => associations.0,
            _ => {
                return Err(invalid(
                    "missing or unexpected archive association preferences",
                ));
            }
        },
        archive_custom_extensions: match (stored.version, stored.archive_custom_extensions) {
            (_, None) => Default::default(),
            (20..=CURRENT_PREFERENCES_VERSION, Some(extensions)) => extensions.0,
            _ => {
                return Err(invalid(
                    "custom archive extensions require preferences version 20",
                ));
            }
        },
        disabled_viewer_plugins: match (stored.version, stored.disabled_viewer_plugins) {
            (1..=9, None) => Vec::new(),
            (10..=CURRENT_PREFERENCES_VERSION, Some(ids)) => ids,
            _ => return Err(invalid("missing or unexpected viewer plugin preferences")),
        },
        viewer: match (stored.version, stored.viewer) {
            (1..=20, None) => Default::default(),
            (21..=CURRENT_PREFERENCES_VERSION, Some(viewer)) => {
                viewer.validate_version(stored.version)?;
                viewer.try_into()?
            }
            _ => return Err(invalid("missing or unexpected viewer preferences")),
        },
        file_comparators,
        editor,
        dark_theme,
        light_theme,
        app_icon,
        density,
        windows_shell,
        font_family,
        desktop_font_size,
        touch_font_size,
        quick_search_filter,
        show_hidden_files,
        show_attributes_column,
        show_creation_time_column,
        show_file_type_column,
        show_link_target_column,
        show_system_folders,
        striped_rows,
        review_metadata_changes,
        keep_replaced_files,
        drop_confirmation,
        mask_selection,
        compare_directories,
        size_display,
        remember_command_history,
        command_history,
        bookmarks,
        tabs,
        panel_view_modes,
        thumbnails_enabled,
        thumbnails_network,
        thumbnails_archives,
        thumbnailer_associations: thumbnailer_associations::decode(
            stored.version,
            stored.thumbnailer_associations,
        )?,
        thumbnail_size,
        glyph_fitting,
        scroll_glide,
        wheel_speed,
        updates,
        shortcuts,
        panel_filters,
        panel_filter_history: match (stored.version, stored.panel_filter_history) {
            (1..=29, None) => Vec::new(),
            (30.., Some(filters)) if filters.len() <= midnight_core::MAX_PANEL_FILTER_HISTORY => {
                filters
                    .into_iter()
                    .map(|filter| filter.into_filter(stored.version))
                    .collect::<io::Result<Vec<_>>>()?
            }
            _ => return Err(invalid("missing or unexpected panel filter history")),
        },
    };
    // A separator has no action. Retire only its known stale bindings, preserving
    // unrelated overrides instead of rejecting the entire saved preferences file.
    midnight_core::remove_deleted_user_command_shortcuts(
        &preferences.user_commands,
        &preferences.user_commands,
        &mut preferences.shortcuts,
    );
    preferences.deduplicate_bookmarks();
    preferences.validate().map_err(invalid)?;
    crate::editor_rules::validate(&preferences.editor).map_err(invalid)?;
    if compile_comparators {
        crate::comparator_rules::validate(&preferences.file_comparators).map_err(invalid)?;
    }
    Ok(midnight_core::ImportedPreferences {
        preferences,
        skipped_tabs,
        removed_bindings,
    })
}

pub fn encode_preferences(preferences: UserPreferences) -> io::Result<Vec<u8>> {
    crate::comparator_rules::validate(&preferences.file_comparators).map_err(invalid)?;
    encode_preferences_impl(preferences)
}

/// Serialize an exact already-compiled candidate without compiling it again.
/// The synchronous borrowed proof cannot retain a compiled revision in a queue.
pub fn encode_preferences_prepared(
    preferences: UserPreferences,
    proof: midnight_core::ComparatorValidationProof<'_>,
) -> io::Result<Vec<u8>> {
    if !proof.matches(&preferences.file_comparators) {
        return Err(invalid(
            "prepared comparator policy does not match preferences",
        ));
    }
    encode_preferences_impl(preferences)
}

fn encode_preferences_impl(preferences: UserPreferences) -> io::Result<Vec<u8>> {
    preferences.validate().map_err(invalid)?;
    crate::editor_rules::validate(&preferences.editor).map_err(invalid)?;
    crate::filename_colors::CompiledFilenameColors::new(&preferences.filename_colors)
        .map_err(invalid)?;
    for filter in preferences
        .panel_filters
        .iter()
        .chain(&preferences.panel_filter_history)
    {
        crate::filter::CompiledPanelFilter::new(filter).map_err(|error| invalid(error.message))?;
    }
    // Settings of another system return exactly as stored, at their positions.
    let foreign_settings = preferences.foreign_settings.clone();
    let kept = |kind: fn(&midnight_core::ForeignSettingKind) -> bool| {
        foreign_settings.iter().any(|setting| kind(&setting.kind))
    };
    use midnight_core::ForeignSettingKind as Kept;
    let foreign_rules = kept(|kind| matches!(kind, Kept::EditorRule { .. }));
    let foreign_commands = kept(|kind| matches!(kind, Kept::UserCommand { .. }));
    let foreign_comparators = kept(|kind| matches!(kind, Kept::FileComparator { .. }));
    let foreign_output = kept(|kind| matches!(kind, Kept::FileListOutput));
    let foreign_bookmarks = foreign::stored_hot_paths(&preferences.foreign_hot_paths)?;
    let foreign_editor =
        foreign::editor_program(preferences.editor.executable.is_some(), &foreign_settings)?;
    // An explicit empty list must survive restart; omitted legacy rules mean presets.
    let network_bookmarks = preferences
        .bookmarks
        .iter()
        .any(|bookmark| bookmark.network.is_some())
        || foreign_bookmarks
            .iter()
            .any(|bookmark| bookmark.network.is_some());
    let disk_choices = preferences.disk_io_concurrency != DiskIoConcurrency::Automatic;
    let archive_preview_choices = !preferences.thumbnails_archives;
    let glyph_choices = preferences.glyph_fitting != midnight_core::GlyphFitting::default();
    let comparator_choices = !preferences.file_comparators.rules.is_empty() || foreign_comparators;
    let thumbnailer_choices = !preferences.thumbnailer_associations.overrides.is_empty();
    let hidden_choices = !preferences.show_hidden_files;
    let mask_choices =
        preferences.mask_selection != midnight_core::MaskSelectionPreferences::default();
    let panel_choices = hidden_choices || mask_choices;
    let selection_mode = match preferences.mask_selection.mode {
        midnight_core::FilterMode::Masks => None,
        midnight_core::FilterMode::Regex => Some(StoredFilterMode::Regex),
        midnight_core::FilterMode::Expression => Some(StoredFilterMode::Expression),
    };
    let selection_case = preferences.mask_selection.case_sensitive.then_some(true);
    let selection_pattern_choices = selection_mode.is_some() || selection_case.is_some();
    let layout_choices =
        preferences.viewer.document_layout != midnight_core::DocumentLayout::default();
    let glide_choices = preferences.scroll_glide != midnight_core::ScrollGlide::default();
    let speed_choices = preferences.wheel_speed != midnight_core::WheelSpeed::default();
    // Schema 39: a Run directly command's output choice, also one a kept command has.
    let output_choices = preferences
        .user_commands
        .iter()
        .any(|command| command.output != midnight_core::UserCommandOutput::default())
        || (foreign_commands && user_commands::kept_output(&foreign_settings)?);
    // Schema 40: update choices (off-by-default values only).
    let update_choices = preferences.updates != midnight_core::UpdatePreferences::default();
    let find_choices = preferences.find != midnight_core::FindPreferences::default();
    // Schema 42: a saved tab or Hot Path inside archives inside an archive.
    let nested_archive_choices = preferences
        .tabs
        .iter()
        .flat_map(|tabs| tabs.archives.values())
        .chain(
            preferences
                .bookmarks
                .iter()
                .filter_map(|bookmark| bookmark.archive.as_ref()),
        )
        .any(|address| !address.nested.is_empty() && address.format.is_some())
        || foreign_bookmarks
            .iter()
            .filter_map(|bookmark| bookmark.archive.as_ref())
            .any(StoredArchiveAddress::nested);
    // Schema 43: preserve times and attributes (written only when off).
    let preserve_choices = !preferences.copy_preserve_metadata;
    let icon_choice = preferences.app_icon != AppIcon::default();
    let theme_choices = preferences.dark_theme != PreferenceTheme::DEFAULT_DARK
        || preferences.light_theme != PreferenceTheme::DEFAULT_LIGHT;
    // Schema 46: Compare directories' choices (written only when not the defaults).
    let compare_choices =
        preferences.compare_directories != midnight_core::CompareDirectoriesPreferences::default();
    // Schema 47: the text comparator's font size, line endings or syntax colours (viewer
    // fields).
    let comparison_text_choices = preferences.viewer.comparison_font_size.is_some()
        || preferences.viewer.comparison_line_endings
        || !preferences.viewer.comparison_highlighting;
    // Schema 48: Markdown's full width (a viewer field).
    let markdown_width_choice = preferences.viewer.markdown_full_width;
    let attributes_column = preferences.show_attributes_column;
    let hide_system_folders = !preferences.show_system_folders;
    let extra_columns = preferences.show_creation_time_column
        || preferences.show_file_type_column
        || preferences.show_link_target_column;
    let plain_rows = !preferences.striped_rows;
    let schema_53 =
        plain_rows || !midnight_core::LEGACY_THUMBNAIL_SIZES.contains(&preferences.thumbnail_size);
    let direct_apply = !preferences.review_metadata_changes;
    let drop_confirmation = match preferences.drop_confirmation {
        DropConfirmation::Never => Some("never".to_owned()),
        DropConfirmation::Always => Some("always".to_owned()),
        DropConfirmation::WhenAdvisable => None,
    };
    let theme_fields = theme_choices
        || compare_choices
        || comparison_text_choices
        || markdown_width_choice
        || selection_pattern_choices
        || attributes_column
        || hide_system_folders
        || extra_columns
        || schema_53
        || direct_apply
        || preferences.keep_replaced_files
        || drop_confirmation.is_some();
    // Later schemas keep the required comparator fields introduced in version 33.
    let comparator_fields = comparator_choices
        || thumbnailer_choices
        || glyph_choices
        || panel_choices
        || layout_choices
        || glide_choices
        || speed_choices
        || output_choices
        || update_choices
        || find_choices
        || nested_archive_choices
        || preserve_choices
        || icon_choice
        || theme_fields;
    // Newer schemas still include the required rule/history fields introduced in version 30.
    let rule_choices = disk_choices
        || archive_preview_choices
        || comparator_fields
        || !preferences.editor.rules.is_empty()
        || foreign_rules
        || !preferences.panel_filter_history.is_empty();
    let verification_choices =
        rule_choices || network_bookmarks || !preferences.copy_checksum_verification;
    let association_choices = verification_choices
        || *preferences.viewer_associations != midnight_core::ViewerAssociations::default();
    let file_list_choices = association_choices
        || foreign_output
        || preferences.file_list != midnight_core::FileListPreferences::default();
    let thumbnail_choices =
        file_list_choices || preferences.thumbnail_size != midnight_core::DEFAULT_THUMBNAIL_SIZE;
    let network_choices = preferences
        .tabs
        .iter()
        .any(|tabs| !tabs.networks.is_empty());
    let split_choices = thumbnail_choices
        || network_choices
        || preferences.panel_split_basis_points != midnight_core::DEFAULT_PANEL_SPLIT_BASIS_POINTS;
    let viewer_choices =
        split_choices || preferences.viewer != midnight_core::ViewerPreferences::default();
    let geometry_choices = preferences.window_geometry.is_some();
    let expression_choices = preferences
        .panel_filters
        .iter()
        .any(|filter| filter.mode == midnight_core::FilterMode::Expression);
    let archive_bookmarks = preferences
        .bookmarks
        .iter()
        .any(|bookmark| bookmark.archive.is_some())
        || foreign_bookmarks
            .iter()
            .any(|bookmark| bookmark.archive.is_some());
    let typed_archive_choices = !preferences.archive_custom_extensions.is_empty()
        || preferences
            .tabs
            .iter()
            .flat_map(|tabs| tabs.archives.values())
            .chain(
                preferences
                    .bookmarks
                    .iter()
                    .filter_map(|bookmark| bookmark.archive.as_ref()),
            )
            .any(|address| address.format.is_some())
        || foreign_bookmarks
            .iter()
            .filter_map(|bookmark| bookmark.archive.as_ref())
            .any(|address| address.format.is_some());
    let command_choices = viewer_choices
        || expression_choices
        || archive_bookmarks
        || typed_archive_choices
        || !preferences.user_commands.is_empty()
        || foreign_commands;
    let checksum_choices =
        preferences.checksum_algorithms != midnight_core::ChecksumAlgorithms::default();
    let color_choices = command_choices
        || checksum_choices
        || geometry_choices
        || *preferences.filename_colors != midnight_core::default_filename_colors();
    let archive_choices = color_choices || !preferences.archive_association_overrides.is_empty();
    let store_previews =
        archive_choices || !preferences.thumbnails_enabled || preferences.thumbnails_network;
    // Kept commands' key bindings return to the shortcut list beside the active ones.
    let shortcuts = user_commands::with_kept_bindings(
        preferences.shortcuts.clone(),
        &preferences.user_commands,
        &foreign_settings,
    )?;
    let stored = StoredPreferences {
        compare_directories: compare_choices
            .then(|| StoredCompareDirectories::from(&preferences.compare_directories)),
        app_icon: icon_choice.then(|| preferences.app_icon.storage_name().to_owned()),
        scroll_glide: glide_choices.then_some(preferences.scroll_glide.percent()),
        wheel_speed: speed_choices.then_some(preferences.wheel_speed.percent()),
        updates: update_choices.then(|| updates::StoredUpdates::from(preferences.updates)),
        find: find_choices.then(|| preferences.find.into()),
        copy_preserve_metadata: preserve_choices.then_some(false),
        show_hidden_files: hidden_choices.then_some(preferences.show_hidden_files),
        show_attributes_column: attributes_column.then_some(true),
        show_system_folders: hide_system_folders.then_some(false),
        show_creation_time_column: preferences.show_creation_time_column.then_some(true),
        show_file_type_column: preferences.show_file_type_column.then_some(true),
        show_link_target_column: preferences.show_link_target_column.then_some(true),
        striped_rows: plain_rows.then_some(false),
        review_metadata_changes: direct_apply.then_some(false),
        keep_replaced_files: preferences.keep_replaced_files.then_some(true),
        mask_selection: mask_choices.then(|| StoredMaskSelection {
            pattern: preferences.mask_selection.pattern.clone(),
            folders: preferences.mask_selection.folders,
            mode: selection_mode,
            case_sensitive: selection_case,
        }),
        file_comparators: comparator_fields
            .then(|| {
                file_comparators::merge(preferences.file_comparators.into(), &foreign_settings)
            })
            .transpose()?,
        thumbnailer_associations: thumbnailer_choices.then(|| {
            thumbnailer_associations::StoredAssociations(
                preferences.thumbnailer_associations.overrides.clone(),
            )
        }),
        disk_io_concurrency: (disk_choices || archive_preview_choices || comparator_fields)
            .then_some(match preferences.disk_io_concurrency {
                DiskIoConcurrency::Automatic => StoredDiskIoConcurrency::Automatic {},
                DiskIoConcurrency::Manual(limit) => StoredDiskIoConcurrency::Manual { limit },
            }),
        copy_checksum_verification: verification_choices
            .then_some(preferences.copy_checksum_verification),
        viewer_associations: association_choices
            .then(|| preferences.viewer_associations.as_ref().into()),
        file_list: file_list_choices
            .then(|| file_list::merge(preferences.file_list.into(), &foreign_settings))
            .transpose()?,
        thumbnail_size: thumbnail_choices.then_some(preferences.thumbnail_size),
        glyph_fitting: glyph_choices.then(|| preferences.glyph_fitting.name().to_owned()),
        user_commands: command_choices
            .then(|| {
                let native = preferences.user_commands.iter().cloned();
                user_commands::merge(
                    native.map(StoredUserCommand::from).collect(),
                    &foreign_settings,
                )
            })
            .transpose()?,
        checksum_algorithms: (checksum_choices || command_choices)
            .then(|| checksums::encode(preferences.checksum_algorithms)),
        window_geometry: preferences.window_geometry.map(StoredWindowGeometry::from),
        panel_split_basis_points: split_choices.then_some(preferences.panel_split_basis_points),
        filename_colors: color_choices.then(|| {
            preferences
                .filename_colors
                .iter()
                .cloned()
                .map(StoredFilenameColor::from_rule)
                .collect()
        }),
        archive_association_overrides: archive_choices.then_some(StoredArchiveAssociations(
            preferences.archive_association_overrides,
        )),
        archive_custom_extensions: (!preferences.archive_custom_extensions.is_empty()).then_some(
            StoredArchiveExtensions(preferences.archive_custom_extensions),
        ),
        viewer: viewer_choices
            .then(|| viewers::StoredViewerPreferences::try_from(&preferences.viewer))
            .transpose()?,
        version: if drop_confirmation.is_some() {
            56
        } else if preferences.keep_replaced_files {
            55
        } else if direct_apply {
            54
        } else if schema_53 {
            53
        } else if extra_columns {
            52
        } else if hide_system_folders {
            51
        } else if attributes_column {
            50
        } else if selection_pattern_choices {
            49
        } else if markdown_width_choice {
            48
        } else if comparison_text_choices {
            47
        } else if compare_choices {
            46
        } else if theme_choices {
            45
        } else if icon_choice {
            44
        } else if preserve_choices {
            43
        } else if nested_archive_choices {
            42
        } else if find_choices {
            41
        } else if update_choices {
            40
        } else if output_choices {
            39
        } else if speed_choices {
            38
        } else if glide_choices {
            37
        } else if layout_choices {
            36
        } else if panel_choices {
            35
        } else if thumbnailer_choices || glyph_choices {
            34
        } else if comparator_choices {
            33
        } else if archive_preview_choices {
            32
        } else if disk_choices {
            31
        } else if rule_choices {
            30
        } else if network_bookmarks {
            29
        } else if verification_choices {
            28
        } else if association_choices {
            27
        } else if file_list_choices {
            26
        } else if thumbnail_choices {
            25
        } else if network_choices {
            24
        } else if split_choices {
            23
        } else if preferences.viewer.comparison_font
            != midnight_core::ViewerPreferences::default().comparison_font
        {
            22
        } else if viewer_choices {
            21
        } else if typed_archive_choices {
            20
        } else if archive_bookmarks {
            19
        } else if expression_choices {
            18
        } else if command_choices {
            17
        } else if checksum_choices {
            16
        } else if geometry_choices {
            15
        } else if color_choices {
            14
        } else if archive_choices {
            13
        } else if store_previews {
            12
        } else if preferences
            .tabs
            .iter()
            .any(|tabs| !tabs.archives.is_empty())
        {
            11
        } else {
            10
        },
        drop_confirmation,
        previews: store_previews.then_some(StoredPreviews {
            enabled: preferences.thumbnails_enabled,
            network: preferences.thumbnails_network,
            archives: (archive_preview_choices || comparator_fields)
                .then_some(preferences.thumbnails_archives),
        }),
        disabled_viewer_plugins: Some(preferences.disabled_viewer_plugins),
        editor: Some({
            let (executable, arguments) = match foreign_editor {
                Some((executable, arguments)) => (Some(executable), arguments),
                None => (
                    preferences.editor.executable.map(NativePath::from_path),
                    preferences.editor.arguments,
                ),
            };
            StoredEditor {
                rules: rule_choices
                    .then(|| {
                        let native = preferences.editor.rules.into_iter().map(Into::into);
                        editor_rules::merge(native.collect(), &foreign_settings)
                    })
                    .transpose()?,
                executable,
                arguments,
            }
        }),
        panel_filters: Some(preferences.panel_filters.map(StoredPanelFilter::from)),
        panel_filter_history: rule_choices.then(|| {
            preferences
                .panel_filter_history
                .into_iter()
                .map(StoredPanelFilter::from)
                .collect()
        }),
        shortcuts: Some(
            shortcuts
                .into_iter()
                .map(|binding| StoredShortcut {
                    action: binding.action,
                    keys: binding.keys,
                })
                .collect(),
        ),
        panel_view_modes: Some(preferences.panel_view_modes.map(|mode| {
            match mode {
                PanelViewMode::Detailed => "detailed",
                PanelViewMode::Brief => "brief",
                PanelViewMode::Thumbnails => "thumbnails",
            }
            .to_owned()
        })),
        tabs: Some(preferences.tabs.map(|tabs| {
            StoredPaneTabs {
                networks: tabs
                    .networks
                    .into_iter()
                    .map(|(index, address)| (index, StoredNetworkAddress::from_address(address)))
                    .collect(),
                archives: tabs
                    .archives
                    .into_iter()
                    .map(|(index, address)| (index, StoredArchiveAddress::from_address(address)))
                    .collect(),
                paths: tabs.paths.into_iter().map(NativePath::from_path).collect(),
                active: tabs.active,
            }
        })),
        quick_search_filter: Some(preferences.quick_search_filter),
        size_display: Some(
            match preferences.size_display {
                SizeDisplay::Readable => "readable",
                SizeDisplay::Bytes => "bytes",
            }
            .into(),
        ),
        remember_command_history: Some(preferences.remember_command_history),
        command_history: Some(if preferences.remember_command_history {
            preferences
                .command_history
                .into_iter()
                .map(|entry| StoredCommandHistory {
                    command: entry.command,
                    shell: match entry.shell {
                        ShellFlavor::PowerShell => "powershell",
                        ShellFlavor::Cmd => "cmd",
                        ShellFlavor::Posix => "posix",
                    }
                    .into(),
                })
                .collect()
        } else {
            Vec::new()
        }),
        bookmarks: Some(
            preferences
                .bookmarks
                .into_iter()
                .map(|bookmark| StoredBookmark {
                    id: bookmark.id.0,
                    name: bookmark.name,
                    path: NativePath::from_path(bookmark.path),
                    archive: bookmark.archive.map(StoredArchiveAddress::from_address),
                    network: bookmark.network.map(StoredNetworkAddress::from_address),
                    slot: bookmark.slot,
                })
                .chain(foreign_bookmarks)
                .collect(),
        ),
        font_family: Some(preferences.font_family),
        desktop_font_size: Some(preferences.desktop_font_size),
        touch_font_size: Some(preferences.touch_font_size),
        // Schema 45 and later name both appearance themes.
        theme: (!theme_fields).then(|| PreferenceTheme::Blue.storage_name().into()),
        dark_theme: theme_fields.then(|| preferences.dark_theme.storage_name().into()),
        light_theme: theme_fields.then(|| preferences.light_theme.storage_name().into()),
        windows_shell: match preferences.windows_shell {
            WindowsShell::PowerShell => "powershell",
            WindowsShell::Cmd => "cmd",
        }
        .into(),
        density: match preferences.density {
            UiDensity::Desktop => "desktop",
            UiDensity::Touch => "touch",
        }
        .into(),
    };
    let mut bytes = serde_json::to_vec_pretty(&stored).map_err(invalid)?;
    if bytes.len() >= MAX_PREFERENCES_BYTES {
        // Keep near-limit settings savable within the same bound, including the final newline.
        bytes = serde_json::to_vec(&stored).map_err(invalid)?;
    }
    bytes.push(b'\n');
    if bytes.len() > MAX_PREFERENCES_BYTES {
        return Err(invalid("preferences exceed 4 MiB"));
    }
    Ok(bytes)
}

pub fn read_preferences(file: File) -> io::Result<UserPreferences> {
    read_preferences_impl(file, true)
}

/// Bounded secure-file reader for the serialized comparator acceptance path.
/// Native adapters must supply their existing verified regular-file handle.
pub fn read_preferences_for_acceptance(file: File) -> io::Result<UserPreferences> {
    read_preferences_impl(file, false)
}

fn read_preferences_impl(file: File, compile_comparators: bool) -> io::Result<UserPreferences> {
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(invalid("preferences are not a regular file"));
    }
    read_sized_preferences_impl(file, metadata.len(), compile_comparators)
}

#[cfg(test)]
fn read_sized_preferences(reader: impl Read, file_size: u64) -> io::Result<UserPreferences> {
    read_sized_preferences_impl(reader, file_size, true)
}

fn read_sized_preferences_impl(
    reader: impl Read,
    file_size: u64,
    compile_comparators: bool,
) -> io::Result<UserPreferences> {
    if file_size > MAX_PREFERENCES_BYTES as u64 {
        return Err(invalid("preferences exceed 4 MiB"));
    }
    let mut bytes = Vec::new();
    reader
        .take(MAX_PREFERENCES_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    decode_preferences_impl(&bytes, compile_comparators).map(|decoded| decoded.preferences)
}

#[cfg(test)]
mod tests {
    use super::*;
    use midnight_core::{PreferenceTheme, UiDensity};

    #[test]
    fn preferences_json_uses_multiline_indented_utf8() {
        let preferences = UserPreferences {
            bookmarks: vec![Bookmark {
                network: None,
                archive: None,
                id: BookmarkId(1),
                name: "資料".into(),
                path: std::env::temp_dir().join("資料"),
                slot: None,
            }],
            ..Default::default()
        };
        let encoded = encode_preferences(preferences.clone()).unwrap();
        let json = std::str::from_utf8(&encoded).unwrap();
        assert!(json.starts_with("{\n  \"version\": "));
        assert!(json.contains("\n      \"name\": \"資料\""));
        assert!(json.ends_with("\n}\n"));
        assert_eq!(decode_preferences(&encoded).unwrap(), preferences);
    }

    #[test]
    fn preferences_json_fits_a_readable_legacy_document_near_the_size_limit() {
        let path = std::env::temp_dir().join("x");
        let preferences = UserPreferences {
            bookmarks: vec![Bookmark {
                network: None,
                archive: None,
                id: BookmarkId(1),
                name: "Large".into(),
                path: path.clone(),
                slot: None,
            }],
            ..Default::default()
        };
        let mut stored: serde_json::Value =
            serde_json::from_slice(&encode_preferences(preferences).unwrap()).unwrap();
        let initial_size = serde_json::to_vec(&stored).unwrap().len();
        let suffix = "x".repeat(MAX_PREFERENCES_BYTES - initial_size - 1);
        stored["bookmarks"][0]["path"] =
            serde_json::Value::String(format!("{}{suffix}", path.to_str().unwrap()));

        let original = serde_json::to_vec(&stored).unwrap();
        assert_eq!(original.len() + 1, MAX_PREFERENCES_BYTES);
        let preferences = decode_preferences(&original).unwrap();
        let encoded = encode_preferences(preferences.clone()).unwrap();
        assert!(encoded.len() <= MAX_PREFERENCES_BYTES);
        assert_eq!(decode_preferences(&encoded).unwrap(), preferences);
    }

    #[test]
    fn stored_duplicate_hot_paths_merge_without_losing_settings_or_native_path() {
        let path = std::env::temp_dir()
            .join("資料 e\u{301} 🧪")
            .join("x".repeat(70_000));
        let mut stored: serde_json::Value = serde_json::from_slice(
            &encode_preferences(UserPreferences {
                light_theme: PreferenceTheme::Letterhead,
                ..Default::default()
            })
            .unwrap(),
        )
        .unwrap();
        stored["bookmarks"] = serde_json::json!([
            {"id":7,"name":"Original name","path":path,"slot":null},
            {"id":8,"name":"Duplicate name","path":path,"slot":3},
            {"id":9,"name":"Other","path":std::env::temp_dir().join("Other"),"slot":10}
        ]);
        let decoded = decode_preferences(&serde_json::to_vec(&stored).unwrap()).unwrap();
        assert_eq!(decoded.light_theme, PreferenceTheme::Letterhead);
        assert_eq!(decoded.bookmarks.len(), 2);
        assert_eq!(
            decoded.bookmarks[0],
            Bookmark {
                network: None,
                archive: None,
                id: BookmarkId(7),
                name: "Original name".into(),
                path,
                slot: Some(3)
            }
        );
        assert_eq!(decoded.bookmarks[1].id, BookmarkId(9));
        assert_eq!(decoded.bookmarks[1].slot, Some(10));
        assert_eq!(
            decode_preferences(&encode_preferences(decoded.clone()).unwrap()).unwrap(),
            decoded
        );
    }

    #[test]
    fn version_three_requires_a_bookmark_array() {
        let json = concat!(
            r#"{"version":3,"theme":"blue","density":"desktop","font_family":"","#,
            r#""desktop_font_size":11,"touch_font_size":15,"bookmarks":[]}"#,
        );
        let preferences = decode_preferences(json.as_bytes()).unwrap();
        let encoded = encode_preferences(preferences).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&encoded).unwrap()["version"],
            10
        );
    }

    #[test]
    fn unicode_bookmarks_roundtrip_readably_without_normalization_or_path_length_cap() {
        let path = std::env::temp_dir()
            .join("資料 e\u{301} 🧪")
            .join("x".repeat(70_000));
        let preferences = UserPreferences {
            bookmarks: vec![Bookmark {
                network: None,
                archive: None,
                id: BookmarkId(u64::MAX),
                name: "資料 e\u{301} 🧪".into(),
                path: path.clone(),
                slot: Some(10),
            }],
            ..UserPreferences::default()
        };
        let encoded = encode_preferences(preferences.clone()).unwrap();
        assert!(encoded.len() > 64 * 1024);
        let stored: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(stored["bookmarks"][0]["path"], path.to_str().unwrap());
        assert_eq!(decode_preferences(&encoded).unwrap(), preferences);
    }

    #[test]
    fn bookmark_schema_rejects_invalid_identity_name_slot_and_path() {
        let path = std::env::temp_dir().join("bookmark");
        let valid = serde_json::json!({
            "version":3,"theme":"blue","density":"desktop","font_family":"",
            "desktop_font_size":11,"touch_font_size":15,
            "bookmarks":[{"id":1,"name":"Test","path":path,"slot":1}]
        });
        assert!(decode_preferences(&serde_json::to_vec(&valid).unwrap()).is_ok());
        for (field, value) in [
            ("id", serde_json::json!(0)),
            ("name", serde_json::json!("bad\u{0000}name")),
            ("name", serde_json::json!(" ")),
            ("slot", serde_json::json!(0)),
            ("slot", serde_json::json!(11)),
            ("path", serde_json::json!("relative")),
            ("path", serde_json::Value::Null),
            ("unknown", serde_json::json!(true)),
        ] {
            let mut input = valid.clone();
            input["bookmarks"][0][field] = value;
            assert!(decode_preferences(&serde_json::to_vec(&input).unwrap()).is_err());
        }
        let mut duplicate = valid.clone();
        duplicate["bookmarks"] =
            serde_json::json!([valid["bookmarks"][0].clone(), valid["bookmarks"][0].clone()]);
        assert!(decode_preferences(&serde_json::to_vec(&duplicate).unwrap()).is_err());
        duplicate["bookmarks"][1]["id"] = serde_json::json!(2);
        assert!(decode_preferences(&serde_json::to_vec(&duplicate).unwrap()).is_err());
        duplicate["bookmarks"][1]["slot"] = serde_json::Value::Null;
        assert!(decode_preferences(&serde_json::to_vec(&duplicate).unwrap()).is_ok());
    }

    #[test]
    fn bookmark_fields_are_versioned_and_strict() {
        for version in [1, 2] {
            let mut value: serde_json::Value =
                serde_json::from_slice(&encode_preferences(UserPreferences::default()).unwrap())
                    .unwrap();
            value["version"] = serde_json::json!(version);
            assert!(decode_preferences(&serde_json::to_vec(&value).unwrap()).is_err());
        }
        for bookmarks in ["null", "{}", "false"] {
            let json = format!(
                r#"{{"version":3,"theme":"blue","density":"desktop","font_family":"","desktop_font_size":11,"touch_font_size":15,"bookmarks":{bookmarks}}}"#
            );
            assert!(decode_preferences(json.as_bytes()).is_err());
        }
        let duplicate = br#"{"version":3,"theme":"blue","density":"desktop","font_family":"","desktop_font_size":11,"touch_font_size":15,"bookmarks":[],"bookmarks":[]}"#;
        assert!(decode_preferences(duplicate).is_err());
    }

    #[test]
    fn aggregate_storage_limit_rejects_oversized_paths_without_truncating_them() {
        let preferences = UserPreferences {
            bookmarks: vec![Bookmark {
                network: None,
                archive: None,
                id: BookmarkId(1),
                name: "Large".into(),
                path: std::env::temp_dir().join("x".repeat(MAX_PREFERENCES_BYTES)),
                slot: None,
            }],
            ..UserPreferences::default()
        };
        assert!(encode_preferences(preferences).is_err());
    }

    #[test]
    fn version_two_preserves_unicode_font_family_and_independent_sizes() {
        let json = r#"{"version":2,"theme":"dark","density":"touch","windows_shell":"cmd","font_family":"文档 é 🧪","desktop_font_size":11,"touch_font_size":19}"#;
        let decoded = decode_preferences(json.as_bytes()).unwrap();
        let encoded = encode_preferences(decoded).unwrap();
        let stored: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(stored["version"], 10);
        assert_eq!(stored["font_family"], "文档 é 🧪");
        assert_eq!(stored["desktop_font_size"], 11);
        assert_eq!(stored["touch_font_size"], 19);
    }

    #[test]
    fn legacy_migration_writes_current_schema_and_preserves_existing_choices() {
        let preferences = decode_preferences(
            br#"{"version":1,"theme":"light","density":"touch","windows_shell":"cmd"}"#,
        )
        .unwrap();
        assert_eq!(preferences.font_family, "");
        assert_eq!(preferences.desktop_font_size, 12);
        assert_eq!(preferences.touch_font_size, 15);
        let migrated = encode_preferences(preferences.clone()).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&migrated).unwrap()["version"],
            10
        );
        assert_eq!(decode_preferences(&migrated).unwrap(), preferences);
    }

    #[test]
    fn font_settings_reject_controls_oversized_names_and_out_of_range_sizes() {
        for name in [
            "bad\0name".to_owned(),
            "bad\nname".to_owned(),
            "字".repeat(171),
        ] {
            assert!(
                encode_preferences(UserPreferences {
                    font_family: name.clone(),
                    ..UserPreferences::default()
                })
                .is_err()
            );
            let json = serde_json::json!({ "version":2,"theme":"blue","density":"desktop","font_family":name,"desktop_font_size":11,"touch_font_size":15 });
            assert!(decode_preferences(&serde_json::to_vec(&json).unwrap()).is_err());
        }
        for size in [0, 7, 33, u16::MAX] {
            for desktop in [true, false] {
                let mut preferences = UserPreferences::default();
                if desktop {
                    preferences.desktop_font_size = size;
                } else {
                    preferences.touch_font_size = size;
                }
                assert!(encode_preferences(preferences).is_err());
            }
        }
        for size in [8, 32] {
            let preferences = UserPreferences {
                desktop_font_size: size,
                touch_font_size: size,
                font_family: "字".repeat(170),
                ..UserPreferences::default()
            };
            assert_eq!(
                decode_preferences(&encode_preferences(preferences.clone()).unwrap()).unwrap(),
                preferences
            );
        }
    }

    #[test]
    fn version_fields_reject_null_duplicate_missing_and_cross_version_font_values() {
        for input in [
            r#"{"version":1,"theme":"blue","density":"desktop","font_family":null}"#,
            r#"{"version":1,"theme":"blue","density":"desktop","desktop_font_size":null}"#,
            r#"{"version":1,"theme":"blue","density":"desktop","font_family":"Arial"}"#,
            r#"{"version":2,"theme":"blue","density":"desktop","font_family":"Arial","desktop_font_size":11}"#,
            r#"{"version":2,"theme":"blue","density":"desktop","font_family":"Arial","font_family":"Other","desktop_font_size":11,"touch_font_size":15}"#,
            r#"{"version":2,"theme":"blue","density":"desktop","font_family":null,"desktop_font_size":11,"touch_font_size":15}"#,
            r#"{"version":3,"theme":"blue","density":"desktop"}"#,
        ] {
            assert!(
                decode_preferences(input.as_bytes()).is_err(),
                "accepted {input}"
            );
        }
    }

    #[test]
    fn versioned_json_roundtrips_every_theme_and_density() {
        for theme in PreferenceTheme::ALL {
            for density in [UiDensity::Desktop, UiDensity::Touch] {
                let mut preferences = UserPreferences {
                    density,
                    ..UserPreferences::default()
                };
                if theme.is_light() {
                    preferences.light_theme = theme;
                } else {
                    preferences.dark_theme = theme;
                }
                let encoded = encode_preferences(preferences.clone()).unwrap();
                assert_eq!(decode_preferences(&encoded).unwrap(), preferences);
            }
        }
    }

    #[test]
    fn decoder_rejects_malformed_unsupported_duplicate_unknown_and_oversized_json() {
        assert_eq!(
            decode_preferences(br#"{"version":1,"theme":"blue","density":"desktop"}"#).unwrap(),
            UserPreferences::default()
        );
        for input in [
            br#"{}"#.as_slice(),
            br#"{"version":2,"theme":"blue","density":"desktop"}"#,
            br#"{"version":1,"theme":"unknown","density":"desktop"}"#,
            br#"{"version":1,"theme":"blue","density":"unknown"}"#,
            br#"{"version":1,"theme":"blue","theme":"dark","density":"desktop"}"#,
            br#"{"version":1,"theme":"blue","density":"desktop","unexpected":true}"#,
            br#"{"version":1,"theme":"blue","density":"desktop"} true"#,
            &[0xff, 0x00],
        ] {
            assert!(decode_preferences(input).is_err(), "accepted {input:?}");
        }
        assert!(decode_preferences(&vec![b' '; MAX_PREFERENCES_BYTES + 1]).is_err());
    }

    #[test]
    fn version_one_preserves_windows_shell_and_defaults_legacy_files_to_powershell() {
        let preferences = UserPreferences {
            windows_shell: midnight_core::WindowsShell::Cmd,
            ..UserPreferences::default()
        };
        assert_eq!(
            decode_preferences(&encode_preferences(preferences.clone()).unwrap()).unwrap(),
            preferences
        );
        assert_eq!(
            decode_preferences(
                br#"{"version":1,"theme":"blue","density":"desktop","windows_shell":"cmd"}"#
            )
            .unwrap(),
            preferences
        );
        assert_eq!(
            decode_preferences(br#"{"version":1,"theme":"blue","density":"desktop"}"#)
                .unwrap()
                .windows_shell,
            midnight_core::WindowsShell::PowerShell
        );
        assert!(
            decode_preferences(
                br#"{"version":1,"theme":"blue","density":"desktop","windows_shell":"bash"}"#
            )
            .is_err()
        );
    }

    struct CountingReader<R> {
        inner: R,
        consumed: usize,
        chunk_limit: usize,
    }

    impl<R: Read> Read for CountingReader<R> {
        fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
            let length = output.len().min(self.chunk_limit);
            let count = self.inner.read(&mut output[..length])?;
            self.consumed += count;
            Ok(count)
        }
    }

    #[test]
    fn oversized_metadata_rejects_preferences_before_reading() {
        struct UnexpectedRead;
        impl Read for UnexpectedRead {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                panic!("oversized preferences must be rejected before reading");
            }
        }
        let error =
            read_sized_preferences(UnexpectedRead, MAX_PREFERENCES_BYTES as u64 + 1).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("preferences exceed"));
    }

    #[test]
    fn valid_preferences_at_exact_byte_budget_accept_short_reads() {
        let expected = UserPreferences::default();
        let mut bytes = encode_preferences(expected.clone()).unwrap();
        bytes.resize(MAX_PREFERENCES_BYTES, b' ');
        assert!(serde_json::from_slice::<serde_json::Value>(&bytes).is_ok());
        let mut reader = CountingReader {
            inner: io::Cursor::new(bytes),
            consumed: 0,
            chunk_limit: 4093,
        };
        assert_eq!(
            read_sized_preferences(&mut reader, MAX_PREFERENCES_BYTES as u64).unwrap(),
            expected
        );
        assert_eq!(reader.consumed, MAX_PREFERENCES_BYTES);
    }

    #[test]
    fn preferences_growing_after_metadata_stop_one_byte_over_the_read_budget() {
        let mut bytes = encode_preferences(UserPreferences::default()).unwrap();
        let original_length = bytes.len() as u64;
        bytes.resize(MAX_PREFERENCES_BYTES + 2, b' ');
        // Every byte remains valid JSON whitespace; a syntax error cannot satisfy this test.
        assert!(serde_json::from_slice::<serde_json::Value>(&bytes).is_ok());
        let mut reader = CountingReader {
            inner: io::Cursor::new(bytes),
            consumed: 0,
            chunk_limit: 4093,
        };
        let error = read_sized_preferences(&mut reader, original_length).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("preferences exceed"));
        assert_eq!(reader.consumed, MAX_PREFERENCES_BYTES + 1);
    }
}
