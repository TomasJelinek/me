use super::*;
use crate::{IdentityVerdict, binary::BinaryComparison, identity::IdentityTurn};
use midnight_plugin_host::ContentSource;
use midnight_work_budget::Admission;
use std::sync::{OnceLock, atomic::AtomicUsize};

/// A file whose content and native revision a test replaces after capture, as a rewrite or
/// a metadata-only update (an alternate data stream added by endpoint protection) would.
#[derive(Debug, Default)]
struct File {
    /// Content and revision.
    state: Mutex<(Vec<u8>, Vec<u8>)>,
    reads: AtomicUsize,
    /// Reads fail, as on a share that went away, without a revision change.
    unreachable: AtomicBool,
    /// Count reads made without an exclusive hold on the process-wide I/O gate.
    watch: AtomicBool,
    unadmitted: AtomicUsize,
}

impl File {
    fn new(content: &[u8], revision: Vec<u8>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new((content.to_vec(), revision)),
            ..Self::default()
        })
    }

    fn set(&self, content: &[u8], revision: Vec<u8>) {
        *self.state.lock().unwrap() = (content.to_vec(), revision);
    }

    fn reads(&self) -> usize {
        self.reads.load(Ordering::Acquire)
    }

    fn capture(self: &Arc<Self>) -> Result<CapturedFile, String> {
        CapturedFile::from_source(self.clone()).map_err(|error| error.to_string())
    }
}

impl ContentSource for File {
    fn length(&self) -> u64 {
        self.state.lock().unwrap().0.len() as u64
    }
    fn display_name(&self) -> String {
        "drift.bin".into()
    }
    fn version(&self) -> Vec<u8> {
        self.state.lock().unwrap().1.clone()
    }
    fn validate(&self) -> Result<(), Error> {
        Ok(())
    }
    fn read_at(&self, offset: u64, length: u32) -> Result<Vec<u8>, Error> {
        self.reads.fetch_add(1, Ordering::AcqRel);
        if self.unreachable.load(Ordering::Acquire) {
            return Err(Error("The network name is no longer available.".into()));
        }
        // The reads under test hold the gate exclusively: no exclusive admission is free.
        if self.watch.load(Ordering::Acquire)
            && midnight_work_budget::shared_io()
                .try_acquire(Admission::Exclusive)
                .is_some()
        {
            self.unadmitted.fetch_add(1, Ordering::AcqRel);
        }
        let content = &self.state.lock().unwrap().0;
        let start = (offset as usize).min(content.len());
        let end = start.saturating_add(length as usize).min(content.len());
        Ok(content[start..end].to_vec())
    }
}

/// A Windows revision as the native filesystem plugin writes it: volume, file ID, length,
/// LastWriteTime and ChangeTime.
fn windows(volume: u64, id: u8, length: u64, write: i64, change: i64) -> Vec<u8> {
    windows_with(b"native.windows.read.v1", volume, id, length, write, change)
}

fn windows_with(
    prefix: &[u8],
    volume: u64,
    id: u8,
    length: u64,
    write: i64,
    change: i64,
) -> Vec<u8> {
    [
        prefix,
        &volume.to_le_bytes(),
        &[id; 16],
        &length.to_le_bytes(),
        &write.to_le_bytes(),
        &change.to_le_bytes(),
    ]
    .concat()
}

/// A Linux revision: device, inode, length, mtime and ctime (seconds, nanoseconds).
fn linux(prefix: &[u8], device: u64, inode: u64, length: u64, times: [i64; 4]) -> Vec<u8> {
    let mut bytes = [
        prefix,
        &device.to_le_bytes(),
        &inode.to_le_bytes(),
        &length.to_le_bytes(),
    ]
    .concat();
    for time in times {
        bytes.extend(time.to_le_bytes());
    }
    bytes
}

