# Custom Commands settings

Options → Custom Commands edits the ordered configuration introduced in preferences
schema 17. The empty list explains how to add a first command. **Add command**
(**Add** in a narrow layout) allocates a stable ID and selects the new row. The
row represents an **Unsaved draft** until the command is applied or saved.
The untouched incomplete draft shows no error and keeps **Apply to list** and
**Preview** disabled. Changing the name, enabled state, toolbar label, icon or
order preserves the command's identity. Removing a command with **×** removes its
shortcut overrides through `UserPreferences::replace_user_commands` and preserves
unrelated bindings. The toolbar's Settings action selects the corresponding ID.

Drag the grip at the beginning of a row to change command order. The list shows
the proposed order, including the rows displaced by the move, while the mouse is held.
Dropping stages the new order within Options and keeps the dragged command
selected. Up/Down are also available. The list scrolls at its edges while dragging,
and keyboard navigation reveals the selected row. Escape, right-click, pointer
cancellation, closing Options, stale configuration and releases outside the visible
list cancel the drag.

The gesture captures the command ID and immutable configuration revision, rather
than retaining a row index. Drop validates that capture before calling the
list transaction. Its visible bounds intersect the list and Options content scroll
viewport, including small-window and ancestor clipping, and exclude overlay
scrollbar controls. The interaction follows
Salamander's `src/edtlbwnd.cpp::MoveItem` and mouse/timer/cancel handling, with User
Menu's `EDTLBN_MOVEITEM2` integration in `src/dialogs4.cpp`; no reference source or
assets are copied.

The command list uses compact single-line rows with room for six before scrolling.
The copy icon between the selected row’s down arrow and **×** has a **Duplicate**
tooltip. It stages a copy of the command or separator directly below it and selects
the copy. It gets a fresh ID and the
first available name ending in `(copy)`, `(copy 2)` and so on. Settings are
copied in full, including native paths and icon. Keyboard shortcuts belong to
the original ID. Duplicate is available with a clean selection and space in
the 128-command limit, which includes commands retained for another platform.
Row summaries are available to accessibility and tooltips. The list and form follow
Salamander's User Menu layout in `src/lang/lang.rc:247`. Its field menus and local
editing are in `src/dialogs4.cpp:1980–2341` and `src/execute.cpp:223/321/407/1965`.

**Command details** opens when a command is added or selected. Its chevron
collapses it independently of **Run settings** and **Toolbar appearance**.
The first fields are **Command name** and **Command type**. The types are
**Run directly**, **Run in terminal** and **Separator**.

For **Run directly**, **Program** holds the full native path to the executable.
**Add argument** opens a numbered row for typing. Enter on a blank new row adds
an empty argument. Each row edits one argument, with literal spaces and quotes.
The row's red **×** removes it. Selecting an argument shows its move arrows and
Duplicate button. Its grip previews the reordered arguments while dragging.
Alt+Up/Down also move the selected row. **Insert file or folder…** appends the chosen value as a
complete argument. The core requires `${selected.paths}` to
occupy a whole argument in **Run once** mode. **Run in terminal** accepts a literal
script and its shell. Switching types preserves uncommitted program and script
fields. A terminal script can declare which captured values it needs.

