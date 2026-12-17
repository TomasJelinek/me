//! A conflict that only the user can resolve does not stop the job: its entry waits
//! aside (`Parked`) while the job goes on with everything that needs no answer. One
//! question is shown at a time; the others wait in order behind it, and an answer "to
//! all" settles every waiting entry it fits. An answered entry resumes once the job is
//! back in the folder it belongs to, and a folder whose entries still wait is finished
//! (removed in a Move, given its times) only after them: the job sets it aside and takes
//! it up again once an answer comes, or once nothing else is left to do, when it waits
//! for the answers.
use super::*;

/// The entries that may wait for an answer at once. Each keeps its source and the
/// destination's pin open; the next conflict asks and waits for its answer as before.
const LIMIT: usize = 64;
const QUESTION: &str = "The destination exists. Choose how to resolve the conflict.";

#[derive(Default)]
pub(super) struct Parked {
    items: VecDeque<Item>,
    /// Folders the job enumerated to the end while entries in them (or in folders below
    /// them) still waited, in the order it set them aside.
    suspended: Vec<Suspended>,
    /// The version of the question shown, and whether the copy actor has yet to
    /// publish it.
    asked: Option<(u64, bool)>,
    /// A hard link to list again in its folder (`key`) once the waiting entry it shares
    /// a source with is settled (`take_up_linked`).
    relisted: Option<(usize, std::ffi::OsString)>,
}

struct Item {
    work: EntryWork,
    conflict: CopyConflict,
    /// The folder the entry is in (`key`); `None` for a selected item.
    frame: Option<usize>,
    root: Option<Rooted>,
    answer: Option<CopyChoice>,
}

/// A selected item's completion while its work waits, with the failures and skips it
/// had counted by then: other items count theirs meanwhile.
struct Rooted {
    root: RootCompletion,
    failed: u64,
    skipped: u64,
}

impl Rooted {
    fn aside(root: RootCompletion, progress: &CopyProgress) -> Self {
        Self {
            failed: progress.failed.saturating_sub(root.failed),
            skipped: progress.skipped.saturating_sub(root.skipped),
            root,
        }
    }
    fn back(self, progress: &CopyProgress) -> RootCompletion {
        RootCompletion {
            failed: progress.failed.saturating_sub(self.failed),
            skipped: progress.skipped.saturating_sub(self.skipped),
            ..self.root
        }
    }
}

struct Suspended {
    frame: Frame,
    parent: Option<usize>,
    /// The failures and skips counted inside the folder by then.
    failed: u64,
    skipped: u64,
    root: Option<Rooted>,
}

/// A folder's identity while it is open: its destination, which it alone holds.
fn key(frame: &Frame) -> usize {
    Arc::as_ptr(&frame.destination).cast::<()>().addr()
}

impl Parked {
    /// The entry whose question is shown.
    pub(super) fn asked_work(&self) -> Option<&EntryWork> {
        let (version, _) = self.asked?;
        self.items
            .iter()
            .find(|item| item.conflict.version == version)
            .map(|item| &item.work)
    }
    pub(super) fn is_empty(&self) -> bool {
        self.items.is_empty() && self.suspended.is_empty()
    }
    /// Whether anything waits in the folder `frame` (`None`: among the selected items).
    fn holds(&self, frame: Option<usize>) -> bool {
        self.items.iter().any(|item| item.frame == frame)
            || self.suspended.iter().any(|folder| folder.parent == frame)
    }
    /// Whether the folder `frame` is `folder` or lies in it.
    fn within(&self, mut frame: Option<usize>, folder: usize) -> bool {
        while let Some(key_) = frame {
            if key_ == folder {
                return true;
            }
            frame = self
                .suspended
                .iter()
                .find(|suspended| key(&suspended.frame) == key_)
                .and_then(|suspended| suspended.parent);
        }
        false
    }
    /// The set-aside folder in `parent` to take up again: one with an answered entry,
    /// or any once nothing else is left to do.
    fn child_to_resume(&self, parent: Option<usize>, draining: bool) -> Option<usize> {
        self.suspended.iter().position(|folder| {
            folder.parent == parent
                && (draining
                    || self.items.iter().any(|item| {
                        item.answer.is_some() && self.within(item.frame, key(&folder.frame))
                    }))
        })
    }
    /// An answer to all settles every waiting entry it fits.
    fn answer_all(&mut self, choice: &CopyChoice) {
        let all = match choice {
            CopyChoice::SkipAll => CopyChoice::Skip,
            CopyChoice::Replace { all: true, .. } | CopyChoice::Merge { all: true } => {
                choice.clone()
            }
            _ => return,
        };
        for item in self.items.iter_mut().filter(|item| item.answer.is_none()) {
            let fits = match all {
                CopyChoice::Replace { .. } => item.conflict.can_replace,
                CopyChoice::Merge { .. } => item.conflict.can_merge,
                _ => true,
            };
            if fits {
                item.answer = Some(all.clone());
            }
        }
        if let Some((version, _)) = self.asked
            && self
                .items
                .iter()
                .any(|item| item.conflict.version == version && item.answer.is_some())
        {
            self.asked = None;
        }
    }
}

