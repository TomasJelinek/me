//! Archive members enter the ordinary verified-copy pipeline through provider IDs.
use super::*;
use std::{
    collections::{HashSet, VecDeque},
    path::PathBuf,
};
#[cfg(windows)]
#[path = "archive_transfer_name/windows.rs"]
mod names;
#[cfg(target_os = "linux")]
#[path = "archive_transfer_name/linux.rs"]
mod names;

/// Rows of a selection or listing handled between two checks of Stop and the source.
const CHECK_STRIDE: usize = 4096;
/// Folder levels below a copied member that Copy enters (and discovery counts).
const MAX_DEPTH: usize = 256;

/// The roots of a captured selection of any size, in the order the panel captured
/// them. Only the selected members are kept from the folder's listing, moved rather
/// than copied, and Stop and the source are checked every few thousand rows. The copy
/// then takes the roots one at a time; each costs its retained source until copied.
pub(super) fn resolve(
    request: &ArchiveCopyRequest,
    cancel: &Cancellation,
) -> Result<VecDeque<Box<dyn TransferSource>>, FsError> {
    let mount = MountReference::new(
        request
            .location
            .mount
            .clone()
            .ok_or_else(|| failure("Archive is unavailable."))?,
    );
    check(&*mount, cancel)?;
    let wanted: HashSet<_> = if request.selected.is_empty() {
        request
            .fallback
            .filter(|id| request.view.by_id.contains_key(id))
            .into_iter()
            .collect()
    } else {
        request
            .selected
            .iter()
            .filter(|id| request.view.by_id.contains_key(id))
            .copied()
            .collect()
    };
    if wanted.is_empty() {
        return Err(failure("Archive copy requires a captured entry."));
    }
    let selected = || {
        request
            .entries
            .iter()
            .filter(|entry| wanted.contains(&entry.id))
    };
    let mut members = std::collections::HashMap::with_capacity(wanted.len());
    for (index, entry) in selected().enumerate() {
        if index.is_multiple_of(CHECK_STRIDE) {
            check(&*mount, cancel)?;
        }
        let expected = entry
            .virtual_node
            .as_ref()
            .ok_or_else(|| failure("Captured entry is not an archive member."))?;
        members.insert(expected.id.entry, None);
    }
    let actual = mount.list(request.location.directory, cancel);
    crate::copy_nested_retirement::observe_archive(&*mount);
    let actual = actual?;
    // Every listed identity is unique; only the selected members are kept.
    let mut listed = HashSet::with_capacity(actual.len());
    for (index, node) in actual.into_iter().enumerate() {
        if index.is_multiple_of(CHECK_STRIDE) {
            check(&*mount, cancel)?;
        }
        if !listed.insert(node.id.entry) {
            return Err(failure("Duplicate archive member identity."));
        }
        if let Some(member) = members.get_mut(&node.id.entry) {
            *member = Some(node);
        }
    }
    drop(listed);
    // Progress shows each member where it lies, as a native file shows its folder: the
    // archive file's path, the folders inside it, then the member's own name.
    let folder = PathBuf::from(request.location.display_text());
    let independent_reads = matches!(
        request.location.address.format,
        Some(
            ArchiveFormat::Zip
                | ArchiveFormat::TarGzip
                | ArchiveFormat::TarXz
                | ArchiveFormat::TarBzip2
                | ArchiveFormat::TarZstd
        )
    );
    let visited = Arc::new(Mutex::new(Traversal {
        // The bundled worker stages compressed TAR at open and can decode ZIP
        // entries independently. A solid codec may need the whole block instead.
        read_ahead: independent_reads
            && request.location.address.provider == "midnight.fs.archive"
            && mount.supports_member_staging(),
        ..Traversal::default()
    }));
    let mut sources = VecDeque::with_capacity(wanted.len());
    for (index, entry) in selected().enumerate() {
        if index.is_multiple_of(CHECK_STRIDE) {
            check(&*mount, cancel)?;
        }
        let expected = entry
            .virtual_node
            .as_ref()
            .ok_or_else(|| failure("Captured entry is not an archive member."))?;
        let node = members
            .get_mut(&expected.id.entry)
            .and_then(Option::take)
            .ok_or_else(|| failure("Captured archive member is unavailable."))?;
        if node.id != expected.id
            || node.id.mount != mount.id()
            || node.parent != request.location.directory
            || node.raw_name != expected.raw_name
            || node.kind != expected.kind
            || node.size != expected.size
            || node.readable != expected.readable
            || node.access != expected.access
            || node.modified != expected.modified
            || node.unix_mode != expected.unix_mode
            || node.windows_attributes != expected.windows_attributes
        {
            return Err(failure("Captured archive member identity changed."));
        }
        sources.push_back(Box::new(Source::new(
            mount.clone(),
            node,
            &folder,
            0,
            visited.clone(),
        )?) as Box<dyn TransferSource>);
    }
    if sources.len() != wanted.len() {
        return Err(failure("Captured archive selection is stale."));
    }
    Ok(sources)
}

