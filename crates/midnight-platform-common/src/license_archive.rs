//! The release package's license texts in one ZIP, `licenses.zip`.
//!
//! `scripts/package-release.py` writes it: one folder per component (`<crate>-<version>`,
//! `rust`, `themes/<author>`) and a first entry, `MANIFEST.json`, stored without
//! compression, that maps every folder to its component, license and files. Opening
//! the archive reads its central directory and that manifest only; a component's
//! texts are decompressed when the About dialog shows it. Every name is checked
//! before it is used and none ever names a file to open, and every read is capped
//! before it starts, so a damaged or hostile archive costs a bounded read.
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{self, Read},
    path::Path,
};
use zip::ZipArchive;

/// The archive's name beside the executable.
pub const ARCHIVE_NAME: &str = "licenses.zip";
/// The manifest's entry name.
pub const MANIFEST_NAME: &str = "MANIFEST.json";
/// The manifest format this reader understands.
const FORMAT: u32 = 1;
/// A release's archive takes 1.6 to 2 MiB; a much larger file is not one.
const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;
/// A release lists 650 to 850 entries.
const MAX_ENTRIES: usize = 16_384;
const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;
const MAX_NAME_BYTES: usize = 512;
const MAX_NAME_DEPTH: usize = 8;

/// Why the archive could not be listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveProblem {
    /// Nothing at the path.
    Missing,
    /// Unreadable, too large, no ZIP, no valid manifest or an unsafe entry name.
    Damaged(&'static str),
}

/// One component's entry in the manifest.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Component {
    pub folder: String,
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub license: String,
    /// Entry names below the folder, in archive order.
    pub files: Vec<String>,
}

#[derive(Deserialize)]
struct Manifest {
    format: u32,
    components: Vec<Component>,
}

/// An opened archive: its central directory and its manifest, nothing decompressed.
pub struct LicenseArchive {
    zip: ZipArchive<File>,
    components: BTreeMap<String, Component>,
}

impl std::fmt::Debug for LicenseArchive {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LicenseArchive")
            .field("entries", &self.zip.len())
            .field("components", &self.components.len())
            .finish()
    }
}

impl LicenseArchive {
    /// Read the central directory and the manifest of the regular file at `path`,
    /// never through a link, and check every name and every listed file.
    pub fn open(path: &Path) -> Result<Self, ArchiveProblem> {
        use ArchiveProblem::{Damaged, Missing};
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(Missing),
            Err(_) => return Err(Damaged("it cannot be read")),
        };
        if !metadata.file_type().is_file() {
            return Err(Damaged("it is not a regular file"));
        }
        let file = File::open(path).map_err(|_| Damaged("it cannot be read"))?;
        let opened = file.metadata().map_err(|_| Damaged("it cannot be read"))?;
        if !opened.is_file() {
            return Err(Damaged("it is not a regular file"));
        }
        if opened.len() > MAX_ARCHIVE_BYTES {
            return Err(Damaged("it is too large"));
        }
        let mut zip = ZipArchive::new(file).map_err(|_| Damaged("it is no ZIP archive"))?;
        if zip.len() > MAX_ENTRIES {
            return Err(Damaged("it has too many entries"));
        }
        for raw in zip.file_names_raw() {
            let safe = std::str::from_utf8(raw).is_ok_and(|name| safe_name(name, MAX_NAME_DEPTH));
            if !safe {
                return Err(Damaged("an entry has an unsafe name"));
            }
        }
        let (bytes, cut) = read_entry(&mut zip, MANIFEST_NAME, MAX_MANIFEST_BYTES)
            .map_err(|_| Damaged("its manifest cannot be read"))?;
        if cut {
            return Err(Damaged("its manifest is too large"));
        }
        let manifest: Manifest =
            serde_json::from_slice(&bytes).map_err(|_| Damaged("its manifest is malformed"))?;
        if manifest.format != FORMAT {
            return Err(Damaged("its manifest has another format"));
        }
        let mut components = BTreeMap::new();
        let mut listed = HashSet::new();
        for component in manifest.components {
            let folder_ok = safe_name(&component.folder, 2);
            let files_ok = component.files.iter().all(|file| {
                file.strip_prefix(component.folder.as_str())
                    .and_then(|rest| rest.strip_prefix('/'))
                    .is_some_and(|rest| !rest.is_empty())
                    && zip.index_for_name_raw(file.as_bytes()).is_some()
                    && listed.insert(file.clone())
            });
            if !folder_ok || !files_ok {
                return Err(Damaged("its manifest lists a file it does not hold"));
            }
            let folder = component.folder.clone();
            if components.insert(folder, component).is_some() {
                return Err(Damaged("its manifest lists a folder twice"));
            }
        }
        Ok(Self { zip, components })
    }

    /// How many components the manifest lists.
    pub fn len(&self) -> usize {
        self.components.len()
    }

    pub fn is_empty(&self) -> bool {
        self.components.is_empty()
    }

    /// The component whose folder is `folder`, such as `serde-1.0.228` or `themes/folke`.
    pub fn component(&self, folder: &str) -> Option<&Component> {
        self.components.get(folder)
    }

    /// At most `limit` bytes of one listed entry, decompressed, and whether more followed.
    pub fn read(&mut self, name: &str, limit: u64) -> io::Result<(Vec<u8>, bool)> {
        read_entry(&mut self.zip, name, limit)
    }
}

/// A relative name of at most `depth` portable parts separated by `/`: no empty
/// part, `.`, `..`, backslash, colon, Windows-reserved punctuation, control character
/// or leading separator, so no name can mean another place on any system.
fn safe_name(name: &str, depth: usize) -> bool {
    let portable = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && !part.chars().any(|c| {
                c.is_control() || matches!(c, '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')
            })
    };
    name.len() <= MAX_NAME_BYTES
        && name.split('/').count() <= depth
        && name.split('/').all(portable)
}

/// At most `limit` bytes of a regular entry: not a folder, link or encrypted entry.
/// The declared size only bounds the first allocation; the cap holds whatever the
/// entry inflates to, and a damaged entry fails its checksum.
fn read_entry(zip: &mut ZipArchive<File>, name: &str, limit: u64) -> io::Result<(Vec<u8>, bool)> {
    let refused = |what| io::Error::new(io::ErrorKind::InvalidData, what);
    let index = zip
        .index_for_name_raw(name.as_bytes())
        .ok_or_else(|| refused("no such entry"))?;
    let entry = zip.by_index(index).map_err(io::Error::other)?;
    if !entry.is_file() || entry.encrypted() {
        return Err(refused("not a plain file entry"));
    }
    let mut bytes = Vec::with_capacity(entry.size().min(limit) as usize);
    entry.take(limit + 1).read_to_end(&mut bytes)?;
    let cut = bytes.len() as u64 > limit;
    bytes.truncate(limit as usize);
    Ok((bytes, cut))
}

#[cfg(test)]
#[path = "license_archive_tests.rs"]
pub(crate) mod tests;
