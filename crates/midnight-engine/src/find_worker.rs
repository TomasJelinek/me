//! Bounded native traversal; no UI or host filesystem calls live in this worker.
#[path = "find_content.rs"]
mod content;
#[path = "find_disk_io.rs"]
pub(crate) mod disk_io;
#[path = "find_duplicates.rs"]
mod duplicates;
#[path = "find_listings.rs"]
mod listings;
#[path = "find_content_readers.rs"]
mod readers;
use content::ContentMatch;
use midnight_core::*;
#[path = "find_archive_search.rs"]
pub(crate) mod archive;
#[path = "find_predicate.rs"]
mod predicate;
pub(crate) use archive::ArchiveSearch;
use std::{
    io,
    mem::size_of,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

/// Progress samples and partial result batches are published at most this often.
pub(crate) const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Clone, Default)]
pub(crate) struct CurrentDirectory(Arc<Mutex<Option<Arc<std::path::PathBuf>>>>);
impl CurrentDirectory {
    pub(crate) fn get(&self) -> Option<Arc<std::path::PathBuf>> {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }
    fn set(&self, path: &Path) -> bool {
        // Status resource bound, never path truncation or a replacement identity.
        if path.as_os_str().as_encoded_bytes().len() > 1024 * 1024 {
            return false;
        }
        let mut current = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if current.as_deref().is_none_or(|old| old != path) {
            *current = Some(Arc::new(path.to_owned()));
        }
        true
    }
}

/// Searches the native `service`. `locale` formats the modification time of each
/// published result: never of an examined node that does not match, nor of a
/// duplicate candidate that joins no group or whose group the result limit omits.
/// A group is formatted before its strings are charged, so the one group that the
/// retained-bytes budget refuses (which ends the search) is formatted unpublished.
#[allow(
    dead_code,
    reason = "test seam: the integration tests compile this worker standalone"
)]
pub(crate) fn search_with_location(
    service: &dyn FindService,
    locale: Option<&dyn LocaleService>,
    request: &FindRequest,
    cancel: &Cancellation,
    emit: &mut dyn FnMut(FindUpdate) -> bool,
    location: &CurrentDirectory,
    accepted_at: SystemTime,
) -> FindSummary {
    search_with_progress_interval(
        service,
        locale,
        request,
        cancel,
        emit,
        location,
        accepted_at,
        PROGRESS_INTERVAL,
    )
}

/// `search_with_location` publishing progress and partial batches at most
/// once per `progress_interval` (tests drive the cadence without real waits).
#[allow(
    clippy::too_many_arguments,
    dead_code,
    reason = "the test seam plus its cadence; the integration tests compile this worker standalone"
)]
pub(crate) fn search_with_progress_interval(
    service: &dyn FindService,
    locale: Option<&dyn LocaleService>,
    request: &FindRequest,
    cancel: &Cancellation,
    emit: &mut dyn FnMut(FindUpdate) -> bool,
    location: &CurrentDirectory,
    accepted_at: SystemTime,
    progress_interval: Duration,
) -> FindSummary {
    search(
        service,
        None,
        locale,
        request,
        cancel,
        emit,
        location,
        accepted_at,
        progress_interval,
    )
}