/// The members a captured batch has entered, so that a member listed twice (a cycle
/// or a duplicate identity) fails instead of copying again. Nothing limits how many
/// members a batch copies or how long their names are; the set costs a few dozen
/// bytes per member, beside the listing of each folder on the current path.
#[derive(Default)]
pub(crate) struct Traversal {
    read_ahead: bool,
    seen: HashSet<VirtualEntryId>,
    #[cfg(windows)]
    folders: names::Folders,
}

/// One member being copied. A copy holds a source for each selected member until it
/// is copied, so a source keeps only what reading the member needs: its names went
/// into `entry` when it was made, and only a folder that is entered lists children.
struct Source {
    /// Release the content before the mount acknowledges its own teardown.
    staged: Option<Arc<dyn ArchiveContent>>,
    read_ahead: bool,
    mount: MountReference,
    member: Member,
    /// The member's modified time as the archive records it.
    recorded: Option<ArchiveTimestamp>,
    entry: TransferEntry,
    /// The member's path for progress (`TransferSource::display_path`): the archive's
    /// display path, the folders inside it and the member's name.
    shown: PathBuf,
    offset: u64,
    children: Option<VecDeque<ArchiveNode>>,
    /// Children of this folder that could not be opened, by the name their failure
    /// gave, so that Retry (`open_child`) checks the same member again.
    refused: Vec<(std::ffi::OsString, ArchiveNode)>,
    depth: usize,
    visited: Arc<Mutex<Traversal>>,
}

/// The identity, kind and declared length of a source's member.
#[derive(Clone, Copy)]
struct Member {
    id: VirtualEntryId,
    kind: EntryKind,
    size: Option<u64>,
    symbolic_link: bool,
}

