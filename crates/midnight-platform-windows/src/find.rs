//! Read-only native Find handles and bounded native directory records.
use crate::{directory_records::Cursor, mutation::native, reparse::Native};
use midnight_core::*;
use std::{
    cell::OnceCell,
    collections::VecDeque,
    ffi::OsString,
    fs::{File, OpenOptions},
    io::{self, Read},
    mem::size_of,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::Arc,
    time::SystemTime,
};
use windows_sys::{
    Wdk::Storage::FileSystem::{FILE_OPEN, FILE_SEQUENTIAL_ONLY},
    Win32::Storage::FileSystem::*,
};

/// Cloud-state attributes change when a placeholder hydrates, dehydrates or is pinned,
/// without any change to its content. They are excluded from the content revision.
const VOLATILE_ATTRIBUTES: u32 = FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_PINNED
    | FILE_ATTRIBUTE_UNPINNED
    | FILE_ATTRIBUTE_RECALL_ON_OPEN
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;

impl FindService for crate::WindowsFileSystem {
    /// The system's ANSI code page, in which Windows programs wrote legacy text.
    fn legacy_code_page(&self) -> u16 {
        // SAFETY: GetACP takes no arguments and only reads the system's setting.
        let code_page = unsafe { windows_sys::Win32::Globalization::GetACP() };
        u16::try_from(code_page).unwrap_or(1252)
    }
    fn open_find_source(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<Box<dyn FindSource>, FsError> {
        checked(cancel, path)?;
        native_path(path)?;
        let probe = open_path(path, FILE_READ_ATTRIBUTES)?;
        let (entry, native) = snapshot(&probe, path)?;
        ordinary(&entry)?;
        let file = if entry.kind == EntryKind::Directory {
            let file = open_path(
                path,
                FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY | FILE_TRAVERSE,
            )?;
            if !snapshot(&file, path)?.0.matches_capture(&entry) {
                return Err(changed(path));
            }
            file
        } else {
            probe
        };
        Ok(Box::new(Source::new(entry, native, file)))
    }
    fn storage(&self, path: &Path) -> Option<StorageKind> {
        Some(StorageService::storage_kind(self, path).unwrap_or_default())
    }
}
struct Pending {
    name: OsString,
    native: Native,
    size: u64,
    modified: Option<SystemTime>,
}
struct Source {
    entry: FindEntry,
    native: Native,
    /// Shared with the child files described by their records, which open themselves
    /// relative to it.
    file: Arc<File>,
    pending: VecDeque<Pending>,
    cursor: Cursor,
    reader: Option<File>,
    /// `file` itself was opened to read the content (`RecordFile::pin_for_content`), so
    /// the first read needs no second open.
    readable: bool,
}
impl Source {
    fn new(entry: FindEntry, native: Native, file: File) -> Self {
        Self {
            entry,
            native,
            file: Arc::new(file),
            pending: VecDeque::new(),
            cursor: Cursor::default(),
            reader: None,
            readable: false,
        }
    }
    fn child(&self, pending: Pending) -> Result<FindChild, FsError> {
        let path = self.entry.path.join(&pending.name);
        // The directory record already carries the reparse tag: a link is skipped
        // without being opened. Cloud placeholders are ordinary files/directories.
        if pending.native.link() {
            return Ok(FindChild::Skipped {
                path,
                reason: FindSkipReason::Link,
            });
        }
        // A file is described by its record and opened only if the search needs it
        // (a match to publish, content to read): most files examined never match.
        if !pending.native.directory() {
            return Ok(FindChild::Entry(Box::new(RecordFile::new(
                self, pending, path,
            ))));
        }
        // One no-follow open per child directory, with listing access.
        let file = native::open_relative(
            &self.file,
            &pending.name,
            FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY | FILE_TRAVERSE | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            0,
        )
        .map_err(|error| FsError::from_io("find child", &path, error))?;
        let (entry, native) = snapshot(&file, &path)?;
        if matches!(entry.kind, EntryKind::DirectoryLink | EntryKind::Symlink) {
            return Ok(FindChild::Skipped {
                path,
                reason: FindSkipReason::Link,
            });
        }
        if entry.identity.device != self.entry.identity.device {
            return Ok(FindChild::Skipped {
                path,
                reason: FindSkipReason::MountBoundary,
            });
        }
        Ok(FindChild::Entry(Box::new(Source::new(entry, native, file))))
    }
    fn fill_names(&mut self) -> Result<(), FsError> {
        let pending = &mut self.pending;
        self.cursor
            .next_batch(&self.file, &mut |record| {
                pending.push_back(Pending {
                    name: OsString::from_wide(record.name),
                    native: record.native,
                    size: record.size,
                    modified: record.modified(),
                });
                Ok(())
            })
            .map_err(|error| FsError::from_io("find directory", &self.entry.path, error))
    }
}
impl FindSource for Source {
    fn entry(&self) -> &FindEntry {
        &self.entry
    }
    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        checked(cancel, &self.entry.path)?;
        let visible = open_path(&self.entry.path, FILE_READ_ATTRIBUTES)?;
        unchanged(&self.entry, &snapshot(&visible, &self.entry.path)?.0)?;
        unchanged(&self.entry, &snapshot(&self.file, &self.entry.path)?.0)
    }
    /// The object read, through the handle that read it, without reopening its path.
    fn verify_read(&self, cancel: &Cancellation) -> Result<(), FsError> {
        checked(cancel, &self.entry.path)?;
        let file = self.reader.as_ref().unwrap_or(&self.file);
        unchanged(&self.entry, &snapshot(file, &self.entry.path)?.0)
    }
    fn next_child(&mut self, cancel: &Cancellation) -> Result<Option<FindChild>, FsError> {
        if self.entry.kind != EntryKind::Directory {
            return Err(find_error(
                &self.entry.path,
                io::ErrorKind::InvalidInput,
                "Find source is not a directory.",
            ));
        }
        loop {
            checked(cancel, &self.entry.path)?;
            if let Some(pending) = self.pending.pop_front() {
                return Ok(Some(match self.child(pending) {
                    Ok(child) => child,
                    Err(error) => FindChild::Failed(error),
                }));
            }
            if self.cursor.ended() {
                return Ok(None);
            }
            self.fill_names()?;
            // The directory's path binding (its identity) is revalidated after each
            // native batch that read entries, before any of them is handed out, not once
            // per child: every child of a batch is opened relative to the retained
            // handle, and every result is revalidated by path again before publication.
            // The directory itself was opened relative to its revalidated parent (or by
            // its path, as a root), so an empty directory and the end of a listing need
            // no check of their own. Entries created, removed or renamed inside the
            // directory meanwhile do not abort its enumeration.
            if !self.pending.is_empty() {
                self.revalidate(cancel)?;
            }
        }
    }
    fn read_chunk(&mut self, buffer: &mut [u8], cancel: &Cancellation) -> Result<usize, FsError> {
        checked(cancel, &self.entry.path)?;
        if self.entry.kind != EntryKind::File {
            return Err(find_error(
                &self.entry.path,
                io::ErrorKind::InvalidInput,
                "Directory content is not a byte stream.",
            ));
        }
        if self.readable {
            return (&*self.file)
                .read(buffer)
                .map_err(|error| FsError::from_io("find content", &self.entry.path, error));
        }
        if self.reader.is_none() {
            // Find is a live read-only scan: do not deny an application's log
            // writer. Identity, size, write and creation times and attributes are checked
            // before/after reading (a ChangeTime that moved alone is accepted, see
            // `unchanged`); concurrent edits produce an explicit incomplete result. The pinned object
            // is reopened, never its path; a cloud placeholder or deduplicated file is
            // read through its filter instead of returning the raw reparse stub.
            let reader = crate::reparse::reopen_content(
                &self.file,
                self.native,
                FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            )
            .map_err(|error| FsError::from_io("find content", &self.entry.path, error))?;
            unchanged(&self.entry, &snapshot(&reader, &self.entry.path)?.0)?;
            self.reader = Some(reader);
        }
        match &mut self.reader {
            Some(reader) => reader
                .read(buffer)
                .map_err(|error| FsError::from_io("find content", &self.entry.path, error)),
            None => Err(find_error(
                &self.entry.path,
                io::ErrorKind::Other,
                "Find content reader is unavailable.",
            )),
        }
    }
}
/// A child file described by its directory record: name, size, modification time and
/// attributes, on its parent's volume (a file is never a mount point). It is opened
/// relative to its pinned parent, without following a link, the first time the search
/// needs the object (`pin`, `revalidate`, `read_chunk`); from then on its facts are the
/// opened object's own. Until then it has no identity or revision.
struct RecordFile {
    parent: Arc<File>,
    name: OsString,
    entry: FindEntry,
    opened: OnceCell<Source>,
}
impl RecordFile {
    fn new(parent: &Source, pending: Pending, path: PathBuf) -> Self {
        Self {
            parent: parent.file.clone(),
            name: pending.name,
            entry: FindEntry {
                path,
                kind: EntryKind::File,
                identity: TransferIdentity {
                    device: parent.entry.identity.device,
                    object: [0; 16],
                },
                revision: FindRevision([0; 6]),
                metadata: EntryMetadata {
                    size: Some(pending.size),
                    modified: pending.modified,
                    native_attributes: Some(pending.native.attributes),
                    ..Default::default()
                },
            },
            opened: OnceCell::new(),
        }
    }
    fn opened(&self, cancel: &Cancellation) -> Result<&Source, FsError> {
        if let Some(source) = self.opened.get() {
            return Ok(source);
        }
        checked(cancel, &self.entry.path)?;
        let file = self
            .open(FILE_READ_ATTRIBUTES | SYNCHRONIZE, 0)
            .map_err(|error| FsError::from_io("find child", &self.entry.path, error))?;
        self.pinned(file, false)
    }
    fn open(&self, access: u32, options: u32) -> io::Result<File> {
        native::open_relative(
            &self.parent,
            &self.name,
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            options,
        )
    }
    /// The source of the object `file` opened, when it is still a file on this volume.
    fn pinned(&self, file: File, readable: bool) -> Result<&Source, FsError> {
        let path = &self.entry.path;
        let (entry, native) = snapshot(&file, path)?;
        // Replaced since the directory was read: by a directory, a link or an object
        // on another volume.
        if entry.kind != EntryKind::File || entry.identity.device != self.entry.identity.device {
            return Err(changed(path));
        }
        let mut source = Source::new(entry, native, file);
        // A filtered file (a cloud placeholder, now) is read through its filter.
        source.readable = readable && !native.filtered();
        Ok(self.opened.get_or_init(|| source))
    }
}
impl FindSource for RecordFile {
    fn entry(&self) -> &FindEntry {
        self.opened
            .get()
            .map_or(&self.entry, |source| &source.entry)
    }
    fn pin(&mut self, cancel: &Cancellation) -> Result<(), FsError> {
        self.opened(cancel).map(|_| ())
    }
    /// One open with read access, where `pin` and the first read would open the file
    /// twice (and query it twice). A record with a reparse point (a cloud placeholder,
    /// a deduplicated file) and a file this account may not read take the two opens,
    /// so the read reports such a file as before.
    fn pin_for_content(&mut self, cancel: &Cancellation) -> Result<(), FsError> {
        if self.opened.get().is_some() {
            return Ok(());
        }
        checked(cancel, &self.entry.path)?;
        let reparse = self
            .entry
            .metadata
            .native_attributes
            .is_none_or(|attributes| attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0);
        if !reparse
            && let Ok(file) = self.open(
                FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                FILE_SEQUENTIAL_ONLY,
            )
        {
            return self.pinned(file, true).map(|_| ());
        }
        self.opened(cancel).map(|_| ())
    }
    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        self.opened(cancel)?.revalidate(cancel)
    }
    fn verify_read(&self, cancel: &Cancellation) -> Result<(), FsError> {
        self.opened(cancel)?.verify_read(cancel)
    }
    fn next_child(&mut self, _cancel: &Cancellation) -> Result<Option<FindChild>, FsError> {
        Err(find_error(
            &self.entry.path,
            io::ErrorKind::InvalidInput,
            "Find source is not a directory.",
        ))
    }
    fn read_chunk(&mut self, buffer: &mut [u8], cancel: &Cancellation) -> Result<usize, FsError> {
        self.opened(cancel)?;
        match self.opened.get_mut() {
            Some(source) => source.read_chunk(buffer, cancel),
            None => Err(find_error(
                &self.entry.path,
                io::ErrorKind::Other,
                "Find content reader is unavailable.",
            )),
        }
    }
}

