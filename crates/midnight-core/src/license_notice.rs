//! The About dialog's library details. A request names one notice folder; the
//! backend answers with bounded text and never with paths.

/// Identifies one detail request; the UI ignores answers to older requests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LicenseNoticeId(pub u64);

/// One library's notices. A Cargo package is found by name and version in the
/// release package's `licenses.zip` (debug builds also look in Cargo's registry);
/// a bundled component names its own folder there instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LicenseNoticeRequest {
    pub id: LicenseNoticeId,
    pub name: String,
    pub version: String,
    /// `None` for a Cargo package (`<name>-<version>`), otherwise a bundled
    /// component's folder in `licenses.zip`, such as `rust` or `themes/folke`.
    pub folder: Option<String>,
}

/// What the backend found of the release's license archive, `licenses.zip`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LicenseArchiveState {
    /// The archive's entries and manifest were listed.
    #[default]
    Listed,
    /// No archive beside the program, and this debug build reads the developer's
    /// Cargo registries instead.
    Developer,
    /// No archive beside the program.
    Missing,
    /// The archive could not be listed: unreadable, too large, no ZIP, without a valid
    /// manifest or with an unsafe entry name.
    Damaged,
}

/// The answer to `Command::ListLicenseNotices`: the archive's state and how many
/// components its manifest lists. Only the central directory and the stored manifest
/// were read; no license text was decompressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LicenseArchiveListing {
    pub state: LicenseArchiveState,
    pub components: usize,
}

/// The bounded answer. `text` is empty when no notice folder was found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LicenseNotice {
    pub id: LicenseNoticeId,
    /// Manifest authors when the package records them, otherwise the copyright
    /// lines of its notices.
    pub authors: Vec<String>,
    pub text: String,
    /// Notice text was left out to stay within the display bound.
    pub truncated: bool,
    /// The archive's state when the notice was read, so that an empty text can say why.
    pub archive: LicenseArchiveState,
}