impl Job {
    pub(super) fn wait_for_conflict(&mut self, work: EntryWork, target: TransferEntry) -> Step {
        // Neither Replace nor Merge may reach a selected item: a streamed selection reads
        // every item's identity first, a slice per step.
        if !self.skip_all && !self.identities_ready() {
            self.current = Some(work);
            self.awaiting_identities = Some(target);
            return Step::Continue;
        }
        self.current = Some(work);
        if self.skip_all {
            self.skip_current();
            return Step::Continue;
        }
        let Some(version) = self.version.checked_add(1) else {
            self.record(error(
                &self.progress.destination_directory,
                io::ErrorKind::InvalidData,
                "Conflict version exhausted.",
            ));
            self.drop_current();
            return Step::Continue;
        };
        self.version = version;
        let work = self.current.as_ref().expect("conflicting entry");
        let capabilities = work.destination.capabilities();
        let native_replacement = work.removal == EntryRemoval::Ordinary
            && !work.native_fallback
            && work.copy.is_none()
            && work.native_identity().is_some_and(|identity| {
                work.destination.supports_native_move_replacement(identity)
            });
        let source_binding = work
            .native_identity()
            .or(work.unidentified_source.then_some(work.entry.identity));
        let distinct = source_binding != Some(target.identity)
            && !self.protected_roots.contains(&target.identity)
            && !self
                .streamed
                .as_ref()
                .is_some_and(|roots| roots.protects(target.identity));
        let guarded = work.target.is_some()
            && distinct
            && self
                .streamed
                .as_ref()
                .is_none_or(|roots| roots.protects_all());
        let target_kind = target.item.kind;
        let source_kind = work.entry().item.kind;
        // A link replaces a file or another link (never a folder): Move by its own
        // native rename or recreation, Copy by a recoverable link publication.
        let replaceable = if link_job::is_link_kind(source_kind) {
            matches!(target_kind, EntryKind::File | EntryKind::Symlink)
                && if self.move_work.is_some() {
                    capabilities.recoverable_replacement || native_replacement
                } else {
                    capabilities.link_replacement
                }
        } else {
            source_kind == EntryKind::File
                && target_kind == EntryKind::File
                && (capabilities.recoverable_replacement || native_replacement)
        };
        let roots = self
            .streamed
            .as_ref()
            .map_or(&self.native_roots, |streamed| &streamed.native_roots);
        let can_merge = guarded
            && capabilities.directory_merge
            && source_kind == EntryKind::Directory
            && target_kind == EntryKind::Directory
            && work.target.as_ref().is_some_and(|pin| {
                if !pin.can_open_merge_directory(work.unidentified_source) {
                    return false;
                }
                let active_native = self
                    .stack
                    .first()
                    .map_or(source_binding.is_some(), |frame| {
                        copy_binding(frame.source.as_ref()).is_some()
                    });
                // The output's sharing guard protects the directory being copied now.
                // A different selected folder would need a reliable ancestry comparison.
                roots.directories <= usize::from(active_native)
                    || (!roots.has_unidentified_directory && pin.can_check_merge_ancestry())
            });
        let mut conflict = CopyConflict {
            id: self.progress.id,
            version,
            source: work.entry().item.clone(),
            target: target.item,
            destination: work.destination.path().join(&work.name),
            // Without an ID, an existing target may be an alias of a selected source.
            can_replace: guarded
                && replaceable
                && !work.unidentified_source
                && !roots.has_unidentified_source,
            can_merge,
        };
        let automatic = !work.force_prompt;
        if automatic
            && conflict.can_replace
            && let Some(keep_original) = self.replace_all_keep_original
        {
            self.conflict = Some(conflict);
            self.decision = Some(CopyChoice::Replace {
                all: true,
                keep_original,
            });
            return Step::Continue;
        }
        if automatic && self.merge_all && conflict.can_merge {
            self.conflict = Some(conflict);
            self.decision = Some(CopyChoice::Merge { all: true });
            return Step::Continue;
        }
        // Only a prompt the user sees formats its entries' times. The stored copy
        // is the one any re-prompt (refused name, resume) publishes again.
        if let Some(locale) = &self.locale {
            locale.localize(&mut conflict.source);
            locale.localize(&mut conflict.target);
        }
        if self.can_park() {
            return self.park(conflict);
        }
        self.conflict = Some(conflict.clone());
        self.progress.message = QUESTION.into();
        Step::Conflict(Arc::new(conflict))
    }

