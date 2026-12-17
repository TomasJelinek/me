# Code style

Use the public [Rust Style Guide](https://doc.rust-lang.org/style-guide/) and
[Rust API Guidelines](https://rust-lang.github.io/api-guidelines/). `rustfmt` is
the formatting authority; strict Clippy checks run in CI.

- **Line width:** `rustfmt max_width = 100`, four-space indentation, no tabs.
  Rustfmt may retain an indivisible literal/URL beyond that formatting target.
- **Encoding:** UTF-8 source and LF line endings on every development platform.
- **File size:** handwritten source files must be **at most 100 KB = 100,000
  bytes**, measured on disk as UTF-8. Generated code, lockfiles, third-party
  dependencies, media and build artifacts are excluded. A few hundred lines per
  responsibility is a guideline, not a second hard file-size limit.
- **Naming:** `snake_case` modules/functions/variables, `UpperCamelCase` types and
  traits, `SCREAMING_SNAKE_CASE` constants; follow standard Rust acronym spelling.
- **Modules/platforms:** one clear responsibility per module. Windows, Linux and
  future macOS implementations live in separate platform crates/files. A small
  facade may select/re-export an implementation with `cfg`; implementation bodies
  for multiple OSes do not share a file. Shared code must be platform-neutral.
  Platform-specific tests are separated too.
- **Reuse:** extract repeated behavior into focused functions and repeated UI
  structures into shared Slint components. Pass data and callbacks into shared
  code instead of copying branches or widgets. Keep platform implementations
  separate; share only platform-neutral policy. Check generated-code size when
  changing component boundaries, since child content can force Slint to inline
  an otherwise reusable component: so do `clip` at a use site, `visible` or
  `opacity` on a component's root, and inheriting from a user component
  ([Slint compile-time record](docs/verification/2026-11-18-slint-compile-time.md)). Never
  hand-edit generated Rust.
- A Browse or ellipsis button beside a path field opens its chooser at the current
  edited path. File choosers also use its filename when the platform supports it.
- **Public APIs:** expose the smallest useful surface, prefer private or
  `pub(crate)` internals, document public contracts/errors and use typed IDs,
  paths, enums and capabilities. Each platform implements the common service
  traits; engine/UI code depends on contracts rather than OS APIs.
- **Errors/safety:** return `Result` for expected failures. No `unwrap`/`expect`
  on user input or filesystem/network results in application code. Unsafe code is
  forbidden in core/engine/app and denied in handwritten UI; isolate audited FFI
  with a `SAFETY` explanation and generated bindings with a narrow allowance.
  Resource guards acquire ownership only after a successful native call; failed
  initialization must not run a destructor that releases another caller's state.
- **Async boundaries:** filesystem/network/CPU-heavy work and large-data cleanup
  belong to backend workers. UI callbacks perform short input/presentation work.
  Use bounded channels, cooperative cancellation and explicit ownership.
- **Text/paths:** preserve Unicode and raw provider identities (the exact names and IDs
  a filesystem provider reports; see
  [content identity](docs/developer/README.md#content-identity-and-unicode)), never use ANSI
  conversions, truncate operation paths or impose `MAX_PATH`. Display strings
  are not filesystem identities.
- **Tests:** test observable behavior and real boundaries; cover errors, races,
  cancellation, Unicode and long paths. Keep large and OS-specific test groups
  in separate files. Do not copy implementation logic into expected results.
  A crate's integration tests normally form one `integration` binary: declare
  each new `tests/*.rs` file in `tests/integration.rs` (its guard test fails
  otherwise). Do not rely on process-wide state being fresh per test file.
- **Test execution:** compile targeted test artifacts once and run independent
  headless suites concurrently with a bounded process/thread budget. Give each
  process its own temporary files, render output and log; preserve package
  working directories. Run desktop/input tests and performance measurements
  serially. Do not run competing Cargo builds against the same target directory.
  See [targeted parallel execution](docs/developer/test-execution.md).
- **Dependencies:** all third-party libraries must permit the intended use and
  distribution without mandatory fees; prefer maintained open source. Follow the
  [dependency policy](docs/dependency-policy.md) and update the
  [license inventory](docs/third-party.md) when dependencies/features change.
- **Documentation:** describe implemented behavior in the document that owns the
  topic, in plain, concise English. Label plans and known limits and keep them in the
  [implementation backlog](docs/implementation-backlog.md). Record only verified test
  evidence, in dated records under `docs/verification/`, and point to them instead of
  repeating run narratives. Every relative link and anchor must resolve; no local
  paths, user names or email addresses. Name documents in lowercase words joined by
  hyphens (`feature-status.md`). `README.md`, the root `AGENTS.md`, `CODE_STYLE.md` and
  `SECURITY.md`, the plugins' packaged third-party notices and upstream license texts
  keep their names, and so do `filesystem-api/PROTOCOL.md` and
  `docs/developer/WEB_VIEWER_API.md` until the next filesystem API and web viewer API
  versions: the released packages 0.5.0 and 0.4.0 carry or link them by name.

Checks, as CI ([ci.yml](.github/workflows/ci.yml)) runs them for the main workspace:

- Format: `cargo fmt --all -- --check`. In a deeply nested Windows checkout this can
  exceed the command-line length limit ("The filename or extension is too long"); run
  `cargo fmt -p <package> -- --check` per workspace package there instead.
- Clippy:
  `cargo clippy --workspace --all-targets --locked --features midnight-acceptance/acceptance -- -D warnings`.
  The feature makes Clippy check the opt-in
  [acceptance suite](docs/developer/acceptance.md) too.
- Tests: CI runs every workspace test target with
  `python -B scripts/ci-workspace-tests.py --keep-test-artifacts --shard libraries` and
  `--shard targets` in two jobs, in several Cargo invocations. Locally, run the same
  targets with `python -B scripts/ci-workspace-tests.py --keep-test-artifacts` (every
  gate), or all in one invocation with `cargo test --workspace --locked`.
- Source size: `pwsh scripts/check-source-size.ps1` on Windows (Windows PowerShell 5.1
  also works: `powershell -NoProfile -File scripts/check-source-size.ps1`) or
  `bash scripts/check-source-size.sh` on Linux. It checks the `.rs`, `.slint`, `.ps1`,
  `.sh`, `.bat`, `.py`, `.c` and `.h` files in the repository root (the build
  helpers included) and below `crates/`, `scripts/`, `plugins/` and the API/SDK
  workspaces; no extra interpreter is required.
