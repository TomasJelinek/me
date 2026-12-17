//! Cancelling a copy never terminates the archive session other owners share.
use super::*;
use crate::archive_shared::testing::SharedMount;

fn member(id: u64, parent: u64, kind: EntryKind, size: Option<u64>) -> ArchiveNode {
    ArchiveNode {
        id: VirtualEntryId {
            mount: 61,
            entry: id,
        },
        parent,
        raw_name: Arc::from(format!("member-{id}").as_bytes()),
        display_name: format!("member-{id}"),
        kind,
        size,
        modified: None,
        readable: kind == EntryKind::File,
        unix_mode: None,
        windows_attributes: None,
        access: Default::default(),
    }
}

fn shared() -> Arc<SharedMount> {
    let mount = SharedMount::new(61);
    mount.insert(2, vec![member(3, 2, EntryKind::File, Some(7))]);
    mount.insert_content(3, b"payload");
    Arc::new(mount)
}

/// Run `step` on a worker while the copy is cancelled during its provider call.
fn cancel_during<T: Send>(mount: &SharedMount, step: impl FnOnce(&Cancellation) -> T + Send) -> T {
    let cancel = Cancellation::default();
    let held = mount.hold_next();
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| step(&cancel));
        held.wait_entered();
        cancel.cancel();
        held.release();
        worker.join().unwrap()
    })
}

#[test]
fn cancelled_member_read_is_discarded_without_terminating_the_shared_mount() {
    let mount = shared();
    let mut source = Source::new(
        MountReference::new(mount.clone()),
        member(3, 2, EntryKind::File, Some(7)),
        Path::new(""),
        0,
        traversal(),
    )
    .unwrap();
    let result = cancel_during(&mount, |cancel| {
        source.read_chunk(&mut [0; 7], cancel).map(|_| ())
    });
    assert!(matches!(result, Err(error) if error.kind == io::ErrorKind::Interrupted));
    assert!(
        !mount.terminated(),
        "copy cancellation reached the shared archive exchange"
    );
    let mut buffer = [0; 7];
    assert_eq!(
        source
            .read_chunk(&mut buffer, &Cancellation::default())
            .unwrap(),
        7
    );
    assert_eq!(&buffer, b"payload");
}

#[test]
fn cancelled_directory_listing_is_discarded_and_the_source_lists_again() {
    let mount = shared();
    let mut source = Source::new(
        MountReference::new(mount.clone()),
        member(2, 1, EntryKind::Directory, None),
        Path::new(""),
        0,
        traversal(),
    )
    .unwrap();
    let result = cancel_during(&mount, |cancel| source.next_child(cancel).map(|_| ()));
    assert!(matches!(result, Err(error) if error.kind == io::ErrorKind::Interrupted));
    let child = source.next_child(&Cancellation::default()).unwrap();
    assert_eq!(child.unwrap().virtual_identity().unwrap().entry, 3);
}

#[test]
fn large_copy_reads_one_verified_lease_and_rechecks_the_archive_at_its_boundaries() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[derive(Debug)]
    struct Verified;
    impl ArchiveContent for Verified {
        fn length(&self) -> u64 {
            7
        }
        fn read_at(&self, offset: u64, length: u32) -> Result<Vec<u8>, FsError> {
            let from = (offset as usize).min(7);
            let to = (from + length as usize).min(7);
            Ok(b"payload"[from..to].to_vec())
        }
    }

    #[derive(Debug, Default)]
    struct LeaseMount {
        stages: AtomicUsize,
        changed: AtomicBool,
    }
    impl ArchiveMount for LeaseMount {
        fn id(&self) -> u64 {
            61
        }
        fn list(&self, _: u64, _: &Cancellation) -> Result<Vec<ArchiveNode>, FsError> {
            unreachable!("the member was already listed")
        }
        fn read(&self, _: u64, _: u64, _: u32, _: &Cancellation) -> Result<Vec<u8>, FsError> {
            panic!("a second worker exchange was requested for staged content");
        }
        fn validate(&self) -> Result<(), FsError> {
            if self.changed.load(Ordering::Relaxed) {
                return Err(failure("Archive changed"));
            }
            Ok(())
        }
        fn supports_member_staging(&self) -> bool {
            true
        }
        fn stage_member(
            &self,
            _: u64,
            _: &dyn Fn() -> bool,
            _: &dyn Fn(u64),
        ) -> Result<Arc<dyn ArchiveContent>, FsError> {
            self.validate()?;
            self.stages.fetch_add(1, Ordering::Relaxed);
            Ok(Arc::new(Verified))
        }
        fn release_on_worker(self: Arc<Self>) -> Result<(), FsError> {
            Ok(())
        }
    }

    let mount = Arc::new(LeaseMount::default());
    let mut source = Source::new(
        MountReference::new(mount.clone()),
        member(3, 2, EntryKind::File, Some(7)),
        Path::new(""),
        0,
        traversal(),
    )
    .unwrap();
    let cancel = Cancellation::default();
    let mut buffer = [0; 4];
    assert_eq!(source.read_chunk(&mut buffer, &cancel).unwrap(), 4);
    assert_eq!(&buffer, b"payl");
    assert_eq!(source.read_chunk(&mut buffer, &cancel).unwrap(), 3);
    assert_eq!(&buffer[..3], b"oad");
    assert_eq!(source.read_chunk(&mut buffer, &cancel).unwrap(), 0);
    assert_eq!(mount.stages.load(Ordering::Relaxed), 1);
    mount.changed.store(true, Ordering::Relaxed);
    assert_eq!(
        source.revalidate(&cancel).unwrap_err().kind,
        io::ErrorKind::InvalidData
    );
}