    /// Whether the current entry's conflict may wait aside: not a late collision, a
    /// link, an entry whose copy has begun or an archive member, which the archive
    /// reads in order; and not past `LIMIT`.
    fn can_park(&self) -> bool {
        self.parked.items.len() < LIMIT
            && self.current.as_ref().is_some_and(|work| {
                !work.force_prompt
                    && work.copy.is_none()
                    && work.link.is_none()
                    && !link_job::is_link_kind(work.entry.item.kind)
                    && work
                        .source
                        .as_ref()
                        .is_some_and(|source| source.virtual_identity().is_none())
            })
    }

    /// Sets the current entry aside until its conflict is answered.
    fn park(&mut self, conflict: CopyConflict) -> Step {
        let work = self.current.take().expect("conflicting entry");
        let (frame, root) = match self.stack.last() {
            Some(frame) => (Some(key(frame)), None),
            None => (
                None,
                self.active_root
                    .take()
                    .map(|root| Rooted::aside(root, &self.progress)),
            ),
        };
        self.parked.items.push_back(Item {
            work,
            conflict,
            frame,
            root,
            answer: None,
        });
        self.progress.current_path = None;
        self.progress.phase = CopyOperationPhase::Planning;
        Step::Continue
    }

    /// Takes up an answered entry of the folder the job is in (or, between selected
    /// items, a selected one) as if its question had just been answered.
    pub(super) fn resume_parked(&mut self) -> Option<Step> {
        if self.parked.items.is_empty() {
            return None;
        }
        let top = self.stack.last().map(key);
        if top.is_none() && self.active_root.is_some() {
            return None;
        }
        let index = self
            .parked
            .items
            .iter()
            .position(|item| item.frame == top && item.answer.is_some())?;
        let item = self.parked.items.remove(index)?;
        if let Some(rooted) = item.root {
            self.active_root = Some(rooted.back(&self.progress));
        }
        self.conflict = Some(item.conflict);
        self.decision = item.answer;
        self.current = Some(item.work);
        Some(Step::Continue)
    }

    /// The top folder's enumeration has ended. Returns `None` to finish it now; else
    /// takes up a folder set aside in it, sets it aside itself while its entries wait,
    /// or, with nothing else left to do, waits for an answer.
    pub(super) fn hold_folder(&mut self) -> Option<Step> {
        if self.parked.is_empty() {
            return None;
        }
        let frame = self.stack.last_mut()?;
        frame.enumeration_complete = true;
        let top = key(frame);
        let draining =
            !self.roots_left() && self.stack.iter().all(|frame| frame.enumeration_complete);
        if let Some(index) = self.parked.child_to_resume(Some(top), draining) {
            self.take_up(index);
            return Some(Step::Continue);
        }
        if !self.parked.holds(Some(top)) {
            return None;
        }
        if draining {
            return Some(self.await_parked());
        }
        let frame = self.stack.pop()?;
        let parent = self.stack.last().map(key);
        let root = if parent.is_none() {
            self.active_root
                .take()
                .map(|root| Rooted::aside(root, &self.progress))
        } else {
            None
        };
        self.parked.suspended.push(Suspended {
            failed: self.progress.failed.saturating_sub(frame.failed_before),
            skipped: self.progress.skipped.saturating_sub(frame.skipped_before),
            frame,
            parent,
            root,
        });
        Some(Step::Continue)
    }

