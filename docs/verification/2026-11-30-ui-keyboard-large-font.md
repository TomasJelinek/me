# Find help keyboard and 32 px layout review — 30 November 2026

Two `midnight-ui` changes: the Find syntax help's examples answer the keyboard, and the
main window and the dialogs that the layout tests rendered only with smaller fonts are
now checked with 32 px fonts, the largest that Options allows (`FONT_SIZE_MAX`). It
covers Linux only, with software-rendered test windows; no Windows run was made and no
screen was inspected by eye.

## Method

- **Code.** Main at `ff5c8021` plus this work, debug build on Linux x86-64.
- **Layout checks.** The harness's own checks of the UI polish gate: text or a control
  cut by a container that does not scroll, beyond what its scroll view reaches, drawn
  over another or squeezed to a sliver (`tests/support/minimum_layout.rs`), and the
  cut-off, elision, zero-size and button-caption checks of `tests/minimum_dialogs.rs`.

## Changes

| What users saw before | Now | Test |
| --- | --- | --- |
| Find's syntax help examples answered the pointer and assistive technology only: Tab never reached them and the keys only scrolled the help. | Tab reaches each example after Close help; Up, Down, Home and End move between the examples (the ends clamp) and scroll the one with the keyboard into view; Enter or Space uses it, as a click does. The focused example draws a 2 px frame in the theme's active frame colour (at least 3:1 against the frame before). Escape and F1 still close the help, and the page keys still scroll it and give the keyboard back to the help, so nothing focused scrolls out of view. The hint reads "Examples · click one, or Tab to it and press Enter" and wraps. | `find_window_controls::syntax_help_examples_take_the_keyboard_and_enter_or_space_uses_one` |
| Main window, desktop density, 32 px: each row's size text box (43 px, its line) was taller than the 40 px row and cut by it. | The size text is as tall as its row, as the date and time already were, and centres its line there. | `main_window_polish::the_main_window_cuts_nothing_off_with_the_largest_font` |
| About › Licenses at 320 × 200 with 32 px fonts: the View license caption needed 182 px and its button showed 128 px; the gate's walk (click the filter, Down, Enter) then opened no library. | View license shows its glyph alone where its caption, glyph and padding would take more than half the row; the caption stays its accessible name and heads its tooltip. The walk opens the library. | `minimum_dialogs::about_cuts_nothing_off_at_the_minimum_size`, `minimum_dialogs::about_closes_after_the_gates_walk_through_its_licenses_at_the_minimum_size` |
| About › a library's license at 32 px: the "License" label needed about 105–109 px in its fixed 96 px column, without an ellipsis. | The label column is as wide as the wider of "License" and "Used by", at least 96 px as before. | `minimum_dialogs::about_cuts_nothing_off_at_the_minimum_size` |

## Coverage added at 32 px

| Surface | Sizes and looks | Result |
| --- | --- | --- |
| Main window, furnished (failed folder, long path, details) | 1340 × 820 and 960 × 600; Blue Desktop and Dark Touch at the default fonts and at 32 px | No finding after the size-text change |
| About, Licenses and a library | 320 × 200; Blue Desktop and Dark Touch at 32 px | No finding after the About changes |
| Hot Paths | 320 × 200; both looks at 32 px | No finding |
| A notice with its details shown | 640 × 400; both looks at 32 px | No finding |
| Rename and Move (native operation windows) | 320 × 200; Light and Dark, both densities, 32 px | Name or destination field, Cancel and the action reachable |
| Copy draft first line above its destination | 720 × 520; both densities at 32 px | First line right above the single-line field |
| Checksums › Verify path field | 860 × 620; Dark Touch at 32 px | Label, tooltip, height and behaviour kept |

## Results

| Command | Result |
| --- | --- |
| `cargo test -p midnight-ui --locked --lib` | 1,779 passed, 11 ignored |
| `cargo test -p midnight-ui --locked --test integration` | 1,281 passed, 12 ignored |
| `cargo fmt --all -- --check` | Clean |
| `cargo clippy -p midnight-ui --all-targets --locked -- -D warnings` | Clean |
| `bash scripts/check-source-size.sh` | All 3,618 files within 100,000 bytes |

## Known limit

- A notice with 32 px fonts at 320 × 200: its header, message, folder box at its
  smallest (88 px) and buttons are taller than the window, so Details, Copy details and
  Close fall below it (Details at y = 208). Fitting them needs a layout decision (the
  folder path joining the message text, as shown details already do in a short notice),
  not a minimal fix, so the test checks this case at 640 × 400.
