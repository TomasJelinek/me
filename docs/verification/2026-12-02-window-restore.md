# Window restore — 2 December 2026

The owner reported that switching back to the main window after it was minimized
sometimes took a second or more. This record covers the measurements, the cause and the
fix. The contract is in [Window restore](../developer/window-restore.md).

## Method

- **Machine.** Windows 11 Enterprise (build 26300), 24 logical processors, Intel
  integrated graphics (driver 32.0.101.8736), one 1920 × 1080 display at 60 Hz. The
  machine was shared with other sessions' builds. The debug measurements were taken
  before 15:00, when another session started a CPU stress load; the 0.7.1 release
  without activation about 14:35; the other release and the activating measurements after
  16:00, once that load and the acceptance runs had ended.
- **Builds.**
  - *Before:* a debug build of main at `4ad7e82e` with the restore probe added.
  - *After:* the same build with the renderer patch.
  - *Release before:* the installed 0.7.1 release. Its renderer sources are the same as at
    `4ad7e82e`: nothing under `vendor/` changed between `v0.7.1` and `4ad7e82e`.
  - *Release after:* a release build of this branch (`cargo build --release -p
    midnight-explorer`), with the debug build's plugins beside it.
- **Renderer.** The explorer's default renderer is FemtoVG on WGPU with Vulkan and DX12
  allowed; WGPU picked Vulkan on this machine. That is inferred from the code, not from an
  adapter log. Every failed acquire below reported `Suboptimal`, which WGPU 30's DX12 back
  end never reports (`acquire_texture` sets `suboptimal: false`) and its Vulkan back end
  reports for `VK_SUBOPTIMAL_KHR`.
- **Run.** Each run used `MIDNIGHT_IDLE_WAKEUP_PROBE=0:3600` (in-memory default
  preferences), `MIDNIGHT_RESTORE_PROBE=1` and `LOCALAPPDATA` set to a scratch folder. The
  left panel showed a scratch folder of 50 files, the right panel `C:\Windows\WinSxS`.
- **Minimize and restore, without activation.** A script in another process minimized the window with
  `ShowWindow(SW_SHOWMINNOACTIVE)` and restored it with `ShowWindow(SW_SHOWNOACTIVATE)`,
  so it never took the keyboard from other programs. *Restore call* is how long that
  `ShowWindow` took: it returns once the window's thread has handled the restore's sent
  messages, so it includes any draw the UI thread was in the middle of. *First frame* is
  the probe's `first_frame_ms`, from the restore's first event to the end of the first
  draw after it. A restore therefore took about *restore call* + *first frame*.
- **Minimize and restore, with activation.** A second script sent the window
  `WM_SYSCOMMAND` with `SC_MINIMIZE`, as its minimize button and a taskbar click do, then
  restored it either with `SC_RESTORE` (what a taskbar click sends; the window was not
  brought to the foreground, because the script was not the foreground process) or with a
  synthesized Alt+Tab, which restored and activated it. For Alt+Tab, *restore call* is
  the time from the key presses until the window was no longer minimized.
- **Scenarios.**
  - *Folder change:* a file was created in the left panel's folder 0.5 s after the minimize.
  - *Focus leaves:* the window was active when it was minimized.
  - *Quiet:* the window was inactive when minimized, and nothing changed.
- **Not measured.**
  - A click on the real taskbar button: `SC_RESTORE` is the message it sends.
  - Linux (backlog PERF-07).

```powershell
# restore-cycle.ps1 -ProcessId <pid> -MinimizedSeconds 20 -Cycles 3 [-TouchDir <folder>]
param([int]$ProcessId, [int]$MinimizedSeconds = 10, [int]$Cycles = 1, [string]$TouchDir = "")
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Text;
public static class W {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint cmd);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  public static IntPtr Find(uint pid) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && IsWindowVisible(h) && GetWindow(h, 4) == IntPtr.Zero) {
        var sb = new StringBuilder(256); GetWindowText(h, sb, 256);
        if (sb.Length > 0) { found = h; return false; } }
      return true; }, IntPtr.Zero);
    return found;
  }
}
"@
$h = [W]::Find([uint32]$ProcessId)
for ($i = 0; $i -lt $Cycles; $i++) {
  [void][W]::ShowWindow($h, 7)   # SW_SHOWMINNOACTIVE
  Start-Sleep -Milliseconds 500
  if ($TouchDir) { Set-Content (Join-Path $TouchDir "touch-$i-$([DateTime]::Now.Ticks).txt") 'x' }
  Start-Sleep -Seconds $MinimizedSeconds
  $watch = [Diagnostics.Stopwatch]::StartNew()
  [void][W]::ShowWindow($h, 4)   # SW_SHOWNOACTIVATE
  "cycle $i restore_call_ms=$($watch.Elapsed.TotalMilliseconds)"
  Start-Sleep -Milliseconds 1500
}
```

## Before

| Scenario | Minimized | Draws while minimized | UI thread in those draws | Longest draw | Restore call | First frame |
| --- | --- | --- | --- | --- | --- | --- |
| Folder change, 3 cycles | 20.6 s each | 1,205 / 938 / 827 | 16.7 / 18.9 / 19.5 s | 32 / 37 / 48 ms | 46 / 140 / 114 ms | 11.1 / 29.5 / 15.3 ms |
| Focus leaves, 2 cycles | 5.5 s each | 323 / 304 | 5.1 / 4.9 s | 20 / 19 ms | 82 / 81 ms | 16.9 / 15.8 ms |
| Focus leaves, 1 cycle | 30.6 s | 1,510 | 29.1 s | 105 ms | 171 ms | 33.7 ms |
| Quiet, 3 cycles | 30.5 s each | 0 | 0 | — | 8 / 9 / 8 ms | 3.5 / 4.1 / 3.6 ms |

