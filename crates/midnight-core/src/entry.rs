use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    path::PathBuf,
    sync::Arc,
    time::SystemTime,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EntryId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Directory,
    /// A known directory symlink/junction. Browse explicitly; never recurse automatically.
    DirectoryLink,
    File,
    Symlink,
    Other,
}

impl EntryKind {
    /// File type text shared by directory entries and captured search results.
    pub fn file_type_label(self, extension: Option<&OsStr>) -> String {
        match self {
            EntryKind::Directory => "Folder".into(),
            EntryKind::DirectoryLink => "Folder link".into(),
            EntryKind::Symlink => "Symbolic link".into(),
            EntryKind::File => match extension.filter(|suffix| !suffix.is_empty()) {
                Some(suffix) => format!("{} file", suffix.to_string_lossy().to_uppercase()),
                None => "File".into(),
            },
            EntryKind::Other => "Special file".into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EntryMetadata {
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    /// Native locale/timezone formatting prepared on a backend worker.
    pub localized_modified: Option<crate::LocalizedDateTime>,
    /// Filesystem-reported compression, independent of file extension or size.
    pub compression: CompressionStatus,
    /// Raw Windows file attributes, present only when the native provider supplies them.
    pub native_attributes: Option<u32>,
    /// POSIX file type and permission bits, including setuid/setgid/sticky bits.
    pub unix_mode: Option<u32>,
}

impl EntryMetadata {
    /// Sort key for the Attributes column of a captured native result.
    pub fn attribute_bits(&self) -> Option<(u32, u32)> {
        attribute_bits(self.native_attributes, self.unix_mode)
    }
}

fn attribute_bits(attributes: Option<u32>, mode: Option<u32>) -> Option<(u32, u32)> {
    (attributes.is_some() || mode.is_some()).then(|| (attributes.unwrap_or(0), mode.unwrap_or(0)))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CompressionStatus {
    #[default]
    Unknown,
    Uncompressed,
    Compressed,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: EntryId,
    pub name: OsString,
    pub path: PathBuf,
    /// Virtual identities never use `path`; it is empty for these entries.
    /// Native services must require `native_path()` rather than interpreting display names.
    /// Provider nodes are boxed: native rows, the common case, carry one empty pointer;
    /// an archive or network row pays one more allocation per build, clone and drop
    /// (`tests/listing_performance.rs` measures native and archive rows).
    pub virtual_node: Option<Box<crate::ArchiveNode>>,
    pub network_node: Option<Box<crate::NetworkNode>>,
    /// Literal custom suffix hints prepared during backend enumeration.
    pub archive_extensions: crate::ArchiveExtensionHints,
    pub kind: EntryKind,
    pub metadata: EntryMetadata,
    pub display_name: String,
    /// Session-only keys prepared once on a worker and shared by captured views.
    pub(crate) collation: Option<Arc<crate::sorting::EntryCollationKeys>>,
}

/// What a sort by [`SortColumn::Created`] or [`SortColumn::LinkTarget`] compares, read
/// from the file system once per listed entry. The outer None means not read yet; a read
/// that found no value (`Some(None)`) sorts last.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SortFacts {
    pub created: Option<Option<SystemTime>>,
    pub link_target: Option<Option<PathBuf>>,
}

// Listings hold, clone and sort 100,000+ rows. Rare per-row payloads belong behind a
// pointer; review any growth (Windows 32-byte paths are the largest supported layout).
const _: () = assert!(std::mem::size_of::<Entry>() <= 240);

/// Built by a background worker so UI identity lookups never scan a full listing.
#[derive(Clone, Debug, Default)]
pub struct DirectoryIndex {
    pub by_id: HashMap<EntryId, usize>,
    /// Native rows only: archive and Network Neighborhood rows have no native path.
    pub by_path: HashMap<PathBuf, EntryId>,
    /// Includes directory links; prepared with the index on a backend worker.
    pub directory_bits: Vec<u64>,
    /// Logical regular-file lengths prepared with the index on a backend worker.
    /// Links, directories, special entries and unavailable metadata remain unknown.
    pub file_sizes: Vec<Option<u64>>,
    /// Bounded locale samples prepared during the same backend index pass.
    pub column_samples: crate::MetadataColumnSamples,
    /// Hidden entries the indexed listing left out because hidden files are not
    /// shown; zero when they are shown and for projections of a listing.
    pub hidden: usize,
}

impl DirectoryIndex {
    /// Index a complete listing, including its presentation column samples.
    pub fn from_entries(entries: &[Entry]) -> Self {
        Self::from_entry_refs(entries.iter())
    }

    pub(crate) fn from_entry_refs<'a>(entries: impl ExactSizeIterator<Item = &'a Entry>) -> Self {
        let mut index = Self::with_capacity(entries.len());
        for entry in entries {
            index.column_samples.observe(entry);
            // Uniqueness is checked by the consumers that require it, such as
            // selection snapshots and tree roots; a duplicate keeps its row here.
            let _unique = index.push(entry);
        }
        index
    }

    /// An empty index for a backend projection built row by row with `push`. The
    /// native-path map is reserved when the first native path arrives, so archive and
    /// Network Neighborhood listings reserve none.
    pub fn with_capacity(rows: usize) -> Self {
        Self {
            by_id: HashMap::with_capacity(rows),
            by_path: HashMap::new(),
            directory_bits: Vec::with_capacity(rows.div_ceil(64)),
            file_sizes: Vec::with_capacity(rows),
            column_samples: crate::MetadataColumnSamples::default(),
            hidden: 0,
        }
    }

    /// Append `entry` as the next row, indexing its id and only a native path
    /// (`Entry::native_path`), exactly as `from_entries` does. Returns false when
    /// the id or native path already identified an earlier row; the new row is still
    /// appended and the later row wins, so a caller requiring unambiguous identities
    /// must discard the index. Column samples are not collected: projections reuse
    /// their source listing's samples.
    #[must_use = "a false result means the index identifies some row ambiguously"]
    pub fn push(&mut self, entry: &Entry) -> bool {
        let row = self.file_sizes.len();
        let mut unique = self.by_id.insert(entry.id, row).is_none();
        if let Some(path) = entry.native_path() {
            if self.by_path.capacity() == 0 {
                // The rows `with_capacity` expected from here on.
                self.by_path
                    .reserve(self.file_sizes.capacity().saturating_sub(row));
            }
            unique &= self.by_path.insert(path.to_owned(), entry.id).is_none();
        }
        if row.is_multiple_of(64) {
            self.directory_bits.push(0);
        }
        if matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink) {
            self.directory_bits[row / 64] |= 1 << (row % 64);
        }
        self.file_sizes.push(
            (entry.kind == EntryKind::File)
                .then_some(entry.metadata.size)
                .flatten(),
        );
        unique
    }

    pub fn is_directory(&self, id: EntryId) -> bool {
        self.by_id
            .get(&id)
            .and_then(|row| {
                self.directory_bits
                    .get(row / 64)
                    .map(|bits| bits & (1 << (row % 64)) != 0)
            })
            .unwrap_or(false)
    }
}

impl Entry {
    pub fn new(id: EntryId, path: PathBuf, kind: EntryKind) -> Self {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_os_string();
        let display_name = name.to_string_lossy().into_owned();
        let archive_extensions = if kind == EntryKind::File {
            crate::ArchiveExtensionHints::from_path(&path)
        } else {
            crate::ArchiveExtensionHints::default()
        };
        Self {
            id,
            name,
            path,
            virtual_node: None,
            network_node: None,
            archive_extensions,
            kind,
            metadata: EntryMetadata::default(),
            display_name,
            collation: None,
        }
    }
    /// Accepts an owned or already boxed provider node.
    pub fn from_archive(node: impl Into<Box<crate::ArchiveNode>>) -> Self {
        let node = node.into();
        let mut entry = Self::new(EntryId(node.id.entry), PathBuf::new(), node.kind);
        entry.name = OsString::from(&node.display_name);
        entry.display_name = node.display_name.clone();
        entry.metadata.size = node.size;
        if let Some(crate::ArchiveTimestamp::Utc {
            seconds,
            nanoseconds,
        }) = node.modified
            && nanoseconds < 1_000_000_000
        {
            entry.metadata.modified = if seconds >= 0 {
                std::time::UNIX_EPOCH
                    .checked_add(std::time::Duration::new(seconds as u64, nanoseconds))
            } else {
                std::time::UNIX_EPOCH
                    .checked_sub(std::time::Duration::from_secs(seconds.unsigned_abs()))
                    .and_then(|time| {
                        time.checked_add(std::time::Duration::from_nanos(u64::from(nanoseconds)))
                    })
            };
        }
        entry.virtual_node = Some(node);
        entry
    }
    pub fn native_path(&self) -> Option<&std::path::Path> {
        (self.virtual_node.is_none() && self.network_node.is_none()).then_some(self.path.as_path())
    }

