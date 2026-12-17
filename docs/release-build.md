# Midnight Explorer release builds

The application package `midnight-explorer` builds `midnight-explorer.exe` on Windows
and `midnight-explorer` on Linux. Release output is `_build/release/midnight-explorer.exe`
or `_build/release/midnight-explorer`. Releases up to 0.5.0 named the executable
`me.exe` and `me`; the packager refuses a binary under any name but the current one.

Use **debug and test builds for ordinary development**. `build.bat` and `build.sh`
default to debug, producing `_build/debug/midnight-explorer.exe` or
`_build/debug/midnight-explorer`. For a focused host-code change, build only
`midnight-explorer` with Cargo, and rebuild plugins when their own code or API changes. Plugin trust and deployment requirements apply in debug
too. Build release for final integration and packaging or for a specific performance
comparison, not after every UI edit: fat [LTO](glossary.md#lto) (link-time
optimization across the whole program) and one code-generation unit trade build time
for the published binary.

OS baselines, runtime dependencies and build RAM and storage allowances are in the
[system requirements](system-requirements.md). Test a release on those baselines: a
successful build on a newer host does not prove compatibility with an older OS, glibc
or graphics driver.

## Release profile

The workspace release profile (`[profile.release]` in `Cargo.toml`):

- `opt-level = 3`, whole-program **fat LTO**, one code-generation unit and no
  incremental compilation;
- no debug information, stripped symbols and no debug assertions;
- integer overflow checks stay enabled, and `panic = "unwind"` keeps the backend's
  worker-panic reporting;
- the generated main-window bindings (`midnight-ui-bindings`) alone use
  `opt-level = "s"`; runtime services, renderers, text engines and the other
  application crates keep level 3. Build-time host tools keep Cargo's normal build
  overrides.

On Windows every binary links the C runtime statically: `-C target-feature=+crt-static`
under `[target.x86_64-pc-windows-msvc]` in the root `.cargo/config.toml` and in the
`.cargo/config.toml` of each plugin workspace that ships a Windows binary (also for a
plugin built on its own), `/MT` for the C and C++ code that `cc` and `cmake` build
scripts compile with it, and `-Db_vscrt=mt` for the image decoder's native dav1d
library. No executable or plugin then imports `VCRUNTIME140.dll` or another Visual C++
Redistributable DLL, so a clean Windows 10 or 11 computer runs them without that
redistributable; the Universal CRT they still use is part of Windows. The bundled FFmpeg
libraries and the HTML viewer's CEF files import no Visual C++ runtime either. A
`RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS` environment variable would replace the
configured flags, so no Windows build sets one; the release check below refuses a
package that imports the runtime.