**Run settings** starts collapsed and summarizes the working folder, run
frequency and, for **Run directly**, output. New commands run once in the active
panel's folder. Open the section to change the folder, run once for each selected
item or set the output for a direct program. **Output** offers **Hidden**,
**Output window** and **Console window**. A new command starts with **Output
window**, which also has a **Close when finished successfully** option.
Commands saved before the output choice existed keep **Hidden**. Switching to
**Run in terminal** or **Separator** keeps the choice in the draft and saves the
default for those modes. [Program output](user-commands.md#program-output).

**Toolbar appearance** opens separately. A custom toolbar label overrides the
command's name. With an empty label the toolbar uses the current name, including
for existing commands and after a rename. The icon can be selected independently.

The output window (`command-output-window.slint`, `command_output_windows.rs`) is an
independent working window titled "<command> — output". Its first line says whether
the command runs (with an indeterminate progress bar), stops, finished, failed or was
stopped, with the exit code and duration; for a per-item command, how many runs ended
and how many failed. Below are the command line as run (display quotes only, in a
read-only field that can be selected and copied), the working folder and the start
time, then the output: standard error marked by an error-coloured bar and colour (and
"Error:" for screen readers), the window's own notices in italics. The list follows
the newest line until it is scrolled up and again once scrolled to the end; it scrolls
sideways to the longest line. **Stop** ends the program and every process it
started; **Copy all** copies the shown lines; **Save as…** asks for a file and, if
it exists, whether to replace it. The question wraps and scrolls, and the window
regains keyboard focus after the answer. **Clear** removes the lines shown so far.
**Find** (Ctrl+F, F3 and Shift+F3 or Next/Previous) finds lines containing the text,
ignoring case as Unicode lower case does (`str::to_lowercase`), and wraps around. A
search lower-cases each line into one reused buffer (ASCII lines byte by byte), so over
the 50,000 retained lines it allocates a fixed few times; only a line with a Greek
capital sigma, whose lower case depends on the letters around it, is lower-cased into
a string of its own
([record](../verification/2026-11-24-ui-perf-fixes.md#command-output-find)). **Close** and the window's close button stop a
program that still runs; Escape closes Find, or the window once nothing runs, and
never stops a program. **Close when finished successfully** is the command's own
setting, changed and saved from the window too. Once every run exits with code 0,
automatic closing waits for a pending **Copy all** or **Save as…**, including the file
chooser and replacement prompt. Closing the window explicitly cancels a pending
**Copy all**. Narrow windows show the buttons' glyphs only;
short ones leave out the details, the dropped-lines note and the check box.

A separator keeps its stable ID and position but has no execution fields or
preview. Converting a command to a separator removes its shortcut bindings;
the backend independently rejects forged Preview/Execute requests for it.

**Apply to list** validates and stages one command so another can be edited.
**Discard changes** reloads the currently staged command or removes a new draft
row. A pending edit needs one of these actions before another command can be
selected or the list reordered. The common **OK** footer validates any open draft
and saves it along with the whole Options session. It closes the dialog after
storage succeeds, so a failed save can be retried. **Cancel** discards the session,
including edits already applied to the list and changes to its order.
A configuration replacement invalidates stale draft callbacks. Existing native
paths keep their captured identity through edits to other fields.

The executable field remembers whether the user edited that path. Renaming
another field preserves the original native bytes or UTF-16, including paths that
cannot be represented as ordinary Unicode. An executable path edit creates a new
native literal only when it is unambiguous; edits within a lossy parent are refused.

Custom icon paths are read-only. Change icon and Browse image both import an
independent managed 128 × 128 PNG before returning a native result; Clear restores
the default icon. Form validation refuses a new typed path that lacks the captured
picker result, so it cannot bypass import. Existing unchanged legacy icon paths remain until artwork is reselected; there
is no background migration job. Every new choice uses managed storage.
The toolbar backend loads images;
this editor performs no filesystem or image loading.

Pictures are stored and removed as described in
[managed icon snapshots](#managed-icon-snapshots).

Browse buttons use the backend's native program, directory and image pickers.
Change icon uses the CommandIconResource native chooser; Browse image uses
CommandIconImage, leaving unrelated Image pickers unchanged. Both return the
managed PNG path to the same guarded icon draft.
Explicit artwork selections resolve symbolic links before the native provider
captures the regular target file, so linked Linux theme icons can be imported.
Format routing and import errors retain the selected filename. Broken links and
nonregular targets fail without publishing artwork.
Requests capture the target field, draft revision and configuration identity;
typing, changing pages or closing Options invalidates the result. Cancelling a
native Browse dialog leaves the draft unchanged and adds no error. An existing
validation or picker error remains visible; genuine picker failures are still
reported. Program picks retain the original native path, including
values whose displayed Unicode caption is lossy. Command image picks retain the imported native PNG path.
Completing a pick revalidates the draft and enables **Apply to list** if valid.

The **Working folder** choice in **Run settings** uses a stored template.
**Active folder** and **Other folder** set the whole template to `${active.path}`
or `${other.path}` and retain the captured native folder identity. **Custom
folder…** opens the editable path and **Browse…**. A native directory pick must
be representable, and dollar signs in a picked literal are escaped for the template.

Required captured values shows the same complete shell reference that Insert
value inserts into the terminal script. Both use one formatter, and the six
labels follow the selected shell. Inserting a value also declares it as required;
toggling its required-value checkbox changes the declaration without inserting
script text.

| Captured value | PowerShell | POSIX shell | CMD |
| --- | --- | --- | --- |
| Active folder | `"$env:ME_ACTIVE_PATH"` | `"$ME_ACTIVE_PATH"` | `!ME_ACTIVE_PATH_ARG!` |
| Other folder | `"$env:ME_OTHER_PATH"` | `"$ME_OTHER_PATH"` | `!ME_OTHER_PATH_ARG!` |
| File path | `"$env:ME_FILE_PATH"` | `"$ME_FILE_PATH"` | `!ME_FILE_PATH_ARG!` |
| File name | `"$env:ME_FILE_NAME"` | `"$ME_FILE_NAME"` | `!ME_FILE_NAME_ARG!` |
| Name without extension | `"$env:ME_FILE_STEM"` | `"$ME_FILE_STEM"` | `!ME_FILE_STEM_ARG!` |
| Extension | `"$env:ME_FILE_EXTENSION"` | `"$ME_FILE_EXTENSION"` | `!ME_FILE_EXTENSION_ARG!` |

These are scalar references; `${selected.paths}` remains Program-only. CMD `_ARG`
references are complete backend-quoted external-program arguments and take no
additional quotes. Builtins need their own raw-value syntax, and CALL, batch files
and nested shells can reparse values; retain the
[backend shell limits](user-commands.md). Captured values remain data rather than
text interpolated into script syntax.

Options → Editors also accepts ordered literal arguments and has a program Browse
button. Its draft survives page switches; Cancel discards it. Use the system default editor
or choose a program and include a complete File argument for F4. The + action
starts an incomplete custom-editor draft with visible executable/argument fields;
choosing the system default is explicit. A missing executable cannot be accepted.
OK validates the editor configuration once; editing or browsing never launches the editor.

Preview is a secondary inline dry run, requested explicitly rather than started
automatically. It validates an immutable transient configuration and invokes the
backend's Preview command only, with **zero process spawns**. It neither stages
nor saves settings. Once accepted, the originating command form displays the
captured preparation result inline while Options remains open with its draft.
It does not open the Jobs window. The
read-only result shows the program, working folder, separate argv elements and
per-item expansion, or the literal terminal script and captured environment. Its
display is bounded: at most four processes and sixteen arguments per program, each
value shortened to 256 bytes (`user_command_presentation.rs`), with argument and
environment values Debug-escaped;
omitted processes and arguments are stated. Jobs details show a captured preview
with the same bounded display.
Preview never runs the command or saves the draft. Disabled commands can be previewed;
execution remains disabled. Availability and native-shell errors are backend
results. See [the backend contract](user-commands.md) for provider and shell limits.

Keyboard settings uses `ShortcutMap::with_user_commands` for the catalog,
assignment checks, help and routing hints. Its immutable cache tracks both shortcut
overrides and command configuration identity. Rename/reorder preserves the selected
action by stable ID; deleting that action clears its pending candidate, so a late
Assign callback cannot bind a different action. Dynamic commands have no default
keys and are scoped to the file list outside filename search.

The page uses the Options scrolling body and fixed close footer. Its
validation debounce does not replace live text fields, preventing cursor resets
while editing. Command count, argument count and aggregate configuration limits
come from the core; malformed or oversized inputs are rejected with visible
validation instead of truncated.

Tests cover the presenter and the form. Software windows exercise pointer,
keyboard and accessibility actions. See the
[settings record](../verification/2026-11-07-custom-command-settings.md),
[refactor record](../verification/2026-11-07-user-menu-refactor.md) and
[compact list record](../verification/2026-11-12-compact-custom-commands.md).

## Managed icon snapshots

Managed storage is the `icons` folder beside the preferences file. Each distinct
picture is one snapshot named by the SHA-256 of its PNG (`<64 hex digits>.png`), so
commands that chose the same picture share one file. The folder holds at most 1,024
snapshots; an import beyond that fails with "The managed command icon directory is
full." Publication and collection take the folder's `.snapshot.lock` without waiting,
so they never interleave, also across running instances.

Snapshots that nothing uses are removed after each successful preferences save
(`icon_snapshot::collect`, called by the Windows and Linux settings adapters). Under the
lock, a snapshot is removed only when all of these hold:

- its name is a snapshot name and it is a regular file: links, junctions, other
  reparse points, folders and every other entry stay, and so do link targets;
- the preferences just saved do not name it. Names come from every Custom Command's
  icon (by file name, wherever the path points) and from any snapshot name in a
  command kept for the other operating system;
- this process has not handed it to a picker. A pick that an open Options draft holds,
  or that was cancelled, stays until the application exits; a later session frees it;
- it was written, or last reused, more than seven days ago (`COLLECTION_GRACE`).
  Another running instance does not share this process's drafts or unsaved
  settings; the grace period keeps its recent picks. Reusing a snapshot older than a
  day restarts its period under the lock.

The rule prefers keeping a file to freeing space: removal errors keep the entry,
a busy lock skips the collection until a later save, and a save whose referenced
names and picks have not changed since the last collection does not list the folder
again. Known limits: a picture removed after a settings file was exported is not in
that file, which holds only the icon path, so a command imported from it later runs
without its picture; and an instance that keeps an older copy of the settings for
more than seven days after another instance added a picture can remove that picture
when it saves.
