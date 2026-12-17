use super::Observation;
use crate::tree_roots::ReadyRoot;
use midnight_core::{
    ArchiveMount, ArchiveNode, ArchiveSizeSnapshot, EntryId, EntryKind, FolderSize,
    SelectedFolderSizes, SizeColumnSamples, VirtualEntryId,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Weak},
};

pub(super) struct Cache {
    pub mount: Weak<dyn ArchiveMount>,
    pub id: u64,
    /// Every folder size the scans met (read here; changed through `insert`/`clear`).
    pub values: Sizes,
    /// Of every size set since the cache was cleared: the column only grows wider.
    samples: SizeColumnSamples,
}

/// Every folder size the scans met, kept once: the base layer that the snapshots
/// published since it was built share, and the sizes set since then.
#[derive(Default)]
pub(super) struct Sizes {
    published: Arc<HashMap<VirtualEntryId, FolderSize>>,
    changed: HashMap<VirtualEntryId, FolderSize>,
}

impl Sizes {
    pub fn get(&self, id: &VirtualEntryId) -> Option<&FolderSize> {
        self.changed.get(id).or_else(|| self.published.get(id))
    }
    pub fn insert(&mut self, id: VirtualEntryId, size: FolderSize) {
        self.changed.insert(id, size);
    }
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.published.is_empty() && self.changed.is_empty()
    }
    #[cfg(test)]
    fn len(&self) -> usize {
        let new = self.changed.keys();
        self.published.len() + new.filter(|id| !self.published.contains_key(id)).count()
    }
    fn clear(&mut self) {
        self.published = Arc::default();
        self.changed.clear();
    }
    /// Fold the changed sizes into the base once they outgrow their bound. The base is
    /// copied only while a published snapshot still shares it.
    fn rebuild_if_due(&mut self) {
        if self.changed.len() > MIN_CHANGES_BEFORE_REBUILD.max(self.published.len() / 8) {
            Arc::make_mut(&mut self.published).extend(self.changed.drain());
        }
    }
}

/// Changed sizes kept beside the published base before it is rebuilt: at least this
/// many, and up to an eighth of the base, so a publication copies at most that many
/// sizes and a rebuild (a copy of every size) comes only after as many changes.
const MIN_CHANGES_BEFORE_REBUILD: usize = 4096;

impl Cache {
    fn new(mount: &Arc<dyn ArchiveMount>) -> Self {
        Self {
            mount: Arc::downgrade(mount),
            id: mount.id(),
            values: Sizes::default(),
            samples: SizeColumnSamples::default(),
        }
    }
    pub fn insert(&mut self, id: VirtualEntryId, size: FolderSize) {
        self.samples.observe(size.bytes);
        self.values.insert(id, size);
    }
    pub fn clear(&mut self) {
        self.values.clear();
        self.samples = SizeColumnSamples::default();
    }
    /// A snapshot of every size: the shared base and the sizes changed since it, the
    /// base rebuilt first once those changes outgrow their bound.
    pub fn snapshot(&mut self, version: u64) -> ArchiveSizeSnapshot {
        self.values.rebuild_if_due();
        ArchiveSizeSnapshot::layered(
            self.id,
            version,
            self.values.published.clone(),
            self.values.changed.clone(),
            self.samples.clone(),
        )
    }
}
#[derive(Default)]
pub(super) struct Store {
    caches: Vec<Cache>,
}
impl Store {
    pub fn get(&mut self, mount: &Arc<dyn ArchiveMount>, pinned: Option<u64>) -> &mut Cache {
        if let Some(index) = self.caches.iter().position(|cache| cache.id == mount.id()) {
            let cache = &mut self.caches[index];
            if !cache
                .mount
                .upgrade()
                .is_some_and(|old| Arc::ptr_eq(&old, mount))
            {
                cache.clear();
                cache.mount = Arc::downgrade(mount);
            }
            return cache;
        }
        if self.caches.len() == 2 {
            let index = self
                .caches
                .iter()
                .position(|cache| Some(cache.id) != pinned)
                .unwrap_or(0);
            self.caches.remove(index);
        }
        self.caches.push(Cache::new(mount));
        let index = self.caches.len() - 1;
        &mut self.caches[index]
    }
}

