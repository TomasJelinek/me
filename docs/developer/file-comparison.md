# File comparison and manual input

`Ctrl+Shift+C`, F10's Compare files and the shared toolbar invoke the same comparator.
The action remains available without a file target: it can ask for both inputs.

## Comparator settings

Options › Comparators holds an ordered list of rules that choose, by both basenames,
how a pair is compared: Automatic, the built-in text or image comparison, or a trusted
external program. A comparison session pins the accepted rules when it opens and keeps
them (`routing::select` in `midnight-compare-engine/src/routing.rs`, through the
engine's comparator policy source in `midnight-explorer/src/comparator_external.rs`);
later edits apply to new sessions. Design records: the
[design](../superpowers/specs/2026-11-13-comparator-associations-design.md),
[UI wireframes](../superpowers/specs/2026-11-13-comparator-associations-ui.md) and
[implementation plan](../superpowers/plans/2026-11-13-comparator-associations.md).

1. Open **Options → Comparators**. Add a rule and set **Enable this rule**.
   Disabled rules stay saved and are skipped during matching. Drag a rule's
   six-dot grip to preview its priority. Release to keep the order or press
   Escape to cancel. The selected rule also has move arrows, Duplicate and a
   red remove button. **Alt+Up / Alt+Down** moves the selection.
2. Choose **Wildcards** or **Regex** (a regular expression), then enter the pattern and
   optional case-sensitive setting. Wildcards support `*` and `?`, `;` between
   masks and `|` before exclusions. A regular expression is searched in each
   basename; use `^` and `$` for anchors. **Both basenames must match the same
   rule.** The first enabled matching rule wins.
3. Choose **Automatic**, **Built-in text**, **Built-in image** or
   **External program**. The fixed final **Other regular files → Automatic** row
   handles pairs with no matching override. Automatic uses the current built-in
   decoder assignments, then text for other regular files, and bytes for pairs that
   are not text or not two images (see Byte comparison). This fallback does
   not launch an operating-system file association. Expand **Built-in comparison
   details** to inspect or refresh the formats available in the current session.
   Plugin changes take effect after restart.
4. Select **OK** to validate and save the Options draft. **Cancel**, Escape or
   closing Options discards the draft. Disabled rules must also be valid. New
   comparison sessions use the accepted settings; existing sessions retain the
   settings captured when they opened.

For an external comparator, choose an absolute native executable. Enter **one
literal argument per row**, including a complete `{left}` row and a complete
`{right}` row. Drag a grip to reorder the arguments, or select an argument to
show its move arrows and Duplicate button. Example arguments follow.

| Argument row | Value |
| --- | --- |
| 1 | `--diff` |
| 2 | `{left}` |
| 3 | `{right}` |

Only whole arguments equal to `{left}` or `{right}` are replaced by file paths;
`--left={left}` stays literal. Arguments are not shell-split or appended
automatically. Quotes, spaces and empty rows are literal argument values.
Expand **Argument details** to preview arguments without running the program. An optional
absolute **Working folder** overrides the default executable parent directory.
An external comparator receives a pair of original, mutable native files and may
edit or delete them. A pair that includes an archive member uses built-in
comparison, with Automatic routing when the matching rule names an external
program. A failed explicit external launch is reported instead of silently choosing
a built-in comparator; an unknown launch outcome must be resolved before retrying.

## Pair resolution

`Presenter::file_compare_launch` captures immutable `FileCompareSource` snapshots,
never enumerates selections or accesses files. Two active-panel selections retain
their visible order. Otherwise File A represents the left panel and File B the
right. An explicit opposite selection wins. When there is no opposite selection,
the worker resolves a unique exact basename in the captured visible listing.
Readable archive members retain their mount and member identity. This permits
archive-to-native and archive-to-archive pairs, including same-name matches.
Loading or unstable selections, parent rows, directories and ambiguous matches
leave the corresponding input for the user to choose. Plugin preferences must
be loaded before opening a session so disabled providers cannot be bypassed.

`midnight-compare-engine/src/file_choice.rs` preserves the unambiguous part of a pair
and returns `Output::ChooseFiles(FileChoice)` for everything else. Empty paths mean
unknown inputs. The session stays alive for explicit `Input::Compare([PathBuf; 2])`
or `Input::Browse { side, paths, owner }`. Invalid paths, missing/nonregular files or
comparison errors return the form with both draft inputs intact. An unchanged
archive label retains its captured member. An edited field supplies a native
path, and Browse chooses a native file. The worker treats absolute native paths
literally. Built-in comparison opens both inputs read-only.

**Stepping through a panel's files.** A comparison opened from a plain native listing's
focused file, with nothing selected in the other panel, captures that listing with the
file (`FileCompareSource::Listed`). Once per window the worker orders the listing's
files as the panel shows them and indexes the other panel's shown entries by name
(`file_choice::Steps`); for each comparison it finds the files before and after the
compared one, around the listing's end as the viewer does, that have one ordinary
same-name file in the other panel, and sends both pairs with every frame
(`Frame::adjacent`, `AdjacentPairs`). Space and Backspace (`compare.next-file`,
`compare.previous-file`) send the window's pair as an ordinary `Input::Compare`, so a
step is a new comparison with its own generation; a press while that pair opens is
dropped. The status line explains why stepping is unavailable for an archive
pair, a typed, browsed or selected pair, a tree's root, Find results or a pair
the other panel's selection names. Tests:
`steps_visit_the_listed_files_that_have_a_same_name_file_in_panel_order`
(`file_choice_tests.rs`) and `space_and_backspace_compare_the_panels_next_and_previous_files`
(`midnight-compare-ui` `difference_navigation`).

## Ownership and threading

Production composition supplies `Service::with_native_capture` with the shared
installed-native-filesystem callback used by F3 and thumbnails. Both automatically
resolved and manually supplied native inputs are captured on the comparator
worker. For an archive member the worker reads through the captured mount.
Provider errors return to the input form.
The callback receives live cancellation, checked again before content use. The
session's worker remains busy until an in-flight callback returns after cancellation.
The standalone `Service::new` constructor retains its default capture behavior for
embedding/tests; the application explicitly uses the injected provider constructor.
See [native media verification](../verification/2026-11-08-native-media-capture.md).

The app injects its existing `Arc<dyn PathPickerService>` into `Service`; it also
provides the existing platform-specific `native_path_picker_owner` to the UI.
Windows uses its Common Item Dialog and Linux the desktop file chooser portal.
Only the backend calls these implementations. The comparator permits any number of
sessions, each with one worker and one picker at a time, with bounded input/latest-output
mailboxes (see [Sessions and workers](#sessions-and-workers)). Closing cancels both the comparison and the picker's shared cancellation
token. Normal picker cancellation retains the draft and returns to the form.

The form disables editing, browsing and Compare while a request is pending, but
retains Cancel/native close. This prevents an old picker result overwriting newer
drafts. Selection results cannot be replaced by resize/status traffic: the choice
loop consumes geometry silently until another explicit user request. Retry retains
the latest viewport geometry/revision. Large file/selection cleanup remains on the
worker. The UI stores original PathBuf values separately from lossy display strings;
an unchanged field keeps the exact native bytes/UTF-16. An edited field explicitly
supplies a new Unicode path. No MAX_PATH buffer is introduced.

## Sessions and workers

Through 0.6.0 the service admitted two sessions and refused a third (*Close a comparator
before opening another (maximum two).*). Since the owner's decision of 26 November 2026
nothing counts sessions: `Service::open` never refuses for a count, and
`ComparatorWindows` opens any number of windows. What was bounded by the two sessions
is bounded as follows instead:

- **Workers.** Each session keeps one resident worker for its lifetime, mostly waiting
  for input. The application starts the comparison pool with
  `resident::Owner::start_elastic("midnight-compare", 2)`: two resident threads, and one
  more thread whenever a session finds none waiting; an extra thread ends when it finds
  no work, and shutdown joins every thread. Only a failure to start a thread refuses an
  opening (*A comparison worker thread could not be started. Try again.*;
  `Rejection::ThreadUnavailable`).
- **Heavy work.** Preparing the content (reading and aligning text, starting and
  decoding in the image workers) runs under the service's preparation gate
  (`computing.rs`): at most `COMPUTING` = 2 sessions prepare at once, first come first
  served, as many as the two sessions could before. Opening both files and resolving the
  text font come first, outside the gate, so an open that blocks on an unresponsive share
  holds back no other comparison. The image workers start inside the gate: each may grow
  to its 1 GiB job limit, which is the memory the gate bounds. A session that waits shows
  *Waiting for other comparisons to finish…*, then *Preparing the comparison…* once
  admitted; it stops waiting when it is closed, and when a replacement pair is chosen
  (it then opens the new files and waits in its own turn). The presented comparison
  (scrolling, find, identity and byte scans, image renders) runs outside the gate; byte
  scans and reads still pass the process-wide I/O gate.
- **Memory.** Each open comparison keeps what its files need: up to about 2.5 times its
  two texts (at most 64 MiB each), the byte-view and scan buffers, or two image workers
  (each at most 1 GiB, with at most 256 MiB of decoded RGBA, `MAX_DECODED_BYTES` of the
  published image-viewer API) that live as long as the comparison. Many large
  comparisons open together therefore add up; preparation peaks are bounded by the gate.
- **Comparator policies.** Each session pins the settings generation it opened with; the
  backend store keeps one shared set per distinct pinned generation (16 MiB matcher
  budget each) and drops a set at the next settings save once no session pins it
  ([engine lifetime](engine-lifetime.md#capacity-and-ownership)). A pin reserves no
  cleanup slot.
- **External programs.** A launch holds one of the four shared desktop Open/Edit launch
  permits only while it captures and starts the pair; the started program holds one of
  the eight shared terminal, editor, Custom Command and external-comparison process
  slots until it exits. When those are taken, the launch is refused with the shared
  message and the comparator offers its file form again; the window stays open.

`computing_tests.rs` opens six comparisons at once, holds the admitted preparations and
checks that the next waits, shown as waiting, and starts when one finishes (with the
application's two and with six permits), and that closing a waiting comparison ends it
without opening a file.

## Reading, fonts and input

Text is read in 256 KiB blocks and image sources by the restricted image viewers;
every read is admitted by the process-wide I/O gate. The application installs
`Service::with_storage_hint`, which answers on the worker from the installed native
filesystem's storage kind of each file's folder: only a positively identified local
SSD is admitted as shared I/O, so a long copy cannot hold back such comparisons.
Unknown, rotational and network storage, and a service without a hint, stay
exclusive. Installed image viewers are discovered by the first comparison that needs
them (status *Checking installed image viewers…*) and kept for the service; opening an
image session still revalidates its package. A failed discovery is not kept: text
comparison continues, the failure is shown on the status line and added to the message
of a comparison that then fails (for example two images read as text), and the next
comparison discovers again.

Text must be UTF-8, or UTF-16 with a byte order mark. Tab, line breaks, vertical tab,
form feed (page breaks in sources) and escape (coloured logs) are text; the last three
are shown as the control pictures ␋, ␌ and ␛, and a carriage return that does not end
a line as ␍. The explicit bidirectional embedding,
override and isolate controls (U+202A-U+202E, U+2066-U+2069) are shown as escapes such
as `\u202E`, so neither file can reorder its displayed lines; the diff still compares
the raw lines. NUL and other control characters mark the file as binary.
Text comparison admits files up to 64 MiB, with at most 1,000,000 lines and lines up
to 16 KiB (`crates/midnight-compare-engine/src/text.rs`; the line limit bounds the
shaping of one painted row). A pair it does not admit (binary content, another
encoding, or a limit) is not refused: it is compared as bytes, and the summary names
the reason, for example *File A: not UTF-8 or UTF-16 text (binary or another
encoding); compared as bytes*. A file over 64 MiB is not read as text at all, and a
file whose first 256 KiB hold a control byte is refused after that first block.
Reading a large file reports its progress (*Reading File A: 12 of 30 MiB…*), then
*Matching lines…*; both stop at the next block or alignment step after Escape or Close.

Both files are captured exactly, change time included (see
[content reads](content-reads.md#change-time-drift-view-05)), and every comparison reads
them through one source per side (`ComparedSource` in `revalidation.rs`). A source that
can recover (a native capture of a local or network path) records a witness of each
read: the range and the SHA-256 of the bytes, hashed before the source's lock is taken,
whichever reader asked (text, the byte scan and the visible byte rows, whole-input
verification and the image decoders). A provider source (an archive member, a file read
with authorization) cannot recover and records nothing, and a source stops hashing its
reads once it can no longer recover.

A read or revalidation never recovers by itself, so a reader holding an I/O admission
returns at once. When a revalidation fails, or a read fails and the capture no longer
validates, it leaves a recovery pending; a read error on a capture that still validates
is reported as it is. The recovery captures the path again, outside any admission and
the source's lock; when the fresh capture differs only in the change time (endpoint
protection adding a stream to a fresh file, for example), it reads every witnessed range
again from the fresh capture, each step under an I/O admission of its own. Ranges that
overlap or touch are read once, as one read of up to 256 KiB; a step reads at most
512 KiB in at most four reads, since each read opens the file again. The fresh capture
replaces the current one only when each range holds exactly the bytes read before, and
the read or revalidation is then tried again on it. When the fresh capture itself fails
a read or its last validation while its ranges are checked (its own change time moved
again), the recovery starts over from another capture of the path.
The source keeps reporting the first capture's length, revision bytes and revision ID,
so the text, the byte scan, whole-input verification and the image sessions continue:
everything they derived from is proven unchanged. Bytes that no reader used are not
compared (an image decoder reads only part of some files).

The comparison worker takes one step per turn, only when an admission is free at once,
and takes its inputs between steps: frames, the byte scan and whole-input verification
wait for the recovery, after 250 ms the window shows *File A's change time moved:
checking the bytes compared so far…*, and Close or another pair is taken up at once.
The text read before the first frame recovers in place, waiting for each step's
admission. An image decoder session ends on any failed read or validation, so a drift
during one of its calls recovers in place: beside a read under that read's admission,
and in the session's own checks when it opens and around each render
(`Source::validate`) with an admission per step. The worker checks both
sources before every paint, recovering in its own turns.

A fresh capture is refused, and the comparison reports that a compared file changed,
when its revision differs in more than the change time, when a witnessed range differs or
cannot be read, after four recoveries of one side (a capture that moved while it was
checked counts as one), and when one side has more than
262,144 witnessed ranges (about 64 GiB of scan blocks) or read one range twice with
different bytes
([compare change-time recovery](../verification/2026-12-01-compare-change-time.md)).

The installed fixed-pitch families are scanned on a `comparator-fonts` thread, started
when a text comparison begins reading; the scan reads every installed family and can
take seconds on a loaded machine. At most one scan runs per service: a comparison that
starts while it runs, in either window, waits for the same scan. Before its first frame
a comparison resolves the preferred family (case-insensitive match, else Consolas, else
generic monospace): against the kept catalog when the service has one, otherwise by
checking only those one or two families with the catalog's own name filters and
fixed-pitch test (`midnight_viewer_render::fixed_pitch_family`, one face load per
installed candidate), so even the first comparison of a session paints in the resolved
family at once. The scan leaves its catalog in each waiting session's inbox and queues
a wake, which wakes the worker to publish the chooser list; the chooser stays disabled
(*Loading fonts…*) until then, and the worker does not poll while it waits. The reply
never waits for room in a queue, so a window whose worker is busy with a full queue
cannot delay the other window's chooser list, and it reads its own reply once it has
taken its inputs. Each reply names the request it answers: a late reply to a comparison
that failed before it arrived is dropped and cannot end the next comparison's wait. A
completed catalog is kept for the service. Closing a comparison cancels the scan once no
other comparison waits for it; a cancelled scan keeps no partial catalog. A scan that
fails, or panics, answers every waiting comparison with no catalog: it keeps its family
without a chooser list, and the next comparison scans again. Whole-input identity
verification starts once the first frame has been taken and publishes its verdict in a
new frame, so the chooser list can arrive before, with or after the verdict; every frame
carries the latest verdict and, once it has arrived, the chooser list.

### Text size, line endings, syntax colours and Find

Each window's toolbar has a **Size** field beside the font chooser (8 to 48 logical
pixels, the text viewer's range; in a compact window both are on the second row). The
window sends `Input::FontSize`, and the worker paints text and the Hex view in that
size for this and every later comparison in the window (`Viewport::font_size` in
`worker.rs`; the worker clamps any size it is sent to `MIN_FONT_SIZE`..=`MAX_FONT_SIZE`).
Until a size is chosen, a window opens in the application's UI font size, at least
11 pixels, as before.

A line's ending is drawn as a dimmed symbol after its text: `␍␊` for CRLF and `␊` for
LF; the last line of a file without a final line break has none. The **¶** button
(`Input::LineEndings`) shows every line's ending. With it off, endings show only on a
changed pair whose endings differ, which may be all that differs in the pair; the
inline tint then marks the differing symbol (`TextComparison::formatted_row`, test
`line_endings_show_on_request_and_where_a_changed_pair_differs_only_in_them`). The diff
compares the raw lines either way. Up to 0.7.3 every CRLF line showed `[CRLF]` and a
last line without a break `[no newline]`.

Text is coloured as the Source viewer colours it, by the installed Source viewer plugin
(`midnight.viewer.source`) for the file types its manifest lists (`.rs`, `.py`, `.json`,
`.xml` and others; associations changed in Options › Viewers do not apply here), in
the viewers' role colours (`midnight_core::text_role_color`, which the viewer engine
re-exports as `role_color`). The **{ }** button (`Input::Highlighting`, on by default)
turns the colours off and on. The worker starts the colouring once the window took
the first frame, which never waits for it, and after the inputs sent before it, so a
window opened with the colours off reads nothing (`compare` in `worker.rs`).
A `comparator-syntax` thread then gives each side's decoded text, not the file read
again, to one plugin session (`syntax::DecodedText`, a `ContentSource`) and reads its
pages in order from the start, one request at a time, so that every page carries its
spans. `syntax::map_lines` places the spans on the comparison's lines: the plugin
breaks lines at LF, CRLF and a lone CR and shows the accepted controls as the same
pictures, so a line whose shown text equals the plugin's line takes its spans, and a
line that differs (a lone CR, an escaped bidirectional control) stays plain; spans that
a page boundary split are joined. The colours reach the worker through its inbox
(`Inbox::highlighted`, numbered per comparison so that late colours of a replaced one
are dropped) and repaint the view. A side over 4 MiB stays plain, as does a line with
more than 4,000 coloured spans; a disabled Source viewer, a missing plugin or a plugin
that fails or does not answer in 10 seconds leaves the text plain. In a changed row the
inline tint keeps each glyph's syntax colour (a transparent selection ink, which the
renderer keeps readable on the tint), and every role colour is computed against the
row's own background. Tests: `midnight-compare-engine/src/syntax_tests.rs`; the ignored
`the_installed_source_plugin_colours_every_page_of_the_compared_text` reads 20,000 lines
through the real plugin of a `MIDNIGHT_VIEWER_TEST_INSTALL` installation.

The chosen size, the **¶** state and the **{ }** state are application preferences
(`ViewerPreferences::comparison_font_size`, `comparison_line_endings`,
`comparison_highlighting`), saved when they change
(`ComparatorWindows::set_preference_listener`) and restored after the settings read
(`ComparatorWindows::restore_text`); windows opened later start with them. Settings
schema 47 writes them in `viewer` (`comparison_font_size` once a size was chosen,
`comparison_line_endings: true` only when shown, `comparison_highlighting: false` only
when off); older files read as no size, hidden endings and colours on
(`midnight-platform-common/src/settings/comparison_text_tests.rs`).

The Find bar is the text viewer's (`FindBar` in `crates/midnight-ui/ui/find-bar.slint`):
one row with the field, the current match ("Match 1 of 2 · File A · line 76", elided
where the row is short), Aa, Whole words, Previous, Next and a **×** that closes it; the
**Find** button at the end of the toolbar opens it. Escape does the same as the × while
the bar shows, whatever has the keyboard (the compared text included), and closes the
window once the bar is closed and over image and byte comparisons, which have no bar.
Closing clears the highlighted match and keeps the query, selected when Ctrl+F opens the
bar again; **Clear find text**, the × in the field's end, clears the query
(`OpenWindow::close_find`, `escape`). Changing Aa or Whole words searches the query
again. A step to the next or previous file pair forgets only the match: the query and
the open bar stay, so Enter or F3 searches the new pair from its start. An image pair
hides the bar and keeps the query; choosing a new pair and closing the window clear
both (`OpenWindow::forget_find`, `reset_find`).

### Scrolling text and bytes

Compared text and the hex view scroll as the text viewer does, to the pixel: a wheel
notch glides Chromium's distance on the shared wheel glide, touchpad motion follows the finger
with the shared momentum, and the keys move the text viewer's distances at once (Up and
Down 28 logical pixels, Left and Right 40, Page Up and Page Down the whole view;
`midnight_ui_input::key_scroll`, which the viewer uses too). Options › Appearance ›
Scrolling glide and Scrolling speed apply as everywhere (the comparator runs on the
application's UI thread), and the window reads the system's wheel setting and its wish
for less motion from the host (`ComparatorWindows::set_wheel_setting`,
`set_motion_preference`; the application passes `midnight_ui::system_wheel_setting` and
`system_reduces_motion`) with its first native event and on each focus gain, as the
viewer windows do. One screen per notch moves 87.5 % of the content's height
(`NativeScroll::set_content_page`). Home and End (Ctrl+Home/End), the position bar and
difference navigation jump, as before; the position bar lands on its share of the
rows to the pixel, not on a whole row.

A difference that the comparison opens on or jumps to shows **a third down the view**,
its first row `page_rows / 3` rows below the top (at the top only near the beginning of
the files), so the lines before it give it context; Find centres its match. The view does
not move sideways to a difference: it stays at the left edge, or where it was scrolled
sideways by hand, so the lines' beginnings stay in view (until 0.7.7 it moved to a long
line's edited column). The paint places it, once the page's rows (and, for bytes, the row width) are known
(`TextComparison::jump`, `BinaryComparison::jump_to`). Next and Previous go on from the
difference last jumped to while its first row is in view, so a short scroll does not
bring it back; scrolled out of view, they start from the view's first row as before.
Tests: `a_difference_shows_a_third_down_the_view_and_navigation_goes_on_from_it` and
`jumping_keeps_the_horizontal_position_and_opens_at_the_left_edge` (`text_tests.rs`), `difference_keys_visit_each_region_row_and_wait_for_regions_not_scanned_yet`
(`binary_tests.rs`), and the comparator's `difference_navigation` and `hex_comparison`
tests.

The worker paints a **surface** larger than the view: one view height above and below
and 256 logical pixels beside each pane's view (at most half the pane), cut at the
content's edges, at 768 rows and at 16 megapixels (`midnight-compare-engine`
`scroll_view.rs`). The frame describes it (`Frame::scroll`, `ScrollView`: the view's
position and the farthest one in logical pixels, each pane's view in the surface, the
margins, and the sum of every `Input::Scroll` the worker has taken). The window
(`midnight-compare-ui` `text_view.rs`) shows each pane's clip of the surface
(`source-clip-*` of two `Image`s), one surface pixel per device pixel so text stays sharp,
and moves both clips at once by every wheel glide frame,
touchpad delta and scroll key, within the content's edges: one view moves both panes, so
they cannot drift apart. It sends the worker the scrolling only when the view has moved
past half a margin towards content beyond it, or after it has rested for 50 ms
(`SETTLE`), and before any other input; the worker then paints a surface around the new
place. A frame says how much of the sent scrolling it includes, so presenting it never
moves the view. Should the view reach the end of the margin before the next surface
arrives, it waits there, as the text viewer waits at the end of its prepared strips.
Touchpad momentum reads the shown position only at the text's edges, as in the viewer,
so a wait for a surface is not taken for the end of the text. The text's position is a
row and the part of it above the view (`TextComparison::fraction`); a horizontal scroll
of *n* logical pixels moves *n* × the scale in physical pixels (before, it moved *n*
physical pixels). A content area up to 16 megapixels and 8,192 pixels a side, which a
maximized window on a 4K or 5K display fits, is painted at the window's scale. A larger
one is painted smaller, at a reduced scale (`bounded` in the worker); the frame carries
that scale (`ScrollView::scale`, the window's `view-scale`), and the window then
stretches the panes over the whole content area instead of drawing them one surface
pixel per device pixel, which blurs the text and makes it look bolder (in 0.7.7 this
happened above 4 megapixels). Tests: `large_high_dpi_windows_are_painted_at_their_own_scale`
(`worker_tests.rs`); `wake_tests.rs` checks that the panes cover the content area at
scale 2 in both cases.

Sideways scrolling ends where the widest line ends, one character past it, in the
narrower pane (`TextComparison::horizontal_end`). The four longest lines of each side,
by bytes, are measured with the painted font and size before the first paint, and every
painted row widens the end if it is wider (tabs and wide characters can make a shorter
line wider); a byte comparison ends with its row (`BinaryComparison::horizontal_end`).
Before, the view could move 262,144 physical pixels to the right of every line, and
touchpad momentum carried it there. The frame's horizontal extent is that end, so a
**horizontal scroll bar** shows below the text while a line is wider than the panes.
Text and byte views keep the bar's row whether or not the bar shows, as the viewer does,
so the bar appearing never changes the content's height: no new geometry is sent, and
the vertical `PositionBar`'s `changed height`, which would end its drag, does not fire.
A pair that fits gives up that 18-pixel row. Dragging the bar moves both panes to its
share (`TextView::horizontal_delta`). The vertical bar is the viewer's
`PositionBar`, with the visible share as its thumb. Touchpad momentum reads both edges
of both axes. Each pane's image is drawn at its physical size and at whole physical
pixels: drawn from the canvas's logical size at a fractional position, it was resampled
and the text looked bold and blurred. Tests: `horizontal_scrolling_ends_with_the_widest_line`
(`text_tests.rs`), the hex painting test (`binary_tests.rs`),
`the_horizontal_bar_moves_the_view_to_its_share_without_overshooting` (`text_view.rs`)
and `the_horizontal_bar_moves_the_text_sideways_to_its_share` (`scroll_parity_tests`).

`Input::Lines` (one row) and `Input::Pages` (the rows that were fully visible) remain for
other senders; the window no longer sends them for text or bytes. Images pan by pixels as
before: 24 logical pixels per line key and one viewport per page.

Measured on the real window with its engine and a controlled clock
(`midnight-compare-ui` `scroll_parity_tests`; [record](../verification/2026-11-23-compare-scroll.md)):
the shown offset of every presented frame is within 1 px of the text viewer's for one
notch, five quick notches, a reversal, Scrolling glide Off and Very long, Scrolling speed
Very slow and Very fast, a touchpad flick and its momentum, arrows, Page Down, a
horizontal notch and Right; the position bar lands within 1 px of its share; both panes
show the same pixels during and after a glide. Before, the text moved by whole rows a
frame after each glide step (one notch: four steps of 23 px, ending 8 px short).

Known limits: a new surface is copied into a Slint image on the UI thread when it is
presented (about 7.6 MB for a 900 × 600 window; 12 ms in a debug build), once per half a
margin of travel or at rest rather than on every frame. A view larger than the pixel
budget gets smaller margins, so a fast fling can wait at the margin's end for a surface.

An input that follows a quiet interval is sent to the worker at once. Inputs that
arrive within 16 ms of a sent batch wait and go together, so continuous input reaches
the worker as at most about one batch per display frame; inputs the full session queue
(32 entries, `INPUT_QUEUE`) refuses (`Refused::Full`) are retried every 16 ms until it
takes them. A worker that has stopped after an internal error refuses every input
(`Refused::Stopped`): the window drops what waits for it and arms no timer. The UI
keeps at most 64 waiting inputs. Repeated line, page and scroll steps accumulate. State
inputs (geometry, image mode, font, Fit or Actual pixels, and a file-choice request)
are never dropped: a newer one replaces the queued one of its kind and is queued after
the navigation that preceded it. A full queue therefore always holds navigation (scroll,
line and page steps, seek, difference and zoom), and sheds the oldest such input first.
An idle worker blocks on its input queue instead of polling, also while the font
catalog loads. Before each blocking receive it reads its inbox under the lock that
`Session::close` and the scan's reply also take, so closing the window stops the worker
and a catalog reply reaches it even when the full queue refused the Close input or the
reply's wake: the worker then still has queued inputs to take, and it reads the inbox
again before it blocks.

## Byte comparison (hex view)

A pair is compared as bytes when text comparison does not admit it (above), when
Automatic routing finds an image opposite a file that is not one, or a document (PDF),
and on request: the **Hex** button of a text comparison switches between its lines and
its bytes, and back. The button is checked and disabled for a pair that can only be
compared as bytes. An explicit *Built-in image* rule still reports a pair it cannot
decode instead of comparing bytes, and image pairs keep their image modes.

Both files are shown side by side in rows of offset, hex bytes and characters (`·` for
bytes outside printable ASCII). A row holds 16 bytes when the pane is wide enough, else
8 or 4; resizing keeps the first visible offset. Rows that hold a difference are tinted
like changed text rows, and the differing bytes themselves, in the hex and character
columns, are marked more strongly. A byte differs when the files hold different values
at its offset or only one file is that long, so files of different lengths compare; a
**region** is a maximal run of differing bytes. The summary on the status line gives the
number of differing bytes and regions (or *Bytes identical*), the first difference as hex
and decimal offsets, both sizes and the first visible offset.

The worker scans both captured files from the start, with at most one 256 KiB read of
each file per turn (the native filesystem's largest read) and one non-queuing admission
of the process-wide I/O gate per turn, like whole-input verification. Input is handled
between turns, so the view scrolls while the scan runs; the summary shows *Comparing
bytes… 37%* and the counts found so far, repainted at most every 250 ms. Escape or Close
cancels the scan with the window, and a changed file fails the comparison like any other
read. The tail of the longer file is counted without being read. For a pair compared
only as bytes the completed scan, with both captured revisions validated, is the
whole-input identity verdict (one pass, no second read); the Hex view of a text pair
keeps the text's verdict.

Memory is bounded: the scan holds two 256 KiB blocks, exact 64-bit counts and an index
of region starts for navigation with at most 262,144 eight-byte entries. When a pair has
more regions, the index keeps only starts at least a doubling spacing apart, so nearby
regions share one navigation stop, and the summary says *regions closer than N bytes
share a stop*. Painting reads only the bytes around the painted rows (the surface's rows
and as many again before and after: at most 768 rows of 16 bytes, three times over, so
36 KiB per file) through the I/O gate.

Difference navigation uses the keys and buttons of text comparison: Next and Previous
difference (F7, N, Alt+Down or Alt+Right; Shift+F7, P, Alt+Up or Alt+Left) move to the
next or previous row that starts a region and stop at the first and last one; Alt+Home
and Alt+End go to the first and last region, each shown a third down the view. A region the scan has not reached yet is
shown as soon as it is found (*finding the next difference…*), and Alt+End waits for the
end of the scan. Arrows, Page Up/Down, Ctrl+Home/End, the position bar and the wheel or
touchpad scroll by pixels, as text does ([Scrolling text and bytes](#scrolling-text-and-bytes)). The hex view has no
Find. Tests: `midnight-compare-engine/src/binary_tests.rs`,
`midnight-compare-engine/src/capture_bytes_tests.rs` and
`midnight-compare-ui/tests/hex_comparison.rs`.

## Large text comparison

Lines are interned to integer ids first, so the alignment deadline covers only the
alignment. The optimal (Myers) alignment gets 750 ms. When Myers gives up at that
deadline (many scattered changes in a large file), lines that occur exactly once in each
file and keep their order anchor a second pass (their longest increasing subsequence, as
in patience diff) that runs Myers only between neighbouring anchors, with another
750 ms. A gap Myers gives up on after that, or a pair without such lines, is shown as
one changed block, and the status says that line matching timed out. Whether Myers gave
up decides, not the clock afterwards: an alignment it finished is kept, and a gap it
resolves without a search (one side empty once the common ends are trimmed) stays exact
after the deadline. No pass pairs unequal lines as equal.

Both passes collect consecutive changed lines as one group while they run, at a constant
cost per Myers step. A group that only deletes or only inserts then slides through the
equal lines around it, up and then down as far as they repeat its lines, and joins a
group it reaches, so that a change Myers split reads as one group; a group that changes
both files never moves. Groups move by at most twice the lines of both files in all, so
this stays linear. Collecting, sliding and building the rows all check Escape and Close
between bounded steps. The retained text is one string and a `u32` line end per line for
each file, and 12 bytes per aligned row (`text_align.rs`, tests in `text_align_tests.rs`
and `text_tests.rs`).

The limits of 32 MiB and 1,000,000 lines per file kept the worst case near one second
in an optimized build (two in a debug build) and the peak memory near two and a half
times the texts, as measured with synthetic logs of numbered 70-byte lines. The byte
limit is 64 MiB since the owner's decision of 26 November 2026 (`MAX_BYTES`). The line
limit, which drives the alignment's cost, is unchanged, so a 64 MiB file is admitted
when its lines average 67 bytes or more, and one with more than 1,000,000 lines is
compared as bytes as before. The alignment's time bound therefore still holds; reading
and peak memory follow the bytes, near 320 MiB for a pair at the limit (2.5 × 2 ×
64 MiB; not re-measured). `a_fifty_mib_file_is_compared_as_text` reads and aligns a
50 MiB pair. Larger pairs, which a text view would not make readable, are compared as
bytes with bounded memory. A pathological pair (1,750,000 lines in all, where Myers gives up and the
anchored pass emits about a million operations) aligns in about a second
(`many_changes_between_anchors_align_in_bounded_time`).

## Presentation and tests

The same native comparator window hosts the File A / File B form and the resulting
text, image or byte comparison. It retains main-window placement/size, native resizing/moving,
Escape and the close button. Any number of comparator windows are open. A closed one is
hidden at once and released on the next turn of the event loop (`OpenWindow::release`),
not inside the callback that closed it: its component, timers and session go, and the
session's mailbox, with any output the worker left in it, is dropped on a blocking
thread ([record](../verification/2026-11-24-ui-perf-fixes.md#closed-comparator-windows)).
A closed session tears down in the engine (its worker with the comparison's state, the
comparator policy it pinned and an external launch's accounting) while further
comparators open: nothing counts sessions, so nothing waits for that teardown.
`close_release_tests` opens six comparators at once, and holds a closed comparator's
teardown with a test policy whose `Drop` waits while two more open beside it.
Each input has Browse; Enter submits both nonempty fields. Short forms center within the window, scroll at 320×200 and keep Compare and
Cancel outside the scrolling area. File fields own their editing/navigation keys.

The main branch's wake-driven path avoids idle polling on a platform with an
event-loop proxy. A focused file field can still blink its text cursor. When the worker stores an output and no earlier wake is
outstanding, its `Mailbox` calls the wake that `Service::open_with_wake` installed; the
window's wake schedules one `output-ready` callback on the event loop
(`slint::Weak::upgrade_in_event_loop`). That callback's `Mailbox::take` ends the
outstanding wake before it takes the output, so a burst of outputs costs one callback
and no output is left without one. The wake holds only a weak window handle: a worker
never keeps a closed window alive, and a callback that runs after the window is gone
does nothing. Changes of the content width or height or of the window scale
(`1px / 1phx`) raise `geometry-changed`, and the window sends one `Resize` when the
physical geometry changed, also for a DPI change at the same logical size. Only the
input batch timer remains, and it runs only while inputs arrive or wait for a running
worker. On a platform without a cross-thread event-loop proxy (the headless
integration-test platforms) the window polls its mailbox every 16 ms instead.
`midnight-compare-ui/examples/idle_wakeups.rs` opens a comparison in a real window and
prints the event-loop wakeups while it is idle.

`midnight-compare-ui/src/wake_tests.rs` runs the wake path on a platform with an
event-loop proxy and a frozen clock: outputs are presented by wakes alone; idle windows
in the file form, and a presented comparison once its font catalog has arrived, arm no
timer and cause no wakeup in a simulated second; inputs held behind a full session
queue are retried until delivered; a resize and a DPI change each send one `Resize`;
inputs for a worker that stopped after an internal error are dropped without a retry
timer; and closed windows are released while their worker still runs. Waiting for the
installed fixed-pitch font scan dominates its run time. Slint keeps that proxy
process-wide, so it is the only test in that binary that installs a platform.
`midnight-compare-engine/src/mailbox_tests.rs` covers the wake gate, including a race of
`take` against a concurrent output, and `capture_tests.rs` the two refusal reasons of
`Session::send`, the inbox (a close or catalog reply that a full queue refused, and a
late reply to an earlier request), a window with a full queue next to one waiting for
the same scan, a failed earlier comparison's reply arriving while the next one
opens its files, and a catalog that arrives after the whole-input verdict and keeps it.

Image comparison exposes **Side by side**, **Swipe** and **Onion skin** buttons.
Their primary style and accessible checked state reflect the requested mode.
The image composition continues to use the engine-acknowledged rendered mode:
the previous composition stays visible until the new result is ready. Fit/zoom
and divider/opacity controls occupy the next row; Close and content focus remain
reachable in compact windows and at large font sizes.

Each picture frame is sampled at the canvas's physical size: half the width each for
Side by side, the whole canvas for Swipe and Onion skin. A frame larger than one
image-viewer reply may carry (`MAX_EDGE` on a side, `MAX_PIXELS` in all) is requested
in pieces within those limits and joined (`image_cache.rs`, `render_pieces`); each piece
samples the pixel centers of the whole frame, so the result equals one request. A
maximized window on a 4K display at 225 % needs this: its Swipe frame has 7.3 million
pixels.

A prominent green identical result requires an input-bound, whole-input typed backend
verdict; neither status text nor equal image dimensions or pixels is a substitute.

Viewer and comparator windows follow the application appearance. `apply_appearance`
(`midnight-compare-ui/src/appearance.rs`) applies the current or previewed theme,
density and UI font to open windows and primes windows opened later; the UI font does
not change a window's document font. `Session::restore_palette` hands the worker only
the document colours (text, page, selection, selection text and accent) and returns
the accepted palette revision, which `Session::palette_revision` still reports after
close or disconnect; the worker stamps each completed frame with the palette it used,
so a revision is an acceptance, not a paint acknowledgement. Office and author HTML
styles and original image and PDF pixels keep their own colours.

Tests cover existing automatic Unicode/raw-native pairing, partial physical order,
empty/ambiguous/pending panel inputs, repeated invalid paths and retry, unchanged
source contents, picker thread/owner, cancellation, invalid picker results, raw path
presentation, real Slint field input, busy-state duplicate prevention and compact
rendering. See `midnight-compare-engine/src/file_choice_tests.rs` and
`midnight-compare-ui/tests/file_choice.rs`.

The File A / File B form follows Salamander's Compare Files dialog (two paths, each
with Browse); no implementation, artwork or MAX_PATH restriction is copied.

Before a window opens, the frontend merges the application document colours and seeds its
opening fences from the session's real `palette_revision()` before it publishes or
consumes the session; `restore_palette` serves later changes. Viewer and comparator
revision conventions differ, so no universal initial revision is assumed.