    /// Borrow the original filename extension. Archive raw names
    /// are provider basenames, never host paths; opaque encodings have no Unicode extension.
    pub fn filename_extension(&self) -> Option<&OsStr> {
        if let Some(node) = &self.virtual_node {
            let name = std::str::from_utf8(&node.raw_name).ok()?;
            if name == ".." {
                return None;
            }
            let (stem, extension) = name.rsplit_once('.')?;
            return (!stem.is_empty()).then_some(OsStr::new(extension));
        }
        self.native_path()?.extension()
    }

    /// The File type column's text: "Folder", "Folder link", "Symbolic link", "Special
    /// file", "File", or the extension in capitals and " file" ("TXT file").
    pub fn file_type_label(&self) -> String {
        self.kind.file_type_label(self.filename_extension())
    }

    /// What a creation-time or link-target sort compares, once read (`set_sort_facts`).
    pub fn sort_facts(&self) -> Option<&SortFacts> {
        self.collation.as_ref().map(|keys| &keys.facts)
    }

    /// Keep what was read for a creation-time or link-target sort with the entry's other
    /// sort keys; clones of the entry share it.
    pub fn set_sort_facts(&mut self, facts: SortFacts) {
        match &mut self.collation {
            Some(keys) => Arc::make_mut(keys).facts = facts,
            None => {
                self.collation = Some(Arc::new(crate::sorting::EntryCollationKeys::facts(facts)));
            }
        }
    }