Each independently built viewer, thumbnailer and filesystem plugin also strips its
release binaries. The Linux HTML packager verifies the pinned [CEF](glossary.md#cef)
(Chromium Embedded Framework) SDK and runs GNU `strip --strip-unneeded` on staged
copies of its four ELF binaries before writing the runtime inventory. The final ZIP
and tarball check rejects debug sidecars, embedded debug information and full symbol
tables across the application and its [workers](glossary.md#worker) (see also
[Release file checks](#release-file-checks)). Dynamic exports,
unwind data, build IDs and references to external PDBs support loading and
diagnostics and may be present in a release image.
The [0.6.0 payload checks](verification/2026-11-25-release-payload.md) record
the measured changes and native Chromium rendering results.

A same-source Windows comparison of this profile reduced the executable from 42,425,856 to
37,096,448 bytes (12.56%), with overlapping native resize and redraw timings across six
alternating runs per profile
([release optimization verification](verification/2026-11-07-release-optimization.md));
it was not repeated on Linux.

File integrity, bounds checks, native identity validation and explicit confirmation
are required behavior in every profile; there are no unsafe floating-point rewrites or
unchecked data-access shortcuts. The executable targets the platform's portable CPU
baseline. Do not set `target-cpu=native` globally: a redistributed binary would then
depend on the builder's processor. A machine-specific build for known hardware must be
labeled and tested separately. Profile-guided optimization (PGO) is not used; it would
need representative browsing, scrolling, search and operation workloads to train on.

References: [Cargo profile settings](https://doc.rust-lang.org/cargo/reference/profiles.html)
and the [Rust PGO workflow](https://doc.rust-lang.org/rustc/profile-guided-optimization.html).

## Building a release

1. Run `build.bat release` (Windows) or `./build.sh release` (Linux), which build with
   Cargo's `--release`.
   - Adding `--validate` also runs CI's tests for the platform and the installed smoke
     test of that release build
     ([full validation](developer/test-execution.md#full-validation)).
2. Smoke-test the executable in `_build/release/`.

The helpers build the host and its [authorization helper](glossary.md#elevated-listing-helper)
(`midnight-elevation`), then
the platform's native and network filesystem packages, the six viewer packages, both
thumbnail workers and the archive worker against the public APIs and SDKs, and stage
them in `filesystems/`, `viewers/` and `thumbnailers/` beside the executable. Every
module is required. The text, source and Markdown viewers and the filesystem libraries
use the native C ABI; the image and PDF viewers use the restricted worker protocol of
the separate worker SDK; the HTML viewer is a web-worker package with its CEF runtime
and Chromium's sandbox.

Direct Cargo builds compile only what they name. Build the modules separately with
`scripts/build-native-filesystem.ps1` or `.sh`, `scripts/build-network-filesystem.ps1`
or `.sh`, `scripts/build-viewers.ps1` or `.sh`,
`scripts/build-default-thumbnailers.ps1` or `.sh` and
`scripts/build-archive-filesystem.ps1` or `.sh`. Each rebuild replaces a package's
generated notices, and the thumbnail folder as a whole, so files of a dependency or
FFmpeg version that is no longer shipped never reach a deployment or archive. The
native helper's test and offline options are in the
[native filesystem build instructions](developer/native-filesystem-api.md#building-the-native-package);
the network helper has the same options, and the
[network filesystem plugin README](../plugins/midnight-filesystem-network/README.md)
covers its Linux system runtime. Both use the shared filesystem package helper, which
stages all inputs before it replaces an installed library. Each plugin has its own
lockfile, tests, release profile and third-party notices.

CI and full validation run the workspace tests in the debug test profile (the plugin
jobs use their own profiles) and, against a release build, the installed filesystem
smoke test. CI's `release` job builds the release host and helper, checks this run's
filesystem packages with `scripts/package-release.py validate-filesystems` and runs
that smoke test; it does not package or publish. The separate `release-packages`
workflow builds and checks the published files of a tagged release
([Release builds on GitHub](#release-builds-on-github)). Release builds take longer and
may use more RAM because of whole-program optimization.

### Build environment variables

The build helpers set what they need themselves. These variables let a caller supply
inputs or change a helper's behavior:

| Variable | Value | Effect |
| --- | --- | --- |
| `MIDNIGHT_ELEVATED_LISTING` | absolute path of the built `midnight-elevated-listing` (`.exe` on Windows) | `crates/midnight-explorer/build.rs` records that file's SHA-256 in the executable ([Authorization helper digest](#authorization-helper-digest)). Unset or empty: no digest is recorded. `build.bat`, `build.sh`, the `validate` host build and the CI release job set it. |
| `MIDNIGHT_FFMPEG_PREFIX` | a prebuilt FFmpeg 9.0.2 installation prefix (on Windows an MSVC build) | Used instead of building FFmpeg for the video thumbnail and playback workers. Windows builds require it; Linux builds the pinned FFmpeg when it is unset. Needs `MIDNIGHT_FFMPEG_SOURCE_ARCHIVE` and `LIBCLANG_PATH` too. |
| `MIDNIGHT_FFMPEG_SOURCE_ARCHIVE` | the FFmpeg 9.0.2 source archive | The corresponding source shipped with that prefix's libraries; refused unless it matches the pinned SHA-256. |
| `LIBCLANG_PATH` | libclang's library folder | Generates the FFmpeg bindings of the video workers. When it is unset, the Linux build searches `/usr/lib/llvm-*/lib`, the usual library folders and `llvm-config --libdir`. |
| `CEF_PATH` | on Linux, the root of a CEF SDK | Used instead of the downloaded CEF SDK after every file is checked against the pinned digests. On Windows it may name only the build's own verified `cef-sdk` folder. |
| `MIDNIGHT_HTML_TARGET_DIR` | Windows: an absolute drive path of plain folder names, such as `D:\mh` | Cargo target folder of the HTML viewer, short enough that CEF's objects stay below the 260-character MSVC path limit; inside the checkout it must be below `_build`. |
| `MIDNIGHT_VIEWER_SDK_CONFIG`, `MIDNIGHT_IMAGE_VIEWER_SDK_CONFIG`, `MIDNIGHT_HTML_SDK_CONFIG`, `MIDNIGHT_THUMBNAIL_SDK_CONFIG`, `MIDNIGHT_ARCHIVE_SDK_CONFIG` | path of a packaged public SDK bundle's Cargo configuration file | The viewer, image and PDF viewer, HTML viewer, thumbnail or archive build uses that bundle instead of packaging the public SDK, unless its own SDK argument is given. |
| `MIDNIGHT_VIEWERS_OFFLINE` | `1` | The viewer, thumbnail and archive builds run Cargo offline. |
| `MIDNIGHT_THUMBNAILERS_OFFLINE`, `MIDNIGHT_ARCHIVE_OFFLINE` | `1` | Only the thumbnail or only the archive build runs offline. |

The variables of the extracted-installation check are in
[Before publishing](#before-publishing).

### Build output and links

The build helpers in `scripts/`, the viewer plugins' build scripts, the image, PDF and
thumbnail plugins' Linux CI scripts, the archive worker's Linux build script, the image
decoder's native helpers (`plugins/image-decoder/native`), the release packager and the
test runners follow one rule for generated output:

- Output lies strictly below the checkout's own `_build`, recognized however a path
  spells the checkout, or, outside the checkout, below the first `_build` of a custom
  target directory. That `_build` and every folder below it must not be a link,
  junction or other reparse point; the checkout and the folders above it may be (links,
  a `subst` drive, hidden folders such as `AppData`).
- For a plugin's scripts, the plugin and the repository that holds it in `plugins/`
  are checkouts, so a plugin built on its own writes below its own `_build`; the image
  decoder's native helpers accept the repository's `_build` and any
  `plugins/NAME/_build`. The basic, Markdown and source viewers may install anywhere
  and use the rule only to decide whether notices without their marker may be
  replaced.
- An input folder that the caller names (a prebuilt FFmpeg prefix, `LIBCLANG_PATH`, a
  Linux `CEF_PATH`) may itself be a link or lie below links; nothing below it may be a
  link or `..`, except an FFmpeg prefix's versioned runtime library names, which must
  resolve inside it.
- The CEF and FFmpeg download caches must be plain folders inside the checkout, with no
  link from the checkout down, because a verified archive is opened again by path
  after its checksum is compared. In the image decoder's native helpers, nothing in a
  cached tool tree, the download folder or the extracted dav1d source may be a link;
  tool archives are verified in memory, and the dav1d archive is verified and extracted
  from the same bytes.

The scripts that do not follow this rule yet are listed as BUILD-05 in the
[implementation backlog](implementation-backlog.md).

### Files held by endpoint protection on Windows

On Windows, endpoint protection briefly holds files that were just written. While it
does, renaming them or a folder above them fails with access denied (5) or a sharing
(32) or lock (33) violation, and `File.Replace`, which writes the runtime registration
records, can report that it could not remove the replaced record (1175), leaving both
files unchanged. The build, packaging and registration scripts therefore retry renames
of their own fresh output for about 2 s with a short backoff, then fail with the first
error. This covers the CEF and FFmpeg downloads and stages, the FFmpeg build record
(`verified-build.json`), the image decoder's native tool and dav1d downloads and its
tool record, the thumbnail and HTML package swaps, the filesystem package files and the
runtime registration records. Publishing an extracted native tool folder waits up to
12.7 s instead, because it holds new executables, which Microsoft Defender's
first-sight cloud check can hold for up to 10 s. Other errors, including
`File.Replace`'s partial outcomes (1176, 1177), other platforms and deletions are never
retried. The thumbnail and HTML package swaps use one folder rename, which leaves
nothing behind when it is refused.

## Distribution archives

A release consists of a Windows x64 ZIP and a Linux x86-64 GNU/glibc tar.gz, from 0.6.1
on a Windows installer (MSI) made from that ZIP ([Windows installer](#windows-installer-msi)),
from 0.7.0 a `.deb`, an `.rpm` and an AppImage made from the tar.gz
([Linux packages](#linux-packages-deb-rpm-appimage)), plus a `SHA256SUMS` file and, from 0.5.1 on, its signature `SHA256SUMS.minisig`
([Signing the release](#signing-the-release)). Every release so far is a preview: [0.1.0](releases/0.1.0.md), [0.5.0](releases/0.5.0.md),
[0.5.1](releases/0.5.1.md), [0.5.2](releases/0.5.2.md), [0.5.3](releases/0.5.3.md),
[0.5.4](releases/0.5.4.md), [0.6.0](releases/0.6.0.md), [0.6.1](releases/0.6.1.md),
[0.6.2](releases/0.6.2.md), [0.6.3](releases/0.6.3.md), [0.6.4](releases/0.6.4.md),
[0.6.5](releases/0.6.5.md), [0.6.6](releases/0.6.6.md), [0.6.7](releases/0.6.7.md),
[0.7.0](releases/0.7.0.md), the first to offer `.deb`, `.rpm` and AppImage packages,
[0.7.1](releases/0.7.1.md), [0.7.2](releases/0.7.2.md), [0.7.3](releases/0.7.3.md),
[0.7.4](releases/0.7.4.md), [0.7.5](releases/0.7.5.md), [0.7.6](releases/0.7.6.md),
[0.7.7](releases/0.7.7.md), [0.7.8](releases/0.7.8.md), [0.7.9](releases/0.7.9.md),
[0.7.10](releases/0.7.10.md), [0.7.11](releases/0.7.11.md),
[0.7.12](releases/0.7.12.md),
[0.7.13](releases/0.7.13.md), [0.8.0](releases/0.8.0.md), [0.8.1](releases/0.8.1.md), [0.8.2](releases/0.8.2.md), [0.8.3](releases/0.8.3.md), [0.8.4](releases/0.8.4.md), [0.8.5](releases/0.8.5.md), [0.8.6](releases/0.8.6.md), the current one, and [0.8.7](releases/0.8.7.md), the next one. Linux archives
are built on Ubuntu 24.04; native Fedora, openSUSE and other desktop tests are pending
(PLAT-02). The Windows executable and the MSI are unsigned (REL-03): the checksums
establish download integrity, not code signing.

`scripts/package-release.py` packages an already built and tested executable with
Python 3.11 or later and its standard library. It neither builds nor publishes.

- All output must be below the checkout's own `_build` (see
  [Build output and links](#build-output-and-links)). It refuses an existing staging
  folder or archive.
- Every module input and the README version are validated before the staging folder is
  created, so a refused run leaves nothing that blocks the next attempt. The `--readme`
  file must begin with `Midnight Explorer VERSION ` for the workspace version and name
  the release's source, `https://github.com/TomasJelinek/me/tree/vVERSION`, and
  `--revision` must be the full 40-character Git revision.
- `--metadata` takes target-filtered Cargo metadata:
  `cargo metadata --locked --format-version 1 --filter-platform TARGET`. Its source
  paths must be readable on the packaging host.
- `--dependency-list` takes
  `cargo tree -p midnight-explorer --locked --target TARGET --edges normal,build --prefix none --format '{p}'`.
  This uses the application's actual dependency selection instead of the metadata's
  workspace-wide feature union, which can include unused renderers. Use the target and
  features of the binary build; both runtime and build dependency notices are kept.
- `--rust-docs` names the toolchain's `share/doc/rust` folder, for the Rust standard
  library's copyright notices.
- `--license-overrides packaging/licenses` supplies license files that a crate omits
  from its published source, from a `NAME-VERSION/` subfolder copied from the crate's
  recorded upstream Git commit with its source URLs and hashes (each subfolder's
  `SOURCE.md` records them; the package names it `source.md`). Missing notices fail
  packaging; never substitute another version's license.

The packager's tests run with `python -B -m unittest discover -s scripts/tests -v`, and
CI's `scripts-and-lint` job runs them on Windows and Linux.

Example after the Windows build and checks of 0.8.7, in PowerShell 7 at the repository
root with Python installed. `$sysroot` holds the toolchain's sysroot, whose
`share/doc/rust` folder `--rust-docs` names:

```powershell
$sysroot = (rustc --print sysroot)
cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc |
    Out-File -Encoding utf8 _build/windows-metadata.json
cargo tree -p midnight-explorer --locked --target x86_64-pc-windows-msvc `
    --edges 'normal,build' --prefix none --format '{p}' |
    Out-File -Encoding utf8 _build/windows-dependencies.txt
python -B scripts/package-release.py --binary _build/release/midnight-explorer.exe `
    --metadata _build/windows-metadata.json --target x86_64-pc-windows-msvc `
    --dependency-list _build/windows-dependencies.txt `
    --format zip --readme packaging/windows/README.txt `
    --revision (git rev-parse HEAD) --rust-docs "$sysroot/share/doc/rust" `
    --license-overrides packaging/licenses --output _build/releases/v0.8.7
```

For Linux, use the
Linux binary, metadata and target (`x86_64-unknown-linux-gnu`), `--format tar.gz`,
`--readme packaging/linux/README.txt` and
`--desktop-entry packaging/linux/io.github.TomasJelinek.MidnightExplorer.desktop`.
Archives set executables and folders to mode 0755 and other files to 0644, whatever
the staging permissions; tar ownership is uid/gid 0 with no user or group names. Keep
Windows and Linux build folders separate when they share one checkout.

An archive contains:

- the executable and `midnight-elevated-listing` (`.exe` on Windows) beside it;
- on Linux, `install-html-viewer-apparmor.sh` and, with `--desktop-entry`, the desktop
  entry;
- the program's license, the unmodified GNU GPL version 3 text from the repository's
  `LICENSE`: `LICENSE.txt` in the Windows ZIP, so that it opens on a double-click, and
  `LICENSE` in the Linux tar.gz;
- `README.txt` (run instructions, which must name the version and its source,
  `https://github.com/TomasJelinek/me/tree/v<version>`), the project's `README.md`
  and `SECURITY.md` as `readme.md` and `security.md`, `system-requirements.md`,
  `keyboard-shortcuts.md`, `feature-status.md`, `asset-provenance.md`,
  `theme-provenance.md` and the application icon;
- `BUILD-INFO.json` with the version, target, source revision, Rust version and the
  executable's SHA-256, and the manifests, file sizes and SHA-256 values of the
  authorization helper and every module ([BUILD-INFO.json](#build-infojson));
- `Cargo.lock`, the dependency inventory (`THIRD-PARTY.json` and `THIRD-PARTY.txt`)
  and the original license texts in `licenses.zip`, including the Rust standard
  library's and the adapted themes' ([licenses.zip](#licenseszip));
- the module folders `viewers/`, `filesystems/` and `thumbnailers/`.

The seven Markdown documents share the top level of the package. Links between
them use their packaged names. Links to other repository files open the source
revision recorded in `BUILD-INFO.json`. The original license texts stay unchanged.

Everything lies below one folder, `midnight-explorer-<version>-<target>/`, and the
archive is named after it. The update check installs only an archive with exactly
this layout whose `BUILD-INFO.json` matches its files
([Updates](developer/updates.md#trust)), so do not repack or rename it.

### licenses.zip

The third-party license texts ship as one ZIP beside the executable instead of a folder
of 650 to 850 files. `scripts/package-release.py` writes it so that the same inputs
always give the same bytes: the first entry is `MANIFEST.json`, stored uncompressed,
then every license file in name order, deflated at level 9, each with the time
1980-01-01 00:00 and plain file permissions (0644). Each component has one folder:
`<crate>-<version>/` for a Cargo package (its license and notice files at their paths
in the crate, Markdown names lowercased as below), `rust/` for the Rust standard
library and `themes/<author>/` for an adapted palette. The manifest maps each folder
to the component:

```json
{
 "format": 1,
 "components": [
  {"folder": "zip-9.9.0", "name": "zip", "version": "9.9.0", "license": "MIT",
   "files": ["zip-9.9.0/LICENSE"]}
 ]
}
```

Components are in folder order and every file the archive holds is listed exactly
once. The About dialog reads only the archive's central directory and this manifest
when its Licenses tab opens, and decompresses one component's files when a library is
opened ([third-party.md](third-party.md#distribution-notices)). The packager refuses
two inputs that would share an archive name.

`THIRD-PARTY.txt` stays a plain file and reproduces the text of every file named
`NOTICE*` among the collected notices (an Apache-2.0 NOTICE, or a NOTICES file such as
cfg_aliases'), so that attribution notices stay readable without opening the archive;
the archive keeps them as well. The program's own `LICENSE`, `THIRD-PARTY.json`,
`README.txt` and the plugin packages' own notices are not in the archive; each plugin
package has its own ([plugin licenses.zip](#plugin-licenseszip)).

### Plugin licenses.zip

A plugin package's license and notice texts are in its own folder's `notices/` or
`licenses/` folder: crate licenses, CEF's and FFmpeg's notices, fonts' and data's terms.
The plugin builds keep these folders, and a development build runs with them. A release
packs them instead: while `scripts/package-release.py` copies a package into
`viewers/<package>/`, `filesystems/<package>/` or `thumbnailers/`, it writes their files
into one `licenses.zip` in that folder, at their paths below the package
(`notices/zeta-1.0.0/LICENSE-MIT`), in the same reproducible form as the application's
archive but without a manifest. A release of 0.8.2's plugins ships about 90 plugin files
instead of 1,500.

Some files of those folders stay plain files at their paths:

- NOTICE files (any name with `notice`, such as hayro's `upstream-notice.md`), so that
  attribution notices stay readable without opening an archive, as the application's
  `THIRD-PARTY.txt` keeps its NOTICE texts readable;
- a worker's dependency inventory and readme (`THIRD-PARTY.txt`, `THIRD-PARTY.json` and
  `readme.md` in `thumbnailers/notices/<worker>/`), which name the texts in the archive;
- corresponding-source archives (`.tar.xz`, `.tar.gz`, `.tgz`, `.tar.bz2`, `.tar.zst`,
  `.zip`, `.7z`), such as FFmpeg's `ffmpeg-9.0.2.tar.xz`, which a ZIP would only wrap.

The build marker `notices/.midnight-generated` is left out. Nothing reads these
archives at run time; the hosts only check plugin folders for links and size, so a
release folder with fewer files is also faster to check. `BUILD-INFO.json` lists the
archive like any other file, and the HTML viewer's copy of `runtime-files.json` lists
`licenses.zip` instead of the files in it, so it still covers every file of the
package. The packager refuses, before it stages anything, a package with a
`licenses.zip` of its own beside these folders and two files whose names differ only
in case.

### BUILD-INFO.json

`scripts/package-release.py` writes `BUILD-INFO.json` at the top of the release folder:
one JSON object in UTF-8, indented, ending with a newline.

| Field | Type | Meaning | Example |
| --- | --- | --- | --- |
| `version` | string | The workspace version. | `"0.8.7"` |
| `target` | string | The Rust target of the build. | `"x86_64-pc-windows-msvc"` |
| `revision` | string | The packaged commit, the full 40-character Git revision. | |
| `profile` | string | Always `"release"`. | `"release"` |
| `rust` | string | The toolchain channel of `rust-toolchain.toml`. | `"1.99.1"` |
| `binary` | string | The executable's file name. | `"midnight-explorer.exe"` |
| `binary_sha256` | string | The executable's SHA-256, 64 lowercase hexadecimal digits. | |
| `authorization_helper` | [file record](#file-records) | `midnight-elevated-listing` (`.exe` on Windows). | |
| `viewer_plugins` | array of objects | One per viewer package: `id`, `version`, `target`, `package_sha256` and `files` ([file records](#file-records)); a worker viewer adds `kind` (`"image-viewer-worker"` or `"web-viewer-worker"`), `protocol`, `entry_executable` and `extensions`, a native viewer `abi_major`, `entry_library` and `models`. | |
| `filesystem_plugins` | array of objects | One per filesystem package: the fields of its package manifest plus `package_sha256` and `files`. | |
| `thumbnail_workers` | object | `providers` (the thumbnail providers' manifests), `target`, `package_sha256` and `files`. | |

#### File records

| Field | Type | Meaning |
| --- | --- | --- |
| `path` | string | The file's path in the release folder, with `/` separators, for example `"thumbnailers/avcodec-63.dll"`. |
| `bytes` | number | The file's size. |
| `sha256` | string | The file's SHA-256, 64 lowercase hexadecimal digits. |
| `executable` | boolean | Whether the archive gives the file mode 0755. |

A `package_sha256` is the SHA-256 of the package's file records written as compact
JSON with sorted keys.

The updater reads `version`, `target`, `binary` and `binary_sha256` and checks every
object anywhere in the file that has a `path` and a `sha256`, with its `bytes` where
given ([Updates, Trust](developer/updates.md#trust)). It refuses a `BUILD-INFO.json`
larger than 16 MiB. An MSI installs every file except `BUILD-INFO.json`
([Windows installer](#windows-installer-msi)).

### Module checks

The packager validates every module before copying it:

- All six viewer packages under `viewers/` (or `--viewers-root`): platform, native ABI,
  image-worker or web-worker protocol, code entry and package paths, and the HTML
  viewer's complete CEF runtime inventory. Plugin-owned notices stay inside each
  package.
- Exactly one native and one network filesystem provider and the `midnight.fs.archive`
  worker under `filesystems/` (or `--filesystems-root`): protocol, ABI, target,
  address encoding, capabilities, library entry and embedded notices. Network
  providers need host ABI 1.2 or later, opaque addresses and the activate, refresh and
  resolve-text capabilities. Library entries and archive worker executables stay
  distinct in `BUILD-INFO.json`.
- Both the image and the video thumbnail workers under `thumbnailers/` (or
  `--thumbnailers-root`), with the video playback worker, the bundled FFmpeg 9.0.2
  libraries and their corresponding source and build notices. The two platform decoder
  helpers (`midnight-thumbnail-video-system`, `midnight-video-playback-system`) are
  required on Windows; on Linux they are optional but must come as a pair.
  Viewer and filesystem packages carry their notices as `third-party.md`.
- The authorization helper must be a regular file beside the executable.

It rejects links (symbolic links, junctions and other reparse points), `..` and other
escaping paths inside module packages, crate license files and license overrides, and
missing notices. Folders above a package root, such as a linked Cargo home or Fedora
Silverblue's `/home`, may be links. Package hashes establish integrity, not publisher
authenticity. Native C ABI viewers and filesystem providers run with the application's
authority; image decoding also runs in the required restricted worker.

**Retry with authorization** uses the shipped `midnight-elevated-listing` only from a
folder that no other account can change. An executable that records the helper's digest
([Authorization helper digest](#authorization-helper-digest)) accepts the shipped helper
also in the user's own installation (the per-user MSI, a ZIP extracted into the
profile); one without it accepts only an installation that an administrator (Windows,
for example below `C:\Program Files`) or root (Linux, for example
`/opt/midnight-explorer`) made. Where the helper cannot be used, a denied folder's
message offers no retry and says why. Packages built before these checks used
the shipped helper from any folder; see
[the authorization helper](../SECURITY.md#directory-authorization-helper) for what
their users must replace or delete.

### Release file checks

Every file of a package passes two more checks: first the executable, the
authorization helper and every file of the module folders, before the staging folder
is created, and then every staged file, when the archive is written.

- **No Visual C++ runtime.** A PE file (`.exe`, `.dll` or any other file that starts
  with `MZ`) whose import or delay-load table names a Visual C++ runtime DLL is refused,
  with the file and the DLLs in the message: `vcruntime*`, `msvcp*` (`msvcp140_1.dll`,
  `msvcp140_atomic_wait.dll` and the other `msvcp140_*` libraries too), `msvcr*`,
  `concrt*`, `vccorlib*`, `vcomp*` and `vcamp*` with a version number, their debug
  builds, and `ucrtbased.dll`. Windows does not include them, so such a package would
  not start on a computer without the Visual C++ Redistributable. The Universal CRT
  (`ucrtbase.dll` and the `api-ms-win-crt-*` contracts) stays allowed: it is part of
  Windows 10 and later, the oldest Windows that a release supports. The statically linked
  build ([Release profile](#release-profile)) imports none of these DLLs.
- **Lowercase Markdown names.** A `.md` file whose name has an uppercase letter is
  refused. The packager copies the project's `README.md` and `SECURITY.md` as
  `readme.md` and `security.md` and every Markdown license or notice file in
  `licenses.zip` in lowercase with `-` for `_` (`LICENSE-APACHE.md` becomes
  `license-apache.md`), and the plugin package builders do the same for the plugins'
  `readme.md`, `third-party.md` and their `notices/` and `licenses/` folders. Other
  names keep their case (`README.txt`, `LICENSE`, `LICENSE.txt`, `THIRD-PARTY.txt`,
  `THIRD-PARTY.json`).

`scripts/package-msi.py` builds the MSI from the checked ZIP, so the MSI carries the
same files.

### Authorization helper digest

`crates/midnight-explorer/build.rs` records the SHA-256 of the file that the
`MIDNIGHT_ELEVATED_LISTING` environment variable names in the executable
(`MIDNIGHT_ELEVATED_LISTING_SHA256`), as the marked record
`MIDNIGHT_AUTHORIZATION_HELPER_SHA256=<digest>;`; unset, the record is empty. The helper
must be built before the executable that records it, so `build.bat`, `build.sh`, the
`validate` host build and the CI release job build only the helper first and then both
packages with the variable naming that helper. In PowerShell at the repository root:

```powershell
cargo build -p midnight-explorer -p midnight-elevation --bin midnight-elevated-listing --release --locked
$env:MIDNIGHT_ELEVATED_LISTING = (Resolve-Path _build\release\midnight-elevated-listing.exe).Path
cargo build -p midnight-explorer -p midnight-elevation --release --locked
```

Both runs select the same packages, so the helper and its dependencies keep their
features and are not rebuilt: the second run builds only the executable. The package must
then ship exactly that helper; a different one is refused at run time as altered (the
retry is not offered), never trusted. `scripts/package-release.py` refuses an executable
without a recorded digest or with one that differs from the packaged helper, and
`package-release.py check-authorization-helper --binary EXECUTABLE --target TARGET`
(run by the CI release job; a synopsis, with the executable's path and its Rust target
in place of the capitals) checks a build. The variable is not a run-time setting, and
a digest kept in a data file such as `BUILD-INFO.json` would not do: anything beside the
executable in a per-user installation can be changed by its user.

The public download page carries the official Slint attribution badge, and the
application keeps its AboutSlint widget. Midnight Explorer is GPL-3.0-or-later, so each
published release must have its corresponding source available: push the release tag
(`v<version>`) for the packaged commit before publishing the archives.

Releases are built, tagged and published in the development repository
(`TomasJelinek/fm`, where the workflows run), then copied with the tag and the
published files to the public repository
[TomasJelinek/me](https://github.com/TomasJelinek/me). From 0.8.4 the application's
update check reads only the public repository, and the packaged README files and the
MSI's Installed apps entry link to its source tree, so a release reaches users once it
is published there ([Updates](developer/updates.md#check)).

### Before publishing

1. Run `scripts/package-msi.py verify` on the MSI ([Windows installer](#windows-installer-msi)).
2. Unpack both archives.
3. Compare the unpacked executables' hashes with those of the tested artifacts.
4. Run the unpacked executables' filesystem and UI smoke checks.
5. Inspect the ELF requirements and the archive paths and permissions.
6. Check the workers' grant on the unpacked ZIP's `thumbnailers` folder, as the next
   steps describe.
   - A Windows ZIP carries no NTFS permissions, so the build scripts' read-and-execute
     grant for the workers' [AppContainer](glossary.md#appcontainer) on the FFmpeg
     libraries and playback helpers is not in it; the application adds it at run time
     in a private installation, one that no other account can change
     ([SECURITY.md](../SECURITY.md#the-workers-grant-on-installed-files)).
   - The unpacked folder must not name the workers' SID.
7. Set `MIDNIGHT_THUMBNAILERS_TEST_PACKAGE` to the unpacked ZIP's `thumbnailers` folder,
   for example after unpacking into `_build/release-check`:

   ```powershell
   Expand-Archive _build/releases/v0.8.7/midnight-explorer-0.8.7-x86_64-pc-windows-msvc.zip -DestinationPath _build/release-check
   $env:MIDNIGHT_THUMBNAILERS_TEST_PACKAGE = (Resolve-Path _build/release-check/midnight-explorer-0.8.7-x86_64-pc-windows-msvc/thumbnailers).Path
   ```

8. Set `HOST_TEST_INSTALL_ROOT` to a new private folder, as
   [Private installation root](developer/test-execution.md#private-installation-root)
   creates it (`scripts/validate.ps1` makes it the same way).
9. Run the two ignored tests, which copy the folder as an extraction does and start the
   video thumbnail helper and both playback helpers:

   ```powershell
   cargo test -p midnight-thumbnail-host --test integration extracted_installation -- --ignored
   cargo test -p midnight-media-host --test extracted_installation -- --ignored
   ```

10. Verify `SHA256SUMS` ([Signing the release](#signing-the-release)).

The `release-packages` workflow runs steps 1 to 9 on its runners for the files it builds
([Release builds on GitHub](#release-builds-on-github)); step 10 stays on the owner's
machine.

Do not include private preferences, caches, toolchains, PDBs or generated intermediate
objects.

### Windows installer (MSI)

`scripts/package-msi.py` turns the finished Windows ZIP into
`midnight-explorer-<version>-x86_64-pc-windows-msvc.msi` beside it. It runs on Windows
with Python 3.11 or later and needs nothing else: it writes the database with the
Windows Installer API (`msi.dll`) and the cabinet with `makecab.exe`, and checks it with
`expand.exe`, all part of Windows ([installer tooling decision](dependency-policy.md#current-decisions)).
It neither builds nor publishes. For 0.8.7, in PowerShell at the repository root:

```powershell
python -B scripts/package-msi.py build `
    --zip _build/releases/v0.8.7/midnight-explorer-0.8.7-x86_64-pc-windows-msvc.zip
python -B scripts/package-msi.py verify `
    --msi _build/releases/v0.8.7/midnight-explorer-0.8.7-x86_64-pc-windows-msvc.msi `
    --zip _build/releases/v0.8.7/midnight-explorer-0.8.7-x86_64-pc-windows-msvc.zip
```

`build` writes below the checkout's `_build` (`--output` names another folder there) and
refuses an existing MSI.

- **Single source:** the files come from the ZIP alone, so the MSI cannot drift from
  it. `build` first applies the ZIP's own checks: the archive name and the workspace
  version, one root folder, regular files with portable ASCII names (the database uses
  code page 1252) and paths of at most 160 characters (so that installed paths stay
  below Windows' 260-character limit), `BUILD-INFO.json` naming the version, target and executable, the
  executable's SHA-256, `README.txt` naming the version and its source, `LICENSE.txt`
  equal to the repository's `LICENSE`, the helper and the notices. The MSI then holds
  every file of the ZIP except `BUILD-INFO.json`: the application updates in place
  only a folder with that file ([Updates](developer/updates.md#staging)), and a folder
  that Windows Installer manages must be updated by a newer MSI instead.
- **Installation:** one dual-purpose package (Windows Installer's single package
  authoring: `ALLUSERS=2` with `MSIINSTALLPERUSER=1`; built from 0.6.2, whose MSI stops
  with error 2228 for lack of a `Signature` table, so 0.6.3's is the first that installs;
  0.6.1's MSI was per user only). Its first dialog, **ScopeDlg**, asks who can use the
  application:
  - **Just for me** (default): per user, without administrator rights or a UAC prompt,
    into `%LOCALAPPDATA%\Programs\Midnight Explorer (MSI)`, the 0.6.1 per-user MSI's
    folder. `%LOCALAPPDATA%\Programs\Midnight Explorer` is left to the application's
    own **Move to my profile…** copy, which the shared-installation notice offers
    ([Shared installations](user-guide.md#shared-installations)).
  - **For all users:** per machine into `C:\Program Files\Midnight Explorer (MSI)`;
    the Install button carries the UAC shield and Windows Installer asks for consent
    when installation starts. Not `C:\Program Files\Midnight Explorer`, which is left
    to an administrator's own copy of a build ([Build and run](user-guide.md#build-and-run)).
    The package sets no permissions, so the folder inherits Program Files' (only
    administrators can change it).

  The `INSTALLDIR` property follows the scope ([MSI properties](#msi-properties)):
  `Directory` puts it below
  `ProgramFiles64Folder`, and the property-setting action `SetUserInstallFolder` sets the
  per-user folder before `CostFinalize` when the installation is per user and no
  `INSTALLDIR` is given; the dialog's Install button sets `ALLUSERS=2`,
  `MSIINSTALLPERUSER` (`1` or empty) and `INSTALLDIR` (`[LocalAppDataFolder]Programs\...`
  or `[%ProgramW6432]\...`) for its choice, because the folder properties of the
  dialog's session do not change with the scope. Without the dialog,
  `msiexec /i <msi> /qn` installs per user and `msiexec /i <msi> /qn ALLUSERS=1` (or
  `MSIINSTALLPERUSER=""`) per machine from an elevated prompt (synopses: `<msi>` is the
  MSI's path); the dialog's Install
  overrides an `INSTALLDIR` from the command line. A Start menu shortcut **Midnight
  Explorer**, in the user's or the all-users Start menu, starts the executable in the
  folder where the left panel opens on a first start: per user the user's profile
  folder (`[%USERPROFILE]`), like the Desktop shortcut of `scripts/deploy-private.ps1`;
  for all users the Windows drive's root (`[WindowsVolume]`, for example `C:\`), which
  every account can open. A profile variable cannot serve all users: Windows Installer
  expands it when it creates the shortcut, so every account would start in the
  installing administrator's profile, and Windows refuses to start a shortcut whose
  start folder it cannot open. Add/Remove Programs (HKCU or HKLM, as Windows
  Installer chooses for the scope) shows the version, the publisher Tomas Jelinek, the
  Harvest Navigator icon (`assets/branding/midnight-explorer.ico`) and links to the
  repository, this release's source and the releases page; it offers Remove and
  Repair, not Change. Running the installed version's MSI again shows **MaintenanceDlg**
  (Repair or Remove). The other dialogs are the progress window (with a cancel
  question) and the closing messages for success, cancellation and failure; error
  messages use Windows Installer's own message box.
- **One scope at a time:** an upgrade finds only the installation of its own scope. A
  per-user installation therefore upgrades the 0.6.1/0.6.2 per-user MSI in place (same
  `UpgradeCode`). One version (one product code) is never installed in both scopes:
  Windows Installer treats a second install of it as maintenance of the installed copy.
  Copies of two versions in both scopes would register the same components at different
  paths (the component codes follow the files, not the scope), and removing one of them
  leaves its files, shortcut and key (CI saw this with 0.6.3, which installed the second
  copy). From 0.6.4 the package refuses a scope while the other scope has a copy:
  - **Detection:** `AppSearch`/`RegLocator` read the `RootFolder` value under
    `Software\Midnight Explorer Installer`, which every MSI of the product writes (0.6.1's
    per-user one included): in HKCU (`ME_USER_COPY`) and in HKLM (`ME_MACHINE_COPY`).
  - **Dialog:** the conflicting choice's Install button is disabled
    (`ControlCondition`), and a note says why: "Midnight Explorer is already installed
    for all users. Remove it in Settings > Apps > Installed apps before installing it
    just for you." (or the same for a per-user copy and For all users). With only an
    all-users copy present it preselects For all users.
  - **Without the dialog:** two launch conditions refuse with the same message (msiexec
    ends with 1603). They apply only in `InstallExecuteSequence`, which runs `AppSearch`
    too (a silent installation runs no UI sequence) and then the property-setting action
    `SetScopeRule`, which sets `ME_SCOPE_RULE`: the UI sequence evaluates the same
    launch conditions before ScopeDlg, still with the default per-user scope, and would
    otherwise refuse Just for me before For all users could be chosen. `ME_USER_COPY` and
    `ME_MACHINE_COPY` are secure custom properties, so the dialog's findings also reach
    an elevated installation.
  - **Not refused:** an upgrade in the same scope and the maintenance of the installed
    version (`Installed`: Repair, Remove, or its MSI run again).
  - **Limits:** only the installing account's per-user copy is seen (`AppSearch` reads
    its HKCU). The key that a removal by 0.6.3 or earlier left behind beside the other
    scope's copy counts as a copy until it is deleted
    ([Troubleshooting](troubleshooting.md#windows-the-installer-says-midnight-explorer-is-already-installed)).

  An extracted ZIP, the Move to my profile copy and an administrator's copy of a build use
  other folders.
- **Upgrades:** the `UpgradeCode` is fixed in the script and must never change. The
  product code follows from the version and the package code from the ZIP's SHA-256,
  so one ZIP always gives the same codes. A newer MSI removes the installed version
  completely before installing; an older one stops with "A newer version of Midnight
  Explorer is already installed". Running the installed version's MSI again offers
  Windows Installer's repair or remove. Windows Installer searches for the installed
  version once (`FindRelatedProducts`): with the dialogs in the UI sequence, before
  ScopeDlg, and then never in the execute sequence ("already done on client side", even
  for a UI sequence without that action); in a silent installation in the execute
  sequence. The search finds only copies of the installation context it runs in, per
  user by default, so where the only copy is an all-users one (ScopeDlg then preselects
  For all users and cannot install just for you) `SetMachineContext` sets `ALLUSERS=1`
  after `AppSearch` and before the UI sequence's search. Until 5 December 2026 it did
  not, and a newer MSI installed for all users through its dialogs left the older
  version installed beside it (found by CI's dialog test). Silent installations and the
  application's own updates (`msiexec /passive` with `ALLUSERS=1`) run no UI sequence and
  were not affected.
- **Nothing runs code:** there are no custom actions besides seven that set properties
  (the install location shown in Add/Remove Programs, the shortcut's start folder per
  user and for all users, the per-user `INSTALLDIR`, the dialog's preselected scope, the
  per-machine upgrade search beside an all-users copy and `ME_SCOPE_RULE`), no `Binary`
  table and no services; the refusals are launch conditions. Each folder is one component
  whose key path is a value under `Software\Midnight Explorer Installer` with registry
  root -1: HKCU per user, HKLM per machine ([Registry values](#registry-values)). That key
  and the installed folders, once empty, are removed on uninstall.
  Settings, caches and update downloads in `%LOCALAPPDATA%\Midnight Explorer` are never
  touched.
- **Updates:** the application swaps in place only a folder with `BUILD-INFO.json`,
  which the MSI leaves out. From 0.6.3, an MSI installation finds
  its installation through Windows Installer (the product of this `UpgradeCode` whose
  `InstallLocation`, set from `INSTALLDIR` by `SetInstallLocation`, is its folder, in
  the per-user or the per-machine context) and updates with the next release's MSI: the
  update dialog downloads `midnight-explorer-<version>-x86_64-pc-windows-msvc.msi`,
  checks it against its line in the signed `SHA256SUMS` and runs
  `msiexec /i <msi> /passive /norestart` with `ALLUSERS=2 MSIINSTALLPERUSER=1` (per
  user) or `ALLUSERS=1` (per machine, through UAC) and `INSTALLDIR` set to the copy's
  folder ([MSI installations](developer/updates.md#msi-installations)). The MSI therefore
  must keep its name, its `UpgradeCode`, `SetInstallLocation`, the `INSTALLDIR`
  property and its major upgrade, and its line must be in the signed `SHA256SUMS`
  ([Signing the release](#signing-the-release)); a release without it offers MSI installations the
  release page. No marker file is added: Windows Installer's own records identify the copy,
  also for a copy installed by 0.6.1. That version cannot run the hand-off itself; its
  users run a newer MSI once by hand. The first update through the hand-off is from an
  installed 0.6.3 to the release after it.
- **Not included:** code signing (REL-03) and
  permissions of its own. **Retry with authorization** works from either scope's copy
  when its executable records the helper's digest
  ([Authorization helper digest](#authorization-helper-digest)).
- **Checks:** `build` writes to a temporary name and keeps the MSI only after the same
  checks as `verify`: the summary information (x64, schema 500, compressed, no
  elevation for the default per-user installation, package code), only the expected
  tables, every table row (dialogs included) as the ZIP defines it, the dual-purpose
  rules (`ALLUSERS=2` and `MSIINSTALLPERUSER=1`, the fixed `UpgradeCode`, `INSTALLDIR`
  below `ProgramFiles64Folder` with the per-user folder action, key paths and registry
  values with root -1, no profile folder in `Directory`, shortcuts in
  `ProgramMenuFolder`, exactly the package's own folders removed on uninstall, the
  dialog's scope and folder events, property-setting custom actions only,
  `SetInstallLocation` recording `[INSTALLDIR]` as the install location, by which the
  application finds an installed copy, and one scope at a time: both searches, the
  disabled Install buttons, both launch conditions and `SetScopeRule` in the execute
  sequence only, after `AppSearch`; upgrades found in both sequences before the launch
  conditions and `MigrateFeatureStates`, and by the dialogs per machine beside an
  all-users copy alone: `SetMachineContext` between `AppSearch` and `FindRelatedProducts`,
  in the UI sequence only), the installed paths, and every file of the embedded
  cabinet, extracted with `expand.exe`, byte for byte against its ZIP entry. Both
  commands then run the UI sequence's actions before the first dialog in a session that
  installs nothing (a missing table stops a real installation there, as error 2228
  stopped 0.6.2's), and let Windows Installer itself evaluate the launch conditions for
  every way to choose a scope (the default, an empty `ALLUSERS`, `ALLUSERS=1`, For all
  users), every combination of copies found, in the UI and the execute sequence and in
  maintenance: only the execute sequence of a new installation may refuse, with its
  message, and only for the other scope's copy. An administrative installation of an MSI
  made from the 0.6.0 ZIP extracted every file unchanged
  ([MSI extraction verification](verification/2026-11-26-release-msi.md)), as did one of
  a dual-purpose stand-in, whose per-user costing resolved the per-user folders
  ([dual-scope MSI verification](verification/2026-11-26-dual-scope-msi.md)). Real
  installations run in CI ([MSI installation test](#msi-installation-test)).
- **Release notes:** describe the one MSI with both choices: Just for me (no
  administrator rights, `%LOCALAPPDATA%\Programs\Midnight Explorer (MSI)`, updates an
  installed per-user MSI) and For all users (administrator approval,
  `C:\Program Files\Midnight Explorer (MSI)`), one at a time: while one is installed, the
  other is refused until that copy is removed in Installed apps.
- The CI packaging tests check the payload rules and the database plan on
  Windows and Linux. On
  Windows, they build and verify an MSI of a small stand-in release. The `build-and-test`
  workflow does not package releases; the release MSI is built with its ZIP by the
  `release-packages` workflow ([Release builds on GitHub](#release-builds-on-github)),
  up to 0.8.1 on the owner's machine.

#### MSI properties

The properties that choose the installation, as the package defines them and as
`msiexec` accepts them on its command line:

| Property | Default in the package | Meaning |
| --- | --- | --- |
| `ALLUSERS` | `2` | With `MSIINSTALLPERUSER=1`: per user. `1` on the command line, or `2` with an empty `MSIINSTALLPERUSER`: per machine. With the dialogs and only an all-users copy, `SetMachineContext` sets `1` before the search for the installed version ([Upgrades](#windows-installer-msi)). |
| `MSIINSTALLPERUSER` | `1` | `1`: per user; empty (`MSIINSTALLPERUSER=""`): per machine. |
| `INSTALLDIR` | below `ProgramFiles64Folder`; per user `SetUserInstallFolder` sets `[LocalAppDataFolder]Programs\Midnight Explorer (MSI)\` | The installation folder. The update hand-off passes the installed copy's folder. |
| `ME_SCOPE` | `user` | The dialog's choice, `user` or `machine`; `SetMachineScope` preselects `machine` for a per-machine command line or when only an all-users copy exists. |
| `ME_USER_COPY`, `ME_MACHINE_COPY` | not set | Set by `AppSearch` when the `RootFolder` value exists in HKCU (`ME_USER_COPY`) or HKLM (`ME_MACHINE_COPY`): the other scope's copy disables the dialog's Install button and refuses the installation ([one scope at a time](#windows-installer-msi)). Secure custom properties. |
| `ME_SCOPE_RULE` | not set | Set to `1` by `SetScopeRule` in the execute sequence only, so that the launch conditions refuse the other scope there and not before the dialog. |
| `MESTARTFOLDER` | (none) | The Start menu shortcut's start folder: `SetShortcutWorkingFolder` sets it to `[%USERPROFILE]` per user, `SetMachineShortcutWorkingFolder` to `[WindowsVolume]` for all users. |
| `ARPINSTALLLOCATION` | set by `SetInstallLocation` to `[INSTALLDIR]` | Windows Installer's `InstallLocation`, by which the application finds an MSI installation. |
| `UpgradeCode` | `{DDF2A2BA-6901-484C-97B2-4EF662BF5E72}` | Fixed for every MSI of the product. |
| `ProductCode`, `ProductVersion` | derived from the version | One product code per version. |
| `ARPNOMODIFY` | `1` | Add/Remove Programs offers Remove and Repair, not Change. |

#### Registry values

Under `Software\Midnight Explorer Installer`, in HKCU per user and HKLM per machine
(registry root -1), each value is a DWORD `1` that serves as a component's key path:

| Value | Component |
| --- | --- |
| `RootFolder` | The installation folder; `AppSearch` finds an installed copy of either scope by it. |
| one value per subfolder, named after its component | That subfolder. |
| `StartMenuShortcut` | The Start menu shortcut. |

#### MSI installation test

CI installs the MSI for real on disposable hosted Windows runners (administrators) with
`scripts/test-msi-install.py`. The Windows leg of the `release` job builds and validates
it after the release build and this run's plugin packages (commands 1 to 3) and hands
the ZIP and the prepared work folder to the `msi-install` job (artifact
`msi-test-windows`). The `msi-published` job verifies and groups the published MSIs
while the release builds (command 4). Its `msi-published-windows` artifact holds the
newest MSI of each generation, the full generation list and the signed checksums.
Each `msi-install` matrix leg checks the prepared files against the
manifest paths and installs on its own runner. The `scopes` leg runs command 5 with
`--scenario scopes --ui-smoke` (items 1 to 8 and 10), the five `previous` legs download
the verified published fixtures and run command 5 with `--scenario previous --shard`
(`1/5` to `5/5`, items 1, 9 and 10), and the `ui` leg runs command 6.

1. `stand-in` writes a release-shaped ZIP.
   - It holds the job's release `midnight-explorer.exe` and
     `midnight-elevated-listing.exe` and its viewer and filesystem packages, with
     stand-in notices and no thumbnailers: CI does not build the full release.
   - It passes the checks of `package-release.py`'s layout that `package-msi.py`
     applies.
2. `prepare` builds the MSI of that ZIP and of a copy versioned 0.0.1 in parallel
   processes. The copy has the same files with the README and `BUILD-INFO.json` rewritten.
3. `ice` runs the Windows SDK's Internal Consistency Evaluators
   ([ICE](glossary.md#ice) rules, `darice.cub`; see the
   [dependency policy](dependency-policy.md#current-decisions)).
   - Errors beyond the recorded findings fail the job.
   - Recorded (REL-05): ICE03 for every column, as the package has no `_Validation`
     table; ICE20 for the missing `FilesInUse` dialog, `ErrorDialog` property and
     `AdminUISequence` closing dialogs; ICE57 for the `StartMenuShortcut` component
     (per-user data, scope-dependent key path).
4. `previous` downloads the published MSIs older than the workspace version (0.8.2,
   0.8.3, 0.8.4, 0.8.5 and 0.8.6 for 0.8.7; the releases before 0.8.2 were removed from GitHub on 12 December
   2026), six at a time, and checks each against its release's signed
   `SHA256SUMS`. It then groups them into generations in `generations.json`: MSIs whose
   tables are the same once the rows generated for each payload file and folder, the
   `ProductCode` and the version itself are left out were built by the same
   `package-msi.py`, and install and upgrade alike (the earlier copy is removed whole
   before the new one is installed). Up to 0.8.1 there were five: 0.6.1, 0.6.2, 0.6.3,
   0.6.4 to 0.7.5, and 0.7.6 to 0.8.1. A change to the package's tables starts a new
   generation by itself.
   CI passes `--representatives-only` to discard the other MSI files after verification
   and grouping. The ordinary `previous` command keeps every downloaded MSI.
5. `run --disposable-machine --scenario scopes --scenario previous --ui-smoke` (CI
   runs each scenario in a leg of its own) installs with `msiexec /qn /l*v`:
   1. It refuses to start when any product with the MSI's `UpgradeCode`, either install
      folder, shortcut or registry key exists, and writes a marker in
      `%LOCALAPPDATA%\Midnight Explorer`.
   2. It takes **Just for me** (`ALLUSERS=2 MSIINSTALLPERUSER=1`) first, then **For all
      users** (`ALLUSERS=1`), and in each scope runs items 3 to 7, beginning with an
      installation of 0.0.1.
   3. With 0.0.1 installed it installs the release in the other scope, which must be
      refused (exit 1603 and the other scope's "is already installed" message); 0.0.1
      must still be installed and nothing of the other scope present (one scope at a
      time, in both directions).
   4. It upgrades 0.0.1 to the release, which removes 0.0.1.
   5. It installs 0.0.1 again, which must be refused (exit 1603 and the "A newer
      version" message).
   6. It starts the installed `midnight-explorer.exe --smoke-test`, which must report a
      private installation, and `--ui-smoke-test --software`.
   7. It deletes the executable, `README.txt` and the deepest file and repairs the
      installation (`/fomus`). A file that another process still has open (the program
      that has just exited, or an antivirus scan of it) is deleted once released, waiting
      at most 30 s.
   8. It removes each scope's installation before the next is installed, leaving no
      files, folders, shortcut, key or entry.
   9. It installs the newest published MSI of each generation (per user), checks that the
      release for all users is refused beside it with the published copy unchanged, then
      upgrades it in place with the release (per user) and removes it. `--shard i/n`
      takes every n-th of those MSIs from the i-th, so that runners can share them.
   10. It checks that the marker survived every removal and that nothing stays
       installed.
6. `run --scenario ui` installs through the dialogs.
   - In each scope it installs 0.0.1 with `msiexec /qn`, then
     `scripts/msi-ui-install.ps1 -Expect refuse` starts the release's `msiexec /i`
     with its full UI and chooses the other scope in ScopeDlg: its Install button must
     be disabled and the "is already installed" note shown; it presses Cancel and
     Finish, and msiexec must end cancelled (1602) with 0.0.1 unchanged.
   - Then the script chooses the same scope, presses the Install button that the
     choice shows and Finish, which upgrades 0.0.1; the same checks follow, then
     removal.
   - The script finds the dialogs' controls by their windows (class, button style and
     text without the access key's `&`) and presses them with the notification that a
     click sends (`scripts/msi-dialogs.ps1`). Windows PowerShell's UI Automation shows
     every control of a Windows Installer dialog as a pane, without a radio button,
     button or text type, so the earlier search by control type never matched: in
     every CI run up to 0.7.6 ScopeDlg was shown, but its "For all users" choice was
     not found within the 300 seconds. The script's tests drive the real ScopeDlg of a
     stand-in MSI in a Windows Installer session that installs nothing. The first CI
     run with it (5 December 2026) passed both refusals and the per-user upgrade
     through the dialogs, and found that the all-users upgrade kept 0.0.1
     ([Upgrades](#windows-installer-msi)); a search in the execute sequence only then
     lost the per-user upgrade, because Windows Installer skips that search whenever the
     dialogs ran.
   - The `ui` leg remains non-blocking (`continue-on-error`). It passed on the
     hosted runners for [0.8.2](verification/2026-12-11-release-0.8.2.md#builds-and-packages).

After every installation, `run` checks:

- Windows Installer's record of the scope and version;
- every installed file against the ZIP (byte for byte, nothing extra);
- the `Software\Midnight Explorer Installer` values in HKCU or HKLM;
- the Start menu shortcut's target and start folder (the user's profile, or the Windows
  drive's root for all users);
- the Installed apps entry (name, version, publisher, install location and existing
  icon);
- for all users, the folder's permissions: they may grant changes only to SYSTEM,
  Administrators, TrustedInstaller and CREATOR OWNER or what Program Files itself
  grants.

The logs of every `msiexec` run (and a screenshot of a UI failure) are uploaded as
the `msi-install-logs-<scenario>-<shard>` artifact of each leg. `run --dry-run` prints the plan anywhere without
changing anything; never run the test without `--dry-run` on a machine whose
installation or settings matter. Not covered: the UAC prompt (the runner is already
elevated), a second account starting the all-users copy, **Retry with authorization**,
the thumbnailers and HTML viewer that a real release ZIP adds, and a ZIP made by
`package-release.py` itself.

### Linux packages (.deb, .rpm, AppImage)

`scripts/package-linux.py build` turns the finished Linux tar.gz into packages with
the archive's name and their own suffix. It builds the first three formats by default.

| File | Installs | For |
| --- | --- | --- |
| `midnight-explorer-<version>-x86_64-unknown-linux-gnu.deb` | `/opt/midnight-explorer` with `apt` | Ubuntu 24.04+, Mint 22+, Debian 13 |
| `midnight-explorer-<version>-x86_64-unknown-linux-gnu.rpm` | `/opt/midnight-explorer` with `dnf` or `zypper` | Fedora 44+, openSUSE Leap 16 / Tumbleweed |
| `midnight-explorer-<version>-x86_64-unknown-linux-gnu.AppImage` | nothing: one file that runs where it is | any glibc 2.39+ desktop with the runtime libraries |
| `midnight-explorer-<version>-appimage-runtime-source.tar` | — | the AppImage runtime's corresponding source and notices |
| `midnight-explorer-<version>-x86_64-unknown-linux-gnu.snap` | local install with `snapd` | a compatible x86-64 Linux desktop with the runtime libraries ([Snap package](#snap-package)) |

The names keep the project's scheme rather than the distributions' (`name_version_amd64.deb`,
`name-version-release.x86_64.rpm`), so that one sorted `SHA256SUMS` lists every download of
a release by the same prefix. The package managers do not read the file name.

It runs with Python 3.11 or later and needs, besides the standard library, `rpmbuild`
for the `.rpm` (`rpm-build` on Fedora, the `rpm` package on Ubuntu, or a container:
`--rpmbuild docker:fedora:44` runs it in a throwaway Fedora container with docker) and
`mksquashfs` 4.6 or later (`squashfs-tools`) for the AppImage. The `.deb` is written by
the script itself. `desktop-file-validate` and `appstreamcli`, where installed, check the
desktop entry and the AppStream metadata. For 0.8.7, on Linux at the repository root:

```sh
python3 -B scripts/package-linux.py build \
    --archive _build/releases/v0.8.7/midnight-explorer-0.8.7-x86_64-unknown-linux-gnu.tar.gz \
    --formats deb,rpm,appimage
python3 -B scripts/test-linux-packages.py \
    --deb _build/releases/v0.8.7/midnight-explorer-0.8.7-x86_64-unknown-linux-gnu.deb \
    --rpm _build/releases/v0.8.7/midnight-explorer-0.8.7-x86_64-unknown-linux-gnu.rpm \
    --appimage _build/releases/v0.8.7/midnight-explorer-0.8.7-x86_64-unknown-linux-gnu.AppImage
```

`--formats` takes any of `deb`, `rpm`, `appimage` and `snap`. `--output` selects another
folder below `_build`. The script refuses an existing package and removes its work
folder (`linux-packages-<version>.work`) unless `--keep-work` is given.

- **Single source:** every application file comes from the tar.gz. The script extracts it
  refusing anything but the packager's layout (one root folder named after the archive,
  folders 0755, regular files 0755 or 0644, portable names, no links), checks
  `BUILD-INFO.json` (version, target, executable and every file record's size and
  SHA-256), the executable's [recorded helper digest](#authorization-helper-digest)
  against the helper, and every module with `package-release.py`'s
  `validate_runtime_installation`. The version comes from the archive; a pre-release
  `X.Y.Z-rc.N` becomes `X.Y.Z~rc.N`, which Debian and RPM sort before `X.Y.Z`.
- **The .deb and .rpm** install the release folder, without `BUILD-INFO.json`, as
  `/opt/midnight-explorer`, owned by root with folders 0755, executables 0755 and other
  files 0644, so that **Retry with authorization** accepts the shipped helper there
  ([SECURITY.md](../SECURITY.md#helper-checks-on-linux): root-owned, not group- or
  other-writable, no links, not nosuid) and the plugins load from a
  [private installation](user-guide.md#shared-installations). Beside it: the command
  link `/usr/bin/midnight-explorer`, the desktop entry
  `/usr/share/applications/io.github.TomasJelinek.MidnightExplorer.desktop` (the
  archive's, `Exec=midnight-explorer`), the icon in
  `/usr/share/icons/hicolor/256x256/apps/`, the AppStream metadata
  `/usr/share/metainfo/io.github.TomasJelinek.MidnightExplorer.metainfo.xml`
  (`packaging/linux/`, with the release's version and date added) and
  `/usr/share/doc/midnight-explorer/` with `copyright` and the archive's
  `BUILD-INFO.json`. No maintainer scripts: the distributions' own file triggers
  (desktop-file-utils, the hicolor icon cache) update their caches.
- **Dependencies:** the runtime packages that `scripts/setup-linux.sh` installs to run
  the application, as Debian package names (with the pre-`t64` name as an alternative)
  and as RPM soname capabilities, plus polkit's `pkexec` (`pkexec | policykit-1`;
  `/usr/bin/pkexec`), `xdg-utils` and, for the RPM, `hicolor-icon-theme`; recommended:
  the GVfs SMB backends and `wsdd` for Network Neighborhood. A test keeps these lists
  equal to `setup-linux.sh`'s. The script also reads the `DT_NEEDED` and version needs
  of every ELF file in the payload: the newest `GLIBC_` version becomes
  `libc6 (>= X)` and `libc.so.6(GLIBC_X)(64bit)`, and a library outside the payload
  without a declared package stops packaging, so a new link dependency cannot go
  unnoticed. The RPM turns off automatic dependencies and provides
  (`AutoReqProv: no`): the bundled CEF, FFmpeg and plugin libraries are private and
  must not satisfy other packages' requirements. It also turns off every post-install
  rewrite (stripping, debug packages, build-id links, shebang mangling), so the files
  keep the hashes of `BUILD-INFO.json` and CEF's `runtime-files.json`.
- **AppImage:** an AppDir with the release folder in `opt/midnight-explorer`, `AppRun` a
  link to the executable, the desktop entry, icon and metadata at the AppDir's root and
  in `usr/share`, packed with `mksquashfs` (zstd, root-owned, the archive's
  `BUILD-INFO.json` time for every entry) and prefixed with the pinned AppImage type 2
  runtime ([third-party](third-party.md#native-libraries-runtimes-and-data-outside-cargo)),
  which the script downloads into `.tools/appimage/` and checks against its SHA-256
  at every use. It holds the complete application with its plugins, CEF and FFmpeg, and
  needs only the same system libraries as the archive. It omits
  `midnight-elevated-listing` and `install-html-viewer-apparmor.sh`: the runtime mounts
  the image `nosuid` below a world-writable temporary folder that changes at every start,
  where neither the authorization helper nor an AppArmor profile for a fixed path can be
  trusted. The runtime statically links libfuse (LGPL-2.1), so the script also writes
  `midnight-explorer-<version>-appimage-runtime-source.tar` with the runtime's
  source, libfuse and squashfuse (pinned SHA-256 values) and their notices
  (`packaging/linux/appimage-runtime/source.md`); publish it whenever the AppImage is
  published.
- **Package marker:** each package puts `package-manager.json`
  (`{"schema": 1, "manager": "deb" | "rpm" | "appimage" | "snap", "package": ..., "version": ...}`)
  beside the executable. The updater then neither updates that copy nor creates its
  `.update` work folder there, also when root runs it. Install a new package through
  its package manager or replace the AppImage file ([Updates](developer/updates.md)).
  snapd registers the Snap launcher. An AppImage registers its file (`$APPIMAGE`).
- **Reproducible `.deb`, `.rpm` and AppImage builds:** file times are the archive's `BUILD-INFO.json` time (or
  `SOURCE_DATE_EPOCH`), owners are root and entries are sorted; rpmbuild (build time,
  host name, file times) and mksquashfs take the same time. Two runs on one archive gave
  byte-identical `.deb`, `.rpm` (same rpmbuild image), AppImage and source bundle.
- The Linux packaging tests run without root and check archive validation,
  the file list, modes and owners, the marker, the ELF scan,
  the dependency lists against `setup-linux.sh`, the spec, a written `.deb` read back
  (and with `dpkg-deb --info` and `--contents` where installed), the runtime download
  check, the source bundle and Snap metadata and contents. `scripts/test-linux-packages.py`
  checks the `.deb`, `.rpm` and AppImage in
  throwaway containers (docker or podman; default images `ubuntu:24.04` and `fedora:44`):
  apt or dnf installs the package with its dependencies, the installation must be
  root-owned with no group- or other-writable object or link, every ELF file must find
  its libraries (`ldd`), `rpm -V` must pass, `midnight-explorer --smoke-test` runs as an
  ordinary user, and removing the package must leave nothing. The AppImage is extracted
  and run with `--appimage-extract-and-run --smoke-test` (no FUSE in a container) on
  Ubuntu with the declared runtime packages. It never installs anything on the host.
- **CI:** the `linux-packages` workflow (run by hand with a release tag) downloads that
  release's Linux archive, checks it against the release's signed `SHA256SUMS`, builds
  all four formats and uploads them as the `linux-packages-<version>` artifact with
  their `SHA256SUMS` lines. The `.deb`, `.rpm` and AppImage have installation and start
  checks through `scripts/test-linux-packages.py` on the hosted runner's images. The
  published packages are built with the archive, up to 0.8.1 on the owner's machine and
  after it by the `release-packages` workflow
  ([Release builds on GitHub](#release-builds-on-github)), and signed with it on the
  owner's machine (below). The `linux-packages` workflow's `.deb` should have the
  published checksum (the `.rpm` and the AppImage may differ with another rpmbuild or
  mksquashfs version).

#### Snap package

Select `--formats snap` to build an unsigned local Snap from the same validated release
archive. The builder uses the distribution's `snap pack` from snapd and `mksquashfs`.
The package gives the desktop launcher the **Midnight Explorer** name and existing
application icon. Its metadata includes the title and icon for a Store listing.

```sh
python3 -B scripts/package-linux.py build \
    --archive _build/releases/v0.7.0/midnight-explorer-0.7.0-x86_64-unknown-linux-gnu.tar.gz \
    --formats snap
sudo snap install --dangerous --classic \
    _build/releases/v0.7.0/midnight-explorer-0.7.0-x86_64-unknown-linux-gnu.snap
snap run midnight-explorer
```

The Snap uses classic confinement with base `core24` and the host's runtime libraries.
Install the prerequisites listed under
[Runtime software](system-requirements.md#runtime-software) for the Linux archive.
Classic confinement preserves access to user files and the `openat2` system call used
by file operations. Strict confinement blocks that call in the
[snapd seccomp policy](https://github.com/canonical/snapd/blob/master/interfaces/seccomp/template.go).
The package omits the authorization helper, Chromium HTML viewer and its AppArmor installer.

The build produces a local artifact. A Snap Store listing requires a separate upload
and approval for classic confinement. Store reviewers have
[declined classic confinement for file managers](https://forum.snapcraft.io/t/requesting-classic-confinement-ls-go/37338/6).

### Release builds on GitHub

From the release after 0.8.1, GitHub Actions builds the published files and only
`SHA256SUMS` is written and signed on the owner's machine. Releases up to 0.8.1 were
built there as the sections above describe. The `release-packages` workflow
(`.github/workflows/release-packages.yml`) runs when a `v*` tag is pushed, or by hand
(`workflow_dispatch`) with a tag, branch or commit as its `ref`. It has no secrets and
only read access to the repository: it neither signs nor publishes. Its release builds
are the local actions `windows-release-build` and `linux-release-build`
(`.github/actions/`), which the `acceptance` workflow
([acceptance suite on GitHub](developer/acceptance.md#on-github)) uses too, so a
candidate can be tested end to end from the same build first.

1. **`source`** resolves the ref to its full revision and reads the workspace version
   from `Cargo.toml`. A tag must be `v<version>` of the commit it names. Every later job
   checks out that revision.
2. **`windows`** (`windows-2025`, the Visual Studio 2026 image):
   - It selects the MSVC 14.44 tools (`vcvarsall.bat x64 -vcvars_ver=14.44`;
     `MSVC_TOOLSET` in the workflow) for every later step, so Cargo, `cc`, CMake and Meson
     use them. It stops when the image lacks them or selects others.
   - `scripts/build-ffmpeg-msvc.py` builds the FFmpeg 9.0.2 MSVC prefix:
     - it downloads the source archive, its signature and the release key into
       `.tools/media-native/` (or reuses them there);
     - it checks the pinned SHA-256 and the signature with `gpg` (Git for Windows' copy on
       the runner);
     - it runs `scripts/build-media-ffmpeg.sh … msvc` in MSYS2's bash (`C:\msys64`, with
       `make` and `diffutils`), with MSVC's tools ahead of MSYS2's on `PATH` so that
       MSVC's `link.exe` wins over coreutils' `link`;
     - it checks the prefix as `prepare-thumbnail-ffmpeg.py` checks any prefix, and
       records the recipe (source, script, options, MSVC tools version) and the files'
       hashes in `verified-build.json`. A prefix whose recipe and hashes still match is
       reused.

     The owner can run the same script on their machine from a developer prompt of MSVC
     14.44 with Git's `usr\bin` on `PATH` for `gpg`:
     `python -B scripts/build-ffmpeg-msvc.py --build-root D:\path\to\checkout\_build\ffmpeg-msvc`.
     It prints the prefix and source archive for `MIDNIGHT_FFMPEG_PREFIX` and
     `MIDNIGHT_FFMPEG_SOURCE_ARCHIVE`.
   - It runs the commands of `build.bat release` without the private deployment at its
     end, with LLVM's `libclang` (`C:\Program Files\LLVM\bin`). Then come
     `package-release.py validate-runtime` and `check-authorization-helper`.
   - It packages the ZIP and builds the MSI with the commands of the examples above, and
     runs `package-msi.py verify`.
   - `scripts/release-build-artifact.py check-archive` checks the ZIP:
     - one root folder, no links, no debug or intermediate files (`.pdb`, `.ilk`, `.obj`,
       `.exp`, `.debug` and others);
     - every file record of `BUILD-INFO.json` matches its file;
     - the executable and the helper are byte-identical to the tested build in
       `_build/release`.
   - The ZIP is unpacked into a new folder in the runner's profile, a private
     installation on NTFS (the work drive may be ReFS). There it runs
     [Before publishing](#before-publishing) steps 6 to 9: no AppContainer SID in the
     `thumbnailers` folder, then both `extracted_installation` tests. Then the unpacked
     executable's `--smoke-test` and `--ui-smoke-test --software` must exit 0.
3. **`linux`** (`ubuntu-24.04`):
   - `scripts/setup-linux.sh --install`, then `./build.sh release`, which builds FFmpeg
     from its verified source with the image's compiler. Then come `validate-runtime`
     and `check-authorization-helper`.
   - It packages the tar.gz with the desktop entry, then the `.deb`, `.rpm`, AppImage and
     runtime source tar with `package-linux.py build --formats deb,rpm,appimage`.
   - `check-archive` checks the tar.gz as it checks the ZIP. It also requires owners 0/0
     without names, folders 0755, files 0755 or 0644, and the mode that each file
     record's `executable` names.
   - The unpacked executable's `--smoke-test` and its `--ui-smoke-test --software` (under
     Xvfb) must exit 0. The newest `GLIBC_` version that any unpacked ELF file needs must
     be 2.39 or older.
   - `scripts/test-linux-packages.py` installs, starts and removes the `.deb`, `.rpm` and
     AppImage in containers.
4. **`packages`** puts the seven files in one folder. `release-build-artifact.py
   manifest` checks there:
   - that the folder holds exactly the files of [Signing the release](#signing-the-release);
   - that `BUILD-INFO.json` in the ZIP and the tar.gz names the version, its target, the
     revision and the release profile.

   It writes `release-manifest.json` (version, revision, tag, run, and each file's size
   and SHA-256). The job uploads the files and the manifest as the artifact
   `release-packages-<version>-<revision>`, kept for 30 days. The run's summary lists the
   hashes.

The Windows and Linux jobs pass their files to `packages` as the artifacts
`release-windows` and `release-linux`, kept for 3 days.

**Caches.** Rust is not cached: every release compiles from scratch. These are cached:

- the FFmpeg source download and MSVC prefix, keyed by the MSVC tools version and the
  hashes of `build-media-ffmpeg.sh`, `prepare-thumbnail-ffmpeg.py` and
  `build-ffmpeg-msvc.py`;
- the CEF download of each platform, keyed by `prepare-html-cef.py` (and on Linux its
  pin file).

A restored prefix must still match its receipt and the pinned options. A restored CEF
archive is checked against its pinned SHA-256 at every use. Only runs on `main` save
entries. GitHub scopes a cache to the ref that saved it, and a tag's scope would serve
no later run, while a tag run can restore `main`'s entries. Fill or renew them by
starting the workflow by hand from `main` (with any `ref`): after one of those scripts
changes, or when GitHub has evicted the entries. The repository's 10 GB cache is shared
with `build-and-test`, whose entries already fill it, so unused entries do not last.
The `fresh-caches` input skips restoring them.

**Fetching the build.** After the workflow succeeded for the pushed tag, run this in
PowerShell at the repository root, with Git and the GitHub CLI authenticated for the
repository (`GH_TOKEN` set to a token of the release account), for 0.8.7:

```powershell
git fetch origin tag v0.8.7
python -B scripts/release-build-artifact.py fetch --tag v0.8.7
```

`fetch` stops at the first difference:

1. The local tag and GitHub's must name the same commit.
2. It takes the newest unexpired artifact `release-packages-0.8.7-<that commit>`.
   `--run-id` names a run instead.
3. That artifact's run must be a successful run of `release-packages.yml` in this
   repository.
4. The downloaded ZIP must match GitHub's SHA-256 digest of the artifact. It must hold
   exactly the seven files and the manifest.
5. The manifest must name the tag's version and commit, and every file its size and
   SHA-256. The archives' `BUILD-INFO.json` must name the commit too.
6. It moves the files into `_build/releases/v0.8.7/`, which must not exist yet, and the
   manifest beside it as `_build/releases/v0.8.7.release-manifest.json`.
7. It writes `SHA256SUMS` with `release-signing.py checksums` and compares its lines with
   the manifest. Then it prints the `sign` and `verify` commands of
   [Signing the release](#signing-the-release) (steps 4 and 5). `--no-checksums` leaves
   `SHA256SUMS` out.

The scripts suite checks the release build artifact, the FFmpeg build with MSVC
and the workflow's invariants.

The first complete run, a test build of 0.8.1's workspace from a branch with empty
caches, took 59 minutes: Windows 57, Linux 32. `fetch` checked its artifact
([verification record](verification/2026-12-10-release-packages-workflow.md)). 0.8.2 was
published from a run started by hand from `main` for its commit, after the acceptance
suite had passed on that run's packages; its tag's own run succeeded too
([release record](verification/2026-12-11-release-0.8.2.md)), and 0.8.3 the same way
([release record](verification/2026-12-12-release-0.8.3.md)). 0.8.4 was built, tested and
signed on the owner's machine (Windows, and Linux in WSL) while GitHub Actions did not
run, as described below ([release record](verification/2026-12-13-release-0.8.4.md)), and
0.8.5 and 0.8.6 the same way ([0.8.5 record](verification/2026-12-14-release-0.8.5.md),
[0.8.6 record](verification/2026-12-17-release-0.8.6.md)).
Compared with the builds up to 0.8.1:

- Windows is built on Windows Server 2025 instead of Windows 11, with the same MSVC
  version;
- Linux is built on the runner's Ubuntu 24.04 instead of WSL;
- the release MSI is still installed for real only as CI's stand-in
  ([MSI installation test](#msi-installation-test)).

### Signing the release

The update check installs only releases whose `SHA256SUMS` is signed with the
project's release key ([Updates](developer/updates.md#trust)). Sign on the owner's
machine (Python 3.11 or later, standard library only), in PowerShell at the repository
root, for 0.8.7:

1. Put both archives, the MSI and the Linux packages in one folder,
   `_build/releases/v0.8.7/`. For a release built on GitHub, `release-build-artifact.py
   fetch` does this and step 3 ([Release builds on GitHub](#release-builds-on-github)).
2. Set `MIDNIGHT_RELEASE_KEY` to the path of the secret key file
   ([Keys](developer/updates.md#keys)).
3. Write `SHA256SUMS`:

   ```powershell
   python -B scripts/release-signing.py checksums `
       _build/releases/v0.8.7/midnight-explorer-0.8.7-x86_64-pc-windows-msvc.zip `
       _build/releases/v0.8.7/midnight-explorer-0.8.7-x86_64-pc-windows-msvc.msi `
       _build/releases/v0.8.7/midnight-explorer-0.8.7-x86_64-unknown-linux-gnu.tar.gz `
       _build/releases/v0.8.7/midnight-explorer-0.8.7-x86_64-unknown-linux-gnu.deb `
       _build/releases/v0.8.7/midnight-explorer-0.8.7-x86_64-unknown-linux-gnu.rpm `
       _build/releases/v0.8.7/midnight-explorer-0.8.7-x86_64-unknown-linux-gnu.AppImage `
       _build/releases/v0.8.7/midnight-explorer-0.8.7-appimage-runtime-source.tar
   ```

4. Sign it. `sign` asks for the key's password, writes `SHA256SUMS.minisig` and
   verifies it:

   ```powershell
   python -B scripts/release-signing.py sign --version 0.8.7 `
       --secret-key $env:MIDNIGHT_RELEASE_KEY _build/releases/v0.8.7/SHA256SUMS
   ```

5. Verify the pair against the repository's public key:

   ```powershell
   python -B scripts/release-signing.py verify --version 0.8.7 _build/releases/v0.8.7/SHA256SUMS
   ```

6. Upload `SHA256SUMS` and `SHA256SUMS.minisig` with the archives and the MSI. The
   asset names must stay exactly these.

`checksums` takes files of one folder only and refuses an existing `SHA256SUMS`
(`--force` replaces it); `sign` likewise refuses an existing signature. `SHA256SUMS`
has one ASCII line per file, sorted by file name: the file's SHA-256 in 64 lowercase
hexadecimal digits, two spaces and the file name. For 0.8.7 its lines name, in order:

| Line | File |
| --- | --- |
| 1 | `midnight-explorer-0.8.7-appimage-runtime-source.tar` |
| 2 | `midnight-explorer-0.8.7-x86_64-pc-windows-msvc.msi` |
| 3 | `midnight-explorer-0.8.7-x86_64-pc-windows-msvc.zip` |
| 4 | `midnight-explorer-0.8.7-x86_64-unknown-linux-gnu.AppImage` |
| 5 | `midnight-explorer-0.8.7-x86_64-unknown-linux-gnu.deb` |
| 6 | `midnight-explorer-0.8.7-x86_64-unknown-linux-gnu.rpm` |
| 7 | `midnight-explorer-0.8.7-x86_64-unknown-linux-gnu.tar.gz` |

The Linux packages' lines are new in 0.7.0; the updater reads only the archive's and
the MSI's lines.

The application's updater uses its platform's archive line for an extracted
copy and the MSI's line for an MSI installation; the MSI's line also
lets users check the installer they download. A release whose `SHA256SUMS` lacks the
MSI line cannot update MSI installations. The trusted comment of `SHA256SUMS.minisig` is
`timestamp:<now> file:SHA256SUMS release:midnight-explorer-<version>`. `sign` refuses
a secret key inside the repository or one that does not belong to
`packaging/update-signing.pub`. The version must be the workspace version that the
archives' `BUILD-INFO.json` reports, and the public key in the tagged commit must be
the one the release was signed with. The key pair is created once with
`generate-key` (see [Keys](developer/updates.md#keys)).