/// Every Copy-owned clone, including a failed construction or recursive source,
/// consumes the archive capability instead of assuming Arc Drop is native close.
struct MountReference(Option<Arc<dyn ArchiveMount>>);
impl MountReference {
    fn new(mount: Arc<dyn ArchiveMount>) -> Self {
        Self(Some(mount))
    }
    fn release(&mut self) -> Result<(), FsError> {
        match self.0.take() {
            Some(mount) => crate::copy_nested_retirement::release_archive(mount),
            None => Ok(()),
        }
    }
}
impl Clone for MountReference {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
impl std::ops::Deref for MountReference {
    type Target = dyn ArchiveMount;
    fn deref(&self) -> &Self::Target {
        &**self.0.as_ref().expect("archive reference remains owned")
    }
}
impl Drop for MountReference {
    fn drop(&mut self) {
        // TransferSource currently has no consuming close method. Its actual
        // checked destruction is therefore the fallback acknowledgement point;
        // a failed release latches Copy's context and never panics from Drop.
        let _ = self.release();
    }
}

#[cfg(test)]
pub(crate) fn retirement_source_for_test(mount: Arc<dyn ArchiveMount>) -> Box<dyn TransferSource> {
    let node = ArchiveNode {
        id: VirtualEntryId {
            mount: mount.id(),
            entry: 2,
        },
        parent: 1,
        raw_name: Arc::from(&b"member"[..]),
        display_name: "member".into(),
        kind: EntryKind::File,
        size: Some(0),
        modified: None,
        readable: true,
        unix_mode: None,
        windows_attributes: None,
        access: Default::default(),
    };
    Box::new(
        Source::new(
            MountReference::new(mount),
            node,
            Path::new(""),
            0,
            Arc::new(Mutex::new(Traversal::default())),
        )
        .unwrap(),
    )
}
impl Source {
    fn new(
        mount: MountReference,
        node: ArchiveNode,
        folder: &Path,
        depth: usize,
        visited: Arc<Mutex<Traversal>>,
    ) -> Result<Self, FsError> {
        if depth > MAX_DEPTH || node.id.mount != mount.id() || node.id.entry <= 1 {
            return Err(failure(
                "Archive copy refuses foreign members and excessive nesting.",
            ));
        }
        // A link is a leaf. Only an explicit symbolic link supplies a target,
        // and even that never grants regular file reads or directory traversal.
        if !matches!(
            node.kind,
            EntryKind::File | EntryKind::Directory | EntryKind::Symlink
        ) || (node.kind == EntryKind::File && !node.readable)
        {
            return Err(error(
                Path::new(""),
                io::ErrorKind::Unsupported,
                &node.unreadable_reason(),
            ));
        }
        if node.kind == EntryKind::File && node.size.is_none() {
            return Err(failure("Archive member has no declared length."));
        }
        // Raw provider bytes are authoritative. Undecodable names fail explicitly rather
        // than using a lossy display label as a destination identity.
        let raw = node.raw_name.as_ref();
        if raw.is_empty()
            || raw == b"."
            || raw == b".."
            || raw.iter().any(|byte| b"/\\:\0".contains(byte))
        {
            return Err(failure(
                "Archive member is not a safe destination basename.",
            ));
        }
        let name = names::native_name(raw)?;
        {
            let mut ids = visited.lock().unwrap_or_else(|e| e.into_inner());
            if !ids.seen.insert(node.id) {
                return Err(failure(
                    "Archive traversal is cyclic: a member was listed twice.",
                ));
            }
            #[cfg(windows)]
            ids.folders.record(&node);
        }
        let shown = folder.join(&name);
        let entry = TransferEntry {
            // This is a presentation basename only. Source reads always use mount/entry IDs.
            item: MutationItem {
                path: PathBuf::from(name),
                kind: node.kind,
                metadata: EntryMetadata {
                    size: node.size,
                    unix_mode: node.unix_mode,
                    native_attributes: node.windows_attributes,
                    ..EntryMetadata::default()
                },
            },
            // Never supplied to native ancestry checks: native_identity returns None.
            identity: TransferIdentity {
                device: 0,
                object: [0; 16],
            },
        };
        Ok(Self {
            staged: None,
            read_ahead: false,
            mount,
            member: Member {
                id: node.id,
                kind: node.kind,
                size: node.size,
                symbolic_link: node.kind == EntryKind::Symlink
                    && node.access.unreadable == Some(ArchiveUnreadable::SymbolicLink),
            },
            recorded: node.modified,
            entry,
            shown,
            offset: 0,
            children: None,
            refused: Vec::new(),
            depth,
            visited,
        })
    }
}
impl TransferSource for Source {
    fn link_representation(
        &self,
        cancel: &Cancellation,
    ) -> Result<TransferLinkRepresentation, FsError> {
        let refuse = |reason: &str| {
            FsError::from_io(
                "copy archive link",
                &self.shown,
                io::Error::new(io::ErrorKind::Unsupported, reason.to_owned()),
            )
        };
        if !self.member.symbolic_link {
            return Err(refuse(
                "The archive provides no symbolic link target for this entry.",
            ));
        }
        let Some(length @ 1..=4095) = self.member.size else {
            return Err(refuse("The archive link target is empty or too long."));
        };
        // Protocol 6 stages only the raw target. Request one byte beyond its declared
        // length to catch a longer reply without ever accepting a truncated target.
        check(&*self.mount, cancel)?;
        let target = crate::archive_shared::read(
            &*self.mount,
            self.member.id.entry,
            0,
            length as u32 + 1,
            cancel,
        );
        crate::copy_nested_retirement::observe_archive(&*self.mount);
        let target = target?;
        if target.len() as u64 != length {
            return Err(error(
                &self.shown,
                io::ErrorKind::InvalidData,
                "The archive link target length changed.",
            ));
        }
        if !safe_link_target(&target, self.depth) {
            return Err(refuse("The symbolic link target is unsafe for extraction."));
        }
        let representation = names::symbolic_link(self, &target, cancel)?;
        check(&*self.mount, cancel)?;
        Ok(representation)
    }

