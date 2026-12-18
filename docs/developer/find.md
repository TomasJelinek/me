# Recursive Find service and UI

The source implementation exposes Masks, Regex and typed Expression matching,
reusing the panel compilers, metadata semantics and budgets. Results use one
compact aligned row per entry. The mode applies to names and metadata; the
separate content query is literal text or, with **Regular expression**, a bounded
regular expression matched within each line (see
[Content regular expressions](#content-regular-expressions)). **Search inside
archives** also matches archive members, and **Feed to panel** opens the native results
in a virtual folder (see the sections at the end). The design record is
[panel/viewer follow-up requirements](../superpowers/specs/2026-11-07-panel-viewer-followups.md).

`midnight-core::FindService` is an internal Rust backend capability, not a stable
external plugin ABI. Windows and Linux implementations live in separate native
modules. The engine accepts `StartFind`, `SortFind`, `CancelFind`, `CloseFind`,
`ValidateFindResult`, `CaptureFindFile` and explicit `ExecuteFindFile`; the UI only
captures input and displays shared results.

Each of at most four modeless windows owns a monotonic session ID. Every accepted
search increments its generation. Up to two workers stream ordinary batches of at
most 64 stable-ID results through bounded channels; a smaller pending batch is
published with each progress sample (at most every 250 ms), so sparse matches
appear while traversal continues. Duplicate groups publish as
one complete batch, bounded by the 100,000-result limit, so Stop cannot leave half
a group. Presenter and controller both
reject late generations. Stop retains results: the final partial batch found
before the worker observed Stop is still published for the same generation, and
the retained results receive one automatic sort in the current header order.
Close releases the session, and host shutdown closes the windows. Queue rejection never pretends cancellation
or close succeeded. Large result allocations are reclaimed on backend workers.

Event order of a generation: `Finished` is its last search event (no `Started`,
`Batch`, `Progress` or `CurrentDirectory` follows it), but the session's sort task
still answers the automatic sort after Stop and later header sorts, so `Sorted` or
`SortFailed` can arrive after `Finished`. Every send checks the owning generation
under the session lock, so once the engine accepts a newer `StartFind` or a
`CloseFind` it sends nothing more for the old generation. Events sent before that
stay queued in the bounded output channel and can reach the UI after it requested
the new generation; consumers drop them by session and generation, as the presenter
does. `find_actor::cancellation_under_backpressure_*` holds such an order event in
a one-slot channel while generation 2 starts.

Find remembers its physical window size and position across sessions. Restoring
placement fits it to an available display; Wayland controls absolute position.
Moving and resizing are saved after a short pause and closing captures the final
bounds. Settings writes run through the existing backend worker.

The filename field starts with the latest accepted mask. Its dropdown lists up
to 30 recent unique masks, newest first; choosing one edits the query without
starting a search. Rejected search admission does not change history.

There is no default limit on the number of examined native entries or archive
members. A search retains at most 100,000 results. The existing retained-memory,
folder-depth and content-read budgets still apply and report an incomplete
search when reached, so long paths can reach the memory budget before the result
cap. Backend callers may request an explicit nonzero scan-count budget;
`FindLimits.max_nodes = 0` means unlimited. The found count describes retained
results. The progress summary includes it once. When the summary is clipped or
replaced by the feed-to-panel message, a separate label keeps the count visible.

Replaced row-model order owners enter a small interior-mutable retirement queue:
refresh already holds a shared presenter borrow, so it must not request a mutable
presenter borrow while notifying Slint. The normal `take_retired` handoff drains
that queue for worker disposal, including streamed reorder and search restart.

Roots retain raw native `PathBuf`s independently of their display text. The
Search folders dropdown lists at most 16 roots, each with a checkbox: only ticked
roots enter `StartFind`, and Find with none ticked is refused before the backend
queue. Unticked roots still count toward the 16-root and 1 MiB request bounds. A ticked
root that is the same path as another or lies inside another (compared without case on
Windows) is checked like any root, so a missing one is still reported, but not walked on
its own: the other root's walk lists it, so no file appears twice.
The equally wide **Add** and **Remove** buttons show icons and sit beside Search folders.
On a wide window their outer edges align with the match-mode selector above, which
reserves room for **Expression** at the current font size. Add opens a one-line entry for a typed
absolute path (Enter or OK) with Browse…, which sends `PickPath` for a native
directory bound to that Find session; a late or foreign chooser answer is only
retired, and closing the window cancels an open chooser first. Adding a listed
path ticks it instead of duplicating it. Either way the host reports the row
(`root-added`), and the window chooses that folder, closes the entry and moves
the focus to Search folders; a refused path keeps the entry open with its
error. A narrow window puts Browse… and OK under the typed path. The dropdown
fits the room below or above the picker and scrolls the highlighted folder into
view. Remove removes the folder chosen by clicking its name in the dropdown. Unchanged paths never round-trip through a
lossy text editor, so names that cannot be typed keep their original native path. Masks and Regex use their existing filename compiler; Expression
uses captured native name/kind/size/time/attribute facts and preserves unknown
metadata semantics. A nonmatching directory is still traversed. Patterns are
bounded non-executable input. In Masks mode Find searches a mask typed as plain text,
one without `*`, `?` and a dot, as `*text*` (`FilterMasks::containing_plain_text`,
compiled by `CompiledFilter::for_find`): `report` finds `Q3 report.pdf`, included and
excluded masks alike, while `*.rs`, `a?c` and `notes.txt` keep their exact meaning and
panel filters and Select by mask never change. The field keeps what was typed; a note
beside Match name case names what is searched ("Pattern: *dist*").
Content is decoded incrementally through a 64 KiB read buffer
(`find_text_decoder.rs`), and no file fails for its encoding. A BOM selects UTF-8 or
UTF-16 little/big endian; otherwise the first 64 KiB (or the whole shorter file) are
sniffed: valid UTF-8, including a sequence cut only by the end of that window, reads as
UTF-8, and anything else, binary data included, reads as the legacy code page for the
whole file. The legacy code page is the one chosen in the picker at the right end of
the content options, below them where the captions would otherwise wrap
(`code-page-below`; `FindContentQuery::legacy_code_page`, one of
`FIND_LEGACY_CODE_PAGES`), or by default (System code page) the system ANSI code page
on Windows (`GetACP`) and the one of the locale's language on Linux (`LC_ALL`,
`LC_CTYPE`, `LANG`: Czech and the other Central European languages 1250, Cyrillic 1251,
and so on). The Windows pages 874 and 1250 to 1258, the DOS pages 437, 852 and 866,
KOI8-R (20866) and ISO 8859-2 (28592) are generated tables (`find_legacy_text.rs`),
undefined bytes read as the C1 control of their value, and every other system page,
double-byte East Asian pages included, reads as 1252. A byte that breaks UTF-8 after the sniffed window is
read through the legacy table on its own, so the text around it is still searched, and
broken UTF-16 surrogates or an odd last byte read as U+FFFD. Plain substring matching, the default, case-folds the text
(ASCII in reused storage) and searches it with the standard library's substring
search, carrying the end of each chunk so a match across chunks is found; optional
whole-word matching follows each scalar through a KMP automaton and checks both
surrounding word boundaries (`midnight_core::word_character`, shared by every Find),
including Unicode combining marks/connectors and case-fold expansions. The compiled
query and read/decoder workspace are reused across files. A found match never skips
native revision checks.

The files whose content a native search reads are opened, read, matched and (when
they match) revalidated by content readers (`find_content_readers.rs`): as many scoped
threads as the Disk I/O concurrency lets read at once (one per processor at most, none on
a single processor, one where each read runs alone; see below), each with its own
compiled query and buffers, at most four queued files each. The traversal goes on
while they read, and their outcomes settle on the search thread in traversal order:
results, their ids, the result limit, failures and budgets are those of one thread
reading each file in turn. Before the traversal records a failure or budget of its
own, or searches inside an archive (whose members are read on the search thread),
the files before it settle first; after an outcome that ends the search the later
files are dropped unread. While the search waits for a file, the scanning line shows
that file's folder. A panic in a provider or the matcher fails that file alone.
The content budget is one counter shared by the readers, archive members and
duplicate comparison: a reader takes a chunk's bytes before reading and gives back
what it did not use, so concurrent reads never exceed it. Measured in the
[content speed record](../verification/2026-12-06-find-content-speed.md): a content
search over 20,000 small files took about a fifth of the time it took with one reader.
Each file is opened once for its content (`FindSource::pin_for_content`): on Windows a
file whose directory record shows an ordinary file is opened relative to its folder with
read access and the sequential-scan hint, instead of an attribute open and a second open
for the first read; a reparse point (cloud placeholder, deduplicated file) or a file the
account may not read takes both opens, so such a file is read through its filter or
reported as before. After reading, a file that did not match is checked through the
handle that read it (`FindSource::verify_read`: the same object at the same revision),
and only a match is revalidated by its path, once, before it is published.

Folders are listed ahead of the traversal (`find_listings.rs`). The traversal stays one
thread walking depth first, and each folder hands it the same children, failures and end
in the same order as its own listing, so results, their ids, counts, the Find Log,
budgets and Stop behave as when the traversal lists every folder itself. Lister threads
(as many as content readers; none on a single processor or without Subfolders)
read a folder's children in batches of at most 64 and hand each child over as soon as it
is read, so a listing that stalls (a slow network folder) never holds back the children
read before it. The folder the traversal is in goes to an idle lister first; when every
lister is busy, the traversal reads it itself, one child at a time as before. The
subfolders read from a folder are offered to the listers in the order the traversal will
reach them (the deepest folder's first), at most 32 at once, and the scanning line shows
the folder the traversal waits for. A search without a content query also has the
listers make the traversal's own checks of each file they read: the opening that a
Modified within or a metadata expression needs, then the revalidation of a match (not of
an archive searched inside); the traversal uses those outcomes in its order, so a name
search with many results opens them on the listers too, and publishes each as it reaches
it, as before. The read-ahead holds at most 512 children (with their open handles) and
8 MiB of their paths across a search and never ends one: at that bound a lister ends its
batch early. Stop cancels the listers with the search, and a folder the traversal never
reached is closed unlisted. Opening and listing a folder (on Windows with a check of its
path binding) costs far more than matching its names, so over many small folders a name
search spent most of its time there, one folder after another. Measured in the
[Find name speed record](../verification/2026-12-07-find-name-speed.md): over 200,000
files in 20,221 folders on Windows, name searches took 2.3 to 2.7 times less time.

The search's reads share the process-wide disk gate, the Disk I/O concurrency of
Options › General ([contract](disk-operations.md), `find_disk_io.rs`). The provider
reports each starting folder's storage (`FindService::storage`; native services ask
`StorageService::storage_kind`, other providers report none and take no share). When all
are on a confirmed local SSD the search reads beside other disk work (`Shared`) and
starts as many listers and readers as the limit, at most one per processor; on any other
storage each read runs alone (`Exclusive`) and it starts one of each. A lister holds a
slot for one batch, taken before it takes the folder so the traversal can take back a
folder whose lister still waits; a reader holds one for one file; the traversal holds one
while it reads a child, a file's content or a duplicate candidate itself. No thread holds
a slot while it waits for another thread of the search, so a search never waits for
itself, and Stop ends a wait at once. The limit is read when the search starts.
Measured in the [disk limit record](../verification/2026-12-10-find-disk-io-limit.md):
on a local SSD with 20 processors, a content search at the Automatic limit (4) takes 1.3
to 1.4 times as long as at 8 (the eight readers a search used before it shared the gate);
a name search takes the same time at either.

On Linux a chosen location may be reached through symbolic links in its ancestors
(merged-/usr `/lib`, a folder entered through a directory link); procfs magic
links are refused and the location itself must not be a link. On Linux a
directory's visible binding is checked once when its enumeration starts, so
entries created, removed or renamed inside it during the search do not end its
traversal; directory results stay valid while their contents change, and each
result is still revalidated by its own path, identity and (for files) revision.

A file's revision is compared without its change time (VIEW-05, as viewers do):
Windows compares the volume and file ID, size, LastWriteTime, CreationTime and
attributes (without the cloud-state ones), Linux the device and inode, size, mtime
(seconds and nanoseconds) and mode, so a chmod is still a change. A ChangeTime or
ctime that moved alone counts as unchanged: endpoint protection attaches extended
attributes to a file within a second of its first read, Find's own reads included,
and on Linux xattr, chown and link-count changes move the ctime. This applies to
every revalidation of a captured file (`FindEntry::matches_capture_except_change_time`):
before and after reading content, before a result is published, the archive file
after it is opened for Search inside archives, duplicate candidates when they are
hashed, and results reopened for an action. A "Find object identity or revision
changed" diagnostic names each fact that differed. Decided limit, as for viewers: a
same-length rewrite that restores the modification time is not detected.
See the [backend design](../superpowers/specs/2026-11-07-recursive-find-design.md)
for budgets, skipped mount/link policy, revisions and sampled diagnostics.

Modified-within accepts a positive whole number of minutes, hours or days (at most
366 days). The backend freezes the reference time when accepting the request,
before waiting for a worker. A captured modification time matches the inclusive
interval from that time minus the chosen age through that time. Future and
unavailable modification times do not match; a long scan does not move the cutoff.
This predicate combines with name, metadata expression and content filtering.

Duplicate mode considers only eligible regular files and counts each native
identity once, so repeated/overlapping roots and hard-link aliases do not create
false duplicate groups. Names and extensions may differ. It first removes
singleton size buckets, then hashes candidates with SHA-256 and compares complete
byte streams within each equal-size/hash bucket. Binary and empty files are
supported. Each comparison reopens and validates both captured identities and
revisions; all members are validated again before publication. A failed comparison
or changed representative discards that digest bucket, reports an incomplete
search, and cannot leave an earlier pair presented as verified duplicates. These
are live validated reads, not a filesystem snapshot or exclusion of other writers.

Duplicate candidates have a separate 100,000-entry ceiling and share the 64 MiB
retained-memory budget with directory frames, diagnostics and results. Candidate
vector/hash capacity, path ownership, comparison/group scratch and result
ownership are charged before retention. Hashing and comparison use two reusable
64 KiB buffers, never whole-file allocations or one open handle per candidate.
Every actual read counts against the shared 16 GiB content budget; each file is
limited to 1 GiB. All limits can be lowered. A group that exceeds remaining result
capacity is omitted as a whole with an explicit limit; later (larger-size) groups
that still fit are compared and published. Group size describes the
eligible identities discovered by this search, whose incomplete status remains
visible when traversal or resource limits omit part of the requested scope.
Duplicate results use the same explicit navigation, View, Edit and Open actions as
ordinary results, with no original/redundant-file or reclaimable-space designation
and no automatic deletion.

`files.find` defaults to Ctrl+F and Alt+F7 and appears in the configurable command catalogue.
An existing explicit Alt+F7 assignment takes precedence over this new default;
the magnifier and configurable action remain available without resetting settings.
The magnifier opens a movable native window; both panels remain usable. Lazy
Slint row models format only requested rows. Form drafts stay in their own window
and are not reset when progress or another panel changes. Presentation revisions
avoid repeatedly formatting unchanged diagnostics during ordinary panel input.

The separate scanning line shows the current native directory, or current file
while hashing/comparing duplicates, above the count progress. Scanning, hashing
and comparison phases expose candidate/group/read-byte counts. A worker updates a
single raw-path slot before opening a root, enumerating a directory or processing
a duplicate candidate. The async controller samples it at most four times per
second even while native directory/content I/O is blocked. The slot has a 1 MiB
resource bound; no path is truncated or used as an operation target. Status
samples skip a full output queue, and generation/cancellation guards prevent old
searches from reviving after Stop, completion, restart or Close.

Result modification times use the native date and time format of panel
listings. The search worker fills a missing localized time through the engine
locale once when it retains an ordinary result or publishes a duplicate group,
so a duplicate candidate that joins no group, or whose group the result limit
omits, is not formatted. A group is formatted before its strings are charged, so
the one group that the retained-bytes budget refuses, which ends the search, is
formatted without being shown. Go to file formats the validated entry it reports
the same way. A time the provider already formatted is kept; the native Windows
and Linux providers format none, so examined nodes that never match cost no locale
call. Without an engine locale, an unformatted time shows the labelled UTC fallback.

Name, Extension, Path, Size and Modified headers toggle ascending/descending
sorting. Text keys use the same captured engine locale as panels; numeric sizes
and native timestamps are compared directly, with unknown values last in both
directions. A list fed to a panel orders its folder rows under Size by their
finished calculated totals (`FindFeedProjectionRequest::folder_sizes`, from
`FolderSize::sort_bytes`; a native folder length is never used), without grouping
folders, and projects again when its folder-size calculation ends. Extension uses the panel Type semantics: directories first, missing
extensions last in either direction, native locale keys with raw fallback, then
ascending locale filename and raw filename ties. Missing locale keys stay after
keyed text in either direction. Dotfiles without an extension and explicit empty
extensions retain the same distinction as panel entries. Native raw paths/IDs
finish deterministic ties; unrepresentable names stay raw.
Duplicate groups stay adjacent under every column sort: the first member in the
selected sort order positions the group, and members follow that same order.
Immutable group numbers/counts stay attached to rows when ordering changes.
One fixed, coalescing backend sort task per session prepares keys, bounded to
16 MiB aggregate and 4 MiB per key. Keys prepared for a generation and column are
reused by its later re-sorts, so a streaming search derives native locale keys
only for new results. The 100,000-result authority remains in discovery
order for revalidation. A separate immutable ID permutation and inverse index
lets the UI preserve the selected stable ID in constant time during reorder,
including newly streamed tails. Stale generation/revision/count orders are
discarded, and a failed sort retains the previous visible order with an error.
Extension and secondary filename keys share the aggregate key budget; sorting
and native locale calls remain entirely on the backend worker.
Narrow windows horizontally scroll the aligned columns; Close stays separate
from the scrolling actions. Stop retains results for subsequent read-only use.
Every result column (Name, Extension, Path, Size, Modified and, for identical
files, the group column) resizes by dragging the separator after its header; the
widths are kept by that Find window for its session, and a separator drag never
sorts. Path also takes the list's spare width, and a drag of its separator
starts from that shown width. Only header cells carry separators; result rows
just keep the 10 px gap. The Help icon at the bottom left (or F1) covers the results
with examples for the chosen mode, a guide to search options and result actions, and takes the
keyboard focus, so result keys never act on hidden rows; Escape, F1 or Close
help returns the focus to the results. Clicking an example puts it in the query
without searching, and Find closes the help. The examples also take the keyboard: Tab
reaches them after Close help, Up, Down, Home and End move between them (stopping at
the ends), Enter or Space uses the focused one as a click does, and the focused
example shows a 2 px focus frame (`ui/find-help.slint`). Escape first closes the help or the
Add entry, and only then the window.

Go to file sends retained session/generation/result IDs, not authority reconstructed
from displayed paths. The backend reopens and validates identity/revision. The UI
checks the pending token/generation again and navigates the originating panel to
the containing directory with a wanted cursor, and brings the main window in front of
the Find window with that panel focused (`FindState::reveal_focus`, taken once by the
window refresh; a Find window is a working tool that Windows does not keep above the
main window). This is read-only navigation; it does not execute or edit the found
file. The separate View, Edit and Open controls
request `CaptureFindFile` with the retained session/generation/result IDs. The
capture preserves the exact native result and provider, and rejects directories,
changed identity/revision and obsolete sessions. A navigation validation receipt
never authorizes one of these actions.

View uses the configured `files.view` binding (F3 by default), with
`files.view-basic` (Alt+F3) selecting the ordinary plain-text viewer. Edit uses the
configured `files.edit` binding (F4). Hints and keyboard resolution use the current
shortcut settings. These shortcuts operate while the result list has focus.
Open is an explicit button and may execute a program through its system association.
Enter and double-click retain Go to file behavior. View, Edit and Open of a folder
show it in the panel, as Go to file does, so the buttons and the context menu offer
them for folders too; archive members open from their archive (Go to file) only. No
Find action automatically deletes a file or interprets a displayed path as native
authority.

The viewer of a result starts with the search's containing text in its Find bar, with
Find's "Case sensitive" and "Whole words", so F3 there finds the first match at once, as
in Open Salamander. `start_find` keeps the text per search (`FindSession::viewer_query`),
`take_find_viewer` hands it out with the viewer, and the application seeds the viewer
manager with it (`Presenter::take_viewer_query`, `ViewerWindows::seed_query`) before
opening the window. A regular expression is not handed out: the viewer searches for
literal text only. Results fed to a panel carry no query; their viewers start with the
session's last search like any panel's.

The viewer backend validates the capability before and after capture through the
installed native filesystem provider and matches its captured stable identity and
revision. `FindViewer` pairs the focused capture with the visible result IDs at
launch. The worker resolves native files through the same session and generation,
skipping folders and archive members. The viewer keeps its usual 8 MiB window
around the focused result. Previous and Next capture each file on demand, even on
a return visit, so a restart or Close revokes further navigation. Insert and Select
mark the currently viewed file in the originating search. Native Open/Edit
validate immediately before launch on the existing desktop workers, reuse the
ordinary launch/process limits and pass the captured raw path as a literal target.
External applications still consume a live native pathname: validation is not an
atomic filesystem snapshot and cannot prevent namespace substitution after that
check or edits by another writer. The existing platform launch limits remain.

Sixteen retained action captures share the startup-reserved engine retirement
domain. Each capture holds its admission permit until actual worker disposal,
including stale replies, failed launches and runtime shutdown. The existing
16-request validation queue admits capture requests too; two backend workers
validate concurrently, so one unresponsive network open cannot stall the actions
of every Find window. Stop retains file action availability; accepted restart,
Close and shutdown invalidate obsolete generations and cancel their queued
validations' cooperative provider checks. UI generation/token checks and cancellation prevent a late
capture from opening a different search result. Queue rejection leaves a visible
retryable error. See the [action verification](../verification/2026-11-12-find-actions.md).

On Windows only name-surrogate reparse points (symbolic links, junctions, mount
points) are skipped as links. Cloud Files/OneDrive placeholders, deduplicated and
WOF-compressed entries are searched as ordinary files and directories; their content
is read through the filesystem filter, so a content or duplicate search downloads
online-only placeholders it has to read. A directory's identity binding is
revalidated after each native enumeration batch that read entries, before any of them is
handed out. The directory itself was opened relative to its revalidated parent (or by its
path, as a starting folder), so an empty directory and the end of a listing need no check
of their own: a folder of one batch is checked once, where it was checked three times
before 0.7.9. Entries created, removed or renamed inside it meanwhile do not abort its
enumeration, because a directory's revision carries no content state. Each result is still revalidated
before publication.

On Windows a file child is described from its directory record (name, size, times and
attributes) and opened only when the search needs the object: a match to revalidate and
publish, content to read, a duplicate candidate to hash. It is then opened as every
child was before, relative to its pinned parent and without following a link; from then
on its facts are the opened file's own, the query is checked against them again, and a
file replaced since its folder was read by a folder, a link or an object on another
volume is reported as changed. A record's name and kind are always current, but its
size, times and attributes can lag behind the file's own, so a file is opened before it
is matched only when its name and kind leave it a possible match and the search tests
more than them: Modified within, or an advanced filter that tests a size, a time or
attributes. Files whose names and kinds rule them out are never opened (nor reported
when they cannot be, as a page file cannot), so a name search costs about a directory
read plus one open per result (a search for a name that matches nothing over 20,221
entries: 27 ms, 363 ms when every file was opened; see the
[Find speed record](../verification/2026-12-02-find-speed.md)). Folders are still opened
to be walked.

Current scope is native Windows/Linux roots; archive members are searched only with
Search inside archives (below). Other providers, BOM-less
UTF-16, hex content queries and automatic file execution are not enabled. System file activation requires the explicit Open action. Unsupported content, access errors and reached budgets produce
an explicit incomplete result, counts and the Find Log; no silent complete claim. An
error appears as red text with an error icon, and the status line under the
results summarizes progress ("Incomplete · click for Find Log"); clicking either opens
the **Find Log** (below). There is no separate Details button. A window shorter than 360 px with text larger than
20 px shows the status in the query area instead, pinned to its last line so that it
is in view whatever the query area scrolls to, except while a search runs: the query
area is then hidden, so the status stays under the results. The scrolled query form
starts at the top of the query area and ends above that status line, so the line covers
no control of the form.

The footer shows its actions through `DialogFooter`'s fitted actions (see the
[dialog ergonomics](dialog-ergonomics.md)): every action is a button, 8 px from the
next, and where their captions do not fit beside Close they show their glyphs alone,
with their captions in their tooltips: Copy details first, then Open, Edit, View and Go
to file, then Find or Stop (stop's glyph, not Close's cross), and last Close. There is no
More… menu. The minimum window width fits Help beside all the footer glyphs. It is
326 px at the default Desktop font and adjusts to the control sizes. In a narrower
window imposed by the desktop, Help can move to a second row. Help is never wider than
the footer's glyph-only buttons, which keep their size at any font, so with 32 px text
it still fits beside them at 320 px. At 1000 px every action shows its caption. Only in a
footer narrower than every glyph do the actions of rank 1 and up leave the row (the
dialog ergonomics list the steps). Copy details copies the status, the counts and the
Find Log's messages with their details.