pub(super) fn targets(
    ready: &ReadyRoot,
    selected: Option<&HashSet<EntryId>>,
) -> Result<Vec<ArchiveNode>, &'static str> {
    let location = ready.archive().ok_or("Archive source is unavailable.")?;
    let mount = location
        .mount
        .as_ref()
        .ok_or("Archive source is unavailable.")?;
    let snapshot = ready.snapshot();
    // A listing of any size: its identities are checked one by one below.
    if mount.id() == 0
        || location.directory == 0
        || snapshot.index.by_id.len() != snapshot.entries.len()
    {
        return Err("Archive listing has invalid size-scan identities.");
    }
    if selected.is_some_and(|ids| ids.iter().any(|id| !snapshot.index.by_id.contains_key(id))) {
        return Err("Archive size request is outside its captured flat listing.");
    }
    let mut seen: HashSet<_> = location.trail.iter().map(|(id, _)| *id).collect();
    if location.trail.len() > 257
        || location.trail.first().map(|(id, _)| *id) != Some(1)
        || location.trail.last().map(|(id, _)| *id) != Some(location.directory)
        || seen.len() != location.trail.len()
    {
        return Err("Archive listing has invalid ancestor identities.");
    }
    let mut result = Vec::new();
    for (index, entry) in snapshot.entries.iter().enumerate() {
        let node = entry
            .virtual_node
            .as_deref()
            .ok_or("Native row in an archive listing.")?;
        if !entry.path.as_os_str().is_empty()
            || node.id.mount != mount.id()
            || node.id.entry <= 1
            || node.parent != location.directory
            || entry.id.0 != node.id.entry
            || entry.kind != node.kind
            || entry.metadata.size != node.size
            || !seen.insert(node.id.entry)
            || snapshot.index.by_id.get(&entry.id) != Some(&index)
        {
            return Err("Archive listing has invalid size-scan identities.");
        }
        if entry.kind == EntryKind::Directory && selected.is_none_or(|ids| ids.contains(&entry.id))
        {
            result.push(node.clone());
        }
    }
    Ok(result)
}

