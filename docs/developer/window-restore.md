# Window restore

How a minimized window behaves on the GPU renderer, why restoring it is immediate, and
how to measure and test that.

## Contract

- A minimized window draws nothing. A redraw request while it is minimized (a changed
  folder in a panel, Find results, a thumbnail, the focus leaving the window as it is
  minimized) is answered once, without touching the window's surface.
- Restoring the window draws it once, at once. No work waits for the restore, and the
  surface it was configured with is still valid.
- Only the minimized state stops drawing. A hidden window is not drawn by Slint at all.
  A window that is covered by others, or on another virtual desktop, keeps its usual
  drawing.

## Where it is enforced

The FemtoVG-WGPU adapter (`vendor/i-slint-renderer-femtovg/lib.rs`,
`render_transformed_with_post_callback`, the fourth change in the
[vendor record](../../vendor/README.md#slints-femtovg-wgpu-adapter)) checks Slint's
`minimized` window property before it acquires a frame:

- While the property is set it returns `DrawOutcome::Success` without drawing. It reads
  the property inside the window's redraw tracker, so the skipped frame depends on that
  property alone. Other property changes request no redraw while the window is minimized.
- On Windows, winit reports the restore with a resize event. Slint's winit backend then
  clears the property, the tracker becomes dirty, and the backend requests the one frame.

The application needs no code of its own for this. The UI's own samplers already stop
while the window cannot be observed: the geometry sampler (`window_state.rs`) wakes on
the restore's resize.

### Why the renderer, and not the application

The redraw loop was in the renderer and Slint's winit backend, so the fix is there too:

- On Windows the explorer renders through Vulkan when the GPU offers it (WGPU prefers
  Vulkan to DX12). A minimized window's Vulkan surface has no extent, so every acquire is
  suboptimal.
- Slint 1.18.1's adapter reconfigures the swap chain for a suboptimal acquire, which takes
  10–20 ms. The retried acquire fails as well, so it reports the frame occluded.
- Slint's winit backend requests another redraw for every frame that was not drawn
  (`WinitWindowAdapter::draw`), and its renderers ignore the occlusion that the backend
  reports for a zero-size resize on Windows. So one request started a loop that ran at the
  display's refresh rate until the restore.
- Skipping requests in the application would not end a loop that has already started, and
  every window would need the same code.

### Rules for renderer changes

`DrawOutcome::Occluded`, `Timeout` and `Skipped` make the winit backend retry at once. A
renderer state that can last (a minimized, zero-size or unconfigurable surface) must not
report them, or it becomes a busy loop. Report `Success` without drawing, and make the
frame depend on the property whose change ends that state, as the minimized check does.

## Measuring a restore

`MIDNIGHT_RESTORE_PROBE=1` makes `midnight-explorer` print one line to stderr for each
restore of its main window (`crates/midnight-explorer/src/restore_probe.rs`):

```text
restore_probe: first_frame_ms=3.7 draw_ms=3.7 minimized_s=20.5 draws_while_minimized=2 longest_minimized_draw_ms=0.5 minimized_draw_total_ms=0.7
```

| Field | Meaning |
| --- | --- |
| `first_frame_ms` | From the first native event that finds the window no longer minimized to the end of its first draw. |
| `draw_ms` | That first draw alone. |
| `minimized_s` | How long the window was minimized. |
| `draws_while_minimized` | The draws in that time. With the contract above: none, or one per redraw request. |
| `longest_minimized_draw_ms`, `minimized_draw_total_ms` | Their longest and total duration on the UI thread. |

A draw is the UI thread's handling of `RedrawRequested`: Slint renders and presents in
it. The draw ends at the next callback of the explorer's application handler
(`native_events.rs`), which sees every event before Slint. The probe does not change
dispatch.

The probe keeps the user's preferences. Add `MIDNIGHT_IDLE_WAKEUP_PROBE=0:3600` for
in-memory default preferences, and point `LOCALAPPDATA` (Windows) or `XDG_CACHE_HOME`
(Linux) at a scratch folder, as for the
[idle probe](test-execution.md#targeted-test-execution).

The time a restore spends before its first event (the window manager, or a UI thread
busy with an earlier draw) is not in `first_frame_ms`. On Windows, measure it from
another process: `ShowWindow` with `SW_SHOWNOACTIVATE` returns once the window's thread
has handled the restore's sent messages. The
[verification record](../verification/2026-12-02-window-restore.md) has the script. That
script minimizes with `SW_SHOWMINNOACTIVE` and restores without activating, so it never
takes the keyboard from another program.

## Regression test

The native test drives the production renderer and GPU configuration through a real
minimize and restore of the main window. It fails when a minimized window keeps drawing
or the restore draws late:

```powershell
cargo test -p midnight-explorer --bin midnight-explorer --locked -- --ignored --exact --test-threads=1 --nocapture restore_probe::native_tests::a_minimized_main_window_draws_nothing_until_its_restore_draws_at_once
```

It needs an interactive Windows desktop with a GPU, and it shows, minimizes and restores a
window. Run it by itself, as the other desktop tests. The acceptance suite cannot cover
this: it draws in-memory software windows, which have no swap chain.

## Platforms

- **Windows.** Measured, debug and release, with and without activation; see the record.
- **Linux.** The same check applies wherever winit reports the window minimized (X11).
  Wayland gives no minimized state, so its windows keep upstream behavior, and Wayland
  frame callbacks already stop drawing for a hidden surface. Linux was not measured.