### Find Log

The Find Log is a window of its own (`ui/find-log-window.slint`, `src/find_log.rs`), one
per Find window, opened from the status or error line or from the "!" icon that the
status line shows in front of its progress text from the first message on, while the
search runs and after it. It closes on its own (Close, Escape, the title bar), which returns to its
Find window and leaves the search as it is; closing the Find window closes it too.
Under "Messages generated during searching:" it lists, in a Type, Text and File or
Directory table, each failure the search reported (`FindUpdate::Issues` while it
runs, the summary's diagnostics once it finishes, at most `MAX_FIND_DIAGNOSTICS` =
100), a line for the errors counted beyond those, each limit reached and the window's
own error. A failure reads as what failed and why ("Error reading directory: Access is
denied. (os error 5)"); the box under the list shows the chosen message's full system
message, path and operation, and a line the search's counts. **Focus** (Enter, double
click) shows the message's file or folder in the panel that opened the Find
(`Presenter::reveal_find_path`, read-only navigation to its folder with the cursor on
it; for a member of a searched archive, which has no native folder, the archive in its
folder) and brings the main window to the front; **Copy** (Ctrl+C) copies the counts and
every message with its details. The messages show in the order they arose until a
click on a column heading (`ui/sort-heading.slint`) sorts them by Type, Text or File or
Directory; another click turns the direction. `find_log.rs` sorts them (text in reading
order, `column_sort::text`), keeps the chosen message chosen by its place among the
messages, and places messages that arrive later in the sorted order. Each column
resizes at the grip after its heading (`ui/column-grip.slint`); File or Directory also
takes the spare width, and a wider table scrolls horizontally with its headings. Opened
from its Find window, which has the keyboard then, the log takes the keyboard
(`DialogHost::create_tool_from`). Like its Find
window, it follows the main window's theme and fonts, also while the search is idle.
The engine flushes the failures sampled since the last progress sample with each sample (at most every 250 ms), so the log fills while the
search runs. Salamander's Ignore… (a list of paths a search skips) has no counterpart
yet.