#[test]
fn only_a_moved_change_time_qualifies_in_each_native_layout() {
    for prefix in [b"native.windows.read.v1".as_slice(), b"windows-file-v1"] {
        let captured = windows_with(prefix, 7, 1, 10, 100, 200);
        assert!(change_time_only(
            &captured,
            &windows_with(prefix, 7, 1, 10, 100, 201)
        ));
        for current in [
            windows_with(prefix, 7, 1, 10, 100, 200),
            windows_with(prefix, 8, 1, 10, 100, 201),
            windows_with(prefix, 7, 2, 10, 100, 201),
            windows_with(prefix, 7, 1, 11, 100, 201),
            windows_with(prefix, 7, 1, 10, 101, 201),
            windows_with(prefix, 7, 1, 10, 101, 200),
        ] {
            assert!(!change_time_only(&captured, &current), "{current:?}");
        }
    }
    for prefix in [b"native.linux.read.v1".as_slice(), b"linux-file-v1"] {
        let captured = linux(prefix, 3, 4, 10, [100, 5, 200, 6]);
        for current in [
            linux(prefix, 3, 4, 10, [100, 5, 201, 6]),
            linux(prefix, 3, 4, 10, [100, 5, 200, 7]),
        ] {
            assert!(change_time_only(&captured, &current), "{current:?}");
        }
        for current in [
            linux(prefix, 3, 4, 10, [100, 5, 200, 6]),
            linux(prefix, 9, 4, 10, [100, 5, 201, 6]),
            linux(prefix, 3, 9, 10, [100, 5, 201, 6]),
            linux(prefix, 3, 4, 11, [100, 5, 201, 6]),
            linux(prefix, 3, 4, 10, [101, 5, 201, 6]),
            linux(prefix, 3, 4, 10, [100, 9, 201, 6]),
        ] {
            assert!(!change_time_only(&captured, &current), "{current:?}");
        }
    }
    // An unknown format, another capture prefix and a malformed payload never qualify.
    assert!(!change_time_only(
        &windows_with(b"native.windows.read.v2", 7, 1, 10, 100, 200),
        &windows_with(b"native.windows.read.v2", 7, 1, 10, 100, 201)
    ));
    let captured = windows(7, 1, 10, 100, 200);
    let mut truncated = windows(7, 1, 10, 100, 201);
    truncated.pop();
    let mut extended = windows(7, 1, 10, 100, 201);
    extended.push(0);
    for current in [
        windows_with(b"windows-file-v1", 7, 1, 10, 100, 201),
        windows_with(b"native.macos.read.v1", 7, 1, 10, 100, 201),
        truncated,
        extended,
    ] {
        assert!(!change_time_only(&captured, &current), "{current:?}");
    }
    assert!(!change_time_only(&[1], &[2]));
}

/// A comparison source over a test file, counting its re-captures.
struct Side {
    file: Arc<File>,
    source: ComparedSource,
    recaptures: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    /// Whether each re-capture found the source's lock free.
    unlocked: Arc<Mutex<Vec<bool>>>,
}

impl Side {
    fn new(content: &[u8]) -> Self {
        let file = File::new(content, windows(7, 1, content.len() as u64, 100, 200));
        let recaptures = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let unlocked = Arc::new(Mutex::new(Vec::new()));
        let shared = Arc::new(OnceLock::<ComparedSource>::new());
        let recapture: Recapture = {
            let (file, recaptures) = (Arc::clone(&file), Arc::clone(&recaptures));
            let (unlocked, shared) = (Arc::clone(&unlocked), Arc::clone(&shared));
            Arc::new(move || {
                recaptures.fetch_add(1, Ordering::AcqRel);
                if let Some(source) = shared.get() {
                    unlocked
                        .lock()
                        .unwrap()
                        .push(source.0.state.try_lock().is_ok());
                }
                file.capture()
            })
        };
        let source = ComparedSource::new(
            file.capture().unwrap(),
            Some(recapture),
            Arc::clone(&cancel),
            false,
        );
        let _ = shared.set(source.clone());
        Self {
            file,
            source,
            recaptures,
            cancel,
            unlocked,
        }
    }

    /// The content's length with only the change time moved by `step`.
    fn drift(&self, content: &[u8], step: i64) {
        self.file.set(
            content,
            windows(7, 1, content.len() as u64, 100, 200 + step),
        );
    }

    fn recaptures(&self) -> usize {
        self.recaptures.load(Ordering::Acquire)
    }

    /// Revalidate, recovering at once as the text read does.
    fn revalidate(&self) -> Result<(), Error> {
        self.source.with_recovery(false, ComparedSource::revalidate)
    }

    fn read_at(&self, offset: u64, length: u32) -> Result<Vec<u8>, Error> {
        self.source
            .with_recovery(false, |source| source.read_at(offset, length))
    }

    /// One worker turn of the recovery; other tests may hold the shared I/O gate for a
    /// moment, and a blocked turn waits.
    fn turn(&self) -> Result<Recovery, Error> {
        loop {
            match self.source.recover_turn() {
                Ok(Recovery::Blocked) => std::thread::sleep(std::time::Duration::from_millis(1)),
                other => return other,
            }
        }
    }

