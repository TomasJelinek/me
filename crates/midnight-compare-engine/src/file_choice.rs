//! Pair resolution and native picking stay on the bounded comparator worker.
use crate::{AdjacentPairs, FileChoice, check_cancel};
use midnight_core::{
    Cancellation, DirectoryIndex, Entry, EntryId, EntryKind, FileCompareLaunch, FileCompareSource,
    PathPickerKind, PathPickerOwner, PathPickerRequest, PathPickerService,
};
use std::{
    collections::HashMap,
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

#[cfg(test)]
#[path = "file_choice_tests.rs"]
mod tests;

pub(crate) struct Picker {
    pub service: Option<Arc<dyn PathPickerService>>,
    pub cancel: Cancellation,
}

impl Picker {
    pub fn browse(
        &self,
        side: usize,
        mut paths: [PathBuf; 2],
        owner: PathPickerOwner,
    ) -> FileChoice {
        let result = (|| {
            let path = paths.get(side).ok_or("Unknown comparison side.")?;
            let service = self
                .service
                .as_ref()
                .ok_or("The system file picker is unavailable. Enter an absolute path instead.")?;
            let request = PathPickerRequest {
                kind: PathPickerKind::File,
                title: format!(
                    "Choose file {} to compare",
                    if side == 0 { "A" } else { "B" }
                ),
                initial_name: path.file_name().map(ToOwned::to_owned),
                initial_directory: path
                    .is_absolute()
                    .then(|| path.parent().unwrap_or(path).to_owned()),
                owner,
            };
            request.validate().map_err(|error| error.to_string())?;
            if let Some(path) = service
                .pick_path(&request, &self.cancel)
                .map_err(|error| error.to_string())?
            {
                midnight_core::validate_picked_path(&path).map_err(|error| error.to_string())?;
                paths[side] = path;
            }
            Ok::<_, String>(())
        })();
        FileChoice {
            paths,
            is_error: result.is_err(),
            external_outcome: None,
            message: result.err().unwrap_or_default(),
        }
    }
}

pub(crate) fn validate(paths: &[PathBuf; 2]) -> Result<(), String> {
    for (side, path) in paths.iter().enumerate() {
        midnight_core::validate_picked_path(path).map_err(|error| {
            format!(
                "File {}: {}\n{}",
                if side == 0 { "A" } else { "B" },
                error.message,
                path.display()
            )
        })?;
    }
    Ok(())
}

pub(crate) fn resolve(
    launch: &FileCompareLaunch,
    cancel: &AtomicBool,
) -> Result<[PathBuf; 2], FileChoice> {
    let mut sides: [Vec<PathBuf>; 2] = Default::default();
    let mut error = None;
    if launch.sources.len() > 2 {
        return Err(FileChoice {
            paths: Default::default(),
            message: "Choose two files to compare.".into(),
            is_error: false,
            external_outcome: None,
        });
    }
    for (side, source) in launch.sources.iter().enumerate() {
        match resolve_side(source, cancel) {
            Ok(paths) => sides[side] = paths,
            Err(message) => {
                error.get_or_insert(message);
            }
        }
    }
    for (side, source) in launch.sources.iter().enumerate() {
        let (directory, entries, view, visible) = match source {
            FileCompareSource::SameName {
                directory,
                entries,
                view,
            } => (directory, entries, view, None),
            FileCompareSource::RootSameName {
                directory,
                entries,
                view,
                visible,
            } => (directory, entries, view, Some(visible.as_ref())),
            _ => continue,
        };
        if launch.sources.len() == 2 && sides[1 - side].len() == 1 {
            match same_name(
                directory,
                entries,
                view,
                visible,
                &sides[1 - side][0],
                cancel,
            ) {
                Ok(path) => sides[side].push(path),
                Err(message) => {
                    error.get_or_insert(message);
                }
            }
        }
    }
    // Two selected files in one panel retain their visible order. Across panels,
    // keep the known file in its physical A/B slot even when the other is missing.
    let paths: [PathBuf; 2] = if launch.sources.len() == 1 && sides[0].len() == 2 {
        [sides[0].remove(0), sides[0].remove(0)]
    } else {
        sides.map(|mut paths| {
            if paths.len() == 1 {
                paths.remove(0)
            } else {
                PathBuf::new()
            }
        })
    };
    if error.is_none() && paths.iter().all(|path| !path.as_os_str().is_empty()) {
        Ok(paths)
    } else {
        Err(FileChoice {
            paths,
            is_error: false,
            external_outcome: None,
            message: error.unwrap_or_else(|| "Choose file A and file B to compare.".into()),
        })
    }
}

fn resolve_side(source: &FileCompareSource, cancel: &AtomicBool) -> Result<Vec<PathBuf>, String> {
    check_cancel(cancel)?;
    match source {
        FileCompareSource::Unspecified
        | FileCompareSource::SameName { .. }
        | FileCompareSource::RootSameName { .. } => Ok(Vec::new()),
        FileCompareSource::Focused(path) | FileCompareSource::Listed { path, .. } => {
            Ok(vec![path.clone()])
        }
        FileCompareSource::Selected {
            entries,
            view,
            selection,
        } => {
            let mut selected = Vec::with_capacity(2);
            for entry in entries.iter() {
                check_cancel(cancel)?;
                if selection.contains_path(&entry.path)
                    && let Some(row) = view.by_id.get(&entry.id)
                {
                    if entry.kind != EntryKind::File || entry.virtual_node.is_some() {
                        return Err(
                            "Comparison requires ordinary native files. Choose files below.".into(),
                        );
                    }
                    selected.push((*row, entry.path.clone()));
                    if selected.len() > 2 {
                        return Err(
                            "The panel selection is ambiguous. Choose two files below.".into()
                        );
                    }
                }
            }
            if selected.len() != selection.len() {
                return Err("The selected files are no longer present in the captured view. Choose files below.".into());
            }
            selected.sort_unstable_by_key(|(row, _)| *row);
            Ok(selected.into_iter().map(|(_, path)| path).collect())
        }
    }
}

fn same_name(
    directory: &Path,
    entries: &[Entry],
    view: &DirectoryIndex,
    visible: Option<&[EntryId]>,
    source: &Path,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let name = source
        .file_name()
        .ok_or("The active file has no native file name.")?;
    let mut named = Vec::new();
    for entry in entries {
        check_cancel(cancel)?;
        if entry.name == name && shown(entry, view, visible) {
            named.push(entry);
        }
    }
    counterpart(directory, view, name, &named)
}

/// Whether the captured view shows this entry (and a tree's root, its visible files).
fn shown(entry: &Entry, view: &DirectoryIndex, visible: Option<&[EntryId]>) -> bool {
    view.by_id.contains_key(&entry.id)
        && visible.is_none_or(|ids| ids.binary_search_by_key(&entry.id.0, |id| id.0).is_ok())
}

/// The one ordinary file among the shown entries called `name`, in listing order.
fn counterpart(
    directory: &Path,
    view: &DirectoryIndex,
    name: &OsStr,
    named: &[&Entry],
) -> Result<PathBuf, String> {
    let mut found = None;
    for &entry in named {
        if entry.kind != EntryKind::File || entry.virtual_node.is_some() {
            return Err(
                "The same-name entry is not an ordinary native file. Choose another file below."
                    .into(),
            );
        }
        if entry.path.parent() != Some(directory) || entry.path.file_name() != Some(name) {
            return Err("The same-name entry does not belong to the captured folder.".into());
        }
        if found.replace(entry).is_some() {
            return Err(
                "The same-name comparison is ambiguous. Choose the second file below.".into(),
            );
        }
    }
    let entry = found.ok_or(
        "No same-name file is visible in the opposite panel. Choose the second file below.",
    )?;
    if view.by_path.get(&entry.path) != Some(&entry.id) {
        return Err("The captured comparison view has inconsistent file identities.".into());
    }
    Ok(entry.path.clone())
}

/// What stepping through the panel listing a comparison was opened from needs, prepared
/// once per window: the listing's files in the panel's order and the other panel's shown
/// entries by name. Only a comparison opened from one panel's focused file and the other
/// panel's same-name file steps.
pub(crate) struct Steps<'a> {
    /// The compared side the listing belongs to.
    side: usize,
    files: Vec<&'a Path>,
    directory: &'a Path,
    view: &'a DirectoryIndex,
    by_name: HashMap<&'a OsStr, Named<'a>>,
}

