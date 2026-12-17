# Active work

This page is the current checkpoint: what main contains, what is being changed now,
and where the evidence for both is kept. What each feature area implements is in
[feature status](feature-status.md); open work and known limits are rows of the
[implementation backlog](implementation-backlog.md). Earlier dated logs of this page
remain in the Git history (`git log -p -- docs/active-work.md`).

## Current checkpoint

Main of 17 December 2026, after the [0.8.6 preview](releases/0.8.6.md), published on
17 December from `9386b5e3` (tag `v0.8.6`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-17-release-0.8.6.md)): Copy, Move and Delete keep
going while a question waits and ask one question at a time, the conflict question
compares both files, drag and drop works onto `..`, Ctrl+Insert and Shift+Insert copy
and paste, cut files look cut, and a ReFS drive takes Overwrite. It was built and tested
on the owner's machine like 0.8.5. Four acceptance scenarios expected behaviour that
0.8.6 changed or the machine's locale and were corrected; one polish flag (the Compare
files button 10 px off with Touch density) was released as a known issue and is fixed on
main. Main's version is 0.8.7, not yet published; its [notes](releases/0.8.7.md) list
what main holds since 0.8.6.
The [0.8.5 preview](releases/0.8.5.md) was published on
14 December from `78257f33` (tag `v0.8.5`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-14-release-0.8.5.md)): on Windows a Move to a
FAT32 or exFAT drive works (links it cannot keep are asked about and stay in the
source), the optional Detailed columns have dividers, and the Sort menu lists Extension
after Name. It was built and tested on the owner's machine like 0.8.4, and the whole
acceptance suite passed on the packages of each platform. Tests run on a real ReFS
volume found that Copy and Move cannot replace an existing file there (a known issue of
0.8.5), fixed in 0.8.6.
The [0.8.4 preview](releases/0.8.4.md) was published on
13 December from `6853b1d3` (tag `v0.8.4`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-13-release-0.8.4.md)): the update check reads the
public repository TomasJelinek/me, a viewer starts with the last searched text (and a
Find result's viewer with Find's text), dialogs stay usable in small windows, and Find,
viewers, archives and Copy and Move do less redundant work. GitHub Actions did not run,
so both platforms were built, packaged and tested on the owner's machine (Linux in WSL),
and the whole acceptance suite passed on the packages of each; the failures of its
first run were fixed in `6853b1d3`. A Move from another drive to a FAT32 or exFAT drive
fails on Windows (a known issue of 0.8.4).
The [0.8.3 preview](releases/0.8.3.md) was published on
12 December from `2f864621` (tag `v0.8.3`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-12-release-0.8.3.md)): Copy and Move carry Windows
alternate data streams and can copy extended attributes and permissions, asking before
leaving either behind; panels sort by the optional Detailed columns; File Compare opens
archive members in place; Attributes shows the current state; thumbnails size on a
48–512 px slider; and the panels' alternate row shading can be turned off. The
acceptance suite ran on its packages on hosted Windows and Linux runners; its failures
were scenarios that still expected the 0.8.2 dialog and menu, fixed in `c8e8a27d`, and
one runner timing that passed when run again. The releases before 0.8.2 were removed
from GitHub on 12 December.
The [0.8.2 preview](releases/0.8.2.md) was published on
11 December from `6d37a90f` (tag `v0.8.2`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-11-release-0.8.2.md)): files and folders are
renamed in place, Detailed view gets optional Creation time, File type and Link target
columns, F10 is a searchable Hotkeys Overview, and Ctrl+number opens a Hot Path. Its
files were the first built by GitHub Actions, and the whole acceptance suite passed on
them on hosted Windows and Linux runners but for one scenario's timing assumption,
since fixed.
The [0.8.1 preview](releases/0.8.1.md) was published on
11 December from `ea53c475` (tag `v0.8.1`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-11-release-0.8.1.md)): Find in files searches
every file whatever its encoding, with a code page picker, and keeps to the disk I/O
limit; Custom Commands can duplicate an item and explains its settings; a splash screen
shows while a slow start runs; drop-down pickers and small glyphs sit on whole pixels.
The whole acceptance suite ran on both platforms for the first time since 0.7.2, and the
defects it found are fixed, among them a viewer that could stay on the previous page
after following a link. 4K VP9 in a maximized window below 30 frames a second and
COMPARE-03 are known issues. The Linux packages were not install-tested (see the record).
The [0.8.0 preview](releases/0.8.0.md) was published on
10 December from `96323a72` (tag `v0.8.0`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-10-release-0.8.0.md)): Save as in the image viewer
in every format its image library writes, the clipboard's image from the main toolbar, a
video's controls on the viewer's footer row, dialog footers that show their buttons as
icons instead of a More… menu as a window narrows, and lists that sort and resize by
their column headings. 4K VP9 in a maximized window below 30 frames a second and
COMPARE-03 are known issues. The Linux packages were not install-tested for this release
and no whole-suite acceptance run was made (see the record).
The [0.7.13 preview](releases/0.7.13.md) was published on
9 December from `972d5af5` (tag `v0.7.13`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-09-release-0.7.13.md)): Ctrl+C and the Copy, Paste
and Save as buttons in the image viewer, Page Up and Page Down gliding in the text views,
a Delete and queued jobs keeping their own items, tool windows drawn again once shown,
Jobs' buttons on one row, viewer tooltips inside the window, and thumbnails, their icons
and system icons in dialogs drawn pixel for pixel on high-DPI displays. 4K VP9 in a
maximized window below 30 frames a second and COMPARE-03 are known issues. The Linux
packages were not install-tested for this release and no whole-suite acceptance run was
made (see the record).
The [0.7.12 preview](releases/0.7.12.md) was published on
9 December from `c94cab17` (tag `v0.7.12`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-09-release-0.7.12.md)): the image on the clipboard
in the image viewer, with Paste and Save as in the viewers, Insert in a viewer selecting
the viewed file, previous and next file buttons in every viewer, a click on a video
pausing and playing it, the command output window following new output until a line is
selected, the toolbar's Parent folder button and the application icon drawn pixel for
pixel. 4K VP9 in a maximized window below 30 frames a second and COMPARE-03 are known
issues. The Linux packages were not install-tested for this release and no whole-suite
acceptance run was made (see the record).
The [0.7.11 preview](releases/0.7.11.md) was published on
8 December from `4681750f` (tag `v0.7.11`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-08-release-0.7.11.md)): videos that play as they
open, with their size, frame rate and bitrate on the status line, decoded video sound
without the clicks between rounded timestamps that made it sound robotic, Copy and Move
proposing and reading the destination as Open Salamander does, 30 seconds for a video's
seek, and the image viewer's fitted view drawn on several threads on Windows. 4K VP9 in
a maximized window below 30 frames a second and COMPARE-03 are known issues. The Linux
packages were not install-tested for this release and no whole-suite acceptance run was
made (see the record).
The [0.7.10 preview](releases/0.7.10.md) was published on
8 December from `6c727382` (tag `v0.7.10`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-08-release-0.7.10.md)): fixes after 0.7.9, video
sound that keeps up on a busy Windows computer (Media Foundation's work queues
registered as playback) and is refilled by a thread of its own. 4K VP9 in a maximized
window below 30 frames a second and COMPARE-03 are known issues. The Linux packages
were not install-tested for this release and no whole-suite acceptance run was made
(see the record).
The [0.7.9 preview](releases/0.7.9.md) was published on
7 December from `a7d2e025` (tag `v0.7.9`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-07-release-0.7.9.md)): Ctrl+Shift+T reopens a
closed tab, up to 15 open archives, Copy and Move with a name alone or a name mask as
the destination, Find by name about 2.5 times faster on Windows, 4K video on several
threads (H.264 and AV1 at 30 frames a second in a maximized window on Linux, VP9 two to
three times faster), steadier video sound, faster JPEG decoding, and picture comparison
and icons pixel-exact on large high-DPI displays. 4K VP9 in a maximized window below 30
frames a second and COMPARE-03 are known issues. The Linux packages were not
install-tested for this release and no whole-suite acceptance run was made (see the
record).
The [0.7.8 preview](releases/0.7.8.md) was published on
7 December from `35ab8e43` (tag `v0.7.8`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-07-release-0.7.8.md)): fixes after 0.7.7, the
file comparison and every viewer drawn one pixel per screen pixel in large high-DPI
windows, small icons and thumbnail previews on whole screen pixels, previews of up to
1,024 pixels, 4K H.264 and AV1 at their rate in a maximized window on Windows, and a comparison
view that stays at the left edge
([high-DPI large windows](verification/2026-12-07-high-dpi-large-windows.md)); 4K video
in a large window on Linux and 4K VP9 on both platforms below 30 frames a second, and
COMPARE-03, are known issues.
The Linux packages were not install-tested for this release and no whole-suite
acceptance run was made (see the record).
The [0.7.7 preview](releases/0.7.7.md) was published on
6 December from `906b1e41` (tag `v0.7.7`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-06-release-0.7.7.md)): fixes after 0.7.6, a
copy item's wait for the same folders that stays shown, an oversized selection refused
before its items are listed ([test time survey](verification/2026-12-06-test-time-survey.md)),
a file comparison that fills a large high-DPI window and a main window that keeps its
place after a reboot ([window geometry](verification/window-geometry.md)).
The [0.7.6 preview](releases/0.7.6.md) was published on
6 December from `87daf0ce` (tag `v0.7.6`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-06-release-0.7.6.md)): one Find bar for the text
viewer, the file comparison and a command's output window, always one row and closed
with its × or Escape, with the Find button above the text, Aa and Whole words in the
output window's Find, and a right click on the status line's file name that copies its
full path; the fixes of the [5 December review](verification/2026-12-05-code-review.md)
and the [6 December full review](verification/2026-12-06-full-review.md); and Find in
Files with text about 4.6 times faster
([record](verification/2026-12-06-find-content-speed.md)).
The [0.7.5 preview](releases/0.7.5.md) was published on
4 December from `0f5859cb` (tag `v0.7.5`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-04-release-0.7.5.md)): full screen in every viewer
(its button, Alt+Enter and a double click on an image, a PDF page or a video), video at
its own rate with less processor time and GPU decoding on Windows, sound that no longer
breaks up, every CommonMark and GFM construct and a Full width switch in the Markdown
viewer, an Office preview closer to Office, and size fields that show their whole value.
The [0.7.4 preview](releases/0.7.4.md) was published on
4 December from `4cab4c6e` (tag `v0.7.4`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-04-release-0.7.4.md)): a new name for one copied
file and a question before a missing destination folder is made, the text comparison's
size, line-ending symbols and colours, no summary window for a job with warnings alone,
a video that keeps playing when its sound device goes away, archive marks that wait for
the selection request before them, and the fixes of the plugin and interface review.
The [0.7.3 preview](releases/0.7.3.md) was published on
3 December from `5f3d494f` (tag `v0.7.3`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-03-release-0.7.3.md)): Hot Path numbers that
follow the order of the paths, video jumps and faster video playback, a photo's EXIF
details, a file comparison's difference a third down the view, Calculate folder sizes
that no longer stops working, and the metadata editor waiting for a folder's re-read.
The [0.7.2 preview](releases/0.7.2.md) was published on
2 December from `67eaed43` (tag `v0.7.2`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-02-release-0.7.2.md)): a Find Log window,
plain-word masks and faster name searches, Compare directories that shows its result
without selecting and remembers its choices, an immediate restore of the minimized
window, a copy's questions in front of its progress window, and fixes to dialogs that
lost the keyboard and to Replace under endpoint protection; COMPARE-03 is a known issue.
The [0.7.1 preview](releases/0.7.1.md) was published on
1 December from `2d6f457f` (tag `v0.7.1`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-01-release-0.7.1.md)): on Windows the files of a
folder opened with authorization can be viewed, Compare directories keeps its result and
badges, and image and Hex comparisons no longer stop for a file whose change time alone
moved. The
[0.7.0 preview](releases/0.7.0.md) was published on 1 December
from `c90ce904` (tag `v0.7.0`, with a signed `SHA256SUMS`;
[release record](verification/2026-12-01-release-0.7.0.md)): Linux `.deb`, `.rpm` and
AppImage packages, a folder opened with root permission that works like a `sudo` session,
Network Neighborhood through WS-Discovery on Windows, two dark themes, five application
icons that the Windows executable all carries, and the fixes of a review of the whole
code base. The
[0.6.7 preview](releases/0.6.7.md) was published on 30 November
from `5bab5824` (tag `v0.6.7`, with a signed `SHA256SUMS`;
[release record](verification/2026-11-30-release-0.6.7.md)): on Linux a denied Rename or
permanent Delete asks for root permission and the dock shows the application's icon, with
fixes from a review of archives, Find results in a panel, the updater, the Copy/Move
dialog, panels and viewers. The
[0.6.6 preview](releases/0.6.6.md) was published on 29 November
from `02f28319` (tag `v0.6.6`, with a signed `SHA256SUMS`;
[release record](verification/2026-11-29-release-0.6.6.md)): fixes from a review of Find,
folder watching, thumbnails and file comparison, a console window that shows the command's
folder, no idle spare viewer window on Windows, and enlarged application icons. The
[0.6.5 preview](releases/0.6.5.md) was published on 28 November
from `70d04255` (tag `v0.6.5`, with a signed `SHA256SUMS`;
[release record](verification/2026-11-28-release-0.6.5.md)): Copy refuses a folder's own
subfolder again on FAT32, exFAT, CD and DVD drives, the authorization helper never opens a
file, a Copy or Move no longer hangs on another job's folder change, every leftover staging
folder is reported, and Copy, Move and Delete open their progress window without a pause.
The [0.6.4 preview](releases/0.6.4.md) was published the same day
from `921a400b` (tag `v0.6.4`, with a signed `SHA256SUMS`;
[release record](verification/2026-11-28-release-0.6.4.md)): one authorization for a
folder and its subfolders, selection keys that include folders, FAT32, exFAT, CD/DVD and
file-ID-less network volumes, an MSI that refuses a second scope, Windows binaries that
need no Visual C++ runtime, and lowercase document names. The
[0.6.3 preview](releases/0.6.3.md) was published on 27 November
from `7ce68224` (tag `v0.6.3` on the `release-0.6.3` branch, with a signed `SHA256SUMS`;
[release record](verification/2026-11-27-release-0.6.3.md)): the Windows installer
installs again and updates itself, Dark is the default dark theme, a folder opened with
authorization stays open, Delete or F8 without a Trash asks for a permanent delete at
once, and Windows copies to FAT32, exFAT and network shares without usable file IDs.
Main also holds an HTML viewer watchdog fix (`e3a03d51`) that is not in 0.6.3. The
[0.6.2 preview](releases/0.6.2.md) was published the same day
from `029cdfff` (tag `v0.6.2`, with a signed `SHA256SUMS`;
[release record](verification/2026-11-27-release-0.6.2.md)): drives that follow the
system's notifications, Retry with authorization from the user's own installation and
the dual-scope Windows MSI. The [0.6.1 preview](releases/0.6.1.md) was published on 26 November
from `3a83b533` (tag `v0.6.1`, with a signed `SHA256SUMS`;
[release record](verification/2026-11-26-release-0.6.1.md)): any number of viewer and
comparator windows, larger comparisons and images, faster viewer and archive opening
and the first Windows installer (MSI). The [0.6.0 preview](releases/0.6.0.md) was
published that day from `2c3fd113` (tag `v0.6.0`, with a signed `SHA256SUMS`;
[release record](verification/2026-11-26-release-0.6.0.md)): themes that follow the system's
appearance, Harvest Navigator as the default icon, the Linux GVfs drive list and release
builds without debug symbols. The [0.5.4 preview](releases/0.5.4.md) was published on 25 November from
`510d9abc` (tag `v0.5.4`, with a signed `SHA256SUMS`;
[release record](verification/2026-11-25-release-0.5.4.md)): the installation-securing fix
for junctions and symbolic links, the ordering fixes and the faster Find sorting below.
The [0.5.3 preview](releases/0.5.3.md) was published that day
from `c7ef1e5c` (tag `v0.5.3`, with a signed `SHA256SUMS`;
[release record](verification/2026-11-25-release-0.5.3.md)): scrolling glide that keeps the
scrolling speed, Copy and Move keeping times and attributes by default, Linux SMB sign-in,
the glowing Moon, the UI performance fixes of the 24 November review and the missing-glyph
check. After that tag came three ordering fixes (an HTML viewer's last events, a closed
viewer window's slot, an archive selection's queue slot), faster tests
([test speed pass](verification/2026-11-25-test-speed-pass.md)), removed unused code and the
user documents checked against the source. The [0.5.2 preview](releases/0.5.2.md) was
published on 24 November from `1341a7ff` (tag `v0.5.2`;
[release record](verification/2026-11-24-release-0.5.2.md)) after the
[0.5.1 preview](releases/0.5.1.md): the video helpers' library permission granted at run time,
free space that follows the volume, Copy and Move preserving times and attributes, the
redesigned progress window, archives in the folder history and Hot Paths through
nested archives, Compare Directories' explained and clearable marks, Find persistence,
the alignment polish of every window, the code review fixes of 24 November and faster
acceptance and Rust tests ([acceptance time record](verification/2026-11-24-acceptance-time.md)).
The documents describe this source.