Tests cover blocked I/O, sorting, Stop before a sort and header geometry, and
software-window pointer, key and geometry checks on Windows and Linux (the mode
chooser, populated rows, all five headers and minimum-size views); software tests do
not establish native desktop or GPU behaviour. The backend tests cover relative
minute/hour intervals, future/unknown times, same-size unequal content, binary and
empty duplicates, hard links and overlapping roots, group-preserving sort, 70-member
atomic publication, Stop/publication boundaries and explicit budgets, with native
Windows fixtures for contents, hard links and modification times and simulated read
denial, short reads, substituted captures, equal-hash/unequal comparison streams and
late representative changes. Dated evidence: the
[refactor record](../verification/2026-11-08-find-refactor.md), the
[crash and extension record](../verification/2026-11-08-find-crash-extension.md) and
the [operations record](../verification/2026-11-10-operations-find.md).

## Selecting several results

The result list selects several results at once, with the conventions of the Checksums
results list; both use the shared model in `crates/midnight-ui/src/list_selection.rs`.
A click selects one result and makes it the cursor and the anchor; Ctrl+click toggles a
result; Shift+click selects the range from the anchor to the clicked result, replacing the
selection (Ctrl+Shift+click adds the range). Up/Down, Page Up/Down, Home and End move the
cursor and select the result they reach; with Shift they select the range from the anchor,
with Ctrl they move the cursor alone. Space toggles the cursor's result, Insert toggles it
and moves the cursor down, Ctrl+A selects every result shown and Ctrl+D none (the cursor
stays). Ctrl+Space is not bound. Selected rows look as in a panel, through the theme tokens:
`Theme.selected-background` and `Theme.selected-text` with a `Theme.selected-edge` square at
the left (7 px, 9 px in touch density); the cursor's row has a 3 px `Theme.cursor-edge`
stroke and a 1 px `Theme.cursor-edge` frame, and `Theme.cursor-background` when it is not
selected. Every row reports its selected state to accessibility
(`accessible-item-selected`), and an accessible activation selects the row as a click does.

