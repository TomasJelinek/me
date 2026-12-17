# Job window opening — 28 November 2026

The owner reported that starting a Copy, Move or Delete could hang for up to about a second,
and asked for it to be measured and removed. This record has four parts: where the time
goes from the key to the finished job, the cause found, the change made, and what remains.

## Method

- **Code measured.** Main at `925628d7` plus this work, on Windows.
- **Machine.** One Windows 11 desktop with 20 logical processors and a discrete GPU, used
  through the application's shared WGPU device; the fixtures are on a local NTFS volume. The
  machine was shared with other builds.
- **Engine.** `midnight-engine` `src/copy_start_latency_tests.rs` and
  `src/delete_start_latency_tests.rs` (debug build, ignored tests) submit a one-file Copy,
  Move or permanent Delete to the production queue with the native adapter and record when
  each state was first reported.
- **Destination checks.** `midnight-platform-windows` `src/storage_kind.rs`
  (`probe_timing`, debug build) times the checks that confirming the Copy/Move dialog runs on
  the destination folder: whether it is a network location or on removable media, its
  storage kind, and its link facts.
- **UI path.** `midnight-ui` `tests/operation_start_latency.rs` (release build) presses F5,
  F6 and Shift+F8 in the installed UI with the presenter, the production engine and the
  native watcher, presses Enter in the dialog, and records when the dialog showed, when the
  job was registered and finished, when the panels showed the result and when panel input
  was released. Its windows are software windows, so it leaves out the GPU.
- **Job window.** `midnight-ui` `examples/job_window_latency.rs` (release build) selects the
  application's renderer (FemtoVG on WGPU with the shared device), shows and draws the main
  window, then opens eight job progress windows one after another: the component's
  construction, `show` and the first presented frame, then hiding and dropping it, as a
  finished job's window closes. `MIDNIGHT_PROBE_ADAPTER_CHECK=1` restores the previous
  behavior for comparison.

## Where the time goes

| Part | Time |
| --- | ---: |
| Engine: submission to completion, one-file Copy / Move / permanent Delete (warm) | 10–12 ms / 7–9 ms / under 1 ms |
| Engine: the first job of a process (Copy) | 35 ms |
| Destination checks of a Copy/Move confirmation, each | 0.03–0.8 ms |
| UI path: key to the Copy/Move or Delete dialog | 17–26 ms |
| UI path: Enter to the panels showing the result, input released | 36–54 ms |
| Opening the job's progress window (first frame), before | 191–234 ms |
| — of which constructing the window's component | 154–181 ms |
| Closing the window | 15–28 ms |

Every Copy, Move and Delete opens its progress window by itself when the job starts. Before
this change that took about 210 ms of the UI thread, the largest part of a short job.
Nothing else on the path waits: the engine and the UI round trips together stay under
60 ms.

## Cause

Constructing any window component creates its renderer. Slint's FemtoVG-WGPU renderer
(`WGPUFemtoVGRenderer::new_suspended` in Slint's winit backend) first asks whether a GPU
adapter exists. Given the application's shared device, it does so by enumerating every
adapter of every backend of the shared instance again, for each window. The application
had already chosen that device's adapter at startup and refused a CPU adapter, so the
answer cannot change. The cost grows with the number of adapters and graphics drivers on a
machine. The [viewer startup record](2026-11-26-viewer-startup.md) found the same cost for
viewer windows and moved it off a viewer's opening with a spare window built while idle;
job windows had no such spare.

## Change

On Windows, when the application creates its shared device (`windows_gpu_configuration`
in `midnight-ui` `src/window_gpu_windows.rs`), it sets Slint's own `SLINT_WGPU_CPU` switch
for the process. Slint reads that switch only to skip this check, and with a shared device
nothing else depends on it; no Slint source changes. The application sets it only when the
user has not, and marks it with `MIDNIGHT_SET_SLINT_WGPU_CPU`: programs it starts inherit
both, and a Midnight Explorer started that way (a restart after an update) removes both
before it chooses its own device. Without a shared device (`MIDNIGHT_SHARED_WGPU=0`, an
explicit `WGPU_BACKEND=gl`, or no hardware adapter that can present) nothing changes. A
unit test covers setting, inheriting and the user's own setting.

## Result

| Job window | Before | After |
| --- | ---: | ---: |
| Component constructed | 154–181 ms | 0.2–1.0 ms |
| First frame presented | 191–234 ms | 34–60 ms |
| Closing | 15–28 ms | 11–31 ms |

Each round ran both configurations, one process each, eight windows per process: two
rounds without the closing time, then one with it. For a short Copy, Move or Delete, the UI
thread's total is now about 110 ms instead of about 275 ms: the UI path (about 45 ms), the
window's opening (about 45 ms) and its closing (about 20 ms). Every other new window of the
application, viewers included, opens about 165 ms sooner too.

## What remains

- **Linux** keeps Slint's check: the same switch would have to be set while other threads
  of the process may read the environment, which is not safe there. It needs a Slint
  change: `new_suspended` should skip the check for a `WGPUConfiguration::Manual` request,
  or cache its answer. Linux was not measured for this record.
- **Window creation itself**, about 35–60 ms to the first frame (native window, DX12
  surface, the renderer's pipelines and the first frame), and about 20 ms to close, are
  paid for every job.

## Follow-up, 29 November: the viewer spare

The viewer spare (`ViewerWindows::prepare_spare_window`) builds the next viewer's component
while the application is idle, only to move this check off a viewer's opening; an idle
spare holds 36–39 MB. `midnight-viewer-ui` `examples/viewer_component_cost.rs` (release
build, nothing shown) timed `ViewerWindow::new()` with the application's renderer, eight
components per process, three rounds of each configuration:

| Slint's adapter check | `ViewerWindow::new()` |
| --- | ---: |
| Per window (before 0.6.5) | 148–178 ms |
| Skipped (0.6.5 on Windows) | 0.1 ms; 1.6 ms for a process's first |

The spare would now save at most 1.6 ms per opening on Windows, so `ViewerWindows` builds
none while `SLINT_WGPU_CPU` is set. On Linux the check, and so the spare, remain.