fn open_path(path: &Path, access: u32) -> Result<File, FsError> {
    OpenOptions::new()
        .access_mode(access)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(native_path(path)?)
        .map_err(|error| FsError::from_io("find source", path, error))
}
fn ordinary(entry: &FindEntry) -> Result<(), FsError> {
    if matches!(entry.kind, EntryKind::File | EntryKind::Directory) {
        Ok(())
    } else {
        Err(find_error(
            &entry.path,
            io::ErrorKind::Unsupported,
            "Find roots/results must be ordinary native files or directories; links are not followed.",
        ))
    }
}
/// Captures a node's facts. Its localized modification time is left to the engine, which
/// formats only the matches it keeps: most examined nodes never match.
fn snapshot(file: &File, path: &Path) -> Result<(FindEntry, Native), FsError> {
    // SAFETY: the owned live handle is only queried for its native type.
    if unsafe { GetFileType(file.as_raw_handle()) } != FILE_TYPE_DISK {
        return Err(find_error(
            path,
            io::ErrorKind::Unsupported,
            "Find does not open device or special-file content.",
        ));
    }
    let metadata = file
        .metadata()
        .map_err(|error| FsError::from_io("find metadata", path, error))?;
    let mut basic = FILE_BASIC_INFO::default();
    // SAFETY: the owned live handle and writable fixed-size FILE_BASIC_INFO
    // remain valid for this synchronous query. ChangeTime catches ordinary edits
    // even when an application restores the file's LastWriteTime afterwards.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            (&mut basic as *mut FILE_BASIC_INFO).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    } == 0
    {
        return Err(FsError::from_io(
            "find revision",
            path,
            io::Error::last_os_error(),
        ));
    }
    // Only name-surrogate reparse points are links; cloud placeholders, deduplicated and
    // WOF-compressed entries are ordinary files and directories.
    let native = Native::of(file, metadata.file_attributes())
        .map_err(|error| FsError::from_io("find metadata", path, error))?;
    let attributes = native.attributes;
    let directory = native.directory();
    let identity = native::local_identity(file)
        .map_err(|error| FsError::from_io("find identity", path, error))?;
    let kind = native.kind();
    // A directory's size, times and attributes change with every entry created, removed
    // or renamed inside it. Enumeration uses the pinned handle and result navigation
    // needs only its identity, so a directory revision carries no content state: such
    // changes must not abort the rest of the directory (as on Linux).
    let revision = if kind == EntryKind::Directory {
        FindRevision([0; 6])
    } else {
        FindRevision([
            metadata.file_size(),
            metadata.last_write_time(),
            metadata.creation_time(),
            u64::from(attributes & !VOLATILE_ATTRIBUTES),
            basic.ChangeTime as u64,
            0,
        ])
    };
    let entry = FindEntry {
        path: path.to_owned(),
        kind,
        identity: TransferIdentity {
            device: identity.volume,
            object: identity.id,
        },
        revision,
        metadata: EntryMetadata {
            size: (!directory).then_some(metadata.file_size()),
            modified: metadata.modified().ok(),
            native_attributes: Some(attributes),
            ..Default::default()
        },
    };
    Ok((entry, native))
}
fn checked(cancel: &Cancellation, path: &Path) -> Result<(), FsError> {
    if cancel.is_cancelled() {
        Err(find_error(
            path,
            io::ErrorKind::Interrupted,
            "Find cancelled.",
        ))
    } else {
        Ok(())
    }
}
fn changed(path: &Path) -> FsError {
    find_error(
        path,
        io::ErrorKind::InvalidData,
        "Find object identity or revision changed.",
    )
}

