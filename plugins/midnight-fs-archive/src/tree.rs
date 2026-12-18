use crate::*;
use midnight_filesystem_api::{Attributes, Encryption, Timestamp, Unreadable};
use std::borrow::Cow;

/// Why a member that is not a directory is unreadable, as compact as the index needs:
/// a compression method's name lies once in `Archive::methods`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Reason {
    #[default]
    None,
    Encryption,
    /// Index into `Archive::methods`.
    Compression(u16),
    Link,
    UnsafeName,
    AmbiguousName,
    SpecialFile,
    Limit,
}

/// How a member's content can be read: its encryption and, when it cannot be read,
/// why. A regular file is readable exactly when its reason is `None`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Access {
    pub(crate) encryption: Encryption,
    pub(crate) reason: Reason,
}
impl Access {
    pub(crate) const READABLE: Self = Self {
        encryption: Encryption::None,
        reason: Reason::None,
    };
}

/// Display length of a member whose label is its raw name read as UTF-8.
const SAME_DISPLAY: u32 = u32::MAX;

/// One indexed member; its ID is its position plus 2 (the root, ID 1, has none). Its
/// raw name and a label that differs from it lie in the archive's name arena, so a
/// member costs this record and its name bytes instead of a public `Node` with two
/// allocations of its own: indexing a million TAR members fell from 241 to 105 bytes
/// each at peak (`measure_index_memory` in tests/performance.rs).
pub(crate) struct Member {
    pub(crate) parent: u64,
    /// Start of the raw name in the arena; a label that differs from it follows it.
    name: usize,
    name_length: u32,
    /// `SAME_DISPLAY`, or the length of the label stored after the raw name.
    display_length: u32,
    size: u64,
    pub(crate) modified: Option<Timestamp>,
    pub(crate) attributes: Attributes,
    pub(crate) kind: Kind,
    pub(crate) readable: bool,
    sized: bool,
    pub(crate) encryption: Encryption,
    /// A directory: a member below it is encrypted.
    contains_encrypted: bool,
    pub(crate) reason: Reason,
}
impl Member {
    /// Use the final kind: an unsafe directory name becomes a non-directory.
    pub(crate) fn set_unix_mode(&mut self, mode: Option<u32>) {
        let mask = midnight_filesystem_api::Protocol::V6.unix_mode_mask(self.kind);
        self.attributes.unix_mode = mode.map(|mode| mode as u16 & mask);
    }

    pub(crate) fn size(&self) -> Option<u64> {
        self.sized.then_some(self.size)
    }

    /// Once the format confirms a symbolic link, permit staging its raw target
    /// only for a safe, unambiguous entry with a supported codec. Keep the link
    /// unreadable as a file, even when its target can be staged.
    pub(crate) fn index_symlink(&mut self, length: u64) -> bool {
        if self.kind == Kind::Link
            && self.reason == Reason::Link
            && (1..=midnight_filesystem_api::MAX_LINK_TARGET).contains(&length)
        {
            self.kind = Kind::SymbolicLink;
            true
        } else {
            false
        }
    }
}

/// Look up `id` in (ID, value) pairs pushed in increasing ID order, as members are
/// indexed: a sorted list costs a fraction of a hash map per member.
pub(crate) fn find<T>(pairs: &[(u64, T)], id: u64) -> Option<&T> {
    let at = pairs.binary_search_by_key(&id, |(key, _)| *key).ok()?;
    Some(&pairs[at].1)
}

/// POSIX file types whose recorded bytes are never exposed as regular content.
/// A zero type leaves the format's normal file or directory classification in use.
pub(crate) fn special_posix_kind(mode: u32) -> Option<Kind> {
    match mode & 0o170000 {
        0 | 0o040000 | 0o100000 => None,
        0o120000 => Some(Kind::Link),
        _ => Some(Kind::Other),
    }
}

