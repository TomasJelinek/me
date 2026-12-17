use super::*;
use crate::directory_records::Cursor;
use std::{
    collections::VecDeque,
    ffi::{OsStr, OsString},
    io::{Read, Seek, SeekFrom},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
};
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
};

#[path = "transfer_network_source.rs"]
mod network;
#[path = "transfer_source_root.rs"]
pub(super) mod root;

pub(super) struct Source {
    entry: TransferEntry,
    native: Native,
    parent: Arc<File>,
    parent_path: PathBuf,
    parent_identity: TransferIdentity,
    name: OsString,
    file: Arc<File>,
    readable: Option<File>,
    // Size, LastWriteTime and creation time; ChangeTime is not part of it.
    stamp: (u64, u64, u64),
    listing: Listing,
    access: Access,
    /// Physical ancestors held against rename on an SMB source without file IDs.
    network: Option<Arc<network::Ancestors>>,
    /// How the Move capture of each Move child compares the child's pinned revision.
    move_revisions: TransferRevisionPolicy,
    link: Option<Arc<source_links::Binding>>,
    /// A link transferred as a link (Preserve, or a link FollowLinks cannot follow).
    leaf: Option<Leaf>,
    parent_ancestry: Option<Arc<Ancestor>>,
    directory_ancestry: Option<Arc<Ancestor>>,
    /// The named streams a verified copy of this file carried, shared with its Move
    /// capture (`streams::Copied`).
    streams: super::streams::Copied,
    // Last: all native fields, including lazy readable upgrades, close before this signal.
    _namespace_owner: super::namespace::NativeOwner,
}

/// A link kept as a link: the proof of its exact representation and, under FollowLinks,
/// why it was not followed.
struct Leaf {
    proof: Arc<source_links::OriginalLink>,
    unfollowed: Option<String>,
}
/// A source's directory and its already proven identity, for opening its children.
#[derive(Clone)]
struct Parent {
    file: Arc<File>,
    path: PathBuf,
    identity: Option<TransferIdentity>,
    ancestry: Option<Arc<Ancestor>>,
    network: Option<Arc<network::Ancestors>>,
}

struct Ancestor {
    _directory: Arc<File>,
    identity: TransferIdentity,
    parent: Parent,
    link: Option<Arc<source_links::Binding>>,
    contains_link: bool,
}

#[derive(Clone, Copy)]
enum Access {
    Copy(CopyLinkPolicy),
    Discover(CopyLinkPolicy),
    Move(CopyLinkPolicy),
}

impl Access {
    fn links(self) -> CopyLinkPolicy {
        match self {
            Self::Copy(links) | Self::Discover(links) | Self::Move(links) => links,
        }
    }

    fn projects_links(self) -> bool {
        matches!(
            self.links(),
            CopyLinkPolicy::FollowDirectoryContents
                | CopyLinkPolicy::EmptyDirectories
                | CopyLinkPolicy::FollowLinks
        )
    }

    /// Whether folders on the current path are kept to refuse a followed link back to one.
    fn follows(self) -> bool {
        matches!(
            self.links(),
            CopyLinkPolicy::FollowDirectoryContents | CopyLinkPolicy::FollowLinks
        )
    }
}

#[derive(Default)]
struct Listing {
    names: VecDeque<Listed>,
    cursor: Cursor,
}

/// A child as its directory record describes it.
struct Listed {
    name: OsString,
    native: Native,
    /// End of file; meaningful for files.
    size: u64,
    modified: Option<std::time::SystemTime>,
}

impl Listing {
    fn for_source(without_ids: bool) -> Self {
        Self {
            cursor: if without_ids {
                Cursor::without_ids()
            } else {
                Cursor::default()
            },
            ..Default::default()
        }
    }
    fn fill(&mut self, directory: &File, path: &Path) -> Result<(), FsError> {
        let names = &mut self.names;
        self.cursor
            .next_batch(directory, &mut |record| {
                names.push_back(Listed {
                    name: OsString::from_wide(record.name),
                    native: record.native,
                    size: record.size,
                    modified: record.modified(),
                });
                Ok(())
            })
            .map_err(|e| error(path, e))
    }
}

