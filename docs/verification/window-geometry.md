# Window placement and persistent geometry

All text, source, Markdown, binary, image and PDF viewer windows, and the file
comparator, open using the main window's physical client size and outer-frame
position. Maximized and fullscreen state are copied before showing the child.
Where the platform reports absolute origins (Windows, X11), the child's client
origin is compared with the main window's once the window manager has placed it,
and a decoration-sized difference is corrected with one move. On Wayland, where no
client can set a position, the child is the main window's transient while the
compositor places it, which centers it over the main window; see
[Viewer placement over the main window](#viewer-placement-over-the-main-window).
The minimum client size is 320 × 200 logical pixels. Compact image/PDF and
comparison controls retain page, fit and zoom actions at that size.

Escape is an unconditional viewer/comparator close action. It is intercepted
before native controls and the configurable shortcut resolver, and is also
handled by the Slint capture callback for toolkit input. Search editors and
toolbar controls therefore retain ordinary typing while Escape still closes.
A configured `viewer.close` chord remains an additional close action.

The main window stores physical client size, outer-frame origin, normal bounds,
maximized/fullscreen flags, and monitor name plus desktop bounds in preferences
version 15. Older settings load without inventing geometry. The window stays
hidden until the initial settings read has reached the UI (or its 10-second
deadline passes) and is placed before it is shown, so no default placement shows
first. Geometry is never written over an unread or rejected settings file.

Unchanged monitor identities and bounds preserve exact physical coordinates. So does
the one monitor at the saved desktop bounds under another name: Windows renumbers its
displays (`\\.\DISPLAYn`) across restarts and dock changes, and two displays can
swap names. When a uniquely named monitor moves or changes size, restoration preserves its
relative offset and clamps the complete window to the available area. If that
monitor is absent or ambiguous (an external display was detached, or the display
is reported under another name or desktop position), the display whose work area
shows the largest part of the saved window keeps it at its saved position, clamped
to that area. A window that no current display shows is centred on the primary
monitor, or on the first available monitor when the backend cannot identify a
primary one; it is never pushed into the work area's top-left corner.
Windows uses the display's work area, excluding the taskbar. Linux uses the
monitor bounds exposed by Winit. Wayland compositors control top-level placement
and may ignore requested positions or withhold the primary display; exact
coordinate restoration cannot be guaranteed there.

Normal bounds are kept separately while maximized/fullscreen. Minimized and
zero-size observations are ignored. Capture uses outer position consistently;
client-to-outer title-bar offsets are never added on successive launches.
UI callbacks capture only native geometry. Preferences serialization and file
writes remain on the existing backend worker. Saves coalesce after 600 ms idle
or 2 seconds of continuous changes, and full command queues are retried every
2 seconds. The newest geometry remains in preferences for the bounded shutdown
flush, which drains event backpressure before enqueueing the final save.

## Focused verification

- `midnight-ui-input/tests/placement.rs`: physical bounds across different DPI
  scales, negative origins, normal/maximized/fullscreen flags, before showing.
- `midnight-viewer-ui/tests/keyboard.rs`: actual manager/search focus with a
  remapped close chord; compact PDF layout at 320 × 200.
- `midnight-compare-ui/tests/keyboard.rs`: configured close and unconditional
  Escape while a real toolbar control has focus; three image modes at 320 × 200.
- `midnight-platform-common/tests/window_geometry.rs`: exact settings round trip,
  legacy migration, malformed bounds, unknown fields and foreign schema rejection.
- Presenter tests: delayed initial reads preserve unrelated saved fields; rejected
  reads cannot publish geometry over unknown settings.
- Explorer policy tests: unchanged monitor coordinates across repeated restores,
  renumbered monitors that swapped names keeping the window on its monitor,
  a removed or detached monitor's window centred on the primary work area, an
  unknown monitor identity whose window a current display shows kept in place, and
  moved/resized monitor clamping.
- Explorer native startup tests (ignored; an interactive Windows desktop): the
  saved placement of an ordinary and of a nearly display-sized window is in place
  before the first frame, as are maximized state and a removed monitor's fallback.
- Explorer shutdown tests: final geometry save makes progress with both command
  and event queues full.

The native `midnight-ui-input` example `window_placement` reported identical
Windows normal bounds `(180, 150, 720, 460)` and identical maximized bounds
`(-14, -14, 3840, 2241)` for parent and child. These are outer x/y plus client
width/height in physical pixels on the tested desktop.

The ignored Windows explorer test
`native_maximized_restore_keeps_normal_bounds_and_repeated_capture_has_no_drift`
exercises the real main-window controller and window manager. Run it by itself
on an interactive desktop with `--ignored --test-threads=1 --nocapture`.
It passed on the Windows desktop: normal bounds `(180, 150, 720, 460)` survived
maximized startup, restoring to normal, twenty subsequent captures and the final
preferences save without position or size drift.

## Viewer placement over the main window

`WindowPlacement::capture` records the main window's outer-frame origin as Winit
reports it (Windows `GetWindowRect`, including the invisible DWM resize borders;
X11 client origin minus `_NET_FRAME_EXTENTS`) and its client origin and size.
`apply` requests that outer origin and client size for the child before it is shown.
A request and the reported origin agree only when the window manager places a
frame by the same extents that it reports:

- **Windows:** both paths use the window rectangle, so the child opens exactly over
  the main window, with no move.
- **X11, Mutter (GNOME on Xorg) and KWin:** `_NET_FRAME_EXTENTS` and the placement
  gravity both use the visible frame, so the request is exact (Mutter 46 source:
  `update_net_frame_extents` and `adjust_for_gravity` in `src/x11/window-x11.c`).
- **X11, Weston's XWayland manager (WSLg):** the reported extents include a 32 px
  shadow that placement does not, so each request landed 32 px up and to the left.
- **Wayland (GNOME's default session):** a client can neither read nor set a
  top-level position, and Winit 0.30 has no `xdg_toplevel` parent. On its own, Mutter
  places a new window by its policy: cascaded 50 px from the main window, centered on
  the screen, or, when it covers most of the work area, maximized (`auto-maximize`).
  Mutter centers a toplevel that has a parent over that parent (KWin is expected to;
  not measured), so `WindowPlacement::shown` gives the viewer one through xdg-foreign
  (`zxdg_exporter_v2`/`zxdg_importer_v2`, which take only the two `wl_surface`s Winit
  lends) on Winit's own connection
  (`crates/midnight-ui-input/src/placement_wayland.rs`). The link is sent once Slint
  has created the native window (at once when it already exists) and before its first
  frame, which maps it; it is dropped 250 ms after the viewer gets keyboard focus
  (Mutter focuses a window once it has mapped and placed it; the maximize configure and
  the focus may come in either order), or after 3 s, so the windows then stack and
  minimize independently and the main window can be raised above the viewer. A viewer
  that Mutter maximized on its own in that time is restored, through winit, to the spot
  it was placed at. Centering is exact while the main window lies within the work area;
  Mutter keeps a new window inside it.
  A maximized or fullscreen main window gives a maximized or fullscreen viewer, with no
  link. A compositor without xdg-foreign places the viewer by its own policy.

The check after showing uses only the client origins, which are exact on every
backend that reports them; both windows carry the same decorations, so equal client
origins and sizes mean equal frames. It samples every 25 ms for at most 2 s, waits
until X11 reports the frame mapped and two samples agree, and then requests the
outer origin shifted by the client error. Errors over 128 px (a pre-placement
origin, or a manager that chose its own spot) are left alone. The offset is kept for
the UI thread, so later viewers open aligned without moving. Maximized and
fullscreen children are not moved. Unit tests in
`crates/midnight-ui-input/src/placement_tests.rs` model consistent, shadow-including
and Windows frames at scales 1.0, 1.25 and 2.25, plus maximized, fullscreen, Wayland
and headless captures.

Measured with the `midnight-ui-input` examples (client origin and size in physical
pixels, main window at the requested outer origin):

| Desktop | Case | Before | After |
| --- | --- | --- | --- |
| Windows 11, 225 % | normal 900 × 600 at (180, 150), 1201 × 777 at (37, 61) | 0 px: identical window rectangle, DWM frame bounds and client area | 0 px, no move |
| Windows 11, 225 % | maximized | 0 px | 0 px |
| WSLg X11 (Weston XWayland manager), 100 % | normal, two sizes | child client (−32, −32) px from the main window's | first viewer moved once by (+32, +32), then 0 px; later viewers 0 px with no move |
| WSLg X11, 100 % | maximized | 0 px | 0 px |

### GNOME Shell 50 on Wayland, 30 November 2026

Measured with the application (debug build of 630ba8ba plus this change) in a private
headless GNOME Shell 50.1 (Mutter 50.1, `gnome-shell --headless --wayland --no-x11
--unsafe-mode --virtual-monitor 2560x1440` under its own `dbus-run-session`; work area
(0, 32) 2560 × 1337, scale 1.0). A virtual keyboard from Clutter's seat pressed Down and
F3 on a text file (Ctrl+Shift+C on a pair for the comparator); GNOME Shell's `Eval` read each window's frame rectangle (x, y, width,
height), maximized state and transient parent, and the stacking order after the main
window was activated again. Fresh settings for every run.

| Main window | Before | After |
| --- | --- | --- |
| Normal at (610, 273), 1340 × 855 (first start) | viewer at (660, 323): cascaded 50 px | (610, 273), 1340 × 855: exact |
| Moved to (90, 120) | viewer at (610, 273): centered on the screen | (90, 120): exact |
| 2400 × 1250 at (20, 60) | viewer maximized at (0, 32), 2560 × 1337 | (20, 60), 2400 × 1250, not maximized: exact |
| Maximized | maximized | maximized |
| Moved to (90, 120), comparator (Ctrl+Shift+C) | — | (90, 120), 1340 × 855: exact |
| Activated after the viewer opened | — | the main window stacks above the viewer; the viewer has no parent |

Cost on the opening path (`WAYLAND_DEBUG=client` timestamps): the main window's first
export, with the registry round trip, took 0.7 ms on the UI thread; later openings reuse
its handle and send two requests without waiting. The spare-viewer fix was confirmed in
the same runs: before it, a never-mapped 0 × 0 "Viewer — Midnight Explorer" window was
listed after the first F3; after it, only the main window and the viewer exist.

The same shell with a GTK 4 pair of 1340 × 820 windows showed the mechanism: a second
window without a parent cascades 50 px; with a parent (transient, modal or not) it opens
exactly over it, also after the parent was moved, but stays above the parent; with the
parent removed 0.5 s after it appeared it stays in place and the parent can be raised
above it.

The owner confirmed the fix on their Ubuntu GNOME Wayland desktop (GNOME Shell 50.1, a 34-inch
monitor at 100 %) the same day, with the 0.7.0 development build (`8cf805f9` plus
`5be02094`): viewers open exactly over the main window.

Not measured: KWin and other compositors, fractional
scaling on Linux and Windows with monitors of different DPI. WSLg forces Slint onto X11, so its Wayland path
cannot be exercised there. To check a desktop, run
`cargo run -p midnight-ui-input --example window_placement`: it opens a window, two
children over it and then both maximized, prints the client bounds and ends with
`Placement matches.` On Wayland it compares sizes and states only; there, check by
eye that the child appears over the window.
