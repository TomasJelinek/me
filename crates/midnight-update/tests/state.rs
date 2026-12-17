//! The check state file: saves that overlap never leave a torn or mixed file.
use midnight_update::state::{CheckState, StateStore};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Saves from several threads at once (as from two running copies) each replace the
/// whole file: a reader always finds one complete save, the last save wins whole, and no
/// partial file is left behind.
#[test]
fn overlapping_saves_never_tear_the_state_file() {
    const WRITERS: usize = 4;
    let folder = tempfile::tempdir().unwrap();
    let store = StateStore::new(folder.path());
    let state = |writer: u32, round: u32| CheckState {
        last_check: u64::from(round),
        retry_after: u64::from(writer),
        failures: writer,
        // Lengths differ by writer, so an interleaved or truncated write cannot parse as
        // one writer's whole save.
        skipped: Some("9".repeat(1 + writer as usize * 15_000)),
    };
    let whole = |found: &CheckState| *found == state(found.failures, found.last_check as u32);
    store.save(&state(0, 0));
    let finished = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for writer in 0..WRITERS as u32 {
            let (store, finished) = (store.clone(), &finished);
            scope.spawn(move || {
                for round in 0..100 {
                    store.save(&state(writer, round));
                }
                finished.fetch_add(1, Ordering::Release);
            });
        }
        // The reader reads for as long as any writer saves.
        while finished.load(Ordering::Acquire) < WRITERS {
            let found = store.load();
            assert!(whole(&found), "a torn save was read: {:?}", found.failures);
        }
    });
    assert!(whole(&store.load()));
    let names: Vec<_> = std::fs::read_dir(folder.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["update-state.json"]);
}

/// A save writes only a file of its own: a partial file of another save in progress (here
/// at the name a single shared temporary name would have) is neither truncated nor taken.
#[test]
fn a_save_never_writes_into_another_saves_partial_file() {
    let folder = tempfile::tempdir().unwrap();
    let store = StateStore::new(folder.path());
    let other = folder.path().join("update-state.tmp");
    std::fs::write(&other, b"another save in progress").unwrap();
    let state = CheckState {
        last_check: 7,
        ..CheckState::default()
    };
    store.save(&state);
    assert_eq!(store.load(), state);
    assert_eq!(std::fs::read(&other).unwrap(), b"another save in progress");
}