/// Ok when `now` is still the `captured` object at the same revision, where a ChangeTime
/// that moved alone counts as the same (`FindEntry::matches_capture_except_change_time`:
/// endpoint protection tags a file with extended attributes within a second of its first
/// read, Find's own reads included); otherwise the `changed` error naming each fact that
/// differs, so that a report says what changed.
fn unchanged(captured: &FindEntry, now: &FindEntry) -> Result<(), FsError> {
    if now.matches_capture_except_change_time(captured) {
        return Ok(());
    }
    let mut error = changed(&captured.path);
    let differences = describe_changes(captured, now);
    if !differences.is_empty() {
        error.message = format!("{} Changed: {}.", error.message, differences.join(", "));
    }
    Err(error)
}

/// The facts of `revision` (`snapshot`) that differ, as "name before → after".
fn describe_changes(captured: &FindEntry, now: &FindEntry) -> Vec<String> {
    let mut differences = Vec::new();
    if now.path != captured.path {
        differences.push("path".to_owned());
    }
    if now.kind != captured.kind {
        differences.push(format!("kind {:?} → {:?}", captured.kind, now.kind));
    }
    if now.identity != captured.identity {
        differences.push("file identity".to_owned());
    }
    const FACTS: [&str; 6] = [
        "size",
        "last write time",
        "creation time",
        "attributes",
        "change time",
        "reserved",
    ];
    for (index, name) in FACTS.iter().enumerate() {
        let (before, after) = (captured.revision.0[index], now.revision.0[index]);
        if before != after {
            differences.push(if *name == "attributes" {
                format!("{name} {before:#x} → {after:#x}")
            } else {
                format!("{name} {before} → {after}")
            });
        }
    }
    differences
}

