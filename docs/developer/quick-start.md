# Build, test and install a viewer plugin

This guide covers independent viewer [plugins](../glossary.md#plugin). To build,
validate and run the application itself, see [Build and run](../user-guide.md#build-and-run)
in the user guide. The messages a viewer exchanges with the host (sessions, requests,
events and models) are defined in the [viewer protocol reference](viewer-protocol.md).

Use Rust 1.99 or newer (the plugins' `rust-version`; the repository pins 1.99.1 in
`rust-toolchain.toml`) with the native target toolchain: MSVC Build Tools on
Windows x64, or a native C toolchain on Linux x64. A plugin consumes an exported
SDK bundle and its own dependencies; the application checkout is not a build
requirement. All local intermediate files should remain under `_build/`.
Review the [dependency policy](../dependency-policy.md) before adding libraries.

## Obtain the public SDK bundle

For API maintainers, from the repository root:

```powershell
cargo fetch --manifest-path api/Cargo.toml --locked
./api/scripts/package.ps1
```

```sh
cargo fetch --manifest-path api/Cargo.toml --locked
bash api/scripts/package.sh
```

The packager runs offline, hence the `cargo fetch` first. Use the printed
`_build/plugin-sdk-<timestamp>` directory; do not hardcode a timestamp from another
checkout. The bundle contains versioned API/SDK `.crate` archives, a local registry,
third-party vendor sources, `.cargo/config.toml`, the public C header and
`artifacts.json` with SHA-256 checksums and provenance. The registry includes API
0.1.0 through 0.2.1 and SDK 0.1.0 through 0.2.2. The current source bundle also
preserves the 0.2.3 build from main and includes the 0.2.4 release candidate.
Version 0.2.0 adds the optional [source coordinates](../../api/source-position.md) and
keeps ABI 1.0, SDK 0.2.1 removes the SDK's per-library instance count limit, SDK 0.2.2
adds `Viewer::shutdown` and stricter read-reply handling, and SDK 0.2.3 reports a panic
at an instance's entry point from every later call. SDK 0.2.4 releases a cancelled
read’s pending continuation while still tracking its reply (see the
[API README](../../api/README.md)). Packaging
does not publish to a remote registry. The `.invalid` registry URL is an offline
source identity, not a service to contact. Keep the entire bundle together when
relocating it between machines/operating systems.

An independent plugin declares its own workspace and lockfile, with version-only
public dependencies. The [tiny viewer](examples/tiny-viewer/) pins SDK 0.2.4 from
the bundle built above. The conformance job builds this example on Windows and Linux.
Plugins built on 0.1.0 and earlier 0.2 versions keep loading. When using an older
bundle, select the exact SDK version it contains. Here is a new plugin's
`my-viewer/Cargo.toml` in its own project folder.

```toml
# my-viewer/Cargo.toml
[workspace]
resolver = "2"

[package]
name = "my-viewer"
version = "0.1.0"
edition = "2024"
rust-version = "1.99"
publish = false

[lib]
crate-type = ["cdylib", "rlib"]

[dependencies]
midnight-plugin-sdk = { version = "=0.2.4", registry = "midnight" }

[profile.release]
overflow-checks = true
panic = "unwind"
```

The SDK reexports the API as `midnight_plugin_sdk::api`; add a direct versioned
`midnight-plugin-api` dependency only when useful. Never use a path to `api/`, a
source patch, application crates or another plugin. Do not confuse the SDK's own
maintenance path dependency with the version-only manifest inside its release.

Pass the bundle configuration explicitly with Cargo `--config`. Its relative
paths are designed for relocation. For a new project, generate `Cargo.lock` using
the bundle, then use `--locked --offline` for repeatable tests/builds. Preserve
that lockfile in the plugin project.

## Build an existing production plugin independently

Export/copy `plugins/midnight-viewer-basic/` to a directory outside the application
checkout and provide the SDK bundle separately. The commands of this section run from
that exported plugin directory, with the bundle in `../plugin-sdk` and an application
installation in `../app`. Replace these paths with your own private destinations;
installation must satisfy the [native trust rules](README.md#discovery-and-trust).

Windows (PowerShell):

```powershell
./scripts/ci.ps1 -SdkConfig ../plugin-sdk/.cargo/config.toml -BuildRoot _build
./scripts/build.ps1 -SdkConfig ../plugin-sdk/.cargo/config.toml -BuildRoot _build -OutputDirectory ../app/viewers/midnight-viewer-basic
```

Linux:

```sh
bash scripts/ci.sh ../plugin-sdk/.cargo/config.toml _build
bash scripts/build.sh ../plugin-sdk/.cargo/config.toml _build ../app/viewers/midnight-viewer-basic
```

The CI script runs formatting, independent plugin tests, strict all-target Clippy
and a debug native package build into `<BuildRoot>/package/midnight-viewer-basic`;
tests, lints and the package share one native-target dependency build. For an
optimized package pass `-Profile release` (PowerShell) or `release` as the fourth
argument (Linux) to the build script. Build scripts write the actual native target
and DLL/SO filename into the installed manifest, and replace the package's copy of
the plugin's notices. They replace only a `notices` directory that they generated
(marked by `notices/.midnight-generated`) or that lies below a `_build` directory,
and refuse any other existing one. They install only that package. They do not edit
application code or another plugin.

The [Source](../../plugins/midnight-viewer-source/README.md) and
[Markdown](../../plugins/midnight-viewer-markdown/README.md) plugins use the same
CI/build arguments. Their `prepare-sdk` helpers (`scripts/prepare-sdk.ps1` and
`scripts/prepare-sdk.py` in each plugin) generate a config under BuildRoot
that keeps the public registry and uses the normal Cargo cache for plugin-specific
dependencies. The API-only bundle vendor directory does not contain every parser
dependency. On an uncached machine, run `cargo fetch --locked --config GENERATED_CONFIG`
with permitted network access before the offline build. Linux preparation requires
Python 3.11+ for reading the SDK config.

For application maintainers building all six shipped viewer packages (basic,
source, Markdown, image, PDF and HTML) from the shared repository, the existing
orchestration helpers run from the repository root. The examples use the newest SDK
bundle that the packager wrote into `_build` (see
[Obtain the public SDK bundle](#obtain-the-public-sdk-bundle)) and install into the
release build output:

```powershell
$sdk = (Get-ChildItem -Directory -Path _build -Filter 'plugin-sdk-*' | Sort-Object Name | Select-Object -Last 1).FullName
$app = '_build/release'
./scripts/build-viewers.ps1 -Profile release -SdkConfig "$sdk/.cargo/config.toml" -AppDirectory $app -Test -Offline
```

```sh
sdk=$(ls -d _build/plugin-sdk-* | sort | tail -n 1)
app=_build/release
MIDNIGHT_TEST_VIEWERS=1 MIDNIGHT_VIEWERS_OFFLINE=1 bash scripts/build-viewers.sh release "$sdk/.cargo/config.toml" "$app"
```

Those helpers orchestrate independent builds; they do not make plugins members
of the application workspace. Omit the SDK argument to let the helper package
the local public API, and the application folder to install into the build output
(`_build/debug` or `_build/release`). `MIDNIGHT_VIEWER_SDK_CONFIG` can supply the SDK
through the environment, and `-WorkerSdkConfig` or `MIDNIGHT_IMAGE_VIEWER_SDK_CONFIG`
an existing worker SDK for the image and PDF viewers. Prefer an existing released
bundle for independent development.

## Manifest and installation

An example installed Windows package is:

```text
app/
  midnight-explorer.exe
  viewers/
    my-viewer/
      plugin.toml
      my_viewer.dll
      LICENSE
      third-party.md
      notices/...
```

Linux uses the native executable and `libmy_viewer.so`. A minimal manifest is:

```toml
schema_version = 1
id = "example.viewer.mine"
name = "My text viewer"
kind = "viewer"
version = "0.1.0"
entry_library = "my_viewer.dll"
target = "x86_64-pc-windows-msvc"
abi_major = 1
minimum_host_minor = 0
required_host_services = ["content.read.v1", "work.schedule.v1"]
models = ["text-page.v1"]
modes = ["text"]
extensions = ["mytext"]
priority = 0
description = "Displays files in my text format."
```

Set Linux `target` to `x86_64-unknown-linux-gnu` and `entry_library` to the actual
`.so` basename. ID and version must exactly equal `Viewer::ID`/`VERSION` in the
loaded descriptor. The entry name is one filename, not an absolute/relative path.
Use a unique stable ID and a dedicated package directory. Supply the licenses and
notices required by your distribution; the loader itself validates the manifest
and library rather than checking legal completeness.

| Field | Current discovery constraints |
| --- | --- |
| Whole manifest | UTF-8 TOML, at most 64 KiB; discovery inspects at most 256 directory entries under `viewers/` |
| `schema_version`, `kind` | Exactly `1`, `"viewer"` |
| `id` | Nonempty, at most 128 bytes; ASCII letters/digits, `.`, `-`, `_` |
| `name` | Optional short presentation name; at most 128 UTF-8 bytes, nonblank and without control characters |
| `version` / `description` | Version nonempty and at most 64 bytes; description at most 4096 bytes |
| `entry_library` | Nonempty basename, at most 255 bytes; no `/`, `\`, `:`, NUL, `.`/`..`, trailing dot or space |
| `target` | Exact running host target; Windows/Linux x64 are validated platforms |
| `abi_major` / `minimum_host_minor` | `1` / at most current host minor `0` |
| `required_host_services` | At most 16 entries; only `content.read.v1`, `work.schedule.v1` |
| `models` | 1–3 entries; `text-page.v1`, `binary-page.v1`, `document-blocks.v1` |
| `modes` | At most 4; `text`, `source`, `binary`, `document`; each needs its corresponding model |
| `extensions` | At most 512 entries; each at most 64 bytes, ASCII letters/digits or `_`, `-`, `+`; no leading dot |
| `priority` | Signed integer clamped by discovery to -1000 through 1000 |

`required_host_services`, description, modes, extensions and priority have
defaults. If modes are omitted, text/binary/document modes are derived from the
models; Source must be declared explicitly. An empty extension list plus Text mode
declares a generic fallback, so use format-specific extensions for a tutorial or
specialized plugin. Present unknown required services/models are refused.

`name` is separate from `description`: the Plugins list uses a short title, while
selected details explain supported formats/profiles. An omitted name keeps older
manifests valid and receives a readable fallback; descriptions are not promoted to
titles. The application may append viewer to a publisher title for consistency.
Neither text field changes descriptor identity, extension matching or priority.

Each viewer directory has exactly one transport manifest: native `plugin.toml`,
`image-viewer.json` or `web-viewer.json`. The matching host validates that package;
a web-only package is not a failed native viewer. Mixed transports and malformed
packages remain diagnostics. Discovery does not load or start their code.

Stop the application before replacing a package, install into its actual
executable-relative `viewers/` directory and restart. The plugin options dialog
shows discovered packages and refusal diagnostics. Merely copying into a source
checkout's `plugins/` directory does not install a plugin. Libraries remain loaded
until process exit, even after their last window closes.

## Minimal asynchronous example

The complete teaching package is [examples/tiny-viewer](examples/tiny-viewer/Cargo.toml),
with [source](examples/tiny-viewer/src/lib.rs) and
[manifest](examples/tiny-viewer/plugin.toml). Copy that directory to your own
workspace before building. Keep the supplied lockfile and use the public bundle
containing SDK 0.2.4.

Its `Viewer` implementation exports `midnight_plugin_entry_v1`, accepts one Text
session, decodes Open/Viewport requests, reads through `Context::read`, emits a
`TextPage` with exact anchors at UTF-8 scalar boundaries through `Context::send`, and
completes in the send continuation. It checks session/generation, read errors,
cancellation and logical close, handles output rejection, and owns no host pointer
or private thread. The source illustrates the actual API rather than placeholder
symbols or pseudocode.

From the copied example directory, with the SDK bundle in `../plugin-sdk` (the same
commands work on Windows and Linux):

```sh
cargo check --locked --offline --config ../plugin-sdk/.cargo/config.toml --target-dir _build/target
cargo clippy --locked --offline --all-targets --config ../plugin-sdk/.cargo/config.toml --target-dir _build/target -- -D warnings
cargo build --release --locked --offline --config ../plugin-sdk/.cargo/config.toml --target-dir _build/target
```

Install the resulting `midnight_viewer_tiny_example.dll` or `libmidnight_viewer_tiny_example.so`
and the example manifest into a dedicated private `viewers/tiny-example/`
directory. Update manifest target/library fields for Linux. After restarting the
application, open a UTF-8 file ending in `.tinytext` to exercise extension routing.

This example deliberately rejects backward viewports, searches, malformed UTF-8,
many control characters and seeks into a UTF-8 scalar. It reads at most 4096 bytes
at a time and respects the requested line limit. It does not provide BOM/UTF-16
decoding, normalized line endings, visible invalid-byte escapes, complete bidi
control handling, syntax styles or a seek index. These limitations are explicit
failures, not production capabilities. The independently tested Basic plugin is
the reference for robust general-purpose text handling. CI checks that the
example builds. Its runtime behaviour is outside the conformance checks.

## Test the independent contract

Keep format tests and API/service fixtures inside your plugin. Cover malformed
input, short reads without EOF, errors, cancellation, stale generations, source
offsets above 4 GiB, checked overflow, UTF-8/UTF-16 boundaries, exact anchors,
output pressure and shutdown with retained leases. Test bounded memory and the
combined wire-item budget ([protocol limits](viewer-protocol.md#limits)), not just
successful small-file rendering. Run the
same exported source project on Windows and Linux, with its own lockfile and no
application-source dependencies.

The [conformance fixture](../../plugins/viewer-conformance/README.md) demonstrates
loading the actual DLL/SO through C, including ownership, cancellation, late
replies, backpressure and panic containment. Do not install that test fixture as
a user-facing viewer. Its tests belong to its independent project; generic host
tests live in the application and do not own concrete plugin format tests.

For public API maintainers, from the repository root:

```text
cargo test --manifest-path api/Cargo.toml --workspace --locked
cargo clippy --manifest-path api/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo run --manifest-path api/Cargo.toml -p midnight-api-headergen --locked
```

Use `./api/scripts/check-abi.ps1` or `bash api/scripts/check-abi.sh` to compare C11
and Rust sizes, alignment and every public field offset. The header generator is
a maintainer tool; plugin consumers do not need application sources or cbindgen.
Avoid manually editing the generated header.

## Extending the public surface

A new parser or style mapping usually needs only a new independent viewer
package. A new semantic model, resource service or provider operation needs a
public API design, versioning, bounds, ownership rules and cross-language tests.
Declare only services/models the actual host supports. Preserve existing tags,
units and ABI prefixes; do not import an internal implementation to sidestep a
missing public capability. Follow [compatibility rules](abi-and-lifecycle.md#status-and-compatibility)
and keep [provider proposals](README.md#filesystemprovider-api-status) distinct
from today's shipped viewer protocol.