    fn witnessing(&self) -> bool {
        self.source.0.witnessing.load(Ordering::Relaxed)
    }
}

#[test]
fn a_drift_whose_witnessed_bytes_are_unchanged_adopts_the_fresh_capture() {
    let side = Side::new(b"0123456789");
    let original = side.source.stable_version();
    assert_eq!(side.source.read_at(2, 4).unwrap(), b"2345");
    side.drift(b"0123456789", 1);
    // The read fails on the captured revision and leaves a recovery pending: a reader
    // holding an I/O admission returns at once, without opening the file again.
    assert!(matches!(
        side.source.read_at(6, 4),
        Err(Failure::Recovering)
    ));
    assert!(side.source.recovering());
    assert_eq!(side.recaptures(), 0);
    // Reads wait for the recovery without reading the drifted capture.
    let before = side.file.reads();
    assert!(matches!(
        side.source.read_at(0, 4),
        Err(Failure::Recovering)
    ));
    assert_eq!(side.file.reads(), before);
    // The recovery opens the file again outside the source's lock, reads the witnessed
    // range again, and the read is repeated on the fresh capture.
    assert_eq!(side.read_at(6, 4).unwrap(), b"6789");
    assert_eq!(side.recaptures(), 1);
    assert_eq!(*side.unlocked.lock().unwrap(), [true]);
    assert!(
        side.file.reads() >= before + 2,
        "the witnessed range was read again"
    );
    assert_eq!(side.source.current_version(), windows(7, 1, 10, 100, 201));
    // What the comparison keys on stays the first capture's.
    assert_eq!(side.source.stable_version(), original);
    assert_eq!(side.source.length(), 10);
    // The adopted capture validates without another re-capture.
    side.source.revalidate().unwrap();
    assert_eq!(side.recaptures(), 1);
}

#[test]
fn a_read_error_of_a_capture_that_still_validates_is_reported_without_a_recapture() {
    // A share that went away: the read fails, the revision did not move.
    let side = Side::new(b"0123456789");
    side.source.read_at(0, 4).unwrap();
    side.file.unreachable.store(true, Ordering::Release);
    let error = side.read_at(4, 4).unwrap_err();
    assert_eq!(error.0, "The network name is no longer available.");
    assert_eq!(side.recaptures(), 0, "the path is not opened again");
    assert!(!side.source.recovering());
    assert_eq!(side.source.current_version(), windows(7, 1, 10, 100, 200));
}

#[test]
fn a_drift_with_different_bytes_in_a_witnessed_range_is_a_change() {
    // The rewrite keeps the length and write time: only the content reveals it.
    let side = Side::new(b"0123456789");
    side.source.read_at(0, 10).unwrap();
    side.drift(b"01234X6789", 1);
    let error = side.revalidate().unwrap_err();
    assert!(error.0.contains("changed"), "{error}");
    assert!(!side.source.recovering());
    assert!(side.read_at(0, 10).is_err());
    assert_eq!(side.source.current_version(), windows(7, 1, 10, 100, 200));
}

#[test]
fn bytes_the_comparison_never_read_do_not_hold_a_recovery_back() {
    // An image decoder reads part of a file: only what it read can be compared.
    let side = Side::new(b"0123456789");
    side.source.read_at(0, 4).unwrap();
    side.drift(b"0123XXXXXX", 1);
    side.revalidate().unwrap();
    assert_eq!(side.source.read_at(4, 6).unwrap(), b"XXXXXX");
}

#[test]
fn an_identity_length_or_write_time_change_is_a_change_without_a_content_read() {
    for (content, revision) in [
        (b"0123456789".as_slice(), windows(8, 1, 10, 100, 201)),
        (b"0123456789", windows(7, 2, 10, 100, 201)),
        (b"0123456789!", windows(7, 1, 11, 100, 201)),
        (b"0123456789", windows(7, 1, 10, 101, 201)),
        (b"0123456789", windows(7, 1, 10, 101, 200)),
    ] {
        let side = Side::new(b"0123456789");
        side.source.read_at(0, 10).unwrap();
        side.file.set(content, revision);
        let before = side.file.reads();
        assert!(side.revalidate().is_err());
        assert_eq!(side.file.reads(), before, "no content was read");
        assert_eq!(side.source.current_version(), windows(7, 1, 10, 100, 200));
    }
}

