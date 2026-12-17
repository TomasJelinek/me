//! Captured inputs for the read-only file comparator.
use crate::{ArchiveMount, ArchiveNode, DirectoryIndex, Entry, EntryId, SelectionSnapshot};
use std::{collections::HashSet, path::PathBuf, sync::Arc};

#[derive(Clone, Debug)]
pub struct ArchiveCompareFolder {
    pub mount: Arc<dyn ArchiveMount>,
    pub directory: u64,
    pub source_version: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct ArchiveCompareMember {
    pub folder: ArchiveCompareFolder,
    pub node: ArchiveNode,
}

#[derive(Clone, Debug)]
pub enum FileCompareSource {
    /// No safe, unambiguous file is available from this panel.
    /// The comparator offers manual selection instead of guessing a row.
    Unspecified,
    Focused(PathBuf),
    /// The focused file of a plain native listing, with the listing as the panel shows
    /// it: the comparator steps to the previous or next file in this order, each compared
    /// with its same-name file in the other panel.
    Listed {
        path: PathBuf,
        entries: Arc<[Entry]>,
        view: Arc<DirectoryIndex>,
    },
    ArchiveMember(ArchiveCompareMember),
    ArchiveSelected {
        folder: ArchiveCompareFolder,
        entries: Arc<[Entry]>,
        index: Arc<DirectoryIndex>,
        view: Arc<DirectoryIndex>,
        selection: Arc<HashSet<EntryId>>,
    },
    ArchiveSameName {
        folder: ArchiveCompareFolder,
        entries: Arc<[Entry]>,
        view: Arc<DirectoryIndex>,
        /// A tree offers only actionable, visible root files for comparison.
        visible: Option<Arc<[EntryId]>>,
    },
    Selected {
        entries: Arc<[Entry]>,
        view: Arc<DirectoryIndex>,
        selection: Arc<SelectionSnapshot>,
    },
    /// Resolve the other side's single file name against this captured visible
    /// native listing on a worker. Never substitute the opposite cursor.
    /// Native root actions with a backend-cached visibility set. This retains no
    /// tree projection, provider source or diagnostic owner.
    RootSameName {
        directory: PathBuf,
        entries: Arc<[Entry]>,
        view: Arc<DirectoryIndex>,
        visible: Arc<[EntryId]>,
    },
    SameName {
        directory: PathBuf,
        entries: Arc<[Entry]>,
        view: Arc<DirectoryIndex>,
    },
}

#[derive(Clone, Debug)]
pub struct FileCompareLaunch {
    /// At most two cheap snapshots. Selection expansion belongs to the worker.
    pub sources: Vec<FileCompareSource>,
    pub disabled_plugins: Arc<[String]>,
    /// Exact accepted raw Arc, never reconstructed from an Options draft.
    pub comparators: Arc<crate::FileComparatorPreferences>,
    /// Matched with raw Arc identity when the admitted backend session pins its policy.
    pub comparator_policy: crate::FileComparatorPolicyId,
}