    /// Skip of the top folder's failed listing while entries in it wait: it is kept,
    /// listed no further and keeping its source, until they settle, then dropped as the
    /// skip would have dropped it at once (`abandoned`).
    pub(super) fn keep_abandoned_folder(&mut self) -> bool {
        let Some(frame) = self.stack.last() else {
            return false;
        };
        if frame.enumeration_complete || !self.parked.holds(Some(key(frame))) {
            return false;
        }
        for frame in &mut self.stack {
            frame.retain_source = true;
        }
        let frame = self.stack.last_mut().expect("abandoned folder");
        frame.enumeration_complete = true;
        frame.abandoned = true;
        true
    }

    /// The sources of waiting Move entries in the folders open now. Each stays captured
    /// until its entry is settled, so a hard link to it cannot be admitted before.
    pub(super) fn waiting_moves(&self) -> Vec<TransferIdentity> {
        if self.move_work.is_none() || self.parked.items.is_empty() {
            return Vec::new();
        }
        let open: Vec<_> = self.stack.iter().map(key).collect();
        self.parked
            .items
            .iter()
            .filter(|item| {
                item.work.removal == EntryRemoval::Ordinary
                    && item.frame.is_some_and(|frame| open.contains(&frame))
            })
            .map(|item| item.work.entry().identity)
            .collect()
    }

    /// The hard link to list again (`take_up_linked`), once the job is back in its
    /// folder: an answered folder entry may have been taken up in it meanwhile.
    pub(super) fn take_relisted(&mut self) -> Option<std::ffi::OsString> {
        let top = self.stack.last().map(key)?;
        if self.parked.relisted.as_ref()?.0 != top {
            return None;
        }
        self.parked.relisted.take().map(|(_, name)| name)
    }

    /// Takes up the waiting entry of `identity` (`waiting_moves`) now, before its hard
    /// link `name` in the top folder: with its answer, or asking its question and
    /// waiting for the answer, as before entries waited.
    pub(super) fn take_up_linked(
        &mut self,
        identity: TransferIdentity,
        name: std::ffi::OsString,
    ) -> Step {
        self.parked.relisted = self.stack.last().map(|frame| (key(frame), name));
        let Some(index) = self
            .parked
            .items
            .iter()
            .position(|item| item.work.entry().identity == identity)
        else {
            return Step::Continue;
        };
        let item = self.parked.items.remove(index).expect("waiting entry");
        if self
            .parked
            .asked
            .is_some_and(|(version, _)| version == item.conflict.version)
        {
            self.parked.asked = None;
        }
        self.current = Some(item.work);
        self.conflict = Some(item.conflict.clone());
        if let Some(answer) = item.answer {
            self.decision = Some(answer);
            return Step::Continue;
        }
        self.progress.message = QUESTION.into();
        Step::Conflict(Arc::new(item.conflict))
    }

    /// Between selected items: takes up a folder set aside among them, or, once no
    /// item is left to take, waits for an answer.
    pub(super) fn hold_roots(&mut self) -> Option<Step> {
        if self.parked.is_empty() || self.active_root.is_some() {
            return None;
        }
        let draining = !self.roots_left();
        if let Some(index) = self.parked.child_to_resume(None, draining) {
            self.take_up(index);
            return Some(Step::Continue);
        }
        draining.then(|| self.await_parked())
    }

    fn take_up(&mut self, index: usize) {
        let folder = self.parked.suspended.remove(index);
        let mut frame = folder.frame;
        frame.failed_before = self.progress.failed.saturating_sub(folder.failed);
        frame.skipped_before = self.progress.skipped.saturating_sub(folder.skipped);
        if let Some(rooted) = folder.root {
            self.active_root = Some(rooted.back(&self.progress));
        }
        self.stack.push(frame);
    }

    /// The question shown, or the next waiting entry's as a new question.
    fn await_parked(&mut self) -> Step {
        if let Some((version, _)) = self.parked.asked
            && let Some(item) = self
                .parked
                .items
                .iter()
                .find(|item| item.conflict.version == version)
        {
            // A resumed entry cleared the text meanwhile.
            self.progress.message = QUESTION.into();
            return Step::Conflict(Arc::new(item.conflict.clone()));
        }
        self.parked.asked = None;
        let Some(version) = self.version.checked_add(1) else {
            return Step::Continue;
        };
        let Some(item) = self
            .parked
            .items
            .iter_mut()
            .find(|item| item.answer.is_none())
        else {
            return Step::Continue;
        };
        self.version = version;
        item.conflict.version = version;
        self.parked.asked = Some((version, true));
        self.progress.message = QUESTION.into();
        Step::Conflict(Arc::new(item.conflict.clone()))
    }

