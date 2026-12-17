//! Transitional adapter for an already captured read-only archive session.
use super::{
    ArchiveTarget, MountedFilesystem, OpenedLocation, ProviderEntry, ProviderError, ProviderTarget,
};
use midnight_core::{
    ArchiveLocation, ArchiveMount, ArchiveNode, Cancellation, EntryKind, EntryMetadata, FsError,
    NodeToken,
};
use midnight_plugin_host::{ContentSource, Error};
use std::{
    collections::{HashMap, HashSet, hash_map},
    fmt, io,
    sync::{Arc, Mutex},
};

/// Raw and caption bytes along one address (its components and trail), not of a
/// listing: neither how many members a folder lists nor their names are limited.
const MAX_ADDRESS_NAMES_BYTES: usize = 8 * 1024 * 1024;
const MAX_READ_BYTES: u32 = 256 * 1024;
const MAX_COMPONENTS: usize = 256;
const MAX_LOCATOR_BYTES: usize = 64 * 1024;
/// Rows validated between two cancellation checks of a listing.
const CANCEL_STRIDE: usize = 4096;

#[derive(Clone)]
struct Record {
    parent: Option<u64>,
    kind: EntryKind,
    node: Option<ArchiveNode>,
}

struct Records {
    nodes: HashMap<u64, Record>,
}

struct CapturedArchive {
    /// The only mount reference: `captured` keeps the address and trail without one,
    /// so a release hands exactly this reference on.
    mount: Arc<dyn ArchiveMount>,
    captured: ArchiveLocation,
    records: Mutex<Records>,
}

/// Reuse a completed backend listing, retaining its exact raw archive records.
/// Source validation remains mandatory; no listing, extraction or native path synthesis occurs.
/// The seeded root is consumed once and must be replaced on root refresh.
pub(crate) fn captured_archive_root(
    location: &ArchiveLocation,
    entries: &[midnight_core::Entry],
    cancel: &Cancellation,
) -> Result<OpenedLocation, ProviderError> {
    super::root_seed::preflight(entries, cancel)?;
    let (root, captured) = capture_location(location, cancel)?;
    let mut nodes = Vec::with_capacity(entries.len());
    let mut rows = Vec::with_capacity(entries.len());
    for entry in entries {
        super::registry::check_cancel(cancel)?;
        let node = entry
            .virtual_node
            .as_deref()
            .ok_or(ProviderError::InvalidResponse(
                "native entry in archive root snapshot",
            ))?;
        if !entry.path.as_os_str().is_empty()
            || entry.id.0 != node.id.entry
            || entry.kind != node.kind
            || entry.metadata.size != node.size
            || entry.display_name != node.display_name
            || entry.name != std::ffi::OsStr::new(&node.display_name)
        {
            return Err(ProviderError::InvalidResponse(
                "invalid archive root snapshot",
            ));
        }
        nodes.push(node.clone());
        rows.push(ProviderEntry {
            token: token(captured.mount.id(), node.id.entry)?,
            raw_name: node.raw_name.clone(),
            display_name: entry.display_name.clone(),
            kind: node.kind,
            metadata: entry.metadata.clone(),
        });
    }
    captured.validate_rows(location.directory, &nodes, cancel)?;
    captured.install(nodes)?;
    check(captured.mount.as_ref(), cancel)?;
    super::root_seed::wrap(
        OpenedLocation {
            root,
            mount: Arc::new(captured),
        },
        rows,
        super::root_seed::RootReadPolicy::CapturedOnce,
        cancel,
    )
}

/// Backend only. Does not discover plugins, open a native path or restore an address.
pub fn captured_archive(
    location: &ArchiveLocation,
    cancel: &Cancellation,
) -> Result<OpenedLocation, ProviderError> {
    let (root, captured) = capture_location(location, cancel)?;
    Ok(OpenedLocation {
        root,
        mount: Arc::new(captured),
    })
}

