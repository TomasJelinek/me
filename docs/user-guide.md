# Midnight Explorer user guide

A two-panel desktop file manager for Windows and Linux, written in Rust with Slint and
Tokio.

Version **0.8.7**. The native window title shows
`Midnight Explorer 0.8.7 — File Manager`. The displayed version is the package
version without a trailing `.0`. The splash screen appears at startup and shows
twinkling stars, the version and the copyright until the file manager window opens.
The stars stay still when Windows Animation effects are turned off.

Prebuilt Windows/Linux previews are published on the
[GitHub Releases page](https://github.com/TomasJelinek/me/releases). Published
preview archives may precede the current source; their bundled feature-status file
describes that particular build. See [feature status](feature-status.md) for what
is implemented and the [implementation backlog](implementation-backlog.md) for
planned work and known limits. [Limits](limits.md) lists the application's limits in
one place: window counts, file sizes for viewers and comparisons, item counts of
operations and memory limits. The [glossary](glossary.md) defines the project's terms,
and [Troubleshooting](troubleshooting.md) answers the problems of a first start.

Lossless Unicode throughout the product, security and backend-only non-UI work
are explicit requirements. See [security and integrity rules](../SECURITY.md).
Third-party libraries must be free of mandatory license fees, with open source
preferred. See the [dependency policy](dependency-policy.md),
[complete library/license inventory](third-party.md) and
[developer API documentation](developer/README.md).

Midnight Explorer provides independent local directory navigation, mounted-volume
switching, history, sorting, selection, mouse/keyboard navigation, background
metadata/capacity queries, native watches, a command editor and appearance
settings. It also has [tabs](glossary.md#tab), [Hot Paths](glossary.md#hot-paths),
[inline folder trees](glossary.md#inline-folder-tree),
[panel filters](glossary.md#panel-filter), Find, directory and file comparison,
checksums, archive browsing, Network Neighborhood (the computers and shares of the
local network), thumbnails, [Custom Commands](glossary.md#custom-commands) and
configurable shortcuts; see [Controls](#controls).
Internal file operations include confirmed rename, recursive directory creation,
empty-file creation (toolbar or Shift+F4), and queued deletion (system Trash by
default, permanent deletion with Shift). If you enter an existing filename when
creating an empty file, only **Replace file** confirms the replacement.
Explicitly opened documents use host associations; on Linux, executable programs
run directly and executable shell scripts run in a terminal,
and explicitly submitted shell commands run with
the selected user/sudo permissions. F3 opens an installed internal viewer; Alt+F3 forces
plain text, and F4 opens the configured external editor.
[Make File List](make-file-list.md) (Ctrl+M, also on the top toolbar and under
Tools in Hotkeys Overview, F10) exports the captured panel selection with
[Salamander](glossary.md#salamander)-compatible templates to the clipboard, the internal viewer or a UTF-8 file.

F5 and Ctrl+C/Ctrl+V copy files and folders through a background queue with
independent SHA-256 destination readback by default. F6 and Ctrl+X/Ctrl+V move native
files and folders; files cut with Ctrl+X show pale icons until they are pasted or
something else is put on the clipboard (in Midnight Explorer or in another
application). Ctrl+Insert copies and Shift+Insert pastes as Ctrl+C and Ctrl+V do, in
the file list, the viewer and every text field. If a name already exists, compare **Source** with **Existing
destination**. The arrow points from the source to the destination. With previews
enabled, thumbnails replace the file icons as they load, even in Brief or Detailed
view. Unsupported files and locations excluded in **Options › Previews** keep their
icons.

Here, both photos are named `Lake.jpg`. **Replace** would overwrite the sunset
photo in **Album** with the mountain lake photo from **Camera**.

![Copy conflict showing two different photos named Lake.jpg, with Camera on the left and Album on the right](screenshots/copy-conflict-previews-windows.png)

Hover over either thumbnail to see the full preview before you decide.

| Source in Camera | Existing destination in Album |
| --- | --- |
| ![Source preview showing a mountain lake in daylight](screenshots/copy-conflict-hover-windows.png) | ![Destination preview showing a sunset reflected in the lake](screenshots/copy-conflict-hover-target-windows.png) |

Dates and times use the panel format. Values that differ appear in bold on both sides. **Newer**
marks the later file when both modification times are known, even if the difference
is too small to show in the panel. For two regular files on the filesystem,
choose **Compare files** above the arrow to open the file comparator with the
source first and the existing destination second.

The question does not stop the job: while it waits, Copy and Move go on with every
item that needs no answer, and once nothing else is left they wait for it. One
question is shown at a time; later conflicts wait behind it, and **Replace all**,
**Merge all folders** or **Skip all** settles every one it fits without asking
again. A folder whose item waits is finished (removed after a Move) only once that
item is settled. Conflicts of archive members and links, and a name that appears
while its file is being copied, still stop the job until you answer.

As in Salamander, whose Yes overwrites, the default has focus: **Replace** when
available, so that Enter replaces just this file; otherwise **Merge folders** for two
folders, and **Skip** where neither is offered.
By default the old file is removed after a successful replacement. To keep it,
enable [**Keep replaced files for recovery**](disk-operations.md#keep-replaced-files-for-recovery)
under **Options › General › Disk operations** before confirming.
Escape defers the decision.
To keep the existing file in place, enter a
different name and press Enter in the field or choose **Copy as** or **Move as**
beside it. For example, enter `Mountain lake.jpg` and choose **Copy as** to keep
both photos in **Album**.

An ellipsis marks a shortened name or folder path. Hover over the name
to see the whole filename or over the folder to see the full path including the
filename. The alternate name field and buttons stay in place while you scroll.
For matching folders you can choose **Merge folders**.

![Copy conflict with long paths and three button groups for skipping, replacing, and cancelling or deferring](screenshots/copy-conflict-windows.png)

Ctrl+V refuses the paste if any clipboard item is already in the destination folder.
Copy and Move take up to 1,000,000 selected items at once; a large selection starts with its
first item at once and totals the rest while it copies. A Move within one volume
uses native rename without reading file contents. A Move from another drive goes
wherever Copy goes, a network location or a USB drive included: each file is copied
and independently verified as Copy does, other programs cannot change it meanwhile,
and then exactly that source is deleted before the next one; emptied source folders
are removed last. On Windows a read-only file is moved as Delete removes it. Its
alternate data streams, such as the mark Windows gives a downloaded file
(`Zone.Identifier`), go with the copy and are read back like the data.

Before Copy or Move writes a file whose data the copy cannot keep, it asks: on Windows,
alternate data streams the destination cannot store (a FAT or exFAT drive, some shares,
more than 64 streams or 16 MiB of them) and NTFS extended attributes; on Linux, `user.*`
and `trusted.*` extended attributes. The question names them and offers **Copy (Move)
without them**, **All without them** for the rest of the job, **Skip**, **Skip all such
files** and **Cancel job**. Approval applies only to the listed omissions. For example,
accepting a loss of extended attributes leaves supported named streams intact.
When the destination cannot store them, Midnight Explorer omits Windows'
`Zone.Identifier` and the streams Windows and antivirus software cache (`encryptable`,
old thumbnails, Kaspersky's checksum) without asking. On Linux the same exception
applies to `user.xdg.origin.*` and `user.xdg.referrer.*` when omitted. The job's
details name each file copied without such data. A
file is also left where it is, with the reason, when deleting it
cannot be done safely (on Linux, a file owned by another user, or one on a network
filesystem). There is no source-recovery mode or journal.
Copy and Move (F5, F6) open with the opposite panel's folder and the mask `*.*` as the
destination (`D:\target\*.*`), as Open Salamander proposes it: every selected item goes
into that folder under its own name. Type a different path or use the **…** button to
choose a folder. Browse opens at the folder in the field and keeps your transfer
options. Press **Copy** or **Move** to start. When the destination is the source panel's
folder, the dialog disables the action. To copy an item beside the original or rename it
there, enter a different name.

The destination is read as Open Salamander reads it:

- **An existing folder** (`D:\out`, `D:\out\` or `D:\out\*.*`) takes every selected item
  under its own name.
- **A path that ends with a separator** (`\`, or `/` on Linux) is always a folder:
  `D:\out\new\` puts the items into a new folder `new`.
- **A path that is not an existing folder** names the copy: one file or folder goes into
  the path's folder under the last part's name. `D:\out\report-2.txt` copies or moves the
  file into `D:\out` as `report-2.txt`, and `D:\out\photos-2024` copies a selected folder
  `photos` with everything in it as `D:\out\photos-2024`; Move renames it there. A file of
  that name already there is asked about as any existing name is. For several items the
  dialog first says that every one would take that same name, which probably makes no
  sense; press **Copy** or **Move** again to go on anyway (each name after the first is
  then asked about as an existing name), or end the path with a separator to make it a
  new folder.
- **A last part with `*` or `?`** is a name mask (see below), in the folder before it.

A folder that does not exist is never made silently: the dialog names it and stays
open. Press **Copy** or **Move** again to create it, with any missing folders above it,
and start; change the destination or close the dialog to create nothing. On Windows a
new name that Windows cannot hold is refused before any folder is made: one with a
character such as `?` or `:`, a period or space at the end, or a device name such as
`CON`, `NUL.txt` or `COM1`. On Windows, Move of one item to its own name in another
letter case (`Docs` for `docs`) renames it.

A name typed alone, without a folder or a drive (`report-old.txt`, `bundle\`, `*.bak`),
is taken in the folder of the selected items, the panel the dialog was opened from:
Copy makes a copy of a file beside it under that name, and Move renames it there. An
item's own name is refused: it would be the item itself. Other relative paths
(`sub\report.txt`, `..`, `C:report.txt`) are not accepted; type the full path. A name
typed alone needs one folder that holds the items, so it is refused for search results,
archive members, items of the folder tree and a pasted Cut.

A name mask gives each selected item, file or folder, the name the mask makes of its
own name, by Open Salamander's rules. The mask's first period divides it: the part
before applies to the name without its extension (up to its last period), the part
after to the extension; a mask without a period applies to the whole name. `*` copies
the rest of that part of the name, `?` copies its next character, and any other
character takes the place of the next character of the name. Periods left at the end
are dropped, and `*.*` keeps every name. For `report.txt`, `*.bak` makes `report.bak`,
`*_old.*` makes `report_old.txt`, `???.*` makes `rep.txt`, `*.` makes `report`, and
`new_*` makes `new_rt.txt` (its four characters take the places of `repo`). Files
inside a copied folder keep their names. An item the mask names as itself (`*` in its own
folder) or makes no name of (`.*` for `README`) is left as it is and listed among the
job's errors; for one item the dialog says so before anything starts.

Copy and Move ask how to handle links, alike on Windows and Linux. **Copy the
files links point to** copies a link to a file as that file and a link to a folder as
the folder with everything in it, verified like any copy; a Move then removes only the
link itself, never the files it pointed to. **Keep links as links** copies or moves
each link with exactly the same target (relative targets stay relative). The default
follows the destination: a drive that cannot store links (FAT32, exFAT), a network
location on Windows, and a removable drive that the selection is not already on copy
the files, and the tooltip of the **Links** choice says why; elsewhere links stay
links. Choosing to keep links where none can be stored is explained in a note before
the job starts. A link that cannot be
followed (missing or unreadable target, a loop, a special file, a folder that contains
the link) stays a link, and the job details say why. On Linux a followed link may lead
into any filesystem but the kernel's own (/proc, /sys and the like). On Windows a
junction is recreated without privilege; a symbolic link needs Developer Mode or
administrator rights, and without them a directory symbolic link to a local folder
becomes a junction (the job details say so), while a symbolic link to a file or a
network share is left out with that reason. Moving archive members is not implemented
yet.

**Preserve times and attributes** in the initial Copy, Move or extraction dialog gives
every copied file and folder its source's created, modified and accessed times and its
attributes. On Windows this includes Read-only, Hidden, System, Archive and Not content
indexed. On Linux it includes ordinary permissions. New folders extracted from
archives also keep the recorded setgid bit for group inheritance, even with this
option off. Files never receive set-ID bits from the archive. Linux cannot set the
creation time. Folders get their metadata after their contents are written, and Read-only
comes after verification. An archive member keeps the times and attributes its archive
supplies. Compressed and Encrypted stay as the destination folder decides. Ownership,
access control lists (ACLs) and a kept link's own times are outside this option. On
Windows a file's alternate data streams are copied whether or not the option is on, where
the destination can store them. The option is available for any number of items.

Two further check boxes start cleared in every Copy and Move dialog and are not
remembered. **Copy extended attributes and permissions** also gives each copied file and
folder its source's extended attributes, owner, group and permissions: on Windows the
NTFS extended attributes and the permissions set on the item itself (an item that
inherits its permissions takes the inherited ones from its new folder, as a Windows Move
does; one that does not, keeps exactly its own), on Linux the extended attributes,
POSIX ACLs included. A folder gets them when it is created, so the items copied into it
inherit them. Giving a copy another owner needs administrator (Linux: root) rights; a
copy keeps the owner it cannot change, which is a warning of the job. Linux `security.*`
attributes, such as SELinux labels, and Windows' own `$KERNEL.*` attributes are left to
the destination. **Ignore alternate data streams** (Windows) copies only each file's
main data, without asking, for a copy without them or a faster copy to a slow share. When the destination cannot
store a time or attribute, the job keeps the copy and asks once whether to **Continue**,
**Skip all warnings of this kind** for the rest of the job, or cancel. It names each such
item in its details and ends "Completed with warnings". FAT and exFAT drives
store times more coarsely (FAT: modified time in 2-second steps, the access date only),
which is not a warning. Where a drive records when folders are read (Windows does so on
smaller drives), a folder's access time is when Copy read it. Paste and drops that start immediately
copy content and alternate data streams, and ask as above before leaving data behind.
See [the transfer capabilities and implementation limits](developer/transfers.md).
On Windows, you can copy files and folders to, from and within a local FAT32 or exFAT
drive, and from a CD or DVD. If a file already exists on a FAT32 or exFAT drive, choose
another name or skip it. A Move to such a drive works; a Move from or within it still
requires a filesystem with stable file identifiers.
Windows can also copy regular files and folders to, from, or within an SMB share
whose server does not supply file IDs. Verification and **Preserve times and
attributes** work there. For a file conflict, choose another name or skip the
file. Copying a link from such a share requires the server to supply a usable ID.
On Linux, Copy writes only to filesystems with anonymous `O_TMPFILE` files (ext4,
XFS, Btrfs, F2FS, tmpfs): FAT/exFAT/NTFS media and NFS/SMB, sshfs or GVfs shares are
refused as destinations. Rename and permanent Delete on vfat, exFAT, ntfs3 and CIFS
mounts are designed to work when the mount maps file ownership to your user, as
desktop automounting does; this is not yet verified on a live mount. See
[system requirements](system-requirements.md).

The initial Copy or Move dialog also offers **Verify entire copied file with SHA-256
(recommended)**, including when you copy out of an archive.
Clearing it checks the destination's exact length and the first, middle and last 64 KiB. Files up to
192 KiB are checked in full. Both checkboxes start on and remember the choices used
the last time a job was started.

On supported local Linux drives, Copy saves new files to disk together at the
end of the job, including when you copy from an archive. Each file is verified
before it appears. Wait for the job to finish before disconnecting a drive.
Cancelling also waits for writes already made. If the final flush fails, the
files stay in place and the job reports the error. Keep your originals until
you have checked the copies.

Copy/Move pauses for supported Retry/Skip/Cancel decisions on I/O errors, including
an unavailable destination or a full disk. Retry preserves the verification policy
captured when the job started; **Skip all errors of this kind** applies only to the same error type and
phase in that job. Decide later keeps the pending decision available from Jobs. A
question opens in front of the job's progress window and takes the keyboard while you
work in Midnight Explorer (while you work in another application it waits in front of
the job's window without taking the keyboard); Enter or Escape decides later, and the
keyboard goes back to the job's window. On
Linux and Windows, a file or folder inside a copied folder that cannot be opened (for
example one you may not read) pauses on its own: Retry opens it again, and Skip leaves
out only that item while the rest of the folder is still copied. Likewise, one of
several selected items that cannot be prepared offers Skip, and the other selected
items are still copied. On Linux, a Move within one volume of a folder you own
works even when the folder is write-protected (Linux needs the folder itself writable
to move it into another folder): it gets owner write permission only while it is
renamed and keeps its own permissions afterwards, and a Retry still works after you
changed a source's permissions to fix a failed Move. Delete (F8 or Shift+Delete) does
not stop at an item it cannot remove, such as a file another program has open: it
leaves the item for now and goes on deleting everything else while the question waits
in its own window, which does not hold up the job or the main window. Answer it while
the job runs or after: Retry goes over what is left of that item's selection again,
Skip leaves the item (and the folders that contain it), Skip all errors also skips the
job's other failures without asking, and Cancel job stops the job at once. Later
failures wait for their turn, one question at a time; once everything else is done,
the job waits for the questions still open. On Linux, write-protected folders
that you own inside the tree you confirmed for deletion are made writable as they are
emptied, so they do not stop it; the folder that contains the selection and anything
owned by another user are never changed. Copy, Move and Delete share one
progress-window component, with a separate modeless window available for each operation.
Right under the percentage a running Copy or Move shows the time remaining. Its speed
chart's legend shows its current speeds, averaged over the last few seconds:
`Write: 187.0 MiB/s` and `Verify: 160.4 MiB/s` (the verify speed is averaged only when
copies are checked with SHA-256; `—` until a speed is measured; `0 B/s` while the job is
paused). The speed chart
also shows overall completion; its scale holds still while the job copies: it rises at
once when the speed gets faster than the chart's top, and comes down a step at a time
only after the speed stayed well below it for about ten seconds, so an older peak may
be cut off at the top. The small "i" button above the chart's top right
corner explains the chart: point at it, or click it (or Tab to it and press Enter), for
what each line measures; the chart itself shows no tooltip. Right under the chart, a
Copy or Move always shows the file it is working on: its folder on one line (for a file
in an archive, the archive and the folders inside it), its name on the next (each leaves
out its middle when it is too long, keeping the end), and that file's own bar and
percentage, in the same place for every file: a small file simply passes through to 100%,
a large one fills its bar as it goes. Discovery precedes known totals (`Files: 12 of 2,345 · Bytes: 1.5 MiB of
7.0 MiB` for Copy and Move, `Items deleted: 400 of 1,000`
for Delete); totals that could only be estimated, because part of the source could
not be read or a skipped file leaves part of the work undone, are marked `~`
(`Bytes: 1.2 GiB of ~3.4 GiB`, `~2 min`) and keep the bar, which holds short of 100%
if the work turns out larger. Pause/Resume waits for safe backend checkpoints. The
time estimate averages the measured byte and item rates; once the totals are known,
Calculating…
stands in for it until a first rate is measured, and a paused job keeps it, as in
`About 3 min (paused)`.
The window keeps to the progress itself and has no Details button: Copy details, in its
footer once the job has ended or in Jobs at any time, copies the job's full details
(source, destination, counters, errors and notes) to the clipboard.
X, Escape and Cancel operation first ask whether to cancel that exact job, with
Continue as the default. Confirming requests cancellation, including cleanup of
unpublished temporary files; Continue leaves the job and its progress window as they
were, so closing never turns into silent background work.
An automatically opened progress window closes when its job completes, also when it
completed with warnings only (a skipped name, an original kept in a recovery folder,
times or attributes that could not be kept): Jobs lists such a job as "Completed with
warnings" with the details. The window stays open, or opens, after errors, a failure,
a cancellation or a question. Manually reopened progress and manually opened Jobs stay
open. Finished jobs stay listed in Jobs for the session
until cleared there; Jobs also opens each job's progress window.
See [operation progress behavior and limits](developer/operation-progress.md)
and [error recovery](verification/2026-11-08-transfer-errors.md).

Drag a file or folder onto a folder in either panel. Drop on `..` to go one
level up. Hold Ctrl to copy and leave the original in place. Dragging a selected
row takes the selected group. Dragging an unselected row takes just that item.

Immediate drops within or between panels and copies with Ctrl+C and Ctrl+V preserve
symbolic links, including links inside folders. Relative links keep their target
text, so they may point somewhere different after the transfer.

On Linux, Copy recreates a named pipe (FIFO) as an empty pipe. Move renames
it on the same filesystem or recreates it when crossing filesystems. Neither
operation reads pipe data. Unix sockets and device nodes cannot be copied.

In the other flat panel, you can also drop on a file, an image tile, the empty
space below the rows or the strip beside the scrollbar to target the current
folder. Those areas in the source panel reject a drop. Once a drag passes to
another application, returning to the source panel also cancels the drop.

**Drag with the right mouse button** and release over a destination to choose
**Copy here**, **Move here**, **Options…** or **Cancel**. Options opens the
initial dialog for the action shown beside it. Hold Ctrl during the drag for
Copy options or Shift for Move options. Archive members can only be copied.
Press Escape or click outside the menu to cancel. A normal right-click still
opens the item's context menu.

Under **Options › General › Drag and drop**, use **Ask before copying or moving**
to choose when to confirm a transfer before it starts.

- **For moves to another drive or network folder** (default) also asks when
  Midnight Explorer cannot tell whether both folders are on the same volume.
  An ordinary drag between volumes copies the items.
- **Always** asks before starting any drop into Midnight Explorer, including
  archive extraction and incoming copies from other applications.
- **Never** starts immediately unless you choose **Options…** yourself.

Overwrite questions and progress work the same with all three settings.
Drops use the same verified copy queue and progress window as F5 and F6.
You can pause or cancel a transfer in its window and keep working in the panels.
The window closes automatically on success. A quick transfer may finish before
the window appears. Open **Jobs** to review the result later in the session.

Dragging files to and from other applications is on by default on Windows, X11,
XWayland and GNOME Wayland (including Ubuntu). Linux offers Copy only between
applications. On native Wayland, start with `MIDNIGHT_WAYLAND_DND=0` to limit
dragging to the panels or `MIDNIGHT_WAYLAND_DND=1` to enable external dragging
on other desktops. A left-button drag that leaves the window goes to the
application under the pointer at once, which shows what a drop there would do; Windows
targets also see the Shell's drag image with the item count. Internal drops move on a
proven same volume and otherwise copy; Ctrl forces Copy and Shift forces Move. A drag
released less than 0.4 s after the button press is cancelled wherever it ends, in
another application too. Incoming native drops copy into the panel's current folder
and retain sources. The receiving application performs transfers out. If it requests
source removal that Midnight Explorer cannot honor or does not confirm the drop,
Midnight Explorer shows a three-second floating message.

At the root of an archive, drag a folder onto its own `..` row to extract it
beside the archive. You can also drop archive items onto `..` in a native panel
to extract into that panel's parent folder. Archive drops always copy and
[preserve supported symbolic links](archive-formats.md#members-and-dates).
A parent inside an archive is read-only. Use F5 for other destinations.
Archive and Network items cannot be dragged to other applications.
See [drag and drop controls](keyboard-shortcuts.md#drag-and-drop)
and the [native boundary](../SECURITY.md#file-drag-and-drop).

## Build and run

See [system requirements](system-requirements.md) for OS versions, runtime
libraries, RAM and build-machine requirements. The compatibility targets are
Windows 10 22H2 and Windows 11 on x64, built with MSVC, and on x86-64 Ubuntu 24.04 LTS
and newer LTS releases, Linux Mint 22.x, Fedora 44 and newer maintained releases, and
openSUSE Leap 16.x and Tumbleweed. Fedora and openSUSE have not been tested on native
machines yet. macOS is planned (PLAT-01 in the
[implementation backlog](implementation-backlog.md)): there is no macOS platform
adapter, so the application does not build there, whatever Slint itself supports.
Provision 4 GB of total RAM (6 GB for Ubuntu 26.04), preferably 8 GB, with 1 GiB
available for the application. These are provisional budgets, not measured minima;
building the project needs much more memory.

Release builds use full optimization (the generated UI bindings are optimized for
size), fat [LTO](glossary.md#lto) (link-time optimization) and one code-generation unit, and keep
overflow checks; see [release settings and verification](release-build.md).

For Windows, or to run Cargo directly, install
[Rust with rustup](https://rust-lang.org/tools/install/) and reopen the terminal so
that `cargo` and `rustup` are on `PATH`; the Linux helper can install Rust itself, as
[Linux / Ubuntu / Mint](#linux--ubuntu--mint) describes. The repository pins **Rust 1.99.1** with rustfmt and Clippy in
[rust-toolchain.toml](../rust-toolchain.toml). Install that toolchain once with
`rustup toolchain install 1.99.1 --profile minimal --component rustfmt --component clippy`
(current rustup no longer installs it through `rustup show`); Cargo then selects it in
this repository. The first build downloads Slint and the other locked dependencies and
takes longer than later builds; no separate Slint SDK is needed.

The commands of this section run from the repository root. The root build helpers, `build.bat`
on Windows and `build.sh` on Linux, find the repository themselves, so they also work
when started by path from another directory. Both:

- accept no profile (debug), `debug` or `release`, and `--validate`, which runs
  [full validation](#full-validation) after the build;
- run a locked Cargo build of the host, `midnight-explorer` (its executable is
  `midnight-explorer.exe` on Windows and `midnight-explorer` on Linux), and of the authorization helper, `midnight-elevation`;
- then build the platform's independent modules beside the host, with the same
  profile: the native and Network Neighborhood filesystem packages
  (`filesystems/native.{windows,linux}/`, `filesystems/network.{windows,linux}/`), the
  six viewers (`viewers/`), the image and video thumbnailers (`thumbnailers/`) and the
  archive worker (`filesystems/midnight.fs.archive/`);
- stop at the first failure and return its exit status. A missing module prerequisite,
  worker, runtime or notice fails the build; nothing is left out silently.

`build.bat` expects its prerequisites to be installed already. `build.sh` also accepts
`clean`, `--dry-run`, `--install-deps` and `--acceptance`, chooses a native or Docker
build and can install Rust; see the [Linux instructions](#linux--ubuntu--mint). The
helpers do not start the application.

Cargo's checked-in configuration writes all build output under `_build/`, and the
helpers keep their temporary files in `_build/tmp/`. The output paths in this guide
assume that default and no `CARGO_TARGET_DIR` override.

`cargo build -p midnight-explorer -p midnight-elevation` builds only the host and the
helper. Native browsing and F3 file reads need the native filesystem package and have
no built-in fallback, so build the modules into the same output folder before starting
the host:

| Module | Windows (PowerShell 7) | Linux |
| --- | --- | --- |
| Native filesystem | `scripts/build-native-filesystem.ps1` | `bash scripts/build-native-filesystem.sh` |
| Network Neighborhood | `scripts/build-network-filesystem.ps1` | `bash scripts/build-network-filesystem.sh` |
| Viewers | `scripts/build-viewers.ps1` | `bash scripts/build-viewers.sh` |
| Image and video thumbnailers | `scripts/build-default-thumbnailers.ps1` | `bash scripts/build-default-thumbnailers.sh` |
| Archive worker | `scripts/build-archive-filesystem.ps1` | `bash scripts/build-archive-filesystem.sh` |

They build debug by default; pass `-Profile release` (Windows) or `release` (Linux) for
a release host. The archive worker reuses the public worker SDK that the viewer or
thumbnailer build prepared. See the
[filesystem API and build reference](developer/filesystem-api.md), the
[worker SDK guide](developer/worker-sdk.md) and the
[native filesystem build instructions](developer/native-filesystem-api.md#building-the-native-package)
for package-only builds, test switches and offline options. Release packaging
(`scripts/package-release.py`) requires all six viewers, the native, network and
archive filesystem providers and both thumbnailers, and keeps executable permissions,
notices and the FFmpeg corresponding source.

The default build is debug. To keep it responsive, the main workspace's debug profile
optimizes selected crates: the Slint renderers and WGPU, text shaping, fonts, regular
expressions, file comparison and viewer layout at level 2, hashing at level 3, and the
UI and viewer crates at level 1; other code keeps normal debug settings. The debug
application loads debug viewers, a debug archive worker and debug thumbnailers. The
viewer, archive worker and image thumbnailer workspaces build all their dependencies
(decoders, PDF, text and CEF bindings, SDKs) at level 3 and their own crate at
level 1, or level 2 for the image, PDF and HTML viewers; debug assertions, overflow
checks and symbols remain. Unoptimized decoders had made a 3840×2160 JPEG take 8.5 s
to open instead of 0.8 s ([viewer speed record](verification/2026-11-20-viewer-speed.md)).

The HTML viewer build downloads the pinned [CEF](glossary.md#cef) (Chromium Embedded
Framework) archive into `.tools/cef/`, verifies its
SHA-256 and keeps the complete runtime, its licenses and the Chromium credits.
Chromium's renderer sandbox stays enabled. On Linux, `CEF_PATH` can name an already
extracted SDK, which is checked against the pinned hashes. On Windows the verified SDK
stays in the checkout's `_build`: the provider compiles against it in place, the
package copies its runtime files from it and checks them against the hashes recorded
when the SDK was verified, and a rebuild with unchanged inputs keeps the installed
package. MSVC cannot compile CEF's C++ wrapper objects in a deep Windows checkout
(260-character paths): set `MIDNIGHT_HTML_TARGET_DIR` to a short absolute folder for
the provider's Cargo output, for example a junction directly below a drive root that
points to the checkout's `_build\mh` (inside the checkout it must be below `_build`).
The wrapper sources stay in the SDK, which needs a checkout path of at most about 125
characters.

The web SDK archives that the HTML viewer pins are classic-zlib deflate output.
Python 3.14 and later on Windows bundles zlib-ng, and so does the system zlib of some
Linux distributions (Fedora's zlib-ng-compat, which its Python uses). The web SDK
packager then stops with that explanation instead of producing archives that fail the
pinned checksums. On Windows it uses the first of `py -3`, `py -3.13`, `py -3.12` and
`py -3.11` that has classic zlib; on such a Linux host, build with
`FM_BUILD_BACKEND=docker` (the Ubuntu build image has classic zlib).
`MIDNIGHT_HTML_SDK_CONFIG` can name an existing web SDK bundle instead.

Linux thumbnail builds download the pinned FFmpeg 9.0.2 source and its signature,
verify both and build a restricted LGPL configuration; `gpg` and libclang are needed,
and a system FFmpeg is never used instead. Windows thumbnail builds need a prebuilt
FFmpeg 9.0.2 MSVC prefix, its source archive and libclang: set
`MIDNIGHT_FFMPEG_PREFIX`, `MIDNIGHT_FFMPEG_SOURCE_ARCHIVE` and `LIBCLANG_PATH`. The
[video worker guide](../plugins/midnight-thumbnail-video/README.md) describes the recipe
and the codec limits. Both platforms also build two helpers without FFmpeg,
`midnight-thumbnail-video-system` and `midnight-video-playback-system`, which decode a
video with the system's own decoders when the bundled FFmpeg profile has none for it:

- on Windows with Media Foundation: H.264, MPEG-4 Part 2, VC-1 and Windows Media
  Video, Motion JPEG and H.263 video, AAC, MP3 and Windows Media Audio, and with the
  free Microsoft Store extensions HEVC, AV1, VP9 and MPEG-2;
- on Linux with the distribution's own FFmpeg (libavcodec 58 to 63), else GStreamer
  1.x, both loaded at run time (the helpers have no rpath): H.264, HEVC, MPEG-4 Part 2,
  AAC, MP3 and the other codecs those libraries have.

Neither Linux library is required to run Midnight Explorer;
[system requirements](system-requirements.md) lists the optional packages per
distribution. `MIDNIGHT_THUMBNAILERS_OFFLINE=1` requires cached downloads, and
`MIDNIGHT_THUMBNAIL_SDK_CONFIG` names an existing worker SDK bundle.

The [network plugin guide](../plugins/midnight-filesystem-network/README.md) describes the
optional Linux GIO/GVfs runtime and the unavailable and authentication states. On Windows,
**Microsoft Windows Network** lists the computers that network discovery finds, as
Explorer's Network folder does, this computer among them; a computer is listed only when
Windows network discovery is turned on for it (a private network, as Explorer requires).
Any other computer can be opened by typing `\\name` in the panel's path. On
Ubuntu and Mint, network discovery and SMB share browsing use
`gvfs-backends gvfs-fuse wsdd`; install them if missing. `wsdd` finds Windows
computers, and a known server can also be entered as `smb://server/` in a panel's path.

On Linux, open a protected SMB device or share from Network Neighborhood to get
the **Network sign-in** dialog. Enter your username, password and, if required, your
domain or workgroup. **Sign in** retries opening that location. **Cancel** returns
to the panel you were browsing. After a successful sign-in, the app remembers it
for that device in memory until you close Midnight Explorer, so its other shares
and folders open without asking again. It never saves the password to disk, and it
never offers it to another device. If the device later rejects it, for example
because the password changed, the dialog asks again.

On Linux, a **Rename** or a permanent **Delete** (Shift+Delete) that is denied asks for
root permission through the same helper and polkit: the system's own password prompt
appears, and once you authenticate the change is made as root. One prompt serves the
job in that folder and the folders inside it; if the authorization expired (5 minutes
without use, or 30 minutes in all), the prompt appears again. Cancelling the prompt ends
the attempt, and the job does not ask again; the failure then offers Retry, Skip and Cancel
as usual. Once you skipped an item inside a folder that a Delete removes, a later denial
inside that folder does not ask for root permission either, since deleting the rest as root
would delete what you chose to keep. A denied **Delete** to the Trash never asks, since root would delete the item
instead of moving it to your Trash: use Shift+Delete. The root helper never follows a
link, renames without replacing an existing name, and does not delete into a drive or
bind mount mounted inside the folder
([changes with root permission](../SECURITY.md#changes-with-root-permission)). Windows
does not offer this.

Folders that you may not read offer **Retry with authorization**: a listing through
Windows UAC or Linux polkit (`pkexec` and a desktop authentication agent) by
`midnight-elevated-listing`, the [elevated listing helper](glossary.md#elevated-listing-helper), which the build helpers build beside the host. One
consent covers the folder you authorized and the folders inside it for up to 30 minutes
(see below). For a listing the helper lists folders and, on Linux, opens their files
read-only for Midnight Explorer's own reading; it never touches anything outside the folder
you authorized, loads no plugins, reads no file itself, and does not change files or
permissions or store passwords
([authorization boundary](../SECURITY.md#directory-authorization-helper)). Because it runs
as Administrator or root, the host uses it only from beside the running `midnight-explorer`,
and only where no other account can change it:

- The release builds, `build.bat` and `build.sh` record the
  [digest of the matching helper](release-build.md#authorization-helper-digest).
  These builds accept exactly that helper, read through a handle that keeps it unchanged until the
  prompt has started it, in a folder that only you and administrators (on Linux, you and
  root) can change: a per-user installation such as
  `%LOCALAPPDATA%\Programs\Midnight Explorer (MSI)` or a ZIP extracted into your profile,
  as well as `C:\Program Files` or `/opt/midnight-explorer`. A missing or altered helper,
  or a folder that other accounts can change (such as one below a drive root, which
  inherits Modify permission for all authenticated users), is refused.
  The private Windows copy that `build.bat` deploys omits the helper. It cannot
  offer the retry.
- A build without the digest (plain `cargo build` without `MIDNIGHT_ELEVATED_LISTING`)
  requires a folder that only administrators can change. On Windows this means a folder
  on a local fixed drive such as one below `C:\Program Files`. On Linux it means a
  root-owned directory such as `/opt/midnight-explorer` (see
  [Linux desktop launcher](#linux-desktop-launcher)).

Before the **Cannot open folder** message offers the retry, the backend runs these
checks once, without starting anything. When they pass, the message says that your
operating system will ask for permission and offers **Retry with authorization**. When
they fail, it offers no retry and says why instead, for example *Opening it needs
administrator permission, which this installation cannot ask for: its authorization
helper (midnight-elevated-listing.exe) is missing. Reinstall Midnight Explorer to
restore it.*; **Details** names the refused file or folder. Every reason, and what to
do, is in [Troubleshooting](troubleshooting.md#cannot-open-folder-access-denied). On Linux it also says so when
`pkexec` is missing or not root-owned. Whether a desktop polkit agent runs is known only
when the retry asks. To install a build without the digest for authorized listings on
Windows, run a PowerShell started with **Run as administrator** in the checkout, then
start Midnight Explorer from that folder:

```powershell
$target = Join-Path $env:ProgramFiles 'Midnight Explorer'
New-Item -ItemType Directory -Force -Path $target | Out-Null
Copy-Item -LiteralPath _build\release\midnight-explorer.exe, _build\release\midnight-elevated-listing.exe -Destination $target
Copy-Item -Recurse -Force -LiteralPath _build\release\viewers, _build\release\filesystems, _build\release\thumbnailers -Destination $target
```

A folder listed with authorization stays in the panel as it was listed. Your account
still cannot read it, so the panel's status row says *Listed with authorization; not
updated automatically. Folders inside it open without asking again while this panel stays
here.*: changes in the folder are not shown, and nothing lists it again on its own (not a
change in the folder, **Show hidden files**, a finished job or a drive list change).
Sorting keeps the listed rows. The status row's details say what the authorization covers
and until when.

One consent covers the folder and its subfolders, much as a `sudo` session in a terminal
would. While the panel stays inside the folder you authorized:

- entering a subfolder at any depth that your account may not read, going back up to the
  authorized folder, or **Refresh** (Ctrl+R) lists it through the same authorization,
  without a dialog or prompt; each such listing is shown the same way;
- the subfolder marks of its folders (see [Folder row marks](#folder-row-marks)) are
  checked through it too, so a folder that the authorization can read shows **+** or no
  mark, not the red mark of a folder that cannot be read;
- the viewers (F3, the image, text, Markdown, source and PDF viewers and the others) and
  the thumbnails read its files through it (on Windows from 0.7.1). The viewer plugins
  never get root or administrator permission: Midnight Explorer has the helper open the
  file read-only, reads it itself and gives the plugin only its content
  ([content reads](../SECURITY.md#authorized-content-reads)). Thumbnails of such files are
  kept in memory only, never in the thumbnail cache on disk. Files are not read this way
  when the authorized folder is itself a link (the **Cannot open folder** message names
  where it leads before you agree), when the file is a link, or when your account could
  have put the file there: on Linux in a folder that belongs to you or that others may
  add files to, or a hard link with another owner than its folder; on Windows in a folder
  where your account may add files or change the permissions, or a file with more than
  one name (a hard link).

A folder that your account can read is listed and read with your own rights as usual. The
authorization ends when the panel leaves the authorized folder (going up above it, another
drive, a Hot Path, a tab that shows another folder), when the application closes, after 5
minutes without use, or 30 minutes after you consented, whichever comes first. After that,
**Refresh** lists the folder with your account's rights; while access is still denied, the
rows stay and **Cannot open folder** offers **Retry with authorization** again, which asks
your operating system once more. A link, junction or mount point inside the folder that
leads somewhere else is not covered: **Cannot open folder** says that the folder is outside
the authorized folder and offers its own retry; a file reached that way is not read. The
tree view's disclosure does not use the authorization.

Copying, moving, Properties, checksums, folder sizes, comparisons and editors still run
with your account's rights and are denied. Nothing
asks for permission unless you choose **Retry with authorization**.

When **Cannot open folder** says that other accounts on this computer can change the
installation folder, it names the folder and the command that fixes it, for example
`chmod go-w "$HOME/.local/share/midnight-explorer"`. Run the command shown for
your installation and try again without restarting. Folders created under a umask of
`0002` are group-writable. Since 0.7.0 the
updater and **Move to my profile…** create their folders with mode 0755 (0700 for their
private work folders) whatever the umask.

### Windows x64

Install 64-bit PowerShell 7 (`pwsh.exe`) and Python 3.12 or later with its `py`
launcher; the module build helpers run Python through `py -3`, or through a real
`python` when the launcher is absent. `build.bat` checks both before building.

Install the Visual Studio **Desktop development with C++** workload, including
the MSVC x64/x86 tools and a Windows SDK, as described in the
[rustup MSVC prerequisites](https://rust-lang.github.io/rustup/installation/windows-msvc.html),
and its **C++ CMake tools for Windows** component, whose CMake and Ninja compile the HTML
viewer's CEF wrapper. The build finds them in any Visual Studio edition, Build Tools
included; `cmake.exe` and `ninja.exe` already on `PATH` take precedence.
Use the `x86_64-pc-windows-msvc` Rust host toolchain; the GNU/MinGW toolchain is not
supported. The full Visual Studio IDE is optional. The video thumbnailer also needs the
FFmpeg prefix, source archive and libclang described in [Build and run](#build-and-run).

Build from PowerShell or Command Prompt:

```powershell
.\build.bat
.\build.bat release
.\build.bat --validate
.\build.bat release --validate
```

`build.bat [debug|release] [--validate]` accepts its arguments in any order;
`--validate` alone builds debug. It runs `scripts\validate.ps1` after every build
step and before `build.bat` deploys the build to a private installation, so a build
that fails validation is not deployed ([full validation](#full-validation)).

Host-only commands with a normal Rust installation (build the module packages with the
helpers in [Build and run](#build-and-run)):

```powershell
cargo build -p midnight-explorer -p midnight-elevation --locked
cargo build -p midnight-explorer -p midnight-elevation --locked --release
```

Run either executable directly, or let Cargo build and run it. After a successful
build, `build.bat` deploys the complete bundle to a new
[private installation](glossary.md#private-installation-root) (a
`%USERPROFILE%\MidnightExplorer-*` folder) and registers it for that build output by
its launch path and the host executable's SHA-256
([runtime resolution](developer/runtime-discovery.md)). The build output's
`midnight-explorer.exe` then loads its plugins from that protected installation, even when the
checkout is on a shared drive. Without a registration, a build output that other
users can change loads its own plugins and reports the folder once
([shared installations](#shared-installations)). Each `build.bat` run removes the earlier installations it deployed
for the same build output, except any that is still running or selected by another
registration. Concurrent `build.bat` runs for the same build output in one logon
session deploy one at a time. After a raw Cargo build, or after adding or removing
plugin packages, deploy and register explicitly:

```powershell
powershell -NoProfile -File scripts/deploy-private.ps1 -SourceDirectory _build/release -IncludeFilesystems -IncludeThumbnailers -RegisterRuntime -CreateDesktopShortcut
```

Installations made this way (without `-ReplaceBuildDeployment`) are never removed
automatically. Use the original build executable, the **Midnight Explorer** desktop
shortcut, or the private installation path that the command prints. Restart after
deployment. `-IncludeFilesystems` deploys the filesystem packages and
`-IncludeThumbnailers` the image and video workers, with the Media Foundation helpers
that deployment requires beside the FFmpeg ones; the build deployment uses both and
rejects incomplete module installations. Private installations omit
`midnight-elevated-listing.exe`: a denied folder's message then says that permission
cannot be asked for and offers no **Retry with authorization** (see
[Build and run](#build-and-run)), and the deployment output names the requirement too. To point the
desktop shortcut at an existing persistent installation without redeploying, run
`scripts/update-desktop-shortcut.ps1 -InstallationDirectory <installation> -ExpectedExecutableSha256 <sha256>`;
it refuses `build.bat` deployments because later builds remove them. Neither helper
launches the application or changes saved settings.

**Upgrading from earlier builds:** earlier versions left
`midnight-elevated-listing.exe` in folders that you can change (private runtimes,
release ZIPs extracted into your user profile, build output), and their executable
(then named `me.exe`) ran it as Administrator after the UAC prompt, so any program
running as you could have replaced it. Current builds refuse such a copy, so deleting
it loses nothing. Rebuild and redeploy (repeat `-CreateDesktopShortcut` if you use the
shortcut), then delete every older runtime that contains the helper, by default a
`%USERPROFILE%\MidnightExplorer-*` folder, and replace an earlier extracted release
with a current one, or at least delete its `midnight-elevated-listing.exe`. No script
removes these for you.

**Renamed executable:** releases up to 0.5.0 named the executable `me.exe`; it is now
`midnight-explorer.exe`. Settings stay in `%LOCALAPPDATA%\Midnight Explorer`. A
redeployment with `-CreateDesktopShortcut` replaces the Desktop shortcut; point other
shortcuts, pinned taskbar items, "Open with" choices and firewall rules that name
`me.exe` at `midnight-explorer.exe`.

Direct launches:

```powershell
.\_build\debug\midnight-explorer.exe
.\_build\release\midnight-explorer.exe --left "C:\Users" --right "C:\Program Files"
cargo run -p midnight-explorer --locked -- --left "C:\Users" --right "C:\Windows"
cargo run -p midnight-explorer --locked --release
```

For a filesystem smoke check that exits without opening the UI, wait for the
process and read its exit code. It needs the native filesystem package, which
`build.bat` installs. `midnight-explorer.exe` is a GUI-subsystem program: a console neither waits
for it nor shows its standard output, so its volume and entry counts and `--help`
text are visible only through `cargo run` (or a redirected stream):

```powershell
$smoke = Start-Process .\_build\debug\midnight-explorer.exe -Wait -PassThru -ArgumentList '--smoke-test', '--left', 'C:\Users', '--right', 'C:\Windows'
$smoke.ExitCode
cargo run -p midnight-explorer --locked -- --smoke-test --left "C:\Users" --right "C:\Windows"
```

`build.bat` uses `cargo` from `PATH`. Only when there is none and a toolchain exists in
the checkout's `.tools/cargo/` does it use [scripts/cargo.ps1](../scripts/cargo.ps1),
which you can also call directly; it prefers that local toolchain and keeps temporary
files in `_build\tmp`:

```powershell
.\scripts\cargo.ps1 run -p midnight-explorer --locked '--' --left "C:\Users" --right "C:\Windows"
```

Quote the literal `'--'` separator when forwarding application arguments through
that PowerShell helper. Regular `cargo` commands use the ordinary `--` separator.

### Linux / Ubuntu / Mint

Run `./build.sh` or `./build.sh release`. When the native C compiler (`cc`),
`pkg-config` or the development libraries it checks for are missing, the helper builds
in Docker instead: it prepares an Ubuntu 24.04 image with the dependencies and the
pinned Rust toolchain.
Docker must already be running and usable by your user without sudo. The first build
needs internet access; later builds reuse the image and the Cargo cache.

The container mounts the source read-only and runs `build.sh` with the native backend,
so it builds the same host, helper and modules as a native build. It writes output as
your user under `_build/`, whatever the host's `CARGO_TARGET_DIR`; Cargo downloads and
the container's home are cached under `.tools/docker/`. The resulting binaries target
Ubuntu 24.04 or a compatible system and need the usual desktop runtime libraries to
run outside the container.

To choose the build environment explicitly:

```sh
FM_BUILD_BACKEND=docker ./build.sh release
FM_BUILD_BACKEND=docker ./build.sh release --dry-run
FM_BUILD_BACKEND=native ./build.sh release
```

The default is `FM_BUILD_BACKEND=auto`, which selects Docker when the native compiler
or the pkg-config libraries are missing. Native mode uses the host libraries and can
install Rust in your user account without sudo; the native packages come from the
[Linux dependency helper](../scripts/setup-linux.sh) or the package commands of this
section. When a native build lacks a module prerequisite (`python3`, `gpg`,
`perl`, `make`, `xz`, `cmake` or libclang), `build.sh` warns before building. If
Docker's default DNS cannot resolve package servers, set a DNS server for both the
image setup and the build, for example `FM_DOCKER_DNS=1.1.1.1 ./build.sh release`.
This does not change the host's DNS settings.

For native builds, `build.sh` uses Cargo from `PATH`, from
`${CARGO_HOME:-$HOME/.cargo}/bin` or from `.tools/cargo/bin`. If there is none, it
installs rustup with curl (CA certificates are needed) and then the pinned toolchain,
which needs `python3` 3.11 or later to read `rust-toolchain.toml`. New toolchain
caches default to `.tools/cargo/` and `.tools/rustup/` unless `CARGO_HOME` or
`RUSTUP_HOME` is set; this Rust setup needs no sudo.

For native builds, install the compiler, linker and development libraries of the
Linux build. The viewer build helpers also need Python 3.11 or later. The
[Linux dependency helper](../scripts/setup-linux.sh) recognizes Ubuntu and Mint, Fedora
and openSUSE, and prints a package plan by default:

```sh
sh scripts/setup-linux.sh
sh scripts/setup-linux.sh --install --dry-run
```

Only `--install` runs the package manager, with `sudo` when needed; `--dry-run` keeps
it a plan even with `--install`. The helper does not install Rust; native `build.sh`
can. After the build packages it installs the runtime libraries: the application's
desktop libraries, Vulkan and `xdg-utils`, and every shared library that the HTML
viewer's Chromium (CEF) needs (NSS/NSPR, ALSA, ATK/AT-SPI, CUPS, D-Bus, DRM/GBM, Expat,
GLib, Pango/Cairo, X11/XCB and its extensions). When one of those is missing, the HTML
viewer names the missing libraries and the command that installs them instead of
showing the page. Alternatively, install the packages manually. For Ubuntu 24.04 /
Mint 22 (the `t64` package names of those releases):

```sh
sudo apt update
sudo apt install build-essential python3 pkg-config curl ca-certificates gnupg xz-utils perl libclang-dev cmake ninja-build \
    libfontconfig1-dev libfreetype6-dev \
    libxkbcommon-dev libxkbcommon-x11-0 libx11-dev libxcb1-dev libwayland-dev libudev-dev
sudo apt install libfontconfig1 libfreetype6 libxkbcommon0 libxkbcommon-x11-0 libx11-6 libxcursor1 \
    libxi6 libxrandr2 libxcb1 libwayland-client0 libudev1 libvulkan1 xdg-utils \
    libnss3 libnspr4 libasound2t64 libatk1.0-0t64 libatk-bridge2.0-0t64 libatspi2.0-0t64 \
    libcups2t64 libdbus-1-3 libdrm2 libexpat1 libgbm1 libglib2.0-0t64 libpango-1.0-0 \
    libcairo2 libxcomposite1 libxdamage1 libxext6 libxfixes3
```

Fedora 44+ (maintained desktop release, x86-64) installs the runtime libraries by
soname, a package capability that names no package:

```sh
sudo dnf install gcc gcc-c++ make python3 pkgconf-pkg-config fontconfig-devel freetype-devel \
    curl ca-certificates gnupg2 xz perl clang-libs clang-devel cmake ninja-build \
    libxkbcommon-devel libxkbcommon-x11-devel libX11-devel libXcursor-devel \
    libxcb-devel wayland-devel systemd-devel xdg-utils
sudo dnf install 'libfontconfig.so.1()(64bit)' 'libfreetype.so.6()(64bit)' \
    'libxkbcommon.so.0()(64bit)' 'libxkbcommon-x11.so.0()(64bit)' 'libX11.so.6()(64bit)' \
    'libXcursor.so.1()(64bit)' 'libXi.so.6()(64bit)' 'libXrandr.so.2()(64bit)' \
    'libxcb.so.1()(64bit)' 'libwayland-client.so.0()(64bit)' 'libudev.so.1()(64bit)' \
    'libvulkan.so.1()(64bit)' 'libnss3.so()(64bit)' 'libnssutil3.so()(64bit)' \
    'libsmime3.so()(64bit)' 'libnspr4.so()(64bit)' 'libplc4.so()(64bit)' 'libplds4.so()(64bit)' \
    'libasound.so.2()(64bit)' 'libatk-1.0.so.0()(64bit)' 'libatk-bridge-2.0.so.0()(64bit)' \
    'libatspi.so.0()(64bit)' 'libcups.so.2()(64bit)' 'libdbus-1.so.3()(64bit)' \
    'libdrm.so.2()(64bit)' 'libexpat.so.1()(64bit)' 'libgbm.so.1()(64bit)' \
    'libglib-2.0.so.0()(64bit)' 'libgobject-2.0.so.0()(64bit)' 'libgio-2.0.so.0()(64bit)' \
    'libpango-1.0.so.0()(64bit)' 'libcairo.so.2()(64bit)' 'libXcomposite.so.1()(64bit)' \
    'libXdamage.so.1()(64bit)' 'libXext.so.6()(64bit)' 'libXfixes.so.3()(64bit)'
```

openSUSE Leap 16.x / Tumbleweed (x86-64); then install the same runtime libraries as
for Fedora, with `sudo zypper install` and the same quoted capabilities:

```sh
sudo zypper install gcc gcc-c++ make python3 pkg-config xdg-utils \
    curl ca-certificates gpg2 xz perl clang-devel cmake ninja \
    'pkgconfig(fontconfig)' 'pkgconfig(freetype2)' 'pkgconfig(xkbcommon)' \
    'pkgconfig(xkbcommon-x11)' 'pkgconfig(x11)' 'pkgconfig(xcursor)' \
    'pkgconfig(xcb)' 'pkgconfig(wayland-client)' 'pkgconfig(libudev)'
```

The openSUSE command asks Zypper for pkg-config capabilities so that it selects the
distribution's development packages. The Fedora and openSUSE instructions have not
been tried on clean native machines yet. Keep the distribution's normal security
policy enabled. See
[Fedora's C++ setup](https://developer.fedoraproject.org/tech/languages/c/cpp_installation.html)
and the [Zypper manual](https://manpages.opensuse.org/Tumbleweed/zypper/zypper.8.en.html).

For command-line execution, the launcher uses the first installed terminal of this
list: the Debian/Ubuntu `x-terminal-emulator` alternative (your configured default),
then the current desktop's terminals (Konsole on KDE; GNOME Terminal, then Ptyxis on
GNOME; Xfce Terminal on Xfce), the other desktops' terminals, and `xterm` last. When
the alternative points to one of these five, also through a Debian `.wrapper` script,
that terminal is started directly with its own options; another configured terminal
is started through the alternative with `-e`. Ptyxis, the default terminal of GNOME 47
and later (Ubuntu 25.10, Fedora Workstation), is started as its own instance
(`ptyxis -s --`), so like the others it stays the launched process until its window
closes. GNOME Console is not recognized; install one of the listed terminals, for
example `sudo dnf install ptyxis` or `sudo zypper install xterm`.

The terminal receives only its own options and two file paths: a fixed helper script
and a request file with the shell, the submitted command or the program to run. Both
are kept in a private folder, `$XDG_RUNTIME_DIR/midnight-explorer/terminal`, because
some terminals rewrite their command's arguments (Ptyxis replaces `$NAME` and `${NAME}` in them). The
helper deletes the request as soon as it has read it. Without a usable
`XDG_RUNTIME_DIR` (for example under `su`), the helper and its data are passed as
arguments instead, which Ptyxis can change.

To install Rust manually, use the [official rustup instructions](https://rust-lang.org/tools/install/),
then open a new terminal or load rustup's environment with `. "$HOME/.cargo/env"`.
The Linux helper accepts
`./build.sh [debug|release|clean] [--install-deps] [--dry-run] [--validate] [--acceptance]`:

```sh
./build.sh
./build.sh debug
./build.sh release
./build.sh --dry-run
./build.sh --validate
./build.sh release --validate --dry-run
./build.sh --acceptance
FM_BUILD_BACKEND=native ./build.sh debug --install-deps --dry-run
FM_BUILD_BACKEND=native ./build.sh debug --install-deps
```

- With no profile, debug is selected. The helper requires Linux; on any other system
  it stops with exit status 2.
- `--install-deps` selects the native backend and installs the host packages through
  the dependency helper. It is rejected with `FM_BUILD_BACKEND=docker`.
- `--dry-run` prints the selected setup and build plan without installing packages or
  Rust and without compiling.
- `--validate` runs `scripts/validate.sh` after the last build step; with `--dry-run`
  it prints the validation plan and its commands as well
  ([full validation](#full-validation)). Validation needs the native backend: with
  `FM_BUILD_BACKEND=docker`, or when `auto` would select Docker, `build.sh` refuses
  `--validate` with exit status 2 before building, because the Docker build image has
  no X11 test display (Xvfb), mounts the source read-only and has not been tested for
  this.
- `--acceptance` runs `scripts/acceptance.sh` after the last build step, with either
  backend (the suite renders with Slint's software renderer and needs no display); see
  [the acceptance suite](developer/acceptance.md). It never runs as part of
  `cargo test`, CI or `--validate`; CI only checks that it compiles. With
  `--validate --acceptance` both run, and the first failure decides the exit status.
  On Windows, `pwsh -File scripts\acceptance.ps1` builds and runs the suite (`--list`,
  `--only`, `--scale`, `--dry-run`; see the acceptance guide).
- `clean` cannot be combined with `--install-deps`, `--validate` or `--acceptance`.

Build only the host with Cargo (build the modules with the helpers in
[Build and run](#build-and-run)):

```sh
cargo build -p midnight-explorer -p midnight-elevation --locked
cargo build -p midnight-explorer -p midnight-elevation --locked --release
```

Preview or remove repository build output with:

```sh
./build.sh clean --dry-run
./build.sh clean
```

Clean removes only the repository's `_build/`, whatever `CARGO_TARGET_DIR` says, so
native output in a custom `CARGO_TARGET_DIR` must be removed separately. It keeps
`.tools/` (including the `.tools/docker/` caches), the Docker dependency image and the
legacy `_build/docker/` cache. It refuses a symbolic-link `_build` and checks the Linux
mount table before removing anything: a mount or bind mount below `_build/` (outside
the kept `_build/docker/`) stops it, and so does missing, unreadable or malformed
mount information. It needs no Cargo, Docker, network or sudo.

Run in a graphical desktop session with X11 or Wayland and working graphics
drivers. Slint's [Winit backend documentation](https://docs.slint.dev/latest/docs/slint/guide/backends-and-renderers/backend_winit/)
describes the display and runtime libraries. The normal renderer is FemtoVG-WGPU.

```sh
./_build/debug/midnight-explorer
./_build/release/midnight-explorer --left "$HOME" --right /tmp
cargo run -p midnight-explorer --locked -- --left "$HOME" --right /tmp
cargo run -p midnight-explorer --locked --release
```

The filesystem smoke check does not require a display; like browsing, it needs the
native filesystem package:

```sh
./_build/debug/midnight-explorer --smoke-test --left "$HOME" --right /tmp
```

Linux discovers already-mounted filesystems through `/proc/self/mountinfo`;
mounting or safely ejecting devices is not implemented.

For other Cargo commands, [scripts/cargo.sh](../scripts/cargo.sh) keeps temporary
files in `_build/tmp/` too, for example `sh scripts/cargo.sh test --workspace --locked`.
It forwards its arguments to `cargo` on `PATH` and returns Cargo's exit status.
When Windows and WSL use the same checkout, give Linux its own output folder:
`CARGO_TARGET_DIR="$PWD/_build/linux" sh scripts/cargo.sh test --workspace --locked`.

### Linux desktop launcher

Ubuntu GNOME resolves the running application's icon through an installed
desktop entry, including in X11 sessions. Native Wayland also uses the matching
application ID and desktop entry; the window icon itself is not used there.

Midnight Explorer registers itself: at each start (not `--smoke-test` or
`--ui-smoke-test`) a background thread makes sure that
`$XDG_DATA_HOME/applications/io.github.TomasJelinek.MidnightExplorer.desktop`
(default `$HOME/.local/share`) exists and starts an existing executable, and that
`icons/hicolor/256x256/apps/io.github.TomasJelinek.MidnightExplorer.png` there is the
application's icon (`desktop_entry.rs` in `midnight-platform-linux`). A missing entry,
or one of Midnight Explorer's whose `TryExec` does not name an existing executable by
its absolute path (moved, deleted, or a bare name, which the desktop session's `PATH`
may not hold even when a terminal's does), is written as the script below writes it,
naming the running executable by its absolute path. An entry that starts an existing
copy by its path is kept, so the launcher keeps starting the copy it named. When a
system-wide entry of the same name exists (in `$XDG_DATA_DIRS`, as the `.deb` and `.rpm`
install it), startup removes a generated per-user entry if its executable is gone and the
entry matches what Midnight Explorer generated. If the launcher is missing after switching
from a build or archive to a system package, run `midnight-explorer` from a terminal once
to trigger this cleanup. Another program's file or a symbolic link at the entry's name
is never replaced. A copy started from an AppImage
names the AppImage file (`$APPIMAGE`) in its entry, not the executable inside its
temporary mount. The icon is always rewritten when it differs (a link there is replaced,
not followed).
`MIDNIGHT_DESKTOP_ENTRY=0` turns registration off, for packages that install their
own entry. The dock shows the icon for windows opened after the entry exists; the
first start normally writes it before its window opens.

To register a particular build, for example one that is not running, use the script
from the repository root:

```sh
python3 -B scripts/install-linux-desktop.py
```

For another existing executable, use
`python3 -B scripts/install-linux-desktop.py --executable _build/custom/debug/midnight-explorer`.
The script installs the desktop entry and the committed icon under `$XDG_DATA_HOME`
(default `$HOME/.local/share`), with an absolute executable path, and invalidates
the icon theme cache. It leaves the application and its plugins in place and needs
no change to the graphical session's `PATH`. Restart Midnight Explorer after
registration to refresh its running icon. Register again after moving the checkout or
selecting another build.

For a separate per-user installation of the debug build:

```sh
install -Dm755 _build/debug/midnight-explorer "$HOME/.local/bin/midnight-explorer"
install -Dm755 _build/debug/midnight-elevated-listing "$HOME/.local/bin/midnight-elevated-listing"
mkdir -p "$HOME/.local/bin/viewers" "$HOME/.local/bin/filesystems" "$HOME/.local/bin/thumbnailers"
cp -R _build/debug/viewers/. "$HOME/.local/bin/viewers/"
cp -R _build/debug/filesystems/. "$HOME/.local/bin/filesystems/"
cp -R _build/debug/thumbnailers/. "$HOME/.local/bin/thumbnailers/"
python3 -B scripts/install-linux-desktop.py --executable "$HOME/.local/bin/midnight-explorer"
```

A build without the helper's digest offers no **Retry with authorization** in a
per-user installation; the denied folder's message says why: the root helper would
come from a directory that its user can change. A build with the digest accepts a
directory that only you and root can change (owned by you or root, not group- or
world-writable, on a filesystem not mounted `nosuid`) when the helper has the shipped
content. Otherwise, install system-wide into a directory that only root can change:

```sh
sudo install -d -m 755 /opt/midnight-explorer
sudo install -m 755 _build/debug/midnight-explorer _build/debug/midnight-elevated-listing /opt/midnight-explorer/
sudo cp -R _build/debug/viewers _build/debug/filesystems _build/debug/thumbnailers /opt/midnight-explorer/
sudo install -m 755 scripts/install-html-viewer-apparmor.sh /opt/midnight-explorer/
python3 -B scripts/install-linux-desktop.py --executable /opt/midnight-explorer/midnight-explorer
```

Where AppArmor restricts user namespaces (Ubuntu 23.10 and later), the HTML viewer of
this installation then needs its profile once:
`sudo /opt/midnight-explorer/install-html-viewer-apparmor.sh`. The machine has one
such profile, so installing it for another installation moves the permission there.

**Upgrading from earlier builds:** earlier versions left `midnight-elevated-listing`
in directories that you can change, and their executable (then named `me`) ran it as
root through polkit even there: these instructions installed
`$HOME/.local/bin/midnight-elevated-listing`, release archives contain it beside the
executable (so an archive extracted into a folder you own has it there), and build
output holds it beside the executable. Any program running as you could have replaced
it. Current builds refuse such a copy, so deleting it loses nothing: delete
`$HOME/.local/bin/midnight-elevated-listing`, rebuild, and replace an earlier extracted
release with a current one, or at least delete its `midnight-elevated-listing`.

**Renamed executable:** releases up to 0.5.0 named the executable `me`; it is now
`midnight-explorer`. Settings stay in `$XDG_CONFIG_HOME/midnight-explorer`. Run
`scripts/install-linux-desktop.py` again: it replaces the desktop entry, whose `Exec`
named the old executable. Delete an earlier per-user copy such as
`$HOME/.local/bin/me`.

Registration uses only the dedicated `io.github.TomasJelinek.MidnightExplorer`
desktop-entry and icon paths. The script refuses symbolic links in those paths and an
unrelated existing desktop entry. These commands do not make Midnight Explorer the
default file manager.

### Rendering diagnostics

GPU acceleration is optional. Normal rendering uses Slint FemtoVG-WGPU with
system-font fallback. On Windows it allows Vulkan and Direct3D 12 and uses Vulkan
when a Vulkan driver is present. The application sets no power preference, so wgpu
takes the first suitable adapter the drivers list (on a laptop with two GPUs usually
the integrated one); `WGPU_POWER_PREF=high` prefers a discrete GPU for a run, as
does the per-application graphics preference in Windows Settings. An explicit
`WGPU_BACKEND`, such as `dx12`, replaces the backend choice. On Linux the renderer uses
Vulkan (`WGPU_BACKEND=gl` selects OpenGL). Windows and Linux share one hardware device
across windows to shorten viewer startup. Windows checks that the adapter can present a
window on each attached display; with that device, new windows (a job's progress window,
a viewer) also skip Slint's own GPU check, which took about 165 ms per window. If that check or device creation fails, Slint selects
a device per window. Set `MIDNIGHT_SHARED_WGPU=0` to use per-window devices for a run.

When default GPU selection or initial window/device setup fails before the first
window is shown, the app retries once with Slint's software renderer, which draws on
the CPU. The first process
waits for that software child and exits with the child's own status (codes that do
not fit an exit byte become 1). Existing file operations and already visible windows
are never restarted by this startup recovery. An explicit `SLINT_BACKEND` choice is
respected and is never replaced by the retry; `--software` selects the software
renderer. [Environment variables](system-requirements.md#environment-variables) lists
every renderer setting:

```sh
cargo run -p midnight-explorer --locked -- --software
```

The UI smoke check and `--snapshot FILE.png` need a working display; see
[Checks](#checks). The software renderer does not draw bitmap (color) emoji.
For WGPU diagnostics only, `SLINT_WGPU_CPU=1 ./_build/debug/midnight-explorer` permits a CPU adapter.
This still needs the graphics runtime and fonts, and says nothing about GPU
performance.

### Full validation

`build.bat --validate` and `./build.sh --validate` run, after the build,
[scripts/validate.ps1](../scripts/validate.ps1) (Windows) or
[scripts/validate.sh](../scripts/validate.sh) (Linux). Each also runs on its own, for
example `pwsh -NoProfile -File scripts\validate.ps1` or `bash scripts/validate.sh release`.
They run the tests that CI ([ci.yml](../.github/workflows/ci.yml)) runs for the host
platform, with CI's own test commands and in CI's job order, and build only what those
tests need:

- the public API/SDK and protocol workspace tests, the C/Rust ABI layout test and
  the plugin, worker and web SDK release bundles (CI's `public-sdk` and
  `public-worker-sdk` jobs run on Linux only; Windows validation runs them as well,
  since its plugin steps need the bundles);
- the tests of the independent viewers, the viewer ABI conformance fixture, the image
  and PDF viewers, the image thumbnailer, the archive worker (with its release package
  and fixture export) and the filesystem API with the native and network filesystem
  plugins, with CI's test commands (for the viewers those of their `scripts/ci.*`)
  and the package builds that the private test installation needs;
- the tests of CI's `scripts-and-lint` and `check` jobs: the script and native helper
  tests, the PowerShell deployment tests under PowerShell 7 and 5.1 (Windows), every
  workspace test target including doc tests (CI's own
  [gates](developer/test-execution.md#full-validation), retiring nothing and
  running every gate), and the ignored tests that need installed packages, against a
  private test installation of the packages that the previous item builds; on Linux also the Trash and
  isolated X11 tests;
- CI's `release` job for the selected profile (default debug): the host build and
  its installed filesystem smoke test.

Two steps that CI does not run are included when their inputs exist: the HTML
viewer's tests without native CEF, and the video thumbnailer's tests with an FFmpeg
9.0.2 prefix (on Windows from `MIDNIGHT_FFMPEG_PREFIX`,
`MIDNIGHT_FFMPEG_SOURCE_ARCHIVE` and `LIBCLANG_PATH`; on Linux the one a normal build
prepared). That video step also runs the tests of the platform decoder helpers, which
CI runs in its `thumbnail-video-platform` job; validation has no separate step for that
job, so without an FFmpeg prefix those tests do not run either. Tests always use the
debug test profile; the independent modules use the profiles their CI jobs use. A step
whose prerequisite is missing is skipped with the reason, never silently left out: for
example PowerShell 7 or the MSVC tools for the AV1 decoder bootstrap, a classic-zlib
Python for the web SDK, cached pinned downloads in an `--offline` run, Xvfb, or the
other platform's steps. A step whose required step failed or was skipped is skipped
too. Validation continues after a failure and ends with a table of every step (PASS,
FAIL or SKIPPED, duration and passed/failed/ignored test counts); step logs, the
summary and, on Windows, the generated step scripts stay in
`_build/validate/logs/<run>/`.

Exit status: 0 when no step failed, 1 when one failed (or, with `--strict`, when a
step was skipped for a missing prerequisite or a step it needs; other-platform steps
never count), 2 for invalid arguments and 127 when cargo, rustc (it must be on `PATH`)
or Python 3.12+ is missing. Without `--strict`, a run in which a CI step was skipped
that way still passes, but a `WARNING: N CI step(s) SKIPPED ...` line before the result
names those steps. `build.bat` returns that status, and `build.sh` exits with it. The
scripts also take:

- `--offline` (as does `CARGO_NET_OFFLINE=true`), which forbids downloads;
- `--dry-run`, which prints every step with its commands and the reason for any skip;
- `--jobs N`, which limits every build and test to N parallel jobs and test threads
  (default: all logical CPUs);
- `--only ID[,ID...]`, which runs the named steps and the steps they need;
- `--plugin-sdk`, `--worker-sdk` and `--web-sdk`, which test against an already
  packaged bundle, as CI's plugin jobs do.

A cold first run compiles every independent module and the workspace tests; see the
[test execution guide](developer/test-execution.md#full-validation) for the
steps, the environment and how validation differs from CI.

## Controls

See the [complete keyboard map](keyboard-shortcuts.md) for every default key,
where it applies and which keys stay with text editing. Options › Keyboard can
change, remove or restore each binding; menus, tooltips and the footer show the
current keys. Terms such as [panel](glossary.md#panel), [tab](glossary.md#tab) and
[views](glossary.md#views) are defined in the [glossary](glossary.md).

### Selection, hidden files and filename search

- The plain key includes folders; with Shift it acts on files only. Ctrl+A selects
  top-level files and folders; Ctrl+Shift+A selects top-level files only. Both replace
  selection and clear nested marks. Ctrl+D clears all selected files and folders,
  including marked inline descendants; Ctrl+Shift+D deselects files only and keeps the
  folder marks. Ctrl+I inverts top-level files and folders; Ctrl+Shift+I inverts files
  only. (Before 27 November 2026 Ctrl+A and Ctrl+I acted on files only and their Shift
  variants on files and folders; keys you set yourself in Options › Keyboard stay as
  you set them.) This works inside archives too. The parent `..` is excluded; text editors retain
  normal editing. Alt+Up / Alt+Down move the cursor to the previous / next selected
  item, without wrapping.
- Ctrl+= or keypad + opens **Select files**, and Ctrl+− or keypad − **Deselect
  files**. Choose **Masks**, **Regex** or **Expression**, enter a pattern using the
  panel filter's syntax and press Enter. For example, use `*.txt;*.md` in Masks mode
  or `kind = file and size >= 10MiB` in Expression mode. **Case sensitive** controls
  name matching. **Include folders** applies the pattern to folders too. Both dialogs
  reopen with the most recent choices, starting with the mask `*`. Only
  shown rows change, and marks on rows that do not match stay. A name that is not
  valid Unicode (Linux) is matched by its readable characters, each unreadable byte
  sequence counting as one character that only `*` or `?` matches: `*.txt` takes such a
  `.txt` file and other masks do not (Find by name works the
  same way; the panel filter keeps such names visible). In inline trees the
  subfolders of expanded branches take part too when Include folders is chosen.
  Keypad * inverts files, and folders as well when Include folders is chosen
  (without a keypad, Ctrl+Shift+I or Ctrl+I). The number-row + − * keys type into
  filename search; F10 › Selection offers the same three commands.
- Ctrl+H (**Show hidden files**) hides or shows dot-names on Linux and macOS and
  entries with the hidden attribute on Windows, in both panels, archives and inline
  trees. It is also in F10 › Panels and navigation, each panel's View menu and
  Options › General, and is saved; hidden entries are shown by default. The panel
  re-reads in place: the cursor moves to the nearest shown row, marks on hidden
  entries are dropped and the status line counts the hidden entries. Operations, Ctrl+A, folder sizes
  without a selection and Compare directories work on the shown entries; a selected
  folder is still copied, moved, deleted or measured with all its contents. Find
  searches hidden entries too.
- Type in the file panel to search filename prefixes, always Unicode
  case-insensitively. The matching prefix is colored; Up/Down visits matches and
  Escape exits. **Show only filename search matches** in Options › General hides the
  other names while typing. The search only moves the cursor: F3, F5, F8 and the
  other commands close it and act on the selection or the focused row, even one
  that does not match. Enter opens only a matching row; otherwise it opens nothing
  and the status line says that no name matches.

### Views, tabs, Hot Paths and navigation

- Alt+2 / Alt+3 / Alt+5: Brief / Detailed / Thumbnails view in the active panel, also
  offered in each panel's View menu and in F10 › Panels and navigation.
- Tab / Shift+Tab: switch the active file panel.
- Ctrl+T / Ctrl+W: add / close a folder tab in the focused panel; the last tab stays.
- Ctrl+Shift+T: reopen the tab most recently closed in the focused panel, in its
  former place, at its folder (or archive or network location), sort and cursor;
  pressed again, the one closed before it. Each panel remembers its last 128 closed
  tabs until the application exits; they are not saved, so a new start has none.
  Also F10 › Panels and navigation › Reopen closed tab.
- Ctrl+Tab: focus the command editor; press again to return to the active panel.
  Ctrl+Shift+Tab selects the previous folder tab. Captions follow the folder name;
  full paths are in tooltips. Tabs restore their order, locations and active position
  after restart; explicit `--left`/`--right` arguments override that panel. Such a
  start path is saved with the next change that saves settings (a setting, a tab
  or a panel's folder), not at startup: a start that changes nothing writes no
  settings, also not at exit. A relative `--left`/`--right` path is resolved against the
  working folder; started in a working folder that was deleted (or cannot be read), the
  application still starts, with your home folder in its place, and only a relative
  start path then fails. Middle-click also closes a tab, and a double-click
  on the empty space after the tabs opens a new one. Tabs shrink uniformly before
  revealing scroll arrows.
- Ctrl+U: swap the complete panels while keeping their operations and active content.
  Drag the divider for unequal widths; double-click it to center the panels.
- Ctrl+Shift+1–9: select a numbered tab. Tabs sit below the drive toolbar.
- Hot Paths save folders, folders inside archives (also inside archives inside
  archives, up to the four archive levels that open) and Network locations, each
  location once and at most 64, shown by their whole path without separate names, for
  example `D:\data\a.zip\docs\b.7z\inner`. Opening one opens every archive on the way
  again; when one of them no longer opens, the error names which archive of the path
  it is. The toolbar star is filled when the active panel's folder is saved and
  outlined otherwise. Clicking the star adds the current folder. A new one
  takes the first free number of **1–9, 0**, which the menus show. By default,
  Ctrl+number opens the numbered Hot Path in the focused panel, and typing a plain
  digit starts or extends a filename search. Use the bare number in the open drive
  dropdown to choose its Hot Path. Ctrl+Shift+Plus or
  Ctrl+Shift+= adds the current folder, and Ctrl+Shift+0 saves it on the tenth row,
  number 0, and moves the paths from there down a row; in a list of fewer than ten
  paths it goes last and takes the next number. A folder saved already moves to that
  row. Adding one shows "Added to Hot Paths" (or "Already in Hot Paths", or "Moved to
  Hot Path" and its new number) with the path just below
  the Hot Paths button. The message stays visible for three seconds before fading and
  leaves keyboard focus in place. A Hot Path's number is its place in the list:
  **Manage Hot Paths** shows numbers 1 to 9 and 0 in front of the first ten rows and
  the assigned panel shortcut in the right column. To give a path another number,
  drag it by the handle in front of it to another row, or select it and press
  Alt+Up or Alt+Down. The paths between move by one row and take the
  numbers of their new rows. While you drag, the rows show the new order before you
  release, and no tooltip covers them.
  × removes a path (the folder is kept) and the paths below it move up a number. A new
  path goes last and takes the next number. Saved paths also appear in the full drive
  dropdown, without extra buttons on the drive toolbar.
  See [archive formats](archive-formats.md) and the
  [Network Neighborhood plugin](developer/network-filesystem.md).
- Left click: focus the row and its panel; Ctrl+click toggles selection, Shift+click
  selects an inclusive range, Ctrl+Shift+click adds that range. The range starts at
  the row last clicked or Ctrl+clicked, the same in Detailed, Brief and Thumbnails;
  once the cursor moved without Shift (the cursor keys, Space, Insert, a filename
  search or a jump to a selected row) or Deselect all, Select all or Invert changed
  the selection, it starts at the cursor's row instead. Accepted gestures
  appear immediately while backend confirmations arrive. Panel status shows
  selected file/folder counts.
- Enter / unmodified left double click: enter a directory or open a file in its
  default system application. On Linux, executable ELF programs run directly, and
  executable files that start with `#!` and executable `.sh` files run in a
  terminal; other files, including those without execute permission, open in their
  default application. Directory links stay inside the file manager.
- Each panel's details strip shows the focused name, exact byte size, date/time and
  attributes. For native entries, it shows attribute letters on Windows, explained
  in the tooltip, or permissions such as `-rwxr-xr-x (0755)` on Linux. For archive
  members, it shows the recorded permissions and attributes. Click a field to copy
  its value. Right-click or Ctrl+click the name to copy the full native path. The free
  space at the right copies too. A click copies without taking the keyboard: the file
  list keeps it, as after a right click on the path.
  It follows the volume while the application runs: it is read again with every
  listing of the folder (including the automatic one after a change), while a Copy,
  Move, extraction or Delete writes to or removes from that volume and once it ends,
  when a tree refreshes and when the window gains the focus; and on an internal
  SSD or hard disk every five seconds while the window is not minimized. Network,
  removable and unclassified volumes are not read periodically. A re-read never
  blanks the shown value.
- Backspace, Ctrl+PageUp or the menu's Parent folder: parent directory. The `..` row
  and the path bar's segments also lead up.
  Shift+Backspace, Ctrl+Backspace or Ctrl+\ goes to the root: of the drive or
  filesystem, of the archive inside an archive, or of Network in a Network location.
  Ctrl+PageDown enters the focused folder and never opens a file.
- Alt+Left / Alt+Right: back / forward history; adjacent dropdowns choose a
  particular history entry. History has native folders and folders inside archives
  alike: entering an archive, an archive inside it or one of their folders, and
  leaving an archive, count like entering and leaving a folder, in each tab. Back to an
  archive that the panel has left, or closed, opens it again at the same folder,
  asking for a password again where one is needed; an archive that is gone or no
  longer opens leaves the panel where it was and says why. Click a highlighted path
  prefix to visit its ancestor.
  Right-click the prefix to copy it to the clipboard without navigating.
- Arrow keys, Page Up/Down, Home/End: move the cursor. In Detailed view Page Up/Down
  move by the rows the panel shows.
- Space / Insert: toggle selection and advance, clamped at the last row. Space
  also measures the focused folder's size; links inside it are not followed.
- Ctrl+R, Ctrl+F9, the toolbar's Refresh or the menu's Refresh everything: refresh
  everything the application shows of the file system. Both panels read their folders
  again, with their free space, and the drive list, with each drive's free space, and
  the desktop's places are listed again. The other panel keeps Find results, a
  folder it is still loading, an archive and a folder listed with authorization;
  Refresh in that panel reads it again.

### Menus, command line and terminal

- Press F10 or click **F10 Hotkeys** to open **Hotkeys Overview**. It lists file
  operations, selection, panel navigation/view controls, Find, comparisons,
  checksums, Hot Paths, Options and Jobs. Type an action name or shortcut to search,
  or narrow the results by category. Ctrl+F returns to the search field.
  Each entry shows every key assigned to its command,
  as Options › Keyboard lists them (under the label when the row is too narrow for
  both), and unavailable operations remain visible but disabled.
- F1 shows the keyboard help and Alt+F4 exits. F9 opens the User menu: the command
  line, Hot Paths, Properties, folder sizes, Checksums and each configured Custom
  Command; without Custom Commands it offers **Set up…**, which opens Options ›
  Custom Commands.
- Ctrl+Shift+S or Ctrl+Shift+F10: calculate selected folder sizes, or all folders when
  none are selected; press again to cancel. Partial/running values are marked; links
  inside the folders are not followed. Pressed while the panel re-reads its folder (a
  change on disk, a refresh), the calculation starts when the re-read ends.
- Ctrl+[ / Ctrl+]: insert the left/right path at the caret or replace the selection.
  The physical bracket keys also work with Shift and with non-US layouts.
  Ctrl+P inserts the active path. Directory insertions end with a native path
  separator, without doubling an existing one.
- Ctrl+Enter appends the focused filename and a space to the command draft, ready
  for the next argument. On Linux a file that starts a command is written
  `./name`, so the program in this folder runs: the draft is empty, ends with `;`,
  `|`, `&` or `(`, or ends with a word that runs the next one, such as `sudo`,
  `xargs`, `time` or `then`. A name that begins with `-`, `~`, `#` or `=` is always
  written `./name`, so the shell reads it as a name rather than an option, a home
  folder or a comment; folders and files in argument position are written as they
  are. In a Find
  results panel, Ctrl+Enter appends the focused result's absolute path, without a
  space. Ctrl+Shift+P appends the full native path. Insertion preserves the name's
  exact spelling and never submits the command.
- Alt+F1 / Alt+F2: open the left / right panel's drive choices. Ctrl+F3 / F4 / F5 / F6
  sort by name / extension / modified time / size; repeat to reverse the order. The
  sort menu and the Detailed view's headings also sort by the optional columns.
- Ctrl+F1 or Ctrl+L describes the volume that holds the active panel's folder (inside
  an archive, the volume of the archive file): its name, filesystem, capacity and
  storage type. See [drive information](drive-information.md).
- Enter in the command editor: open the system terminal in the active directory
  and run the submitted command. Inside an archive, the prompt and terminal use
  the folder containing the outermost archive file. Insertion alone never executes a command.
- The full command directory ends with `>`. Its history dropdown restores the
  selected draft without running it. The latest 100 unique exact strings are
  persisted (up to 1MiB aggregate text); recalling never enables elevated mode.
- The terminal icon opens a new interactive terminal in the active folder and
  preserves the command draft. Its adjacent arrow chooses PowerShell/cmd on Windows
  or Terminal/Terminal (sudo) on Linux. Switching shells keeps the draft and caret.
  The next Run or Enter submits the draft to the selected shell. Sudo selection is session-only.
  Linux uses the executable shell in `$SHELL`, with Bash/sh fallbacks, and reads
  its normal interactive configuration. A missing/basic prompt gets a dynamic
  user/host/current-directory default without replacing custom shell prompts.
  Ctrl+click on the icon (or Ctrl+Enter / Ctrl+Space while it has the keyboard focus)
  opens the selected shell elevated: as administrator after Windows asks for
  consent, or as a root shell through sudo on Linux. Windows refuses, before asking,
  a folder on a network or `subst` drive of your own sign-in, which programs run as
  administrator do not see. This command has no default key and is in F10 › Tools.
- The compact terminal icon and navigation controls explain themselves through
  tooltips. Drive tooltips show free space and volume names; expanded
  drive choices include those details. Quick buttons and their dropdown share
  discovered drives and special locations, with full-path tooltips. Windows shows
  drives by their letters. Linux shows each drive by a short name instead of its
  mount path: `/` for the root, its volume label or its mount folder, and for a
  location opened through GVfs its location ("data on nas"), with folders of the path
  added where two names would be the same; the tooltip and the accessible description
  give the whole path, and a shortened name is spelled out in the tooltip and the
  dropdown ([drive names](drive-information.md#drive-names)). The location
  menu button shows a neutral icon instead of repeating the current drive letter;
  its tooltip names the current drive (for a special folder, the drive that holds
  it; for a detected native network path, Network). Its dropdown uses the available
  window height; named OneDrive accounts remain in the menu while the toolbar shows
  one primary OneDrive shortcut. Drives and actions use system icons where
  available and built-in icons otherwise.

### Options

- The top toolbar's Options gear groups settings into pages, listed in the order users
  look for them: General, Appearance, Colors, Previews, Archives, Editors, Comparators,
  Custom Commands, Keyboard and Plugins ([why this order](developer/dialog-ergonomics.md#options-page-order)).
  General holds the filename search filter, hidden files, readable or exact-byte
  sizes, the number of simultaneous disk operations (Automatic, up to 4, or 1–32), command history persistence/Clear and
  the Updates choices (check at startup, include preview releases).
  Under **Disk operations**, [**Keep replaced files for recovery**](disk-operations.md#keep-replaced-files-for-recovery)
  is off by default. Turn it on and choose **OK** to keep originals in the private
  folders named in the completion notice or job details. Turning it off leaves
  existing recovery folders untouched. Failed operations may still leave recovery
  files and report their locations.
  **Show system folders in drive controls** is on by default. Clear it to hide folder
  shortcuts such as Desktop, Documents, and Videos from the quick drive buttons and
  their dropdown. Drives, Network, and the Recycle Bin or Trash remain available.
  In **Appearance**, choose a **Dark theme** and a **Light theme**. Midnight Explorer
  uses the matching choice at startup and when your operating system switches appearance.
  The 32 dark choices default to **Dark** and the 16 light choices to **Light**.
  While Options is open, the theme you picked last, dark or light, is previewed in the
  whole application whatever the system appearance. **OK** saves both choices and shows
  the one that matches the system appearance; **Cancel** restores the previous theme.
  The same page offers Desktop/Touch spacing, an installed font family and independent Desktop/Touch
  base sizes (8–32px). **Panel rows › Shade every other row**, at the end of the page, is on by default:
  rows of the panels alternate between two background shades, which helps follow a wide
  row. Clear it for plain rows; Options previews the change, **OK** keeps it. In **Appearance › Application icon**, choose Harvest Navigator
  (the default), Origami Trail, Interleave, Charcoal or Porcelain. The toolbar and
  supported window icons preview your selection immediately. **OK** saves it for
  the next launch and **Cancel** restores your previous icon. Windows draws shortcuts,
  pinned taskbar buttons and the executable file from the file instead: to show a design
  there, open the shortcut's **Properties › Shortcut › Change Icon**, which lists every
  design that `midnight-explorer.exe` carries, in the picker's order.
  [Preview the designs](../assets/branding/README.md#icon-shortlist).
  Appearance › **Text rendering**
  chooses how glyphs meet the pixel grid: Sharp (fitted, the default), Balanced
  (snapped) or Smooth (subpixel). It applies after a restart; the
  `MIDNIGHT_GLYPH_FITTING` environment variable (`fitted`, `snapped` or `subpixel`)
  overrides it for one run. **Scrolling glide** (Appearance) sets how long scrolling
  glides to its target after a wheel notch or a scroll key, and how long a touchpad
  flick keeps moving after your fingers lift, in the panels, lists, dialogs and every
  viewer: Off, Very short, Short, Default, Long or Very long, chosen with the mouse or
  with the arrow keys, Home, End, Page Up and Page Down. Off moves every scroll at once.
  The change applies immediately, also in open viewer windows. When Windows' Animation
  effects are off, scrolling never glides, whatever this setting says; a Windows
  precision touchpad's own coasting is controlled by Windows. A mouse wheel notch
  scrolls as far as it does in Chrome and in Electron applications: on Windows 100
  pixels at the default of three lines per notch (proportionally more or less for other
  settings, and seven eighths of the visible height when Windows scrolls one screen at a
  time), on Linux 120 pixels; at Default a single notch glides for a fifth of a second, as
  long as in Chrome. Gliding never makes scrolling slower: every notch and key moves exactly
  as far as with Off, a glide starts moving at once, and while you spin the wheel or hold a
  key the glides shorten to keep pace, so the view stays just behind where Off would be
  and settles soon after you stop. **Scrolling speed**
  (Appearance) scales that distance for a mouse wheel in the panels, lists, dialogs and
  every viewer: Very slow, Slow, Medium, Fast or Very fast, from half to twice the
  system's distance; Medium, the default, is the system's own speed. Touchpad gestures,
  keyboard scrolling and Windows' one-screen-at-a-time setting are not affected, except
  that on Windows a precision touchpad's scrolling follows Scrolling speed and glide:
  Windows reports it as a high-resolution wheel. The
  [palette provenance](theme-provenance.md) describes the theme catalog. Preview
  is immediate and reversible. **OK** validates all pages, saves asynchronously
  and closes after success. **Cancel**, Escape and X discard all edits and restore
  previewed theme, spacing and fonts. Validation or save errors keep Options open.
  **Reset to defaults** resets all Options pages while preserving tabs, command
  history, Hot Paths and Custom Commands. It is a preview until OK; Cancel undoes
  the reset too. A line above the footer says what it did, also when every page
  already showed its defaults, until the next change. It waits while a page's file
  chooser, an export or an import is open.
  **Export configuration…** saves all settings, including tabs, Hot Paths and
  window placement, to a versioned JSON file. **Import configuration…** checks a
  whole file first and previews it in Options; OK saves it and then applies its
  tabs, Hot Paths and window placement, and Cancel keeps the current settings.
  A file from the other operating system keeps its Hot Paths, editors, Custom
  Commands and comparators inactive, exports them unchanged and skips its tabs.
  See [Export and import configuration](settings-files.md).
  See the [Options transaction design](superpowers/specs/2026-11-08-options-transaction.md).
  Colors offers a visible priority list of up to 32 wildcard/regex filename rules,
  starting with presets for common file kinds; the first matching enabled rule
  wins. Set a base text color and
  optional background; focused/selected variants are derived automatically and
  previewed together. Matching runs on backend workers in every panel view.
  Color swatches open a movable, resizable picker popup. Its controls scroll in
  small windows while Use color / Cancel stay visible; Escape cancels just the
  picker, and the outer Options OK / Cancel still controls saving. Its preset
  swatches name their color and hex value in a tooltip and show hover and keyboard
  focus.
  Touch spacing makes controls at least 40px high; Desktop is denser. The active
  folder appears beside the command input in the same single row. A folder path too
  long for its share of the row shows its end after its start and an ellipsis, and
  scrolls or drags horizontally, so the input keeps room for typing.
  The command row uses the same height as the function-button toolbar. Alt+Up
  and Alt+Down rotate stored commands without changing the chosen terminal;
  Enter submits the displayed draft.
  The window minimum stays 320×200 logical pixels at every font/density. Compact
  layout keeps the active panel and essential controls accessible; wide controls scroll.

### Toolbars and Custom Commands

- One shared toolbar above both panels operates on the active panel: Back and
  Forward with their history lists, Parent folder, Refresh (both panels and the drive list), New
  empty file, Attributes, Find, Compare files, Compare directories, Checksums, Make File List,
  Folder sizes, Properties, View image from clipboard and Hot Paths. Drives, the filter, view and sort choices,
  tabs and paths remain per panel. Narrow windows scroll the shared toolbar.
  The Options gear and, at the right end, the application icon button stay fixed;
  the icon opens About with the application version and copyright; its Licenses tab
  lists the libraries by name, version and license: click a heading to sort by its
  column (again to turn the direction), drag the edge before Version or License to
  resize that column, double-click the edge for its automatic width. Opening a library
  shows its license texts and authors, read from `licenses.zip` beside the program;
  if that archive is missing or damaged, the tab says so and the list and the declared
  licenses stay available (`THIRD-PARTY.json` and `THIRD-PARTY.txt` there name them
  too; reinstalling restores the texts). Its night sky shows
  the application icon you chose and holds still while Windows animation effects
  are off. The bottom bar keeps F1–F12
  and Jobs.
  Switching panels or locations invalidates an open context-dependent popup.
- Custom Commands has a dedicated toolbar above the command editor whenever at
  least one command is configured. At compact window sizes, the shared toolbar's
  **Custom Commands** button opens the same commands in a popup to preserve file
  browsing space. Each toolbar button shows the command's name by default.
  Separators group the buttons, and the toolbar scrolls when they no longer fit.
  A command's right-click menu offers **Custom Commands
  settings…**, which opens that page with the command selected.

#### Create a Custom Command

In **Options › Custom Commands**, click the **ⓘ** beside the page title or press
**F1** for examples of arguments, file and folder values, and run settings.
Click **×** or press **Escape** to return to your draft.

If Git is installed, you can add `git status` to the toolbar and the F9 User menu.
Open a local Git repository in the active panel, then follow these steps.

1. Open **Options › Custom Commands** and choose **Add command** (**Add** in a
   narrow window). **Command details** opens below the list.
2. Enter `Git status` in **Command name**. Leave **Command type** at **Run directly**.
3. Beside **Program**, choose **Browse…** and select the Git executable, such as
   `C:\Program Files\Git\cmd\git.exe` on Windows or `/usr/bin/git` on Linux.
4. Choose **Add argument** and type `status` in the numbered row. Each row is one
   argument, even when it contains spaces. For a program that takes no arguments,
   leave the list empty.
5. Choose **Preview** to check the program, arguments and folder without running
   the command. Choose **OK** to save it. Press F9 and choose **Git status** to
   see Git's report for the active folder in the output window.

#### Edit a Custom Command

Choose **Apply to list** to keep your edits before selecting another command.
**Command details** opens for the selected command. **OK** saves the whole Options
session, including a valid command still open for editing. **Cancel** discards the
session, including changes applied to the list. Select a command to show its up
and down arrows, Duplicate and the red **×** that removes it. To change its
position, drag the six-dot grip on the left. The other rows move aside as you
drag. Release to keep the new order or press Escape to cancel. Hold near the
top or bottom of a long list to scroll it. Commands keep their shortcuts when
moved. Hover over a row icon to see its action and available keyboard shortcut.

- To make a variation, select a command and click the two overlapping squares
  between the down arrow and **×**. Hovering over this button shows **Duplicate**.
  The copy appears directly below the original and opens for editing. It keeps the
  arguments, run settings and toolbar appearance. For example, duplicating **Git status**
  gives you **Git status (copy)**, then **Git status (copy 2)**. Keyboard shortcuts
  stay with the original. **OK** saves the copy and **Cancel** discards it.
- In **Command details**, click an argument to edit it and reveal its move arrows
  and Duplicate button. Drag its grip to preview a new position, or click the
  red **×** beside it to remove that argument. **Insert file or folder…** (**File or folder…** in a narrow space)
  adds a row for the value you choose, such as **File name** or **Active folder**.
- **Run settings** summarizes the current choices. A new **Run directly** command
  runs once in the **Active folder** and shows its output in an **Output window**.
  Expand **Run settings** to run once for each selected item or choose where
  the output appears.
  To run in the opposite panel's folder, choose **Other folder**. Choose **Custom
  folder…** to type a folder path or browse for one. To run in the active
  folder’s `build` subfolder, enter `${active.path}/build` on Linux or
  `${active.path}\build` on Windows. The subfolder must already exist.
- Expand **Toolbar appearance** to choose an icon or enter a custom toolbar label.
  Clear the label to use the command's current name again.
- **Command type** also offers **Run in terminal** for a PowerShell or Command
  Prompt script on Windows or a POSIX shell script on Linux, and **Separator** to
  group commands in the toolbar and F9 menu. On Windows, **Run directly** accepts
  an absolute path to an `.exe`, `.com`, `.bat` or `.cmd` file, including build
  scripts in folders with spaces.
- For **Run directly**, **Output** offers **Hidden** (no window), **Output window**
  and **Console window**. Commands saved before the output choice existed keep
  **Hidden**. The output window shows the command line, folder and start time,
  the output as it arrives (errors marked) and the exit code and duration at the
  end. The list follows the newest line until you
  click a line (which selects it) or scroll up; scrolling back to the end, or End,
  follows again, and Home goes to the first line. The window has **Stop**, **Copy all**, **Save as…**,
  **Clear** and **Close when finished successfully**. Automatic closing waits for
  **Copy all** and **Save as…**, including choosing a file or confirming a replacement.
  If a clipboard write or file save fails, the window stays open so you can retry it.
  Closing the window yourself cancels a pending **Copy all**.
  **Find** (Ctrl+F), at the end of the status line, opens the text viewer's Find bar
  above the output. It includes the field, the
  line found (*Line 5 of 41*), **Aa**, **Whole words**, **Previous**, **Next** and a
  **×** that closes it, as Escape does; F3 and Shift+F3 find the next and previous
  line. In a window too small for all of it, the status line makes way for the open
  bar, and then Previous and Next give way to Enter, Shift+Enter, F3 and Shift+F3. A per-item
  command runs one item after another in one window. The program's input is empty,
  so a program that asks a question gets no answer: use Console window for such
  programs. Closing the window while the program runs stops it and the processes it
  started. Console window opens a system console (Linux: your terminal emulator)
  that runs the program with the same arguments and stays open until you press a key;
  its first line shows the command's folder and command line, as a prompt does.
  Jobs reports started/not-started processes; Cancel
  stops future launches without terminating applications already started.
  Assign `user-command.<id>` shortcuts in Options › Keyboard. The
  [Custom Commands contract](developer/user-commands.md) records platform
  and workload limits. See the [settings verification](verification/2026-11-07-custom-command-settings.md)
  for Windows/Linux input, scrolling and persistence checks.

### Scrolling, Properties and drive letters

- Panel scrolling moves in pixels and draws the rows cut by the panel's edges, so
  it never leaves an empty band below the column header. A wheel notch glides
  the whole rows nearest to the text viewer's notch (which follows the system's
  lines per notch) and stops on a row; touchpad scrolling and its momentum glide
  like the text viewer's. Detailed settles on the nearest row. Brief scrolls
  horizontally, and Thumbnails keeps its exact vertical position. With Windows
  animation effects turned off, wheel scrolling and the settling happen at once.
  Windows keeps its own touchpad momentum; on Linux, which reports
  none after the lift, a touchpad flick keeps
  scrolling panels, viewers and the comparator with momentum that slows down and
  stops at once on a click, key or new wheel or touchpad movement (see
  [kinetic scrolling](developer/scrolling.md#touchpad-momentum-kinetic-scrolling)).

- Alt+Enter or Ctrl+Alt+Enter: properties of selected items or the focused
  file/folder. Windows
  opens its Properties dialog; for several items, one dialog for all of them with
  their combined count, size and attributes, as in Explorer (items from different
  folders, such as search results, show "Various Folders"). Linux shows a read-only
  summary titled **Properties**. For one item, the details show its name, full
  path, type, size, owner and group (names, or numeric ids for accounts that
  `/etc/passwd` and `/etc/group` do not list), permissions, created time (when the
  filesystem records it, otherwise "not available"), modified and accessed times; a
  folder's files, folders and total size are then counted in the background
  ("Calculating…" until they arrive; closing the summary stops the count; links in
  it are not followed and other filesystems are not entered). For a selection: the
  number of files, folders, links and other items with the total size of its files.
- `.` in the drive dropdown, or click **. As Other Panel**: open the opposite
  panel's current folder.
- Shift+drive letter: switch the focused file panel to that drive on Windows, at its
  remembered folder. Where no drive has the letter (always on Linux), the uppercase
  letter goes to the filename search instead.

### Rename, create and delete

- F2 or **Rename** in the menu opens the rename dialog for the focused native file
  or folder. To rename in place, click the name of an already focused item in the
  focused native panel and wait for the double-click interval to pass. The editor
  selects the file's name before its extension, or the whole name for a folder
  or a file with no extension.
  Press Enter or click elsewhere in either file list to submit the new name. Escape,
  a right-click or switching away from the window cancels the edit.
- Both rename paths use the shared overwrite prompt for a regular-file name collision.
  Replacement requires confirmation of that exact destination.
  Self, hardlink, directory and link replacement remain protected. While the rename
  runs and until the new name is listed (at most 3 seconds after it completes) the
  panel holds its input, then replays the keys typed meanwhile; a rename that takes
  longer than half a second says `Renaming “a” to “b”…` in the status line, and
  Escape releases the panel at once
  ([operation progress](developer/operation-progress.md)). Creating a file or
  folder holds the panel the same way.
- F7: create an absolute or relative folder path,
  including `..` and missing intermediate folders. Paths may leave the active panel.
- Shift+F4 or the shared toolbar's **New empty file** button: enter a filename and press
  Enter to create a zero-byte file. Escape cancels. If that filename is already
  listed, the dialog asks for confirmation. Choose **Replace file** to replace
  the file with an empty one. Pressing Enter again leaves it unchanged.
  If [recovery](disk-operations.md#keep-replaced-files-for-recovery)
  is enabled, the completion notice shows where the original was kept.
  Folders and links are never replaced. On Windows the empty file keeps the
  original's permissions and its read-only, hidden and
  system attributes, is compressed or encrypted when the original was, and replaces a
  compressed, encrypted or sparse file like any other; a cloud or offline file whose
  contents may not be on this computer is not replaced, and the notice says so. The
  new file is focused when creation finishes.
- Delete/F8: confirm moving selected items to Trash. Shift+Delete/Shift+F8:
  explicitly confirm permanent deletion. Where no Trash takes the items, Delete/F8
  opens the permanent-deletion confirmation at once, the same one as Shift+Delete, with
  one more line that says why ("The Recycle Bin is turned off for C:, so this item will
  be deleted permanently."). On Windows that is a drive whose Recycle Bin is set to
  "Don't move files to the Recycle Bin", a policy that turns the Recycle Bin off, or a
  network share or drive, USB stick, memory card, CD/DVD or RAM drive, which have no
  Recycle Bin; on Linux an item on another filesystem than your home Trash (a tmpfs
  folder such as `/run/user/1000`, a USB stick). Nothing starts until you answer: Escape
  or **Cancel** keeps everything. If only some of the selected items cannot go to the
  Trash, confirming deletes all of them permanently; to keep the others recoverable,
  cancel and delete them separately. If the Trash still refuses an item after the
  Delete started (its setting was changed meanwhile, or the item is too large for the
  Recycle Bin), the item is kept and the job asks **Retry**, **Skip**, **Skip all
  errors** or **Cancel job**, as for any other item it cannot remove; it never deletes
  that item permanently instead.
  The confirmation asks its question first ("Permanently delete “report.pdf”?",
  "Move 12 items to the Trash?"), says right under it that a permanent deletion cannot
  be undone, and lists the details below: for one item its name, type, size (readable,
  with the exact bytes), modified date/time and folder; for several the files and
  folders counted, the first names, the files' total size and their folder. A long
  folder path is shortened as in the path bar: its first components, a marker and the
  end that fits. Folder contents are not recursively counted just to open the confirmation: a folder's size
  is shown only when Folder sizes has measured it.

### Network drives, Jobs and panel zoom

- F11/F12: Windows system dialogs for connecting/disconnecting network drives.
  Their footer buttons are hidden when these dialogs are unavailable, including
  on Linux. Supported modifier actions such as Ctrl+F11 and Ctrl+F12 remain visible.
- **Jobs** at the right end of the bottom bar shows the operation queue and session
  history; **Open** displays the selected operation's progress. A job keeps the items,
  folder and destination it was asked for from the moment you press its key or confirm
  its dialog, also while it waits behind another job: selecting other items, moving
  the cursor or opening other folders in either panel meanwhile does not change what
  it does. An item that is gone or changed by the time the job reaches it is reported
  (or asked about, as Delete does) like any other failure. In a panel showing a folder
  tree, an action pressed while the tree is still updating starts once it is up to
  date; if its selection changed first, the panel asks you to try again instead.
- Hold Ctrl, Alt, Shift or Meta, or a combination of them, to show that layer's
  effective F1–F12 captions and actions in the footer; unassigned keys are disabled.
  Remapped or disabled shortcuts are reflected in this layer. Ctrl+F11 expands
  the active panel across the entire panels area, completely hiding the other
  panel and splitter. Tab switches the visible panel; another Ctrl+F11 restores
  the previous split. Outside zoom, double-clicking the splitter centers it.
  The normal panel width ratio is saved automatically after adjustment and restored
  on the next startup, including when the window size changes.

### Compare directories, Find and the panel filter

- Ctrl+F10 or **Compare directories** in the shared top toolbar compares the
  two displayed native directories on the backend by Open Salamander's rules. It
  selects nothing and leaves your selection as it is: badges on the rows and a line
  below each panel show the result. **Select differences** at the end of a panel's
  line selects that panel's differences: files present in one panel only, and of
  same-named files the larger (**Size**) or newer (**Date and time**) one, or both
  when **Attributes** or **Content** differ. Size and time are on by default; time
  differences up to 2 seconds are ignored (the tolerance is the small field beside
  the time option), and differences of exactly one or two hours (daylight saving)
  can be ignored too. Matching metadata does **not** verify file contents: **Content**
  reads same-sized files byte by byte. **Compare subfolders** compares same-named
  folders with everything inside them; a folder that differs anywhere inside counts
  as a difference in both panels. After every comparison, each compared row shows a badge at the
  end of its name: **=** matches, **≠** differs, **+** exists in this panel only, **?**
  could not be compared; with Compare subfolders, expand a folder to see which
  subfolders and files differ. Point at a
  badge to see what differs for that row ("Newer here: … vs … (2 d)", "Larger here:
  … vs … bytes", "Differs inside: 3 files and 1 folder differ, 2 only here", "Not
  verified: …"). Sorting either panel or changing its sort direction keeps the badges
  and result lines. The × at the right end of a result line closes the lines below both
  panels and removes the badges. Escape in the panel (after any filename search),
  Ctrl+Shift+F11 or **Clear comparison marks** in the menu do the same. The selection
  stays as it is. Opening another folder, manually refreshing a panel, a change to the
  compared rows or a new comparison clears them too. Background refreshes keep the
  result when only calculated folder totals change. Folders in one panel only can
  be selected without comparing subfolders, and files or folders
  can be ignored by masks. The dialog keeps its choices for the next comparison, also
  after a restart. If Compare cannot run (for example, both panels show the same
  folder), the reason appears at the top of the dialog. While contents or subfolders
  are compared, the dialog shrinks to its progress: "Comparing … with …", the share
  done in percent with the counts, and a progress bar; Cancel, Escape or Alt+C stops it and leaves the panels
  unchanged. Each result line ("Compared: 12 differences here, 7 in the right panel")
  stays while both panels show what was compared, whatever you select.
  See [Compare directories](developer/compare-directories.md).
- Ctrl+F or Alt+F7 **Find** searches names (masks, regular expressions or metadata
  expressions), sizes, dates and contents; the content query can be a regular
  expression matched per line. Contents are read as UTF-8 or, with a byte order
  mark, UTF-16; a file whose start is not UTF-8, such as an older source in a
  Central European code page or a binary file, is read in the code page chosen at the
  right end of the content options (below them in a narrow window): **System code page** by default (on Linux, the code
  page of the locale's language), or one of the Windows, DOS (437, 852, 866), KOI8-R
  and ISO 8859-2 code pages it lists. **Identical files** finds groups of files with the
  same contents. **Search inside archives** also matches archive
  members, in every archive however large, until the search ends or you press Stop
  (Go to file opens the archive at the member; archives inside archives are not
  opened).

  **Feed to panel** opens the found files and folders in a temporary **Virtual**
  folder in the panel that opened Find. The status counts archive members left
  out. Choose Detailed, Brief or Thumbnails, type to search, or sort by a heading.
  The **Folder** column in Detailed view distinguishes files with the same name.
  **Actions affect the originals**, including rename, edit, move and delete.
  Double-click a file or press Enter to open it with the system's normal handler
  and keep the results open. Double-click a folder to enter it. Press **Alt+Left**
  or **Backspace**, click **Back**, or open **..** there to return to the same
  results with the folder focused and your marks intact. **Alt+Right** revisits
  the folder. If you browse deeper, choose **Search results** in the Back menu.
  To see a result in its original folder, click it once, then click **Show in
  other panel** in the results path bar, beside **Go to file**. In a narrow
  panel, use the icon immediately left of **×**. Press Esc first if quick
  search covers the buttons. The other panel clears its quick search, opens
  the containing folder and focuses the item. If a visibility setting or panel
  filter hides the item, the status line explains why. Your results and marks
  stay in place. If the other panel had its own results, use Back there to
  restore them.
  **Go to file** or Ctrl+Page Down uses the results panel itself to reveal a
  file or enter a folder. You can drag results out.
  For Paste or creating a file or folder, choose a real destination first.

  Ctrl+R refreshes the captured paths and drops missing items. Run Find again
  to include new matches. From the results themselves, Backspace, Alt+Left or
  **Back to folder** closes the list and returns to the original folder. Each
  panel keeps one temporary list. Switching tabs or feeding new results discards
  it. Saved tabs always reopen real locations.

  In the Find window, the result
  list selects several results (Ctrl+click, Shift+click, Shift with the cursor
  keys, Space, Insert, Ctrl+A, Ctrl+D); Ctrl+C and the list's context menu copy
  their full paths, names or row details, the status line counts them and their
  size, and Feed to panel brings them marked into the panel. To move selected files
  and folders to the Trash, right-click a selected result and choose **Delete**, or
  press **F8** or **Delete**. To bypass the Trash, choose **Permanently delete**
  or press **Shift+F8** or **Shift+Delete**. This cannot be undone.
  With no selection, the keys act on the
  cursor's result. Deselect archive members first. Review the
  confirmation in the main window. **F3** opens the current file. The viewer's
  **Previous file** and **Next file** buttons follow the order shown when it opened,
  skipping folders and archive members. A search keeps at most
  100,000 results. Beside **Search folders**, **Add** adds a folder and **Remove** removes
  the chosen folder from the search list. The Help icon at the bottom left (F1) explains
  the match modes, folder and content filters, advanced options and result actions.
  The window opens with the filename masks
  selected, so typing replaces them. The filename field remembers the last 30 masks (Down lists them),
  and Find remembers its window size and position (Wayland places windows itself).
  In Masks mode a mask without `*`, `?` or a dot finds the names that contain it
  (`report` finds `Q3 report.pdf`); the field keeps what you typed, and a note beside
  Match name case says which asterisks were added. Go to file brings the main window
  to the front with the result under the cursor, and View, Edit and Open on a folder
  show it in the panel. What failed during a search (a folder that could not be read,
  a file that could not be opened) and the limits it reached are in the **Find Log**, a
  window of its own: the "!" in front of the search progress, shown from the first
  message on while the search runs, or a click on the status line opens it. It lists each message's type,
  text and file or folder, in the order they arose until you click a column heading to
  sort by it (another click turns the direction; the chosen message stays chosen and
  new messages take their places); drag the edge after a heading to resize its column.
  It shows the chosen one's full details, **Focus** shows its
  file or folder in the panel (for a file inside a searched archive, the archive) and
  **Copy** copies them all. See
  [Find](developer/find.md).
- Ctrl+F12 opens a saved per-panel file filter. Choose wildcard masks, a Rust
  regular expression, or the supported metadata expression language, with explicit
  case sensitivity. **Help** (F1) explains each mode with examples. Masks and regular
  expressions match names and keep folders visible; an expression tests metadata and
  can leave folders out too. The filter combines with typing-based filename search.
  An invalid filter does not replace the active one. Down or Alt+Down in the filter
  line lists the recently applied filters. See
  [metadata expressions](developer/metadata-filters.md).

### Compare files and PDF pages

- Ctrl+Shift+C or **Compare files** in the shared top toolbar compares two
  selected files in the active panel, or one focused/selected file with
  its same-name counterpart in the other panel. An explicit selection in the other
  panel takes priority. Automatic matching uses the exact name among visible
  files. Select both files explicitly to compare different names or letter case.
  A readable member of an open archive can be compared in place with a file on
  disk or a member of the same or another archive. Pairs involving an archive
  member use built-in comparison. When the pair is unclear, the File A and File B
  dialog keeps the input already chosen from the panel. Type a native path or
  use **Browse** to supply the other file.
  Text comparison opens at the first group of changed lines. When the decoded text
  matches, both files open at the top. On paired replacement lines, a stronger tint
  marks the changed portion. Jumping to an edit on a long line scrolls it into
  view horizontally. While a line is wider than the panes, a horizontal scroll bar
  below the text shows and moves both panes sideways; scrolling stops where the
  widest line ends. The status shows your position, such as *Difference 2 of 5*.
  **Space** and **Backspace** compare the next and previous file of the panel the
  comparison was opened from with its same-name file in the other panel, as the
  viewer steps through files: in the panel's order, around its end, skipping files
  the other panel does not have. This works between ordinary folder panels when the
  comparison was opened from a focused file with nothing selected in the other
  panel. A step to a file that can no longer be read shows the file choice with the
  reason and ends stepping. If **Options › Comparators** assigns a native pair to
  an external program, the pair opens there and the comparison window closes.
  Any number of comparison windows can be open; at most two prepare a comparison at
  once, and the others show *Waiting for other comparisons to finish…* until their
  turn. Text comparison supports files up to 64 MiB and 1,000,000 lines of at most
  16 KiB each. **Find** (Ctrl+F) opens the text viewer's Find bar, which searches both
  files and shows the current match after its field, such as *Match 1 of 2 · File A ·
  line 76*; the × at the end of the bar, or Escape, closes it, and a second Escape
  closes the window. Changing Aa or Whole words searches again, and a step to the next
  or previous file keeps the query and the open bar. Beside the font,
  **Size** sets the text size (8 to 48). A line ending shows as a dim symbol, ␍␊ for
  CRLF and ␊ for LF: by default only where the two files' endings differ, on every
  line with the **¶** button. Source
  files of the types the Source viewer colours (Rust, C and C++, Python, JSON, XML and
  the others it lists) are coloured as in that viewer; **{ }** turns the colours off
  and on, and files over 4 MiB stay plain. The font, size, **¶** and **{ }** choices are
  remembered for later comparisons. Image pairs provide
  **Side by side**, **Swipe** and **Onion skin** controls. Binary files, larger text
  files and other pairs are compared byte by byte in a side-by-side hex view
  (offsets, hex bytes and characters, differing bytes marked) with a summary of the
  sizes, the first difference and the number of differing bytes and regions; the
  **Hex** button shows the bytes of a text pair too. F7, N, Alt+Down or Alt+Right
  and Shift+F7, P, Alt+Up or Alt+Left (or the difference buttons) move between
  differences, Alt+Home and Alt+End to the first and last one. A difference shows a
  third down the view, with the lines before it above it, as Find shows a match in
  the middle; after a short scroll the next one still follows it. A long byte
  comparison runs in the background and shows its progress; Escape closes the
  window and cancels it. **Options › Comparators** chooses how pairs are compared:
  ordered rules (wildcards or a regular expression that both names must match; the
  first enabled match wins, up to 64 rules) pick **Automatic**, **Built-in text**,
  **Built-in image** or an **External program**, which gets one literal argument per
  row with complete `{left}` and `{right}` rows for the two files; other pairs use
  Automatic. Select a rule to move it with its arrows, duplicate it or remove
  it with the red **×**. Drag the grip at the left of a rule or argument to see
  the order before dropping. The Automatic fallback always comes last. Expand
  **Built-in comparison details** to see supported image types and text encodings
  or refresh the image type list. For an external comparator, expand **Argument
  details** to review the executable, arguments and working folder together.
  See [file comparison](developer/file-comparison.md).
- F3 opens PDFs with the installed independent PDF viewer. Ctrl+PageUp/Down or
  the page buttons switch pages, one page per press, also when presses come before the
  previous page is shown; Fit, zoom and pan are shared with image viewing.
  Each new PDF opens fitted to the window. Page changes retain manual zoom/100%;
  Fit adapts to each page's dimensions. **Paged** shows one page, **Continuous** all
  pages in one column; the layout chosen last is remembered for every PDF opened
  later, also after a restart. Pages are rendered at the exact resolution of the
  screen, in tiles kept for scrolling, so the wheel, the keyboard and the scrollbar
  move the pages smoothly and text stays sharp at every zoom; a zoom step shows the
  pages at the new size at once and sharpens them when their tiles arrive. Click the
  zoom percentage or press Ctrl+Y to type a zoom (`150`, `150%`, `62,5` in a
  decimal-comma locale); Enter applies it, Escape keeps the current zoom.

### Archives in the panels

- F5 inside an archive opens the Copy dialog with the usual verification choice
  and copies the captured members to a native destination through the background
  queue. As for files on disk, the progress window and Jobs show the path of the
  member being copied (the archive file's path, then the folders inside it and the
  member's name, such as `backup.zip\docs\readme.txt`), the number of files and
  bytes to copy, the share done and the time remaining. Archive contents stay read-only. XZ, Bzip2 and
  Zstandard streams and their TAR variants are supported by the archive plugin
  alongside ZIP, 7z, GZIP and TAR.
- F5 [preserves relative symbolic links](archive-formats.md#members-and-dates)
  without following them. Select the target too if you want both the link and
  the file it points to. Windows needs permission to create symbolic links.
- Password-protected ZIP (ZipCrypto, WinZip AES) and 7z (AES-256) archives open with
  their password. It is asked once, when F3, Enter or F5 first needs it, and kept in
  memory only until the archive is closed: when no panel tab, viewer or copy uses the
  archive any more, or when the application exits. An archive inside an archive asks
  for its own password. Cancel or Escape closes the dialog without a message and
  leaves the archive locked; a copy then skips the protected members and names them
  in its results. After OK, the action that asked goes on with its own target (the
  member F3 was pressed on, the archive Enter opened, the selection F5 copies); if the
  panel has left the archive meanwhile, nothing opens and the status line says so. A
  padlock marks encrypted members, and the status line names a member's encryption or
  why it cannot be read ([password-protected archives](archive-formats.md#password-protected-archives)).

### Attributes, times and case

- Ctrl+F2 or the shared toolbar's attributes button opens **Attributes, times and
  case**. Ctrl+F7 opens the same editor with case conversion enabled. Other edits
  start as Leave unchanged. Each Windows attribute and Compression shows the
  current state, such as "Unchanged (now on)" or "now mixed".
  **Review changes before applying them** starts checked and applies to all
  three tabs. The app remembers your choice across restarts, even if you
  cancel the file edits. When checked, **Review changes** shows the selection
  and draft before you choose **Apply**. Clear it to use **Apply** directly.
  Both paths check the draft before queuing any changes. Windows attributes, compression and
  timestamps and Linux permissions and timestamps follow reported capabilities.
  Linux permissions have an Owner/Group/Other read/write/execute grid,
  SUID/SGID/Sticky bits, and synchronized octal and symbolic text. Mixed bits
  remain unchanged until edited; three octal digits preserve special bits, while
  four explicitly replace them. **Reset permissions** beside the octal field
  discards permission edits and keeps changes on the Times and Case tabs.
  Unicode case conversion supports whole names,
  basenames and extensions. **Include subfolders** processes children first
  without following links or crossing mount points. Each folder's
  names are captured before its entries change; a folder whose names do not fit in
  what one edit holds (100,000 names and 4 MiB of names not processed yet, shared
  with the folders above it) is reported and left unchanged with its contents. Name
  conflicts offer Skip, Skip all or Cancel; a name that stays is never a conflict,
  and existing entries are never overwritten. The header names a single selected
  item, or counts the items, and mentions taken names or unsupported items only
  when there are any. The Times tab shows each timestamp in local time with
  separate Date, Time and UTC offset fields. When the selected items differ,
  the fields show the current time. The fields and **Now** use the file
  panel's numeric date and clock format, with four-digit years and seconds.
  You can also type a date as `2026-11-24` and a time as `14:30:00`. These
  formats are the fallback when the system format cannot be edited.
  Only ticked rows are applied. Clicking a field, its calendar or its clock
  ticks the row, as does changing a value. Moving there with Tab leaves the
  checkbox alone.
  Unticking keeps what the row shows for later. Type freely, press Up/Down to
  change the part under the cursor, or use the calendar and time pickers
  (Alt+Down from a field; on a 12-hour clock the time picker has an AM/PM
  column). The time picker's ▲/▼ step when pressed and repeat while held, the
  wheel steps the column under the pointer, and digits type the chosen column;
  values wrap within their column (23 → 00 keeps the date). The field follows at
  once: Enter or a click outside keeps the time, Escape restores the row as the
  picker found it. The calendar also turns months with the wheel, and in a window
  too small for it, it scrolls. A date or time keeps the form it was typed in.
  The offset is used exactly as shown. Keep review checked to see a warning
  when the offset differs from local time on that date, for example after moving
  a summer date into winter. A ticked time left as it started keeps its exact value. Now
  fills a row with the current local date, time and offset and ticks it; Apply
  sets exactly that moment. A change that completes without problems closes
  without a summary; only failures, skips or cancellation report.

### Path editor, views and thumbnails

- Click anywhere in the blank area after a panel's path breadcrumb, up to the end of
  the path bar, or press Ctrl+G, to type or paste a path. The editor opens with the
  whole path selected, so typing or pasting replaces it; a pasted path stays exactly
  as copied. Press Enter or click **Go** at the right end of the editor to open it;
  Escape cancels. Breadcrumb navigation/copy gestures remain available.
  The path may name a file, also pasted in double quotes as Windows "Copy as path"
  writes it: Enter opens the file's folder with the cursor on the file (an archive is
  not opened), and the panel's status line says why when the file is hidden or the
  panel filter leaves it out.
- Panel view picker: independent Brief, Detailed and large-icon Thumbnails modes
  (Alt+2, Alt+3 and Alt+5 in the active panel).
  Brief fills each column from top to bottom and adds columns to the right
  until every entry has a place. It scrolls only horizontally. Use the wheel,
  touchpad or bottom scrollbar to see more columns. Left/Right moves the cursor
  between columns and brings the focused column into view.
  Each panel measures up to 192 names in the current font and keeps column
  widths steady while scrolling. Brief ignores unusually wide names (at most
  5% of the sample) when sizing columns. When a name does not fit, Brief keeps
  its beginning and ending visible where space allows.
  Hover over a shortened name to see it in full. Thumbnails uses
  Left/Right between cells and Up/Down between grid rows. Page Up/Down moves a
  visible page. Active prefix search retains its existing match navigation.
  Thumbnail labels use up to two lines. A file extension stays on one line.
  Hover over a long label to see the full filename.
  In Detailed view, right-click either panel's column header to show or hide
  **Attributes**, **Creation time**, **File type** and **Link target**. These choices
  apply to both panels and are restored when the app opens again. Attributes shows
  permission bits, Windows attribute letters or both when an archive supplies both.
  File type describes the entry or its filename extension. Creation time and Link
  target show values where the native filesystem supplies them. Narrow panels can
  hide columns to keep the filename readable. Click one of these headings, or choose
  it in the panel's sort menu, to sort by it, as with Size and Modified: entries with
  the same attributes stand together, file types follow their shown names, and links
  sort by their targets with other entries after them. Entries without a value (no
  creation time, not a link) stay last in both directions. Sorting by Creation time
  or Link target reads those values for the whole folder first. On Windows a folder's
  creation times come in one pass. Sorting the same listing again reuses those values.
  Refresh reads them again, even for an item replaced under the same name.
  Inside an archive and in an inline tree's
  subfolders the entries have neither, and Find results in a panel sort only by name,
  extension, size and date.
  Installed thumbnailer plugins provide cached previews for supported image/video
  formats (also H.264, HEVC and the other formats the system decodes: Media Foundation
  on Windows, the distribution's FFmpeg or GStreamer on Linux) and the
  first page of PDFs (password-protected or damaged PDFs keep the
  placeholder); see the dated
  [thumbnail design](superpowers/specs/2026-11-05-panel-views-thumbnails-design.md).
  **Options › Previews › Show image and video previews** turns them on or off (on by
  default). **Allow previews inside archives** is enabled by default,
  including for older saved settings. Turning it off hides archive-member previews
  and removes them from background scheduling. Network archives also require
  **Allow previews on network locations**. Options OK saves these choices;
  Cancel restores their previous values. Previews read local disks, including a
  virtual or cloud machine's disk and USB disks, without that permission; network
  folders and folders whose storage cannot be shown to be local need it, and the
  Thumbnails view then says so in the panel's status line, with the option to turn
  on. Problems of the preview service (a cache that cannot be written, a thumbnailer
  that cannot start) are shown in that line too, never in a window that takes the
  keyboard. A thumbnail that failed for a passing reason is tried again after 2 and
  8 seconds; a file no thumbnailer can read keeps its type icon.
  **Options › Previews › Thumbnail size** is a slider from 48 to 512 logical pixels
  in steps of 8 (default 96): the edge of folder and file-type icons in a tile.
  The arrow keys move it one step, Home and End to its ends; while you drag it the
  panels follow once the pointer rests or you let go.
  An image or video preview fills its tile above the name instead, as wide as the
  tile less a small margin and 6 pixels taller than the thumbnail size, keeping its
  aspect ratio, and is prepared sharp for the display's scale. Larger sizes retain
  the current preview while a sharper image is prepared for that file; smaller
  sizes reuse larger cached images. The setting previews immediately, Cancel restores
  it and OK saves it.
  A selected or hovered video plays a short cycle of six moments from 10% to 85% of
  its length, in order and each for about 0.8 seconds, starting from its still picture;
  moments that are still being prepared join the cycle in their turn.
  The persistent cache (`%LOCALAPPDATA%\Midnight Explorer\cache\thumbnails\v1` on
  Windows, `$XDG_CACHE_HOME/midnight-explorer/thumbnails/v1` or
  `~/.cache/midnight-explorer/thumbnails/v1` on Linux) holds at most 512 MiB and
  8,192 files, and the backend keeps a 4 MiB memory cache; **Clear thumbnail cache**
  empties the cache in the background. Preview decoders and the cache inventory are
  prepared only when previews are first shown.
- Click column headers: change sorting. Cursor and selection remain attached to
  the original raw filesystem paths when the listing order changes.
  Repeated clicks toggle ascending/descending order. Computed folder sizes are
  kept and sorted on the backend; an explicit Refresh discards them. Drag the edge
  before the Size, Modified or Time heading to the left to widen that column (the
  name narrows); a double click on that edge gives the column its automatic width
  back. A dragged width lasts while the application runs; a panel too narrow for it
  shrinks it and still drops Time, then the date, then Size.

### Shortcuts and settings storage

Application hotkeys can be changed, disabled, or restored in **Options › Keyboard**.
Its command list shows the commands in catalog order until you click the **Command** or
**Shortcuts** heading to sort by it (another click turns the direction; commands without
a shortcut stay last), with the selected command kept selected; drag the edge before
Shortcuts to resize that column, and double-click it for the automatic width.
An occupied shortcut offers **Replace** or **Cancel**, identifying the affected
commands. Replacement preserves their other aliases and nonoverlapping contexts;
Options **OK** saves the change, and Options **Cancel** rolls it back. Native text
editing and IME behavior are protected. The [shortcut reference](keyboard-shortcuts.md)
lists defaults. Numbered tab and Hot Path bindings use physical digits across layouts.

Options, tabs, Hot Paths, panel filters, enabled command history, viewer preferences
and shortcut overrides are stored as versioned UTF-8 JSON in the native
`%LOCALAPPDATA%\Midnight Explorer\preferences.json` on Windows, or
`$XDG_CONFIG_HOME/midnight-explorer/preferences.json` /
`~/.config/midnight-explorer/preferences.json` on Linux. When the new file is absent,
the former `FM` (Windows) / `fm` (Linux) location is read safely; saves use only the
new location and preserve the old file. If settings take longer than 10 seconds to
load, the window opens with defaults and the status line says so. The saved settings
apply when they arrive, with the window's placement already set for that session.
On first launch or when there are no saved coordinates on an available display, the
main window opens in the centre of its target display's available area. Wayland
compositors place top-level windows. [Settings file format](settings-files.md)
Viewer preferences include wrapping, line numbers, search case sensitivity, fonts,
the Markdown presentation and its full width, and the PDF layout. Each image and PDF
opens fitted to its window, including when you move to the next file. See
[viewer settings](developer/viewer-preferences.md).
Source mode exposes line numbers and the current logical line/column. Markdown
offers GitHub (default), Compact and Comfortable layouts, a **Full width** check box
that lets the layout use the whole window width instead of its centred reading column
(GitHub and Comfortable keep their padding, spacing and fonts; Compact already fills
the window), and font and size controls. Exact distant source positions index in the
background without delaying scrolling. See
[viewer presentation](developer/viewer-presentation.md).
Storage and font/icon discovery run on backend workers (dated
[navigation and appearance design](superpowers/specs/2026-11-04-navigation-and-appearance-design.md)).
Exact byte sizes and date/time use system regional settings captured on the backend;
restart after changing the OS locale. Missing native formats use invariant/UTC
fallbacks. Name and extension sorting uses native system-locale case and accent
weights; equal size/date values use that same name order. The locale is captured
until restart. Invalid native names remain lossless and use deterministic raw-name
ordering after collatable names. Linux falls back to the C locale when the configured
locale is unavailable. Cached backend sort keys have a 4 MiB resource budget per key;
names are never truncated (dated [locale sorting design](superpowers/specs/2026-11-06-locale-sorting-design.md)).

### Platform limits of file operations

Platform limits of file operations: on Linux, file operations, Copy/Move and Find
use `openat2` and need kernel 5.6 or later, and Trash uses the home Trash only for
items on the same filesystem. Where the Trash or Windows Recycle Bin takes no items,
Delete/F8 asks for a permanent deletion of the selection at once, with why; Cancel
keeps everything. An item the Trash still refuses during the Delete is kept and
reported as a failure, never deleted permanently instead.
The Windows Shell's Recycle Bin can refuse long paths that native Rename,
F7 and permanent deletion handle; such an item is kept, and the Delete reports it as a
failure. On Windows, removable FAT32/exFAT media have no Recycle Bin (Delete/F8 there
asks for a permanent deletion at once). Permanent deletion there uses the classic delete disposition
and refuses read-only entries; that is not yet verified on real FAT media (see the
[Windows mutation notes](../crates/midnight-platform-windows/mutation-safety.md#fat32-and-exfat)).
The dated [operation design](superpowers/specs/2026-11-05-rename-delete-scroll-design.md)
describes confirmations and cancellation. The
[Network Neighborhood plugin](developer/network-filesystem.md) discovers
computers and shares through separate Windows and Linux adapters; macOS support is
planned.
The [pixel-scrolling contract](developer/scrolling.md) and the
[native scrolling measurements](verification/2026-11-11-native-wheel-scrolling.md) cover list and
viewer input, renderer optimizations and the measured performance limits. Selection
and resize performance is measured by the ignored `interaction_performance` test
(`midnight-ui` integration tests), the ignored `interaction_selection_cpu` test
(`midnight-engine` library) and the `native_resize` example of `midnight-ui`; the
dated [interaction and layout record](verification/panel-interaction-and-layout.md)
holds earlier results under the former `fm-ui`/`fm-engine` package names.

### File systems

Midnight Explorer works fully on NTFS and ReFS (Windows) and on ext4, XFS, Btrfs and tmpfs
(Linux), and on F2FS mounted without `nobarrier`, `fsync_mode=nobarrier` or
`checkpoint=disable` (as desktops mount it; with one of those options a Move from or
within it is refused). On other drives some features are limited:

| Drive | What is limited |
| --- | --- |
| USB stick or memory card with FAT32 or exFAT, Windows | No Recycle Bin: Delete asks for a permanent deletion. Copy works to, from and within it, and Move to it; a Move from or within it is refused (copy, then delete). A file changed within 2 seconds (FAT32) without changing its length may still show its previous contents in an open viewer. |
| CD, DVD or mounted ISO image, Windows | Read only. Viewers, thumbnails, Find, folder sizes, checksum calculation and Copy from it work; saving or verifying a checksum file there does not. |
| Network share or mapped network drive, Windows | No Recycle Bin. Servers that give files no IDs (older SMB servers and some NAS devices): a Move from or within the share is refused, and checksum files cannot be saved or verified there. |
| WebDAV folder, Windows | No live updates: the folder is checked about every second (less often for large folders), and after a minute the panel says so. Rename, Delete and Copy there have not been tested. |
| FAT32, exFAT or NTFS drive (vfat, exfat, ntfs3), Linux | Copy and Move to the drive, and Move from it, are refused. Rename, F7 and Delete work when the drive is mounted for your user, as desktop automounting does. The Trash takes only items on your home folder's drive. |
| NFS share, sshfs mount or NTFS drive mounted with ntfs-3g, Linux | Rename, Delete and Trash are refused ("This filesystem cannot rename an entry without replacing another"), as are Copy and Move to it. |
| SMB share (CIFS) or GVfs mount, Linux | Copy and Move to the share are refused. |

On Linux network mounts, changes made by other computers appear at the next regular
check (15 seconds; on NFS up to a minute longer); Windows shares report them as they
happen. The developer notes on
[file systems](developer/content-reads.md#file-systems) list what each file system
supports and why.

### Icons, links and junctions

A small badge on a file/folder icon identifies compression reported by its
filesystem. File sizes remain logical sizes. An archive extension alone does not
set the badge; unavailable compression metadata remains unknown.

Directory links and junctions have distinct link artwork. Windows uses the
system link overlay; other platforms prefer host-theme icons and fall back to
application artwork. Recursive folder-size scans count links inside the measured
folder as skipped and never follow them, so aliases such as profile junctions are
not counted twice. A scanned row that is itself a directory link (a selected row,
or any row of a full-panel scan without a selection) is measured through its
target. Browsing a folder does not inspect a link target merely to choose its
icon.

Some Windows folder links are compatibility junctions that Windows itself does not
let programs list through, so that tools which follow links blindly cannot loop or
count a folder twice: My Music, My Pictures and My Videos in Documents, Application
Data, My Documents and others in the user profile, and Documents and Settings on
the system drive. The folders they point to stay readable. Entering such a link
opens the folder it points to. Its **+** button, its expansion in an inline tree and
the automatic refresh of an expanded one use that folder's contents, shown below the
link's own name, so these rows show no error badge. A link whose target cannot be
read still shows its error. These junctions are hidden system entries: they appear
only while **Show hidden files** (Ctrl+H) is on. Folder sizes measure a selected
junction through its target and skip junctions inside a measured folder; Find skips
them; Copy and Move keep or follow them as their **Links** choice says.

### Folder row marks

At the left of a folder row, in a panel that shows a folder's own rows, a small button
says whether the folder has subfolders and opens them in place as an
[inline folder tree](glossary.md#inline-folder-tree) (Ctrl+click opens every level):

| Mark | Meaning |
| --- | --- |
| **›** | Not checked yet: the panel checks the visible folders in the background. Click to look now. |
| **+** | The folder has subfolders. Click to show them below it. |
| (none) | The folder has no subfolders. |
| **−** | The subfolders are shown; click to hide them. |
| **…** | The subfolders are being listed. |
| Circular arrow | The check for subfolders failed, usually because the folder cannot be read. Its tooltip says so; click to check again and, if it can be read now, show its subfolders. A red **!** beside it gives the reason: point at it, or click it for the details. |

A yellow **!** beside a folder's size is not one of these marks: it says that the size is
incomplete or met problems (see [Folder sizes](#folder-sizes)).

A refresh of the folder (a change in it, or **Refresh**) keeps every row's mark until the
check of that row gives another answer: marks do not disappear and come back while the
folder is listed again. Folders inside a folder listed with authorization are checked
through the authorization.

### Watching folders and refresh

Paths and file identities are kept separately from their displayed text. A failed
navigation preserves the last usable directory and reports the failed operation.
Each panel remembers its last visited directory for each volume during this run.
Visible directories are watched on the backend. Changes are batched after
150 ms of quiet, with a 500 ms cap during continuous activity, and a flat folder
that keeps changing is listed again at most once a second (less often when its
listing takes longer); a change after a quiet moment, and the last changes of a
busy folder, are listed as soon as they settle. A watched change also reads the
free space again of each panel on the same volume. A 15-second check
re-lists each watched directory (in tree mode every eligible loaded branch) to
catch missing native/network notifications. It compares the same enumeration
metadata the listing shows and reads metadata separately only for entries whose
enumeration lacks it; an entry whose metadata cannot be read stays unknown, as in
the listing, instead of causing a refresh on every check. A flat panel's directory
stays watched while it is refreshed or re-sorted and while the panel lists another
native folder, and stays watched for the rows still shown when that refresh or
navigation fails. Notifications that arrive after its new listing started may
describe changes that listing missed, so the directory is checked against the new
listing at once when it is shown. A folder the panel navigates to is subscribed
once its listing has read its first entries and is checked the same way when it is
shown; a change to entries already read before the subscription took effect waits
for the 15-second check. A refresh during which no notification arrives is not
followed by another listing, and re-sorting rows that a check found current does
not check them again. On Linux all watches share one inotify instance. If native
notifications cannot be registered for a panel's folder (for example when the
system's watch limit is reached), the folder is checked about every second (less
often for large folders) while the registration is retried after 1, 2, 4 and 8
seconds and then every 15 seconds; a retry that succeeds switches back to
notifications silently. Only when registrations keep failing for a minute does a
line above the panel's details bar say that live updates are unavailable and the
folder is checked regularly, with the reason in its tooltip. Expanded branches
report a failed registration at once and retry with a later refresh, expansion or
collapse, at most once per check interval. If a panel's watcher fails, it restarts
at once, and afterwards at most once a minute; until then that line says that
automatic refresh is paused. Neither is a panel error or a dialog. In tree mode, a
changed set of watched branches registers its native watches before the old ones
are released, so directories watched before and after stay covered; a directory
that becomes natively watched is checked at once, and a collapse alone requests
no refresh. Neither does expanding an unchanged directory: the expansion's listing
records an observation of the whole directory, files included, and the branch's
first check compares with it. A branch listed before its tree was watched,
re-listed by a refresh before its first check, or whose listing kept no
observation (one with more than 4,096 files whose metadata the enumeration lacks)
still requests one refresh of the loaded branches.
Automatic refresh (change notifications and finished file operations) preserves the
viewport, selection, command editing, an open Panel Filter dialog and the computed
sizes of folders that are still listed; folders it adds show as not calculated.
Explicit Refresh discards computed sizes unless a size scan continues across it. A
flat panel's automatic re-read waits while a drag from that panel or a directory
comparison is in progress, and a change notification also waits while a folder the
user expanded is opening its tree, then refreshes that tree; maintenance of
expanded branches waits for a running comparison. When the focused item
disappears, the cursor moves to its nearest remaining neighbor.

### Folder sizes

Folder sizing uses a bounded fair batch and a shared I/O budget: up to the
[Disk I/O concurrency](disk-operations.md) limit of Options › General
(Automatic: four) of parallel reads only for proven local SSD,
one stream for HDD/network/unknown storage and local disks of unknown media type
(a virtual machine's or USB disk). Detection errors remain conservative;
storage is classified once per device on each scan lane. File lengths come from
complete directory enumeration data without opening each file. Other navigation
work has independent capacity.
An active size scan continues across sorting and same-directory refresh; moving
the cursor, changing selection or working in the other panel does not cancel it.
A running total shows `≈` in a contrasting color, a folder still waiting `…`, and
one that a stopped calculation never reached `—`. A finished total is exact only
when every entry could be read: a total that met errors keeps `≈` beside a warning
icon that opens the details, and a cancelled or unfinished total keeps `≈` too.
Skipped links and special files do not make a total partial.
An error never stops a calculation: an entry or folder that cannot be read (access
denied, removed or replaced while it is counted, an unreadable link target, a
sharing violation, a path the system cannot open, a device that stops responding, an
archive member folder that cannot be listed) is skipped, its siblings and the rest
of the tree are still counted, and the total finishes as the size of what could be
read, marked `≈` with the warning icon. The icon's tooltip names the first problem
and how many there were; a click opens the full list (kept within a fixed memory
budget). No dialog opens per error. Only cancelling, leaving the folder or closing
the application stops a calculation; a folder whose whole drive disappears finishes
as a partial total. The status-line total of selected folders shows such totals as
`≈ … (N partial)`, and Properties of a folder says how many items could not be read.
A file row has a tooltip only when its name is shortened (the whole name); a native
file or folder link's row shows its target, read when the pointer rests on it. Size-only
UI updates are combined for both panels and shown
at most four times per second; input and navigation remain immediate.
Sorting by size (Ctrl+F6) keeps folders before files. Folders whose calculation
finished are ordered by their totals, partial totals of a calculation that skipped
unreadable entries included, with equal totals by name; folders without a finished
total (never calculated, still running or cancelled) follow them, by name, in either
direction. While a panel or an archive folder is sorted by size, finished totals
re-sort it: at most once a second while a calculation runs and once when it ends,
and only when a new total moves a folder. The cursor and the selection stay on
their items. A Find result list fed to a panel orders folder rows by their totals
among the files (it does not group folders) and re-sorts when its calculation ends.
In the tree view, totals update without reordering rows; sort again to apply them.

### Drives that come and go

Quick drive/location buttons sit beside the drive dropdown. Both follow the system: a
drive that is added (a USB stick, a card, a mapped network drive, a mount) or removed
appears or disappears within a fraction of a second, its name and free space following
once they are read, and a panel showing a removed drive goes to the nearest folder
that still opens ([when drives come and go](drive-information.md#when-drives-come-and-go)).

## Updates

**Upgrading from 0.8.3 or earlier** requires one manual installation. These
versions still check a repository that is now private. Once 0.8.4 is available,
download it from [GitHub Releases](https://github.com/TomasJelinek/me/releases)
and install it. Future checks will use the new address.

The toolbar's update button, between the actions and Options, shows whether a newer
version exists: its tooltip says "Check for updates", "Checking for updates…",
"Version X is available" (with an accent dot), the download progress, "Restart to
update to version X" (with an accent dot) or why the last step failed (with a red dot).
Clicking the button opens the update dialog and checks for a newer release if the
button is idle, up to date or showing an error. **Check for updates** in About also
opens the dialog and requests a check. The dialog offers these actions.

- **Check now** asks GitHub for the newest release.
- **Download and install** downloads the offered version in the background, checks
  its signature and checksums, and prepares it; nothing changes yet, and you can keep
  working or close the dialog with **Later**.
- **Restart now** closes Midnight Explorer the usual way (running jobs are offered
  first), installs the new version into the same folder and starts it again with the
  same panels and tabs. If the new version does not start correctly, the previous
  version is restored and started, and the dialog says why.
- **Install now** (a copy installed with the Windows installer, the MSI): Download and
  install checks the signature on the checksum list and verifies the new MSI against it.
  Install now closes Midnight Explorer and hands the MSI to Windows Installer, which shows its
  progress window and updates the installation where it is. A copy installed **For all
  users** needs administrator approval: Windows shows its own prompt, and declining it
  changes nothing. Midnight Explorer then opens again with the same panels and tabs, and
  the dialog says how it went: updated, cancelled, not installed because another
  installation was running (try again later), or installed but waiting for Windows to
  restart.
- While an update replaces the installation, starting Midnight Explorer from it does
  nothing: the update opens it when it has finished.
- **Skip this version** stops the startup check from mentioning that version; Check
  now still shows it.
- **Open release page** shows the release on GitHub in your browser, with its full
  notes and downloads.

Options › General › Updates has two choices, both on by default:

- **Check for updates at startup** asks GitHub about 5 seconds after the window
  opens. A successful check suppresses startup checks for 20 hours. After a failure,
  the updater waits before trying again at a later startup. The dot on the button
  signals a new release. You choose whether to download or install it.
- **Include preview releases:** offer releases that GitHub marks as previews. Every
  release so far is a preview, so turning this off waits for the first stable release.

**What is sent:** the check is an HTTPS request to `api.github.com`; downloads come
from `github.com` and GitHub's download servers (`objects.githubusercontent.com`,
`release-assets.githubusercontent.com`). The only header that identifies anything is
`User-Agent: Midnight-Explorer/<version>`; nothing about you, your files or your
settings is sent, but GitHub sees your IP address, as for any visit. Turning off
startup checks stops automatic update requests. You can still check manually.
This setting has no effect on network shares, Network Neighborhood or the HTML
viewer's online mode.

**Which copies update themselves:** an extracted release folder that your account can
change, and a copy installed with the release's MSI, **Just for me** or **For all
users** (see [Windows installer](#windows-installer)). A copy that an administrator extracted (for
example below `C:\Program Files` or `/opt`), a development build and a copy from another
package manager show the reason and offer the release page instead. Midnight Explorer
itself never runs with administrator rights to update: only Windows Installer does, for
an all-users MSI installation, after Windows asks you. Builds made without the project's release
key install no updates.

When upgrading an older MSI installation by hand, choose the same scope as
before. Choose **Just for me** for a personal installation or **For all users**
for one shared by everyone on the computer.

The details, including the signature checks, are in
[Updates](developer/updates.md).

## Build output and version control

Build products and diagnostic output share the ignored `_build/` root. Cargo's
`target-dir` configuration applies to build, test, Clippy, generated Slint Rust,
dependency outputs, incremental caches and rustdoc output:

| Directory | Contents | Git |
| --- | --- | --- |
| `_build/` | Cargo output, including the debug and release executables, and the module, validation and acceptance build folders | Ignored |
| `_build/linux/` | Linux output when a Linux or WSL build shares the checkout with Windows (by setting `CARGO_TARGET_DIR`) | Ignored |
| `_build/tmp/` | Temporary compiler and test files of the build, Cargo and validation helpers | Ignored |
| `_build/qa/` | Test logs, screenshots, diagnostics and disposable experiments | Ignored |
| `.tools/` | Optional toolchains and download caches: a local Rust toolchain, CEF, FFmpeg, the Docker build caches | Ignored |
| `crates/`, `api/`, the other `*-api/` workspaces, `plugins/`, `scripts/`, `packaging/`, `assets/`, `vendor/`, `.cargo/`, `.github/`, root build helpers | Handwritten code, independent plugin and API projects, tests, packaging, assets, patched dependencies, build configuration and CI | Tracked |
| `docs/` | Design, user and developer documentation, dated verification records and documentation images | Tracked |

Cargo writes directly into `_build/`; there is no `target/` directory. Windows
executables are in `_build/debug/` or `_build/release/`; so are Linux executables in
a checkout of their own.

Explicit `CARGO_TARGET_DIR`/`--target-dir` overrides remain supported. Direct Cargo
commands use `_build/` but may use the OS temporary directory; the helpers set
`TEMP`/`TMP` on Windows or `TMPDIR` on Linux to `_build/tmp/`. Global rustup and Cargo
download caches and the application's settings are not build products and keep their
normal locations. Root `build/`, `dist/` and `target/`, compiled binary, object and
library files and logs are ignored as an extra safeguard. `Cargo.lock` is committed
for reproducible dependency resolution.

## Structure

The application workspace (`crates/`):

| Crate | Responsibility |
| --- | --- |
| `midnight-core` | Domain data, commands and events, provider and service contracts, shortcuts, settings formats and sorting |
| `midnight-platform` | Target-selected facade; the implementations live in separate OS crates |
| `midnight-platform-common` | Portable filesystem, transfer, settings and metadata helpers shared by the native adapters |
| `midnight-platform-windows` | Windows-only service implementations and Win32 integration |
| `midnight-platform-linux` | Linux-only service implementations, mount discovery and desktop integration |
| `midnight-engine` | Tokio orchestration, cancellation, bounded workers and batches |
| `midnight-explorer` | The `midnight-explorer` executable: runtime, bounded channels, coalesced UI wakeup, startup and lifecycle |
| `midnight-ui` | Slint presentation: presenters, the virtualized lazy row model and dialogs |
| `midnight-ui-bindings` | Generated Slint types, compiled separately from the handwritten presentation |
| `midnight-ui-input` | Shared keyboard, placement and wheel input policy |
| `midnight-elevation` | The elevated directory reader (one consent lists a folder and its subfolders for a while) and, on Linux, the HTML viewer's AppArmor profile installation |
| `midnight-native-filesystem-host` | Discovery and loading of the independent native and network filesystem packages, and the host side of their browse and read interface |
| `midnight-filesystem-host` | Discovery, validation and supervision of filesystem worker processes, such as the archive worker, and their sessions |
| `midnight-worker-platform` | Process boundary shared by the media and archive worker programs |
| `midnight-work-budget` | Process-wide fair I/O admission |
| `midnight-plugin-host` | Discovery and loading of trusted native viewer plugins and runtime resolution |
| `midnight-viewer-engine` | Viewer sessions; reading, search and file cycling on the backend |
| `midnight-viewer-render` | Viewer text layout and rasterization for backend workers |
| `midnight-viewer-ui` | Viewer windows: thin UI adapters |
| `midnight-image-viewer-host` | Supervision of the restricted image and PDF viewer processes |
| `midnight-web-viewer-host` | Supervision and authority for the optional HTML (Chromium) viewer |
| `midnight-office-preview` | Bounded previews of Office documents' contents |
| `midnight-media-host` | Video playback, trusted media installation and restricted decoder transport |
| `midnight-media-output` | Native audio output for playback |
| `midnight-thumbnail-host` | Scheduling, broker and persistent cache of the thumbnail workers |
| `midnight-compare-engine` | Bounded read-only text, image and byte comparison on workers |
| `midnight-compare-ui` | File comparison windows |
| `midnight-update` | Update checks, verified downloads, staging, installation with rollback and the Windows Installer hand-off |
| `midnight-acceptance` | Opt-in end-to-end acceptance suite |

The public APIs and SDKs (`api/`, `filesystem-api/`, `image-viewer-api/`,
`thumbnail-api/`, `web-viewer-api/`, `worker-api/`) and the plugins in `plugins/` are
separate Cargo workspaces.

No filesystem operations or engine implementation are reachable from `midnight-ui`.
Full-list sorting and identity-index construction run off the UI thread. UI
delivery is batched with a short work budget and one outstanding wakeup.

The `midnight-platform` facade only selects the target adapter. `DirectoryService`,
`VolumeService` and `StorageService` are defined in core; their `FileSystem`
aggregate is the engine contract. Each platform implements these interfaces in its
own crate, and the facade's tests run against the selected adapter on each platform.
Windows and Linux implementation bodies and OS-specific tests do not share source
files. Optional `DesktopServices` aggregates `IconService`, `TerminalService`,
`PropertyService`, `LocationService` and `OpenService`; native workers implement these
separately from filesystem navigation. Desktop work and size scans have independent
budgets.

## Checks

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked --features midnight-acceptance/acceptance -- -D warnings
cargo test --workspace --locked
cargo build -p midnight-explorer -p midnight-elevation --locked
cargo run -p midnight-explorer --locked -- --smoke-test
cargo run -p midnight-explorer --locked -- --ui-smoke-test --software
```

These are the main workspace's checks, with CI's formatting and Clippy commands (the
`acceptance` feature makes Clippy check the acceptance suite too). CI runs the
workspace tests through `scripts/ci-workspace-tests.py`, which runs the same test
targets in several Cargo invocations; locally, run it as
`python -B scripts/ci-workspace-tests.py --keep-test-artifacts` (CI runs its gates in two
shards side by side, with `--shard libraries` and `--shard targets`). Both smoke tests need
the native filesystem package beside the executable (a helper build installs it), and
the UI smoke test needs a display. [Full validation](#full-validation) runs every test of CI for the
platform with one command, but not the formatting, Clippy and source size checks.
During implementation, build the affected test targets once and use the
[targeted parallel runner](developer/test-execution.md) for independent
headless suites. It shares a CPU thread budget across up to four processes,
combines the filters for the same test executable and keeps separate logs. Keep
desktop/input and performance checks serial; run full gates after the
implementation batch is coherent.

`--snapshot FILE.png` runs the UI smoke check and saves a screenshot of the native
window after both directories have finished loading. UI smoke checks use fresh
in-memory settings and never load or save the user's settings. An application
error dialog fails the check instead of producing a passing screenshot. The image is
encoded and written by a backend worker, which never overwrites an existing file.
Linux and Windows use the same source; CI's build and test commands are in
`.github/workflows/ci.yml`.

The [code style](../CODE_STYLE.md) follows the public Rust Style Guide and Rust API
Guidelines: rustfmt at 100 columns, UTF-8/LF, and a 100,000-byte maximum for
handwritten source files. Run `pwsh scripts/check-source-size.ps1` on Windows or
`bash scripts/check-source-size.sh` on Linux; CI runs both.

## Design and scope

The [main architecture](superpowers/specs/2026-11-04-dual-pane-file-manager-design.md)
is extended by later dated designs, such as
[mouse activation](superpowers/specs/2026-11-04-mouse-activation-design.md),
[compact controls and volume tooltips](superpowers/specs/2026-11-04-compact-tooltips-design.md),
[the viewer and virtual filesystems](superpowers/specs/2026-11-04-viewer-vfs-design.md)
and [the dynamic plugin interface](superpowers/specs/2026-11-05-dynamic-viewer-filesystem-plugins-design.md).
Later accepted requirements supersede earlier designs; the
[documentation map](README.md) lists the current contracts.
[Salamander](glossary.md#salamander) sources supplied separately are behavioral
reference only; this
implementation does not copy its source, assets or resource strings. The About
dialog shows the copyright line, the license and Slint attribution: the Made with
Slint pill at the right end of the tab row under its sky (in a narrow dialog, at the
top right of the About tab). Midnight
Explorer is licensed under the GNU General Public License, version 3 or later
([LICENSE](../LICENSE)), as are its plugins. A macOS port is planned
(PLAT-01 in the [backlog](implementation-backlog.md)): the application has no
macOS platform services yet and does not build there; only the independent native
filesystem plugin has macOS source.
The [asset provenance record](asset-provenance.md) distinguishes project-created
artwork from icons supplied at runtime by Windows or installed desktop themes.

[Checksums on Ctrl+F8](developer/checksums.md) use a separate modeless window
with SHA-256 by default, optional SHA-512, SHA-1, MD5 and CRC32, background
calculation, per-algorithm copy, safe manifest export and a Verify page for SFV, MD5,
SHA-1, SHA-256 and SHA-512 files. A run has no limit on files, folder depth
or manifest size; its memory follows its rows (about 200 bytes per SHA-256 row). The
results select like other lists (click, Ctrl+click, Shift+click, the cursor keys with
Shift or Ctrl, Space, Insert, Ctrl+A, Ctrl+D); Copy, Ctrl+C, Ctrl+Shift+C and the
context menu take the selected rows, while Save manifest… writes every calculated row.
While a calculation runs and nothing is selected, the list keeps the file being
calculated in view. The rows show in the order calculated until you click a column
heading (File / folder, Bytes read, Status or the shown checksum) to sort by it; another
click turns the direction. Rows calculated later take their places in that order, files
still waiting stay at the end, and the selection and the cursor stay on their rows.
Copies and checksum files keep the order calculated. Drag the edge after a heading to
resize its column.

Viewers, filesystems and thumbnailers are separately loadable [plugin](glossary.md#plugin)
packages under
the executable-adjacent `viewers/`, `filesystems/` and `thumbnailers/` folders. The
three text/source/Markdown viewer packages and the native and Network Neighborhood
filesystem libraries use a versioned C ABI and run as trusted native code. The viewer
plugin API (`api/`) uses ABI 1.0. See
[plugin interfaces](feature-status.md#plugin-interfaces) for the current package
versions and the [developer guide](developer/README.md) for SDK compatibility.
The image and PDF viewers, thumbnailers, video playback and archive worker are separate
executables with versioned protocols, run as restricted processes for untrusted
parsing; the HTML viewer runs Chromium in its own process tree with Chromium's
sandbox enabled. Slint rendering and
Tokio orchestration stay in the host. Missing packages remove the corresponding
features. Native panel browsing, metadata, capacity/storage queries and native F3
content use the separate Windows/Linux filesystem libraries. Other native operations
and watches still use host platform services; moving them to the generic provider
interface is in progress.
Plugins share this Git repository but have independent Cargo workspaces under
`plugins/`, with their own builds, dependencies and tests. CI checks the basic,
source, Markdown, image and PDF viewers, the image thumbnailer, the video
thumbnailer's platform-decoder helpers, the viewer ABI conformance fixture and the
native, network and archive filesystems from exported plugin directories, plus all
public API workspaces. The HTML viewer and the video thumbnailer's bundled FFmpeg
helpers build in the [release workflow](release-build.md#release-builds-on-github).
Their plugin tests run in [full validation](#full-validation) when the inputs exist.
The [developer guide](developer/README.md#architecture-and-ownership) lists the
shared image decoder and the public packages that plugins use. A plugin must build
without the application sources. It cannot depend on private application crates
or modify the host. The host owns API extensions. Distribution packaging consumes
plugin artifacts.

Archives are browsed through installed archive [workers](glossary.md#worker): ZIP, 7z, GZIP, XZ, Bzip2,
Zstandard, TAR, and TAR compressed with GZIP, XZ, Bzip2 or Zstandard.
Enter/double-click opens an archive, directories and `..` navigate it, saved tabs
retain typed provider addresses, and F3 reads member content through the broker.
Members have opaque identities; duplicate names remain distinct (ZIP records that
the reader indexes under one name are listed once, unreadable). Missing providers
or changed sources retain unavailable saved tabs with a diagnostic. Archives are
read-only: nothing is written, moved or edited inside them, F4 does not open their
members, and RAR is not supported. F5 copies
members out through the verified background copy queue.
Enter on an archive member that is itself an archive (a ZIP or tar.gz inside a ZIP,
or any supported format inside another) opens it in the same panel, up to 4 archive
levels deep: the path bar shows the whole path (for example
`outer.zip/folder/inner.zip/sub`), Backspace and `..` go up through the levels with
the inner archive under the cursor, and F3, F5 and history work at every level. The
member is staged and verified through
its enclosing archive (in memory when small, otherwise in a private
[spool](glossary.md#spool) file), with
progress in the status bar and cancellation by navigating away. Saved tabs, Hot Paths
and history keep the whole path, and opening one opens every level again.
Details and limits are in [archives inside archives](archive-formats.md#archives-inside-archives).
At most 15 archives opened from native files are open at a time; tabs and viewers
that show the same archive share it. A tab that moves on to another archive hands its
own archive over; while 15 archives are still in use elsewhere, opening another asks
"15 archives are already open" and offers to close one of them (the tabs that show it
go to its folder and its viewers close), then opens the archive. Point at a Close
button to see the archive's whole path
([archive operation limits](archive-formats.md#current-operation-limits)).
Decoded content has no artificial size ceiling; the free space of the private spool
volume bounds it, and staging stops before that volume falls below a free-space
reserve of max(1 GiB, 2% of its capacity). Full
limits and supported codecs are in the [archive API reference](developer/filesystem-api.md).
[Archive associations](archive-formats.md) include Python wheels and other ZIP
packages. Options › Archives keeps document/media/application containers unchecked
by default; each extension can be enabled explicitly. The entrance-arrow icon marks
enabled native archives only when their provider is installed.
Each OS has a separate native provider implementation. A copy or move name conflict
shows the source and the existing destination and needs an explicit choice before
anything is replaced. Planned work (see the [backlog](implementation-backlog.md)):
the rest of the generic provider migration, tests on live SMB and FUSE mounts, and
reusable sudo terminal sessions ([design](superpowers/specs/2026-11-04-terminal-sessions-design.md)).

### Internal viewers

F3 opens the installed viewer for the file's type:

- the image viewer for PNG, JPEG, GIF, WebP, BMP, ICO, TIFF, SVG and AVIF;
- the PDF viewer for PDF documents;
- the Markdown viewer for `.md`, `.markdown`, `.mdown` and `.mkd`, which shows
  CommonMark and GitHub Flavored Markdown without their markers: headings, emphasis,
  code, quotes and alerts, nested and task lists, tables, links and autolinks,
  footnotes, HTML blocks (centred logos, badges, `<details>`) as inert text, links
  and structure, and images as links to their source
  ([supported Markdown](../plugins/midnight-viewer-markdown/README.md#supported-markdown));
- the source viewer, with highlighting for its
  [supported language catalog](../plugins/midnight-viewer-source/README.md) (including
  `.csv` and `.tsv`, colored column by column);
- the [HTML viewer](developer/WEB_VIEWER_API.md) for `.html`, `.htm` and `.xhtml`;
- the Office preview for the readable contents (text, tables and sheets) of DOCX,
  XLSX, PPTX, ODT, ODS and ODP files, shown through the HTML viewer, which it
  requires; it runs no macros and evaluates no formulas. It shows Word headings and
  list numbers, sheet numbers in their cell formats, and slides title first with their
  speaker notes, but not fonts, colours or page layout;
- the video viewer, which plays WebM, Matroska, MP4/MOV, AVI, Ogg, WMV/ASF and 3GP
  files with seeking (see the [video worker guide](../plugins/midnight-thumbnail-video/README.md)
  for codecs);
- and the basic text/hex viewer for other files.

Alt+F3 always requests the basic plugin's Text mode,
including for binary input. The mode selector changes between modes supported by
the current plugin. Unknown or budget-limited syntax stays readable as plain text.
[Viewer file types](viewer-associations.md) can be changed in Options › Plugins.

A video starts playing as soon as it opens, with a bar of controls below it: −10 s,
Play/Pause and +10 s, the
timeline (click or drag to seek; Left/Right and Home/End when it has the focus), the
position and duration, a speaker button, a volume slider and the full-screen button. In
every window the controls share the footer's row, after the previous and next file
buttons and the status. A narrower window shows −10 s, Play and +10 s as their symbols
alone, with their names in tooltips, and shortens the time and the status; a narrow one
leaves the time and the volume slider out (M still mutes), and the timeline takes the
room that is left. A left click on the picture (or the dark bars
beside it) pauses a playing video and plays a paused one, as Play/Pause does, which
follows at once; at the end of the video it plays it again from the start. The click
acts once the double-click time (half a second) has passed, because a double click on
the picture switches full screen and leaves the video playing or paused as it was. A
drag, a right or middle click and the click that brings an inactive viewer window to
the front do not play or pause, and clicks on the controls below the picture do only
what those controls do. The −10 s and +10 s buttons
jump back or forward 10 seconds from the position shown; Left and Right, in the video or
on the focused timeline, step 3 seconds. Both stop at the start and the end; a video that
cannot seek disables them. A seek, with the first frames it decodes, may take up to 30
seconds, for a video on a slow network disk for example; other reading or decoding of a
playing video, 8 seconds. Past that the video stops with "Reading or decoding the video
took too long". The speaker button (or M in the video) mutes the
sound and unmutes it at the level it had. The slider sets the level from 0 to 100% and
is heard at once, without a pause or a seek; with the focus on it, the arrow keys
change it in steps of 5% and Home/End go to silence or full volume, and moving it
unmutes. Like most desktop volume controls, the slider follows loudness rather than
amplitude: half way is about −18 dB. The level and the mute stay for the
next video shown in the same window; a new viewer window starts at full volume. For a
video without sound (no audio track, an audio codec the viewer cannot play or no output
device, which the status line names) the speaker and slider are disabled. On Windows
the sound plays on the output that was the default when the video opened: choosing
another default output does not move it. On Linux it goes to ALSA's default device,
which a sound server such as PipeWire usually routes to the current output. When the
output device goes away during a video (unplugged headphones, a USB headset), the video
goes on: its sound moves to the current default output at the same position, or, when
there is none, the video plays without sound and the status line says why.

Once the first frame shows, the status line gives the video's details: its size in pixels,
its frame rate and its bitrate, for example "1920 × 1080 pixels · 29.97 fps · 8.4 Mbit/s".
The details share the footer with the playback controls. In a very narrow window they
appear just above the controls. Hover over a shortened line to read it in full.
The frame rate is measured from the first frames the viewer decodes, so it appears a moment
after the size; the bitrate is the file's average over its duration and is left out when
the video does not state its duration.

Every viewer can fill the screen: images, PDF documents, videos, text, source,
Markdown, hex and HTML. The last button of the viewer's footer (after the zoom's + for
an image or a PDF document, after the mode chooser in the other views) and of the
video's controls (after the volume slider), or Alt+Enter, enters full screen and leaves
it again; the button shows four corners pointing out while a press enters full screen
and pointing in while it leaves it, and its tooltip and accessible name say which
(**Full screen** or **Exit full screen**). Alt+Enter also works while one of the
viewer's buttons has the focus, such as Play after a click, and can be changed in
Options › Keyboard (`viewer.fullscreen`). A double click on an image, a PDF page or a
video enters full screen too, and the next double click leaves it (on a video without
playing or pausing it); in text, source,
Markdown, hex and HTML a double click does not switch full screen. In full screen the
controls stay below the content, except for a video: its controls and the status line
lie over the foot of the picture, which keeps the whole screen, and hide 2 seconds
after the mouse last moved, together with the mouse pointer. Moving the mouse shows
them and the pointer again for another 2 seconds, and they never hide while the pointer
is over them. The viewer stays in full screen when it shows
another mode or the next file, for example with Space. Escape never closes a viewer in full screen: one press at a
time, it first closes the typed zoom field, an open Exif panel and an open Find bar and
stops a whole-file copy, then leaves full screen, and the next Escape closes the viewer. That holds as well for a
viewer that opened in full screen because the main window was in full screen. Leaving
full screen gives the window back the size and position it had before it entered full
screen. An image keeps its fit or zoom as after any change of the window's size, and a
video goes on playing; once the new size has held for a moment, its pictures are decoded
at that size in the screen's own pixels (up to 16 megapixels, more than a 4K or 5K
screen), so a video stays sharp in full screen, a paused one included. Full screen is not saved: the next viewer opens over the main
window as before.

Each viewer opens exactly over the main window, at its size and position, and
maximized or full screen when the main window is. Under Wayland, which lets no
application place its windows, the desktop is asked to center the viewer over the main
window. GNOME does, which covers the main window exactly while it lies within the
screen's work area, and a viewer that GNOME would maximize because it is large stays at
the main window's size; a desktop without that support places the viewer by its own
rules. Escape closes it, also from its search field; while the Find bar is open, the
first Escape closes the bar, whatever has the keyboard. Space or Alt+Right in the content area advances through the captured
panel order, wrapping after the last regular file; Backspace or Alt+Left goes back.
The two small arrow buttons at the start of the footer, **Previous file** and **Next
file**, do the same in every viewer, a video's and an HTML page's included; their tips
name the keys, and Ctrl+Backspace and Ctrl+Space too where the viewer came from a panel
or Find window. Tab reaches them like the footer's other buttons, and Space or Enter
presses the focused one. They are disabled when there is no other file to open: a
generated list, an image pasted from the clipboard or a file alone in its order.
Insert selects the file shown in the panel the viewer was opened from, or unselects
it, as Insert does in the panel; the viewer stays on that file and the panel's cursor
where it was. A file viewed from a Find window is selected in that window's results.
The **Select** button at the start of the status line marks the file and changes to
**Selected**; press it again to clear the mark. Its tip names the key. In the video
viewer, Insert also works while a playback control has keyboard focus. The button is
shown only while the panel still shows the folder or search results the viewer came
from; an archive member, a generated list such as a panel warning, or a followed
link's target that the panel does not list has none. Ctrl+Space and Ctrl+Backspace open the next and previous
file of the same order that is selected there, wrapping as Space does; the status line
says when no other file is selected. In an HTML page, Insert, Ctrl+Space and
Ctrl+Backspace stay with the page, so the button is the way to select it there.
In very large folders
(an order beyond 8 MiB of paths, roughly 25,000–65,000 files) navigation cycles
within a contiguous window around the opened file, centered unless it reaches the
start or end of the folder. Space and Backspace load the file they open as it is
at that moment, so a file changed after the viewer started shows its current
content. A single-file view, such as a Find result, reopens the same captured
file instead, so a change to that file is not loaded.
**Find**, at the end of the row above the text (a row of its own in Text and Hex),
or Ctrl+F opens the Find bar just above the text, the same bar as in the file
comparison and a command's output window: the field, **Aa** (match case), **Whole
words**, **Previous** and **Next** in one row, ending with a **×** that closes it, as
Escape does. A narrow window keeps the one row: Previous and Next become ↑ and ↓, and
Whole words *Words*; with a large font in a very small window, Previous and Next give
way to Enter, Shift+Enter, F3 and Shift+F3. Opening Find again
selects the query, so typing replaces it; F3/Shift+F3 find the next/previous match, and
changing Aa or Whole words searches again. A new viewer starts with the text last searched
in any viewer since the application started, so F3 searches for it at once; a file viewed
from the Find window's results starts with the text Find searched the files for, with its
Case sensitive and Whole words choices. The text is not kept after the application
closes. Scrollbars, the
wheel, arrows, Page Up/Down and Ctrl+Home/End navigate without loading the
complete file; Page Up and Page Down glide through the page as a wheel notch does
(Scrolling glide sets for how long, and Off moves the page at once). Drag selects text and Ctrl+C copies the selection. In a text, source or
Markdown viewer, Ctrl+A selects the whole file, and the status line shows "Whole file
selected" with the file's size; Ctrl+C then copies the file's text as the viewer shows
it, read in the background with progress in the status line. Escape stops a long copy,
and nothing is copied unless the copy finishes. Copy takes up to 64 MiB of text; for a
larger file, copy the file itself with F5 instead. In the hex view, Ctrl+A selects the
rows shown, and in an HTML page it selects all in the page. These shortcuts are
configurable in Options › Keyboard.
Text and source modes support word wrap using the Wrap control or Ctrl+W. Binary
files open with byte offsets, hexadecimal bytes and a printable character column;
their columns remain fixed when wrapping is enabled for text.

Images use the same `image` and `moxcms` libraries as image thumbnails, with original
pixels decoded once in a restricted worker. Use Fit, 1:1, +/−, Ctrl+mouse wheel,
Ctrl+Plus/Equal, Ctrl+Minus, Ctrl+0 and Ctrl+1 to zoom, or Ctrl+Y to type a zoom
percentage. Drag to pan. Animated images show their first frame. This viewer does not
require or enlarge a thumbnail.
Pointing at the image shows its size in pixels and, for a photo, when it was taken. A
JPEG, PNG or WebP photo with EXIF details has an **Exif** button before the zoom
controls. Pointing at it shows the most important details, one per line: when the photo
was taken, the camera and lens, the exposure (shutter time, aperture, ISO and focal
length), the dimensions and the place, leaving out what the photo does not record. The
button opens a panel with the camera, lens, capture date and time, exposure,
aperture, ISO, focal length, exposure compensation, flash, dimensions, GPS position and
altitude, and the writing software, as far as the photo records them. Its values are
selectable text: drag across one, or click in it and press Ctrl+A, then Ctrl+C copies
it. When the photo
records where it was taken, **Open in Google Maps** shows the place in the default
browser (`https://www.google.com/maps?q=<latitude>,<longitude>`); the status line says
whether the browser was started. The panel stays open for the next photo; Escape, Close
or the Exif button closes it. The details are read in the restricted image worker and
shown as plain text; a damaged EXIF block only leaves details out.
A damaged or unsupported image or PDF names the decoder's reason in the status, for
example "This image is damaged or incomplete: unexpected end of file".

**View image from clipboard** (Ctrl+Shift+B, the toolbar's clipboard button, or Tools in Hotkeys Overview, F10) opens the
image on the clipboard in the image viewer, as Open Salamander's image viewer does: a
screenshot (Print Screen, Win+Shift+S), or an image copied in a browser or an image
editor. On Windows the viewer reads the clipboard's PNG, which keeps transparency, or
else its bitmap (CF_DIBV5, then CF_DIB, which Windows offers for every copied bitmap); on
Linux it reads the `image/png` that X11 and Wayland programs offer. The title shows
"Clipboard image.png", or "Clipboard image.bmp" for a bitmap. The image is read once,
when the command runs: an image copied later does not change it. It is an image with no
file, folder or panel behind it, so Space and Backspace stay on it and Insert has no
file to select. Zoom, Fit and 1:1 work as for an image file; 1:1 shows one image pixel
on each screen pixel, also on a high-DPI screen. The image viewer's limits apply: at
most 32,768 pixels on a side and 67,108,864 pixels in all. A larger image, a clipboard
without an image, or an image viewer turned off in Options › Plugins is reported in a
message instead, and the image is read only by the image viewer's restricted worker.
Ctrl+Shift+B was Brief view's key before Alt+2: assigned to Brief view in an earlier
version, it keeps that, and View image from clipboard has no key until one is assigned
in Options › Keyboard (`app.view-clipboard-image`).

In the image viewer, **Ctrl+C** copies the shown image to the clipboard at its original
size, with its transparency: as a PNG and a 32-bit bitmap on Windows, and as
`image/png` under X11 or XWayland on Linux (a Wayland session without XWayland can
paste images but not copy them, as for files). The restricted image worker renders the
pixels, and the status line says when the image is on the clipboard or why it is not. A
PDF page is not copied as an image. A wide enough window shows **Copy**, **Paste** and
**Save as** buttons beside the zoom controls of an image; the keys work in every window.

In a viewer, **Ctrl+V** shows the clipboard's image instead of the viewed file, as Open
Salamander's image viewer's Paste does: it opens in the image viewer where this viewer
was, with the same size and position, and this viewer closes. Without an image on the
clipboard the viewer stays as it was and its status line says so. An HTML page keeps
Ctrl+V for its own fields.

**Ctrl+S** opens the system's Save dialog. For an image that the viewer can decode
at full size, the destination name's extension selects the output format. Choose
PNG, JPEG, lossless WebP, GIF, BMP, TIFF, ICO, TGA, PPM, QOI, Farbfeld or Radiance
HDR. An unrecognized or missing extension selects PNG. If the original and new
names select the same supported format, the viewer copies the original file.
Otherwise it encodes the displayed image at its original size. JPEG, PPM and
Radiance HDR use a white background for transparent areas. This choice of
formats also applies to an image from the clipboard.

For other files, including PDFs and images too large to decode at full size, the
viewer saves a copy of the file as opened. It checks the source again and reports
a change instead of saving different data. An archive member saves unpacked.

If the destination exists, the viewer asks **Replace it?**. Long names wrap and
scroll above the answers. Choose **Replace** to continue or **Cancel** or Escape
to leave the original alone. The status line names the saved copy and, if you
[keep replaced files for recovery](disk-operations.md#keep-replaced-files-for-recovery),
the previous file's new location.

The [HTML viewer](developer/WEB_VIEWER_API.md) renders HTML with
embedded Chromium inside the normal viewer. Its runtime is a separate plugin
package included by the normal build helpers; building `midnight-explorer.exe` alone does not
install Chromium. Build/package steps are in the
[independent provider README](../plugins/midnight-viewer-html/README.md).
**Find** or Ctrl+F searches; Escape closes the Find bar first, also while the page has
the keyboard, and then the viewer. It works as a small browser: the row above
the page has **Back** and **Forward**, enabled while there is a page to go to, and
**Reload**, which reads the file again from disk (F5 or Ctrl+R; Alt+Left and Alt+Right go
back and forward too while there is a page in that direction, and otherwise still cycle
files). The status line shows the page's title, or "Loading…" while it loads, and the
pointer changes over links (a hand), text (an I-beam) and anything the page styles.

HTML starts offline with its JavaScript running, so local pages, saved pages and
generated documentation behave as in a browser; offline, a page's scripts reach no
network and cannot read other files. Untick **JavaScript** to turn scripts off for the
page; the next pages of that viewer window keep that choice. **Online** allows network
for that document only and removes access to its local files; online, scripts can read
and transmit the document. A page shows with its own stylesheets, fonts and images,
also from a page saved "complete" (its `_files` folder) and from folders above it, as
generated documentation (rustdoc, MkDocs, Sphinx, Javadoc) keeps them, up to 16 levels.
It has been tested with real Chromium on Windows and, on Linux, on Ubuntu
24.04 under WSL (XWayland) ([Linux record](verification/2026-11-10-html-linux.md));
a test on a native Linux desktop is pending (PLAT-02 in the
[backlog](implementation-backlog.md)).
On Ubuntu 23.10 and later (24.04, Mint 22), AppArmor denies Chromium's sandbox the
user namespaces it needs. The first HTML document that this stops shows why in the
page's place, with an **Install…** button that installs the viewer's AppArmor profile
after administrator authorization (polkit) and opens the document again; nothing is
installed before that. Alternatively an administrator can install the package
system-wide and run its root-owned copy of `install-html-viewer-apparmor.sh` with
sudo (see [packaging/linux/README.txt](../packaging/linux/README.txt) and the
system-wide installation under [Linux desktop launcher](#linux-desktop-launcher));
never run a copy that your account can change with sudo. Without a trusted
`/usr/bin/pkexec` the viewer only explains this, naming the command only for a
root-owned installation; Chromium never runs without its sandbox. See
[system requirements](system-requirements.md).

Links in Markdown and HTML pages and in Office previews follow one policy, decided
before anything opens; a link never runs a program:

- `#name` scrolls within the document;
- a relative path, or a `file:` URL without a host, resolves against the document's
  folder: a file that a viewer shows opens in the same viewer window, a folder opens
  in the active panel, and any other file is shown in the active panel with the
  cursor on it;
- `http`, `https` and `mailto` links go to the system's default handler;
- other schemes are refused, and the status line names the scheme.

Pointing at a link shows its target on the status line, and a click follows it. In a
Markdown page, Tab and Shift+Tab move a focus ring through the links and Enter follows
the focused one; an HTML page keeps these keys. Alt+Shift+Left and Alt+Shift+Right,
or the mouse's Back and Forward buttons, go back to the document a link was followed
from and forward again, in Markdown and HTML alike. Alt+Left and Alt+Right cycle files,
except in an HTML page with a page to go back or forward to, as the **Back** and
**Forward** buttons show ([keyboard map](keyboard-shortcuts.md)). An offline HTML page's
script cannot open a web or mail address in your browser by itself: only the link under
the pointer, which the status line shows, opens.

Plugins are independent Cargo projects in `plugins/`, with their own tests and locks.
Only built packages under `viewers/<package>/plugin.toml` (text/source/Markdown),
`viewers/<package>/image-viewer.json` (isolated image/PDF worker) or
`viewers/<package>/web-viewer.json` (HTML viewer) in the resolved installation are
discovered; video playback uses the video thumbnailer package under `thumbnailers/`.
Options › Plugins lists available/refused packages and lets you disable
or enable them, edit their extension associations and choose precedence for the next
startup. Missing or disabled plugins remove their
capability; the host has no built-in parser fallback. Any number of viewer windows
may be open at once; each has its own backend worker, and each image, PDF, HTML or video
window its own helper process. Reading, parsing, search, layout and rasterization run on
backend workers.

Native plugin code is trusted application code, **not sandboxed**. Keep the executable
with its `viewers/`, `filesystems/` and `thumbnailers/` folders together, and never
install DLLs from the directory being browsed. The loader refuses an installation, a
file in it or a folder above it that is a link leading elsewhere, or that belongs to
an account other than you, the system or administrators (Linux: you or root). See the
[resolution and security contract](developer/runtime-discovery.md).

### Windows installer

From 0.6.1 each release also has `midnight-explorer-<version>-x86_64-pc-windows-msvc.msi`,
an installer for the same files as the ZIP; a copy installed with it is an
[MSI installation](glossary.md#msi-installation). From 0.6.3 it first asks who can use
Midnight Explorer on this computer (0.6.1 installs just for you; 0.6.2's MSI stops with
Windows Installer error 2228 and installs nothing, see
[Troubleshooting](troubleshooting.md#windows-the-062-installer-stops-with-error-2228)):

- **Just for me** (the default): without administrator rights, into
  `%LOCALAPPDATA%\Programs\Midnight Explorer (MSI)`, the folder of the earlier per-user
  installer, which it updates in place.
- **For all users of this computer:** into `C:\Program Files\Midnight Explorer (MSI)`;
  Windows asks for administrator approval (UAC) before installing, and the Install button
  shows the UAC shield. The folder keeps Program Files' permissions, which only
  administrators can change. Pick this if several accounts use the computer.

Either way it adds **Midnight Explorer** to the Start menu (yours, or every account's)
and an entry to **Settings › Apps › Installed apps** (Add/Remove Programs), from which
you repair or remove it. On a first start from that entry the left panel opens your
profile folder (Just for me) or the Windows drive, such as `C:\` (For all users). Removing it deletes the installed files and leaves your settings
in `%LOCALAPPDATA%\Midnight Explorer`. Running the installed version's MSI again offers
**Repair** or **Remove**.

- **One kind at a time:** from 0.6.4 the installer refuses the second kind while the
  other is installed, an installed 0.6.1 included. When Midnight Explorer is installed
  for all users, **Just for me** cannot be installed: its Install button is disabled and
  the installer says "Midnight Explorer is already installed for all users. Remove it in
  Settings > Apps > Installed apps before installing it just for you." The same applies
  the other way round, and to a silent installation, which ends with that message
  (exit code 1603; [Troubleshooting](troubleshooting.md#windows-the-installer-says-midnight-explorer-is-already-installed)).
  To switch, remove the installed copy in **Installed apps** first;
  your settings stay. The installed kind itself is updated as usual, and when only an
  all-users copy is installed the installer preselects For all users so that it updates
  that copy. The same version cannot be installed both ways: running its MSI again
  offers Repair or Remove of the installed copy. 0.6.3 still installed the second kind
  beside an earlier version; removing one of two such copies leaves its files behind
  ([Troubleshooting](troubleshooting.md#windows-removing-one-of-two-msi-installations-leaves-its-files)).
- **Without the dialog:** `msiexec /i <file>.msi /qn` installs just for you. From a
  PowerShell started with **Run as administrator**, `msiexec /i <file>.msi /qn ALLUSERS=1`
  installs for all users. `INSTALLDIR=<folder>` chooses another folder in a silent
  installation.

- **Updates** from 0.8.3 or earlier require a [manual upgrade](#updates) to 0.8.4
  or later. After that, the update dialog downloads the next release's MSI, checks it
  against the signed `SHA256SUMS` and hands it to Windows Installer (**Install now**).
  An all-users installation asks for administrator approval first. You can also run
  a newer MSI by hand with the same installation scope. An older MSI refuses to
  replace a newer installed version.
- **Check the download:** compare its SHA-256 (`Get-FileHash <file>.msi` in PowerShell)
  with its line in the release's `SHA256SUMS`, whose signature `SHA256SUMS.minisig`
  the project's release key makes ([check a download by hand](troubleshooting.md#check-a-download-by-hand)).
  The installer is not code-signed, so Windows SmartScreen may warn before it runs.
- The ZIP stays available for a portable copy. Neither installer folder is the one that
  **Move to my profile…** copies to or the one this guide names for an administrator's
  copy of a build, so the copies never overwrite each other. Neither installation shows
  the shared-installation notice: only you, or only administrators, can change them.
  As with the ZIP, no Visual C++ runtime is needed from 0.6.4 on.

### Linux packages

From 0.7.0 each release also has three Linux packages with the same files as the
tar.gz ([building them](release-build.md#linux-packages-deb-rpm-appimage)):

- **`.deb`** (Ubuntu 24.04 and later, Linux Mint 22 and later, Debian 13):

  ```sh
  sudo apt install ./midnight-explorer-<version>-x86_64-unknown-linux-gnu.deb
  ```

- **`.rpm`** (Fedora 44 and later, openSUSE Leap 16 and Tumbleweed):

  ```sh
  sudo dnf install ./midnight-explorer-<version>-x86_64-unknown-linux-gnu.rpm
  sudo zypper install ./midnight-explorer-<version>-x86_64-unknown-linux-gnu.rpm
  ```

  Give the file with `./` (or its full path): apt and dnf then install the file and
  fetch the runtime libraries it needs from the distribution, including polkit's
  `pkexec` and the HTML viewer's Chromium libraries. zypper asks to confirm the
  unsigned package. The packages are not signed by a distribution key; check them
  against `SHA256SUMS` ([check a download by hand](troubleshooting.md#check-a-download-by-hand)).

  Both install Midnight Explorer into `/opt/midnight-explorer`, owned by root, with the
  command `midnight-explorer`, a **Midnight Explorer** entry in the applications menu
  and its icon. As in any root-owned installation, **Retry with authorization** works,
  and no shared-installation notice appears. On Ubuntu 23.10 and later, the HTML
  viewer's notice offers **Install…** for the AppArmor permission of Chromium's sandbox
  as for the archive installed in `/opt` (the package does not install it by itself).
  The package manager updates and removes it: a newer release's package installed the
  same way replaces it (`sudo apt install ./<newer>.deb`, `sudo dnf upgrade
  ./<newer>.rpm`), and `sudo apt remove midnight-explorer` or `sudo dnf remove
  midnight-explorer` removes it, leaving your settings. The update dialog checks for new
  versions as usual but installs none: it says to install the new version's package.
- **AppImage** (any x86-64 glibc 2.39+ desktop with the
  [runtime libraries](system-requirements.md#runtime-software)): one file that runs
  without installing:

  ```sh
  chmod +x midnight-explorer-<version>-x86_64-unknown-linux-gnu.AppImage
  ./midnight-explorer-<version>-x86_64-unknown-linux-gnu.AppImage
  ```

  It needs FUSE (`fusermount3`, the `fuse3` package; installed on desktop systems);
  without it, add `--appimage-extract-and-run`. At its first start it adds a menu entry
  that starts this AppImage file; after moving the file, start it once from its new
  place. It contains the complete application with all plugins but not
  `midnight-elevated-listing`: the AppImage runs from a temporary, user-mounted folder
  where root permission cannot be trusted, so **Retry with authorization** is not
  offered (the message says the authorization helper is missing; install the `.deb`
  or `.rpm` for it). On Ubuntu 23.10 and later the HTML viewer cannot start Chromium's
  sandbox from an AppImage either, since the AppArmor permission names a fixed path.
  The AppImage does not update itself: download the new one from the release page.

### Shared installations

A release package runs from any folder you extract it to; no script or installer is
needed. When other accounts can change the installation (a folder created directly
below a Windows drive root such as `C:\Tools`, which every account may modify, or on
Linux group- or world-writable files), plugins still load: anyone who can change those
files could replace Midnight Explorer itself. A notice above the panels says so once
for that folder:

- **Secure this folder** (no administrator rights; only for a folder you own) limits the
  folder and everything in it to you, the system and administrators. On Windows it
  inherits its permissions from its parent again when that is private (this repairs a
  folder you moved there from a shared location, which keeps its old permissions), and
  otherwise gets permissions of its own; a folder that the Administrators group owns,
  such as one created from an elevated prompt, counts as yours only while Midnight
  Explorer runs as administrator. Linux removes group and other write permissions. Folders above the installation are never changed; the notice names one
  that other accounts can still rename or replace.
- **Move to my profile…** copies the complete installation to
  `%LOCALAPPDATA%\Programs\Midnight Explorer` (Linux:
  `$XDG_DATA_HOME/midnight-explorer/app`, by default `~/.local/share/...`), verifies
  every file by size and SHA-256, asks before replacing an earlier copy and, when the
  copy is private, offers **Restart from the copy**. The original folder stays; **Open
  the original folder** shows it in the active panel so you can delete it.
- **Dismiss** hides the notice for this installation folder for good (it is
  remembered in `dismissed-notices.json` beside `preferences.json`).

On Windows, video thumbnails and playback need one more permission that a ZIP cannot
carry: the sandbox in which the video helpers run must be allowed to read their FFmpeg
libraries and the playback helpers. Midnight Explorer adds that permission itself, to
those files only, when no other account can change the installation; in a shared folder
it changes nothing, and the thumbnail notice or the viewer then says "could not load its
libraries (access denied)" and how to fix it. **Secure this folder** or **Move to my
profile…** fixes it; the next preview or video works without a restart (from the copy,
after the restart). Release 0.5.1 did not add the permission, so its ZIP installations
showed that message for every video
([SECURITY.md](../SECURITY.md#the-workers-grant-on-installed-files)).

Moving the folder yourself with Windows Explorer on the same drive keeps its old
permissions; copy it or use the buttons instead. **Retry with authorization** needs the
shipped helper in a folder that no other account can change, and a build without the
helper's digest needs a folder that only administrators can change, such as one under
`C:\Program Files` ([directory authorization helper](../SECURITY.md#directory-authorization-helper)).

On Windows, `build.bat` therefore deploys each build to a new private installation
under your user profile and registers it, so that `_build\release\midnight-explorer.exe` can use
protected plugins even when the checkout is on a shared or writable drive
([Windows x64](#windows-x64) has the commands). Run `midnight-explorer.exe` from the printed
installation path or the matching `_build` path. Deployment copies the executable and
its plugin packages, protects the new installation's permissions, and refuses unsafe
parents or an existing destination. It never changes the checkout's permissions or
launches the app. Compiler and intermediate files remain in `_build`.
Registrations live in `%USERPROFILE%\.midnight-explorer\plugin-runtimes`. Each is
named by the deployed host's SHA-256, which deployment checked against the build
output. By default, a protected launcher pointer for the build output's `midnight-explorer.exe` path
selects the registration while that executable keeps the size and modification time
recorded at deployment; startup then hashes no executable. With
`MIDNIGHT_VERIFY_RUNTIME_SHA256=1`, startup instead hashes the running host, selects
the registration named by that SHA-256 and requires the registered executable to have
the same hash. Protected portable installations still discover their adjacent
plugins directly, and so do shared ones without a registration.

Options › Editors configures F4. Ordered editor rules match the file name with
wildcard masks or a regular expression; F4 uses the first enabled match, and the
fallback handles other files. Each rule and the fallback use the system default
editor or an absolute executable with literal arguments, one per row, in which
`{file}` must occupy a complete argument; a rule can also set a working folder (by
default the editor's folder). Paths are never expanded through a shell. The platform
default and launch errors are shown explicitly. Drag a rule or argument by its
six-dot grip to preview a new order. Selecting a row shows its arrows and
Duplicate button. Use the red **×** to remove it. A duplicate appears directly
below its source, and the fallback stays at the bottom of the rule list.

The [documentation map](README.md) distinguishes current contracts,
accepted future work and historical verification records.