One more focus-leaves restore took 286 ms in its restore call alone. The installed 0.7.1
release behaved the same way. In 3 cycles of 20 s, its restore calls took 48, 64 and
80 ms without a folder change, and 131, 78 and 61 ms with one. Its process used
14.6 s and 14.5 s of CPU time across each set of three cycles.

## Cause

A diagnostic build logged every frame of a minimized window, 187 draws in 3.6 s:

- In all 187, `get_current_texture` reported `Suboptimal`.
- Each time, the adapter in `vendor/i-slint-renderer-femtovg/wgpu.rs` reconfigured the
  surface, at the configured 1340 × 820, which took 9–20 ms.
- In 186, the second acquire failed too, so the adapter returned `Skipped(Occluded)`. The
  remaining draw was the one in progress when the window was restored.

Slint 1.18.1's winit backend requests another redraw for every frame that was not drawn
(`WinitWindowAdapter::draw`). So the first redraw request after a minimize started a loop
that ran once per display refresh until the restore. `has_active_animations()` was false
in all 500 loop turns sampled: no animation drove the redraws. Each loop turn held the UI
thread for 10–105 ms. A restore waited for the turn in progress (the restore call), and
the next draw then followed.

With nothing to request a redraw (the quiet rows), there was no loop and the restore took
about 12 ms. In normal use a redraw request always comes: minimizing the active window
from its title bar or the taskbar takes the focus away, which redraws it. A folder change,
Find results, thumbnails or a job's progress do the same.

The second or more the owner saw was not reproduced here: the longest restore measured
was about 290 ms. These loop turns took 10–105 ms on a lightly loaded machine. A restore
waits for whichever turn is in progress, and then for the backend work that queued behind
the busy UI thread. Longer turns under GPU or driver contention are a likely explanation
for the longer waits, but that was not measured. WGPU waits up to 1 s for an image.

## Fix

`render_transformed_with_post_callback` in `vendor/i-slint-renderer-femtovg/lib.rs` (the
fourth change in the [vendor record](../../vendor/README.md#slints-femtovg-wgpu-adapter))
does not draw a window whose `minimized` property is set. It touches no surface and
reports the frame drawn. The skipped frame depends on the minimized property alone, so
the restore requests the one frame.

## After

| Scenario | Minimized | Draws while minimized | UI thread in those draws | Longest draw | Restore call | First frame |
| --- | --- | --- | --- | --- | --- | --- |
| Folder change, 3 cycles | 20.5 s each | 2 / 2 / 2 | 0.7 / 0.7 / 0.7 ms | 0.5 ms | 32 / 22 / 32 ms | 3.8 / 3.5 / 3.7 ms |

- The two draws per cycle are the redraw requests of the minimize and of the folder
  change, each answered without rendering.
- The process used 3.3 s of CPU time across the three cycles. This is the debug build,
  so it is not comparable with the release figures below.
- The restore calls are longer than the quiet ones before (8–9 ms). That time was not
  attributed. The UI thread is idle when the restore arrives, so it is the restore's own
  work in this debug build, most likely the layout of the changed panel.

### Release builds

Same folder-change scenario; first frames from the probe (the 0.7.1 release has none).

| Build, restore | Cycles | Draws while minimized | Restore call | First frame | CPU time of the cycles |
| --- | --- | --- | --- | --- | --- |
| 0.7.1, without activation | 3 × 20 s | not measured | 131 / 78 / 61 ms | not measured | 14.5 s |
| Fix, without activation | 3 × 20 s | 3 / 2 / 2 | 21 / 24 / 29 ms | 0.2 / 2.8 / 2.4 ms | 2.2 s |
| 0.7.1, `SC_RESTORE` | 3 × 10 s | not measured | 20 / 2 / 28 ms | not measured | 9.3 s |
| Fix, `SC_RESTORE` | 3 × 10 s | 2 / 2 / 2 | 5 / 3 / 3 ms | 8.8 / 11.8 / 8.6 ms | 1.8 s |
| 0.7.1, Alt+Tab | 3 × 10 s | not measured | 102 / 84 / 70 ms | not measured | not measured |
| Fix, Alt+Tab | 3 × 10 s | 2 / 2 / 2 | 50 / 16 / 19 ms | 8.0 / 11.5 / 14.4 ms | not measured |

The `SC_RESTORE` message returns before the restored window is drawn, so its restore call
does not show the wait for a loop turn; the CPU time does. After a `WM_SYSCOMMAND`
minimize the first draw took 6–11 ms, against 0.2–2.8 ms after a non-activating one; that
difference was not attributed.

## Tests

- `restore_probe::tests` (2 tests) check the probe's accounting: `cargo test -p
  midnight-explorer --bin midnight-explorer restore_probe` passed.
- `restore_probe::native_tests::a_minimized_main_window_draws_nothing_until_its_restore_draws_at_once`
  drives the production renderer through a real minimize, a redraw request and a restore
  ([command](../developer/window-restore.md#regression-test)). With the patch it passed:
  2 draws while minimized, the first frame 2.3 ms after the restore. Built without the
  patch (`lib.rs` as at `4ad7e82e`) it failed as intended: "a minimized window kept
  drawing", with 60 draws (868 ms of the UI thread) in 1.3 s minimized.
- `cargo clippy -p midnight-explorer --all-targets --locked -- -D warnings` and
  `cargo fmt -p midnight-explorer -- --check` passed. The vendored file keeps upstream
  Slint's format (`use_small_heuristics = "Max"`).