    fn virtual_identity(&self) -> Option<VirtualEntryId> {
        Some(self.member.id)
    }
    fn preserved_metadata(&self, _: &Cancellation) -> Result<TransferPreservedMetadata, FsError> {
        let metadata = &self.entry.item.metadata;
        Ok(TransferPreservedMetadata {
            unix_mode: metadata.unix_mode,
            windows_attributes: metadata.native_attributes,
            ..TransferPreservedMetadata::default()
        })
    }

    /// The member's modified time as the archive records it.
    fn recorded_modified(&self) -> Option<ArchiveTimestamp> {
        self.recorded
    }
    fn entry(&self) -> &TransferEntry {
        &self.entry
    }
    fn native_identity(&self) -> Option<TransferIdentity> {
        None
    }
    fn display_path(&self) -> Option<&Path> {
        Some(&self.shown)
    }
    /// The host validates every worker exchange. A retained lease reads immutable
    /// bytes locally. A small read-ahead member may also wait for an earlier
    /// file's decision or a pause. Check the container at EOF and publication.
    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        if self.staged.is_some() || self.read_ahead {
            check(&*self.mount, cancel)
        } else {
            stopped(&*self.mount, cancel)
        }
    }
    /// Totals for the progress bar and the estimate, from the archive's index in its
    /// worker: every format lists its members with their lengths (ZIP and 7z from the
    /// central directory or header, TAR and compressed TAR from the headers indexed
    /// when the archive was opened, a compressed single file from its decoded length),
    /// so counting never decodes a member. Each folder is listed once more, as Copy
    /// then lists it again; only folders still to be counted are kept meanwhile.
    fn discover(
        &self,
        cancel: &Cancellation,
        visit: &mut dyn FnMut(&MutationItem),
    ) -> Result<(), FsError> {
        self.revalidate(cancel)?;
        // Discovery paths are shown while it counts; each member's is its archive path.
        visit(&MutationItem {
            path: self.shown.clone(),
            ..self.entry.item.clone()
        });
        if self.member.kind != EntryKind::Directory {
            return Ok(());
        }
        let mut entered = HashSet::from([self.member.id]);
        let mut folders = vec![(self.member.id.entry, self.shown.clone(), self.depth)];
        while let Some((directory, path, depth)) = folders.pop() {
            stopped(&*self.mount, cancel)?;
            let children = self.mount.list(directory, cancel);
            crate::copy_nested_retirement::observe_archive(&*self.mount);
            for (index, node) in children?.into_iter().enumerate() {
                if index.is_multiple_of(CHECK_STRIDE) {
                    stopped(&*self.mount, cancel)?;
                }
                if node.parent != directory || node.id.mount != self.mount.id() {
                    return Err(failure("Archive child belongs to a different directory."));
                }
                // A name Copy cannot use fails when Copy reaches it; it still counts.
                let name = names::native_name(&node.raw_name)
                    .unwrap_or_else(|_| node.display_name.clone().into());
                let item = MutationItem {
                    path: path.join(name),
                    kind: node.kind,
                    metadata: EntryMetadata {
                        size: node.size,
                        ..EntryMetadata::default()
                    },
                };
                visit(&item);
                if node.kind == EntryKind::Directory {
                    if depth >= MAX_DEPTH || !entered.insert(node.id) {
                        return Err(failure("Archive traversal is cyclic or too deep to count."));
                    }
                    folders.push((node.id.entry, item.path, depth + 1));
                }
            }
        }
        Ok(())
    }
    fn read_chunk(&mut self, buffer: &mut [u8], cancel: &Cancellation) -> Result<usize, FsError> {
        stopped(&*self.mount, cancel)?;
        if self.member.kind != EntryKind::File {
            return Err(failure("Only regular archive files have readable content."));
        }
        if buffer.is_empty() {
            return Ok(0);
        }
        let length = buffer.len().min(256 * 1024) as u32;
        // Stay on the ordinary read path for one-block members and legacy
        // providers. For larger members the host hands us a verified lease once.
        if self.staged.is_none()
            && self
                .member
                .size
                .is_some_and(|size| size > u64::from(length))
            && self.mount.supports_member_staging()
        {
            let staged =
                self.mount
                    .stage_member(self.member.id.entry, &|| cancel.is_cancelled(), &|_| {});
            crate::copy_nested_retirement::observe_archive(&*self.mount);
            let staged = staged?;
            if self.member.size != Some(staged.length()) {
                return Err(failure("Archive member length changed before copying."));
            }
            self.staged = Some(staged);
        }
        let count = if let Some(staged) = &self.staged {
            staged.read_into(self.offset, &mut buffer[..length as usize])?
        } else {
            // Cancelling a copy must not terminate the shared archive worker.
            let bytes = crate::archive_shared::read(
                &*self.mount,
                self.member.id.entry,
                self.offset,
                length,
                cancel,
            );
            crate::copy_nested_retirement::observe_archive(&*self.mount);
            let bytes = bytes?;
            if bytes.len() > length as usize {
                return Err(failure("Archive provider exceeded the read budget."));
            }
            buffer[..bytes.len()].copy_from_slice(&bytes);
            bytes.len()
        };
        if count > length as usize {
            return Err(failure("Archive provider exceeded the read budget."));
        }
        self.offset = self
            .offset
            .checked_add(count as u64)
            .ok_or_else(|| failure("Archive source offset overflow."))?;
        if self.member.size.is_some_and(|size| self.offset > size) {
            return Err(failure("Archive member grew beyond its declared length."));
        }
        Ok(count)
    }
    fn supports_read_retry(&self) -> bool {
        self.member.kind == EntryKind::File
    }
    fn retry_read_from(&mut self, offset: u64, cancel: &Cancellation) -> Result<(), FsError> {
        check(&*self.mount, cancel)?;
        if !self.supports_read_retry() || self.member.size.is_none_or(|size| offset > size) {
            return Err(failure("Invalid archive member retry offset."));
        }
        // Archive reads are explicitly addressed by the retained mount/member IDs.
        self.offset = offset;
        Ok(())
    }
    fn has_ready_file_child(&self, max_bytes: u64) -> bool {
        self.children
            .as_ref()
            .and_then(VecDeque::front)
            .is_some_and(|node| {
                node.kind == EntryKind::File
                    && node.readable
                    && !node.needs_password()
                    && node.size.is_some_and(|size| size <= max_bytes)
                    && self
                        .visited
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .read_ahead
            })
    }

