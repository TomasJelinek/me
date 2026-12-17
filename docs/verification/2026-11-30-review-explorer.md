# Application executable review — 2026-11-30

## Scope

A time-boxed (about 45 minutes) review of `crates/midnight-explorer`, the application
executable, after the three review waves of `c142b81b`: startup ordering, settings load
failures, window state, viewer and comparator lifetimes, threading and shutdown, resource
leaks and obsolete code. It is a partial review: what was read is listed below, and
nothing beyond it is claimed.

## Coverage

Read fully, without a finding: `main.rs` (options, `run`, content workers, the smoke
test, `run_window` composition, the backend-ready drain and the shutdown sequence),
`startup.rs`, `startup_gate.rs`, `startup_settings.rs`, `smoke_settings.rs`,
`startup_recovery.rs`, `startup_recovery_linux.rs`, `shutdown.rs`, `window_state.rs`,
`window_backend.rs`, `window_backend_linux.rs`, `native_events.rs`, `viewers.rs`,
`comparator.rs`, `comparator_external.rs`, `native_content.rs` (captures, elevated reads,
directory pins and their reaper), `elevated_content_linux.rs`, `thumbnails.rs`,
`thumbnail_content.rs`, `command_artwork.rs`, `command_reclaim.rs`, `pulse.rs`,
`wake_gate.rs`, `size_refresh.rs`, `visible_sync.rs`, `retry_pass.rs`, `idle_probe.rs`,
`content_appearance.rs` and `smoke_timing.rs`.

Read in part: `shutdown_preferences.rs` (`flush_final`, `reconcile`) and
`window_state/policy.rs` (`restore`, `retarget_normal`).

Not read: the Windows-only sources (`window_backend_windows.rs`,
`startup_recovery_windows.rs`, `taskbar_icons_windows.rs`), the examples and the test
files other than those changed.

## Findings

| Severity | Area | Finding | State |
| --- | --- | --- | --- |
| Medium | Updates at start | Every start read, and removed, what the last update left (`.update/result.json`, `installer-result.json`) before its window existed. A start whose native renderer failed hands over to a software-rendering child, which found the files gone: a rollback ("Version X did not start correctly, so the previous version was restored"), an update that was not installed or an incomplete restore was never reported. On a machine without a usable GPU every start takes that path. Removing the previous update's folders also ran on the UI thread before the first window. | Fixed |

The report is now read on the update thread once the first window shows
(`updates::report_when_shown`, waiting on the startup gate that already admits settings
writes); the new version's start is confirmed at that moment, as before, now from the
same thread instead of a thread started by the startup timer. A process whose window
never shows reads nothing and confirms nothing. The instance locks are still taken at
start.

## Tests

- `updates::startup_tests::an_update_outcome_waits_for_the_process_whose_window_shows`:
  a process whose window never shows leaves `result.json` in place; the next one, whose
  window shows, reports the outcome once.
- `updates::startup_tests::a_start_is_confirmed_when_its_window_shows_and_only_then`:
  no confirmation without a shown window; confirmation as soon as it shows.
- The startup check tests were kept without the confirmation they no longer carry.

With the gate's abort branch changed to read anyway (the former behavior), both new
tests failed; with the fix they pass.

## Commands and results (Linux x86-64)

- `cargo fmt -p midnight-explorer -- --check`: clean.
- `cargo clippy -p midnight-explorer --all-targets --locked -- -D warnings`: clean.
- `timeout 1200 cargo test -p midnight-explorer --locked`: 147 passed, 17 ignored;
  `windows_batch` 0 tests.
- `cargo run -p midnight-explorer --locked -- --smoke-test` (with the native filesystem
  plugin beside the executable): `volumes: 3`, `Left: 30 entries`, `Right: 43 entries`,
  installation line, status 0.
- `cargo run -p midnight-explorer --locked -- --ui-smoke-test --software`: status 0.

## Not changed

- `native_content::DirectoryPins::pin` keeps a cached pin that no longer revalidates
  when preparing a new one fails. Evicting it would also drop valid pins whose
  revalidation failed only because the viewer was closed, so it was left as is.
- "Restart now" whose exit the user cancels (running jobs offered) keeps the restart
  request, so the update is installed at the next exit. This may be intended; not
  changed.
- `docs/developer/updates.md` does not say when a start reads `result.json`; it needs
  no change, but its owner may want to note that only a shown window reads it.