#[test]
fn a_source_without_a_recapture_reports_every_drift() {
    let file = File::new(b"0123456789", windows(7, 1, 10, 100, 200));
    let source = ComparedSource::fixed(file.capture().unwrap());
    source.read_at(0, 10).unwrap();
    file.set(b"0123456789", windows(7, 1, 10, 100, 201));
    assert!(matches!(source.revalidate(), Err(Failure::Failed(_))));
    assert!(matches!(source.read_at(0, 10), Err(Failure::Failed(_))));
    assert!(!source.recovering());
}

#[test]
fn a_cancelled_recovery_says_so_and_keeps_the_capture() {
    let side = Side::new(b"0123456789");
    side.source.read_at(0, 10).unwrap();
    side.drift(b"0123456789", 1);
    side.cancel.store(true, Ordering::Release);
    let error = side.revalidate().unwrap_err();
    assert_eq!(error.0, "Comparison cancelled.");
    assert_eq!(side.source.current_version(), windows(7, 1, 10, 100, 200));
}

#[test]
fn a_file_whose_change_time_keeps_moving_is_reported_after_the_recovery_limit() {
    let side = Side::new(b"0123456789");
    side.source.read_at(0, 10).unwrap();
    for step in 1..=i64::from(MAX_RECOVERIES) {
        side.drift(b"0123456789", step);
        side.revalidate().unwrap();
    }
    side.drift(b"0123456789", i64::from(MAX_RECOVERIES) + 1);
    assert!(matches!(side.source.revalidate(), Err(Failure::Failed(_))));
    assert_eq!(side.recaptures(), MAX_RECOVERIES as usize);
    // A source that can no longer recover stops hashing what it reads.
    assert!(!side.witnessing());
}

/// Endpoint protection can update a new file more than once: a fresh capture whose own
/// change time moves while its ranges are checked starts the recovery over, counted like an
/// adopted capture, instead of failing the comparison.
#[test]
fn a_change_time_that_moves_again_during_the_check_starts_the_recovery_over() {
    let side = Side::new(b"0123456789");
    side.source.read_at(0, 10).unwrap();
    side.drift(b"0123456789", 1);
    assert!(matches!(side.source.revalidate(), Err(Failure::Recovering)));
    assert_eq!(side.turn().unwrap(), Recovery::Advanced, "a fresh capture");
    side.drift(b"0123456789", 2);
    assert_eq!(
        side.turn().unwrap(),
        Recovery::Advanced,
        "the check starts over"
    );
    assert!(side.source.recovering());
    assert_eq!(side.recaptures(), 1);
    side.revalidate().unwrap();
    assert_eq!(side.recaptures(), 2);
    assert_eq!(side.source.current_version(), windows(7, 1, 10, 100, 202));
    assert_eq!(side.source.state().recoveries, 2);

    // A change time that moves during every check is reported after the recovery limit.
    let side = Side::new(b"0123456789");
    side.source.read_at(0, 10).unwrap();
    side.drift(b"0123456789", 1);
    assert!(matches!(side.source.revalidate(), Err(Failure::Recovering)));
    let mut step = 1;
    loop {
        assert_eq!(side.turn().unwrap(), Recovery::Advanced, "a fresh capture");
        step += 1;
        side.drift(b"0123456789", step);
        match side.turn() {
            Ok(recovery) => assert_eq!(recovery, Recovery::Advanced),
            Err(error) => {
                assert!(error.0.contains("changed"), "{error}");
                break;
            }
        }
    }
    assert_eq!(side.recaptures(), MAX_RECOVERIES as usize);
    assert!(!side.source.recovering());
    assert!(!side.witnessing());
    assert_eq!(side.source.current_version(), windows(7, 1, 10, 100, 200));
}

#[test]
fn one_range_read_twice_with_different_bytes_ends_recovery() {
    // Equal revisions that return different bytes cannot vouch for any content.
    let side = Side::new(b"0123456789");
    side.source.read_at(0, 4).unwrap();
    side.file.set(b"X123456789", windows(7, 1, 10, 100, 200));
    side.source.read_at(0, 4).unwrap();
    // Nothing read later is hashed or recorded.
    assert!(!side.witnessing());
    let witnessed = side.source.state().witness.len();
    side.source.read_at(4, 4).unwrap();
    assert_eq!(side.source.state().witness.len(), witnessed);
    side.drift(b"X123456789", 1);
    assert!(side.revalidate().is_err());
    assert_eq!(side.recaptures(), 0);
}