    fn mark_read_ahead(&mut self) {
        self.read_ahead = true;
    }

    fn next_child(
        &mut self,
        cancel: &Cancellation,
    ) -> Result<Option<Box<dyn TransferSource>>, FsError> {
        let Some(node) = self.next_node(cancel)? else {
            return Ok(None);
        };
        self.open_node(node)
            .map(|source| Some(Box::new(source) as Box<dyn TransferSource>))
    }
    /// A member that cannot be opened (an unreadable or encrypted member, a name
    /// that cannot exist on disk) is a failure of that member alone: the copy can skip
    /// it and go on with its siblings, instead of ending the whole folder.
    fn next_child_or_failure(
        &mut self,
        cancel: &Cancellation,
    ) -> Result<Option<TransferChild>, FsError> {
        let Some(node) = self.next_node(cancel)? else {
            return Ok(None);
        };
        match self.open_node(node.clone()) {
            Ok(source) => Ok(Some(Ok(Box::new(source)))),
            Err(error) => {
                let name =
                    std::ffi::OsString::from(String::from_utf8_lossy(&node.raw_name).into_owned());
                self.refused.push((name.clone(), node));
                Ok(Some(Err(TransferChildFailure { name, error })))
            }
        }
    }
    fn open_child(
        &self,
        name: &std::ffi::OsStr,
        cancel: &Cancellation,
    ) -> Result<Box<dyn TransferSource>, FsError> {
        self.revalidate(cancel)?;
        let node = self
            .refused
            .iter()
            .rev()
            .find(|(refused, _)| refused == name)
            .map(|(_, node)| node.clone())
            .ok_or_else(|| failure("Archive child is not one this folder listed."))?;
        self.open_node(node)
            .map(|source| Box::new(source) as Box<dyn TransferSource>)
    }
}

impl Source {
    /// The next member this folder lists, the folder listed once on first use.
    fn next_node(&mut self, cancel: &Cancellation) -> Result<Option<ArchiveNode>, FsError> {
        self.revalidate(cancel)?;
        if self.member.kind != EntryKind::Directory {
            return Err(failure("Archive file has no children."));
        }
        if self.children.is_none() {
            // A folder is listed once, from the validated archive file. The host pages
            // the listing and ends it between pages when the copy is cancelled, however
            // many members the folder holds.
            check(&*self.mount, cancel)?;
            let children = self.mount.list(self.member.id.entry, cancel);
            crate::copy_nested_retirement::observe_archive(&*self.mount);
            self.children = Some(children?.into());
        }
        let Some(node) = self
            .children
            .as_mut()
            .and_then(|children| children.pop_front())
        else {
            return Ok(None);
        };
        if node.parent != self.member.id.entry {
            return Err(failure("Archive child belongs to a different directory."));
        }
        Ok(Some(node))
    }

