# Restricted worker SDK

`midnight-worker-sdk` 0.2.2 is the public startup contract for independent
executable providers; its manifest declares `license = "GPL-3.0-or-later"` from 0.2.1.
`midnight-worker-platform` is the host-owned launcher; plugins never depend on it or
application internals. The released viewer API/SDK 0.1.0 packages keep their bytes and
checksums.

## Startup and containment

The host launches an exact trusted executable with stdin/stdout pipes and
discarded stderr. Versions 0.2.0 and 0.2.1 support both startup forms:

| Host entry point | Wire and resource policy | Required ready acknowledgement |
| --- | --- | --- |
| `spawn(executable, Limits { memory_bytes, cpu_seconds })` | Legacy `MWS1`, little-endian u64 memory ceiling and u32 aggregate CPU seconds; memory 64 MiB–1 GiB, CPU 1–60 seconds | `MWR1`, checked by `read_ready` |
| `spawn_with_policy(executable, ResourcePolicy { memory_bytes, cpu })` | Explicit `MWS2`, little-endian u64 memory ceiling and a CPU tag: 0 for `NoAdditionalLimit`, 1 followed by u32 seconds for `Seconds(1..=60)`; same memory bounds | `MWR2`, checked by `read_policy_ready` |

Before reading content, the helper calls
`midnight_worker_sdk::enter(input, output)`. It consumes the selected startup
version and acknowledges that version only after installing/checking restrictions.
A helper whose decoder uses several cores calls
`midnight_worker_sdk::enter_allowing_threads(input, output)` instead (since 0.2.2): the
same restrictions, except that the helper may still start threads of its own process
afterwards (see Linux below; on Windows the AppContainer and job already allow threads,
so the two calls are the same there). The video playback helpers use it; the thumbnail
helpers, the image and PDF viewers and the archive worker use `enter`.
The provider-specific protocol then begins. The `MWS1` form keeps its bytes; an
explicit-policy host cannot accept the `MWR1` acknowledgement in place of `MWR2`.
`NoAdditionalLimit` adds no aggregate CPU ceiling; it does not raise inherited OS
limits or disable memory/process isolation, host deadlines or cancellation. On Linux,
0.2.1 sets each limit no higher than the inherited hard limit, so a helper started
under a lower hard limit still enters, and it reports a thread that seccomp could not
synchronize the filter to instead of a bogus OS error. See
the [startup implementation](../../worker-api/midnight-worker-sdk/src/startup.rs)
and [policy types](../../worker-api/midnight-worker-sdk/src/policy.rs).

This is a contract with trusted installed code, not attestation of arbitrary
downloaded programs. Discovery checks installation ownership and redirect-free
paths; other accounts' write permissions are reported as a shared installation,
not refused ([shared installations](../../SECURITY.md)). Unsupported containment fails closed. No untrusted
decoder runs inline in the application.

Both launch forms return a process guard and pipes. Each service enforces its
wall deadline, cancellation and wire
bounds separately. Guards kill and reap unfinished children. CPU limits apply
to a process lifetime; bounded scheduling controls concurrent processes.
`Process::wait` returns `Ok(false)` for a nonzero exit status on every platform
(including a killed worker); `Process::wait_status` returns the `ExitStatus` itself:
the full 32-bit exit code on Windows (1 after `kill`), the exit code or terminating
signal on Linux (SIGKILL after `kill`). `wait_terminated` confirms reaping
regardless of status.