// Verbatim native paths retain reserved-looking names and trailing spaces as
// filesystem names instead of allowing the Win32 DOS parser to retarget them.
fn native_path(path: &Path) -> Result<PathBuf, FsError> {
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, Component::CurDir | Component::ParentDir))
    {
        return Err(find_error(
            path,
            io::ErrorKind::InvalidInput,
            "An absolute native Find path is required.",
        ));
    }
    let units: Vec<_> = path.as_os_str().encode_wide().collect();
    if units.contains(&0)
        || units
            .split(|unit| *unit == 47 || *unit == 92)
            .any(|part| part == [46] || part == [46, 46])
    {
        return Err(find_error(
            path,
            io::ErrorKind::InvalidInput,
            "NUL and dot path steps are not accepted.",
        ));
    }
    let prefix = match path.components().next() {
        Some(Component::Prefix(prefix)) => prefix.kind(),
        _ => {
            return Err(find_error(
                path,
                io::ErrorKind::InvalidInput,
                "A native drive or UNC root is required.",
            ));
        }
    };
    let mut result: Vec<u16> = match prefix {
        Prefix::VerbatimDisk(_) | Prefix::VerbatimUNC(_, _) => return Ok(path.to_owned()),
        Prefix::Disk(_) => r"\\?\".encode_utf16().collect(),
        Prefix::UNC(_, _) => r"\\?\UNC\".encode_utf16().collect(),
        _ => {
            return Err(find_error(
                path,
                io::ErrorKind::Unsupported,
                "Find rejects device and special namespaces.",
            ));
        }
    };
    let skip = usize::from(matches!(prefix, Prefix::UNC(_, _))) * 2;
    result.extend(
        units
            .into_iter()
            .skip(skip)
            .map(|unit| if unit == 47 { 92 } else { unit }),
    );
    Ok(PathBuf::from(OsString::from_wide(&result)))
}