The presenter keeps the selection by result identity (`FindSession::selection`; a result's
slot is its ID minus one, its index in `FindSession::results`), as one bit per result, so a
lookup is one bit test. Results that stream in arrive unselected, a re-sort moves the
selected rows without changing what is selected, and a new search clears the selection,
cursor and anchor. The window does not put the marks into the formatted result rows: a
separate `[bool]` model (`Marks` in `find_windows.rs`) answers each visible row from the
selection, and every selection change notifies it once (`ModelNotify::reset`), whatever its
size, so Select all and a range re-read only the visible rows' marks and never format a row
again. Selection changes refresh the Find windows only, not the whole application. The
status line adds how many results are selected and the size of their files ("· 3 selected
· 12 B"; folders count without a size).

Each action uses the cursor and selection as follows.

- **Ctrl+C** copies the full paths of the selection that holds the cursor's row, else of
  that row. The **context menu** (right click, Shift+F10 or the Menu key) offers Go to file,
  View, Edit, Open, Copy names, Copy full paths, Copy row details (the columns separated by
  tabs, the identical-files group first in a duplicate search), Delete, Permanently
  delete, Select all and Deselect all. Copy and both delete actions show the number
  of selected results when more than one is selected. Both delete actions are disabled
  while a Delete or Feed to panel is pending or when any selected result is an archive
  member. A right click on a row outside the
  selection selects that row alone first, so the menu acts on what is shown selected.
  Copies use the raw names and paths, one line per result in the order shown, built in one
  pass over the shown order.
- **View** (F3, Alt+F3), **Edit** (F4), **Open** and **Go to file** (Enter, double click)
  act on the cursor's row only, as F3, F4 and Enter act on the focused file in a panel with
  several selected files; the menu's versions act on the row it opened on.
- **Feed to panel** feeds every result, as before. When the selection is more than the
  cursor's row, the selected results arrive marked in the panel's list, so F5 and F6 (the
  Copy/Move dialog counting the marked results: "Copy 3 files (12.4 MiB) to:"), F8 and
  Shift+F8 (the Delete confirmation naming the count), the clipboard and Properties act
  on them there. A
  selection that only follows the cursor marks nothing; the list's cursor starts on the
  Find's cursor result either way.
- **F8**, **Delete** (`files.trash`) and the menu's Delete action request the Trash.
  **Shift+F8**, **Shift+Delete** (`files.delete`) and the menu's **Permanently delete**
  action request permanent deletion.
  Both modes prepare the selected native files and folders, falling back to the
  cursor only for an empty selection. An archive member refuses
  the entire request. Find and Feed to panel share `CapturedPathsDelete` and the
  main window's confirmation. A successful Delete removes the targets and their
  descendants from the originating results. The discovery slots stay stable, with
  removed slots excluded from later sorts, viewer launches and Feed to panel.
  Cancellation or a failed operation leaves the snapshot intact. A new search
  detaches the old operation from the window.
- Copy and Move go through Feed to panel. Dragging starts in the panel once the
  results are there.

Two ignored measurement tests, `find_selection_measures_100k_results` and
`find_window_marks_measure_100k_results` (run with `--ignored`), time the selection with
100,000 results, the current result cap. In a Windows release build, best of
five: a click 1 µs; Ctrl+A 1.4 ms; a Shift+click range over every result 1.4 ms; a
Ctrl+click in a full selection 1.1 ms (the status line's byte total is summed again);
100,000 mark lookups 89 µs; after Ctrl+A or such a range, the one notification and
re-reading a visible page of 40 marks 1.6–1.7 ms in all (formatting those 40 rows takes
48 µs and is not repeated); copying 100,000 full paths 21 ms and their row details
37 ms.

Presenter checks track selection by identity as results arrive and move during
sorting. They cover clicks and ranges, Space, Insert, Ctrl+A, Ctrl+D, menu actions,
copying a selection or the row acted on, carrying marks into Feed to panel and
deleting exactly those results. The mark model checks for one notification per
change. Window tests use the real presenter for pointer and keyboard input,
accessible state, the status line, Ctrl+C, the menu and Feed to panel. They check
that every theme distinguishes selected rows from the cursor row.

Footer checks cover whole, evenly spaced buttons and their fallback to icons at
320×200, 560×420 and 1000×620 in both densities, including a 32 px font at 320×200.
They also cover Help beside the actions at minimum width and the fallback in even
narrower windows.

## Content regular expressions

**Regular expression**, beside Match case and Whole words under Containing text,
turns the content query into a regular expression (`FindContentQuery::regex`). It
uses the workspace's `regex` crate through
`midnight-platform-common::content_pattern::LinePattern`, with the panel filter's
bounds: a 2 MiB compiled-program and lazy-DFA ceiling, nesting depth 64 and the
4096-byte query limit; matching is linear in the searched text. The pattern is
compiled once per search on the worker. An invalid pattern ends the search as
Failed with "Invalid content regular expression: …" and the library's explanation
(with a caret under the offending part) in the Find Log that the red status line
opens.

The decoded text (UTF-8, BOM-marked UTF-16 or the legacy code page) is split into lines like grep: each line
is matched on its own, a trailing carriage return is not part of the line, the empty
remainder after a final newline is no line, and a match never spans lines. Only one
line is retained; a line longer than 1 MiB is matched in 1 MiB windows that overlap
by 4 KiB, so a match longer than the overlap that crosses a window edge can be
missed. A window's edge is never taken for the line's start or end or for a word
boundary: each window after the first keeps the character before it as context, and a
match that reaches a window's end (where the line goes on) counts only when the next
window finds it again. Match case switches case-insensitive matching (Unicode simple case folding)
off; Whole words requires a word boundary on both sides of the match (the pattern is
validated alone first, then wrapped as `\b(?:pattern)\b`). The per-file and total
content budgets, revalidation and encoding rules are those of literal content
search.

## Search inside archives

**Search inside archives** (More options) also matches the members of archives that
the walk meets: files with a built-in archive suffix (ZIP, 7z, TAR and its
compressed forms, GZIP, XZ, BZIP2, Zstandard) for which an installed archive plugin
is available. Each archive gets its own provider session on the search worker,
opened from the native capture (`find_installed_archives.rs`; the plugin catalogue is
discovered once, on first use), searched, and released on the same worker; panels
and viewers never share these sessions. The plugin host counts them in an allowance of
their own (`Mount::open_for_search`): at most two at once, since at most two searches
traverse at once and each opens one archive at a time, beside the 15 archives that
panels, tabs and viewers may have open and the three archives inside archives. So Find
searches inside archives while both panels show archives, and a running search never
makes a panel refuse one. The archive file itself is revalidated after opening, so a
replaced file is not searched; a change time that moved alone (endpoint protection
tagging the archive on its first read) is accepted, as for every Find revision. Members are matched like native
entries: name masks or regex, metadata expressions (kind, size, the archive's time
when it carries a time zone), Modified within, and content streamed through the
provider in the content reader's chunks. Identical files searches native files only;
the option is disabled with it. Subfolders limits recursion into ordinary folders only:
an archive found in a searched folder is searched completely, its member folders
included, whatever Subfolders says, while with Subfolders off an archive in an ordinary
subfolder is not reached.

Find sets no limit of its own on archives: every archive the walk meets is opened,
however large, and every member is examined, until the search ends or Stop. The
search's budgets (`FindLimits`) apply to members as to native entries: members count
as visited entries, folder levels inside an archive count against the depth limit
(`FindLimits::max_depth` bounds the whole walk: an archive's root folder is one level
below the folder that holds the archive, and an archive whose root would be deeper
than the limit is not opened),
folders waiting to be listed count against retained memory like native directory
frames, and the result, memory and content budgets are shared with the native walk.
Neither the bundled archive plugin, the plugin host nor the engine (Find, panels,
copy-out and folder sizes alike) limits how many members an archive has or a folder
lists, or how long their names are: the host pages through every folder, and only
the worker's 1 GiB of memory, the most the worker SDK grants, bounds an archive's
index (about nine million TAR, two million 7z or one and a half million ZIP members;
see the [archive worker](../../plugins/midnight-fs-archive/README.md)). A version 1 plugin
keeps its legacy limits, including sources of up to 64 MiB. An archive or folder
that cannot be opened or listed, for example one that needs more memory than its
worker has, is reported in the details, and the search goes on.

Stop reaches the provider's work through the search's cancellation, so it stays
prompt inside a huge archive: it ends the opening of an archive (when the worker
indexes the whole archive, reading all of a TAR or compressed stream) by ending its
worker, a listing between pages, and the staging of a member for its content at the
worker's next staging checkpoint (protocol 3; older plugins finish that member
first). The walk checks Stop before each folder and member. A stalled provider is
stopped by the plugin host's own watchdog. Nested archives (an archive inside an
archive) are not opened. Without an archive provider (no plugin, or a host without
archive capture) the first archive met adds "Search inside archives is unavailable"
to the details once, and the search is Incomplete rather than silently complete.

