//! The share of the process-wide disk gate, the Disk I/O concurrency of Options ›
//! General (`midnight_work_budget::shared_io`), taken by Find and by the directory
//! comparison's walk and content reads. As for folder sizes, work whose folders are all
//! on a confirmed local SSD reads beside other disk work, up to the limit at once
//! (`Shared`); on rotational, network and unknown storage and on local disks of unknown
//! media type each read runs alone (`Exclusive`). In Find a content reader holds a slot
//! while it reads one file, a lister while it reads one batch of a folder, and the walk
//! while it reads one child, one file or hashes one duplicate candidate itself. Nobody
//! holds a slot while waiting for another thread of the same work, so it never waits for
//! itself.
use midnight_core::{Cancellation, FindService, StorageKind};
use midnight_work_budget::{Admission, Gate, Permit, storage_admission};
use std::{num::NonZero, path::PathBuf, sync::Arc, thread};

/// Threads of one kind (content readers, folder listers) a search starts without a
/// share of the gate: providers whose objects are not native disk objects.
const UNGATED_STREAMS: usize = 8;

fn processors() -> usize {
    thread::available_parallelism().map_or(1, NonZero::get)
}

#[derive(Clone)]
pub(crate) struct DiskIo {
    gate: Arc<Gate>,
    admission: Admission,
}

impl DiskIo {
    /// The share of work over `roots`: None when `service` does not read native disk
    /// objects.
    pub(crate) fn for_roots(service: &dyn FindService, roots: &[PathBuf]) -> Option<Self> {
        let mut ssd = !roots.is_empty();
        for root in roots {
            ssd &= service.storage(root)? == StorageKind::LocalSsd;
        }
        Some(Self {
            gate: midnight_work_budget::shared_io(),
            admission: storage_admission(ssd),
        })
    }

    /// Waits for a slot; None when `cancel` ended the wait.
    pub(crate) fn admit(&self, cancel: &Cancellation) -> Option<Permit> {
        self.gate.acquire(self.admission, || cancel.is_cancelled())
    }

    /// How many reads can run at once: one where each runs alone, else the limit when
    /// the search starts (a later change applies to the next search, as for folder sizes).
    fn streams(&self) -> usize {
        match self.admission {
            Admission::Exclusive => 1,
            Admission::Shared => usize::from(self.gate.effective_limit()),
        }
    }
}

/// How many threads of one kind a search starts: none on a machine with one processor,
/// where the walk does everything itself; else as many as reads can run at once, at most
/// one per processor.
pub(crate) fn threads(io: Option<&DiskIo>) -> usize {
    if processors() < 2 {
        0
    } else {
        readers(io, UNGATED_STREAMS)
    }
}

/// How many reader threads work that always reads on its own threads starts: as many
/// as reads can run at once, at most one per processor and at least one; `ungated`
/// without a share of the gate.
pub(crate) fn readers(io: Option<&DiskIo>, ungated: usize) -> usize {
    io.map_or(ungated, |io| io.streams().min(processors()))
        .max(1)
}

/// Runs `read` holding a slot when the search has a share of the gate; None when
/// `cancel` ended the wait for it.
pub(crate) fn with_slot<T>(
    io: Option<&DiskIo>,
    cancel: &Cancellation,
    read: impl FnOnce() -> T,
) -> Option<T> {
    let _permit = match io {
        Some(io) => Some(io.admit(cancel)?),
        None => None,
    };
    Some(read())
}
