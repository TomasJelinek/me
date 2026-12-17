//! The comparison's view of a captured source, which survives change-time drift.
//!
//! A captured revision includes the file's change time (NTFS ChangeTime, Linux ctime),
//! which also moves on metadata-only updates: endpoint data loss prevention, for example,
//! adds an alternate data stream to some freshly written files 0.1–2 s after creation.
//! Every byte that a comparison reads (text, byte-scan blocks, visible byte rows, whole-input
//! identity blocks and the image decoders' reads) is recorded as a witness: its range and
//! the SHA-256 of what was read. A read or revalidation that fails never recovers by
//! itself, since its caller may hold an I/O admission: it leaves a recovery pending and
//! reports `Failure::Recovering`, and reads wait for the recovery. Each recovery step is
//! bounded and runs outside the caller's admission and the source's lock: first, without
//! any admission, the failed capture's own revalidation (after a read error: a capture that
//! still validates means the read failed for another reason, which is reported) and a fresh
//! capture of the path; then the witnessed ranges, at most `STEP_BYTES` per step, each step
//! under one I/O admission. The comparison worker runs one step per turn, between its
//! inputs; the text read and the image sessions, which cannot wait for the worker, run the
//! steps at once (`with_recovery`). The fresh capture replaces the current one only when it
//! differs only in that change time and each range holds exactly the bytes the comparison
//! already used. Any other revision difference, content that differs or cannot be read, a
//! source without a re-capture (a provider source) and a source past its recovery or
//! witness limits still report the file as changed (COMPARE-02).
//!
//! The source keeps reporting the length, revision bytes and revision ID of its first
//! capture, so that work keyed to them (the byte scan, whole-input verification and the
//! image sessions' version check) continues: everything it derived from was proven
//! unchanged.
use crate::check_cancel;
use midnight_plugin_host::{CapturedFile, Error};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ops::Bound,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};

/// Native revision layouts: prefix, payload bytes and the trailing change-time bytes.
/// Windows: volume, file ID, length, LastWriteTime and ChangeTime. Linux: device, inode,
/// length, mtime and ctime, each time as seconds and nanoseconds. Each layout has a
/// filesystem-plugin prefix and an in-process capture prefix. No other format qualifies.
const LAYOUTS: [(&[u8], usize, usize); 4] = [
    (b"native.windows.read.v1", 48, 8),
    (b"windows-file-v1", 48, 8),
    (b"native.linux.read.v1", 56, 16),
    (b"linux-file-v1", 56, 16),
];

/// Fresh captures one source may adopt in a comparison, counting a fresh capture whose own
/// change time moved while its ranges were checked. A file whose change time keeps moving
/// is then reported as changed rather than read again and again.
const MAX_RECOVERIES: u32 = 4;

/// Distinct witnessed ranges per source, about 64 GiB of 256 KiB scan blocks or 16 GiB of
/// 64 KiB identity blocks (each entry holds a range and a digest). Past it the source no
/// longer adopts a fresh capture: what it read can no longer be checked.
const MAX_WITNESSED: usize = 262_144;

/// Witnessed bytes one recovery step reads again under one I/O admission: as much as one
/// turn of the byte scan reads (two 256 KiB blocks), so that a recovery lets the worker's
/// inputs and other readers in as often as the scan does.
const STEP_BYTES: u64 = 512 * 1024;

/// Reads one recovery step makes at most. Each opens the file again and checks its
/// revision before and after it reads, which on a share costs round trips whatever its
/// size: a step over small scattered ranges (visible byte rows) stays as short as a
/// scan's turn.
const STEP_READS: usize = 4;

/// The longest read of a recovery step: ranges that overlap or touch are read as one span
/// up to the largest read a capture allows.
const SPAN_BYTES: u64 = midnight_plugin_host::api::viewer::MAX_PAGE_BYTES as u64;

/// Whether `current` is the revision `captured` with only a different change time: the
/// same known layout with equal identity, length and write time.
pub(crate) fn change_time_only(captured: &[u8], current: &[u8]) -> bool {
    LAYOUTS.iter().any(|&(prefix, payload, change)| {
        let kept = prefix.len() + payload - change;
        captured.len() == prefix.len() + payload
            && current.len() == captured.len()
            && captured.starts_with(prefix)
            && captured[..kept] == current[..kept]
            && captured[kept..] != current[kept..]
    })
}