A member result (`FindResult::archive`) shows the archive's path joined with the
member's names in the Path column, each raw name appended as one more name (an
absolute, drive-prefixed or `..` name never replaces or leaves the archive's path, as in
an archive panel); that joined path is presentation only and is
never used as a native target. Its `FindArchiveMember` holds the provider address of
the member's folder, the member's raw name and the archive file's captured identity.
Go to file revalidates the archive file (identity and revision) on a backend worker,
then opens the folder in the panel that started the Find through the ordinary
archive navigation (`ArchiveAction::List` of that address, which reopens the archive
at the searched revision) and puts the cursor on the member once the listing
arrives. Leaving the archive returns to the folder the panel showed before. View,
Edit and Open are disabled for members, and a capture request for one is refused
with "An archive member opens from its archive"; view or copy members from the
archive panel. Archive search has unit and integration coverage with a fake provider
session, including 1,001 archives
and an archive with over 100,000 members searched completely, waiting folders charged
to retained memory, and Stop while a slow provider opens, lists or stages a member;
the acceptance scenario `find_archives` searches many and large archives through the
installed archive plugin, and `tools_find_results` checks the explained "unavailable"
outcome without one ([Find record](acceptance/find.md)). The plugin host's tests list a folder of 100,001 members across
pages, the plugin's tests open ZIP, TAR and 7z archives of 100,001 members, and an
ignored host test (`real_sandboxed_worker_lists_archives_of_millions_of_members`)
lists generated archives of millions of members through the sandboxed worker.