impl Source {
    pub(super) fn open(
        parent: Arc<File>,
        parent_path: PathBuf,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<Self, FsError> {
        Self::open_with_links(parent, parent_path, name, CopyLinkPolicy::Reject, cancel)
    }
    pub(super) fn open_with_links(
        parent: Arc<File>,
        parent_path: PathBuf,
        name: &OsStr,
        links: CopyLinkPolicy,
        cancel: &Cancellation,
    ) -> Result<Self, FsError> {
        Self::open_with_access(
            Parent {
                file: parent,
                path: parent_path,
                identity: None,
                ancestry: None,
                network: None,
            },
            name,
            None,
            Access::Copy(links),
            cancel,
        )
    }
    pub(super) fn open_for_move(
        parent: Arc<File>,
        parent_path: PathBuf,
        name: &OsStr,
        links: CopyLinkPolicy,
        cancel: &Cancellation,
    ) -> Result<Self, FsError> {
        Self::open_with_access(
            Parent {
                file: parent,
                path: parent_path,
                identity: None,
                ancestry: None,
                network: None,
            },
            name,
            None,
            Access::Move(links),
            cancel,
        )
    }
    /// The revision policy of this Move source's children's Move captures.
    pub(super) fn with_move_revisions(mut self, revisions: TransferRevisionPolicy) -> Self {
        self.move_revisions = revisions;
        self
    }
    pub(super) fn native_file(&self) -> Arc<File> {
        self.file.clone()
    }
    pub(super) fn copied_streams(&self) -> super::streams::Copied {
        self.streams.clone()
    }
    pub(super) fn original_link(&self) -> Option<Arc<source_links::OriginalLink>> {
        self.link.as_ref().map(|binding| binding.original_link())
    }
    /// `listed` is the child's classification from its directory record. Without it, a
    /// no-follow probe classifies the entry first.
    fn open_with_access(
        mut parent: Parent,
        name: &OsStr,
        listed: Option<Native>,
        access: Access,
        cancel: &Cancellation,
    ) -> Result<Self, FsError> {
        let path = parent.path.join(name);
        checked(cancel, &path)?;
        validate_name(name).map_err(|e| error(&path, e))?;
        let (expected, probed) = match listed {
            Some(native) => (native, None),
            None => {
                let probe = native::open_relative(
                    &parent.file,
                    name,
                    FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    FILE_OPEN,
                    0,
                )
                .map_err(|e| error(&path, e))?;
                let native = Native::query(&probe).map_err(|e| error(&path, e))?;
                let id = if parent.network.is_none() {
                    match identity(&probe, &path) {
                        Ok(id) => Some(id),
                        Err(failure) if network::missing_id(&failure, access, &probe, &path)? => {
                            return network::open(&parent.file, &parent.path, name, access, cancel);
                        }
                        Err(failure) => return Err(failure),
                    }
                } else {
                    None
                };
                (native, id)
            }
        };
        let expected_kind = expected.kind();
        if parent.network.is_some() && expected.link() {
            return Err(unsupported(
                &path,
                "cannot safely resolve a link on a network share without file IDs",
            ));
        }
        let link_kind = matches!(expected_kind, EntryKind::DirectoryLink | EntryKind::Symlink);
        if link_kind && !matches!(access, Access::Move(_)) && access.links().recreates_links() {
            // Preserve keeps every link; FollowLinks follows what it can and keeps the rest.
            let followed = if access.links() == CopyLinkPolicy::FollowLinks {
                Self::follow(&parent, name, &path, expected, probed, cancel)?
            } else {
                Err(None)
            };
            match followed {
                Ok(binding) => {
                    return Self::open_followed(parent, name, expected, probed, access, binding);
                }
                Err(reason) => {
                    return Self::leaf(parent, name, expected, probed, access, reason, cancel);
                }
            }
        }
        let (file, link) = if expected_kind == EntryKind::DirectoryLink
            && !matches!(access, Access::Move(_))
            && access.projects_links()
        {
            let (file, link) = source_links::Binding::capture(
                parent.file.clone(),
                name,
                &path,
                expected,
                probed,
                access.links() == CopyLinkPolicy::FollowDirectoryContents,
                cancel,
            )?;
            (file, Some(link))
        } else {
            let file = open_ordinary(&parent.file, name, &path, expected_kind, access)?;
            (Arc::new(file), None)
        };
        let get_identity = if parent.network.is_some() {
            super::network_identity::binding
        } else {
            identity
        };
        let object = match get_identity(&file, &path) {
            Ok(id) => id,
            Err(failure)
                if parent.network.is_none()
                    && network::missing_id(&failure, access, &file, &path)? =>
            {
                return network::open(&parent.file, &parent.path, name, access, cancel);
            }
            Err(failure) => return Err(failure),
        };
        let (mut entry, native, meta) = classified_using(&file, &path, |_, _| Ok(object))?;
        if let Some(link) = &link {
            if link.is_empty() {
                if native.kind() != EntryKind::DirectoryLink {
                    return Err(invalid(&path, "directory link changed while opening"));
                }
                entry.item.kind = EntryKind::Directory;
                entry.item.metadata.native_attributes =
                    Some(native.attributes & !FILE_ATTRIBUTE_REPARSE_POINT);
            } else if native.kind() != EntryKind::Directory {
                return Err(invalid(
                    &path,
                    "directory link target changed while opening",
                ));
            }
        } else if probed.is_some_and(|id| id != entry.identity) || native.kind() != expected_kind {
            return Err(invalid(&path, "source changed while opening"));
        }
        let stamp = (
            meta.file_size(),
            meta.last_write_time(),
            meta.creation_time(),
        );
        // A cloud placeholder or deduplicated/WOF file is read through its filter so its
        // data hydrates instead of copying (and then verifying) the raw reparse stub.
        let readable =
            if matches!(access, Access::Copy(_)) && native.filtered() && !native.directory() {
                let content = crate::reparse::reopen_content(
                    &file,
                    native,
                    FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                    FILE_SHARE_READ,
                )
                .map_err(|e| error(&path, e))?;
                if get_identity(&content, &path)? != entry.identity {
                    return Err(invalid(&path, "source changed while opening its content"));
                }
                Some(content)
            } else {
                None
            };
        let parent_identity = match parent.identity {
            Some(identity) => identity,
            None => get_identity(&parent.file, &parent.path)?,
        };
        parent.identity = Some(parent_identity);
        if link.as_ref().is_some_and(|link| !link.is_empty())
            && (entry.identity == parent_identity
                || contains_identity(parent.ancestry.as_deref(), entry.identity))
        {
            return Err(invalid(
                &path,
                "directory link forms a cycle in the Copy source",
            ));
        }
        let directory_ancestry = (entry.item.kind == EntryKind::Directory
            && (parent.network.is_some() || access.follows()))
        .then(|| {
            Arc::new(Ancestor {
                _directory: file.clone(),
                identity: entry.identity,
                parent: parent.clone(),
                link: link.clone(),
                contains_link: link.is_some() || has_followed_link(parent.ancestry.as_deref()),
            })
        });
        let namespace_owner = if parent.network.is_some() {
            Default::default()
        } else {
            super::namespace::owner(&[parent_identity, entry.identity])
        };
        Ok(Self {
            entry,
            native,
            parent: parent.file,
            parent_path: parent.path,
            parent_identity,
            name: name.to_owned(),
            file,
            readable,
            stamp,
            listing: Listing::for_source(parent.network.is_some()),
            access,
            network: parent.network,
            move_revisions: TransferRevisionPolicy::Exact,
            link,
            leaf: None,
            parent_ancestry: parent.ancestry,
            directory_ancestry,
            streams: Default::default(),
            _namespace_owner: namespace_owner,
        })
    }

    /// FollowLinks: the binding of a link to a folder or to an ordinary file on a local
    /// drive that this process can read, or (as `Err`) why the link is kept as a link.
    /// Cancellation and changes while the link is opened stay errors.
    #[allow(clippy::type_complexity)]
    fn follow(
        parent: &Parent,
        name: &OsStr,
        path: &Path,
        expected: Native,
        probed: Option<TransferIdentity>,
        cancel: &Cancellation,
    ) -> Result<Result<(Arc<File>, Arc<source_links::Binding>), Option<String>>, FsError> {
        let captured = if expected.kind() == EntryKind::DirectoryLink {
            source_links::Binding::capture(
                parent.file.clone(),
                name,
                path,
                expected,
                probed,
                true,
                cancel,
            )
        } else {
            source_links::Binding::capture_file(
                parent.file.clone(),
                name,
                path,
                expected,
                probed,
                cancel,
            )
        };
        let (file, binding) = match captured {
            Ok(captured) => captured,
            Err(failure) => return unfollowed(failure).map(Err),
        };
        if expected.kind() == EntryKind::DirectoryLink {
            let target = identity(&file, path)?;
            // A selected link has no parent identity here, so a selected link to the folder
            // that holds it is followed once, as on Linux; met again inside that copy, it
            // is a cycle and kept as a link (docs/developer/acceptance/transfers.md, T-L02).
            if parent.identity == Some(target)
                || contains_identity(parent.ancestry.as_deref(), target)
            {
                return Ok(Err(Some(
                    "it points to a folder that contains it, so following it would never end"
                        .into(),
                )));
            }
        }
        Ok(Ok((file, binding)))
    }

    /// The followed target of a link (FollowLinks): a folder, or a file read as itself.
    fn open_followed(
        mut parent: Parent,
        name: &OsStr,
        expected: Native,
        probed: Option<TransferIdentity>,
        access: Access,
        (file, link): (Arc<File>, Arc<source_links::Binding>),
    ) -> Result<Self, FsError> {
        let path = parent.path.join(name);
        let (entry, native, meta) = classified_with_metadata(&file, &path)?;
        let expected_target = if expected.kind() == EntryKind::DirectoryLink {
            EntryKind::Directory
        } else {
            EntryKind::File
        };
        if native.kind() != expected_target
            || probed.is_some_and(|id| id != link.original_identity())
        {
            return Err(invalid(
                &path,
                "directory link target changed while opening",
            ));
        }
        let parent_identity = match parent.identity {
            Some(identity) => identity,
            None => identity(&parent.file, &parent.path)?,
        };
        parent.identity = Some(parent_identity);
        let directory_ancestry = (entry.item.kind == EntryKind::Directory).then(|| {
            Arc::new(Ancestor {
                _directory: file.clone(),
                identity: entry.identity,
                parent: parent.clone(),
                link: Some(link.clone()),
                contains_link: true,
            })
        });
        let namespace_owner = super::namespace::owner(&[parent_identity, entry.identity]);
        Ok(Self {
            stamp: (
                meta.file_size(),
                meta.last_write_time(),
                meta.creation_time(),
            ),
            entry,
            native,
            parent: parent.file,
            parent_path: parent.path,
            parent_identity,
            name: name.to_owned(),
            file,
            readable: None,
            listing: Listing::default(),
            access,
            move_revisions: TransferRevisionPolicy::Exact,
            link: Some(link),
            network: None,
            leaf: None,
            parent_ancestry: parent.ancestry,
            directory_ancestry,
            streams: Default::default(),
            _namespace_owner: namespace_owner,
        })
    }

    /// A link kept as a link: its own no-follow handle and the proof of its exact
    /// representation; its target is never opened.
    fn leaf(
        mut parent: Parent,
        name: &OsStr,
        expected: Native,
        probed: Option<TransferIdentity>,
        access: Access,
        unfollowed: Option<String>,
        cancel: &Cancellation,
    ) -> Result<Self, FsError> {
        let path = parent.path.join(name);
        checked(cancel, &path)?;
        let directory = expected.kind() == EntryKind::DirectoryLink;
        let file = Arc::new(
            source_links::open_link(&parent.file, name, directory).map_err(|e| error(&path, e))?,
        );
        let proof = Arc::new(source_links::OriginalLink::capture(
            &file,
            &path,
            expected,
            probed,
            source_links::Targets::Any,
        )?);
        let (entry, native, meta) = classified_with_metadata(&file, &path)?;
        if entry.identity != proof.entry.identity {
            return Err(invalid(&path, "source changed while opening"));
        }
        let parent_identity = match parent.identity {
            Some(identity) => identity,
            None => identity(&parent.file, &parent.path)?,
        };
        parent.identity = Some(parent_identity);
        let namespace_owner = super::namespace::owner(&[parent_identity, entry.identity]);
        Ok(Self {
            stamp: (
                meta.file_size(),
                meta.last_write_time(),
                meta.creation_time(),
            ),
            entry,
            native,
            parent: parent.file,
            parent_path: parent.path,
            parent_identity,
            name: name.to_owned(),
            file,
            readable: None,
            listing: Listing::default(),
            access,
            move_revisions: TransferRevisionPolicy::Exact,
            link: None,
            network: None,
            leaf: Some(Leaf { proof, unfollowed }),
            parent_ancestry: parent.ancestry,
            directory_ancestry: None,
            streams: Default::default(),
            _namespace_owner: namespace_owner,
        })
    }

    /// The link this source keeps as a link, with why FollowLinks did not follow it.
    pub(super) fn link_leaf(&self) -> Option<Arc<source_links::OriginalLink>> {
        self.leaf.as_ref().map(|leaf| leaf.proof.clone())
    }
    fn fill_names(&mut self) -> Result<(), FsError> {
        self.ensure_readable()?;
        let directory = self.readable.as_ref().unwrap_or(&self.file);
        self.listing.fill(directory, &self.entry.item.path)
    }
    /// Opens a listed child relative to this directory, reusing its proven identity.
    fn open_listed(
        &self,
        name: &OsStr,
        native: Native,
        cancel: &Cancellation,
    ) -> Result<Self, FsError> {
        Self::open_with_access(
            self.child_parent(),
            name,
            Some(native),
            Access::Copy(self.access.links()),
            cancel,
        )
    }

    fn child_parent(&self) -> Parent {
        Parent {
            file: self.file.clone(),
            path: self.entry.item.path.clone(),
            identity: Some(self.entry.identity),
            ancestry: self.directory_ancestry.clone(),
            network: self.network.clone(),
        }
    }

    fn empty_projection(&self) -> bool {
        self.link.as_ref().is_some_and(|link| link.is_empty())
    }
}
impl TransferSource for Source {
    fn native_namespace_scope(
        &self,
        cancel: &Cancellation,
    ) -> Result<Option<Arc<dyn midnight_core::TransferNamespacePin>>, FsError> {
        self.revalidate(cancel)?;
        if self.network.is_some()
            || self.link.is_some()
            || has_followed_link(self.parent_ancestry.as_deref())
        {
            // A logical name alone cannot recapture the original object and its target.
            return Ok(None);
        }
        source_scope(
            &self.parent,
            &self.parent_path,
            &self.name,
            &self.entry,
            self.access,
            cancel,
        )
    }
    fn discover(
        &self,
        cancel: &Cancellation,
        visit: &mut dyn FnMut(&MutationItem),
    ) -> Result<(), FsError> {
        self.revalidate(cancel)?;
        if self.leaf.is_some() {
            visit(&self.entry.item);
            return Ok(());
        }
        if self.network.is_some() || self.access.projects_links() {
            self.discover_projection(cancel, visit)?;
            return self.revalidate(cancel);
        }
        crate::mutation::discovery::walk_transfer(
            &self.parent,
            &self.file,
            &self.name,
            &self.entry.item.path,
            cancel,
            visit,
        )?;
        self.revalidate(cancel)
    }
    fn open_child(
        &self,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<Box<dyn TransferSource>, FsError> {
        self.revalidate(cancel)?;
        if self.entry.item.kind != EntryKind::Directory {
            return Err(invalid(
                &self.entry.item.path,
                "named child requires a directory",
            ));
        }
        if self.empty_projection() {
            return Err(error(
                &self.entry.item.path.join(name),
                io::ErrorKind::NotFound.into(),
            ));
        }
        Self::open_with_access(
            self.child_parent(),
            name,
            None,
            Access::Copy(self.access.links()),
            cancel,
        )
        .map(|source| Box::new(source) as Box<dyn TransferSource>)
    }
    fn next_move_child(
        &mut self,
        cancel: &Cancellation,
    ) -> Result<Option<midnight_core::PreparedTransferMove>, FsError> {
        self.check_move_children(CopyLinkPolicy::Reject)?;
        self.next_name(cancel)?
            .map(|(name, _)| self.prepare_ordinary_move_child(&name, cancel))
            .transpose()
    }
    fn next_move_child_with_links(
        &mut self,
        links: CopyLinkPolicy,
        cancel: &Cancellation,
    ) -> Result<Option<midnight_core::PreparedTransferMoveEntry>, FsError> {
        self.check_move_children(links)?;
        self.next_name(cancel)?
            .map(|(name, listed)| self.prepare_move_entry(&name, Some(listed), links, cancel))
            .transpose()
    }
    fn next_move_child_or_failure(
        &mut self,
        links: CopyLinkPolicy,
        cancel: &Cancellation,
    ) -> Result<Option<midnight_core::TransferMoveChild>, FsError> {
        self.check_move_children(links)?;
        let Some((name, listed)) = self.next_name(cancel)? else {
            return Ok(None);
        };
        // A Windows child is prepared below the folder's held handle with nothing that
        // every child would fail alike, so each preparation failure is the child's.
        Ok(Some(
            self.prepare_move_entry(&name, Some(listed), links, cancel)
                .map_err(|error| midnight_core::TransferChildFailure { name, error }),
        ))
    }
    fn prepare_move_child(
        &self,
        name: &OsStr,
        links: CopyLinkPolicy,
        cancel: &Cancellation,
    ) -> Result<midnight_core::PreparedTransferMoveEntry, FsError> {
        self.check_move_children(links)?;
        self.revalidate(cancel)?;
        self.prepare_move_entry(name, None, links, cancel)
    }
    fn prepare_modified_time(
        &self,
        cancel: &Cancellation,
    ) -> Result<Box<dyn midnight_core::TransferModifiedTimePin>, FsError> {
        if self.entry.item.kind != EntryKind::File {
            return Err(unsupported(
                &self.entry.item.path,
                "required modified time supports regular files only",
            ));
        }
        self.revalidate(cancel)?;
        super::metadata::prepare(
            self.file.clone(),
            self._namespace_owner.clone(),
            &self.entry.item.path,
            cancel,
        )
    }
    /// Read from the retained handle: a followed link's target, never the link.
    fn preserved_metadata(
        &self,
        cancel: &Cancellation,
    ) -> Result<midnight_core::TransferPreservedMetadata, FsError> {
        checked(cancel, &self.entry.item.path)?;
        super::preserve::read(&self.file, &self.entry.item.path)
    }
    fn rewind_for_validation(
        &mut self,
        cancel: &Cancellation,
    ) -> Result<Box<dyn midnight_core::TransferReadGuard>, FsError> {
        if self.entry.item.kind != EntryKind::File {
            return Err(unsupported(
                &self.entry.item.path,
                "only regular files support retained validation",
            ));
        }
        checked(cancel, &self.entry.item.path)?;
        self.ensure_readable()?;
        super::validation::rewind(
            self.read_file(),
            &self.entry.item.path,
            cancel,
            self.network.is_none(),
        )
    }
    fn seek_for_validation(&mut self, offset: u64, cancel: &Cancellation) -> Result<u64, FsError> {
        checked(cancel, &self.entry.item.path)?;
        self.ensure_readable()?;
        let file = self.read_file();
        let length = file
            .metadata()
            .map_err(|e| error(&self.entry.item.path, e))?
            .len();
        if offset > length {
            return Err(invalid(
                &self.entry.item.path,
                "validation offset exceeds retained file length",
            ));
        }
        let reached = (&*file)
            .seek(SeekFrom::Start(offset))
            .map_err(|e| error(&self.entry.item.path, e))?;
        if reached != offset {
            return Err(invalid(
                &self.entry.item.path,
                "validation seek did not reach requested offset",
            ));
        }
        Ok(length)
    }
    fn entry(&self) -> &TransferEntry {
        &self.entry
    }
    fn native_identity(&self) -> Option<TransferIdentity> {
        self.network.is_none().then_some(self.entry.identity)
    }
    fn requires_copy_directory_guard(&self) -> bool {
        self.network.is_some()
    }
    fn native_original_identity(&self) -> Option<TransferIdentity> {
        self.link
            .as_ref()
            .map(|link| link.original_identity())
            .or_else(|| self.native_identity())
    }
    fn revalidate(&self, cancel: &Cancellation) -> Result<(), FsError> {
        let path = &self.entry.item.path;
        checked(cancel, path)?;
        if self.network.is_some() {
            // Every physical ancestor and the leaf deny delete sharing. Check that any
            // logical path through a mapped drive or share still reaches this pinned parent.
            network::revalidate_parent(&self.parent_path, self.parent_identity)?;
        } else {
            revalidate_parent(
                &self.parent_path,
                self.parent_identity,
                self.parent_ancestry.as_deref(),
                path,
                cancel,
            )?;
        }
        if let Some(link) = &self.link {
            link.revalidate(cancel)?;
            // A followed file's content must also still be the captured revision.
            if self.entry.item.kind == EntryKind::File {
                let meta = self.file.metadata().map_err(|e| error(path, e))?;
                if (
                    meta.file_size(),
                    meta.last_write_time(),
                    meta.creation_time(),
                ) != self.stamp
                {
                    return Err(invalid(path, "source content changed"));
                }
            }
            return Ok(());
        }
        let visible = native::open_relative(
            &self.parent,
            &self.name,
            FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            0,
        )
        .map_err(|e| error(path, e))?;
        let visible_id = if self.network.is_some() {
            super::network_identity::binding(&visible, path)?
        } else {
            identity(&visible, path)?
        };
        if visible_id != self.entry.identity {
            return Err(invalid(path, "source identity changed"));
        }
        if let Some(leaf) = &self.leaf {
            // The same link, with exactly the same target as when it was captured.
            leaf.proof.validate_binding(&visible, path)?;
        }
        let meta = self.file.metadata().map_err(|e| error(path, e))?;
        if self.entry.item.kind == EntryKind::File
            && (
                meta.file_size(),
                meta.last_write_time(),
                meta.creation_time(),
            ) != self.stamp
        {
            return Err(invalid(path, "source content changed"));
        }
        Ok(())
    }
    fn link_representation(
        &self,
        cancel: &Cancellation,
    ) -> Result<midnight_core::TransferLinkRepresentation, FsError> {
        let path = &self.entry.item.path;
        let leaf = self
            .leaf
            .as_ref()
            .ok_or_else(|| unsupported(path, "this source is not a link kept as a link"))?;
        // Revalidation reads the visible link's representation again.
        self.revalidate(cancel)?;
        Ok(leaf.proof.representation().clone())
    }
    fn link_not_followed(&self) -> Option<String> {
        self.leaf.as_ref().and_then(|leaf| leaf.unfollowed.clone())
    }
    fn read_chunk(&mut self, buffer: &mut [u8], cancel: &Cancellation) -> Result<usize, FsError> {
        checked(cancel, &self.entry.item.path)?;
        if self.entry.item.kind != EntryKind::File {
            return Err(invalid(
                &self.entry.item.path,
                "directory content is not a byte stream",
            ));
        }
        self.ensure_readable()?;
        self.read_file()
            .read(buffer)
            .map_err(|e| error(&self.entry.item.path, e))
    }
    fn named_streams(&mut self, cancel: &Cancellation) -> Vec<midnight_core::TransferNamedStream> {
        if self.entry.item.kind != EntryKind::File
            || self.streams.accepted()
            || checked(cancel, &self.entry.item.path).is_err()
            || self.ensure_readable().is_err()
        {
            return Vec::new();
        }
        super::streams::read(self.read_file()).unwrap_or_default()
    }
    fn named_streams_copied(&mut self, streams: &[midnight_core::TransferNamedStream]) {
        self.streams.record(streams);
    }
    fn uncarried(
        &self,
        extras: midnight_core::TransferExtras,
        stores_named_streams: bool,
        cancel: &Cancellation,
    ) -> Result<midnight_core::TransferUncarried, FsError> {
        let mut uncarried = midnight_core::TransferUncarried::default();
        if self.entry.item.kind != EntryKind::File {
            return Ok(uncarried);
        }
        checked(cancel, &self.entry.item.path)?;
        use super::streams;
        // A list that cannot be read names nothing here; a Move's removal check still
        // refuses a source whose streams it cannot establish.
        let list = streams::list(&self.file).unwrap_or_default();
        let carried = stores_named_streams
            && !extras.ignore_named_streams
            && streams::carried(&list).is_some();
        if !carried {
            for stream in streams::named(&list) {
                let shown = streams::shown(&stream.name);
                if extras.ignore_named_streams || streams::is_discardable(&stream.name) {
                    uncarried.dropped.push(shown);
                } else {
                    uncarried.asked.push(shown);
                }
            }
        }
        // The job accepts the combined report. Only streams named before the
        // extended attributes are added can be left out of the verified copy.
        self.streams
            .propose_omission(!uncarried.asked.is_empty() || !uncarried.dropped.is_empty());
        if !extras.extended_metadata {
            // A filesystem without EAs (FAT, a share that does not report them) has none.
            let names = super::destination::extended::ea_names(&self.file, &self.entry.item.path)
                .unwrap_or_default();
            uncarried.asked.extend(
                names
                    .into_iter()
                    .map(|name| format!("extended attribute \"{}\"", name.escape_default())),
            );
        }
        Ok(uncarried)
    }
    fn accept_uncarried(&self) {
        self.streams.accept();
    }
    fn extended_metadata(
        &self,
        cancel: &Cancellation,
    ) -> Result<midnight_core::TransferExtendedMetadata, FsError> {
        checked(cancel, &self.entry.item.path)?;
        super::destination::extended::read(&self.file, &self.entry.item.path)
    }
    fn supports_read_retry(&self) -> bool {
        self.entry.item.kind == EntryKind::File
    }
    fn retry_read_from(&mut self, offset: u64, cancel: &Cancellation) -> Result<(), FsError> {
        self.revalidate(cancel)?;
        if !self.supports_read_retry()
            || self
                .entry
                .item
                .metadata
                .size
                .is_none_or(|size| offset > size)
        {
            return Err(invalid(
                &self.entry.item.path,
                "invalid source retry offset",
            ));
        }
        self.ensure_readable()?;
        self.read_file()
            .seek(SeekFrom::Start(offset))
            .map_err(|e| error(&self.entry.item.path, e))?;
        self.revalidate(cancel)
    }
    fn next_child(
        &mut self,
        cancel: &Cancellation,
    ) -> Result<Option<Box<dyn TransferSource>>, FsError> {
        self.next_name(cancel)?
            .map(|(name, native)| {
                self.open_listed(&name, native, cancel)
                    .map(|source| Box::new(source) as Box<dyn TransferSource>)
            })
            .transpose()
    }
    /// Reading this folder (its binding, its listing) and a cancellation fail the folder
    /// and end its enumeration; only opening a listed child is that child's failure.
    /// Unlike Linux, there is no folder whose names can be listed but not opened: a
    /// folder is held with list and traverse access, and each child's own access
    /// (an access-denied file, a file another program writes) decides its open.
    fn next_child_or_failure(
        &mut self,
        cancel: &Cancellation,
    ) -> Result<Option<midnight_core::TransferChild>, FsError> {
        checked(cancel, &self.entry.item.path)?;
        let Some((name, native)) = self.next_name(cancel)? else {
            return Ok(None);
        };
        Ok(Some(
            self.open_listed(&name, native, cancel)
                .map(|source| Box::new(source) as Box<dyn TransferSource>)
                .map_err(|error| midnight_core::TransferChildFailure { name, error }),
        ))
    }
    /// A child that is not opened is described from its directory record, which already
    /// carries its attributes, reparse tag, length and time: no file is opened to be
    /// listed. Every listed child is on this folder's volume: another volume's folder is
    /// a mount point, a directory link, and only ever opened (and refused) as a link is.
    fn next_listed_child(
        &mut self,
        open: &dyn Fn(EntryKind) -> bool,
        cancel: &Cancellation,
    ) -> Result<Option<midnight_core::ListedChild>, FsError> {
        use midnight_core::ListedChild;
        if self.access.projects_links() {
            // A projected directory link is described only by following it.
            return self
                .next_child(cancel)
                .map(|child| child.map(ListedChild::Source));
        }
        let Some(listed) = self.next_listed(cancel)? else {
            return Ok(None);
        };
        let kind = listed.native.kind();
        if open(kind) {
            return self
                .open_listed(&listed.name, listed.native, cancel)
                .map(|source| Some(ListedChild::Source(Box::new(source))));
        }
        Ok(Some(ListedChild::Entry(TransferEntry {
            identity: TransferIdentity {
                device: self.entry.identity.device,
                object: [0; 16],
            },
            item: MutationItem {
                path: self.entry.item.path.join(&listed.name),
                kind,
                metadata: EntryMetadata {
                    size: (!listed.native.directory()).then_some(listed.size),
                    modified: listed.modified,
                    native_attributes: Some(listed.native.attributes),
                    ..EntryMetadata::default()
                },
            },
        })))
    }
}
impl Source {
    fn read_file(&self) -> &File {
        self.readable.as_ref().unwrap_or(&self.file)
    }