    /// After each step: asks the next waiting entry's question once none is shown. A
    /// question the job must wait for takes the shown one's place, which is asked
    /// again (as a new version) after it.
    pub(super) fn ask_parked(&mut self, step: Step) -> Step {
        match step {
            // Not in a step peers refused: the actor waits for them without looking at
            // the step, so the question would not be shown.
            Step::Continue
                if self.parked.asked.is_none()
                    && self.namespace_busy.is_none()
                    && self.parked.items.iter().any(|item| item.answer.is_none()) =>
            {
                self.await_parked()
            }
            Step::Conflict(conflict)
                if self
                    .parked
                    .asked
                    .is_some_and(|(version, _)| version == conflict.version) =>
            {
                Step::Conflict(conflict)
            }
            step @ (Step::Conflict(_) | Step::Failure(_)) => {
                self.parked.asked = None;
                step
            }
            step => step,
        }
    }

    /// For the copy actor: whether `version` is the question of a waiting entry, and
    /// then whether it is still to be published (it is only once) and whether the job
    /// has nothing else to do but wait for it.
    pub(in super::super) fn parked_question(&mut self, version: u64) -> Option<(bool, bool)> {
        let idle = self.current.is_none()
            && !self.roots_left()
            && self.stack.iter().all(|frame| frame.enumeration_complete)
            && self
                .move_work
                .as_ref()
                .is_none_or(|work| !work.has_pending());
        let (_, fresh) = self
            .parked
            .asked
            .as_mut()
            .filter(|(asked, _)| *asked == version)?;
        Some((std::mem::take(fresh), idle))
    }

    /// The answer to the question shown, when it is a waiting entry's.
    pub(super) fn answer_parked(&mut self, decision: &CopyDecision) -> Option<bool> {
        let (version, _) = self.parked.asked?;
        if decision.version != version {
            return None;
        }
        let Some(item) = self
            .parked
            .items
            .iter_mut()
            .find(|item| item.conflict.version == version && item.answer.is_none())
        else {
            return Some(false);
        };
        let allowed = item.conflict.id == decision.id
            && match &decision.choice {
                CopyChoice::Skip | CopyChoice::SkipAll | CopyChoice::Cancel => true,
                CopyChoice::Rename(_) => true,
                CopyChoice::Replace { .. } => item.conflict.can_replace,
                CopyChoice::Merge { .. } => item.conflict.can_merge,
                _ => false,
            };
        if !allowed {
            return Some(false);
        }
        item.answer = Some(decision.choice.clone());
        self.parked.asked = None;
        self.progress.message.clear();
        self.settle_parked(&decision.choice);
        if matches!(decision.choice, CopyChoice::Cancel) {
            self.cancel.cancel();
        }
        Some(true)
    }

    /// An answer to all, to any conflict question, settles the waiting entries it fits
    /// and every later conflict it fits.
    pub(super) fn settle_parked(&mut self, choice: &CopyChoice) {
        match choice {
            CopyChoice::SkipAll => self.skip_all = true,
            CopyChoice::Replace {
                all: true,
                keep_original,
            } => self.replace_all_keep_original = Some(*keep_original),
            CopyChoice::Merge { all: true } => self.merge_all = true,
            _ => return,
        }
        self.parked.answer_all(choice);
    }

    /// The entry whose question is shown, taken out of the queue, for white-box tests.
    #[cfg(test)]
    pub(super) fn take_asked_work(&mut self) -> Option<EntryWork> {
        let (version, _) = self.parked.asked.take()?;
        let index = self
            .parked
            .items
            .iter()
            .position(|item| item.conflict.version == version)?;
        self.parked.items.remove(index).map(|item| item.work)
    }

    /// Cleanup: the waiting entries are dropped as the current one is, and the folders
    /// set aside go back on the stack for the staging cleanup.
    pub(super) fn drop_parked(&mut self) {
        for item in std::mem::take(&mut self.parked.items) {
            let mut work = ownership::Armed::new(item.work);
            self.cleanup_work(&mut work);
            drop(work.into_inner());
        }
        for folder in std::mem::take(&mut self.parked.suspended).into_iter().rev() {
            self.stack.push(folder.frame);
        }
        self.parked.asked = None;
    }
}