    /// A source for `node`, one of this folder's members.
    fn open_node(&self, node: ArchiveNode) -> Result<Source, FsError> {
        Source::new(
            self.mount.clone(),
            node,
            &self.shown,
            self.depth + 1,
            self.visited.clone(),
        )
    }
}

/// A relative target may climb only through known extraction parents. Once a
/// name occurs, it might itself be a link, so a later '..' cannot be checked
/// lexically. Never resolve a target through the destination filesystem.
fn safe_link_target(target: &[u8], mut depth: usize) -> bool {
    if target.is_empty() || target.starts_with(b"/") || target.iter().any(|b| b"\\:\0".contains(b))
    {
        return false;
    }
    for component in target.split(|&b| b == b'/') {
        match component {
            b"" | b"." => {}
            b".." if depth > 0 => depth -= 1,
            b".." => return false,
            _ => depth = 0,
        }
    }
    true
}

/// Stop, without validating the archive file.
fn stopped(mount: &dyn ArchiveMount, cancel: &Cancellation) -> Result<(), FsError> {
    crate::copy_nested_retirement::observe_archive(mount);
    if cancel.is_cancelled() {
        return Err(error(
            Path::new(""),
            io::ErrorKind::Interrupted,
            "Archive copy cancelled.",
        ));
    }
    Ok(())
}
/// Stop, then the archive file itself (`ArchiveMount::validate`).
fn check(mount: &dyn ArchiveMount, cancel: &Cancellation) -> Result<(), FsError> {
    stopped(mount, cancel)?;
    let result = mount.validate();
    crate::copy_nested_retirement::observe_archive(mount);
    result
}
fn failure(message: &str) -> FsError {
    error(Path::new(""), io::ErrorKind::InvalidData, message)
}

/// Shared aggregate traversal accounting across the complete captured batch.
pub(crate) fn traversal() -> Arc<Mutex<Traversal>> {
    Arc::default()
}
pub(crate) fn captured_root(
    target: &crate::providers::ArchiveTarget,
    traversal: Arc<Mutex<Traversal>>,
    cancel: &Cancellation,
) -> Result<Box<dyn TransferSource>, FsError> {
    let mount = MountReference::new(
        target
            .location
            .mount
            .clone()
            .ok_or_else(|| failure("Archive is unavailable."))?,
    );
    check(&*mount, cancel)?;
    let expected = target
        .original
        .as_ref()
        .or(target.member.as_ref())
        .ok_or_else(|| failure("Archive root has no original member record."))?;
    let actual = mount.list(expected.parent, cancel);
    crate::copy_nested_retirement::observe_archive(&*mount);
    let actual = actual?;
    let mut ids = HashSet::new();
    let mut found = None;
    for node in actual {
        if node.id.mount != mount.id() || node.parent != expected.parent || !ids.insert(node.id) {
            return Err(failure("Invalid archive parent listing."));
        }
        if node.id == expected.id {
            found = Some(node);
        }
    }
    let node = found.ok_or_else(|| failure("Captured archive member disappeared."))?;
    if node.raw_name != expected.raw_name
        || node.kind != expected.kind
        || node.size != expected.size
        || node.readable != expected.readable
        || node.access != expected.access
        || node.modified != expected.modified
        || node.unix_mode != expected.unix_mode
        || node.windows_attributes != expected.windows_attributes
    {
        return Err(failure("Captured archive member changed."));
    }
    // A tree row's location may be the member's own folder rather than its parent's.
    let mut folder = PathBuf::from(target.location.display_text());
    if target.location.directory == node.id.entry {
        folder.pop();
    }
    Ok(Box::new(Source::new(mount, node, &folder, 0, traversal)?))
}

#[cfg(test)]
#[path = "archive_transfer_taint_tests.rs"]
mod taint_tests;

#[cfg(test)]
#[path = "archive_transfer_cancel_tests.rs"]
mod cancel_tests;

#[cfg(test)]
#[path = "archive_transfer_size_tests.rs"]
mod size_tests;
