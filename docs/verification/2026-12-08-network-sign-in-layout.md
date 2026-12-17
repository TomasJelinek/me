# Network sign-in layout — 8 December 2026

Verified on Linux x86-64 with Rust 1.99.1 and Slint's software renderer.
Windows and live network authentication were not run for this change.

The new UI regression test failed against the original dialog: at 1340×820 with
a 14 px font, Domain's 32 px field extended below the scrolling body's bottom.
The existing keyboard and password tests passed that same run (2 passed, 1 failed).
The popup now measures its regular header, labels, field minimums and footer;
narrow or short dialogs use placeholders before the labelled form is clipped.

Final verification:

- Built the UI and acceptance test targets once with
  `cargo test -p midnight-ui --test integration -p midnight-acceptance --test acceptance --features midnight-acceptance/acceptance --no-run --locked --offline --message-format=json`.
- Ran the built UI artifact with `scripts/run-targeted-tests.py`, selecting
  `network_sign_in_dialog`, `archive_password_dialog` and `compact_surfaces`:
  **16 passed, 0 failed, 0 ignored**.
- Ran the built acceptance executable with
  `network_sign_in --jobs 1 --scale smoke`: run **20261208-152219**,
  **1 scenario passed, 0 failed, 0 warnings, 0 review flags, 14 screenshots**.
  Cases: Blue and Light at 1340×820/font 14; Blue at 1340×820/font 24,
  320×820/font 32, touch 720×560/font 15, 640×320/font 14 and 320×200/font 12.
  Every field must be fully visible on opening, even inside a scroll view.
  Each case also checks keyboard submission, password masking and clearing,
  the rejected-credentials state and Escape/header/Cancel dismissal.
- Targeted Clippy passed with warnings denied:
  `cargo clippy -p midnight-ui --test integration -p midnight-acceptance --test acceptance --features midnight-acceptance/acceptance --locked --offline -- -D warnings`.
- `cargo fmt -p midnight-ui -p midnight-acceptance -- --check` and the source-size
  check passed.

The acceptance scenario opens the production embedded dialog in an isolated
`MainWindow` and records its credential callbacks. It verifies the surface and its
input contract, not a provider's authentication or a live server connection.
