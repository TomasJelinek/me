# A job's question in front of its progress window (`files_question_focus`)

Recorded on 2 December 2026, branch `claude/question-focus` on top of 4ad7e82e. Reported:
when a Copy asks a question (a name conflict, an error to retry or skip), the question
window opens behind the copy's progress window, where it cannot be seen. The behavior
now is described in [Job questions](../developer/dialog-ergonomics.md#job-questions).

## Cause

Reproduced on Windows 11 at 4ad7e82e with the desktop probe below (software renderer,
twice, the same each time). Two parts, both in `crates/midnight-ui`:

- **Owner.** Every question window (`decision_windows.rs`) was a native dialog of the
  main window, like the progress window itself (`job_progress_windows.rs`). Windows
  keeps an owned window in front of its owner only; two windows of one owner are
  ordered by activation and creation. A job asks at once (a single file copied onto an
  existing name) in the refresh after the one that showed its progress window, before
  Winit realized that window. Slint realizes the windows shown in one event-loop turn
  last first, so the question was created first and the progress window after it, and
  the progress window, created active, came up in front of the question and took the
  keyboard. The probe: question owned by the main window, foreground and keyboard
  focus on the progress window, the question behind it. The progress window's own
  attempt to activate its job's question when it opened did nothing: that question was
  not realized yet (`DialogHost::activate` needs a realized window).
- **Activation.** A dialog was created active only while its owner had the keyboard
  (`with_active(owner.has_focus())` in the creation hook). The owner was the main
  window, so a question that a job asked while the user worked in the progress window
  was shown inactive (Winit's `SW_SHOWNOACTIVATE`): in front, but the foreground and
  the keyboard stayed with the progress window. The probe showed exactly that.

## Change

- A question is a dialog of its job's progress window while one is open and not
  minimized, else of the main window (`decision_windows::owner_for`,
  `jobs_windows::JobWindows`); `DialogHost::create_question` creates it.
- It is created active while any window of the application has the keyboard
  (`Activation::WithApplication`, `dialog_host::application_has_focus`); another
  application's foreground is never taken. On X11, where Winit ignores the creation
  attribute, the realized question asks for the focus once.
- A question moves to the right owner by being asked again there: onto a progress
  window that opens for its job, once that window is realized (`DialogHost::
  when_realized`), and off one that closes, before the native owner goes (it would take
  the question with it). Shutdown closes the questions before the progress windows.
- Removed: the progress window's activation of its job's question at its own opening.

No timer, sleep or repeated raise: ownership keeps the question in front, and the
creation attribute activates it once.

## Tests

The desktop probe is `native_question_comes_to_the_front_of_its_progress_window`
(`native_question_desktop_tests.rs`, opt-in, run alone with `--ignored
--test-threads=1`): a copy's progress window opens and gets the keyboard, its job asks;
the user clicks the progress window; Escape answers; a second job asks in the refresh
after the one that showed its window, while the main window has the keyboard; × answers.
It reads the question's owner, the foreground and focus windows and the Z order of the
real windows. For the "before" runs it was built on 4ad7e82e with its checks turned
into printed findings (worktree `question-focus-repro`, not committed).

| Check | Result |
| --- | --- |
| desktop probe at 4ad7e82e (before), 2 runs | both cases wrong each time: asked over its window, the question (owner: main window) has neither the foreground nor the keyboard; asked before its window was realized, the question is behind the progress window, which has the foreground and the keyboard; after ×, the keyboard goes to the main window, not the job's window |
| desktop probe with the change, 3 runs | 3 passed: owned by its job's window, foreground, keyboard focus and in front of both windows in both cases; clicking the progress window keeps it behind its question; Escape and × give the keyboard back to the job's window |
| `native_jobs_close_preserves_work_and_background_decision_preserves_foreground`, `native_owned_dialog_has_no_separate_taskbar_button`, `embedded_operation_keeps_main_enabled_and_native_close_cancels_without_mutation` (opt-in desktop tests) | passed; a question asked while another application has the foreground leaves it there |
| `midnight-ui` unit tests `decision_windows::owner_tests` (5; software windows: owner and activation requests) | 5 passed |
| the same with the former owner (main window) and activation (owner's keyboard) | 4 of 5 failed: the question is not a dialog of the progress window (4); the 5th (a minimized progress window) holds either way |
| the same with the new owner but the former activation | 2 of 5 failed: "the progress window opened after the question does not keep the keyboard", "the question takes the keyboard wherever the user works in the application" |
| `cargo test -p midnight-ui --lib` | 1799 passed, 15 ignored |
| acceptance `files_question_focus` (`scripts\acceptance.ps1 --only … --test-binary … --offline`) | PASS in run `20261202-163146` (1.0 s); run `20261202-162746` failed only on the scenario's own cleanup (Escape does not close a finished job's window; it uses Close now) |
| acceptance `files_conflicts`, `files_delete`, `files_transfer_jobs`, `files_transfer_errors`, `tools_jobs_copy`, `journeys_filtered_conflicts`, `journeys_concurrent_jobs`, `journeys_keyboard_only` | 8 of 8 PASS in run `20261202-163203` |
| `cargo clippy -p midnight-ui -p midnight-acceptance --all-targets --features midnight-acceptance/acceptance -- -D warnings`, and `-p midnight-ui` alone; `cargo fmt --check`; source size | clean |

All on Windows 11 Enterprise (10.0.26300), debug builds, 2 December 17:18–17:33 local
time; run folders (named in UTC) below `_build\acceptance-qf\` in the worktree.

On Linux (WSL 2, Ubuntu 26.04, WSLg; clone `~/fm-question` of this branch, debug):

| Check | Result |
| --- | --- |
| `decision_windows::owner_tests` | 5 passed |
| opt-in `native_question_takes_the_keyboard_over_its_progress_window_linux` (`native_question_linux_tests.rs`) under X11 (WSLg's XWayland, `DISPLAY=:0`), 2 runs | passed: in both cases the question's `WM_TRANSIENT_FOR` is its job's window, it is `_NET_ACTIVE_WINDOW` and has Winit's focus, the progress window has not; after Escape the job's window has the keyboard again |
| the same with `DISPLAY` unset (Wayland only) | not possible: this build's Winit opens no Wayland connection ("Failed to open connection to X server"), so the application runs through XWayland under WSLg |

Not run on Linux: the probe against the former code, so whether the X11 window manager
would have focused the question without the change's one focus request is not known;
the acceptance scenario (the desktop went back to the 0.7.2 release first).
`cargo clippy -p midnight-ui -p midnight-acceptance --all-targets --features
midnight-acceptance/acceptance -- -D warnings`, and `-p midnight-ui` alone, are clean on
Linux at ccca2484.

Not run: the acceptance scenario against the former code (the unit tests' red runs
cover the same owner and activation requests).