Windows uses the fixed `MidnightExplorer.RestrictedWorker.v1` AppContainer,
without capabilities, and an explicit inherited-handle list. A suspended process
is assigned to a Job Object with memory, the selected aggregate CPU policy,
single-process and kill-on-close
limits before resuming. Only required system loader environment survives.
The SDK verifies AppContainer and job restrictions before ready.
Before it resumes, each worker, and the HTML viewer's browser broker, gets its own
error mode, that of `SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX |
SEM_NOOPENFILEERRORBOX)` (`ProcessDefaultHardErrorMode`, set on the suspended
process). A child would otherwise inherit the application's process error mode,
which keeps the default; `SetThreadErrorMode` around `CreateProcessW` is not
inherited. A worker whose loader cannot find or open a library therefore exits with
`STATUS_DLL_NOT_FOUND` (0xC0000135) instead of waiting on a modal "System Error"
dialog, and crashes raise no error-reporting dialog. `spawn` and `spawn_with_policy`
return a `WorkerStopped` error with the exit status when the startup message finds
the worker gone, and `ExitStatus::reason` words a status for people ("a required
library is missing or cannot be read (STATUS_DLL_NOT_FOUND, 0xC0000135)"; on Linux
exit code 127 from the dynamic loader and the crash, abort and sandbox signals). The
loader reports a library it was denied the same way as a missing one, so after
`ExitStatus::library_not_loaded` the hosts look for the cause:
`unloadable_library` returns the first library that is missing or that the workers may
not load, evaluated on Windows with Authz for this user's token restricted to the
workers' AppContainer (`AuthzSetAppContainerInformation`), as Windows checks the
worker; `worker_libraries` lists the libraries beside a helper. The video viewer then
reports "The video helper could not load its libraries (access denied): <path>" with,
on Windows, a sentence on the sandbox's missing read permission and its fix (or
"…: <path> is missing"), otherwise "The video helper stopped: <reason>" for a helper
that ended, and "This video could not be read: …" for a failed read of the video
file. The thumbnail service reports the first helper that cannot load its libraries
once, as the notice "Some previews are unavailable: the thumbnail helper <name> could
not load its libraries (access denied): <path>".
Pipe and `NUL` handles are created non-inheritable. The three child handles become
inheritable only for the worker's `CreateProcessW` call, under a process-wide
creation lock (`midnight_worker_platform::lock_process_creation`), and are closed
before it is released on every exit path; the browser broker launch follows the same
rule. An in-process launcher that inherits every inheritable handle, such as
`std::process::Command`, can capture a worker's pipe ends only if it runs during
that single call. `midnight_worker_platform::spawn_command` spawns such a command
under the lock, which it holds for the creation call only, never while the child
runs or while its output or exit status is awaited. The application starts external
editors, Custom Command programs and the software-rendering restart through it, so
worker and browser creation waits while such a program is being created: a few
milliseconds per launch, longer for a program's first start in the process, for a
program on a network share and for one that antivirus software scans. This short wait
is accepted instead of starting these programs with a
separate `CreateProcessW` call and an explicit handle list. Tests in
`midnight-platform-windows` observe the editor and
Custom Command launches waiting for the lock; no test observes this for the restart.
Terminal launches call `CreateProcessW` without handle inheritance, and Shell
launches (`ShellExecuteEx`) pass no handles. Third-party code that starts processes
inside the application cannot take the lock and is outside this rule: Shell
extensions run by a context-menu command or a `DelegateExecute` verb. The About
window shows Slint's `AboutSlint` attribution but covers it, so a click does not open
its link, which Slint's winit backend would start with the `webbrowser` crate's
`std::process::Command::spawn` on the UI thread.

