//! A sort by creation time or link target reads its facts once per native entry
//! (`directory_listing::read_sort_facts`).
use super::read_sort_facts;
use midnight_core::{
    Cancellation, Entry, EntryId, EntryKind, FsError, IconKey, IconPixels, IconService,
    LocationService, NavigationLocation, OpenEntryResult, OpenService, PropertyService,
    ShellFlavor, SortColumn, SortSpec, TerminalProcess, TerminalRequest, TerminalService,
    sort_entries,
};
use std::{
    collections::HashMap,
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Creation times by name, with or without the folder pass; links point at `/<name>`.
#[derive(Default)]
struct Facts {
    folder_pass: bool,
    created: HashMap<OsString, SystemTime>,
    asked: Mutex<Vec<PathBuf>>,
    passes: Mutex<usize>,
}
impl IconService for Facts {
    fn load_icon(&self, _: &IconKey) -> Result<Option<IconPixels>, FsError> {
        Ok(None)
    }
}
impl TerminalService for Facts {
    fn shell_flavor(&self) -> ShellFlavor {
        ShellFlavor::Posix
    }
    fn launch_terminal(&self, _: &TerminalRequest) -> Result<Box<dyn TerminalProcess>, FsError> {
        unreachable!()
    }
}
impl PropertyService for Facts {
    fn show_properties(&self, _: &[PathBuf]) -> Result<bool, FsError> {
        unreachable!()
    }
}
impl LocationService for Facts {
    fn locations(&self) -> Result<Vec<NavigationLocation>, FsError> {
        unreachable!()
    }
}
impl OpenService for Facts {
    fn open_entry(&self, _: &Path) -> Result<OpenEntryResult, FsError> {
        unreachable!()
    }
    fn read_link_target(&self, link: &Path) -> Result<Option<PathBuf>, FsError> {
        self.asked.lock().unwrap().push(link.to_owned());
        Ok(Some(Path::new("/").join(link.file_name().unwrap())))
    }
    fn creation_time(&self, path: &Path) -> Result<Option<SystemTime>, FsError> {
        self.asked.lock().unwrap().push(path.to_owned());
        Ok(self.created.get(path.file_name().unwrap()).copied())
    }
    fn folder_creation_times(
        &self,
        _: &Path,
        _: &Cancellation,
    ) -> Option<HashMap<OsString, SystemTime>> {
        *self.passes.lock().unwrap() += 1;
        self.folder_pass.then(|| self.created.clone())
    }
}

fn folder() -> PathBuf {
    std::env::temp_dir().join("sort-facts")
}

fn entries() -> Vec<Entry> {
    [
        (1, "b.txt", EntryKind::File),
        (2, "a.txt", EntryKind::File),
        (3, "c-link", EntryKind::Symlink),
        (4, "z-link", EntryKind::Symlink),
        (5, "no-time.txt", EntryKind::File),
    ]
    .into_iter()
    .map(|(id, name, kind)| Entry::new(EntryId(id), folder().join(name), kind))
    .collect()
}

fn facts(folder_pass: bool) -> Facts {
    let at = |seconds| UNIX_EPOCH + Duration::from_secs(seconds);
    Facts {
        folder_pass,
        created: [("b.txt", 10), ("a.txt", 30), ("c-link", 20), ("z-link", 5)]
            .into_iter()
            .map(|(name, seconds)| (OsString::from(name), at(seconds)))
            .collect(),
        ..Facts::default()
    }
}

fn ids(entries: &[Entry]) -> Vec<u64> {
    entries.iter().map(|entry| entry.id.0).collect()
}

fn sorted(entries: &mut [Entry], column: SortColumn, descending: bool) -> Vec<u64> {
    sort_entries(entries, SortSpec { column, descending });
    ids(entries)
}

#[test]
fn creation_times_come_from_one_folder_pass_and_order_the_listing() {
    let service = facts(true);
    let mut rows = entries();
    assert!(read_sort_facts(
        &mut rows,
        &folder(),
        SortColumn::Created,
        &service,
        &Cancellation::default(),
    ));
    assert_eq!(*service.passes.lock().unwrap(), 1);
    assert!(
        service.asked.lock().unwrap().is_empty(),
        "no request per file"
    );
    // Oldest first; the file without a creation time stays last in both directions.
    assert_eq!(
        sorted(&mut rows, SortColumn::Created, false),
        [4, 1, 3, 2, 5]
    );
    assert_eq!(
        sorted(&mut rows, SortColumn::Created, true),
        [2, 3, 1, 4, 5]
    );
    // Rows that already hold the facts, as a re-sort's cloned rows do, are not read again.
    assert!(read_sort_facts(
        &mut rows,
        &folder(),
        SortColumn::Created,
        &service,
        &Cancellation::default(),
    ));
    assert_eq!(*service.passes.lock().unwrap(), 1);
}

#[test]
fn without_a_folder_pass_each_entry_is_asked_once() {
    let service = facts(false);
    let mut rows = entries();
    assert!(read_sort_facts(
        &mut rows,
        &folder(),
        SortColumn::Created,
        &service,
        &Cancellation::default(),
    ));
    assert_eq!(service.asked.lock().unwrap().len(), 5);
    assert_eq!(
        sorted(&mut rows, SortColumn::Created, false),
        [4, 1, 3, 2, 5]
    );
}

#[test]
fn link_targets_are_read_for_links_only_and_keep_the_creation_times() {
    let service = facts(true);
    let mut rows = entries();
    let cancel = Cancellation::default();
    assert!(read_sort_facts(
        &mut rows,
        &folder(),
        SortColumn::Created,
        &service,
        &cancel
    ));
    assert!(read_sort_facts(
        &mut rows,
        &folder(),
        SortColumn::LinkTarget,
        &service,
        &cancel
    ));
    let asked = service.asked.lock().unwrap().clone();
    assert_eq!(asked, [folder().join("c-link"), folder().join("z-link")]);
    for row in &rows {
        let link = matches!(row.kind, EntryKind::DirectoryLink | EntryKind::Symlink);
        assert_eq!(row.sort_facts().unwrap().link_target.is_some(), link);
    }
    // Links by target; files have none and follow them, by name.
    assert_eq!(
        sorted(&mut rows, SortColumn::LinkTarget, false),
        [3, 4, 2, 1, 5]
    );
    assert_eq!(
        sorted(&mut rows, SortColumn::LinkTarget, true),
        [4, 3, 2, 1, 5]
    );
    assert_eq!(
        sorted(&mut rows, SortColumn::Created, false),
        [4, 1, 3, 2, 5]
    );
}

#[test]
fn a_cancelled_read_reports_it_and_other_columns_read_nothing() {
    let service = facts(false);
    let mut rows = entries();
    assert!(read_sort_facts(
        &mut rows,
        &folder(),
        SortColumn::Attributes,
        &service,
        &Cancellation::default(),
    ));
    assert_eq!(*service.passes.lock().unwrap(), 0);
    let cancel = Cancellation::default();
    cancel.cancel();
    assert!(!read_sort_facts(
        &mut rows,
        &folder(),
        SortColumn::Created,
        &service,
        &cancel
    ));
}