/// Names remain raw provider data. This predicate only permits byte-stream access;
/// it never turns a member into a native path or silently repairs its spelling.
/// `.` components (`./usr/bin/tool`) name the current directory and are harmless,
/// but a regular file cannot be named by a final `.`.
pub(crate) fn safe_name(name: &[u8]) -> bool {
    safe_path(name) && name.rsplit(|b| *b == b'/').next() != Some(b".")
}

/// A safe directory record may end in `.` (`./`, `a/.`): it names that directory.
fn safe_path(name: &[u8]) -> bool {
    !name.is_empty()
        && !name.contains(&0)
        && !name.contains(&b'\\')
        && !name.contains(&b':')
        && !name.starts_with(b"/")
        && name
            .split(|b| *b == b'/')
            .all(|part| !part.is_empty() && part != b"..")
}

/// The raw folder part and final component of a name that has a folder part.
fn split_folder(raw: &[u8]) -> Option<(&[u8], &[u8])> {
    let at = raw.iter().rposition(|b| *b == b'/')?;
    Some((&raw[..at], &raw[at + 1..]))
}

impl Archive {
    pub(crate) fn member(&self, id: u64) -> Option<&Member> {
        self.members.get(usize::try_from(id.checked_sub(2)?).ok()?)
    }

    pub(crate) fn member_mut(&mut self, id: u64) -> Option<&mut Member> {
        self.members
            .get_mut(usize::try_from(id.checked_sub(2)?).ok()?)
    }

    /// The raw name and the label of the member at `position`.
    fn names_of(&self, position: usize) -> (&[u8], Cow<'_, str>) {
        let member = &self.members[position];
        let end = member.name + member.name_length as usize;
        let name = &self.names[member.name..end];
        let display = match member.display_length {
            // Stored only from a `&str` whose bytes equal the raw name.
            SAME_DISPLAY => name,
            length => &self.names[end..end + length as usize],
        };
        (name, String::from_utf8_lossy(display))
    }

    /// The public node of the member at `position`.
    pub(crate) fn node(&self, position: usize) -> Node {
        let member = &self.members[position];
        let (name, display) = self.names_of(position);
        Node {
            id: position as u64 + 2,
            parent: member.parent,
            name: name.to_vec(),
            display: display.into_owned(),
            kind: member.kind,
            size: member.size(),
            readable: member.readable,
            modified: member.modified,
            attributes: member.attributes,
            encryption: member.encryption,
            contains_encrypted: member.contains_encrypted,
            unreadable: self.unreadable(member.reason),
        }
    }

    /// The public reason for `reason`.
    pub(crate) fn unreadable(&self, reason: Reason) -> Option<Unreadable> {
        Some(match reason {
            Reason::None => return None,
            Reason::Encryption => Unreadable::Encryption,
            Reason::Compression(index) => Unreadable::Compression(
                self.methods
                    .get(usize::from(index))
                    .cloned()
                    .unwrap_or_else(|| "unknown".into()),
            ),
            Reason::Link => Unreadable::Link,
            Reason::UnsafeName => Unreadable::UnsafeName,
            Reason::AmbiguousName => Unreadable::AmbiguousName,
            Reason::SpecialFile => Unreadable::SpecialFile,
            Reason::Limit => Unreadable::Limit,
        })
    }

    /// The reason that names compression `method`, keeping each name once: a lookup per
    /// unreadable member or block, not a scan of the names already kept.
    pub(crate) fn compression(&mut self, method: &str) -> Reason {
        if let Some(index) = self.method_index.get(method) {
            return Reason::Compression(*index);
        }
        // Formats name only a handful of methods: more names than the index type holds
        // would be a hostile archive's, and its members are then beyond bounds. Such a
        // name is not kept.
        let Ok(index) = u16::try_from(self.methods.len()) else {
            return Reason::Limit;
        };
        self.methods.push(method.to_owned());
        self.method_index.insert(method.to_owned(), index);
        Reason::Compression(index)
    }