## Feed to panel

After a search stops or finishes, **Feed to panel** opens a temporary virtual
folder in the panel that launched Find and closes the Find window. The **Virtual**
label, search roots and **Back to folder** button occupy the path bar. The tab
retains its native location. From the list itself Backspace, Alt+Left, toolbar
Back and parent or root commands discard the results and return there, even
when history is empty. A Find window stays open if its panel has since entered
an archive or Network Neighborhood. Return to a native folder to feed it.

Opening a result directory or using Go to file moves the snapshot into the
pending navigation. Failure restores the list. Success inserts a temporary
**Search results** step into that tab's Back menu. Back, Alt+Left, Backspace
or opening the parent row in the visited folder restores the same session,
including marks, cursor, sort, view and filter. The worker refreshes captured
paths on return. Forward revisits the folder. Switching tabs or feeding a new
list retires the snapshot. Each pane retains at most one. A virtual location
cannot be bookmarked and never enters saved tabs or panel preferences.

The folder contains the distinct native files and directories in Find order.
The cursor and explicit selection follow the Find results. A single implicit
cursor selection arrives unmarked. The status counts omitted archive members.
Native paths remain the addresses of the entries. Equal names in different
directories stay distinct. The Folder column shows their parents in Detailed
view and the row tooltip identifies the parent in any view.

