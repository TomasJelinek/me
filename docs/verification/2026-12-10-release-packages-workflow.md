# Release packages workflow — 2026-12-10

## Scope

The first runs of the `release-packages` workflow
([Release builds on GitHub](../release-build.md#release-builds-on-github)), from the
branch `claude/lucid-boyd-92a3e0` with a temporary trigger on its pushes (GitHub
dispatches only workflows on the default branch). Both runs built 0.8.1's workspace
with the workflow's commits on top; they are test builds, not a release, and nothing
was signed or published.

## Runs

- Run 48643983626 (`49a0ffed`): the `windows` job stopped at the FFmpeg source
  signature check. Git for Windows' `gpg`, an MSYS program, took the home folder
  `D:\a\fm\fm\_build\ffmpeg-msvc\ffmpeg-gpg-…` for a relative POSIX name and found no
  keyring. `prepare-thumbnail-ffmpeg.py` now names the home folder `.` and runs `gpg`
  in it (`85bcd325`); that `gpg` then verified the pinned FFmpeg 9.0.2 archive against
  its release key on the owner's machine. The same `gpg` also failed to start its agent
  below a home folder path of more than about 85 characters (a deep worktree), which
  the runner's short path does not reach. The run was cancelled while its Linux build
  was a few minutes in.
- Run 48644902792 (`85bcd325`): all four jobs succeeded, with empty caches (a branch
  run saves none). `source` 0:13; `windows` 57:25, the FFmpeg MSVC prefix included;
  `linux` 31:39; `packages` 1:29.
  - Windows (`windows-2025`, the Visual Studio 2026 image): MSVC tools 14.44.35207 were
    selected, and the FFmpeg prefix was built with them. `check-archive` passed for the
    ZIP (2,171 files, 10 executable records). Both `extracted_installation` tests
    passed. The unpacked executable's smoke and UI smoke tests exited 0.
  - Linux (`ubuntu-24.04`): `check-archive` passed for the tar.gz (2,272 files, 11
    executable records). The newest glibc version any file needs is 2.39. The unpacked
    smoke tests reported `installation: private`. `test-linux-packages.py` installed,
    started and removed the `.deb`, `.rpm` and AppImage ("all package tests passed").
  - `packages` uploaded `release-packages-0.8.1-85bcd3259d9908a3b8eb2579eba8c35cc19af598`
    (1,167,696,433 bytes).

## Fetch

On the owner's machine, `release-build-artifact.py fetch` ran with only its two tag
lookups replaced, as no tag names the test commit. It took that artifact of run
48644902792 and matched its download against GitHub's digest. The files matched the
manifest, and the archives' `BUILD-INFO.json` named the commit. It placed the seven
files and wrote `SHA256SUMS`, whose lines equal the manifest's:

| File | Bytes |
| --- | --- |
| `midnight-explorer-0.8.1-appimage-runtime-source.tar` | 4,761,600 |
| `midnight-explorer-0.8.1-x86_64-pc-windows-msvc.msi` | 197,623,808 |
| `midnight-explorer-0.8.1-x86_64-pc-windows-msvc.zip` | 245,001,021 |
| `midnight-explorer-0.8.1-x86_64-unknown-linux-gnu.AppImage` | 181,803,512 |
| `midnight-explorer-0.8.1-x86_64-unknown-linux-gnu.deb` | 159,116,552 |
| `midnight-explorer-0.8.1-x86_64-unknown-linux-gnu.rpm` | 168,553,879 |
| `midnight-explorer-0.8.1-x86_64-unknown-linux-gnu.tar.gz` | 210,832,971 |

## Not verified

- A run from a pushed tag, and from `main` (where it saves its caches), and the time of
  a run with warm caches.
- Installing the workflow's MSI for real, and starting either package on a physical
  desktop.
- Signing: `sign` and `verify` were not run on these test files.