fn capture_location(
    location: &ArchiveLocation,
    cancel: &Cancellation,
) -> Result<(NodeToken, CapturedArchive), ProviderError> {
    super::registry::check_cancel(cancel)?;
    let mount = location.mount.clone().ok_or(ProviderError::Unavailable)?;
    if mount.id() == 0
        || location.address.source_version.is_empty()
        || location.address.source_version.len() > 256
        || location.trail.is_empty()
        || location.trail.len() > MAX_COMPONENTS + 1
        || location.address.components.len() + 1 != location.trail.len()
        || location.trail.first().map(|row| row.0) != Some(1)
        || location.trail.last().map(|row| row.0) != Some(location.directory)
    {
        return Err(ProviderError::InvalidResponse(
            "invalid captured archive location",
        ));
    }
    location
        .address
        .validate()
        .map_err(|_| ProviderError::InvalidResponse("invalid captured archive address"))?;
    location.trail.iter().try_fold(
        location
            .address
            .components
            .iter()
            .map(Vec::len)
            .sum::<usize>(),
        |total, (_, caption)| {
            let total = total.saturating_add(caption.len());
            if caption.len() > MAX_LOCATOR_BYTES || total > MAX_ADDRESS_NAMES_BYTES {
                Err(ProviderError::ResourceLimited)
            } else {
                Ok(total)
            }
        },
    )?;
    check(mount.as_ref(), cancel)?;
    let root = token(mount.id(), location.directory)?;
    let mut nodes = HashMap::new();
    let mut parent = None;
    for (id, _) in &location.trail {
        if *id == 0 || nodes.contains_key(id) {
            return Err(ProviderError::InvalidResponse(
                "invalid archive parent trail",
            ));
        }
        nodes.insert(
            *id,
            Record {
                parent,
                kind: EntryKind::Directory,
                node: None,
            },
        );
        parent = Some(*id);
    }
    let captured = ArchiveLocation {
        mount: None,
        address: location.address.clone(),
        directory: location.directory,
        trail: location.trail.clone(),
    };
    check(mount.as_ref(), cancel)?;
    Ok((
        root,
        CapturedArchive {
            mount,
            captured,
            records: Mutex::new(Records { nodes }),
        },
    ))
}

impl CapturedArchive {
    fn base_index(&self, id: u64) -> Option<usize> {
        self.captured.trail.iter().position(|row| row.0 == id)
    }

    fn validate_member(
        &self,
        id: u64,
        record: &Record,
        node: &ArchiveNode,
    ) -> Result<(), ProviderError> {
        if node.id.mount != self.mount.id()
            || node.id.entry != id
            || record.parent != Some(node.parent)
            || record.kind != node.kind
        {
            return Err(ProviderError::InvalidResponse(
                "invalid retained archive member",
            ));
        }
        if node.raw_name.len() > MAX_LOCATOR_BYTES || node.display_name.len() > MAX_LOCATOR_BYTES {
            return Err(ProviderError::ResourceLimited);
        }
        let raw = node.raw_name.as_ref();
        if raw.is_empty()
            || raw == b"."
            || raw == b".."
            || raw.iter().any(|byte| b"/\\:\0".contains(byte))
        {
            return Err(ProviderError::InvalidResponse(
                "invalid archive member locator",
            ));
        }
        Ok(())
    }