/// The other panel's shown entries of one name: nearly always one, which needs no
/// allocation of its own.
enum Named<'a> {
    One(&'a Entry),
    Many(Vec<&'a Entry>),
}

impl<'a> Named<'a> {
    fn add(&mut self, entry: &'a Entry) {
        match self {
            Self::One(first) => *self = Self::Many(vec![*first, entry]),
            Self::Many(entries) => entries.push(entry),
        }
    }

    fn as_slice(&self) -> &[&'a Entry] {
        match self {
            Self::One(entry) => std::slice::from_ref(entry),
            Self::Many(entries) => entries,
        }
    }
}

impl<'a> Steps<'a> {
    pub fn new(launch: &'a FileCompareLaunch, cancel: &AtomicBool) -> Result<Option<Self>, String> {
        let [first, second] = &launch.sources[..] else {
            return Ok(None);
        };
        let (side, entries, view, other) = match (first, second) {
            (FileCompareSource::Listed { entries, view, .. }, other) => (0, entries, view, other),
            (other, FileCompareSource::Listed { entries, view, .. }) => (1, entries, view, other),
            _ => return Ok(None),
        };
        let (directory, other_entries, other_view, visible) = match other {
            FileCompareSource::SameName {
                directory,
                entries,
                view,
            } => (directory, entries, view, None),
            FileCompareSource::RootSameName {
                directory,
                entries,
                view,
                visible,
            } => (directory, entries, view, Some(visible.as_ref())),
            _ => return Ok(None),
        };
        // The files in the panel's order, as the viewer steps through them.
        let mut files = Vec::with_capacity(entries.len());
        for entry in entries.iter() {
            check_cancel(cancel)?;
            if entry.kind == EntryKind::File
                && let (Some(row), Some(path)) = (view.by_id.get(&entry.id), entry.native_path())
            {
                files.push((*row, path));
            }
        }
        files.sort_unstable_by_key(|(row, _)| *row);
        let mut by_name: HashMap<&OsStr, Named> = HashMap::with_capacity(other_entries.len());
        for entry in other_entries.iter() {
            check_cancel(cancel)?;
            if shown(entry, other_view, visible) {
                by_name
                    .entry(entry.name.as_os_str())
                    .and_modify(|named| named.add(entry))
                    .or_insert(Named::One(entry));
            }
        }
        Ok(Some(Self {
            side,
            files: files.into_iter().map(|(_, path)| path).collect(),
            directory,
            view: other_view,
            by_name,
        }))
    }

    /// The files before and after the compared one that have a same-name file in the
    /// other panel, wrapping around the listing as the viewer does. A compared file that
    /// is not in the listing (typed or browsed) has none.
    pub fn adjacent(
        &self,
        paths: &[PathBuf; 2],
        cancel: &AtomicBool,
    ) -> Result<AdjacentPairs, String> {
        let count = self.files.len();
        // The same bytes first, as a pair from the listing or a step has: comparing paths by
        // their components costs several times more.
        let compared = paths[self.side].as_path();
        let Some(current) = self
            .files
            .iter()
            .position(|path| path.as_os_str() == compared.as_os_str())
            .or_else(|| self.files.iter().position(|path| *path == compared))
        else {
            return Ok(AdjacentPairs::default());
        };
        let pair = |backwards: bool| {
            for step in 1..count {
                check_cancel(cancel)?;
                let index = if backwards {
                    (current + count - step) % count
                } else {
                    (current + step) % count
                };
                let path = self.files[index];
                let Some(name) = path.file_name() else {
                    continue;
                };
                let named = self.by_name.get(name).map_or(&[][..], Named::as_slice);
                if let Ok(other) = counterpart(self.directory, self.view, name, named) {
                    let mut pair: [PathBuf; 2] = Default::default();
                    pair[self.side] = path.to_owned();
                    pair[1 - self.side] = other;
                    return Ok(Some(pair));
                }
            }
            Ok::<_, String>(None)
        };
        Ok(AdjacentPairs {
            listed: true,
            previous: pair(true)?,
            next: pair(false)?,
        })
    }
}