Initial entry conversion, deduplication and directory indexing run on a cancellable
backend worker. The existing panel stays visible until preparation completes and
the source Find session accepts Close. A newer feed request, restarted search or
panel navigation discards obsolete preparation. A busy command queue keeps the
Find window open and retries admission.

The file panel shares its row model, view picker, selection rectangle, keyboard
navigation, resizable columns and scrolling across Detailed, Brief and Thumbnails.
Thumbnail requests use the original paths and respect network preview settings.
Enter or a double click enters a directory or issues the desktop Open command for
a file, including an archive file. **Show in other panel** navigates the opposite
panel to the parent with the cursor on the result, preserving the source folder,
marks and cursor. A zoomed panel returns to split view. In a compact window the
destination becomes active. **Go to file** or Ctrl+Page Down opens a folder or
reveals a file in its parent in the current panel. Typing searches the displayed names
using the panel's prefix matcher and quick search filter setting. The worker
returns the matching rows and highlight ranges with each projection.

The actions act on the real files through the ordinary backend flows:

- View (F3) and plain view (Alt+F3) open the focused file in the viewer, whose Space
  and Backspace walk the results; Edit (F4) opens the configured editor.
- Copy (F5) and Move (F6) open the ordinary Copy/Move dialog with the marked results
  (or the focused one) as captured native paths, to the other panel's folder.