/// A recovery is bounded per worker turn: the first turn opens the file again without an
/// I/O admission, each later one reads at most `STEP_BYTES` of witnessed ranges under one.
#[test]
fn a_recovery_reads_the_witnessed_ranges_again_in_bounded_admitted_turns() {
    const BLOCK: u32 = 256 * 1024;
    let content = (0..12 * BLOCK).map(|index| index as u8).collect::<Vec<_>>();
    let side = Side::new(&content);
    for block in 0..12 {
        side.source
            .read_at(u64::from(block * BLOCK), BLOCK)
            .unwrap();
    }
    side.drift(&content, 1);
    assert!(matches!(side.source.revalidate(), Err(Failure::Recovering)));
    side.file.watch.store(true, Ordering::Release);
    let mut reads = Vec::new();
    // Other tests may hold the shared I/O gate for a moment: a blocked turn waits.
    for _ in 0..5000 {
        let before = side.file.reads();
        match side.source.recover_turn().unwrap() {
            Recovery::Done => {
                reads.push(side.file.reads() - before);
                break;
            }
            Recovery::Advanced => reads.push(side.file.reads() - before),
            Recovery::Blocked => std::thread::sleep(std::time::Duration::from_millis(1)),
        }
    }
    let per_turn = (STEP_BYTES / u64::from(BLOCK)) as usize;
    assert_eq!(reads.len(), 1 + 12 / per_turn, "{reads:?}");
    assert_eq!(reads[0], 0, "the first turn opens the file again");
    assert!(
        reads[1..].iter().all(|&count| count == per_turn),
        "{reads:?}"
    );
    assert_eq!(side.file.unadmitted.load(Ordering::Acquire), 0);
    assert!(!side.source.recovering());
    assert_eq!(
        side.source.current_version(),
        windows(7, 1, 12 << 18, 100, 201)
    );
}

/// Witnessed ranges that overlap or touch are read again as one read of up to 256 KiB, and
/// a step makes at most `STEP_READS` reads however small its ranges are: each read opens
/// the file again.
#[test]
fn a_recovery_reads_touching_ranges_once_and_bounds_the_reads_of_a_step() {
    const SCATTERED: u64 = 40;
    let content = (0..1u32 << 20)
        .map(|index| (index / 7) as u8)
        .collect::<Vec<_>>();
    let side = Side::new(&content);
    // Four touching 64 KiB identity blocks, and visible rows inside them: one read.
    for block in 0..4 {
        side.source.read_at(block << 16, 1 << 16).unwrap();
    }
    for row in 0..32 {
        side.source.read_at(row * 16, 16).unwrap();
    }
    // Visible rows scattered over the rest of the file: a read each.
    for row in 0..SCATTERED {
        side.source.read_at((1 << 18) + row * 4096, 640).unwrap();
    }
    side.drift(&content, 1);
    assert!(matches!(side.source.revalidate(), Err(Failure::Recovering)));
    let mut reads = Vec::new();
    loop {
        let before = side.file.reads();
        let recovery = side.turn().unwrap();
        reads.push(side.file.reads() - before);
        if recovery == Recovery::Done {
            break;
        }
    }
    assert_eq!(reads[0], 0, "the first turn opens the file again");
    assert!(
        reads[1..].iter().all(|&count| count <= STEP_READS),
        "{reads:?}"
    );
    assert_eq!(
        reads[1..].iter().sum::<usize>(),
        1 + SCATTERED as usize,
        "{reads:?}"
    );
    assert!(!side.source.recovering());
    assert_eq!(
        side.source.current_version(),
        windows(7, 1, 1 << 20, 100, 201)
    );
}

/// The text read's own revalidation after its last block holds no admission: the recovery
/// admits each of its steps (as `text::read` documents).
#[test]
fn the_text_reads_final_recovery_takes_its_own_admissions() {
    // 64-byte lines up to the read's 4 MiB progress report, which comes after its last
    // block; the change time moves then.
    let content = [[b'a'; 63].as_slice(), b"\n"].concat().repeat(1 << 16);
    let side = Side::new(&content);
    let cancel = AtomicBool::new(false);
    let mut drifted = false;
    let input = crate::text::read(&side.source, false, &cancel, &mut |_| {
        side.drift(&content, 1);
        side.file.watch.store(true, Ordering::Release);
        drifted = true;
    })
    .unwrap();
    assert!(drifted);
    assert_eq!(input.lines.len(), 1 << 16);
    assert_eq!(side.recaptures(), 1);
    assert!(side.file.reads() >= 32, "every block was read again");
    assert_eq!(side.file.unadmitted.load(Ordering::Acquire), 0);
}