The installed FFmpeg workers share ReadAndExecute access for that fixed worker
SID on `avcodec-63.dll`, `avformat-63.dll`, `avutil-61.dll`, `swscale-10.dll`
and `swresample-7.dll`. Deployment includes file-specific grants for
`midnight-video-playback.exe` and `midnight-video-playback-system.exe` (the Media
Foundation playback helper, which loads no FFmpeg); the thumbnail helpers, bundled
and Media Foundation alike, get none. Package file and ancestor trust checks still
apply, and media bytes enter the restricted apps through the captured read broker. Private deployment
does not change checkout or ancestor permissions.
The workers' loader opens these libraries as that AppContainer (the executables
themselves are opened by the application), so the grant must name the SID that the
unpackaged application's workers run with:
`S-1-15-2-210492624-3469538162-618285203-1868907-2672626540-1166629363-1118814998`.
`scripts/build-thumbnailers.ps1` and `scripts/deploy-private.ps1` compute it from
the name (`Get-RestrictedWorkerSid`: SHA-256 of the lowercase name in UTF-16LE). They
must not ask `DeriveAppContainerSidFromAppContainerName` inside PowerShell: PowerShell
7 from the Microsoft Store is a packaged app, and there that call returns a child
AppContainer SID of the PowerShell package
(`S-1-15-2-3474344596-…-1118814998`); a package granted that SID leaves both video
helpers unable to load FFmpeg (the loader's access to `avcodec-63.dll` is denied and
reported as not found). `scripts/tests/test_restricted_worker_identity.py` checks
both scripts' function under PowerShell 7 and Windows PowerShell 5.1 against the
SID Windows assigns an unpackaged caller, and the build and deployment tests check
the granted ACEs.

A release ZIP carries no NTFS permissions: extracted, these files inherit only their
folder's, and a folder in the user's profile grants AppContainers nothing. The hosts
therefore add the grant themselves before they start a helper.
`midnight_worker_platform::grant_worker_load(path, may_change)` checks the file as
`unloadable_library` does and, only when the workers may not load it and `may_change`
allows it, merges one explicit, non-inherited entry into the file's DACL that allows
read and execute (0x1200A9, as `icacls … (RX)` and `ReadAndExecute`) to the workers'
SID (`SetEntriesInAclW`, then `SetNamedSecurityInfoW` with the DACL's protection
unchanged); it returns `Present`, `Added` or `Refused`, and an error when the user may
not change the file's permissions or the workers are still denied afterwards.
`prepare_worker(executable, files, may_change)` does this before a launch and keeps the
outcomes for the run: a worker whose files are all loadable, and each loadable file,
are not checked again, while a refused or failed file is checked again at the next
launch. `midnight_plugin_host::prepare_restricted_worker(executable, files)` supplies
the plugin trust rule: a file is changed only when it and every folder above it are
private (`validate_private_path`). The thumbnail host calls it with the libraries beside
the helper (`worker_libraries`) before every spawn, and the playback host with the
helper's declared FFmpeg libraries and the helper itself before it pins them. A failure
does not stop the launch; the helper's loader failure is diagnosed as before, and on
Windows `UnloadableLibrary`'s "access denied" text adds that the helpers' sandbox may not
read the file and that securing the folder or extracting into the profile fixes it. On
Linux the workers read files as the user and nothing is granted. See
[SECURITY.md](../../SECURITY.md#the-workers-grant-on-installed-files).

Linux x86-64 and AArch64 startup closes descriptors above stderr, sets
address-space/file-size/core/descriptor limits and the selected additional CPU
limit, enables `no_new_privs`, and
installs a synchronized seccomp allowlist. Computation, allocation and existing
pipe operations remain available. Filesystem opens, networking, new processes,
threads and execution are denied. After `enter_allowing_threads` the allowlist also
admits `clone` for a thread of the worker's own process only: `CLONE_THREAD` must be
set, and namespace, ptrace, vfork, pidfd, parent and exit-signal flags and any flag in
the upper 32 bits are refused with `EPERM`. It also admits the `rseq` and
`set_robust_list` calls that glibc makes in every new thread (glibc ends a thread whose
`rseq` registration fails when the main thread has one). `clone3` fails with `ENOSYS`,
because its flags lie in memory that seccomp cannot inspect, and glibc then falls back
to `clone`. A new process, file open, network access and execution stay denied, so
threads add parallelism, not authority: every thread shares the process's filter,
memory limit and descriptors. `tests/linux_threads.rs` starts four threads after each
entry point and checks that `fork` is refused after both; the unit tests interpret the
filter for fork, vfork, namespace, high-bit, `clone3` and other calls. Libraries must load before SDK lockdown;
`$ORIGIN` runtime lookup locates packaged FFmpeg libraries without relying on
`LD_LIBRARY_PATH`. Unsupported platforms fail closed. The Linux video platform
helpers follow the same rule with the distribution's libraries: before `enter` they
load its FFmpeg or GStreamer and the plugins they use, from root-owned system folders
only, and have no `$ORIGIN` RUNPATH, so they never find the bundled FFmpeg. Two
library behaviours that the allowlist would otherwise break are settled before
lockdown: GLib's first shared thread pool reads the scheduler settings (after lockdown
a helper that entered with `enter` would try to start a thread and abort), and GStreamer buffer pools, which cannot
create their wake-up descriptors later, are never waited on by a graph on one thread.

