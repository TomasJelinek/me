# The polish gate's "button has no effect" check (`ui_polish_checks`)

Recorded on 2 December 2026. `ui_polish_checks` proves the interactive checks of the UI
polish gate against deliberately broken red dialogs. On Linux its interactive case 5
failed now and then: the broken dialog's **Details** button, which does nothing, was not
flagged as "button has no effect" (U-K28 of [UI polish](../developer/acceptance/ui-polish.md)).
It failed the native Linux acceptance run of the 0.7.1 release (`20261201-171333`,
WSL 2, Ubuntu 26.04) and one solo rerun in three; it never failed on Windows.

## Causes

The gate samples the application before and after a click, every window included, and
counts any field that was steady before the click and differed after it as the click's
effect. Two fields changed by themselves:

- **Commands.** The sample took the commands sent from the harness's event trace, which
  keeps the last 32 events and commands. Once it was full, any later event pushed an old
  command out of it, and the shorter list looked like a new command.
- **Free space.** The drive buttons' accessible labels (`c\n/mnt/c\n709.4 GiB free`) and
  the drive picker's value (`/ — 865.1 GiB free`) carry each volume's free space, which
  the application refreshes and other programs change at any time. On WSL the drive bar
  lists `/mnt/c`, whose free space moves with every write on Windows, so the failure
  grew with the machine's load: four of four solo runs failed while Windows builds ran.
  The control-change notes, which now name the entries that changed, showed both
  figures (709.4 → 708.5 GiB and 865.1 → 865.2 GiB).

## Change

- `App::commands_sent` counts the commands the presenter sends (without the harness's
  own `PaneCommitted` acknowledgements); the gate compares that count, and the trace only
  names the commands. The Options button sweep (`commands_since`, which could report the
  whole trace as new) and the Copy job's **Copy details** check (whose trace length
  stopped growing once the trace was full) use it too.
- The gate masks free-space figures (a number, a size unit and "free", anywhere in a
  text) in control labels and values and in visible texts, and leaves the texts that show
  one out of its pixel comparison, as it leaves out the focused and clicked controls.
  "Loading free space…" and "Free space unavailable" still count.
- A control change in the gate's notes names the entries that left and came, and a red
  case's failure and note include the notes of what each action changed.

## Tests

| Check | Windows 11 | Linux (WSL 2, Ubuntu 26.04, native) |
| --- | --- | --- |
| `ui_polish_checks` alone, before the change (1 December) | passed | 1 of 3 failed |
| alone, with the command count only | 3 of 3 passed | 5 of 5 failed (free space) |
| alone, masking free space only on lines of its own | — | 9 of 10 passed (the drive picker's value) |
| alone, with the change | 3 of 3 passed | 15 of 15 passed |

The free-space masking was also compiled on its own against 13 texts: the drive button's,
the drive picker's and the tooltip's wording, `0 B`, grouped numbers and two figures on
one line are masked; "Loading free space…", "Free space unavailable", "Free space —",
"feel free to try" and figures without a number are not. `cargo fmt --all -- --check`
and `cargo clippy -p midnight-acceptance --all-targets --locked --features
midnight-acceptance/acceptance -- -D warnings` report nothing.

## Not verified

The whole suite with the change runs as part of the 0.7.2 release.