    fn ensure_readable(&mut self) -> Result<(), FsError> {
        if !matches!(self.access, Access::Move(_)) || self.readable.is_some() {
            return Ok(());
        }
        if self.entry.item.kind == EntryKind::Directory {
            // Shares the original handle's DELETE access and, as every folder handle of a
            // transfer does, writing (see `held_sharing`).
            let held = native::open_relative(
                &self.parent,
                &self.name,
                FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | FILE_TRAVERSE | SYNCHRONIZE,
                held_sharing(EntryKind::Directory) | FILE_SHARE_DELETE,
                FILE_OPEN,
                FILE_DIRECTORY_FILE,
            )
            .map_err(|e| error(&self.entry.item.path, e))?;
            if identity(&held, &self.entry.item.path)? != self.entry.identity {
                return Err(invalid(
                    &self.entry.item.path,
                    "directory changed before listing upgrade",
                ));
            }
            self.readable = Some(held);
            return Ok(());
        }
        // Upgrade the retained object only when copying or enumerating a merge.
        // The original DELETE pin excludes writers/renamers; this read handle
        // permits that existing DELETE access without requesting it again. A cloud
        // placeholder or deduplicated file is read through its filter.
        let readable = crate::reparse::reopen_content(
            &self.file,
            self.native,
            FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
        )
        .map_err(|e| error(&self.entry.item.path, e))?;
        if identity(&readable, &self.entry.item.path)? != self.entry.identity {
            return Err(invalid(
                &self.entry.item.path,
                "source changed before read upgrade",
            ));
        }
        self.readable = Some(readable);
        Ok(())
    }

