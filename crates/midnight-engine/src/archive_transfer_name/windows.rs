use midnight_core::{
    ArchiveNode, Cancellation, EntryKind, FsError, TransferLinkRepresentation, VirtualEntryId,
};
use std::{collections::HashMap, ffi::OsString};

pub(super) fn native_name(raw: &[u8]) -> Result<OsString, FsError> {
    std::str::from_utf8(raw).map(OsString::from).map_err(|_| {
        super::failure("Archive member name cannot be represented losslessly as Windows Unicode.")
    })
}

/// Windows needs the file/directory flag at creation. Use archive directory IDs
/// only, even when the target already exists on disk. A dangling link defaults
/// to a file unless its text ends with a directory separator.
#[derive(Default)]
pub(super) struct Folders {
    parents: HashMap<VirtualEntryId, u64>,
    children: HashMap<VirtualEntryId, HashMap<Vec<u8>, u64>>,
}

impl Folders {
    pub(super) fn record(&mut self, node: &ArchiveNode) {
        if matches!(node.kind, EntryKind::Directory | EntryKind::Symlink) {
            self.parents.insert(node.id, node.parent);
        }
    }
}

fn directory_target(
    source: &super::Source,
    target: &[u8],
    cancel: &Cancellation,
) -> Result<bool, FsError> {
    let folders = || source.visited.lock().unwrap_or_else(|e| e.into_inner());
    let parent = |id| {
        folders()
            .folders
            .parents
            .get(&id)
            .copied()
            .ok_or_else(|| super::failure("Missing archive link parent."))
    };
    let mut id = source.member.id;
    id.entry = parent(id)?;
    for part in target.split(|&byte| byte == b'/') {
        match part {
            b"" | b"." => continue,
            b".." => {
                id.entry = parent(id)?;
                continue;
            }
            _ => {}
        }
        // Release the traversal lock before asking the worker for a listing.
        let cached = folders()
            .folders
            .children
            .get(&id)
            .map(|nodes| nodes.get(part).copied());
        let child = if let Some(known) = cached {
            known
        } else {
            let listing = source.mount.list(id.entry, cancel);
            crate::copy_nested_retirement::observe_archive(&*source.mount);
            let mut children = HashMap::new();
            for node in listing? {
                if node.id.mount != id.mount || node.parent != id.entry {
                    return Err(super::failure("Invalid archive link parent listing."));
                }
                if node.kind == EntryKind::Directory {
                    children.insert(node.raw_name.to_vec(), node.id.entry);
                }
            }
            let found = children.get(part).copied();
            folders().folders.children.insert(id, children);
            found
        };
        let Some(child) = child else {
            return Ok(target.ends_with(b"/"));
        };
        id.entry = child;
    }
    Ok(true)
}

pub(super) fn symbolic_link(
    source: &super::Source,
    target: &[u8],
    cancel: &Cancellation,
) -> Result<TransferLinkRepresentation, FsError> {
    let text = std::str::from_utf8(target)
        .map_err(|_| super::failure("Archive link target is not Windows Unicode."))?;
    if text
        .split('/')
        .any(|part| !matches!(part, "." | "..") && part.ends_with([' ', '.']))
    {
        return Err(super::failure("Ambiguous Windows archive link target."));
    }
    let directory = directory_target(source, target, cancel)?;
    let wide: Vec<_> = text.replace('/', "\\").encode_utf16().collect();
    TransferLinkRepresentation::windows_symbolic_link(directory, 1, &wide, &wide)
}