    fn archive_target(
        &self,
        token: &NodeToken,
        cancel: &Cancellation,
    ) -> Result<ArchiveTarget, ProviderError> {
        let (id, record) = self.record(token)?;
        let (directory, member) = match record.kind {
            EntryKind::Directory => (id, None),
            EntryKind::File => {
                let member = record
                    .node
                    .as_ref()
                    .ok_or(ProviderError::InvalidResponse("missing archive member"))?;
                self.validate_member(id, &record, member)?;
                (member.parent, Some(member.clone()))
            }
            EntryKind::DirectoryLink | EntryKind::Symlink | EntryKind::Other => {
                return Err(ProviderError::Unsupported);
            }
        };
        let mut chain = Vec::new();
        let mut seen = HashSet::new();
        let mut current = directory;
        let mut raw_bytes = 0usize;
        let mut names_bytes =
            self.captured.trail[0]
                .1
                .len()
                .saturating_add(member.as_ref().map_or(0, |node| {
                    node.raw_name.len().saturating_add(node.display_name.len())
                }));
        let records = self
            .records
            .lock()
            .map_err(|_| super::registry::poisoned())?;
        loop {
            super::registry::check_cancel(cancel)?;
            if !seen.insert(current) {
                return Err(ProviderError::InvalidResponse(
                    "cyclic archive parent trail",
                ));
            }
            let record = records
                .nodes
                .get(&current)
                .ok_or(ProviderError::InvalidResponse("unknown archive parent"))?;
            if record.kind != EntryKind::Directory {
                return Err(ProviderError::InvalidResponse(
                    "archive parent is not a directory",
                ));
            }
            if current == 1 {
                if record.parent.is_some() {
                    return Err(ProviderError::InvalidResponse(
                        "invalid archive root parent",
                    ));
                }
                break;
            }
            if chain.len() >= MAX_COMPONENTS {
                return Err(ProviderError::ResourceLimited);
            }
            let parent = record
                .parent
                .ok_or(ProviderError::InvalidResponse("missing archive parent"))?;
            let (raw, caption) = if let Some(index) = self.base_index(current) {
                if index == 0 || parent != self.captured.trail[index - 1].0 {
                    return Err(ProviderError::InvalidResponse(
                        "captured archive parent changed",
                    ));
                }
                let raw = &self.captured.address.components[index - 1];
                if let Some(node) = &record.node {
                    self.validate_member(current, record, node)?;
                    if node.raw_name.as_ref() != raw.as_slice() {
                        return Err(ProviderError::InvalidResponse(
                            "captured archive name changed",
                        ));
                    }
                }
                (raw.clone(), self.captured.trail[index].1.clone())
            } else {
                let node = record
                    .node
                    .as_ref()
                    .ok_or(ProviderError::InvalidResponse("missing archive ancestor"))?;
                self.validate_member(current, record, node)?;
                (node.raw_name.to_vec(), node.display_name.clone())
            };
            raw_bytes = raw_bytes.saturating_add(raw.len());
            names_bytes = names_bytes
                .saturating_add(raw.len())
                .saturating_add(caption.len());
            if raw_bytes > MAX_LOCATOR_BYTES || names_bytes > MAX_ADDRESS_NAMES_BYTES {
                return Err(ProviderError::ResourceLimited);
            }
            chain.push((current, raw, caption));
            current = parent;
        }
        drop(records);
        let mut trail = vec![self.captured.trail[0].clone()];
        let mut components = Vec::with_capacity(chain.len());
        for (id, raw, caption) in chain.into_iter().rev() {
            trail.push((id, caption));
            components.push(raw);
        }
        let mut address = self.captured.address.clone();
        address.components = components;
        address
            .validate()
            .map_err(|_| ProviderError::InvalidResponse("invalid archive target address"))?;
        Ok(ArchiveTarget {
            location: ArchiveLocation {
                mount: Some(self.mount.clone()),
                address,
                directory,
                trail,
            },
            member,
            original: record.node,
        })
    }

    fn record(&self, token: &NodeToken) -> Result<(u64, Record), ProviderError> {
        let raw: [u8; 16] = token
            .as_bytes()
            .try_into()
            .map_err(|_| ProviderError::StaleReference)?;
        let owner = u64::from_le_bytes(
            raw[..8]
                .try_into()
                .map_err(|_| ProviderError::StaleReference)?,
        );
        let id = u64::from_le_bytes(
            raw[8..]
                .try_into()
                .map_err(|_| ProviderError::StaleReference)?,
        );
        if owner != self.mount.id() {
            return Err(ProviderError::StaleReference);
        }
        let record = self
            .records
            .lock()
            .map_err(|_| super::registry::poisoned())?
            .nodes
            .get(&id)
            .cloned()
            .ok_or(ProviderError::StaleReference)?;
        Ok((id, record))
    }

