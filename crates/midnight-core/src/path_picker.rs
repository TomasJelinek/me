//! Explicit native selection never launches or changes the selected source.
//! Command artwork selection may create a separate app-managed PNG snapshot.
use crate::{Cancellation, ChecksumAlgorithm, FsError};
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathPickerKind {
    File,
    Directory,
    Program,
    Image,
    /// Select platform artwork and return an app-managed PNG snapshot.
    CommandIconResource,
    /// Pick image data for a restricted importer that saves a managed artwork copy.
    CommandIconImage,
    /// Open an existing SFV, MD5, SHA-1, SHA-256 or SHA-512 checksum file.
    ChecksumOpen,
    /// Choose an export destination; selection does not create or replace a file.
    ChecksumSave(ChecksumAlgorithm),
    /// Choose a text export destination. Picking never creates, truncates or grants
    /// overwrite permission; the export worker separately validates any conflict.
    TextSave,
    /// Open an existing settings file for Import configuration.
    SettingsOpen,
    /// Choose an Export configuration destination. Like `TextSave`, picking never
    /// creates, truncates or grants overwrite permission.
    SettingsSave,
    /// Choose where an output window's text is saved. Like `TextSave`, picking never
    /// creates, truncates or grants overwrite permission.
    CommandOutputSave,
    /// Choose where a viewer's Save as copies the viewed file. The name the request
    /// suggests keeps its own extension; like `TextSave`, picking never creates,
    /// truncates or grants overwrite permission.
    ViewedFileSave,
    /// Choose where an image viewer's Save as writes the image, and in which format: the
    /// dialog lists [`IMAGE_SAVE_FORMATS`], PNG first, and the chosen name's extension
    /// selects the format. Like `TextSave`, picking never creates, truncates or grants
    /// overwrite permission.
    ImageSave,
}

/// The formats an image can be saved in, as the image library writes them: a label and
/// the extensions that select it, the first being the one a new name gets. PNG first,
/// the default.
pub const IMAGE_SAVE_FORMATS: [(&str, &[&str]); 12] = [
    ("PNG image", &["png"]),
    ("JPEG image", &["jpg", "jpeg", "jpe", "jfif"]),
    ("WebP image (lossless)", &["webp"]),
    ("GIF image", &["gif"]),
    ("BMP image", &["bmp", "dib"]),
    ("TIFF image", &["tif", "tiff"]),
    ("Icon", &["ico"]),
    ("TGA image", &["tga"]),
    ("PPM image", &["ppm"]),
    ("QOI image", &["qoi"]),
    ("Farbfeld image", &["ff"]),
    ("Radiance HDR image", &["hdr"]),
];

/// The [`IMAGE_SAVE_FORMATS`] entry that `path`'s extension selects, ignoring case.
pub fn image_save_format(path: &Path) -> Option<usize> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    IMAGE_SAVE_FORMATS
        .iter()
        .position(|(_, extensions)| extensions.contains(&extension.as_str()))
}

impl PathPickerKind {
    /// Default suffix for save dialogs. None identifies an existing-item picker.
    pub const fn save_extension(self) -> Option<&'static str> {
        match self {
            Self::ChecksumSave(algorithm) => Some(algorithm.extension()),
            Self::TextSave | Self::CommandOutputSave => Some("txt"),
            Self::SettingsSave => Some("json"),
            Self::ImageSave => Some("png"),
            _ => None,
        }
    }

    /// A Save dialog, which names a file that need not exist yet.
    pub const fn is_save(self) -> bool {
        self.save_extension().is_some() || matches!(self, Self::ViewedFileSave)
    }

    /// Initial editable name shared by native Save implementations.
    pub fn suggested_save_name(self) -> Option<String> {
        match self {
            Self::ChecksumSave(algorithm) => Some(format!("checksums.{}", algorithm.extension())),
            Self::TextSave => Some("file-list.txt".into()),
            Self::CommandOutputSave => Some("command-output.txt".into()),
            Self::SettingsSave => Some(crate::SETTINGS_FILE_SUGGESTED_NAME.into()),
            Self::ViewedFileSave => Some("file".into()),
            Self::ImageSave => Some("image.png".into()),
            _ => None,
        }
    }
}

/// UI-owned native window identity; platform implementations validate their variant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PathPickerOwner {
    #[default]
    None,
    Windows(usize),
    X11(u64),
}

#[derive(Clone, Debug)]
pub struct PathPickerRequest {
    pub kind: PathPickerKind,
    pub title: String,
    pub initial_directory: Option<PathBuf>,
    /// Current filename in the associated path field, preserved in native encoding.
    pub initial_name: Option<std::ffi::OsString>,
    pub owner: PathPickerOwner,
}

impl PathPickerRequest {
    pub fn validate(&self) -> Result<(), FsError> {
        if self.title.len() > 1024 || self.title.chars().any(char::is_control) {
            return Err(invalid(
                "The picker title must be a single line of at most 1024 bytes.",
            ));
        }
        if let Some(path) = &self.initial_directory {
            validate_picked_path(path)?;
        }
        if let Some(name) = &self.initial_name
            && (Path::new(name).file_name() != Some(name.as_os_str())
                || name.as_encoded_bytes().contains(&0)
                || name.as_encoded_bytes().len() > 4 * 1024 * 1024)
        {
            return Err(invalid("The initial filename must be one native filename."));
        }
        Ok(())
    }
}

/// Reject malformed service results without normalizing or truncating native paths.
pub fn validate_picked_path(path: &Path) -> Result<(), FsError> {
    let bytes = path.as_os_str().as_encoded_bytes();
    if !path.is_absolute() || bytes.contains(&0) {
        return Err(invalid(
            "The selected path must be absolute and contain no NUL.",
        ));
    }
    if bytes.len() > 4 * 1024 * 1024 {
        return Err(invalid(
            "The selected path exceeds the picker's 4 MiB resource budget.",
        ));
    }
    Ok(())
}

fn invalid(message: &str) -> FsError {
    FsError::from_io(
        "choose path",
        Path::new(""),
        io::Error::new(io::ErrorKind::InvalidInput, message),
    )
}

pub trait PathPickerService: Send + Sync + 'static {
    /// Native theme selectors may delegate binary artwork to the restricted importer.
    fn command_icon_resource_requires_import(&self) -> bool {
        false
    }

    /// Persist already-decoded straight-alpha artwork in platform-owned configuration.
    /// Implementations validate at most 128 × 128 pixels and return a managed PNG path.
    fn store_command_icon(
        &self,
        _width: u32,
        _height: u32,
        _rgba: &[u8],
        _cancel: &Cancellation,
    ) -> Result<PathBuf, FsError> {
        Err(FsError::from_io(
            "store command icon",
            Path::new(""),
            io::Error::new(
                io::ErrorKind::Unsupported,
                "This platform cannot store command artwork.",
            ),
        ))
    }

    /// Runs on a dedicated bounded backend worker. None is ordinary cancellation.
    /// Cancellation requests native closure and retains ownership until it exits.
    /// A platform's modal Shell/extension UI may defer that request; implementations
    /// must not destroy windows or terminate threads to force it to complete.
    fn pick_path(
        &self,
        request: &PathPickerRequest,
        cancel: &Cancellation,
    ) -> Result<Option<PathBuf>, FsError>;
}
