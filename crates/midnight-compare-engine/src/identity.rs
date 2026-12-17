//! Incremental whole-input evidence. Owned and driven only by the comparison worker.
use crate::revalidation::{ComparedSource, Failure};
use crate::{IdentityVerdict, check_cancel};
use midnight_work_budget::{Gate, storage_admission};
use std::sync::{Arc, atomic::AtomicBool};

const BLOCK_BYTES: u32 = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IdentityTurn {
    Advanced,
    Blocked,
    Complete(IdentityVerdict),
}

/// Incremental equality of the complete decoded inputs already retained for
/// rendering. No proof is inferred from the diff algorithm or visible rows.
#[derive(Default)]
pub(crate) struct DecodedText {
    offset: usize,
    verdict: Option<bool>,
}

impl DecodedText {
    /// Compare at most 64 KiB of both retained texts per backend turn.
    pub fn step(&mut self, text: [&str; 2]) -> Option<bool> {
        if let Some(verdict) = self.verdict {
            return Some(verdict);
        }
        let [left, right] = text.map(str::as_bytes);
        if left.len() != right.len() {
            self.verdict = Some(false);
            return self.verdict;
        }
        let end = left.len().min(self.offset + BLOCK_BYTES as usize);
        if left.get(self.offset..end) != right.get(self.offset..end) {
            self.verdict = Some(false);
            return self.verdict;
        }
        self.offset = end;
        if end == left.len() {
            self.verdict = Some(true);
        }
        self.verdict
    }
}

pub(crate) struct WholeInput {
    revisions: [u64; 2],
    offset: u64,
    decoded_equal: Option<bool>,
    gate: Arc<Gate>,
    confirmed_ssd: bool,
}

impl WholeInput {
    pub fn new(
        sources: &[ComparedSource; 2],
        decoded_equal: Option<bool>,
        confirmed_ssd: bool,
    ) -> Self {
        Self {
            revisions: sources.each_ref().map(ComparedSource::revision),
            offset: 0,
            decoded_equal,
            gate: midnight_work_budget::shared_io(),
            confirmed_ssd,
        }
    }

    /// One non-queuing I/O admission and at most two 64 KiB reads. The caller
    /// processes its bounded input queue between turns and fences publication. A read or
    /// validation that leaves a source recovering ends the turn: the worker runs the
    /// recovery in its own turns, then this step reads the block again.
    pub fn step(
        &mut self,
        sources: &[ComparedSource; 2],
        cancel: &AtomicBool,
        is_current: impl Fn() -> bool,
    ) -> Result<IdentityTurn, String> {
        check_current(cancel, &is_current)?;
        if self.revisions != sources.each_ref().map(ComparedSource::revision) {
            return Err("Whole-input verification belongs to a different captured pair.".into());
        }
        let Some(_permit) = self.gate.try_acquire(storage_admission(self.confirmed_ssd)) else {
            return Ok(IdentityTurn::Blocked);
        };
        if self.decoded_equal == Some(false) {
            return self.finish(sources, IdentityVerdict::Different, cancel, &is_current);
        }
        let [left_length, right_length] = sources.each_ref().map(ComparedSource::length);
        if left_length != right_length {
            return self.finish(sources, self.unequal(), cancel, &is_current);
        }
        if self.offset < left_length {
            let amount = (left_length - self.offset).min(u64::from(BLOCK_BYTES)) as u32;
            let Some(left) = read(&sources[0], self.offset, amount)? else {
                return Ok(IdentityTurn::Advanced);
            };
            check_current(cancel, &is_current)?;
            let Some(right) = read(&sources[1], self.offset, amount)? else {
                return Ok(IdentityTurn::Advanced);
            };
            check_current(cancel, &is_current)?;
            if left.len() != amount as usize || right.len() != amount as usize {
                return Err(
                    "Compared file returned a short read during identity verification.".into(),
                );
            }
            if left != right {
                return self.finish(sources, self.unequal(), cancel, &is_current);
            }
            self.offset += u64::from(amount);
        }
        if self.offset == left_length {
            self.finish(
                sources,
                IdentityVerdict::IdenticalFiles,
                cancel,
                &is_current,
            )
        } else {
            Ok(IdentityTurn::Advanced)
        }
    }

    fn unequal(&self) -> IdentityVerdict {
        if self.decoded_equal == Some(true) {
            IdentityVerdict::IdenticalText
        } else {
            IdentityVerdict::Different
        }
    }

    fn finish(
        &self,
        sources: &[ComparedSource; 2],
        verdict: IdentityVerdict,
        cancel: &AtomicBool,
        is_current: &impl Fn() -> bool,
    ) -> Result<IdentityTurn, String> {
        for source in sources {
            check_current(cancel, is_current)?;
            match source.revalidate() {
                Ok(()) => {}
                // The next turn, after the recovery, finishes again.
                Err(Failure::Recovering) => return Ok(IdentityTurn::Advanced),
                Err(Failure::Failed(error)) => {
                    return Err(format!("Compared file changed: {error}"));
                }
            }
        }
        check_current(cancel, is_current)?;
        Ok(IdentityTurn::Complete(verdict))
    }
}

/// A block of `source`, or `None` when the read left it recovering.
fn read(source: &ComparedSource, offset: u64, amount: u32) -> Result<Option<Vec<u8>>, String> {
    match source.read_at(offset, amount) {
        Ok(block) => Ok(Some(block)),
        Err(Failure::Recovering) => Ok(None),
        Err(Failure::Failed(error)) => Err(format!(
            "Compared file changed or could not be read: {error}"
        )),
    }
}

fn check_current(cancel: &AtomicBool, is_current: &impl Fn() -> bool) -> Result<(), String> {
    check_cancel(cancel)?;
    if is_current() {
        Ok(())
    } else {
        Err("Comparison was replaced before identity verification completed.".into())
    }
}

#[cfg(test)]
#[path = "identity_tests.rs"]
mod tests;