    /// Validate a whole listing before publishing callbacks or updating the cache. A
    /// folder may list any number of members with names of any total length; each name
    /// stays within the archive protocol's 64 KiB. Cancellation is checked every few
    /// thousand rows, so a listing of millions of members stops promptly.
    fn validate_rows(
        &self,
        directory: u64,
        rows: &[ArchiveNode],
        cancel: &Cancellation,
    ) -> Result<(), ProviderError> {
        let mut seen = HashSet::with_capacity(rows.len());
        for (index, node) in rows.iter().enumerate() {
            if index.is_multiple_of(CANCEL_STRIDE) {
                super::registry::check_cancel(cancel)?;
            }
            if node.id.mount != self.mount.id()
                || node.id.entry <= 1
                || node.id.entry == directory
                || node.parent != directory
                || !seen.insert(node.id.entry)
            {
                return Err(ProviderError::InvalidResponse(
                    "invalid archive listing identity",
                ));
            }
            if node.raw_name.len() > MAX_LOCATOR_BYTES
                || node.display_name.len() > MAX_LOCATOR_BYTES
            {
                return Err(ProviderError::ResourceLimited);
            }
        }
        Ok(())
    }

    /// Whether `rows` contradict members this capture already holds.
    fn check_cached(&self, records: &Records, rows: &[ArchiveNode]) -> Result<(), ProviderError> {
        for node in rows {
            let Some(old) = records.nodes.get(&node.id.entry) else {
                continue;
            };
            if old.parent != Some(node.parent)
                || old.kind != node.kind
                || (old.node.is_none()
                    && self.base_index(node.id.entry).is_some_and(|index| {
                        index == 0
                            || self.captured.address.components[index - 1].as_slice()
                                != node.raw_name.as_ref()
                    }))
                || old.node.as_ref().is_some_and(|old| {
                    old.raw_name != node.raw_name
                        || old.size != node.size
                        || old.readable != node.readable
                })
            {
                return Err(ProviderError::InvalidResponse(
                    "archive member identity changed",
                ));
            }
        }
        Ok(())
    }

    /// Validate a listing against the cache under this short lock, without installing it.
    fn cache(&self, rows: &[ArchiveNode]) -> Result<(), ProviderError> {
        let records = self
            .records
            .lock()
            .map_err(|_| super::registry::poisoned())?;
        self.check_cached(&records, rows)
    }

    /// Validate and install a listing in one transaction under this short lock. The
    /// rows move into the cache: a member costs one retained node, not another copy.
    fn install(&self, rows: Vec<ArchiveNode>) -> Result<(), ProviderError> {
        let mut records = self
            .records
            .lock()
            .map_err(|_| super::registry::poisoned())?;
        self.check_cached(&records, &rows)?;
        for node in rows {
            match records.nodes.entry(node.id.entry) {
                // Captured immutable members keep their original metadata.
                hash_map::Entry::Occupied(mut record) => {
                    if record.get().node.is_none() {
                        record.get_mut().node = Some(node);
                    }
                }
                hash_map::Entry::Vacant(record) => {
                    record.insert(Record {
                        parent: Some(node.parent),
                        kind: node.kind,
                        node: Some(node),
                    });
                }
            }
        }
        Ok(())
    }

    /// One listing of `directory`, validated and cached as a whole before any row is
    /// emitted. With `folders_only`, rows other than folders are not emitted.
    fn list_rows(
        &self,
        directory: &NodeToken,
        cancel: &Cancellation,
        folders_only: bool,
        emit: &mut dyn FnMut(ProviderEntry) -> bool,
    ) -> Result<(), ProviderError> {
        check(self.mount.as_ref(), cancel)?;
        let (id, record) = self.record(directory)?;
        if record.kind != EntryKind::Directory {
            return Err(ProviderError::Unsupported);
        }
        // Probes, tree collapse and re-requests cancel routinely; the host ends a
        // cancelled listing between pages and keeps the shared mount (archive_shared.rs).
        let rows = self
            .mount
            .list(id, cancel)
            .map_err(|error| map_error(error, cancel))?;
        check(self.mount.as_ref(), cancel)?;
        self.validate_rows(id, &rows, cancel)?;
        self.cache(&rows)?;
        for node in &rows {
            super::registry::check_cancel(cancel)?;
            if folders_only && !matches!(node.kind, EntryKind::Directory | EntryKind::DirectoryLink)
            {
                continue;
            }
            if !emit(ProviderEntry {
                token: token(self.mount.id(), node.id.entry)?,
                raw_name: node.raw_name.clone(),
                display_name: node.display_name.clone(),
                kind: node.kind,
                metadata: EntryMetadata {
                    size: node.size,
                    ..EntryMetadata::default()
                },
            }) {
                return Ok(());
            }
        }
        check(self.mount.as_ref(), cancel)?;
        self.install(rows)
    }
}