- Delete (F8, to the Trash) and permanent delete (Shift+F8) enter the ordinary
  captured-Delete confirmation and progress (`CapturedPathsDelete` in
  `midnight-core`). A result inside another marked folder is covered by that folder.
  The mutation service pins each target on a backend worker and refuses one that is
  no longer the kind (or, for a file, the size) the search found. When the delete
  completes without failures, its rows leave the list.
- Copy and Cut to the clipboard and Properties use the marked results' paths.
- **Ctrl+M** opens Make File List on an immutable capture of the marks, or the
  focused result when nothing is marked. Leaving the list or navigating the panel
  cannot change that capture. Completion clears only the unchanged originating
  list's marks.
- **Ctrl+F8** calculates checksums for the same captured targets; a selected
  checksum manifest opens Verify as in an ordinary panel. Compare files accepts
  two marked results, or the focused file from each panel.
- **F2** renames the focused result independently of marks. Attributes/times and
  filename-case edits capture the marked native rows, or focus when unmarked,
  with the existing 256-target bound and confirmation flow. Preparation rechecks
  each captured path, kind and file size. A confirmed rename updates the row
  and paths under a renamed directory. Metadata changes request a refresh.
- Custom commands capture fed paths and marks. Directory variables use the
  focused result's parent; the other panel supplies its native folder, or its
  focused result's parent when it also shows a feed. **Ctrl+Enter** inserts the
  focused absolute path, ensuring it names the result from the command bar's
  working directory; **Ctrl+Shift+P** also inserts that full path.
- Folder sizes measure captured shown folders, or the marked folders when there
  is a selection. A files-only selection never falls back to the hidden folder.
  Results retain the existing partial totals, warnings, cancellation and shared
  storage-admission bounds. As in a panel, Space measures its folder beside that
  scan (`Command::MeasureFindFeedEntry`, up to 64 at once per list): it cancels
  neither the scan nor an earlier Space, and the folder-sizes command starts or
  cancels only the scan.
- Headers and ordinary sort shortcuts sort the results. The optional Attributes
  and File type columns use the panel's attribute bits and type names. The panel filter,
  Show hidden files, and Select/Deselect by mask also act on the list. Matching,
  sorting and index construction run on coalescing backend workers. Captured
  source, view and selection revisions reject late results; newer explicit marks
  supersede a pending mask, including Clear on an empty selection. Commands
  that act on marks wait for the mask to settle. Holding a
  cursor key does not restart a pending sort or filter, and the result puts the
  cursor back on the entry it has reached since, when that entry is still shown.
  Filtered-out source rows remain available when the filter is cleared, while rows
  removed after file changes cannot reappear.

Drag a result or the marked group to a real destination. The backend prepares
the captured native paths. The panel menu also operates on captured paths and
rejects stale targets. Paste into one folder from that folder's menu. The results
root has no single destination for Paste, drops, New file, Create folder or
Compare directories. The toolbar, menus and keyboard never use the underlying
folder as a substitute. Delete accepts at most 4096 targets at once.

Refresh (Ctrl+R) reads the captured paths again, including rows hidden by a filter.
It updates metadata and drops vanished entries or entries that changed kind.
A move requests the same check. New matches require a new search. The backend
checks native paths under the shared I/O budget. The presenter accepts only
the latest request for this view and discards results of cancelled work.

The internal filesystem lives in `midnight-engine/src/search_results.rs`.
`feed_projection.rs` builds the sorted and filtered directory and index.
`presenter/find_feed.rs` owns the temporary panel state and actions.
`find_feed.rs` and `ui/find-feed.slint` connect the search-specific controls
to the normal panel. The key routing in `file_key_bridge::dispatch` also
handles the function bar and remapped shortcuts.