/// `search_with_location` that also searches inside the archives it finds when the
/// request asks for it and `archives` can open them.
#[allow(
    clippy::too_many_arguments,
    dead_code,
    reason = "the production seam with its archive provider; test copies of this worker may not call it"
)]
pub(crate) fn search_with_archives(
    service: &dyn FindService,
    archives: Option<&dyn ArchiveSearch>,
    locale: Option<&dyn LocaleService>,
    request: &FindRequest,
    cancel: &Cancellation,
    emit: &mut dyn FnMut(FindUpdate) -> bool,
    location: &CurrentDirectory,
    accepted_at: SystemTime,
) -> FindSummary {
    search(
        service,
        archives,
        locale,
        request,
        cancel,
        emit,
        location,
        accepted_at,
        PROGRESS_INTERVAL,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "the shared body of the seams above"
)]
fn search(
    service: &dyn FindService,
    archives: Option<&dyn ArchiveSearch>,
    locale: Option<&dyn LocaleService>,
    request: &FindRequest,
    cancel: &Cancellation,
    emit: &mut dyn FnMut(FindUpdate) -> bool,
    location: &CurrentDirectory,
    accepted_at: SystemTime,
    progress_interval: Duration,
) -> FindSummary {
    let mut work = Work {
        request,
        cancel,
        emit,
        locale,
        progress: FindProgress::default(),
        content_budget: content::ContentBudget::new(request.limits.max_content_bytes),
        budgets: Vec::new(),
        diagnostics: Vec::new(),
        issues_reported: 0,
        retained: 0,
        batch: Vec::new(),
        cancelled: false,
        failed: false,
        last_progress: Instant::now(),
        progress_interval,
        archives_reported: false,
    };
    if cancel.is_cancelled() {
        work.cancelled = true;
        return work.finish();
    }
    if let Err(error) = request.validate() {
        work.failed = true;
        work.error(find_error(
            Path::new(""),
            io::ErrorKind::InvalidInput,
            error,
        ));
        return work.finish();
    }
    let filter = match predicate::Predicate::new(request) {
        Ok(filter) => filter,
        Err(error) => {
            work.failed = true;
            work.error(find_error(
                Path::new(""),
                io::ErrorKind::InvalidInput,
                &error,
            ));
            return work.finish();
        }
    };
    let mut content = match request
        .content
        .as_ref()
        .map(|query| content::PreparedContent::new(query, service.legacy_code_page()))
        .transpose()
    {
        Ok(content) => content,
        Err(message) => {
            work.failed = true;
            work.error(find_error(
                Path::new(""),
                io::ErrorKind::InvalidInput,
                &message,
            ));
            return work.finish();
        }
    };
    if !(work.emit)(FindUpdate::Started) {
        work.cancelled = true;
        return work.finish();
    }
    let mut candidates = duplicates::Candidates::default();
    let searched = searched_roots(&request.roots);
    let admits = |entry: &FindEntry| admitted(&filter, request.modified_within, accepted_at, entry);
    // The search's share of the disk gate (Options › General › Disk I/O concurrency).
    let io = disk_io::DiskIo::for_roots(service, &request.roots);
    // Content readers: none without a content query or on a single processor.
    let reader_contents = match &request.content {
        Some(query) => (0..readers::count(io.as_ref()))
            .map(|_| content::PreparedContent::new(query, service.legacy_code_page()))
            .collect::<Result<Vec<_>, _>>()
            .unwrap_or_default(),
        None => Vec::new(),
    };
    std::thread::scope(|scope| {
        let listers = listings::Listers::start(
            scope,
            request.recursive,
            request.limits.max_depth,
            io.clone(),
            cancel,
            file_check(request, accepted_at),
        );
        let mut readers = (!reader_contents.is_empty()).then(|| {
            readers::Readers::start(
                scope,
                reader_contents,
                request.limits,
                &work.content_budget,
                io.as_ref(),
                cancel,
            )
        });
        // Whether an outcome settled in order ended the search: the files after it
        // are dropped unread, as one thread would never have reached them.
        let mut ended = false;
        // Settles every file handed to the readers before an event of the traversal
        // itself (a failure, a budget, a result), so the order is the traversal's.
        macro_rules! settle_earlier {
            ($roots:lifetime) => {
                if !settle_reads(
                    readers.as_mut(),
                    true,
                    location,
                    &mut work,
                    &admits,
                    &mut candidates,
                ) {
                    ended = true;
                    break $roots;
                }
            };
        }
        'roots: for (root, searched) in request.roots.iter().zip(searched) {
            if work.stopped() {
                break;
            }
            settle_earlier!('roots);
            if !location.set(root) {
                work.budget(FindBudget::RetainedBytes);
                break;
            }
            let source = match service.open_find_source(root, cancel) {
                Ok(source) if source.entry().kind == EntryKind::Directory => source,
                Ok(_) => {
                    work.error(find_error(
                        root,
                        io::ErrorKind::InvalidInput,
                        "Find starting locations must be ordinary directories.",
                    ));
                    continue;
                }
                Err(error) => {
                    work.error(error);
                    continue;
                }
            };
            // A root inside another is still checked (a missing one is reported) but
            // walked only as part of the other.
            if !searched {
                continue;
            }
            let root_cost = entry_cost(source.entry());
            if !work.reserve(root_cost) {
                break;
            }
            let mut stack = vec![(listers.folder(source, 0), root_cost)];
            work.progress.directories = work.progress.directories.saturating_add(1);
            while !stack.is_empty() {
                if work.stopped() {
                    break 'roots;
                }
                let next = match stack.last_mut() {
                    Some((source, _)) => {
                        if !location.set(&source.entry().path) {
                            settle_earlier!('roots);
                            work.budget(FindBudget::RetainedBytes);
                            break 'roots;
                        }
                        source.next(cancel)
                    }
                    None => break,
                };
                let child = match next {
                    Ok(Some(child)) => child,
                    Ok(None) => {
                        if let Some((_, cost)) = stack.pop() {
                            work.retained -= cost;
                        }
                        continue;
                    }
                    Err(error) => {
                        settle_earlier!('roots);
                        work.error(error);
                        if let Some((_, cost)) = stack.pop() {
                            work.retained -= cost;
                        }
                        continue;
                    }
                };
                if !work.visit_node() {
                    break 'roots;
                }
                // A file's opening and revalidation, when a lister made them.
                let (mut source, mut checked) = match child {
                    listings::Walked::Folder(folder) => (Node::Folder(folder), None),
                    listings::Walked::Child(FindChild::Entry(source), checked) => {
                        (Node::Other(source), checked)
                    }
                    listings::Walked::Child(FindChild::Skipped { reason, .. }, _) => {
                        match reason {
                            FindSkipReason::Link => {
                                work.progress.skipped_links =
                                    work.progress.skipped_links.saturating_add(1)
                            }
                            FindSkipReason::Special => {
                                work.progress.skipped_special =
                                    work.progress.skipped_special.saturating_add(1)
                            }
                            FindSkipReason::MountBoundary => {
                                work.progress.skipped_mounts =
                                    work.progress.skipped_mounts.saturating_add(1)
                            }
                        }
                        work.progress_if_due();
                        continue;
                    }
                    listings::Walked::Child(FindChild::Failed(error), _) => {
                        settle_earlier!('roots);
                        work.error(error);
                        work.progress_if_due();
                        continue;
                    }
                };
                let file = match source.get().entry().kind {
                    EntryKind::Directory => {
                        work.progress.directories = work.progress.directories.saturating_add(1);
                        false
                    }
                    EntryKind::File => {
                        work.progress.files = work.progress.files.saturating_add(1);
                        true
                    }
                    _ => {
                        settle_earlier!('roots);
                        work.error(find_error(
                            &source.get().entry().path,
                            io::ErrorKind::Unsupported,
                            "Find provider returned a non-ordinary object.",
                        ));
                        continue;
                    }
                };
                if file
                    && filter
                        .needs_opened_file(source.get().entry(), request.modified_within.is_some())
                    && let Err(error) = checked
                        .as_mut()
                        .and_then(|checked| checked.pinned.take())
                        .unwrap_or_else(|| source.get_mut().pin(cancel))
                {
                    if cancel.is_cancelled() {
                        work.cancelled = true;
                        break 'roots;
                    }
                    settle_earlier!('roots);
                    work.error(error);
                    work.progress_if_due();
                    continue;
                }
                // Duplicates and content are properties of files alone.
                let matches = admits(source.get().entry())
                    && (file || !(request.duplicates || content.is_some()));
                // Search inside archives: the members of an archive file, whether or
                // not the archive itself matched.
                let archive = request.archives
                    && !request.duplicates
                    && file
                    && archive::eligible(source.get().entry());
                if matches
                    && !archive
                    && let Some(readers) = &mut readers
                {
                    while readers.full()
                        && let Some(read) = readers.next(true, location)
                    {
                        if !settle(
                            read.source.as_ref(),
                            read.outcome,
                            read.revalidated,
                            &mut work,
                            &admits,
                            &mut candidates,
                        ) {
                            ended = true;
                            break 'roots;
                        }
                    }
                    readers.submit(source.into_source());
                    if !settle_reads(
                        Some(readers),
                        false,
                        location,
                        &mut work,
                        &admits,
                        &mut candidates,
                    ) {
                        ended = true;
                        break 'roots;
                    }
                    work.progress_if_due();
                    continue;
                }
                if matches || archive {
                    settle_earlier!('roots);
                }
                let (outcome, revalidated) = match &mut content {
                    // A content match was revalidated after its content was read.
                    Some(content) if matches => {
                        // Read here, without readers, under a disk slot.
                        let outcome = disk_io::with_slot(io.as_ref(), cancel, || {
                            content.matches(
                                source.get_mut(),
                                request.limits,
                                &work.content_budget,
                                cancel,
                            )
                        })
                        .unwrap_or(ContentMatch::Cancelled);
                        let revalidated =
                            matches!(outcome, ContentMatch::Match(true)).then_some(Ok(()));
                        (outcome, revalidated)
                    }
                    _ => (
                        ContentMatch::Match(matches),
                        checked.and_then(|checked| checked.revalidated),
                    ),
                };
                if !settle(
                    source.get(),
                    outcome,
                    revalidated,
                    &mut work,
                    &admits,
                    &mut candidates,
                ) {
                    break 'roots;
                }
                if archive {
                    let searched = match archives {
                        Some(archives) => archive::search(
                            archives,
                            source.get_mut(),
                            stack.len(),
                            &filter,
                            &mut content,
                            &mut work,
                            accepted_at,
                        ),
                        None => {
                            work.archives_unavailable();
                            true
                        }
                    };
                    if !searched {
                        break 'roots;
                    }
                }
                if request.recursive && !file {
                    if stack.len() >= request.limits.max_depth {
                        settle_earlier!('roots);
                        work.budget(FindBudget::Depth);
                    } else if source.get().entry().identity.is_known()
                        && stack.iter().any(|(ancestor, _)| {
                            ancestor.entry().identity == source.get().entry().identity
                        })
                    {
                        settle_earlier!('roots);
                        work.error(find_error(
                            &source.get().entry().path,
                            io::ErrorKind::InvalidData,
                            "Find refused a directory identity cycle.",
                        ));
                    } else {
                        let cost = entry_cost(source.get().entry());
                        if !work.reserve(cost) {
                            break 'roots;
                        }
                        let folder = match source {
                            Node::Folder(folder) => folder,
                            Node::Other(source) => listers.folder(source, stack.len()),
                        };
                        stack.push((folder, cost));
                    }
                }
                work.progress_if_due();
            }
        }
        // The files read before the traversal stopped (a node or memory limit, the
        // last root) settle as they would have one by one; after a cancellation or
        // an outcome that ended the search they are dropped.
        if !ended && !work.stopped() {
            settle_reads(
                readers.as_mut(),
                true,
                location,
                &mut work,
                &admits,
                &mut candidates,
            );
        }
    });
    if request.duplicates && !work.stopped() {
        candidates.examine(service, io.as_ref(), &mut work, location);
    }
    work.finish()
}

/// A child the walk reached: a subfolder it may enter, or any other child.
enum Node {
    Folder(Box<listings::Listing>),
    Other(Box<dyn FindSource>),
}
impl Node {
    fn get(&self) -> &dyn FindSource {
        match self {
            Self::Folder(folder) => folder.as_ref(),
            Self::Other(source) => source.as_ref(),
        }
    }
    fn get_mut(&mut self) -> &mut dyn FindSource {
        match self {
            Self::Folder(folder) => folder.as_mut(),
            Self::Other(source) => source.as_mut(),
        }
    }
    fn into_source(self) -> Box<dyn FindSource> {
        match self {
            Self::Folder(folder) => folder,
            Self::Other(source) => source,
        }
    }
}

/// Whether a node's facts admit it: the name or expression and Modified within.
fn admitted(
    filter: &predicate::Predicate,
    modified_within: Option<Duration>,
    accepted_at: SystemTime,
    entry: &FindEntry,
) -> bool {
    filter.matches(entry)
        && modified_within.is_none_or(|maximum| {
            entry.metadata.modified.is_some_and(|modified| {
                accepted_at
                    .duration_since(modified)
                    .is_ok_and(|age| age <= maximum)
            })
        })
}

/// The walk's checks of a file without a content query, for the listers to make as the
/// walk would: the opening that matching needs, then the revalidation of a match that is
/// not an archive searched inside. A search with a content query reads its matches on the
/// content readers instead.
fn file_check(request: &FindRequest, accepted_at: SystemTime) -> Option<listings::Check> {
    if request.content.is_some() {
        return None;
    }
    let filter = predicate::Predicate::new(request).ok()?;
    let modified_within = request.modified_within;
    let archives = request.archives && !request.duplicates;
    Some(Arc::new(
        move |source: &mut dyn FindSource, cancel: &Cancellation| {
            let pinned = filter
                .needs_opened_file(source.entry(), modified_within.is_some())
                .then(|| source.pin(cancel));
            if matches!(pinned, Some(Err(_))) {
                return listings::Checked {
                    pinned,
                    revalidated: None,
                };
            }
            let entry = source.entry();
            let revalidated = (admitted(&filter, modified_within, accepted_at, entry)
                && !(archives && archive::eligible(entry)))
            .then(|| source.revalidate(cancel));
            listings::Checked {
                pinned,
                revalidated,
            }
        },
    ))
}

/// Settles one file after its content check (`Match(admitted)` without one): a
/// match is revalidated, unless its reader did, then published or collected as a
/// duplicate candidate. False when the search must end.
fn settle(
    source: &dyn FindSource,
    outcome: ContentMatch,
    revalidated: Option<Result<(), FsError>>,
    work: &mut Work<'_>,
    admits: &dyn Fn(&FindEntry) -> bool,
    candidates: &mut duplicates::Candidates,
) -> bool {
    match work.content_verdict(outcome) {
        Some(true) => {}
        Some(false) => return true,
        None => return false,
    }
    // A file the provider described by its directory record is opened by this
    // revalidation; its own facts must match too.
    match revalidated.unwrap_or_else(|| source.revalidate(work.cancel)) {
        Ok(()) if !admits(source.entry()) => true,
        // Candidates stay unformatted; a published group formats the copies it
        // publishes.
        Ok(()) if work.request.duplicates => candidates.collect(source.entry(), work),
        Ok(()) => {
            let entry = work.localized(source.entry());
            work.publish(entry, None)
        }
        Err(error) => {
            work.error(error);
            true
        }
    }
}

/// Settles the readers' outcomes in traversal order: those already read, or every
/// outstanding one when `all`. False when the search must end.
fn settle_reads(
    readers: Option<&mut readers::Readers>,
    all: bool,
    location: &CurrentDirectory,
    work: &mut Work<'_>,
    admits: &dyn Fn(&FindEntry) -> bool,
    candidates: &mut duplicates::Candidates,
) -> bool {
    let Some(readers) = readers else {
        return true;
    };
    while let Some(read) = readers.next(all, location) {
        if !settle(
            read.source.as_ref(),
            read.outcome,
            read.revalidated,
            work,
            admits,
            candidates,
        ) {
            return false;
        }
    }
    true
}

pub(crate) fn validate_result(
    service: &dyn FindService,
    captured: &FindEntry,
    cancel: &Cancellation,
) -> Result<FindEntry, FsError> {
    let source = service.open_find_source(&captured.path, cancel)?;
    if !source.entry().matches_capture_except_change_time(captured) {
        return Err(find_error(
            &captured.path,
            io::ErrorKind::InvalidData,
            "Find result identity or revision changed; search again.",
        ));
    }
    source.revalidate(cancel)?;
    Ok(source.entry().clone())
}

/// Fills a missing localized modification time of a Find entry, as panel
/// listings do (`localize_metadata`).
pub(crate) fn localize(entry: &mut FindEntry, locale: Option<&dyn LocaleService>) {
    localize_metadata(&mut entry.metadata, locale);
}

/// The engine's one fill-when-absent rule for localized modification times, used by
/// listings, archive and transfer timestamps and Find results (lib.rs re-exports it
/// as `crate::localize_metadata`). It lives here because tests compile this worker
/// standalone. A time the provider formatted is kept; without a locale the UI shows
/// its labelled UTC fallback.
pub(crate) fn localize_metadata(metadata: &mut EntryMetadata, locale: Option<&dyn LocaleService>) {
    if metadata.localized_modified.is_none()
        && let (Some(locale), Some(modified)) = (locale, metadata.modified)
    {
        metadata.localized_modified = locale.format_datetime(modified);
    }
}

struct Work<'a> {
    request: &'a FindRequest,
    cancel: &'a Cancellation,
    emit: &'a mut dyn FnMut(FindUpdate) -> bool,
    locale: Option<&'a dyn LocaleService>,
    progress: FindProgress,
    /// The content bytes read, shared with the content readers; `progress` copies it
    /// when it is published.
    content_budget: content::ContentBudget,
    budgets: Vec<FindBudget>,
    diagnostics: Vec<FsError>,
    /// How many of `diagnostics` an `Issues` update has published.
    issues_reported: usize,
    retained: usize,
    batch: Vec<Arc<FindResult>>,
    cancelled: bool,
    failed: bool,
    last_progress: Instant,
    progress_interval: Duration,
    /// Search inside archives was requested without an archive provider; said once.
    archives_reported: bool,
}
impl Work<'_> {
    /// Native traversal and archive members share an optional scan-count budget.
    fn visit_node(&mut self) -> bool {
        let maximum = self.request.limits.max_nodes;
        if maximum != 0 && self.progress.examined >= maximum {
            self.budget(FindBudget::Nodes);
            return false;
        }
        self.progress.examined = self.progress.examined.saturating_add(1);
        true
    }

    /// Charges and batches one result. False when the search must end (result
    /// or memory limit, or the receiver stopped).
    fn publish(&mut self, entry: FindEntry, archive: Option<Arc<FindArchiveMember>>) -> bool {
        if self.progress.results >= self.request.limits.max_results as u64 {
            self.budget(FindBudget::Results);
            return false;
        }
        let member = archive.as_ref().map_or(0, |member| {
            size_of::<FindArchiveMember>()
                + entry_cost(&member.container)
                + member.name.len()
                + member
                    .folder
                    .components
                    .iter()
                    .map(|part| part.len() + size_of::<Vec<u8>>())
                    .sum::<usize>()
                + member.folder.source_version.len()
                + member.folder.provider.len()
        });
        if !self.reserve(
            entry_cost(&entry)
                + member
                + size_of::<FindResult>()
                + 2 * size_of::<Arc<FindResult>>(),
        ) {
            return false;
        }
        self.progress.results += 1;
        self.batch.push(Arc::new(FindResult {
            id: FindResultId(self.progress.results),
            entry,
            duplicate_group: None,
            duplicate_group_size: 0,
            archive,
        }));
        !(self.batch.len() == FIND_BATCH_SIZE && !self.flush())
    }
    fn archives_unavailable(&mut self) {
        if !self.archives_reported {
            self.archives_reported = true;
            self.error(find_error(
                Path::new(""),
                io::ErrorKind::Unsupported,
                "Search inside archives is unavailable: no archive provider is installed.",
            ));
        }
    }
    /// A published copy of a result or duplicate group member with its localized
    /// time. Nodes that never match and candidates that join no group are not
    /// formatted: a name search over a million nodes formats only its results.
    fn localized(&self, entry: &FindEntry) -> FindEntry {
        let mut entry = entry.clone();
        localize(&mut entry, self.locale);
        entry
    }
    /// A content check's verdict: whether the file matched, or None when the search
    /// was cancelled. A limited file is counted and a failed one reported.
    fn content_verdict(&mut self, outcome: ContentMatch) -> Option<bool> {
        match outcome {
            ContentMatch::Match(matches) => Some(matches),
            ContentMatch::Limited(budget) => {
                self.progress.limited_files = self.progress.limited_files.saturating_add(1);
                self.budget(budget);
                Some(false)
            }
            ContentMatch::Failed(error) => {
                self.error(error);
                Some(false)
            }
            ContentMatch::Cancelled => {
                self.cancelled = true;
                None
            }
        }
    }
    fn stopped(&mut self) -> bool {
        self.cancelled |= self.cancel.is_cancelled();
        self.cancelled
    }
    fn budget(&mut self, budget: FindBudget) {
        if !self.budgets.contains(&budget) {
            self.budgets.push(budget);
        }
    }
    fn reserve(&mut self, bytes: usize) -> bool {
        match self.retained.checked_add(bytes) {
            Some(total) if total <= self.request.limits.max_retained_bytes => {
                self.retained = total;
                true
            }
            _ => {
                self.budget(FindBudget::RetainedBytes);
                false
            }
        }
    }
    fn error(&mut self, error: FsError) {
        if self.cancel.is_cancelled() {
            self.cancelled = true;
            return;
        }
        self.progress.errors = self.progress.errors.saturating_add(1);
        if self.diagnostics.len() < MAX_FIND_DIAGNOSTICS {
            let cost = size_of::<FsError>()
                + error.path.as_os_str().as_encoded_bytes().len()
                + error.message.len();
            if self.reserve(cost) {
                self.diagnostics.push(error);
            }
        }
    }
    fn flush(&mut self) -> bool {
        if self.batch.is_empty() {
            return true;
        }
        let batch = std::mem::take(&mut self.batch).into();
        if !(self.emit)(FindUpdate::Batch(batch)) {
            self.cancelled = true;
            return false;
        }
        true
    }
    fn progress_if_due(&mut self) {
        if self.last_progress.elapsed() >= self.progress_interval {
            self.report_progress();
            self.last_progress = Instant::now();
        }
    }
    /// Publishes the partial batch (a sparse search shows its matches while traversal
    /// continues), the failures sampled since the last report, then the counts. False,
    /// with the search cancelled, when the receiver stopped.
    fn report_progress(&mut self) -> bool {
        if !self.flush() {
            return false;
        }
        if self.issues_reported < self.diagnostics.len() {
            let issues: Arc<[FsError]> = self.diagnostics[self.issues_reported..].into();
            self.issues_reported = self.diagnostics.len();
            if !(self.emit)(FindUpdate::Issues(issues)) {
                self.cancelled = true;
                return false;
            }
        }
        self.progress.content_bytes = self.content_budget.used();
        if !(self.emit)(FindUpdate::Progress(self.progress.clone())) {
            self.cancelled = true;
            return false;
        }
        true
    }
    fn finish(mut self) -> FindSummary {
        self.stopped();
        // Stop retains every match already found and revalidated: the controller
        // still accepts this generation's final batch after cancellation, while
        // Close, restart and shutdown reject it.
        self.flush();
        self.progress.content_bytes = self.content_budget.used();
        let completion = if self.cancelled {
            FindCompletion::Cancelled
        } else if self.failed {
            FindCompletion::Failed
        } else if self.progress.errors != 0 || !self.budgets.is_empty() {
            FindCompletion::Incomplete
        } else {
            FindCompletion::Completed
        };
        FindSummary {
            completion,
            progress: self.progress,
            reached_budgets: self.budgets,
            diagnostics: self.diagnostics,
        }
    }
}
fn entry_cost(entry: &FindEntry) -> usize {
    size_of::<FindEntry>()
        + entry.path.as_os_str().as_encoded_bytes().len()
        + entry
            .metadata
            .localized_modified
            .as_ref()
            .map_or(0, |date| date.date.len() + date.time.len())
}

/// Which roots to walk: a root equal to or inside another root is not walked on its own,
/// because the other root's walk lists it (the first of equal roots is walked). Paths compare by
/// their components, without case on Windows, so `C:\Data` and `c:\data\Logs` are one
/// tree. Duplicate mode counts native identities once anyway; without this, every file
/// under an overlap would be listed twice.
fn searched_roots(roots: &[std::path::PathBuf]) -> Vec<bool> {
    let names = |path: &std::path::Path| -> Vec<String> {
        path.components()
            .map(|component| {
                let name = component.as_os_str().to_string_lossy();
                if cfg!(windows) {
                    name.to_lowercase()
                } else {
                    name.into_owned()
                }
            })
            .collect()
    };
    let named: Vec<Vec<String>> = roots.iter().map(|root| names(root)).collect();
    named
        .iter()
        .enumerate()
        .map(|(index, root)| {
            !named.iter().enumerate().any(|(other, wider)| {
                other != index
                    && root.starts_with(wider)
                    && (root.len() > wider.len() || other < index)
            })
        })
        .collect()
}

#[cfg(test)]
mod searched_roots_tests {
    use super::searched_roots;
    use std::path::PathBuf;

    #[test]
    fn a_root_inside_or_equal_to_another_is_walked_once() {
        let base = std::env::temp_dir().join("data");
        let roots = [
            base.join("logs"),
            base.clone(),
            base.clone(),
            base.join("logs").join("old"),
            std::env::temp_dir().join("datum"),
        ];
        assert_eq!(
            searched_roots(&roots),
            [false, true, false, false, true],
            "only the widest tree and a sibling whose name merely starts alike"
        );
        if cfg!(windows) {
            let upper = PathBuf::from(base.to_string_lossy().to_uppercase());
            assert_eq!(searched_roots(&[upper, base.join("x")]), [true, false]);
        }
    }
}