impl MountedFilesystem for CapturedArchive {
    /// The last capture hands its single mount reference to `release_archive`. A
    /// tainted mount fails there without destroying anything: while a tab still holds
    /// the mount, the capture only gives up its count; as the mount's last owner it
    /// reaches the host's failing release, which ends the worker. Inside an already
    /// quarantined Copy, where this step cannot run, the capture gives up that
    /// reference the same way (`release_quarantined`).
    fn release_on_worker(self: Arc<Self>) -> Result<(), ProviderError> {
        use crate::copy_nested_retirement as nested;
        nested::provider_release(
            self,
            |capture| match Arc::into_inner(capture) {
                Some(owner) => nested::release_archive(owner.mount)
                    .map_err(|error| ProviderError::Failed(error.to_string())),
                None => Ok(()),
            },
            |capture| capture.release_quarantined(),
        )
    }
    /// The last capture gives its mount reference up; its records are plain memory.
    fn release_quarantined(self: Arc<Self>) {
        if let Some(owner) = Arc::into_inner(self) {
            crate::copy_nested_retirement::give_up_archive(owner.mount);
        }
    }
    fn resolve_target(
        &self,
        node: &NodeToken,
        cancel: &Cancellation,
    ) -> Result<ProviderTarget, ProviderError> {
        check(self.mount.as_ref(), cancel)?;
        let target = self.archive_target(node, cancel)?;
        check(self.mount.as_ref(), cancel)?;
        Ok(ProviderTarget::Archive(Box::new(target)))
    }

    fn list(
        &self,
        directory: &NodeToken,
        cancel: &Cancellation,
        emit: &mut dyn FnMut(ProviderEntry) -> bool,
    ) -> Result<(), ProviderError> {
        self.list_rows(directory, cancel, false, emit)
    }

    /// Every row is still validated and cached; only folders reach `emit`, so a
    /// folder of files charges no listing or presence-probe ledger for them.
    fn list_folders(
        &self,
        directory: &NodeToken,
        cancel: &Cancellation,
        emit: &mut dyn FnMut(ProviderEntry) -> bool,
    ) -> Result<(), ProviderError> {
        self.list_rows(directory, cancel, true, emit)
    }

    fn parent(
        &self,
        node: &NodeToken,
        cancel: &Cancellation,
    ) -> Result<Option<NodeToken>, ProviderError> {
        check(self.mount.as_ref(), cancel)?;
        let (_, record) = self.record(node)?;
        record
            .parent
            .map(|parent| token(self.mount.id(), parent))
            .transpose()
    }

    fn open_content(
        &self,
        node: &NodeToken,
        cancel: &Cancellation,
    ) -> Result<Arc<dyn ContentSource>, ProviderError> {
        check(self.mount.as_ref(), cancel)?;
        let (id, record) = self.record(node)?;
        let node = record.node.ok_or(ProviderError::Unsupported)?;
        if node.kind != EntryKind::File || !node.readable {
            return Err(ProviderError::Unsupported);
        }
        let length = node.size.ok_or(ProviderError::Unsupported)?;
        let mut version = self.captured.address.source_version.clone();
        version.extend_from_slice(&self.mount.id().to_le_bytes());
        version.extend_from_slice(&id.to_le_bytes());
        Ok(Arc::new(MemberContent {
            mount: self.mount.clone(),
            entry: id,
            length,
            name: node.display_name,
            version,
        }))
    }
}

struct MemberContent {
    mount: Arc<dyn ArchiveMount>,
    entry: u64,
    length: u64,
    name: String,
    version: Vec<u8>,
}