    /// The raw attribute bits the Attributes column shows: Windows attributes and POSIX
    /// mode, from the provider's node for an archive member. None when neither is known.
    pub fn attribute_bits(&self) -> Option<(u32, u32)> {
        let (attributes, mode) = match &self.virtual_node {
            Some(node) => (node.windows_attributes, node.unix_mode),
            None => (self.metadata.native_attributes, self.metadata.unix_mode),
        };
        attribute_bits(attributes, mode)
    }

    /// Accepts an owned or already boxed discovery node.
    pub fn from_network(id: EntryId, node: impl Into<Box<crate::NetworkNode>>) -> Self {
        let node = node.into();
        let mut entry = Self::new(id, PathBuf::new(), EntryKind::Directory);
        entry.name = OsString::from(&node.display);
        entry.display_name = node.display.clone();
        entry.network_node = Some(node);
        entry
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortColumn {
    #[default]
    Name,
    Size,
    Modified,
    /// The extension.
    Type,
    /// The Attributes column: entries with the same attributes stand together.
    Attributes,
    /// Creation time, from `Entry::sort_facts`.
    Created,
    /// The File type column's text (`Entry::file_type_label`).
    FileType,
    /// A link's target path, from `Entry::sort_facts`; other entries follow the links.
    LinkTarget,
}

impl SortColumn {
    /// Whether the sort compares `Entry::sort_facts`, which the listing must read first.
    pub fn needs_sort_facts(self) -> bool {
        matches!(self, Self::Created | Self::LinkTarget)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SortSpec {
    pub column: SortColumn,
    pub descending: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sort_entries;

    fn entry(id: u64, name: &str, kind: EntryKind, size: Option<u64>) -> Entry {
        let mut result = Entry::new(EntryId(id), PathBuf::from(name), kind);
        result.metadata.size = size;
        result
    }

    fn order(entries: &[Entry]) -> Vec<u64> {
        entries.iter().map(|entry| entry.id.0).collect()
    }

    #[test]
    fn attributes_group_equal_bits_and_unknown_attributes_stay_last() {
        let mut entries = vec![
            entry(1, "b.txt", EntryKind::File, None),
            entry(2, "a.txt", EntryKind::File, None),
            entry(3, "c.txt", EntryKind::File, None),
            entry(4, "unknown.txt", EntryKind::File, None),
        ];
        entries[0].metadata.native_attributes = Some(0x20);
        entries[1].metadata.native_attributes = Some(0x21);
        entries[2].metadata.native_attributes = Some(0x20);
        for (descending, want) in [(false, [1, 3, 2, 4]), (true, [2, 1, 3, 4])] {
            sort_entries(
                &mut entries,
                SortSpec {
                    column: SortColumn::Attributes,
                    descending,
                },
            );
            assert_eq!(order(&entries), want, "descending {descending}");
        }
    }

    #[test]
    fn file_types_order_by_the_shown_label_after_the_folders() {
        let mut entries = vec![
            entry(1, "z.TXT", EntryKind::File, None),
            entry(2, "photo.jpg", EntryKind::File, None),
            entry(3, "README", EntryKind::File, None),
            entry(4, "link", EntryKind::Symlink, None),
            entry(5, "folder", EntryKind::Directory, None),
            entry(6, "a.txt", EntryKind::File, None),
        ];
        assert_eq!(entries[0].file_type_label(), "TXT file");
        assert_eq!(entries[3].file_type_label(), "Symbolic link");
        sort_entries(
            &mut entries,
            SortSpec {
                column: SortColumn::FileType,
                descending: false,
            },
        );
        // Folder, then "File", "JPG file", "Symbolic link", "TXT file" (by name).
        assert_eq!(order(&entries), [5, 3, 2, 4, 6, 1]);
    }

    #[test]
    fn sort_facts_and_locale_keys_keep_each_other() {
        struct Upper;
        impl crate::LocaleService for Upper {
            fn number_locale(&self) -> Result<crate::NumberLocale, crate::FsError> {
                Ok(crate::NumberLocale::default())
            }
            fn collation_key(&self, value: &OsStr) -> Result<Option<Vec<u8>>, crate::FsError> {
                Ok(Some(value.to_string_lossy().to_uppercase().into_bytes()))
            }
        }
        let facts = SortFacts {
            created: Some(Some(std::time::UNIX_EPOCH)),
            link_target: None,
        };
        let mut entries = vec![
            entry(1, "b", EntryKind::File, None),
            entry(2, "A", EntryKind::File, None),
        ];
        // Facts read before the keys survive their preparation ...
        entries[0].set_sort_facts(facts.clone());
        crate::prepare_sort_keys(&mut entries, &Upper, &crate::Cancellation::default()).unwrap();
        assert_eq!(entries[0].sort_facts(), Some(&facts));
        // ... and keys prepared before the facts survive them: "A" still sorts first.
        entries[1].set_sort_facts(facts.clone());
        sort_entries(&mut entries, SortSpec::default());
        assert_eq!(order(&entries), [2, 1]);
        assert_eq!(entries[0].sort_facts(), Some(&facts));
    }

    #[test]
    fn directory_links_sort_with_folders_without_becoming_recursive_directories() {
        let mut entries = vec![
            entry(1, "a-file", EntryKind::File, None),
            entry(2, "z-junction", EntryKind::DirectoryLink, None),
            entry(3, "b-folder", EntryKind::Directory, None),
        ];
        sort_entries(&mut entries, SortSpec::default());
        assert_eq!(
            entries.iter().map(|entry| entry.id.0).collect::<Vec<_>>(),
            [3, 2, 1]
        );
        assert_ne!(entries[1].kind, EntryKind::Directory);
    }

    #[test]
    fn folders_stay_first_when_sorting_descending() {
        let mut entries = vec![
            entry(1, "z.txt", EntryKind::File, Some(4)),
            entry(2, "folder", EntryKind::Directory, None),
            entry(3, "a.txt", EntryKind::File, Some(2)),
        ];
        sort_entries(
            &mut entries,
            SortSpec {
                column: SortColumn::Name,
                descending: true,
            },
        );
        assert_eq!(
            entries.iter().map(|entry| entry.id.0).collect::<Vec<_>>(),
            [2, 1, 3]
        );
    }

    #[test]
    fn unknown_sizes_stay_last_in_both_directions() {
        for descending in [false, true] {
            let mut entries = vec![
                entry(1, "unknown", EntryKind::File, None),
                entry(2, "large", EntryKind::File, Some(50)),
                entry(3, "small", EntryKind::File, Some(2)),
            ];
            sort_entries(
                &mut entries,
                SortSpec {
                    column: SortColumn::Size,
                    descending,
                },
            );
            let want = if descending {
                vec![2, 3, 1]
            } else {
                vec![3, 2, 1]
            };
            assert_eq!(
                entries.iter().map(|entry| entry.id.0).collect::<Vec<_>>(),
                want
            );
        }
    }

    #[test]
    fn names_without_native_keys_have_deterministic_raw_order() {
        let mut entries = vec![
            entry(2, "alpha", EntryKind::File, None),
            entry(1, "Alpha", EntryKind::File, None),
        ];
        sort_entries(&mut entries, SortSpec::default());
        assert_eq!(
            entries.iter().map(|entry| entry.id.0).collect::<Vec<_>>(),
            [1, 2]
        );
    }

    #[test]
    fn index_resolves_identity_and_raw_path_after_sorting() {
        let mut entries = vec![
            entry(9, "second", EntryKind::File, Some(2)),
            entry(2, "first", EntryKind::File, Some(1)),
            entry(4, "folder", EntryKind::Directory, None),
        ];
        sort_entries(&mut entries, SortSpec::default());
        let index = DirectoryIndex::from_entries(&entries);
        assert_eq!(index.by_id.get(&EntryId(4)), Some(&0));
        assert_eq!(index.by_id.get(&EntryId(2)), Some(&1));
        assert_eq!(index.by_id.get(&EntryId(9)), Some(&2));
        assert_eq!(
            index.by_path.get(&PathBuf::from("second")),
            Some(&EntryId(9))
        );
        assert_eq!(index.directory_bits, [0b1]);
        assert_eq!(index.file_sizes, [None, Some(1), Some(2)]);
    }

    fn network(id: u64, opaque: &[u8]) -> Entry {
        Entry::from_network(
            EntryId(id),
            crate::NetworkNode {
                address: crate::NetworkAddress {
                    provider: "network".into(),
                    opaque: opaque.into(),
                    display: "Host".into(),
                },
                display: "Host".into(),
            },
        )
    }

    #[test]
    fn incremental_index_matches_complete_index_and_skips_provider_paths() {
        let entries: Vec<_> = (0..130)
            .map(|row| match row % 3 {
                0 => network(row, &row.to_le_bytes()),
                1 => entry(row, &format!("folder-{row}"), EntryKind::Directory, None),
                _ => entry(row, &format!("file-{row}"), EntryKind::File, Some(row)),
            })
            .collect();
        let complete = DirectoryIndex::from_entries(&entries);
        let mut incremental = DirectoryIndex::with_capacity(entries.len());
        assert!(entries.iter().all(|entry| incremental.push(entry)));
        assert_eq!(incremental.by_id, complete.by_id);
        assert_eq!(incremental.by_path, complete.by_path);
        assert_eq!(incremental.directory_bits, complete.directory_bits);
        assert_eq!(incremental.file_sizes, complete.file_sizes);
        // Network Neighborhood rows have empty provider paths, never native ones.
        assert_eq!(complete.by_path.len(), 86);
        assert!(!complete.by_path.contains_key(&PathBuf::new()));
        assert!(complete.is_directory(EntryId(0)) && complete.is_directory(EntryId(1)));
        assert!(!complete.is_directory(EntryId(2)));
    }

    #[test]
    fn native_path_map_is_reserved_only_when_a_native_path_arrives() {
        let mut provider_rows = DirectoryIndex::with_capacity(100);
        for row in 0..100 {
            assert!(provider_rows.push(&network(row, &row.to_le_bytes())));
        }
        assert_eq!(provider_rows.by_path.capacity(), 0);
        assert_eq!(provider_rows.by_id.len(), 100);

        let mut mixed = DirectoryIndex::with_capacity(100);
        for row in 0..3 {
            assert!(mixed.push(&network(row, &row.to_le_bytes())));
        }
        assert_eq!(mixed.by_path.capacity(), 0);
        assert!(mixed.push(&entry(3, "native-3", EntryKind::File, Some(3))));
        let reserved = mixed.by_path.capacity();
        assert!(
            reserved >= 97,
            "the remaining rows are reserved at once: {reserved}"
        );
        for row in 4..100 {
            let name = format!("native-{row}");
            assert!(mixed.push(&entry(row, &name, EntryKind::File, None)));
        }
        assert_eq!(
            mixed.by_path.capacity(),
            reserved,
            "no growth after the reservation"
        );
        assert_eq!(mixed.by_path.len(), 97);

        let mut unsized_index = DirectoryIndex::default();
        assert!(unsized_index.push(&entry(1, "native", EntryKind::File, None)));
        assert_eq!(
            unsized_index.by_path.get(&PathBuf::from("native")),
            Some(&EntryId(1))
        );
    }

    #[test]
    fn incremental_index_reports_duplicate_identities_and_keeps_row_alignment() {
        let mut index = DirectoryIndex::with_capacity(0);
        assert!(index.push(&network(1, b"a")));
        assert!(index.push(&network(2, b"b")));
        assert!(index.push(&entry(3, "same", EntryKind::File, Some(3))));
        assert!(!index.push(&entry(4, "same", EntryKind::Directory, None)));
        assert!(!index.push(&entry(1, "other", EntryKind::File, Some(5))));
        assert_eq!(index.by_id.get(&EntryId(1)), Some(&4));
        assert_eq!(index.by_path.get(&PathBuf::from("same")), Some(&EntryId(4)));
        assert_eq!(index.directory_bits, [0b1011]);
        assert_eq!(index.file_sizes, [None, None, Some(3), None, Some(5)]);
    }
}