/// An image session's own checks, when it opens and around each render, hold no I/O
/// admission: a recovery there admits each of its steps (`Source::validate`).
#[test]
fn an_image_sessions_check_outside_its_reads_admits_each_recovery_step() {
    const BLOCK: u32 = 256 * 1024;
    let content = (0..4 * BLOCK).map(|index| index as u8).collect::<Vec<_>>();
    let side = Side::new(&content);
    let image = crate::images::source(side.source.clone(), false);
    for block in 0..4 {
        image.read_at(u64::from(block * BLOCK), BLOCK).unwrap();
    }
    side.drift(&content, 1);
    side.file.watch.store(true, Ordering::Release);
    let before = side.file.reads();
    image.validate().unwrap();
    assert_eq!(side.recaptures(), 1);
    assert!(
        side.file.reads() - before >= 4,
        "every block was read again"
    );
    assert_eq!(side.file.unadmitted.load(Ordering::Acquire), 0);
    assert!(!side.source.recovering());
}

/// The byte scan of a pair continues across a recovery: it keys on the first capture,
/// and every block it compared is proven unchanged before the fresh capture is used. The
/// scan's turn that notices the drift ends; the worker's next turns recover the source.
#[test]
fn a_byte_scan_continues_across_a_change_time_recovery() {
    let content = (0..(600 << 10))
        .map(|index| (index % 251) as u8)
        .collect::<Vec<_>>();
    let sides = [Side::new(&content), Side::new(&content)];
    let sources = [sides[0].source.clone(), sides[1].source.clone()];
    let mut comparison = BinaryComparison::new(&sources, [true, true], None);
    let cancel = AtomicBool::new(false);
    let mut verdict = None;
    let mut drifted = false;
    let mut recovery_turns = 0;
    // Other tests may hold the shared I/O gate for a moment: a blocked turn waits.
    for _ in 0..5000 {
        if let Some(source) = sources.iter().find(|source| source.recovering()) {
            match source.recover_turn().unwrap() {
                Recovery::Blocked => std::thread::sleep(std::time::Duration::from_millis(1)),
                _ => recovery_turns += 1,
            }
            continue;
        }
        match comparison.scan.step(&sources, &cancel, || true).unwrap() {
            IdentityTurn::Complete(found) => {
                verdict = Some(found);
                break;
            }
            IdentityTurn::Advanced if !drifted => {
                sides[1].drift(&content, 1);
                drifted = true;
            }
            IdentityTurn::Blocked => std::thread::sleep(std::time::Duration::from_millis(1)),
            _ => {}
        }
    }
    assert!(drifted, "the scan took more than one block");
    assert_eq!(verdict, Some(IdentityVerdict::IdenticalFiles));
    assert_eq!(sides[1].recaptures(), 1);
    assert_eq!(recovery_turns, 2, "the re-capture, then the one block read");
}

/// A real permission change moves only the change time: the read-only attribute and NTFS
/// ChangeTime on Windows, the mode and ctime on Linux. Captured in-process, as
/// `Service::new` does, the drifted file is adopted after the bytes read are read again.
#[test]
fn a_real_permission_change_is_adopted_through_the_in_process_capture() {
    let directory = tempfile::tempdir().unwrap();
    // No extension: endpoint protection on some machines rescans fresh `.txt` files.
    let path = directory.path().join("left");
    std::fs::write(&path, "same\nleft\n").unwrap();
    let recapture: Recapture = {
        let path = path.clone();
        Arc::new(move || CapturedFile::capture(&path).map_err(|error| error.to_string()))
    };
    let source = ComparedSource::new(recapture().unwrap(), Some(recapture), Arc::default(), false);
    assert_eq!(source.read_at(0, 10).unwrap(), b"same\nleft\n");
    let captured = source.current_version();
    // Leave the clock past the write's timestamp, which may be as coarse as a tick.
    std::thread::sleep(std::time::Duration::from_millis(50));
    let writable = std::fs::metadata(&path).unwrap().permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    std::fs::set_permissions(&path, read_only).unwrap();
    let result = source.with_recovery(false, ComparedSource::revalidate);
    let current = source.current_version();
    std::fs::set_permissions(&path, writable).unwrap();
    assert!(result.is_ok(), "{result:?}");
    assert!(change_time_only(&captured, &current));
    assert_eq!(source.stable_version(), captured);
}