impl fmt::Debug for MemberContent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArchiveContent")
            .field("mount", &self.mount.id())
            .field("entry", &self.entry)
            .finish_non_exhaustive()
    }
}

impl ContentSource for MemberContent {
    fn cleanup_unconfirmed(&self) -> bool {
        self.mount.cleanup_unconfirmed()
    }
    /// Never destroys a tainted mount: a shared reference fails after giving up its
    /// count, and the last one hands its mount reference to the mount's own failing
    /// release, so the mount's last owner still reaches the host's.
    fn release_on_worker(self: Arc<Self>) -> Result<(), Error> {
        use crate::copy_nested_retirement::{self as nested, Retained};
        let unconfirmed = || Error(nested::unconfirmed().to_string());
        nested::content_release(
            self,
            |reference| {
                // Armed before the status query, whose unwind then retains it.
                let mut reference = Retained::new(reference);
                let tainted = reference.get().cleanup_unconfirmed();
                let owner = Arc::into_inner(reference.take());
                if tainted {
                    if let Some(owner) = owner {
                        let _ = owner.mount.release_on_worker();
                    }
                    return Err(unconfirmed());
                }
                match owner {
                    Some(owner) => nested::release_archive(owner.mount)
                        .map_err(|error| Error(error.to_string())),
                    None => Ok(()),
                }
            },
            |reference| {
                if let Some(owner) = Arc::into_inner(reference) {
                    nested::give_up_archive(owner.mount);
                }
            },
        )
    }
    fn length(&self) -> u64 {
        self.length
    }
    fn display_name(&self) -> String {
        self.name.clone()
    }
    fn version(&self) -> Vec<u8> {
        self.version.clone()
    }
    fn validate(&self) -> Result<(), Error> {
        self.mount
            .validate()
            .map_err(|error| Error(error.to_string()))
    }
    fn read_at(&self, offset: u64, length: u32) -> Result<Vec<u8>, Error> {
        if length == 0 || length > MAX_READ_BYTES || offset.checked_add(u64::from(length)).is_none()
        {
            return Err(Error("Invalid archive content read bounds.".into()));
        }
        self.validate()?;
        let wanted = self.length.saturating_sub(offset).min(u64::from(length)) as u32;
        let bytes = if wanted == 0 {
            Vec::new()
        } else {
            self.mount
                .read(self.entry, offset, wanted, &Cancellation::default())
                .map_err(|error| Error(error.to_string()))?
        };
        self.validate()?;
        if bytes.len() != wanted as usize {
            return Err(Error(
                "Archive content returned an inconsistent read length.".into(),
            ));
        }
        Ok(bytes)
    }
}

#[cfg(test)]
pub(super) fn member_for_taint_test(mount: Arc<dyn ArchiveMount>) -> Arc<dyn ContentSource> {
    Arc::new(MemberContent {
        mount,
        entry: 2,
        length: 0,
        name: "member".into(),
        version: vec![1],
    })
}

fn token(mount: u64, entry: u64) -> Result<NodeToken, ProviderError> {
    NodeToken::new(&[mount.to_le_bytes(), entry.to_le_bytes()].concat())
        .map_err(|_| ProviderError::InvalidResponse("invalid archive node token"))
}

fn check(mount: &dyn ArchiveMount, cancel: &Cancellation) -> Result<(), ProviderError> {
    super::registry::check_cancel(cancel)?;
    mount.validate().map_err(|error| map_error(error, cancel))?;
    super::registry::check_cancel(cancel)
}

/// An interruption is this request's cancellation only when the request was cancelled.
/// Otherwise the provider stopped on its own, for example a worker that a host ended
/// after a protocol violation, and the request failed.
fn map_error(error: FsError, cancel: &Cancellation) -> ProviderError {
    match error.kind {
        io::ErrorKind::Interrupted if cancel.is_cancelled() => ProviderError::Cancelled,
        io::ErrorKind::Unsupported => ProviderError::Unsupported,
        _ => ProviderError::Failed(error.to_string()),
    }
}

#[cfg(test)]
#[path = "archive_tests.rs"]
mod tests;
