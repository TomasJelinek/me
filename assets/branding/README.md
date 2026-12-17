# Midnight Explorer application icon

The default application icon, Harvest Navigator, pairs an amethyst-and-ivory compass needle
with a gold crescent on a blue folder. It shares Origami Trail's copper and teal tab stripes. The transparent
background works on both light and dark desktops. This is application branding; file
and drive icons continue to come from the operating system.

- `master.png`: the selected generated Harvest Navigator artwork, retained for future
  exports.
- `midnight-explorer.png`: 256-pixel window icon, embedded by Slint. On Wayland,
  the compositor uses the installed desktop entry and this PNG instead; see the
  [Linux launcher instructions](../../docs/user-guide.md#linux-desktop-launcher).
  Linux release archives and `scripts/install-linux-desktop.py` install this file.
- Each design's `ui/` folder holds transparent PNGs at 16, 20, 24, 32, 40, 48,
  64, 72, 96, 128 and 144 pixels. The exporter samples the full artwork at each size so
  the toolbar and icon picker can display smooth edges at their own scale. The About
  sky scales `midnight-explorer.png` itself to the display's exact size, in the
  sub-pixel steps its floating icon needs, and shows the `ui/` image only when it
  cannot.
- `midnight-explorer.ico`: Windows executable icon with 16, 20, 24, 32, 40, 48, 64,
  128 and 256-pixel frames. Embedded at build time using the Windows SDK resource
  compiler; the application does not need to load an external icon file at runtime.
  The executable embeds every design's ICO, this one first, in Options picker order
  ([application.rc](../../crates/midnight-explorer/build/windows/application.rc)).
  A new design adds its `ICON` line there in the same position as in
  `midnight_core::AppIcon`; the `windows_icons` test of `midnight-explorer` checks
  the order and each frame.

The artwork was created with the built-in image generation tool; the design brief and
its final color refinement are retained in [prompt.md](prompt.md#harvest-navigator).
Harvest Navigator replaced the earlier Moon icon as the default in 0.6.0.

To regenerate the size exports on Windows, run `powershell -NoProfile -File
scripts/build-app-icon.ps1` from the repository root. It scales `master.png` to each
size and packages the frames; it does not call an image service. Normal project builds
on Windows and Linux use the committed exports and do not run this maintenance step.
Future macOS application packaging can derive ICNS
sizes from the same master once that platform is implemented.

## Icon shortlist

Choose a design in **Options → Appearance → Application icon**. Harvest Navigator is
the default. Selecting a design previews it on the toolbar and in app windows.
Choose **OK** to keep it across launches or **Cancel** to restore the saved icon.
Windows and X11 support per-window icons. On Wayland the shell uses the icon from
the installed desktop entry. Windows shortcuts can also have their own icon.

| Preview | Icon | Design | Files |
| --- | --- | --- | --- |
| <img src="midnight-explorer.png" width="80" alt=""> | Harvest Navigator (default) | An amethyst-and-ivory compass needle and gold crescent sit on a blue folder with two closely spaced tab stripes. | [PNG](midnight-explorer.png) · [Windows ICO](midnight-explorer.ico) |
| <img src="variants/origami-trail/midnight-explorer.png" width="80" alt=""> | Origami Trail | The split window pairs a thumbnail grid with a file list. An angular gold fold crosses the violet cover. | [PNG](variants/origami-trail/midnight-explorer.png) · [Windows ICO](variants/origami-trail/midnight-explorer.ico) |
| <img src="variants/interleave/midnight-explorer.png" width="80" alt=""> | Interleave | Smooth turquoise and deep teal sheets interlock around a gold fold engraved with a tiny crescent. | [PNG](variants/interleave/midnight-explorer.png) · [Windows ICO](variants/interleave/midnight-explorer.ico) |
| <img src="variants/charcoal/midnight-explorer.png" width="80" alt=""> | Charcoal | A graphite folder shows apricot folders above document rows in the left panel and four picture thumbnails in the right. | [PNG](variants/charcoal/midnight-explorer.png) · [Windows ICO](variants/charcoal/midnight-explorer.ico) |
| <img src="variants/porcelain/midnight-explorer.png" width="80" alt=""> | Porcelain | An ivory folder shows the same file list and thumbnail grid in burnt orange and warm gray. | [PNG](variants/porcelain/midnight-explorer.png) · [Windows ICO](variants/porcelain/midnight-explorer.ico) |

To use a design on a Windows shortcut, open **Properties → Shortcut → Change Icon**:
the dialog lists every design that `midnight-explorer.exe` carries, in picker order.
A pinned taskbar button shows its shortcut's icon, so pick it there as well. The
executable file itself always shows the first design. To rebuild an alternate design's PNG and ICO
from its `master.png`, run the export script from the repository root with its folder
name. For example, to rebuild Origami Trail, run
`powershell -NoProfile -File scripts/build-app-icon.ps1 -Variant origami-trail`.

For Charcoal and Porcelain, run the same script with `-Variant charcoal` or
`-Variant porcelain` to package their checked-in PNG frames into the Windows ICO.