/// Whether `version` has a native layout, the only kind a recovery can adopt.
fn native_layout(version: &[u8]) -> bool {
    LAYOUTS.iter().any(|&(prefix, payload, _)| {
        version.len() == prefix.len() + payload && version.starts_with(prefix)
    })
}

/// A fresh capture of the comparison's path for one side.
pub(crate) type Recapture = Arc<dyn Fn() -> Result<CapturedFile, String> + Send + Sync>;

/// Why a read or revalidation failed.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The comparison fails: the file changed, could not be read, or cannot recover.
    Failed(Error),
    /// A recovery is pending: try again once it is done (`recover_turn`, `with_recovery`).
    Recovering,
}

/// How a recovery step admits its reads of witnessed ranges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Admit {
    /// A turn of the comparison worker: an admission without queuing, else no step.
    Try,
    /// A caller without an admission that may wait: the step queues for one.
    Wait,
    /// The caller's own admission covers the step (an image session's read).
    Held,
}

/// What a recovery step did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Recovery {
    /// None is pending: reads go to the current capture.
    Done,
    /// One bounded part is done; more steps follow.
    Advanced,
    /// No I/O admission was free; nothing was done.
    Blocked,
}

/// One side's captured file as the comparison reads it. Clones share the current capture
/// and the witness, so the image decoder's source and the worker see the same file.
#[derive(Clone)]
pub(crate) struct ComparedSource(Arc<Shared>);

struct Shared {
    /// `None` for a source that never adopts a fresh capture.
    recapture: Option<Recapture>,
    /// Whether reads are witnessed and failures recover: only for a source with a
    /// re-capture whose revision has a native layout. Others report every failure.
    recovers: bool,
    /// Whether reads are still hashed: `recovers` until the source can no longer recover
    /// (`State::gave_up`). A hint read without the lock: a stale value costs one hash.
    witnessing: AtomicBool,
    cancel: Arc<AtomicBool>,
    confirmed_ssd: bool,
    length: u64,
    version: Vec<u8>,
    revision: u64,
    state: Mutex<State>,
}

struct State {
    file: CapturedFile,
    /// Bumped whenever `file` is replaced, so a failure seen on an older capture retries.
    generation: u64,
    witness: BTreeMap<(u64, u32), [u8; 32]>,
    /// Too many ranges, or one range read twice with different bytes: no recovery.
    unverifiable: bool,
    recoveries: u32,
    /// A failure of `file` that a recovery may resolve.
    drift: Option<Drift>,
    /// Bumped by every change of `drift`, so that a step whose state another thread
    /// changed in the meantime is dropped.
    progress: u64,
}

/// A pending recovery: the failure it may resolve and how far it got.
struct Drift {
    /// Every refusal reports this.
    error: Error,
    phase: Phase,
}

#[derive(Clone)]
enum Phase {
    /// A read (`confirmed` false) or a revalidation (true) failed.
    Noticed { confirmed: bool },
    /// A fresh capture whose revision differs only in its change time, and the last
    /// witnessed range found unchanged in it (`None` before the first).
    Checking {
        fresh: CapturedFile,
        last: Option<(u64, u32)>,
    },
}

impl ComparedSource {
    /// `file`, recovering from change-time drift through `recapture` (see the module).
    /// `confirmed_ssd` admits the recovery's reads like the source's other reads.
    pub fn new(
        file: CapturedFile,
        recapture: Option<Recapture>,
        cancel: Arc<AtomicBool>,
        confirmed_ssd: bool,
    ) -> Self {
        let version = file.stable_version();
        let recovers = recapture.is_some() && native_layout(&version);
        Self(Arc::new(Shared {
            recovers,
            witnessing: AtomicBool::new(recovers),
            recapture,
            cancel,
            confirmed_ssd,
            length: file.length(),
            version,
            revision: file.revision(),
            state: Mutex::new(State {
                file,
                generation: 0,
                witness: BTreeMap::new(),
                unverifiable: false,
                recoveries: 0,
                drift: None,
                progress: 0,
            }),
        }))
    }