pub(super) fn summary(observation: &Observation, cache: &Cache) -> SelectedFolderSizes {
    let mut result = SelectedFolderSizes {
        complete_bytes: Some(0),
        partial_bytes: Some(0),
        ..SelectedFolderSizes::default()
    };
    let (mut complete, mut partial) = (0u128, 0u128);
    let Some(ready) = observation.ready.upgrade() else {
        return result;
    };
    for entry in ready.snapshot().entries.iter() {
        if !observation.selected.contains(&entry.id)
            || !matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink)
        {
            continue;
        }
        result.folders += 1;
        let Some(node) = &entry.virtual_node else {
            continue;
        };
        let Some(size) = cache
            .values
            .get(&node.id)
            .filter(|_| entry.kind == EntryKind::Directory)
        else {
            continue;
        };
        if size.finished && size.errors == 0 {
            result.complete += 1;
            complete += u128::from(size.bytes);
        } else {
            result.partial += 1;
            partial += u128::from(size.bytes);
        }
    }
    result.complete_bytes = u64::try_from(complete).ok();
    result.partial_bytes = u64::try_from(partial).ok();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use midnight_core::{Cancellation, FsError};

    #[derive(Debug)]
    struct Mount;
    impl ArchiveMount for Mount {
        fn id(&self) -> u64 {
            9
        }
        fn list(&self, _: u64, _: &Cancellation) -> Result<Vec<ArchiveNode>, FsError> {
            Ok(Vec::new())
        }
        fn read(&self, _: u64, _: u64, _: u32, _: &Cancellation) -> Result<Vec<u8>, FsError> {
            Ok(Vec::new())
        }
        fn validate(&self) -> Result<(), FsError> {
            Ok(())
        }
    }

    fn id(entry: u64) -> VirtualEntryId {
        VirtualEntryId { mount: 9, entry }
    }

    fn size(bytes: u64) -> FolderSize {
        FolderSize {
            bytes,
            ..FolderSize::default()
        }
    }

    /// A publication copies only the sizes changed since the shared base; the base is
    /// rebuilt once they outgrow their bound, and a published snapshot never changes.
    #[test]
    fn snapshots_share_their_base_and_copy_only_the_changes() {
        let mount: Arc<dyn ArchiveMount> = Arc::new(Mount);
        let mut cache = Cache::new(&mount);
        cache.insert(id(2), size(10));
        let first = cache.snapshot(1);
        assert_eq!(first.get(id(2)).map(|size| size.bytes), Some(10));
        assert_eq!(
            cache.values.changed.len(),
            1,
            "a small change set is not rebuilt"
        );
        cache.insert(id(2), size(30));
        cache.insert(id(3), size(5));
        let second = cache.snapshot(2);
        assert_eq!(
            first.get(id(2)).map(|size| size.bytes),
            Some(10),
            "unchanged"
        );
        assert_eq!(second.get(id(2)).map(|size| size.bytes), Some(30));
        assert_eq!((second.len(), first.len()), (2, 1));
        // More changes than the bound: the base is rebuilt and holds every size.
        for entry in 10..(10 + MIN_CHANGES_BEFORE_REBUILD as u64) {
            cache.insert(id(entry), size(entry));
        }
        let third = cache.snapshot(3);
        assert!(cache.values.changed.is_empty());
        assert_eq!(cache.values.published.len(), cache.values.len());
        assert_eq!(cache.values.get(&id(2)).map(|size| size.bytes), Some(30));
        assert_eq!(third.len(), cache.values.len());
        assert_eq!(third.get(id(2)).map(|size| size.bytes), Some(30));
        assert_eq!(
            second.get(id(10)),
            None,
            "earlier snapshots stay as they were"
        );
        let samples: Vec<_> = third.column_samples.values().collect();
        // The column samples keep each unit's largest size, here of every size set.
        let largest = 10 + MIN_CHANGES_BEFORE_REBUILD as u64 - 1;
        assert!(samples.contains(&largest), "{samples:?}");
        cache.clear();
        assert!(cache.snapshot(4).is_empty());
    }

    /// Every size is kept once: a lookup finds a changed size before the base, and a
    /// rebuild folds the changes into the base, copying it only while a snapshot shares
    /// it (regression: a full map was kept beside the published copy of it).
    #[test]
    fn sizes_are_kept_once_and_the_base_is_copied_only_while_shared() {
        let mount: Arc<dyn ArchiveMount> = Arc::new(Mount);
        let mut cache = Cache::new(&mount);
        let rebuild = MIN_CHANGES_BEFORE_REBUILD as u64 + 1;
        for entry in 0..rebuild {
            cache.insert(id(entry), size(entry));
        }
        drop(cache.snapshot(1));
        assert!(cache.values.changed.is_empty());
        let base = Arc::as_ptr(&cache.values.published);
        cache.insert(id(0), size(99));
        assert_eq!(cache.values.get(&id(0)).map(|size| size.bytes), Some(99));
        assert_eq!(cache.values.get(&id(1)).map(|size| size.bytes), Some(1));
        for entry in rebuild..2 * rebuild {
            cache.insert(id(entry), size(entry));
        }
        drop(cache.snapshot(2));
        assert_eq!(
            Arc::as_ptr(&cache.values.published),
            base,
            "an unshared base is extended in place"
        );
        let shared = cache.snapshot(3);
        for entry in 2 * rebuild..3 * rebuild {
            cache.insert(id(entry), size(entry));
        }
        let rebuilt = cache.snapshot(4);
        assert_eq!(
            shared.len(),
            2 * rebuild as usize,
            "a published snapshot never changes"
        );
        assert_eq!(rebuilt.len(), 3 * rebuild as usize);
        assert_eq!(rebuilt.get(id(0)).map(|size| size.bytes), Some(99));
    }
}