    /// The refusals of `next_move_child` and `next_move_child_with_links` for `links`.
    fn check_move_children(&self, links: CopyLinkPolicy) -> Result<(), FsError> {
        if links == CopyLinkPolicy::Reject {
            if !matches!(self.access, Access::Move(_)) {
                return Err(unsupported(
                    &self.entry.item.path,
                    "Copy sources have no Move authority",
                ));
            }
        } else if !matches!(self.access, Access::Move(_)) {
            return Err(unsupported(
                &self.entry.item.path,
                "recursive Move with directory links is unsupported",
            ));
        }
        Ok(())
    }

    /// The Move child `name` (`listed` as its folder's listing read it), under `links`.
    fn prepare_move_entry(
        &self,
        name: &OsStr,
        listed: Option<Native>,
        links: CopyLinkPolicy,
        cancel: &Cancellation,
    ) -> Result<midnight_core::PreparedTransferMoveEntry, FsError> {
        if links == CopyLinkPolicy::Reject {
            return self
                .prepare_ordinary_move_child(name, cancel)
                .map(midnight_core::PreparedTransferMoveEntry::Ordinary);
        }
        super::move_source::prepare_child_with_links(
            self.file.clone(),
            self.entry.item.path.clone(),
            name,
            listed,
            links,
            self.move_revisions,
            cancel,
        )
    }

