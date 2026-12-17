# Fitted footers keep the keyboard

Recorded on 2 December 2026, on Windows 11 (Rust 1.99.1, VS 2022 Build Tools), on top of
`origin/main` 4ad7e82e. Follows FIND-RESIZE-FOCUS-LOST of the
[Find acceptance](../developer/acceptance/find.md), which 0.7.2 fixed in the Find window
and the Find Log only ([0.7.2 acceptance fixes](2026-12-02-release-0.7.2-acceptance-fixes.md)).

## The fault

Slint 1.18.1 keeps a destroyed or hidden item as a window's focus and delivers no key to
it, not even Escape. A fitted footer (`DialogFooter` with `footer-actions`, drawn by
`FooterActions`) removes buttons as the window's size changes: More… goes once every
action fits, and a focused button moves into More… when the window narrows. The window
then ignored every key until it was clicked. Three windows use the fitted footer: Find,
the Find Log and Checksums. The Checksums window still had the fault.

## Change

- `ActionButton` reports the keyboard as it comes and goes (`focus-moved`, from its
  focus scope's `focus-gained` and `focus-lost`, which Slint calls synchronously).
- `FooterActions` keeps the slot that has the keyboard (an action's, or More… and its
  open menu). When that slot leaves the row, by a new size or by the dialog hiding the
  action, it closes the menu and calls `keyboard-left`. A button that gave the keyboard
  away before it left reports that, so nothing is taken from the control that has it.
- `DialogFooter` answers `keyboard-left` by focusing its dismiss button; a dialog may set
  its own handler. Checksums keeps the default (Close). The Find window gives the
  keyboard to its results (`keep-keyboard()`), the Find Log to its messages.
- The Find Log's resize check (`resized`, `keep-keyboard()`, `keyboard_keeper`) covered
  only its footer and is removed. The Find window keeps its check for the status line,
  which moves between the query and the results at 360 px and is not part of the footer.

## Job progress window

The job progress window's footer passes its buttons as children, not as fitted actions,
and removes them itself: Jobs and Copy details when they no longer fit beside the dismiss
button (`offers-jobs`, `offers-copy-details`; Jobs leaves first), Pause or Resume and
Resolve when the job's state drops them (the job ends, its decision is resolved), the
question's Cancel operation when the question ends. A focused one left the window
without a keyboard in the same way. The window now tracks which of these has the
keyboard (`footer-keyboard`, from each button's `focus-moved`) and, when that one
leaves, gives the keyboard to the dismiss button (`footer.focus-dismiss()`).

## Jobs window

The Jobs window's Clear finished buttons move between the page (from 350 px height) and
the footer (below it, `compact`), and its footer's Resolve goes once the selected job
needs no decision. A focused one left the window without a keyboard; the window catches
Escape at its body (`capture-key-pressed`), which a removed focus never reaches either.
The window now tracks which of these has the keyboard (`action-keyboard`: the page's
pair, the footer's pair, Resolve) and, when that one leaves, gives the keyboard to the
job list, where it starts and where `select-job` puts it.

## Tests

New `midnight-ui` unit tests (`fitted_footer_focus_tests`), on the Checksums window:

- Tab to More… at 320×300, widen to 1300×900: Close has the keyboard, Escape closes the
  window.
- Tab to Calculate at 1300×900, narrow to 120×300 (Calculate moves into More…, the
  footer's last step with the default font): Close has the keyboard, Escape closes the
  window.
- Tab to More… at 320×300, narrow to 240×360: More… keeps the keyboard.

The Find tests (`find_windows::focus_tests`) are unchanged and now use the same helpers.

New `midnight-ui` integration tests (`job_footer_focus`), on a Copy job's window at
640×400:

- Running, 15 px text: Tab to Jobs, narrow to 320×400 (Jobs leaves): Cancel operation
  has the keyboard, Escape asks to dismiss.
- Ended, 18 px text: Tab to Jobs, narrow to 320×400: Close has the keyboard, Escape
  asks to dismiss. (Copy details stayed at 320 px with every font tried, 12 to 24 px.)
- Running, 12 px text: Tab to Pause, the job ends: Close has the keyboard.
- Running, 15 px text: Tab to Pause, narrow to 320×360: Pause keeps the keyboard.

New `midnight-ui` integration tests (`jobs_dialog_focus`), on a Jobs window with a
running and a finished job at 900×600:

- Tab to Clear all finished on the page, shorten to 900×300 (it moves into the footer):
  the list has the keyboard, Escape closes the window.
- The reverse: at 900×300 Tab to it in the footer, heighten to 900×600: the same.
- A job that needs a decision: Tab to Resolve, the job's decision is made: the same.
- Tab to Clear all finished, resize to 800×500: it keeps the keyboard.

| Check | Result |
| --- | --- |
| `cargo test -p midnight-ui --lib --locked -- focus_tests fitted_footer` | 6 passed |
| The same, with `FooterActions` not calling `keyboard-left` (red) | 3 failed: both Checksums hand-offs and the Find Log's (focus `None` instead of "Messages"); the Find window's passes through its status-line check |
| `cargo test -p midnight-ui --test integration --locked -- job_footer_focus` | 4 passed |
| The same, with the job window not calling `focus-dismiss` (red) | 3 failed (both Jobs narrowings, Pause when the job ends); the button that stays passes |
| `cargo test -p midnight-ui --test integration --locked -- jobs_dialog_focus` | 4 passed |
| The same, with the Jobs window not focusing the list (red) | 3 failed (no focus after each removal); the button that stays passes |
| `cargo test -p midnight-ui --lib --locked` | 1797 passed, 14 ignored |
| `cargo test -p midnight-ui --test integration --locked` (with `fitted_footers`, `job_footer_focus` and `jobs_dialog_focus`) | 1306 passed, 12 ignored |
| `cargo clippy -p midnight-ui --all-targets --locked -- -D warnings` | clean |
| `cargo fmt --all -- --check` | clean |
| `pwsh scripts/check-source-size.ps1` | 3628 files, all within the limit |

Acceptance on Windows 11 at bfa971eb, run `20261202-144818` (debug, full scale,
`pwsh -File scripts\acceptance.ps1 --only find_layout,checksums,tools_checksum_algorithms,tools_notices_jobs`,
without plugin packages):

| Scenario | Result |
| --- | --- |
| `find_layout` (the fitted footer and More…, the focus check after the widening) | PASS, 7.4 s |
| `checksums` | PASS, 3.4 s |
| `tools_checksum_algorithms` (O-T17, the Checksums footer below 460 px) | PASS, 4.8 s |
| `tools_notices_jobs` (the Jobs window) | PASS, 9.9 s |
| `journeys_find_to_checksums` (matched by `--only`) | SKIP: needs plugin packages |

Not run: the Linux acceptance runs of these scenarios.