- **Themes.** Options → Appearance remembers separate dark and light palettes and follows
  the host appearance. The defaults are Dark and Light (Blue until 0.6.3). The theme picked last is previewed while
  Options is open and OK shows the choice matching the system. The [palette catalog](theme-provenance.md)
  lists the designs and the [settings format](settings-files.md) describes how choices are saved.
- **Application icons.** Options → Appearance previews [five designs](../assets/branding/README.md#icon-shortlist).
  Harvest Navigator replaced the Moon as the default application icon after the 0.6.0
  release commit; settings that named the Moon open with Harvest Navigator. The evidence
  below predates that change, when the picker offered four designs.
  Windows acceptance run `20261125-092639` passed selection, Cancel, save, restart
  and Reset. A native Windows test checked the selected artwork for both title-bar
  and taskbar icons on first display and after switching. All 103 settings tests passed.
- **Acceptance.** The last whole-suite runs are the 0.6.4 release runs at `921a400b`:
  Linux 116 of 119 and Windows 114 of 119 passed, with no failure
  ([release record](verification/2026-11-28-release-0.6.4.md)). The area records list every run,
  each check's latest status, the open findings and the reruns still pending:
  [panels](developer/acceptance/panels.md), [transfers](developer/acceptance/transfers.md),
  [Find](developer/acceptance/find.md), [viewers](developer/acceptance/viewers.md),
  [Options and keyboard](developer/acceptance/options-tools.md),
  [tools](developer/acceptance/tools.md), [journeys](developer/acceptance/journeys.md),
  [UI polish](developer/acceptance/ui-polish.md) and the
  [Windows run](developer/acceptance/windows.md).
- **CI.** Hosted runs pass every job on Windows and Linux at `921a400b` (the 0.6.4 tag),
  including the MSI installation test in both scopes
  ([release record](verification/2026-11-28-release-0.6.4.md#ci));
  the CI time record is at `2b901122` ([CI time record](verification/2026-11-21-ci-time.md)).
- **Not qualified.** Native and manual qualifications that automated runs cannot
  provide are listed under PLAT-02; macOS is PLAT-01.

## In flight

These changes are being made now. The documents named describe the current behaviour
until they land.

- **Acceptance:** reruns that the area records mark as pending, and the scenarios they
  list as not yet written.
- **Public packages:** viewer plugin SDK 0.2.4 is the next candidate. The bundle
  preserves 0.2.3 from main for existing pins. Release of the viewer SDK and the
  filesystem plugin API's header check still awaits the owner's approval
  ([review](verification/2026-12-05-code-review.md#public-api-and-sdk-changes)).

## Where evidence lives

- **Dated records** in [verification/](verification/): one file per date and topic,
  each stating the commit and environment it describes. They are not updated later.
- **Acceptance records** in [developer/acceptance/](developer/acceptance/): per-check
  statuses with run ids, platform and scale; the suite and its options are described in
  [acceptance](developer/acceptance.md). Run output stays in each machine's `_build`
  folder and is not part of the repository.
- **Commit messages** list the exact tests each change ran and on which system.
- **CI** runs [the workflow](../.github/workflows/ci.yml) on GitHub; a run counts only
  once it is recorded.
- A test, scenario or CI job that exists is not evidence that it passed.

## How work is organised

Roles, isolated exports, build slots, desktop and WSL leases and hand-ins follow the
[agent workflow](developer/agent-workflow.md) and [AGENTS.md](../AGENTS.md).