    /// `file` without recovery: any revision change is reported.
    #[cfg(test)]
    pub fn fixed(file: CapturedFile) -> Self {
        Self::new(file, None, Arc::default(), false)
    }

    /// The first capture's length; a recovery never changes it.
    pub fn length(&self) -> u64 {
        self.0.length
    }

    /// The first capture's revision ID, which keys the byte scan and identity verification.
    pub fn revision(&self) -> u64 {
        self.0.revision
    }

    /// The first capture's revision bytes, which the image sessions pin.
    pub fn stable_version(&self) -> Vec<u8> {
        self.0.version.clone()
    }

    /// The revision bytes of the capture now in use. Diagnostic only.
    #[cfg(test)]
    pub fn current_version(&self) -> Vec<u8> {
        self.state().file.stable_version()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The capture to use and its generation; none while a recovery is pending.
    fn current(&self) -> Result<(CapturedFile, u64), Failure> {
        let state = self.state();
        if state.drift.is_some() {
            return Err(Failure::Recovering);
        }
        Ok((state.file.clone(), state.generation))
    }

    /// A revision-checked read, witnessed. It never recovers: a failure that a recovery may
    /// resolve leaves one pending, so a caller holding an I/O admission returns at once.
    pub fn read_at(&self, offset: u64, length: u32) -> Result<Vec<u8>, Failure> {
        let (file, generation) = self.current()?;
        match file.read_at(offset, length) {
            Ok(bytes) => {
                if self.0.witnessing.load(Ordering::Relaxed) {
                    // Hashed before taking the lock, which other readers share.
                    let digest = sha256(&bytes);
                    let mut state = self.state();
                    if state.generation != generation || state.drift.is_some() {
                        // A recovery started or ended during this read and did not check
                        // these bytes: read them again on the capture it leaves.
                        return Err(Failure::Recovering);
                    }
                    state.witness(offset, length, digest);
                    self.settle(&state);
                }
                Ok(bytes)
            }
            Err(error) => Err(self.failure(error, generation, false)),
        }
    }

    /// Validate the current capture. Like `read_at`, it never recovers.
    pub fn revalidate(&self) -> Result<(), Failure> {
        let (file, generation) = self.current()?;
        file.revalidate()
            .map_err(|error| self.failure(error, generation, true))
    }

    /// Whether a recovery is pending.
    pub fn recovering(&self) -> bool {
        self.state().drift.is_some()
    }

    /// One step of the pending recovery for a turn of the comparison worker, which
    /// processes its inputs between steps: an admission without queuing for each part of
    /// the witnessed ranges. An error fails the comparison.
    pub fn recover_turn(&self) -> Result<Recovery, Error> {
        self.step(Admit::Try)
    }

    /// `operation`, recovering at once from a drift that it leaves pending and trying it
    /// again. For readers that cannot wait for the worker's turns: the text read and an
    /// image session's validation outside its reads (`held` false: each step queues for
    /// its own I/O admission), and an image session's reads and the checks beside them
    /// (`held` true: under the read's admission; a session ends on any failure).
    pub fn with_recovery<T>(
        &self,
        held: bool,
        operation: impl Fn(&Self) -> Result<T, Failure>,
    ) -> Result<T, Error> {
        let admit = if held { Admit::Held } else { Admit::Wait };
        loop {
            match operation(self) {
                Ok(value) => return Ok(value),
                Err(Failure::Failed(error)) => return Err(error),
                // Each recovery adopts a capture or fails, at most `MAX_RECOVERIES` times.
                Err(Failure::Recovering) => while self.step(admit)? != Recovery::Done {},
            }
        }
    }

    /// The failure of an operation on the capture of `generation`: a pending recovery
    /// when one may resolve it.
    fn failure(&self, error: Error, generation: u64, confirmed: bool) -> Failure {
        let mut state = self.state();
        if state.generation != generation || state.drift.is_some() {
            // Another reader replaced the capture or noticed the drift first.
            return Failure::Recovering;
        }
        if !self.0.recovers || state.gave_up() {
            return Failure::Failed(error);
        }
        state.drift = Some(Drift {
            error,
            phase: Phase::Noticed { confirmed },
        });
        state.progress += 1;
        Failure::Recovering
    }

    /// One bounded step of the pending recovery. Opening the file (the revalidation and
    /// the fresh capture) may block on an unresponsive share, so it takes no admission;
    /// no step holds the lock during I/O. Every refusal returns the failure that started
    /// the recovery; a cancellation says so.
    fn step(&self, admit: Admit) -> Result<Recovery, Error> {
        let (file, progress, error, phase) = {
            let state = self.state();
            let Some(drift) = &state.drift else {
                return Ok(Recovery::Done);
            };
            let phase = drift.phase.clone();
            (
                state.file.clone(),
                state.progress,
                drift.error.clone(),
                phase,
            )
        };
        let cancelled = || Error("Comparison cancelled.".into());
        check_cancel(&self.0.cancel).map_err(|_| cancelled())?;
        let (fresh, last) = match phase {
            Phase::Noticed { confirmed } => {
                // A capture that still validates failed to read for another reason.
                if !confirmed && file.revalidate().is_ok() {
                    return Err(self.refuse(progress, error));
                }
                let fresh = match self.0.recapture.as_ref().map(|recapture| recapture()) {
                    Some(Ok(fresh))
                        if change_time_only(&file.stable_version(), &fresh.stable_version()) =>
                    {
                        fresh
                    }
                    _ => return Err(self.refuse(progress, error)),
                };
                self.advance(progress, Phase::Checking { fresh, last: None });
                return Ok(Recovery::Advanced);
            }
            Phase::Checking { fresh, last } => (fresh, last),
        };
        let budget = midnight_work_budget::shared_io();
        let admission = midnight_work_budget::storage_admission(self.0.confirmed_ssd);
        let permit = match admit {
            Admit::Try => match budget.try_acquire(admission) {
                Some(permit) => Some(permit),
                None => return Ok(Recovery::Blocked),
            },
            Admit::Wait => Some(
                budget
                    .acquire(admission, || self.0.cancel.load(Ordering::Acquire))
                    .ok_or_else(cancelled)?,
            ),
            Admit::Held => None,
        };
        // Ranges are only added while no recovery is pending (`read_at`).
        let (spans, more) = spans_after(&self.state().witness, last);
        for span in &spans {
            check_cancel(&self.0.cancel).map_err(|_| cancelled())?;
            let bytes = match fresh.read_at(span.offset, (span.end - span.offset) as u32) {
                Ok(bytes) => bytes,
                // The fresh capture's own change time may have moved meanwhile.
                Err(_) if fresh.revalidate().is_err() => return self.restart(progress, error),
                Err(_) => return Err(self.refuse(progress, error)),
            };
            if !span.holds(&bytes) {
                return Err(self.refuse(progress, error));
            }
        }
        drop(permit);
        if more {
            let last = spans.last().and_then(|span| span.ranges.last());
            let last = last.map(|&(range, _)| range);
            self.advance(progress, Phase::Checking { fresh, last });
            return Ok(Recovery::Advanced);
        }
        if fresh.revalidate().is_err() {
            return self.restart(progress, error);
        }
        let mut state = self.state();
        if state.progress != progress {
            return Ok(Recovery::Advanced);
        }
        state.file = fresh;
        state.generation += 1;
        state.recoveries += 1;
        state.drift = None;
        state.progress += 1;
        self.settle(&state);
        Ok(Recovery::Done)
    }

    /// The fresh capture failed a read or its revalidation while its ranges were checked:
    /// its own change time may have moved (endpoint protection can update a new file more
    /// than once). The recovery starts again with another capture of the path, which counts
    /// against `MAX_RECOVERIES` like an adopted one; past it, `error` fails the comparison.
    fn restart(&self, progress: u64, error: Error) -> Result<Recovery, Error> {
        let mut state = self.state();
        if state.progress != progress {
            return Ok(Recovery::Advanced);
        }
        state.recoveries += 1;
        state.progress += 1;
        self.settle(&state);
        if state.gave_up() {
            state.drift = None;
            return Err(error);
        }
        if let Some(drift) = &mut state.drift {
            drift.phase = Phase::Noticed { confirmed: true };
        }
        Ok(Recovery::Advanced)
    }

    /// Stop hashing reads once the source can no longer recover.
    fn settle(&self, state: &State) {
        if state.gave_up() {
            self.0.witnessing.store(false, Ordering::Relaxed);
        }
    }

    /// Record a step's result, unless another thread changed the recovery meanwhile.
    fn advance(&self, progress: u64, phase: Phase) {
        let mut state = self.state();
        if state.progress == progress
            && let Some(drift) = &mut state.drift
        {
            drift.phase = phase;
            state.progress += 1;
        }
    }

    /// End the recovery without a fresh capture: `error` fails the comparison.
    fn refuse(&self, progress: u64, error: Error) -> Error {
        let mut state = self.state();
        if state.progress == progress {
            state.drift = None;
            state.progress += 1;
        }
        error
    }
}

impl State {
    /// Whether the source can no longer adopt a fresh capture: what it read can no longer
    /// be checked, or it reached `MAX_RECOVERIES`.
    fn gave_up(&self) -> bool {
        self.unverifiable || self.recoveries >= MAX_RECOVERIES
    }

