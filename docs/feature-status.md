# Feature status

This page says what Midnight Explorer 0.8.7 implements in the current source, per
feature area and platform, which document describes each area, and where it is
verified. Planned work and known limits are rows of the
[implementation backlog](implementation-backlog.md), named here by their IDs. The
[current checkpoint](active-work.md) names the commits that the latest recorded runs
used.

How to read it:

- **Platforms.** Windows x64 and Linux x86-64 are implemented. The recorded runs used
  Windows 11 and Ubuntu 24.04 under WSL 2; other systems and desktops are listed in
  [system requirements](system-requirements.md) and PLAT-02. macOS is not implemented
  (PLAT-01): the application does not build there, and only the independent native
  filesystem plugin has macOS source.
- **Verified** names the acceptance scenarios that exercise an area through the real
  application (see the [acceptance suite](developer/acceptance.md)). Their per-check
  statuses, with run ids, platform and scale, are kept in the acceptance records linked
  in each section. Dated records under `docs/verification/` are named where they hold
  the evidence. A test, scenario or CI job that exists is not evidence that it passed;
  only a recorded run is.
- Release packages include this file. Its links point into the source repository.
- Project terms, such as [Hot Paths](glossary.md#hot-paths), [worker](glossary.md#worker)
  and [MSI installation](glossary.md#msi-installation), are defined in the
  [glossary](glossary.md).

## Platforms, builds and packages

- **Windows and Linux:** `build.bat` and `build.sh` build the application together with
  every plugin package; release packages contain every viewer, filesystem and
  thumbnailer package.
- **No Visual C++ runtime on Windows (0.6.4):** the application and every plugin link
  the C runtime statically, so a computer without the Visual C++ Redistributable runs
  them; 0.6.3 did not start there (`VCRUNTIME140.dll` missing). Release packaging
  refuses a file that imports a Visual C++ runtime DLL
  ([Release file checks](release-build.md#release-file-checks)). In a local release
  build none of the 27 executables and libraries of the Windows ZIP imports one (nor the
  Universal CRT), the filesystem smoke test passes, and the native viewer plugins load
  and render in the viewer engine's tests; a start on a clean Windows installation
  without the redistributable has not been tried yet.
- **Lowercase Markdown names in the downloads (0.6.4):** every `.md` file of the ZIP,
  the MSI and the tar.gz has a lowercase name (`readme.md`, `third-party.md`,
  `license-apache.md`), which packaging checks; measured on local release packages
  (198 in the Windows ZIP, 197 in the Linux tar.gz).
- **Linux packages (0.7.0, first release with them):** `scripts/package-linux.py` makes a
  `.deb`, an `.rpm` and an AppImage from the release tar.gz
  ([Linux packages](release-build.md#linux-packages-deb-rpm-appimage),
  [user guide](user-guide.md#linux-packages)); the `.deb` and `.rpm` install into
  `/opt/midnight-explorer` owned by root, with the menu entry, the command and their
  runtime dependencies; the AppImage omits the authorization helper. The
  [0.8.3 release checks](verification/2026-12-12-release-0.8.3.md#builds-and-packages)
  installed, started and removed the packages in containers.
- **Windows installer:** from 0.6.1 an MSI made from the release ZIP's files, with a
  Start menu shortcut and an Add/Remove Programs entry; a newer MSI replaces an older
  one. 0.6.1 installs per user only; 0.6.2's MSI, the first that asks, stops with
  Windows Installer error 2228 (no `Signature` table; fixed in 0.6.3). From 0.6.3 the
  installer asks: **Just for me** (the
  default, no administrator rights, `%LOCALAPPDATA%\Programs\Midnight Explorer (MSI)`)
  or **For all users** (UAC, `C:\Program Files\Midnight Explorer (MSI)`). MSI
  installations of 0.6.1 update through a newer MSI run by hand; those of 0.6.3 and later
  also from the update dialog ([Updates](#updates)). CI's release job builds a
  representative MSI and runs [ICE](glossary.md#ice) validation. The
  [installer tests](release-build.md#msi-installation-test) install, upgrade, repair
  and remove it in both scopes on disposable runners. From 0.6.4 the installer refuses
  a second scope while the other has a copy. The dialog disables **Install**, and a
  silent installation fails with the reason. Older versions could leave files behind
  when removing one of two copies
  ([Troubleshooting](troubleshooting.md#windows-removing-one-of-two-msi-installations-leaves-its-files)).
  The [0.8.2 record](verification/2026-12-11-release-0.8.2.md#builds-and-packages)
  covers both scopes and the installer dialogs.
- **Linux specifics:** native Wayland drag and drop with other applications is on by
  default on GNOME and opt-in elsewhere (`MIDNIGHT_WAYLAND_DND=1`, PLAT-03). On
  Ubuntu 23.10 and later the HTML viewer needs an AppArmor profile, which it offers to
  install; Chromium never runs without its sandbox. Under native Wayland (0.7.0) a
  viewer or comparison window is the main window's child through xdg-foreign while the
  compositor places it, so GNOME opens it exactly over the main window; measured in a
  headless GNOME Shell 50.1 and confirmed by the owner on Ubuntu's GNOME Wayland desktop
  (30 November 2026); not on KWin
  ([window geometry record](verification/window-geometry.md)).
- **File systems:** every feature works on NTFS, ReFS, ext4, XFS, Btrfs and tmpfs (on
  ReFS, replacing an existing file in Copy, Move and Rename since 0.8.6, with the
  platform's, engine's and native plugin's tests run on a real ReFS volume:
  [ReFS record](verification/2026-12-14-refs-replacement.md)), and
  (0.7.0) on F2FS mounted without `nobarrier`, `fsync_mode=nobarrier` or
  `checkpoint=disable`, from which Move takes sources and within which it renames
  (verified on a real volume in the [F2FS record](verification/2026-11-30-f2fs-move.md);
  the refused mount options by a unit test only); on
  FAT32, exFAT, CD/DVD, network shares, WebDAV, NFS, CIFS and FUSE mounts the limits are
  listed in [File systems](user-guide.md#file-systems). On Windows, files without a
  128-bit file ID are identified by their 64-bit file index, so in 0.6.4 viewers,
  thumbnails, comparisons and archives read them (before, every read on FAT32 failed),
  Copy reads from FAT32, exFAT, CD and DVD drives, and Find and folder sizes enter every
  folder of shares that report no file IDs ([file systems](developer/content-reads.md#file-systems)).
  On Linux, Rename, Delete and Trash on NFS and sshfs are refused with the reason. Only the
  FAT32 answer of `FileIdInfo` was measured on a real drive; the other volumes are covered
  by tests that inject their answers, and the opt-in real-volume tests (PLAT-02) have not
  run yet.
- **Open:** macOS (PLAT-01); native and manual qualification on other distributions,
  desktops, physical GPUs and live removable or network mounts (PLAT-02); automated plugin tests for
  the HTML viewer and the bundled FFmpeg video helper in `build-and-test` (CI-01),
  native tests in the release profile (REL-02), signed Windows binaries and MSI
  (REL-03), the ICE findings and manual installer checks (REL-05).
- **Documents:** [user guide](user-guide.md#build-and-run) (Build and run),
  [system requirements](system-requirements.md), [release build](release-build.md),
  [test execution](developer/test-execution.md).
- **Verified:** the [0.8.3 release record](verification/2026-12-12-release-0.8.3.md)
  reports that all 40 hosted `build-and-test` jobs passed at `2f864621`. Its
  [acceptance results](verification/2026-12-12-release-0.8.3.md#acceptance)
  include failures and the scope of the reruns. 0.8.4 was built and tested on the
  owner's machine while GitHub Actions did not run; the
  [0.8.4 release record](verification/2026-12-13-release-0.8.4.md) lists its package
  checks and the whole acceptance suite on both platforms, which passed on its packages;
  0.8.5 and 0.8.6 the same way
  ([0.8.5 release record](verification/2026-12-14-release-0.8.5.md),
  [0.8.6 release record](verification/2026-12-17-release-0.8.6.md)).
  CI times are in the [CI time record](verification/2026-11-21-ci-time.md) and the
  [CI split record](verification/2026-12-04-ci-split.md) (the `check` shards and the
  `msi-install` job; first run 47372452126 at `a0a02f76`, 29:35 from first to last job).
  Acceptance runs on Windows are listed in the
  [Windows acceptance record](developer/acceptance/windows.md); the area records linked
  in each section list the runs on both systems.

## Updates

- **Windows and Linux:** the toolbar's update button and About's Check for updates open
  the update dialog: check GitHub's releases (previews included by default), download in
  the background on Download and install, verify the minisign signature of
  `SHA256SUMS` with the built-in release key, the archive's SHA-256 and the staged
  `BUILD-INFO.json`, and install on Restart now, restoring the previous version when the
  new one does not confirm its start. **Check for updates at startup** and
  **Include preview releases** in Options › General › Updates default to on
  (settings schema 40). A successful check delays the next automatic check by 20
  hours. The updater connects anonymously. A restricted release can return
  [HTTP 404](troubleshooting.md#the-update-check-fails), as the
  [0.8.3 record](verification/2026-12-12-release-0.8.3.md#not-verified) describes.
- **MSI installations (from 0.6.3):** a copy that
  Windows Installer records in its folder (per user or per machine) downloads the
  release's MSI, verifies it against the signed `SHA256SUMS`, and on Install now hands
  it to `msiexec` from a copy of the executable in the private update folder, which
  keeps the MSI pinned and checks it again, asks for UAC only for an all-users copy,
  reports cancellation, a busy Windows Installer (1618), a needed restart (3010) and
  failures, and starts the application again. Detection, the command line, the exit
  statuses and the hand-off order are tested with fakes; `msiexec` opening a pinned
  package was checked with an administrative extraction. The hosted installation
  tests drive Windows Installer directly. A complete update from the application's
  own dialog on an installed copy in each scope remains unverified.
- **Package installations and update state (0.7.0):** a copy from the `.deb`, `.rpm` or AppImage
  (`package-manager.json` beside the executable) is never updated in place: the dialog
  names the package manager or the new AppImage, and the copy takes no instance lock and
  creates no `.update` folder. A failed Check now no longer counts toward the startup
  check's backoff, and update state files are saved through a new file of their own, so
  two processes saving at once cannot corrupt them. Unit and integration tests
  cover these rules. The package installation checks do not exercise the updater.
- **Open:** extracted copies that only administrators can change are not updated in
  place; the release-build check of the test endpoint is not run by CI (REL-04); an
  end-to-end MSI update of an installed copy in both scopes (REL-05).
- **Documents:** [updates](developer/updates.md), [user guide](user-guide.md#updates),
  [security](../SECURITY.md#update-check), [release signing](release-build.md#signing-the-release).
- **Verified:** [update check record](verification/2026-11-23-update-check.md).

## Panels and navigation

- **Refresh everything (0.7.6; Windows, unit- and window-tested; Linux and acceptance
  not run):** the toolbar's Refresh, Ctrl+R, Ctrl+F9 and the menu's Refresh everything
  read both panels again, with their free space, and list the drives and the desktop's
  places again; the other panel keeps Find results and a folder it is still loading.
  The toolbar's Parent folder button, removed in 0.7.6, is back in 0.7.12, between
  Forward and Refresh (window-tested on Windows; acceptance not rerun).
- **Windows and Linux:** two panels with tabs; history (Alt+Left, Alt+Right and the
  toolbar menus); drives and mounted volumes, whose drive bars and dropdowns follow
  drives being added and removed (system notifications; a panel on a removed drive
  moves to the nearest folder that opens); a path bar with clickable segments and a
  path editor (Ctrl+G, or a click after the path), which opens with the whole path
  selected, keeps a pasted path exactly as copied and opens it with Enter or its Go
  button, where a file path opens its folder with the cursor on the file; parent
  navigation that keeps the cursor on the folder left; Brief, Detailed and Thumbnails views (Alt+2, Alt+3, Alt+5); locale-aware sorting, also by the Detailed view's optional columns (Attributes, Creation time, File type, Link target; implemented, verified by unit tests); quick
  search by typing; hidden files (Ctrl+H); Hot Paths, numbered Hot Path keys and saved
  tabs; folder sizes (an unreadable entry or folder is skipped and the total shown
  as partial, never stopping the calculation; sorting by size orders folders by
  their finished totals and re-sorts as totals arrive); native change watches with a 15-second check; free space that
  follows jobs, watched changes of the panels' folders, focus and (on internal disks)
  a 5-second read; startup folders
  from the command line; size-warning and error notices with details; **Retry with
  authorization** for a denied folder (UAC, polkit), offered only when the checks that the
  retry runs pass, otherwise the message says why (a missing or altered helper, a folder
  other accounts can change, no trusted `pkexec`); one consent lists the folder and,
  without another prompt while the panel stays inside it (up to 30 minutes, 5 minutes
  after the last use), its subfolders and Refresh, refusing links and mount points
  that lead elsewhere; the subfolder marks of its rows are checked through it, and the
  viewers and thumbnails read its files through it (on Windows from 0.7.1; the helper
  hands the host a read-only descriptor or handle; plugins get content only; not through a
  folder that is itself a link, and not for a file the user's account could have planted;
  their thumbnails stay out of the disk cache; a content read with actual polkit or UAC
  consent is not yet verified, ELEV-01); the listing stays shown, unwatched, and
  other file actions inside stay denied; after the authorization ends, Refresh offers the retry again (tree disclosure
  and folder sizes are not covered; actual UAC/polkit consent of a session is verified
  manually only); on Linux a denied Rename or permanent Delete asks for root permission
  (polkit) and makes the change as root, one prompt per folder and job while that
  authorization lasts (asked again after it expired; never for the rest of a Delete
  target inside which the user skipped an item), never for the
  Trash ([changes with root permission](../SECURITY.md#changes-with-root-permission);
  tested as an ordinary user, with a stand-in for the prompt; actual polkit consent not
  yet verified). Release packaging
  [checks the matching helper's digest](release-build.md#authorization-helper-digest).
  A per-user installation can use the helper if the folder passes the ownership and
  write-access checks. The AppImage omits it.
- **Open:** the startup tab restore replaces a panel that already shows the saved
  folder (TABS-01); actions with nothing selected and the cursor on no entry do nothing
  silently (NOTICE-03); watch gaps after failed archive or network navigation
  (WATCH-01); Ctrl+letter shortcuts on layouts without Latin letters (INPUT-01).
- **Documents:** [keyboard shortcuts](keyboard-shortcuts.md),
  [user guide](user-guide.md#controls) (Controls),
  [parent navigation](developer/parent-navigation.md),
  [path paste](developer/path-paste.md), [pixel scrolling](developer/scrolling.md),
  [panel diagnostics](developer/panel-diagnostics.md),
  [settings files](settings-files.md),
  [drive changes](drive-information.md#when-drives-come-and-go).
- **Verified:** `startup`, `startup_paths`, `navigation`, `files_navigation`,
  `panels_paths`, `panels_root_keys`, `panels_tabs`, `files_tabs`, `panels_view_sort`,
  `files_sorting`, `panels_scrolling`, `panels_hot_digits`, `files_hot_paths`,
  `panels_notices`, `panels_busy_ops`, `files_busy_folder`, `folder_sizes`,
  `tools_folder_sizes`; statuses in the [panels record](developer/acceptance/panels.md);
  drive changes in the [drive events record](verification/2026-11-26-drive-events.md)
  (`subst` on Windows; a real USB insertion and the Linux mount watch in a running
  window are not yet verified).

## Selection, search and filters

- **Windows and Linux:** Insert, Space, Shift and Ctrl selection (a Shift range starts at
  the cursor once the cursor has moved away from the last clicked row); rectangle selection
  in every view, in archives and in trees; bulk selection keys whose plain key includes
  folders and whose Shift variant acts on files only (Ctrl+A / Ctrl+Shift+A select,
  Ctrl+D / Ctrl+Shift+D deselect, Ctrl+I / Ctrl+Shift+I invert; since 27 November 2026,
  before which Ctrl+A and Ctrl+I acted on files only); selection by mask (Ctrl+=, Ctrl+−
  and the keypad + − *); the panel filter (Ctrl+F12 and the toolbar funnel) with masks, regular
  expressions and metadata expressions, recent filters and an active-filter indicator;
  totals of the selected sizes in the status bar.
- **Documents:** [panel selection](developer/selection.md),
  [metadata filters](developer/metadata-filters.md),
  [keyboard shortcuts](keyboard-shortcuts.md).
- **Verified:** `files_selection`, `panels_selection_more`, `panels_search_filter`,
  `files_filter_search`; statuses in the [panels record](developer/acceptance/panels.md).
  The 27 November key change is covered by the unit and window tests of the shortcut
  map, the key routing, F10 and Options › Keyboard; the acceptance scenarios with the
  new keys have not run yet.

## Inline folder trees

- **Windows and Linux:** folders expand inline in the panel listing; Ctrl+click expands
  a whole branch, at most 64 levels deep, and says where and why it stopped. Prefix
  search, filters and sorting apply to the loaded rows. F3, F4, F5, F6, F8, F2,
  Attributes, the clipboard and Custom Commands act on native tree rows, and native
  watches keep expanded branches.
- **Open:** branches do not expand archive files, archive panels have no watches,
  archive rows cannot go to the clipboard or to Custom Commands, and one tree holds at
  most 10,000 rows (TREE-01); a busy capture pool is reported as unavailable instead of
  retried (TREE-02); each changed branch costs one round trip (TREE-PERF-01).
- **Documents:** [tree panel contract](developer/tree-panel.md),
  [inline trees](developer/inline-trees.md).
- **Verified:** `files_tree_ops`, `tree_expand_all`, `panels_tree_keys`; statuses in the
  [panels record](developer/acceptance/panels.md) (Inline folder branches).

## Copy and Move

- **Windows and Linux:** F5 and F6, Ctrl+C, Ctrl+X and Ctrl+V, and drag and drop share
  one verified background queue. Each copied file is read back and compared by SHA-256
  by default; a sampled check can be chosen instead. Name conflicts offer Skip, a new
  name, folder Merge and Replace; while one question waits, the job goes on with the
  items that need no answer, and later conflicts wait behind it (engine tests,
  `copy_conflict_queue_tests.rs`). [Keeping replaced files for recovery](disk-operations.md#keep-replaced-files-for-recovery)
  is off by default. One
  Links choice, defaulted from the destination, copies the files that links point to or
  keeps links as links; on Windows a junction is recreated without privilege, while a
  symbolic link needs Developer Mode or administrator rights. A Move on one volume
  renames without reading contents; across volumes it goes wherever Copy goes and each
  file is copied and verified as Copy does before its source is removed. Copy and Move
  take up to 1,000,000 selected items: a large selection starts copying its first item at once, totals the rest while it copies and opens each
  item only when it reaches it. I/O errors pause for Retry, Skip, Skip all or Cancel.
  The dialog proposes the other panel's folder with `*.*` and reads the destination as
  Open Salamander does: it may name one file's or folder's copy (`D:\out\report-2.txt`,
  or a name alone such as `report-old.txt`, resolved in the items' own folder, which
  copies the item beside itself or renames it; for several items it asks first), name
  every item through a mask with Salamander's rules (`*.bak`, beside the items when
  typed alone, or `D:\out\*.bak`), end with a separator for a new folder, and a
  destination folder that does not exist is created, with its missing parents, once the
  user chooses Copy or Move again after the dialog asks.
  "Preserve times and attributes" (on unless Options turns it off) gives copied files and
  folders their sources' times (Windows: created, modified, accessed; Linux: modified,
  accessed) and attributes (Windows: Read-only, Hidden, System, Archive, Not content
  indexed; Linux: permission bits without set-ID bits), folders after their contents
  and Read-only last; archive members keep recorded modified times and supported permissions or attributes; any number of
  items; what a destination cannot store is a warning of the job. 0.8.3: "Copy extended
  attributes and permissions" (off in every dialog) also copies NTFS extended attributes,
  owner, group and the item's own DACL (Windows) or extended attributes, POSIX ACLs,
  owner and group (Linux), to folders when they are created; "Ignore alternate data
  streams" (Windows, off) leaves streams behind. A file whose streams or extended
  attributes a copy cannot keep is asked about first (without them, all without them,
  Skip, Skip all, Cancel); a download's origin mark is left behind unasked.
- **Windows specifics:** Copy writes to FAT32 and exFAT drives and reads from them, from
  CD and DVD drives and from SMB shares without file IDs; a Move from or within such a
  drive or share needs file IDs.
- **Linux specifics:** Copy and cross-volume Move write only to filesystems with
  `O_TMPFILE` (ext4, XFS, Btrfs, F2FS, tmpfs); FAT, exFAT, NTFS, NFS, SMB, sshfs and GVfs
  destinations are refused. A Move takes its sources only from ext, XFS, Btrfs, tmpfs and
  (0.7.0) F2FS with durable flushes.
- **Open:** Linux creation times, a kept link's own times and hard links are not
  preserved; Paste and immediate drops copy content and streams only, without times,
  extended attributes or permissions (COPY-03). A Windows file's named streams (0.8.3: a
  download's `Zone.Identifier`) are copied and read back where the destination stores
  them, up to 64 streams and 16 MiB; a Move from another drive removes a source only
  after its copy carried its streams and extended attributes or the user accepted
  leaving them behind (other Windows sources, from a USB drive or a share included, are
  removed after their verified copy), and on Linux removes only sources
  the user owns on a local filesystem; providers have no Move (MOVE-01); an archive
  copy-out of a large selection admits its members one by one: about 20 s before the
  first of 100,001 archive members is written (COPY-06); a job runs one native step at a
  time (IO-01); one namespace turn serves all jobs (IO-02); the shared disk-I/O gate can
  stall behind one hung call (IO-03); Linux syncs the folder after each copied file
  (PERF-05), and a Move from another drive also syncs the source folder after each file
  (MOVE-FSYNC-01).
- **Documents:** [transfers](developer/transfers.md),
  [transfer options](developer/transfer-options.md),
  [disk operations](disk-operations.md),
  [security requirements](../SECURITY.md#verified-clipboard-copying-and-the-copy-contract).
- **Verified:** `copy`, `move`, `copy_move_delete`, `files_copy_kinds`,
  `files_move_kinds`, `files_copy_options`, `files_conflicts`, `files_links`,
  `files_links_volumes`, `files_transfer_errors`, `files_archive_transfers`,
  `files_clipboard_drag`, `journeys_links_readonly`, `journeys_filtered_conflicts`,
  `journeys_concurrent_jobs`; statuses in the
  [transfers record](developer/acceptance/transfers.md) and the
  [journeys record](developer/acceptance/journeys.md).

## Delete, Trash, create, rename and properties

- **Windows and Linux:** Delete and F8 move the selection to the system Trash (the
  Recycle Bin on Windows); with Shift they delete permanently. The confirmation asks its
  question first and lists the details below it, with a long folder path shortened as
  in the path bar. Each entry that cannot
  be removed asks Retry, Skip, Skip all errors or Cancel. Where no Trash takes the
  selection (a Windows drive whose Recycle Bin is turned off, a network or removable
  drive; on Linux another filesystem than the home Trash's), F8 opens the permanent
  delete's confirmation at once and says why; an item the Trash still refuses during the
  job is kept and asks like any other failure. F7 creates
  folders, including missing parent folders; Shift+F4 creates an empty file and asks
  before it replaces one. F2 renames, with the shared overwrite flow. Attributes, Times and
  Case edit the selected entries, also recursively. All three tabs share a
  review checkbox that starts checked and remembers the user's choice. Alt+Enter opens Properties
  (the Shell dialog on Windows, one for all selected items; a summary on Linux).
- **Open:** on Windows, Trash or Rename of a folder that this application itself holds
  open is refused (TRASH-01); a Linux Properties rename that leaves its staging folder
  counts the item as failed (META-04); Linux Rename and permanent Delete on live vfat,
  exFAT, ntfs3 and CIFS mounts are not verified (PLAT-02); on NFS, sshfs and ntfs-3g
  mounts, which cannot rename without replacing (`RENAME_NOREPLACE`), Linux Rename,
  Delete and Trash are refused with that reason (FS-01).
- **Documents:** [user guide](user-guide.md#controls) (Controls),
  [operation progress](developer/operation-progress.md),
  [security requirements](../SECURITY.md#directory-comparison-filters-and-metadata-editing).
- **Verified:** `delete`, `trash`, `files_delete`, `files_trash`, `mkdir`, `newfile`,
  `files_create`, `rename`, `files_rename`, `create_rename`, `attributes`, `case`,
  `files_attributes`, `panels_times`, `properties`; statuses in the
  [transfers record](developer/acceptance/transfers.md) and the
  [panels record](developer/acceptance/panels.md).

## Operation progress and Jobs

- **Windows and Linux:** each Copy, Move and Delete job has its own modeless progress
  window with totals after discovery, a speed chart, a time estimate, Pause and Resume,
  and a cancel question that pauses the job while it is open. Jobs lists the session's
  jobs until they are cleared, opens their windows and answers their waiting questions.
- **Open:** measured-only refresh costs of large job and row lists (UI-PERF-01).
- **Documents:** [operation progress](developer/operation-progress.md).
- **Verified:** `jobs`, `files_transfer_jobs`, `tools_jobs_copy`, `tools_notices_jobs`,
  `journeys_concurrent_jobs`, `ui_polish_jobs`; statuses in the
  [transfers record](developer/acceptance/transfers.md), the
  [tools record](developer/acceptance/tools.md) and the
  [UI polish record](developer/acceptance/ui-polish.md).

## Drag and drop and the clipboard

- **Windows and Linux:** right-drag within the window to choose Copy, Move or
  Options. **Ask before copying or moving** under **Options › General › Drag and drop**
  controls when to confirm a drop. Confirmed drops use the
  dialog's verification and metadata settings.

- **Windows and Linux:** files dragged onto folders in either panel move on a proven
  same volume and are copied otherwise (Ctrl forces Copy, Shift forces Move); drops from other
  applications are copied. A drag leaving the window goes to the other application at
  once; released within 0.4 s of the press it is cancelled there too. Windows uses OLE
  with a Shell data object and the Shell drag image, and takes drops from .NET programs;
  Linux uses XDND on X11 and XWayland and the window's own data device on native
  Wayland. External drags on Linux offer Copy only. The X11 file clipboard is
  separate. Internal drops and clipboard copies preserve native symbolic
  links. On Linux they also recreate named pipes without reading them. Archive items can be
  extracted onto the outermost archive's own `..` row or a native panel's `..`.
  Network rows cannot start a drag.
- **Open:** native Wayland tests beyond
  [headless GNOME](verification/file-drag-drop.md#2026-12-17-gnome-wayland)
  are pending (PLAT-03). Drops from other applications land in a panel's current
  folder, never in a folder row.
- **Documents:** [keyboard shortcuts](keyboard-shortcuts.md),
  [security requirements](../SECURITY.md#file-drag-and-drop).
- **Verified:** `files_clipboard_drag`, `journeys_pointer_only`; statuses in the
  [transfers record](developer/acceptance/transfers.md) (Clipboard and drag and drop);
  drags to and from other Windows applications by real mouse in the
  [drag and drop record](verification/file-drag-drop.md#2026-11-23-dragging-to-and-from-other-applications).

## Find

- **Windows and Linux:** Ctrl+F or Alt+F7 open a modeless Find window, up to four at
  once. It finds names by masks, regular expressions or metadata expressions, text
  (literal, or a regular expression within each line), files modified within a period
  and identical files, in several search folders and inside archives through the
  installed archive plugins. A search keeps at most 100,000 results. Results sort by
  column and offer Go to file, View, Edit, Open and Feed to panel. The latter
  opens native results in a temporary virtual folder with Detailed, Brief and
  Thumbnails views, sorting, filtering and operations on the original paths.
  Back from an opened result returns to the list. Back from the list restores
  the original folder. Only real locations are saved between sessions.
  F8 and Delete
  ask to move native results to the Trash. Shift+F8 and Shift+Delete ask for
  permanent deletion. The viewer steps through the files in
  the order shown when it opened. A mask typed as
  plain text finds the names that contain it. The Find Log window lists what failed
  and the limits reached while the search runs, with Focus and Copy.
- **Open:** Find cannot start in a panel that shows an archive, and an archive inside
  an archive is matched by name but not searched (FIND-01).
- **Documents:** [Find contract](developer/find.md).
- **Verified:** `find`, `find_by_mask`, `find_query_syntax`, `find_roots_windows`,
  `find_result_actions`, `find_feed_panel`, `find_budgets`, `find_layout`,
  `find_archives`, `find_viewers`, `tools_find_criteria`, `tools_find_folders_help`,
  `tools_find_results`, `journeys_find_to_checksums`; statuses in the
  [Find record](developer/acceptance/find.md).

## Viewers

- **Windows and Linux:** F3 opens the installed viewer for the file's type: images
  (PNG, JPEG, GIF, WebP, BMP, ICO, TIFF, SVG, AVIF), PDF with page layouts, Markdown
  (every CommonMark and GitHub Flavored Markdown construct, with footnotes and alerts:
  [supported Markdown](../plugins/midnight-viewer-markdown/README.md#supported-markdown);
  GitHub, Compact and Comfortable layouts with a **Full width** switch, saved in
  settings schema 48; a jump far into a long document or list shows Markdown, not its
  source; HTML blocks render as inert text, links and structure; a table a little wider
  than the window breaks its longest words to fit, and the page before a large table
  is joined to it, so the first screen is filled and scrolling crosses it without a
  jump: [record](verification/2026-12-09-markdown-wide-table.md)),
  source code with syntax highlighting, HTML in embedded Chromium as a small browser
  (Back, Forward, Reload, the page's title and cursor; offline with its JavaScript
  running and contained without network, local stylesheets, fonts and images also of
  saved pages and of generated documentation's parent folders; Online on request), the
  Office preview of DOCX, XLSX, PPTX, ODT, ODS and ODP
  contents (shown through the HTML viewer), video playback (starting as the video opens,
  with volume and mute, M, and its size, frame rate and bitrate on the status line; a
  click on the picture pauses and plays it once no double click can follow, 0.7.12,
  tested on Slint's software platform only, not yet on a real screen),
  and the basic text and hex viewer. Alt+F3 forces text. Viewers search (Ctrl+F), wrap, select and copy text (Ctrl+A
  selects the whole file in text, source and Markdown views, and Ctrl+C copies up to
  64 MiB of its text, read in the background with progress; the hex view selects the
  rows shown), zoom images and PDFs, and step through the panel's files with Space and
  Backspace, or with the **Previous file** and **Next file** buttons at the start of
  every viewer's footer (`file_buttons.rs`), which are disabled while the order holds no
  other file and whose tips name the keys, as do the buttons of Salamander's image
  viewer toolbar. Insert selects or unselects the viewed file in the panel or Find window
  it was opened from (`viewer.select-file`; disk panels, inline trees and search
  results fed to a panel, not archive members), and the status line's **Select** button,
  the same in every viewer, shows **Selected** while it is and toggles it; the viewer
  stays on the file, as in Salamander's image viewer.
  Ctrl+Space and Ctrl+Backspace (`viewer.next-selected`, `viewer.previous-selected`)
  open the next and previous selected file, wrapping; Ctrl+Space stays reserved for
  the input method everywhere else. In an HTML page only the status line's button
  works, since the page keeps these keys.
  Unit-tested on Slint's software platform; not yet seen on a real screen.
  Viewer choices persist. Options › Plugins assigns file types to viewers.
  Any number of viewer windows may be open at once (no count refuses one).
- **Full screen:** every viewer view (image, PDF, video, text, source, Markdown, hex,
  HTML) fills the screen with the button at the end of the footer or of the video's
  controls, or Alt+Enter (`viewer.fullscreen`), or a double click on an image, a PDF
  page or a video, keeps it across views and files, and leaves it the same way or with
  Escape, which never closes a viewer in full screen. A video's controls and status line
  lie over the picture there and hide, with the mouse pointer, 2 s after the mouse last
  moved, never while the pointer is over them (0.7.12; software-platform tests only).
  Escape also stops a whole-file copy before it leaves full screen or closes. Tested on
  Slint's software platform and in the shortcut map only; not yet seen on a real screen
  on any platform (VIEW-13).
- **Find (0.7.6; Windows, unit- and window-tested; Linux and acceptance not
  run):** the text viewer (text, hex, source, Markdown, HTML), the text comparison and
  a Run directly command's output window share one Find bar, one row in every window
  size: the field, Aa, Whole words, Previous, Next and a × that closes it; Escape closes
  it first, whatever has the keyboard. The **Find** button moved to the row above the
  text: from the viewer's footer and from the output window's action row. The output
  window's Find gained Aa (it ignored case only) and Whole words. Changing Aa or Whole
  words searches again everywhere; every Find shares one word check
  (`midnight_core::word_character`).
- **Links:** Markdown and HTML documents follow a link when it is clicked: a fragment
  scrolls to its heading, a file that a viewer shows opens in the same window, a folder
  or any other file is shown in the active panel, and web and mail links open with the
  system's default handler; other schemes are refused. Alt+Shift+Left and
  Alt+Shift+Right, or the mouse's Back and Forward buttons, go back and forth through
  the documents opened from links; in HTML also the Back and Forward buttons and
  Alt+Left/Right while there is a page in that direction.
- **Clipboard image, viewer Paste and Save as (0.7.12):** View image from clipboard
  (Ctrl+Shift+B, Tools) opens the clipboard's image in the image viewer with no panel
  behind it: PNG, then CF_DIBV5/CF_DIB checked into a BMP on Windows, `image/png` under
  X11 and Wayland, refused beyond the image viewer's limits. Ctrl+V in a viewer opens it
  in that viewer's place. Ctrl+S saves a copy of the viewed file and requires
  confirmation to replace an existing destination.
- **Image Save as (0.8.0)** supports [twelve output formats](user-guide.md#internal-viewers).
  The destination extension selects the format for images decoded at full size.
  A matching format keeps the original bytes.
- **Verified (2026-12-09):** Windows unit and window tests of the engine (BMP/PNG checks,
  clipboard worker, staged save with consent), Windows clipboard formats and Save dialog
  options, viewer worker and window (Ctrl+V/Ctrl+S requests, the question, Escape),
  presenter flows and the main menu; workspace clippy; on the real Windows clipboard, a
  published CF_DIB bitmap is read back as an image (the manual
  `a_published_bitmap_is_read_as_an_image`). Linux (WSL, Xvfb): the X11 PNG read and the
  portal Save options in `midnight-platform-linux`, with its clippy.
- **Open:** not yet tried by hand on a real screen; the Wayland read and the Linux
  build of the viewer and UI crates were not run.
- **Image viewer Copy (0.7.13):** Ctrl+C, or the Copy button beside the zoom controls,
  puts the shown image on the clipboard at its original size: the restricted image
  worker renders it at scale 1 in bounded viewports, the clipboard worker encodes a PNG,
  and Windows also gets a 32-bit CF_DIBV5 bitmap; X11/XWayland serves `image/png`.
  Native Wayland without XWayland refuses with a message. A PDF page is not copied.
- **Verified (2026-12-09):** Windows unit tests of the viewer worker (the copy waits for
  the render in progress, renders stay within 4,096 pixels a side and 4 Mi pixels, a
  refusal keeps the image, a PDF page is refused), the PNG encoding (lossless, with
  alpha), the CF_DIBV5 layout, the presenter's reply to the viewer, and the footer
  buttons' layout at 175 % and 225 %. Under WSL Ubuntu with Xvfb, the X11 owner serves
  a copied image as `image/png` through incremental transfers, and the Linux platform
  unit tests pass.
- **Open:** not yet tried by hand on a real clipboard or screen.
- **Video decoding:** a bundled FFmpeg profile decodes VP8, VP9, Theora, FFV1 and raw
  video; other codecs use Media Foundation on Windows and the distribution's FFmpeg or
  GStreamer on Linux.
- **Open:** documented bounds such as loaded-page copy, the first frame of animated
  images and Markdown checkpoint limits (VIEW-01); in a document opened from an
  archive, links to files above its folder, to folders and to members that no viewer
  shows only say so on the status line (VIEW-07); a stored PDF zoom is not restored
  (each PDF opens in Fit), and no check restarts the application to compare viewer
  choices (VIEW-03); on Windows the HTML provider wakes about 64 times per second while
  a document is open (VIEW-04); some readers still treat a change of the change time
  alone as a change (VIEW-05); image decode notes and failure kinds need the next image
  viewer API version (VIEW-06); each HTML document starts its own browser, about 0.9 s
  (VIEW-08); on a loaded machine HTML touchpad momentum can end early, and a wheel glide
  after a stall of over 600 ms (VIEW-09); the HTML
  JavaScript choice lasts for one viewer window, with no Options setting yet, and an
  offline page's scripts cannot use local storage, cookies, workers or `fetch` of its
  own files (the sandbox that keeps them from reading files); text
  scrolling pacing is not measured on Linux or with a physical wheel, and rows longer
  than one layout show in pieces (VIEW-PERF-01, SCROLL-02); a video's volume lasts for
  one viewer window and is not saved, and no check has listened to its level (MEDIA-04);
  Windows video playback keeps its rate at 1080p60 and 2160p30 H.264 and AV1, also shrunk
  into a maximized window on a 4K display (2026-12-07), and decodes on the GPU
  through DXVA above 1080p at 30 frames a second, and HEVC, VP9 or AV1 at any size, when
  the machine can (else in software, which also opens smaller videos about twice as
  fast), yet costs 1.4–2.6 times VLC's
  processor time per frame with VLC decoding in software; GPU decoding ran only on an
  Intel adapter, and software playback fell behind when every processor was busy with
  other work (MEDIA-05); sound is refilled before pictures are asked for, half a second
  a request, and a thread of its own (at the highest priority of its class on Windows)
  refills the device's 200 ms from a second of queued sound, so it no longer breaks up
  when decoding is slow or the window's worker wakes late; the Windows Media Foundation
  helper registers its work queues with the Multimedia Class Scheduler Service, so its
  sound keeps up when other programs keep every processor busy (main after 0.7.9: none
  lost where 0.7.9's lost 0.2–2.3 s in 8 s); decoded sound no longer has a frame of
  silence or a skipped frame at the seams between rounded timestamps, which made it sound
  robotic ([record](verification/2026-12-07-high-dpi-large-windows.md#robotic-sound-rounded-timestamps));
  sound still breaks up when the decoder
  itself gets too little processor time; measured on Windows only, under simulated load,
  and not listened to ([record](verification/2026-12-04-video-sound.md),
  [busy computer](verification/2026-12-07-high-dpi-large-windows.md#sound-on-a-busy-computer),
  [Media Foundation](verification/2026-12-07-high-dpi-large-windows.md#sound-from-media-foundation-on-a-busy-computer));
  on Linux 2160p30 H.264 and AV1 keep about 30 frames a second also shrunk into a
  maximized window, decoded on several threads (main after 0.7.8, under WSL); 4K VP9,
  which the bundled FFmpeg decodes, now on several threads, plays at 30 frames a second
  at 1920 × 1080 on both platforms but at 16–21 shrunk into a maximized window and 20–30
  (Windows) or 29–30 (Linux, WSL) at 3840 × 2160, since that FFmpeg is built without
  assembly ([VP9 record](verification/2026-12-07-high-dpi-large-windows.md#vp9-on-several-threads)),
  and a video decoded slower than real time falls behind its
  sound ([record](verification/2026-12-07-high-dpi-large-windows.md#4k-video-on-several-threads)).
- **Documents:** [viewer presentation](developer/viewer-presentation.md),
  [viewer preferences](developer/viewer-preferences.md),
  [viewer scrolling](developer/viewer-scrolling.md),
  [viewer associations](viewer-associations.md),
  [HTML viewer](developer/WEB_VIEWER_API.md),
  [image and PDF viewers](developer/image-viewer-api.md),
  [full screen](developer/viewer-presentation.md#full-screen),
  [content reads](developer/content-reads.md),
  [video worker guide](../plugins/midnight-thumbnail-video/README.md).
- **Verified:** `viewers_files`, `viewers_controls`, `viewers_selection`,
  `viewers_scroll`, `viewers_presentation`, `viewers_office`, `viewers_video`,
  `viewers_combinations`, `find_viewers`, `ui_polish_viewers`; statuses in the
  [viewers record](developer/acceptance/viewers.md). Dated measurements:
  [PDF scrolling](verification/2026-11-21-pdf-scrolling.md),
  [prepared text window](verification/2026-11-21-prepared-text-window.md),
  [long rows](verification/2026-11-22-long-rows-row-groups.md),
  [source highlighting](verification/2026-11-22-source-highlighting.md),
  [Linux video decoders](verification/2026-11-21-linux-system-video-decoders.md).

## File and folder comparison

- **Windows and Linux:** Ctrl+Shift+C compares two files: text side by side, images,
  and a streamed hex comparison of any other pair. Options › Comparators chooses the
  comparator for each file type. Compare directories selects the differences as
  Open Salamander does (size, time with tolerance and daylight saving, attributes,
  contents, subfolders, ignore masks), with progress and Cancel in its dialog, the
  result below the active panel and per-row match badges on the compared rows and,
  with subfolders, in the panels' inline subfolders (0.5.1); the result line's ×,
  Escape outside filename search, Ctrl+Shift+F11 and Clear comparison marks remove them.
- **File Compare:** readable archive members can be compared in place with a
  native file or another archive member. Exact same-name matching works across
  panels. Pairs involving an archive member use built-in comparison.
- **Windows and Linux, after 0.6.0 (unit-tested; acceptance not yet rerun):** any number
  of comparator windows open at once, at most two preparing a comparison at a time
  (the others wait, shown as waiting); text comparison admits files up to 64 MiB (was
  32 MiB); the restricted image workers, which the image viewer shares, may use 1 GiB
  of memory (was 512 MiB) and read up to 1 GiB of source (was 256 MiB).
- **0.7.1 (unit-tested on Windows and Linux; `viewers_compare` passed 6 of 6 runs on
  Windows):** text, image and byte (Hex) comparisons continue when only a compared
  file's change time moves, after every byte range they already read is read again
  and found unchanged; before, image and byte comparisons reported such a file as
  changed ([record](verification/2026-12-01-compare-change-time.md)).
- **Windows and Linux, after 0.7.2 (unit- and window-tested; `tools_compare_dirs` passed on Windows, Linux not run):**
  Compare directories selects nothing and keeps the user's selection; a line below
  each panel gives that panel's differences and a **Select differences** button
  selects them; the dialog remembers its choices across sessions (settings schema
  46); "Both panels show the same folder" and other refusals show at the dialog's top;
  the running comparison's dialog is as tall as its progress
  ([record](verification/2026-12-02-compare-directories-fixes.md)).
- **Windows, after 0.7.3 (unit- and window-tested; Linux and acceptance not run):** the
  text comparison has a Size field (8 to 48); line endings show as ␍␊ (CRLF) and ␊ (LF),
  on every line with the ¶ button and otherwise only where a changed pair's endings
  differ (before, every CRLF line showed `[CRLF]`); the Find bar closes with its × or
  Escape; source files of the types the Source viewer colours are coloured as there,
  read through its plugin after the first frame, with **{ }** to turn the colours off
  (sides over 4 MiB stay plain; checked against the Source plugin of a 0.7.1 package);
  the font, size, ¶ and { } choices are remembered (settings schema 47).
  A change-time recovery runs in bounded steps outside the reader's I/O admission and
  lock; meanwhile the view waits and, after 250 ms, says why, and Escape closes the
  Find bar whatever has the keyboard
  ([review record](verification/2026-12-03-review-since-nov-30.md)).
- **Windows, 0.7.6 (unit- and window-tested; Linux and acceptance not run):** sideways
  scrolling ends with the widest line (before, 262,144 px past it), with a horizontal
  scroll bar below the text while a line is wider than the panes, in a row that text
  and byte views keep, so the bar never resizes the text; the panes are drawn
  at their exact size on whole pixels (before, resampled, so the text looked bold);
  Space and Backspace compare the panel's next and previous file with its same-name
  file in the other panel, for a comparison opened from a panel's focused file; an open
  Find bar and its query stay for the next pair.
- **After 0.7.8 (unit- and window-tested on Windows; Linux and acceptance not run):**
  Swipe and Onion skin of two pictures work in a maximized window on a 4K display at
  225 %; before, their whole-canvas frame exceeded one image-viewer reply and the
  comparison failed. The frame is now requested in pieces and joined
  ([record](verification/2026-12-07-high-dpi-large-windows.md#viewers-and-comparison)).
- **Known issue (COMPARE-03, cause unknown):** once reported after a long comparison of
  two git working trees on Windows, the context menu said "Not enough quota is available
  to process this command." and Ctrl+Shift+C did nothing until a restart; not
  reproduced ([backlog](implementation-backlog.md)).
- **Open:** the time to the first frame is not measured on Linux (COMPARE-01).
- **Documents:** [file comparison](developer/file-comparison.md),
  [compare directories](developer/compare-directories.md).
- **Verified:** `viewers_compare`, `tools_compare_dirs`, `options_comparators`; statuses
  in the [viewers record](developer/acceptance/viewers.md) and the
  [Options record](developer/acceptance/options-tools.md).

## Thumbnails

- **Windows and Linux:** the Thumbnails view shows images, video frames, the first page
  of PDFs and archive members, decoded in restricted workers and kept in a private
  cache. Options › Plugins assigns file types to thumbnailers. Options › Previews
  sets the thumbnail size from 48 to 512 logical pixels in steps of 8.
- **Open:** archive-member thumbnails have no acceptance check (MEDIA-01); video
  decoding is not qualified on Linux systems other than Ubuntu under WSL (MEDIA-02);
  reuse of thumbnails after scrolling back and after a restart (MEDIA-03).
- **Documents:** [worker SDK](developer/worker-sdk.md),
  [thumbnail API](../thumbnail-api/README.md),
  [video worker guide](../plugins/midnight-thumbnail-video/README.md).
- **Verified:** `viewers_thumbnails`, `viewers_video`; statuses in the
  [viewers record](developer/acceptance/viewers.md) (Thumbnails, Video).

## Archives

- **Windows and Linux:** installed archive workers browse ZIP, 7z, GZIP, XZ, Bzip2,
  Zstandard and TAR, also compressed. F3 views members, F5 copies them out through the
  verified queue (with each member's path inside the archive, file and byte totals, a
  determinate bar and an estimate), archives inside archives open up to four levels deep and
  are kept with their whole path by history, Hot Paths and saved tabs, and
  password-protected ZIP and 7z archives ask for their password. Archives are
  read-only, and RAR is not supported.
- **Open:** ARCH-01 to ARCH-09 (content limits, nested archives, writes, Copy permits
  of failed sessions, provider content leases, solid 7z decoding, stopped workers
  during a Copy, validation of the held archive file). Fifteen archives can be open at
  once; opening a sixteenth offers to close one of them.
- **Documents:** [archive formats](archive-formats.md),
  [archive API](developer/filesystem-api.md),
  [security requirements](../SECURITY.md#archive-passwords).
- **Verified:** `viewers_archives`, `viewers_passwords`, `files_archive_transfers`,
  `journeys_archive_roundtrip`, `find_archives`, `options_archives`; statuses in the
  [viewers record](developer/acceptance/viewers.md) (Archives, Archive passwords).
  Dated measurement: [archive copy-out](verification/2026-11-22-archive-copy-out.md)
  (Windows only: about 165–200 small members per second in a release build, and Cancel
  of a copy of 100,001 members ends the job in about half a second). The
  [plugin review](verification/2026-12-04-review-plugins-and-apis.md) checks 7z passwords of blocks stored without compression and
  opens GZIP with zero padding after its last member.

## Network Neighborhood

- **Windows and Linux:** a discovery plugin (the Windows networking functions; GIO on
  Linux) lists computers and shares, opens a share when asked, and keeps saved tabs, Hot
  Paths and the ancestor parts of the path bar.
- **Linux:** explicit activation of an SMB device or share can request credentials
  in the app and retry the original target. Passwords are not saved.
- **Open:** no run against a real SMB server or SMB and FUSE shares, no in-app
  sign-in on Windows, and no macOS adapter (NET-01). Other remote filesystems
  remain separate (REMOTE-01).
- **Documents:** [Network Neighborhood contract](developer/network-filesystem.md),
  [security requirements](../SECURITY.md#network-neighborhood-discovery).
- **Verified:** plugin and host tests; dated records:
  [Network Neighborhood](verification/2026-11-09-network-neighborhood.md),
  [Linux discovery](verification/2026-11-13-linux-network-discovery.md),
  [Linux sign-in](verification/2026-11-24-network-sign-in.md),
  [network Hot Paths](verification/2026-11-11-network-hot-paths.md),
  [plugin review](verification/2026-12-04-review-plugins-and-apis.md) (discovery deadlines and answer limits). No acceptance
  scenario covers it.

## Checksums

- **Windows and Linux:** Ctrl+F8 opens a modeless Checksums window: SHA-256 by default,
  SHA-512, SHA-1, MD5 and CRC32 on request; each result shows as its file finishes;
  results are copied or saved as checksum files; a Verify page checks SFV, MD5, SHA-1,
  SHA-256 and SHA-512 files. A run has no limit on files, folder depth or checksum file
  size.
- **Open:** further algorithms and a hash plugin API (HASH-02).
- **Documents:** [checksums](developer/checksums.md).
- **Verified:** `checksums`, `tools_checksum_algorithms`, `tools_checksum_manifests`,
  `tools_checksum_large_stop`, `tools_checksum_unlimited`, `journeys_find_to_checksums`;
  statuses in the [tools record](developer/acceptance/tools.md).

## Make File List

- **Windows and Linux:** Ctrl+M exports the selected entries' details with
  Salamander-compatible templates to the clipboard, the viewer or a UTF-8 file.
- In Network Neighborhood (0.7.0) it says that Make File List is not available there and
  to open a shared folder first; a folder that is still loading asks to wait for its
  listing.
- **Documents:** [Make File List](make-file-list.md),
  [Make File List service](developer/make-file-list.md).
- **Verified:** `files_file_list`, `panels_file_list`; statuses in the
  [panels record](developer/acceptance/panels.md).

## Custom Commands, command line and editors

- **Windows and Linux:** Custom Commands on the toolbar and in the User menu run
  programs with argument templates, or scripts in PowerShell, cmd or a POSIX shell.
  The command line runs commands in the chosen shell and inserts names and paths
  (Ctrl+Enter). The terminal button opens a terminal in the panel's folder; Ctrl+click
  opens it as administrator (sudo on Linux). F4 opens the configured external editor,
  and Enter opens documents with their associated application.
- **Windows and Linux (0.5.1):** a Run directly command shows its output hidden (as
  before), in an output window (live standard output and error, exit code, Stop, Copy
  all, Save as…, Clear, Find, close when finished successfully) or in a console window
  that stays open; the literal argument rows reach the program unchanged in every mode.
  Settings schema 39. Verified on Windows; the Linux code's unit tests pass in hosted
  CI on Ubuntu 24.04, and no acceptance check has run it on Linux.
- **Linux terminals (0.7.0):** Ptyxis (GNOME 47 and later) is recognized and started as
  its own instance (`ptyxis -s --`). Every terminal launch receives only a fixed wrapper
  script's path and a one-use [request file](glossary.md#terminal-request-file) in
  `$XDG_RUNTIME_DIR/midnight-explorer/terminal`, so a terminal that rewrites its
  command's arguments cannot change the shell, the command or a Custom Command's
  arguments; without a usable runtime folder the data are passed as arguments as before.
  Unit tests cover the request files and command lines. A run in an actual
  Ptyxis window remains unverified.
- **Open:** terminal sessions are not reused (TERM-01).
- **Documents:** [Custom Commands](developer/user-commands.md),
  [Custom Command settings](developer/user-command-settings.md).
- **Verified:** `options_custom_commands`, `options_editors`, `tools_user_menu`;
  statuses in the [Options record](developer/acceptance/options-tools.md) and the
  [tools record](developer/acceptance/tools.md). The terminal dry run is skipped where
  no supported terminal is installed.

## Options, keyboard and appearance

- **Windows and Linux:** Options pages for general settings, appearance (five application icons with
  Harvest Navigator by default, independent dark and light theme choices that follow the OS (Dark and Light by default),
  a preview of the last theme picked while Options is open, 32 dark and 16 light palettes,
  density, fonts, the Scrolling glide slider: Off, Very short, Short, Default, Long or
  Very long, and the Scrolling speed slider: Very slow, Slow, Medium, Fast or Very fast
  wheel notches, both applied at once to panels, lists, dialogs and every viewer),
  filename colors, previews, archives, editors, comparators,
  Custom Commands, keyboard shortcuts and plugins, and the Manage Hot Paths window;
  export and import of the
  settings file, F1 keyboard help, the searchable Hotkeys Overview (F10) and
  windows down to 320×200.
- **Open:** at 320×200 with touch density and a 32 px font the color picker scrolls
  (OPTIONS-02); with the installed plugins, Hot Paths inside archives are checked only four
  archives deep in `viewers_archives` (added with the star, opened by number); the manager,
  menus, a restart and a changed archive are not (HOTPATH-02).
- **Documents:** [keyboard shortcuts](keyboard-shortcuts.md),
  [settings files](settings-files.md),
  [filename colors](developer/filename-color-options.md),
  [dialog ergonomics](developer/dialog-ergonomics.md),
  [theme provenance](theme-provenance.md).
- **Verified:** `options`, `options_general`, `options_appearance`, `options_colors`,
  `options_palette`, `options_previews_plugins`, `options_archives`, `options_editors`,
  `options_comparators`, `options_hot_paths`, `options_keyboard`, `options_buttons`,
  `options_settings_file`, `options_themes`, `options_visual`, `shortcuts_catalog`,
  `shortcuts_footer`, `shortcuts_hints`, `journeys_options_restart`,
  `journeys_keyboard_only`, `help`, `about_box`, `tools_main_menu`; statuses in the
  [Options record](developer/acceptance/options-tools.md), the
  [tools record](developer/acceptance/tools.md) and the
  [UI polish record](developer/acceptance/ui-polish.md) (`ui_review`,
  `ui_polish_checks`, `ui_polish_dialogs`).

## Drive information

- **Windows and Linux:** Ctrl+F1 or Ctrl+L shows a volume's filesystem, root, label,
  capacity, storage kind and reported properties, queried in the background.
- **Documents:** [drive information](drive-information.md).
- **Verified:** `tools_help_drive_info`; statuses in the
  [tools record](developer/acceptance/tools.md). Btrfs subvolumes show their mount
  since the [plugin review](verification/2026-12-04-review-plugins-and-apis.md); their label stays unknown.

## Plugin interfaces

- **Implemented:** the viewer C ABI 1.0 with plugin API 0.2.1 and SDK 0.2.4
  (the version the bundled text viewers pin), the archive worker API 0.7.0 with
  protocols 1 through 6, the native filesystem plugin ABI 1.5 with API and SDK 0.2.0,
  the image viewer API 0.5.2 with SDK 0.6.3, the web viewer API and SDK 0.4.1,
  the thumbnail API 0.1.3 with SDK 0.2.4 and the worker SDK 0.2.2.
  The text, source and Markdown viewers and the native and Network Neighborhood
  filesystems load as native libraries. The image and PDF viewers, thumbnailers,
  video playback and the archive worker run as restricted processes. The HTML
  viewer runs Chromium with its sandbox.
- **Open:** panels browse and read content through the native filesystem plugins,
  while watches, file operations, transfers and Find still use the host's platform
  services (VFS-01); SDK-02 to SDK-04, REL-01, PLUGIN-01 and PROC-01.
- **Documents:** the [developer guide](developer/README.md) and the API references it
  lists.
- **Verified:** each API workspace's tests and the plugin CI jobs, and the
  [viewer ABI conformance fixture](../plugins/viewer-conformance/README.md).

## Internal engine contracts

- **Implemented:** backend work runs off the UI thread with bounded queues,
  cancellation and owned cleanup. Each engine reserves one retirement domain for the
  owners in its capacity table. A test checks the table against the code.
- **Open:** a quarantined clipboard or drop capture keeps its permits until exit
  (LIFE-02); a temporary folder on an unresponsive network filesystem can block report
  logs (SPOOL-01); on Linux a listed link into a stalled network mount holds its
  listing page (LINK-01).
- **Documents:** [engine lifetime](developer/engine-lifetime.md),
  [security requirements](../SECURITY.md).