    /// The Move child `name` with links rejected, as `next_move_child` returns it.
    fn prepare_ordinary_move_child(
        &self,
        name: &OsStr,
        cancel: &Cancellation,
    ) -> Result<midnight_core::PreparedTransferMove, FsError> {
        super::move_source::prepare_child(
            self.file.clone(),
            self.entry.item.path.clone(),
            name,
            self.move_revisions,
            cancel,
        )
    }

    fn next_name(&mut self, cancel: &Cancellation) -> Result<Option<(OsString, Native)>, FsError> {
        Ok(self
            .next_listed(cancel)?
            .map(|listed| (listed.name, listed.native)))
    }

    fn next_listed(&mut self, cancel: &Cancellation) -> Result<Option<Listed>, FsError> {
        if self.entry.item.kind != EntryKind::Directory {
            return Err(invalid(&self.entry.item.path, "source is not a directory"));
        }
        if self.empty_projection() {
            self.revalidate(cancel)?;
            return Ok(None);
        }
        loop {
            if let Some(next) = self.listing.names.pop_front() {
                return Ok(Some(next));
            }
            // The directory's path binding is revalidated once per native batch and once
            // at its end. Each child is opened relative to the retained handle and the
            // engine revalidates every child's own parent binding before using it.
            self.revalidate(cancel)?;
            if self.listing.cursor.ended() {
                return Ok(None);
            }
            self.fill_names()?;
        }
    }
}

/// Why FollowLinks keeps a link it could not follow, in words for the job details, or the
/// failure itself when it is no reason to keep the link: a cancellation, or the link or
/// its folder changing while it was opened.
fn unfollowed(failure: FsError) -> Result<Option<String>, FsError> {
    Ok(Some(match failure.kind {
        io::ErrorKind::NotFound => "its target does not exist".into(),
        // A folder link whose target, or a name on its way, is a file.
        io::ErrorKind::NotADirectory => "its target is not a folder".into(),
        io::ErrorKind::PermissionDenied => "its target cannot be read (permission denied)".into(),
        // What a target's qualification refuses: not where Windows follows a link to.
        io::ErrorKind::Unsupported => "its target is not an ordinary folder or file on a \
                                       local drive (a network share, a mounted volume or \
                                       another link on its way), which Windows does not \
                                       follow"
            .into(),
        _ => return Err(failure),
    }))
}

fn open_ordinary(
    parent: &File,
    name: &OsStr,
    path: &Path,
    kind: EntryKind,
    access: Access,
) -> Result<File, FsError> {
    let (options, directory_access) = match kind {
        EntryKind::Directory => (FILE_DIRECTORY_FILE, FILE_LIST_DIRECTORY | FILE_TRAVERSE),
        EntryKind::File => (FILE_NON_DIRECTORY_FILE, 0),
        _ => {
            return Err(unsupported(
                path,
                "copying links and special entries is not supported",
            ));
        }
    };
    let rights = FILE_READ_ATTRIBUTES
        | SYNCHRONIZE
        | match access {
            Access::Move(_) => DELETE | (directory_access & FILE_TRAVERSE),
            Access::Copy(_) => FILE_READ_DATA | directory_access,
            Access::Discover(_) => directory_access,
        };
    native::open_relative(parent, name, rights, held_sharing(kind), FILE_OPEN, options).map_err(
        |failure| match access {
            // Windows grants a Move's DELETE when the item's own permissions or its
            // folder's allow removing it. Without either the item stays (T-E06); the
            // question says so in words, as on Linux, not with the system's text.
            Access::Move(_)
                if failure.raw_os_error()
                    == Some(windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED as i32) =>
            {
                FsError::from_io(
                    "move",
                    path,
                    io::Error::new(io::ErrorKind::PermissionDenied, MOVE_DENIED),
                )
            }
            _ => error(path, failure),
        },
    )
}

/// A Move that may not take an item out of its folder (T-E06), in the words Linux uses.
const MOVE_DENIED: &str = "Permission denied: it cannot be moved out of its folder: the \
                           permissions of the item and of its folder do not allow removing \
                           it. It stays there; copy it instead.";

/// The sharing of a source handle that guards an entry while it is transferred. A file
/// denies write and delete sharing: its content and name cannot change while it is read
/// and verified. A folder denies only delete sharing, which keeps its name. Windows
/// refuses every rename into a folder (another job publishing a copied file, a program
/// saving by rename) while any handle on it denies write sharing, and that would not
/// freeze its listing anyway: creating and deleting entries is never refused by sharing.
/// Each child is checked against the listing and guarded by its own handle instead.
fn held_sharing(kind: EntryKind) -> u32 {
    if kind == EntryKind::Directory {
        FILE_SHARE_READ | FILE_SHARE_WRITE
    } else {
        FILE_SHARE_READ
    }
}

fn contains_identity(mut ancestor: Option<&Ancestor>, id: TransferIdentity) -> bool {
    while let Some(directory) = ancestor {
        if directory.identity == id {
            return true;
        }
        ancestor = directory.parent.ancestry.as_deref();
    }
    false
}

/// A redirector may identify the held source and its folder but omit an ID higher
/// up the path. The source can still prove its own binding and revision while the
/// scheduler conservatively treats its namespace as unknown.
fn source_scope(
    parent: &File,
    parent_path: &Path,
    name: &OsStr,
    entry: &TransferEntry,
    access: Access,
    cancel: &Cancellation,
) -> Result<Option<Arc<dyn midnight_core::TransferNamespacePin>>, FsError> {
    match super::namespace::source_pin(parent, parent_path, name, entry, cancel) {
        Ok(pin) => Ok(Some(pin)),
        Err(failure) if network::missing_id(&failure, access, parent, parent_path)? => Ok(None),
        Err(failure) => Err(failure),
    }
}

fn has_followed_link(ancestor: Option<&Ancestor>) -> bool {
    ancestor.is_some_and(|ancestor| ancestor.contains_link)
}

fn revalidate_parent<'a>(
    mut parent_path: &'a Path,
    mut parent_identity: TransferIdentity,
    mut ancestor: Option<&'a Ancestor>,
    path: &Path,
    cancel: &Cancellation,
) -> Result<(), FsError> {
    if has_followed_link(ancestor) {
        // These ordinary directory handles remain pinned with deny-delete sharing.
        // Revalidate redirecting links against their own held parents instead of resolving
        // a raw path through the redirects again.
        while let Some(directory) = ancestor {
            if let Some(link) = &directory.link {
                link.revalidate(cancel)?;
            }
            parent_path = &directory.parent.path;
            parent_identity = directory.parent.identity.ok_or_else(|| {
                invalid(
                    path,
                    "Copy source ancestry lacks a retained parent identity",
                )
            })?;
            ancestor = directory.parent.ancestry.as_deref();
        }
    }
    let visible = native::open_parent(parent_path).map_err(|e| error(path, e))?;
    if identity(&visible, path)? != parent_identity {
        return Err(invalid(path, "source parent changed"));
    }
    Ok(())
}

struct DiscoveryFrame {
    parent: Parent,
    listing: Listing,
}

impl DiscoveryFrame {
    fn open(source: &Source, cancel: &Cancellation) -> Result<Self, FsError> {
        source.revalidate(cancel)?;
        let mut parent = source.child_parent();
        // Start a new kernel enumeration. A duplicate of the Copy handle would share
        // its enumeration position and could skip entries when the actual Copy starts.
        // Discovery runs while other jobs may publish into the folders it lists.
        let share = held_sharing(EntryKind::Directory)
            | if matches!(source.access, Access::Move(_)) {
                FILE_SHARE_DELETE
            } else {
                0
            };
        let file = native::reopen(
            &parent.file,
            FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | FILE_TRAVERSE,
            share,
        )
        .map_err(|error| super::error(&parent.path, error))?;
        parent.file = Arc::new(file);
        Ok(Self {
            parent,
            listing: Listing::for_source(source.network.is_some()),
        })
    }
}

impl Source {
    fn discover_projection(
        &self,
        cancel: &Cancellation,
        visit: &mut dyn FnMut(&MutationItem),
    ) -> Result<(), FsError> {
        visit(&self.entry.item);
        if self.entry.item.kind != EntryKind::Directory || self.empty_projection() {
            return Ok(());
        }
        let mut stack = vec![DiscoveryFrame::open(self, cancel)?];
        while let Some(frame) = stack.last_mut() {
            checked(cancel, &frame.parent.path)?;
            if let Some(Listed { name, native, .. }) = frame.listing.names.pop_front() {
                let child = Self::open_with_access(
                    frame.parent.clone(),
                    &name,
                    Some(native),
                    Access::Discover(self.access.links()),
                    cancel,
                )?;
                visit(&child.entry.item);
                if child.entry.item.kind == EntryKind::Directory && !child.empty_projection() {
                    if stack.len() >= 128 {
                        return Err(unsupported(
                            &child.entry.item.path,
                            "Discovery exceeds the 128-directory depth budget",
                        ));
                    }
                    stack.push(DiscoveryFrame::open(&child, cancel)?);
                }
            } else if frame.listing.cursor.ended() {
                stack.pop();
            } else {
                let path = &frame.parent.path;
                let id = frame.parent.identity.ok_or_else(|| {
                    invalid(path, "Copy discovery lacks a retained directory identity")
                })?;
                if frame.parent.network.is_some() {
                    network::revalidate_parent(path, id)?;
                } else {
                    revalidate_parent(path, id, frame.parent.ancestry.as_deref(), path, cancel)?;
                }
                frame.listing.fill(&frame.parent.file, path)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "transfer_source_child_tests.rs"]
mod child_tests;
#[cfg(test)]
#[path = "transfer_source_sharing_tests.rs"]
mod sharing_tests;
#[cfg(test)]
#[path = "transfer_source_volume_tests.rs"]
mod volume_tests;
