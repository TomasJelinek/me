//! Display of native and archive metadata supplied by the backend.
use midnight_core::{ArchiveNode, Entry, EntryKind, EntryMetadata};

#[path = "detail_attributes/windows.rs"]
mod dos;
#[path = "detail_attributes/linux.rs"]
mod posix;

#[cfg(windows)]
use dos::column_value as native_column_value;
#[cfg(windows)]
pub(crate) use dos::{dim_icon, explanation, fields};
#[cfg(target_os = "linux")]
use posix::column_value as native_column_value;
#[cfg(target_os = "linux")]
pub(crate) use posix::{dim_icon, explanation, fields};

/// A compact listing cell, from the same captured metadata as the status line.
pub(crate) fn column_value(entry: &Entry, metadata: &EntryMetadata) -> String {
    let Some(node) = entry.virtual_node.as_deref() else {
        return native_column_value(metadata).unwrap_or_else(|| "—".into());
    };
    let permissions = node
        .unix_mode
        .map(|mode| posix::permission_text(archive_type(node.kind), mode));
    let attributes = node.windows_attributes.map(dos::attribute_text);
    match (permissions, attributes) {
        (Some(mode), Some(attributes)) => format!("{mode} · {attributes}"),
        (Some(value), None) | (None, Some(value)) => value,
        (None, None) => "—".into(),
    }
}

pub(crate) fn archive_fields(node: &ArchiveNode) -> impl Iterator<Item = (&'static str, String)> {
    let permissions = node
        .unix_mode
        .map(|mode| posix::permission_field(archive_type(node.kind), mode));
    permissions
        .into_iter()
        .chain(node.windows_attributes.map(dos::attribute_field))
}

fn archive_type(kind: EntryKind) -> char {
    match kind {
        EntryKind::Directory => 'd',
        EntryKind::DirectoryLink | EntryKind::Symlink => 'l',
        EntryKind::File => '-',
        EntryKind::Other => '?',
    }
}

pub(crate) fn archive_explanation(node: &ArchiveNode) -> String {
    node.windows_attributes
        .map_or_else(String::new, dos::attribute_explanation)
}