    fn witness(&mut self, offset: u64, length: u32, digest: [u8; 32]) {
        if self.unverifiable {
            return;
        }
        match self.witness.get(&(offset, length)) {
            Some(known) if *known == digest => {}
            // Equal revisions returned different bytes: nothing read can vouch for a file.
            Some(_) => self.unverifiable = true,
            None if self.witness.len() >= MAX_WITNESSED => self.unverifiable = true,
            None => {
                self.witness.insert((offset, length), digest);
            }
        }
    }
}

/// One read of a recovery step: witnessed ranges that overlap or touch, read once.
struct Span {
    offset: u64,
    end: u64,
    ranges: Vec<((u64, u32), [u8; 32])>,
}

impl Span {
    /// Whether `bytes`, this span as a capture of the same length returned it, hold each
    /// range's witnessed bytes. A capture's read ends at its length, as the witnessed read
    /// did, so a range is compared with the part of it that the read returned.
    fn holds(&self, bytes: &[u8]) -> bool {
        self.ranges.iter().all(|&((offset, length), digest)| {
            let start = ((offset - self.offset) as usize).min(bytes.len());
            let end = (start + length as usize).min(bytes.len());
            sha256(&bytes[start..end]) == digest
        })
    }
}

/// The witnessed ranges after `last` that the next recovery step reads again: ranges that
/// overlap or touch merge into one span of at most `SPAN_BYTES`, up to `STEP_BYTES` and
/// `STEP_READS` spans; and whether ranges remain after them. A range inside the last span
/// adds nothing to read and always joins it.
fn spans_after(
    witness: &BTreeMap<(u64, u32), [u8; 32]>,
    last: Option<(u64, u32)>,
) -> (Vec<Span>, bool) {
    let from = last.map_or(Bound::Unbounded, Bound::Excluded);
    let mut entries = witness.range((from, Bound::Unbounded)).peekable();
    let mut spans: Vec<Span> = Vec::new();
    let mut bytes = 0;
    while let Some(&(&(offset, length), &digest)) = entries.peek() {
        // A witnessed read ended within `u64` (`check_read_bounds`).
        let end = offset.saturating_add(u64::from(length));
        let joined = spans.last_mut().filter(|span| {
            end <= span.end
                || (offset <= span.end && end - span.offset <= SPAN_BYTES && bytes < STEP_BYTES)
        });
        if let Some(span) = joined {
            bytes += end.saturating_sub(span.end);
            span.end = span.end.max(end);
            span.ranges.push(((offset, length), digest));
        } else if bytes >= STEP_BYTES || spans.len() == STEP_READS {
            break;
        } else {
            bytes += u64::from(length);
            spans.push(Span {
                offset,
                end,
                ranges: vec![((offset, length), digest)],
            });
        }
        entries.next();
    }
    (spans, entries.peek().is_some())
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

#[cfg(test)]
#[path = "revalidation_tests.rs"]
mod tests;