Native containment fixtures attempt an unrelated private file read and a live
localhost TCP connection after ready. A deliberately unresponsive helper tests
deadline termination. Cross-compilation alone does not show that a platform works.

## Thumbnail protocol and backend

The separate `midnight-thumbnail-api` 0.1.3 and `midnight-thumbnail-sdk` 0.2.4 crates
define `MTH1` framed messages and a broker `Read + Seek` adapter. Helpers receive
request ID, source byte length, requested dimensions and sample index, never a
pathname, credentials or URL. Offset/length reads use a backend source lease
whose revision is checked. Native sources use `CapturedFile`; the host's
generic content adapter can support future virtual providers.

Reads are at most 256 KiB and must return the exact checked length. RGBA output
is bounded to 1,024 by 1,024 (4 MiB; 512 by 512 until API 0.1.2, whose providers refuse
a larger request: rebuild them with SDK 0.2.3), with six sample indices (`MAX_READ_BYTES`,
`MAX_EDGE`, `MAX_FRAME_BYTES`, `MAX_ANIMATION_FRAMES` in `midnight-thumbnail-api`). Host limits also cover
total traffic, read count, deadline, generation and dimensions. The service asks
for the DPI-scaled resolution bucket (96, 128, 192, 256, 384, 512, 768 or 1,024 px) that
covers the longest side the panel draws the thumbnail at (a preview fills its tile's
preview box; see [Thumbnails tiles](native-icons.md#thumbnails-tiles)) and runs at most two decoders at once (the
scheduler's active jobs, `scheduler.rs`). The shared I/O gate
admits one unknown, HDD or network source or a bounded batch of confirmed SSD
reads, releasing permits before decoding, hashing and waiting.

Videos use one static sample normally. Hover or selection admits five more;
hover has priority while every visible selected video progresses in rotation. The
rotation starts at the top of the view whenever the visible items change, as after a
scroll, and keeps its place when only their hover, selection or size changes.
Offscreen jobs cancel. A failure that may pass, including an interruption the view
did not request (for example a stopped archive mount), is retried after 2 and then 8
seconds (`RETRY_DELAYS` in `midnight-thumbnail-host`'s `scheduler.rs`); a success of
the item restores both retries. A failure that will not pass (a source the decoder
rejects, a helper that cannot start, a job that panicked, or a source whose provider
reports it missing, refused or invalid), or whose retries are spent, is not tried again
while the item stays in view. A native file's capture keeps the kind of the filesystem
plugin's failure (`io_kind` in `midnight-native-filesystem-host`), so a missing or
refused native file is not retried. Only cancellations the view requested are abandoned without
backoff. Every accepted sample must persist before presentation, except one of a source
that must not persist (`Source::persistable`, content read through an authorization that
ends): it is presented without being stored anywhere, and such a source never reads the
disk cache either. Private atomic cache records include
opaque identity, revision, decoder version and dimensions. On Windows the store creates
its folders owned by the process's user, with a protected DACL that grants that user and
SYSTEM by name, so a folder an elevated run creates stays usable by the user's later
unelevated runs; an existing folder must grant no one else, also through an entry that only
its new files and folders inherit (folders that earlier versions made for Owner Rights
still open). Clear-cache waits
for cancelled workers, removes old records and starts a new visible generation
so late results cannot resurrect cleared entries; the visible tiles are then made again
from the top of the view. The shared store's generation
record is advanced under an exclusive cross-process transaction before each
mutation; a torn or missing record (for example after a crash between its two
writes) is rewritten with a fresh random generation by the next mutation, so cache
instances synchronize again instead of rescanning the store on every write.

## Independent builds and deployment

The `worker-packages` binary in `api/tools/package` produces a separate registry
bundle containing the worker, thumbnail, filesystem and image-viewer APIs/SDKs; it
fails if any of them is missing. Its
`.cargo/registry.toml` declares the registry without redirecting third-party
dependencies. Independent plugins pin registry versions and have no host path
dependencies. The bundle packages `midnight-filesystem-api` 0.6.0 (protocol 5: member attributes, archive
passwords and member diagnostics, see [the filesystem API](filesystem-api.md)), which
depends on crates.io `zeroize`; the archive plugin pins `=0.6.0`. The worker SDK is
0.2.2; `midnight-thumbnail-sdk` 0.2.4 and `midnight-image-viewer-sdk` 0.6.3 pin it. The bundle holds only the current versions, so a new version of any of its
packages changes the lockfile checksums of every plugin that pins it.

`scripts/build-thumbnailers.ps1` and `.sh` use that config with `--locked --offline`.
Supply `-NoticesRoot` on Windows or the fourth positional argument on Linux,
pointing to generated `_build/` notices with children `midnight-thumbnail-image/`
and `midnight-thumbnail-video/`. Each contains pinned dependency declarations and
original license/copyright files. `scripts/thumbnail-notices.py` reads each file
below its package root (the crate's manifest directory, the shared decoder notices
or the plugin directory) and refuses links, reparse points and `..` there; links
above that root, such as a linked cargo home, are accepted. Its output must lie
below the checkout's own `_build`. The build scripts' destination and build root
must lie below the checkout's own `_build` or, outside the checkout, below the first
`_build` of a custom target directory. That `_build` and every folder below it must
not be a link; the checkout and the folders above it may be one (Fedora Silverblue's
`/home`, a linked parent folder or `subst` drive) or hidden, such as `AppData`.
`scripts/prepare-thumbnail-ffmpeg.py` applies the same rule to its build root. A
verified FFmpeg prefix, its source archive and the libclang directory may be named
through links, and the prefix and libclang directory may themselves be links; nothing
inside the prefix may be one, except the versioned runtime library names, which must
resolve inside it. Its download cache must be a plain folder inside the checkout.
On Windows the package swap and the FFmpeg download and receipt renames wait for
about 2 s while endpoint protection holds a file just written.
Missing notices fail staging. The inventory
table alone does not generate these files. Optional video inputs are the verified FFmpeg prefix, matching
source archive and libclang directory. A flat executable-adjacent
`thumbnailers/` directory holds executable/JSON pairs, exact runtime libraries
and `notices/`; it is the only discovery location. Filesystem workers use their
separate `filesystems/` layout.

`scripts/deploy-private.ps1 -IncludeFilesystems -IncludeThumbnailers` copies
requested worker trees alongside viewers into a fresh protected Windows
installation with no-junction checks and SHA-256 readback. Video distribution
includes matching LGPL source, licenses and build configuration. Users remain
able to replace those shared libraries under their license terms.

The bundled video profile is VP8, VP9, Theora, FFV1 and raw video in Matroska/WebM,
AVI, Ogg and MOV/MP4, with Opus audio for playback (thumbnails decode no audio). The
verified recipe disables GPL, nonfree, networking, protocols,
external autodetection and unrelated components. Other codecs depend on the
platform helpers and on what the user's system installed (see the
[video worker guide](../../plugins/midnight-thumbnail-video/README.md)); support for
every file with these extensions is not implied.

See [filesystem API](filesystem-api.md), [thumbnail design](../superpowers/specs/2026-11-05-panel-views-thumbnails-design.md)
and [dependency inventory](../third-party.md).