    /// Release what only indexing needed and the spare capacity of the index.
    pub(crate) fn finish_index(&mut self) {
        self.directories = HashMap::new();
        self.last_folder = (Vec::new(), 0);
        self.members.shrink_to_fit();
        self.names.shrink_to_fit();
        self.zip_members.shrink_to_fit();
    }

    /// Record the length the archive's directory declares for the just-indexed member
    /// that cannot be read: it is shown, while no budget counts what is never staged.
    pub(crate) fn declared_size(&mut self, size: u64) {
        if let Some(member) = self.members.last_mut() {
            member.size = size;
            member.sized = true;
        }
    }

    /// Add the bounded declared length to the just-indexed file or link target.
    pub(crate) fn indexed_size(&mut self, size: u64) -> Result<u64, Error> {
        self.total = self.total.checked_add(size).ok_or_else(Error::limit)?;
        if size > self.limits.max_entry || self.total > self.limits.max_total {
            return Err(Error::limit());
        }
        let id = self.members.len() as u64 + 1;
        let member = self.members.last_mut().ok_or_else(Error::limit)?;
        member.size = size;
        member.sized = true;
        Ok(id)
    }
    /// Index one member. Returns its node ID; a `./` directory record names the
    /// root (ID 1), which has no node or metadata of its own. A regular file with no
    /// reason in `access` is readable; an unsafe name overrides any reason, and links
    /// and special records always have one.
    pub(crate) fn add(
        &mut self,
        raw: &[u8],
        display: &str,
        kind: Kind,
        data: Option<Content>,
        access: Access,
    ) -> Result<u64, Error> {
        let raw = if kind == Kind::Directory {
            raw.strip_suffix(b"/").unwrap_or(raw)
        } else {
            raw
        };
        if raw.len() > midnight_filesystem_api::MAX_NAME
            || display.len() > midnight_filesystem_api::MAX_NAME
        {
            return Err(Error::limit());
        }
        let safe = if kind == Kind::Directory {
            safe_path(raw)
        } else {
            safe_name(raw)
        };
        if !safe {
            // Unsafe records stay visible at the root under their complete raw name.
            // They never become navigable, always-empty directories named `..` or `C:`.
            let (kind, encryption) = if kind == Kind::Directory {
                (Kind::Other, Encryption::None)
            } else {
                (kind, access.encryption)
            };
            let access = Access {
                encryption,
                reason: Reason::UnsafeName,
            };
            return self.push(1, raw, display, kind, data, access);
        }
        // A name in the folder the last name resolved to: the same raw folder part
        // resolves to the same folder, which indexing never removes. The final
        // component is not `.`, so it is the member's name and its label is the
        // display's last component, as in the general walk below.
        if let Some((folder, name)) = split_folder(raw)
            && name != b"."
            && self.last_folder.1 != 0
            && self.last_folder.0 == folder
        {
            let parent = self.last_folder.1;
            let label = display
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or_default();
            return self.index_member(parent, name, label, kind, data, access);
        }
        let parts: Vec<&[u8]> = raw.split(|b| *b == b'/').collect();
        let labels: Vec<&str> = display.trim_end_matches('/').split('/').collect();
        let matching = parts.len() == labels.len();
        let last = parts.len() - 1;
        let components: Vec<(&[u8], Cow<'_, str>)> = parts
            .iter()
            .enumerate()
            .filter(|(_, part)| **part != b".")
            .map(|(index, part)| {
                let label = if matching {
                    Cow::Borrowed(labels[index])
                } else if index == last {
                    Cow::Borrowed(labels[labels.len() - 1])
                } else {
                    String::from_utf8_lossy(part)
                };
                (*part, label)
            })
            .collect();
        let Some(((name, label), parents)) = components.split_last() else {
            return Ok(1);
        };
        let mut parent = 1;
        for (part, label) in parents {
            parent = self.directory(parent, part, label)?;
        }
        if let Some((folder, last)) = split_folder(raw)
            && last != b"."
        {
            self.last_folder.0.clear();
            self.last_folder.0.extend_from_slice(folder);
            self.last_folder.1 = parent;
        }
        self.index_member(parent, name, label, kind, data, access)
    }

    /// Index the member `name` with its `label` below the folder `parent`.
    fn index_member(
        &mut self,
        parent: u64,
        name: &[u8],
        label: &str,
        kind: Kind,
        data: Option<Content>,
        access: Access,
    ) -> Result<u64, Error> {
        if kind == Kind::Directory {
            return self.directory(parent, name, label);
        }
        let reason = match (kind, access.reason) {
            (Kind::Link, Reason::None) => Reason::Link,
            (Kind::Other, Reason::None) => Reason::SpecialFile,
            (_, reason) => reason,
        };
        self.push(
            parent,
            name,
            label,
            kind,
            data,
            Access {
                encryption: access.encryption,
                reason,
            },
        )
    }
    /// The directory `name` below `parent`, created on first encounter.
    fn directory(&mut self, parent: u64, name: &[u8], label: &str) -> Result<u64, Error> {
        let key = (parent, name.to_vec());
        if let Some(existing) = self.directories.get(&key) {
            return Ok(*existing);
        }
        let id = self.push(parent, name, label, Kind::Directory, None, Access::READABLE)?;
        self.directories.insert(key, id);
        Ok(id)
    }
    fn push(
        &mut self,
        parent: u64,
        name: &[u8],
        display: &str,
        kind: Kind,
        data: Option<Content>,
        access: Access,
    ) -> Result<u64, Error> {
        let size = data.as_ref().map(|v| v.length);
        self.total = self
            .total
            .checked_add(size.unwrap_or(0))
            .ok_or_else(Error::limit)?;
        if size.unwrap_or(0) > self.limits.max_entry || self.total > self.limits.max_total {
            return Err(Error::limit());
        }
        // `add` bounds both names, which a lossy label can at most triple.
        let (Ok(name_length), Ok(label_length)) =
            (u32::try_from(name.len()), u32::try_from(display.len()))
        else {
            return Err(Error::limit());
        };
        // The index is the worker's largest allocation: growing it past the worker's
        // memory fails this archive with a reason instead of ending the worker.
        if self.members.try_reserve(1).is_err()
            || self.names.try_reserve(name.len() + display.len()).is_err()
        {
            return Err(Error::new(
                ErrorCode::Limit,
                format!(
                    "This archive has more members than the archive worker's memory \
                     holds ({} indexed)",
                    self.members.len()
                ),
            ));
        }
        let position = self.members.len();
        let id = position as u64 + 2;
        let start = self.names.len();
        self.names.extend_from_slice(name);
        let display_length = if display.as_bytes() == name {
            SAME_DISPLAY
        } else {
            self.names.extend_from_slice(display.as_bytes());
            label_length
        };
        self.children.entry(parent).or_default().push(position);
        let directory = kind == Kind::Directory;
        let encryption = if directory {
            Encryption::None
        } else {
            access.encryption
        };
        self.members.push(Member {
            parent,
            name: start,
            name_length,
            display_length,
            size: size.unwrap_or(0),
            modified: None,
            attributes: Attributes::default(),
            kind,
            readable: kind == Kind::File && access.reason == Reason::None,
            sized: size.is_some(),
            encryption,
            contains_encrypted: false,
            reason: if directory {
                Reason::None
            } else {
                access.reason
            },
        });
        if encryption != Encryption::None {
            self.mark_encrypted(parent);
        }
        if let Some(data) = data {
            self.contents.insert(id, data);
        }
        Ok(id)
    }

    /// Mark `directory` and the directories above it as holding an encrypted member.
    /// Marking stops at the first one already marked, so each directory is marked once.
    fn mark_encrypted(&mut self, mut directory: u64) {
        while let Some(member) = self.member_mut(directory) {
            if member.contains_encrypted {
                return;
            }
            member.contains_encrypted = true;
            directory = member.parent;
        }
    }
}
