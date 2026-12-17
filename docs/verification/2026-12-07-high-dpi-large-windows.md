# Large high-DPI windows: viewers, comparison and video — 7 December 2026

This record checks that viewers, the file comparison and video are drawn one image pixel per
screen pixel in a window the size of a 4K display at 225 % scaling (the change in
`b3d42a52`). It also measures and fixes the video frame rate that the larger frames cost,
and, after 0.7.8, 4K video decoded on several threads, video sound on a busy computer, the
HTML viewer and the comparison of two pictures, which failed at this size and is fixed.

## Method

- Machine: Windows 11, Intel Core i7-13800H (20 logical processors), a 3840 × 2400 panel
  at 225 % scaling; Ubuntu 24.04 under WSL 2 on the same machine for Linux; toolchain
  1.99.1.
- **Texels per pixel.** The viewer and comparator probes
  (`crates/midnight-viewer-ui/examples/native_acceptance.rs`,
  `crates/midnight-compare-ui/examples/native_comparator.rs`) take a window size from
  `MIDNIGHT_ACCEPTANCE_SIZE` or `MIDNIGHT_COMPARATOR_SIZE` (`WxH`, logical pixels). With
  a size set, they open their window inactive, on the GPU renderer.
  - For each snapshot the viewer probe prints `Texels <name>: …`: the smallest and largest
    image pixels per screen pixel over the visible tiles, raster strips, retained frame
    and image surface.
  - The comparator prints the same ratio for each pane's text view and, for two pictures,
    for each picture frame (`image-texels`), with the canvas's sub-pixel phase. Its
    `checker-exact` figure is the share of a 64 × 64 block in the middle of a one-pixel
    checkerboard picture, shown at 100 %, that keeps the checkerboard's two exact colors:
    1.000 is drawn texel for pixel, a resampled picture blends them.
  - The HTML viewer probe (`crates/midnight-viewer-ui/examples/native_html_viewer.rs`)
    takes `MIDNIGHT_HTML_SIZE` the same way and prints `Texels html-…`: Chromium's frame
    size against the screen pixels it is drawn on, when the page opens and after it is
    zoomed to 125 % and the window resized.
  - 1.0000 is one image pixel per screen pixel; less is an image drawn smaller than the
    screen area and stretched.
  - The viewer packages were those of the 0.7.8 Windows archive (SHA-256 checked against
    the release's `SHA256SUMS`); the probes were built from this branch.
- **Video.** The `video_playback` example (release build) played a 12 s 2160p30 H.264
  clip, generated with `ffmpeg testsrc2`. It was played on three canvases:
  - 1920 × 1080;
  - 3840 × 2160 (a 4K window, video at its own size);
  - 3762 × 2088 (a maximized viewer on the 4K display, so the video is shrunk to
    3712 × 2088).

  It counts the frames published over 8 s after 2 s of warm-up. On Windows the
  Media Foundation helper played the clip; on Linux, the helper with the distribution's
  FFmpeg 6.1 (the bundled profile has no H.264 decoder).

## Viewers and comparison

The window was 1700 × 1000 logical pixels, 3825 × 2250 screen pixels at 225 %.

| Content | Texels per pixel |
| --- | --- |
| Text, wrapped text, search highlight, binary (the Basic viewer), Source, Markdown | 1.0000 |
| Image at 100 % | 1.0000 |
| Image zoomed to 125 % (deliberately enlarged) | 0.8 |
| PDF page tiles | 1.0000 |
| HTML page: canvas 3762 × 2007, Chromium frame 3762 × 2007 | 1.0000 |
| HTML page zoomed to 125 % in a 900 × 650 window: frame 1962 × 1148 | 1.0000 |
| File comparison, both panes | 1.0000 |
| File comparison of two pictures, Side by side, Swipe and Onion skin | 1.0000, `checker-exact` 1.000 |

Crops of the snapshots at 1:1 showed sharp glyph edges in every case.

Office documents (Word, Excel, PowerPoint and OpenDocument) have no surface of their
own: the Office service turns them into HTML (`midnight-office-preview`,
`office_preview.rs`), which the HTML viewer shows through the same Chromium frame as
the HTML page above. On 9 December a Word document was also measured on its own, on
Windows and Linux
([below](#html-office-documents-two-pictures-and-video-on-both-platforms)).

After 0.7.8 the viewer probe ran again, built from this branch, against the 0.7.8
viewer packages: all thirteen stages passed and every row above measured the same (text
strips and frames, image tiles at 100 %, both PDF pages at 1.0000; the 125 % zoom at
0.8).

On 8 December, after the 0.7.11 release, the viewer and comparator probes were built
from main (`40526b26`) and run at the same window size against the viewer packages of
the published 0.7.11 Windows archive. The image viewer now draws its fitted view on
several threads (`fb50b784`). All thirteen viewer stages passed, and every row above
measured the same: text, wrapped text, search, binary, Source and Markdown strips and
frames, image tiles at 100 % and both PDF pages at 1.0000, and the 125 % zoom at 0.8.
The file comparison's two panes measured 1.0000.

The other probes were run the same way, built from `629f094c`:
- **Two pictures:** the comparison of two identical one-pixel checkerboard pictures
  (1600 × 1000). Side by side, Swipe and Onion skin each measured 1.0000 for both
  picture frames, with `checker-exact` 1.000, in all three rounds of the probe.
- **HTML page:** the page measured 1.0000 when it opened (frame 3762 × 2007). It also
  measured 1.0000 after it was zoomed to 125 % and the window resized (frame
  1962 × 1148).
- **Main window:** at 3825 × 2250 the snapshot was full size. The Details icon (45 × 45),
  the Thumbnails preview (230 × 230) and the drive bar icon (45 × 45) each measured
  exact 1.000.

- **Video:** the `video_playback` example, built from main, ran beside the executable of
  the 0.7.11 Windows archive. It played a 12 s 2160p30 H.264 clip (`ffmpeg testsrc2`)
  for 8 s after warm-up, through Media Foundation. Each frame was the canvas's own size,
  or the largest that fits it, so no frame is drawn smaller and stretched:

  | Canvas | Frames | Published |
  | --- | --- | --- |
  | 1920 × 1080 | 1920 × 1080 | 30.02 per second |
  | 3840 × 2160 | 3840 × 2160 | 30.00 per second |
  | 3762 × 2088 (maximized on the 4K display) | 3712 × 2088 | 29.99 per second |

  The example had fallen behind the viewer. It waited for a paused video to start
  playing, but since `3ea7a0f3` a video plays as it opens, so it counted no frames. Its
  measurement now starts with the first playing snapshot.

On Linux the probes were built from `eed55c9d` in the WSL clone. They ran under Xvfb
at `SLINT_SCALE_FACTOR=2.25` on Mesa's CPU Vulkan adapter, against the viewer packages
of the 0.7.11 Linux archive, at the same 3825 × 2250 window:
- **Viewers:** all thirteen stages passed with the same figures as on Windows. Text,
  wrapped text, search, binary, Source, Markdown, image tiles at 100 % and both PDF pages
  measured 1.0000, and the 125 % zoom 0.8.
- **File comparison:** both panes measured 1.0000.
- **Main window:** the snapshot was 3825 × 2250. The Details icon (45 × 45), the
  Thumbnails preview (230 × 230) and the drive bar icon (45 × 45) each measured exact
  1.000.
- **Video:** `video_playback` ran beside the archive's executable on the same 2160p30
  H.264 clip. The frames were 1920 × 1080, 3840 × 2160
  and 3712 × 2088 on the three canvases. They arrived at 30.00, 30.00 and 27.49 frames
  a second.

The two-picture comparison and the HTML page were again measured on Windows only.

- **HTML.** Chromium paints the page at the canvas's screen size, and the viewer shows that
  frame pixel for pixel; zooming the page and resizing the window keep it so. The probe
  had fallen behind the viewer: it still expected JavaScript off when a page opens
  (since web viewer API 0.4 a page opens offline with JavaScript on) and a single Escape
  to close the viewer (the first one closes Find). It now checks only that the page
  opens offline and presses Escape again until the viewer closes.
- **Two pictures.** Swipe and Onion skin failed at this size with "Invalid image-viewer
  protocol message". Their frame covers the whole canvas, 3798 × 1917 or 7.3 million
  pixels, and one image-viewer reply may carry at most 4,194,304 (`MAX_PIXELS` of the
  image viewer API; Side by side, at half the width, fitted). The comparison now asks for
  such a frame in pieces within the limit and joins them (`image_cache.rs`), sampling the
  same pixel centers as one request. After the change all three modes ran at this size,
  each picture frame the size of its screen area.
- The canvas started half a screen pixel off horizontally and a quarter vertically
  (phase −0.50, 0.25), yet the checkerboard kept its exact colors: the renderer draws an
  image whose size matches its screen area on whole pixels, and Slint lays the canvas out
  in whole screen pixels (a 510.22-pixel canvas is 1,148.0 screen pixels). A change that
  placed the pictures, the viewer's images and video frames on whole pixels explicitly
  was therefore not kept.

On Linux the same probes ran off-screen under Xvfb, at `SLINT_SCALE_FACTOR=2.25`, on
Mesa's CPU Vulkan adapter (`SLINT_WGPU_CPU=1`). The window was again 3825 × 2250. Every
row of the table except the HTML page and the two pictures measured the same, and the
acceptance run passed; the HTML and picture rows were measured on Windows only.

### HTML, Office documents, two pictures and video on both platforms

On 9 December, with 0.7.13 on main, the HTML page, a Word document, the two pictures
and video were measured on Windows and on Linux, at the same 3825 × 2250 window (1700 ×
1000 at 225 %). The probes ran beside the 0.7.12 packages' viewers.
- The HTML and comparator probes were built with the probe changes of `bcef88eb` and
  `404e074f`, on `d942fae4`, before these were rebased onto `446a7101`.
- The video probe was built from `d942fae4` on Windows, and with the HTML probe's change on
  Linux.
- Linux ran under Xvfb on Mesa's CPU Vulkan adapter. The HTML viewer ran in a
  `systemd-run --user --scope -p Delegate=yes` scope, because Chromium needs a delegated
  cgroup.

The fixtures:
- An HTML page of 40 paragraphs with Czech accents.
- A Word document (`.docx`) with a heading, 30 paragraphs and a 5 × 4 table.
- The two 1600 × 1000 one-pixel checkerboards.
- The 12 s 2160p30 VP9 and AV1 clips (`ffmpeg testsrc2`).

The HTML page and the Word document were each opened, searched, zoomed to 125 % and
resized:

| Content | Windows | Linux |
| --- | --- | --- |
| HTML page when it opens (frame 3762 × 2007) | 1.0000, 3 runs | 1.0000, 5 runs; in one, a first frame at 0.4444 for 430 ms |
| HTML page zoomed to 125 % and resized | 1.0000 (frame 1962 × 1148) | 1.0000 (frame 837 × 335) |
| Word document when it opens (frame 3762 × 2007) | 1.0000, 3 runs | 1.0000, 3 runs |
| Word document zoomed to 125 % and resized | 1.0000 (frame 1962 × 1148) | 1.0000 (frame 837 × 335) |
| Two pictures: Side by side, Swipe and Onion skin, 3 rounds each | 1.0000, `checker-exact` 1.000, 2 runs | 1.0000, `checker-exact` 1.000, 3 runs; in two, a first Side by side frame for the earlier canvas for 93–95 ms |

Under Xvfb the resized window came out smaller than on Windows (a 837 × 335 canvas), and
the frame was again its size.

Each viewer re-measures its canvas and scale when they change. On Linux two first frames
were made before the window had settled:
- **The HTML page.** In one run of five, the first frame was made before the window had
  its 2.25 scale: 1672 × 892, the canvas's size at scale 1, stretched over 3762 × 2007.
  The probe now waits for a frame that fits and reports how long it took (`bcef88eb`). A
  fitting frame followed 430 ms after the first. The other four runs, and every Windows
  run, had a fitting frame from the start.
- **The two pictures.** In two of three runs, the first Side by side frames (3757 × 1959
  together) were made for the canvas before the window's layout settled at 3798 × 1917.
  The probe now judges the frames its snapshot drew, and waits for ones that fit
  (`5bcafab7`, `404e074f`). Frames of the new size followed 93 and 95 ms later. Windows
  had none.

The viewer's tick, once idle, is woken by every window event except a redraw, a change
of scale included (`lib.rs`, the winit observer), so a viewer moved to a display of
another scale measures its canvas again.

Video, frames over 8 s after 2 s of warm-up:

| Clip, canvas | Frames | Windows, a second | Linux, a second |
| --- | --- | --- | --- |
| VP9, 1920 × 1080 | 1920 × 1080 | 30.00 | 30.00 |
| VP9, 3840 × 2160 | 3840 × 2160 | 29.99 | 35.91 |
| VP9, 3762 × 2088 (maximized) | 3712 × 2088 | 25.88 | 30.00 |
| AV1, 1920 × 1080 | 1920 × 1080 | 30.01 | 30.00 |
| AV1, 3840 × 2160 | 3840 × 2160 | 30.00 | 30.00 |
| AV1, 3762 × 2088 (maximized) | 3712 × 2088 | 25.62 | 30.00 |

Every frame was the canvas's size, or the largest of the video's shape that fits it.
- The Linux VP9 run on 3840 × 2160 published more frames than the clip has in 8 s; its
  media clock advanced 7.99 s.
- On Windows the FFmpeg helper loads its libraries only from a folder that other accounts
  cannot change. So the package was copied into `%LOCALAPPDATA%`, where
  `midnight-explorer --smoke-test` reported `installation: private`.

## Main window

The new probe `crates/midnight-ui/examples/native_large_window.rs` opens the main window
inactive at a given logical size, with synthetic rows:
- the left panel in Details view;
- the right panel in Thumbnails view.

For one row's icon and one tile's preview, it first shows a solid marker and finds the
box the marker is drawn in. It then shows a single-pixel checkerboard of exactly that
box's size in screen pixels. The `exact` figure is the share of the box that keeps the
checkerboard.

| Window (225 %) | Snapshot | Details icon | Thumbnails preview |
| --- | --- | --- | --- |
| 3825 × 2250, before | 3825 × 2250 | 45 × 45, exact 1.000 | 229 × 229, exact 0.019 |
| 3825 × 2250, after | 3825 × 2250 | 45 × 45, exact 1.000 | 230 × 230, exact 1.000 |
| 3015 × 1845, after | 3015 × 1845 | 45 × 45, exact 1.000 | 230 × 230, exact 1.000 |
| 3825 × 2250, Linux (Xvfb), after | 3825 × 2250 | 45 × 45, exact 1.000 | 230 × 230, exact 1.000 |

- The window is drawn at its full physical size: no smaller surface is stretched.
- File names are sharp at 1:1.
- The Thumbnails preview was sized and placed in logical pixels. At 225 % its box ended
  between screen pixels (229.5 wide), so every preview was resampled into it, whatever its
  window size. It is now sized from the box's screen pixels, rounded up, and placed on
  whole screen pixels (`file-entry.slint`).
- The other host bitmaps in the main window were checked in the source: toolbar,
  function-key, column-heading, notice and menu icons use boxes rounded to whole device
  pixels, as the host requests them (`icon_view::device_edge`). The filter, navigation
  and other glyphs are bundled vector images, drawn at their box's size.
- The application icon is a bitmap in three places: the toolbar's About button, the
  Options page and About. The first two were measured later and fixed
  ([below](#the-application-icon-options-and-about)).

### Touch density and other scales

The probe now also measures a drive bar icon, with a marker of its own color, and
`MIDNIGHT_UI_DENSITY=1` selects touch density; other scales came from
`SLINT_SCALE_FACTOR`. Two boxes ended between screen pixels with touch density, so the
icon the host requested at the rounded size was resampled into them:
- the Details row icon: 38 logical pixels, 85.5 screen pixels at 225 % (and 47.5 at
  125 %, 66.5 at 175 %; at normal density a 16-pixel font gives 49.5 at 225 %);
- the drive bar icon: 26 logical pixels, 58.5 at 225 % (32.5 at 125 %, 45.5 at 175 %).

Both boxes are now rounded to whole screen pixels where they are drawn
(`file-entry.slint`, `location-controls.slint`).

| Window | Density | Details icon | Thumbnails preview | Drive bar icon |
| --- | --- | --- | --- | --- |
| 3825 × 2250 at 225 %, before | touch | 85 × 85, exact 0.019 | 230 × 230, exact 1.000 | 58 × 58, exact 0.020 |
| 3825 × 2250 at 225 %, after | normal | 45 × 45, exact 1.000 | 230 × 230, exact 1.000 | 45 × 45, exact 1.000 |
| 3825 × 2250 at 225 %, after | touch | 86 × 86, exact 1.000 | 230 × 230, exact 1.000 | 59 × 59, exact 1.000 |
| 1200 × 800 at 125 %, after | normal / touch | 25 / 48, exact 1.000 | 128, exact 1.000 | 25 / 33, exact 1.000 |
| 1200 × 800 at 175 %, after | normal / touch | 35 / 67, exact 1.000 | 179, exact 1.000 | 35 / 46, exact 1.000 |
| 1200 × 800 at 225 %, after | normal / touch | 45 / 86, exact 1.000 | 230, exact 1.000 | 45 / 59, exact 1.000 |

### Icons at the edges the host asks for

On 9 December the probe stopped sizing each icon's checkerboard from its drawn box.
Each icon is now made at the edge the host asks the platform's icon provider for
(`midnight_ui::icon_view`: the Details row's, the Thumbnails tile's and the drive
bar's). Both providers render shell or theme artwork at exactly that edge: Windows up
to 256 pixels, Linux up to 512. So `exact` 1.000 means a real icon is drawn one to
one. The probe also measures a Thumbnails tile's icon, that of an entry without a
preview (a folder here), with a marker of its own color.

The tile's icon box was the thumbnail size in logical pixels, centred in the tile: at
110 % a 96-pixel tile icon was asked for at 106 screen pixels and drawn in a 105.6-pixel
box, `exact` 0.031. The box is now rounded to whole screen pixels and placed on them,
as the preview's is (`file-entry.slint`).

Windows, debug build, windows of 1200 × 800 and 1700 × 1000 logical pixels (the same
figures in both), normal / touch density:

| Scale | Edges asked for (entry, tile, drive) | Details icon | Tile icon | Preview | Drive icon |
| --- | --- | --- | --- | --- | --- |
| 100 % | 20 / 38, 96, 20 / 26 | 1.000 | 1.000 | 1.000 | 1.000 |
| 110 %, before | 22, 106, 22 | 1.000 | 0.031 (105 × 105) | 1.000 | 1.000 |
| 110 % | 22 / 42, 106, 22 / 29 | 1.000 | 1.000 | 1.000 | 1.000 |
| 125 % | 25 / 48, 120, 25 / 33 | 1.000 | 1.000 | 1.000 | 1.000 |
| 150 % | 30 / 57, 144, 30 / 39 | 1.000 | 1.000 | 1.000 | 1.000 |
| 175 % | 35 / 67, 168, 35 / 46 | 1.000 | 1.000 | 1.000 | 1.000 |
| 225 % | 45 / 86, 216, 45 / 59 | 1.000 | 1.000 | 1.000 | 1.000 |

Every drawn box equals the edge asked for.

Platform artwork stops short of the largest tiles: Windows shell artwork at 256 pixels,
Linux theme artwork at 512 (`MAX_ICON_EDGE`). A tile icon above that was delivered at
the limit and enlarged into its box. An icon of at least 256 pixels smaller than its box
is now drawn at its own size, centred; a smaller one is an edge delivered for another
place, shown until the box's own arrives, and fills the box meanwhile. The probe
(`MIDNIGHT_PROBE_THUMBNAIL_SIZE`, and `MIDNIGHT_PROBE_ICON_LIMIT` for the platform's
largest artwork) makes the tile icon at that limit. A window of 1700 × 1000 logical
pixels, normal density:

| Scale | Thumbnail size | Box | Artwork limit | Tile icon drawn | Exact |
| --- | --- | --- | --- | --- | --- |
| 100 % | 256 | 256 | 256 | 256 | 1.000 |
| 110 % | 256 | 282 | 256 | 256 | 1.000 |
| 150 % | 256 | 384 | 256 | 256 | 1.000 |
| 225 % | 256 | 576 | 256 | 256 | 1.000 |
| 225 % | 256 | 576 | 512 | 512 | 1.000 |
| 225 % | 192 | 432 | 256 | 256 | 1.000 |
| 125 % | 192 | 240 | 256 | 240 | 1.000 |
| 225 % | 96 | 216 | 256 | 216 | 1.000 |

At the 256 thumbnail size the measured tile was partly below the panel's edge, so its
visible part was measured; the probe now measures a tile in the first row.

**The platform's own icons.** With `MIDNIGHT_PROBE_REAL_ICONS=1` the probe loads the
folder and drive artwork through the platform's icon provider (the Windows shell; the
Linux icon theme, Adwaita under WSL), at the edge the backend asks for
(`IconService::icon_edge`), premultiplied as the presenter keeps it. Each box is first
snapshotted under a transparent icon of the artwork's size; `exact` is the share of the
box equal, within 3 per channel, to the artwork composited over that background. A
window of 1700 × 1000 logical pixels; the drawn box and the artwork's size were equal in
every case:

| Scale, density, thumbnail size | Details icon | Tile icon | Drive icon | Windows | Linux (WSL, Xvfb) |
| --- | --- | --- | --- | --- | --- |
| 100 %, normal, 96 | 20 | 96 | 20 | 1.000 | 1.000 |
| 100 %, touch, 96 | 38 | 96 | 26 | 1.000 | — |
| 110 %, normal, 96 | 22 | 106 | 22 | 1.000 | 1.000 |
| 125 %, touch, 96 | 48 | 120 | 33 | 1.000 | 1.000 |
| 150 %, normal, 96 | 30 | 144 | 30 | 1.000 | 1.000 |
| 175 %, normal / touch, 96 | 35 / 67 | 168 | 35 / 46 | 1.000 | 1.000 (normal) |
| 225 %, normal / touch, 96 | 45 / 86 | 216 | 45 / 59 | 1.000 | 1.000 |
| 225 %, normal, 192 | 45 | 256 Windows, 432 Linux | 45 | 1.000 | 1.000 |
| 110 %, normal, 256 | 22 | 256 Windows, 282 Linux | 22 | 1.000 | 1.000 |
| 225 %, normal, 256 | 45 | 256 Windows, 512 Linux | 45 | 1.000 | 1.000 |

The Windows tile icons of 256 pixels were drawn at their own size in boxes of 282 to
576 pixels, the Linux one of 512 in a 576-pixel box. Under Linux the synthetic run with
the 512-pixel limit gave the same 1.000 for every icon and the preview at the same
cases.

File types' own icons (`MIDNIGHT_PROBE_REAL_ICON_TYPE`) in the Details row and the
tile, for `.txt`, `.pdf`, `.exe`, `.png`, `.zip` and a file without an extension, at
110 % and 125 % (thumbnail size 96) and 225 % (96 and 256): every one exact 1.000 on
Windows and Linux, the box equal to the artwork (at 225 % with size 256: 256 pixels on
Windows, 512 on Linux).

The viewer's Copy, Paste and Save as
buttons (0.7.13) snap their glyphs to whole device pixels at 100, 110, 125, 150, 175
and 225 % (`a_wide_image_footer_shows_copy_paste_and_save_as_beside_the_zoom_actions`).

### System icons in dialogs

Most action icons are Midnight Explorer's own glyphs (SVG), which Slint draws at their
box's size in screen pixels. Where an action has no glyph, the platform's artwork shows
instead (`NativeActionImage`):
- beside a dialog's title (24 or 32 px);
- the copy dialog's icon (24 px);
- a job's icon in Jobs (the toolbar icon size);
- a user command's icon on its toolbar;
- the navigation buttons that have no glyph;
- location pictures in touch density (26-pixel artwork in a 20-pixel box).

The host keeps one bitmap of action artwork, at the largest action box (32 px,
`icon_view`'s `action` edge), so every smaller box drew it reduced by the renderer and
soft. The dialog title's box was also left in logical pixels (26.4 screen pixels at
110 %).

`NativeActionImage` now draws host artwork through `PreviewFit.icon`: a copy fitted
inside the box's screen pixels, aspect kept, never enlarged
(`midnight_ui::preview_fit::install_icons`). It is installed in the main window and in
each window that draws such artwork (Find, its log, Checksums, command output, the
question windows, Jobs and job progress). The dialog title's and the copy dialog's
boxes are whole screen pixels. A copy is made at once: an icon is at most a few dozen
pixels.

The main-window probe (`MIDNIGHT_PROBE_ACTION_ICON=1`) opens the embedded operation
dialog with action artwork made at the edge the host asks for. Every pixel of the
artwork has green 255, which any reduction keeps, so those pixels give the drawn box.
`exact` is the share of that box equal, within 2 per channel, to the host's fitted copy
of the artwork (`MIDNIGHT_PROBE_NO_FIT=1` for "before"). Debug builds, a window of
1700 × 1000 logical pixels. On Windows the probe was built from `bfda8c02`. On Linux it
was built from `972d5af5` in a WSL clone and run under Xvfb on Mesa's CPU Vulkan
adapter. Normal and touch density measured the same:

| Scale | Artwork | Drawn box | Windows before | Windows now | Linux before | Linux now |
| --- | --- | --- | --- | --- | --- | --- |
| 100 % | 32 × 32 | 24 × 24 | 0.321 | 1.000 | 0.325 | 1.000 |
| 110 % | 35 × 35 | 26 × 26 | 0.098 | 1.000 | 0.096 | 1.000 |
| 125 % | 40 × 40 | 30 × 30 | 0.321 | 1.000 | 0.327 | 1.000 |
| 150 % | 48 × 48 | 36 × 36 | 0.320 | 1.000 | 0.322 | 1.000 |
| 175 % | 56 × 56 | 42 × 42 | 0.319 | 1.000 | 0.321 | 1.000 |
| 225 % | 72 × 72 | 54 × 54 | 0.317 | 1.000 | 0.321 | 1.000 |

A unit test checks the fit's sizes: 72 into 54, its own size kept, never enlarged, and
aspect kept (`host_icons_are_fitted_inside_their_box_and_never_enlarged`). The
`midnight-ui` integration tests for dialogs, operations, jobs, copying and icons passed
(280).

The same Linux runs also measured the application icon at every scale above, in both
densities, with the same figures as on Windows:
- the toolbar's About icon and the Options icon: exact 1.000, their boxes the size made
  (36 and 72 or 90 pixels at 225 %);
- About: 0.977–0.991, its misses the passing cloud, as on Windows.

### Every image box in the main window

On 9 December, with 0.7.14 on main, a headless test measured every image the main window
draws, in both densities, at 110, 125, 150, 175 and 225 %
(`crates/midnight-ui/tests/image_pixel_grid.rs`, Slint's software renderer). It loads the
platform's artwork for every action at every edge the host asks for, a drive's picture
and a user command's icon, all as bitmaps. For each image (44 to 55 a frame) it checks
that the box is a whole number of device pixels and that a bitmap is drawn at exactly
its box's size. The renderers put an image's origin on the pixel grid themselves:
FemtoVG's `pixel_align_origin` (`vendor/i-slint-renderer-femtovg/itemrenderer.rs`) and
the software renderer's rounded target.

It found one place that drew host artwork without the fitted copy: the **Drive or volume**
picker at the left of each panel, which showed the menu action's artwork through a plain
`Image`. It drew 35 × 35 artwork in a 20 × 20 box at 110 %, and 72 × 72 in 41 × 41 at
225 %, so the renderer shrank it. The picker now draws `PreviewFit.icon`'s copy, as
`NativeActionImage` does (`controls.slint`). An action button without a bundled glyph,
which shows host artwork in its place, now does the same (`action-icons.slint`); none of
the main window's buttons lacks a glyph, so the test does not reach that case.

With both changes, every box in both densities and at every scale is whole device pixels,
and every bitmap is drawn at its own size. Run against the picker as it was, the test
fails with the sizes above.

A second test opens the Jobs window at the same scales with three jobs whose icons are
host artwork made at the largest action box (round(32 px × scale)). Every job icon is drawn
at its box's size, and every box is whole device pixels.

On 10 December, with 0.8.0 released, the same file gained three tests, run at 110, 125,
150, 175 and 225 %:

- **Narrow footers.** Jobs, Find (with a result selected), the Find Log and Checksums,
  each at 900, 620, 460, 360 and 320 px wide, where their footers show their actions'
  glyphs without captions. It found the Checksums menu's check mark and chevron, the
  content filter's clear glyph, the panel filter's glyph and the panel search glyph in
  boxes of 12, 14 or 16 logical pixels, which are 13.2, 15.4 and 17.6 device pixels at
  110 %. They now round their boxes to device pixels.
- **Every Options page.** It found the Archives page's check boxes drawing the stock
  Fluent mark, an 11 × 8 glyph whose box is never whole: 13.20 × 9.60 at 110 %,
  15.00 × 10.91 at 125 %, 27.00 × 19.64 at 225 %. The Archives check boxes and the viewer
  plugins' enable boxes now draw their own mark as a path, as every other check box in
  the application already did (`WrappingCheckBox`), and keep the stock check box under
  it, transparent, for the keyboard and accessibility.
- **The main window's toolbar** includes 0.8.0's View image from clipboard button among
  the images measured.

The tests also found Slint's stock `ComboBox` drawing its 12 px arrow in a box of 13.2
device pixels at 110 % (every picker: Options, Find's match mode, the Checksums page, the
viewer's mode and font). Every picker is now the application's own
(`ui/themed-combo-box.slint`): the same keys, wheel, list and accessible role, the
theme's colours, and an arrow whose box is rounded to device pixels. The tests list no
exception.

The viewer was measured the same way (`crates/midnight-viewer-ui/tests/ui_polish.rs`,
`the_viewer_toolbars_and_video_bar_draw_…`): its toolbar in text, source, Markdown, HTML
and picture mode, and a playing video with sound, at 320 × 240, 480 × 320 and
900 × 600, at the same five scales. Every glyph (the file and mode buttons, Copy, Paste
and Save as, the pickers, Back 10 seconds, Pause, Forward 10 seconds, Mute, Full screen)
draws in a whole device pixel box. The viewer's content was already measured texel for
pixel ([Viewers and comparison](#viewers-and-comparison)); its tests
`native_rasters_map_each_texel_to_one_physical_pixel_on_fractional_canvases` and
`native_rasters_draw_one_pixel_checkerboards_exactly_at_fractional_canvas_origins`
passed again on 10 December.

Jobs rows, the copy dialog's conflict icon, user commands, location pictures and the
navigation buttons draw host artwork through `NativeActionImage`, sized
`round(size / 1phx) * 1phx`: a whole number of device pixels, holding a copy fitted to
it. Each window that draws one installs the fit: the main window (which also hosts the
operation, copy, hot path and filter forms), Find, its log, Checksums, command output,
the question windows, Jobs and job progress. Help draws no host artwork; its Close
button shows the bundled glyph.

### The application icon, Options and About

On 9 December the probe gained three more boxes: the application icon on the toolbar's
About button, on the Options page (General) and in the About sky. The first two took the
smallest prefiltered size (16 to 144 pixels) at least as large as their box
(`AppBranding.display-image`), and the boxes were in logical pixels. The image was drawn
one to one only where the box was exactly one of those sizes; otherwise it was reduced,
by the source:
- the toolbar icon (16 logical pixels): 36 pixels from the 40-pixel image at 225 %, 28
  from 32 at 175 %, and 17.6 from 20 at 110 %;
- the Options icon (the control height, at least 32 logical pixels): 56 from 64 at
  175 %, 35.2 from 40 at 110 %, and 90 from 96 with touch density at 225 %.

Both boxes are now rounded to whole screen pixels (`navigation-controls.slint`,
`options-dialog.slint`). Their image is made by the host at exactly that size from the
icon's full-size image, with the About sky's filter (`AppBranding.sharp-image` and
`fitted`, `about_logo.rs`); the prefiltered image stands in only when the host cannot
make one.

The probe replaces the host's images by a one-pixel colored ring around a checkerboard,
made at the size asked for, opens Options and then About, finds each ring and compares
its box with the image. Built from main after `b0877679` with this change; Windows,
femtovg-wgpu, the scale from `SLINT_SCALE_FACTOR`:

| Window | Density | Toolbar icon | Options icon | About icon |
| --- | --- | --- | --- | --- |
| 1700 × 1000 at 225 % (3825 × 2250) | normal | 36 × 36, exact 1.000 | 72 × 72, exact 1.000 | 162 × 162, exact 0.978–0.991 |
| 1200 × 800 at 225 % | touch | 36 × 36, exact 1.000 | 90 × 90, exact 1.000 | 162 × 162, exact 0.978–0.991 |
| 1200 × 800 at 175 % | normal | 28 × 28, exact 1.000 | 56 × 56, exact 1.000 | 126 × 126, exact 0.978–0.991 |
| 1200 × 800 at 150 % | normal | 24 × 24, exact 1.000 | 48 × 48, exact 1.000 | 108 × 108, exact 0.977–0.991 |
| 1200 × 800 at 125 % | normal | 20 × 20, exact 1.000 | 40 × 40, exact 1.000 | 90 × 90, exact 0.978–0.990 |
| 1200 × 800 at 110 % | normal | 18 × 18, exact 1.000 | 35 × 35, exact 1.000 | 79 × 79, exact 0.978–0.991 |

- Every box is the size its image was made at, so no icon is reduced or enlarged.
- About was measured in three snapshots. Its misses are the checkerboard's black pixels
  raised to about 26 in a patch that moves between snapshots (from columns 0–14 to
  17–55 of the box at 225 %): the sky's translucent cloud passing in front of the icon,
  as designed. The rest of the box is exact.
- The unit test `a_fitted_icon_is_exactly_its_square_and_kept_for_reuse` checks the
  host's copy: exactly the square asked for, with its coverage, reused when asked again.
- Text in Options and About is drawn by the same renderer into the full-size window
  (the snapshots above are the window's physical size), so it is not stretched.

(The "before" row's Details icon was measured before the row-icon change and its drive
bar icon before the drive bar change, each with the other change already in place.)

### Real previews

The checkerboards above are made at their box's size, so they show where an image is
drawn and whether its box is whole screen pixels. A real preview is not made at that
size:
- The host decodes previews at the next cache size of 96, 128, 192, 256, 384, 512, 768
  or 1,024 pixels at or above the tile's preview edge in screen pixels. At 225 % a
  322-pixel box receives a 384-pixel frame.
- The renderer then reduced the frame into its box: FemtoVG on WGPU samples bilinearly
  without mipmaps, so detail was lost unevenly.

The tile now asks the host for the frame fitted on the CPU to the box's exact screen
pixels (`PreviewFit`, `preview_fit.rs`) and draws that copy one to one. The copy uses
the Catmull-Rom filter of the About icon, now shared as `image_fit.rs`, with the edge
weights kept inside the picture. Previews smaller than their box (tiny sources) are
drawn as before.

Copies are kept by source identity and size, up to 96 MiB and 1,024 copies. A window
resize changes every tile's box, so fits share 6 ms of each 16 ms; a tile beyond that
is drawn from its frame until it is asked again 50 ms later.

The probe now also shows real photos (`MIDNIGHT_PROBE_PHOTOS`): crops of a Windows
wallpaper, 3:2 and 2:1, 1,024 pixels wide, scaled to the size the host requests for the
tile. A solid marker of the frame's size gives the drawn box, and `exact` is the share of
the box equal, within 2 per channel, to the host's copy fitted to it.
`MIDNIGHT_PROBE_NO_FIT=1` leaves the fit out, as before. Windows, release build:

| Scale, window, density | Frame | Box | Before | After |
| --- | --- | --- | --- | --- |
| 225 %, 1700 × 1000 | 384 × 256 / 384 × 192 | 322 × 215 / 322 × 161 | 0.743 / 0.831 | 1.000 / 1.000 |
| 225 %, 1200 × 800 | 384 × 256 / 384 × 192 | 345 × 230 / 379 × 190 | 0.851 / 0.670 | 1.000 / 1.000 |
| 225 %, 1200 × 800, touch | 384 × 256 / 384 × 192 | 345 × 230 / 374 × 187 | 0.851 / 0.813 | 1.000 / 1.000 |
| 225 %, 1700 × 1000, touch | 384 × 256 / 384 × 192 | 319 × 213 / 319 × 160 | — | 1.000 / 1.000 |
| 175 %, 1200 × 800 | 384 × 256 / 384 × 192 | 269 × 179 / 295 × 148 | 0.662 / 0.646 | 1.000 / 1.000 |
| 150 %, 1200 × 800 | 256 × 171 / 256 × 128 | 229 × 153 / 253 × 127 | 0.844 / 0.633 | 1.000 / 1.000 |
| 125 %, 1200 × 800 | 256 × 171 / 256 × 128 | 192 × 128 / 211 × 106 | 0.609 / 0.619 | 1.000 / 1.000 |
| 110 %, 1200 × 800 | 192 × 128 / 192 × 96 | 170 × 113 / 186 × 93 | 0.630 / 0.804 | 1.000 / 1.000 |

Linux (WSL 2, Xvfb, software WGPU adapter), release build:

| Scale, window, density | Box | Before | After |
| --- | --- | --- | --- |
| 225 %, 1700 × 1000 | 322 × 215 / 322 × 161 | 0.741 / 0.828 | 1.000 / 1.000 |
| 225 %, 1200 × 800 | 345 × 230 / 379 × 190 | 0.850 / 0.670 | 1.000 / 1.000 |
| 225 %, 1200 × 800, touch | 345 × 230 / 374 × 187 | — | 1.000 / 1.000 |
| 150 %, 1200 × 800 | 229 × 153 / 253 × 127 | 0.842 / 0.631 | 1.000 / 1.000 |

- A fit took 0.4 to 3.1 ms in the Windows release build: about 0.5 ms for a 192-pixel
  frame, 1 ms for a 256-pixel one and 1.3 to 3.1 ms for a 384-pixel one; under WSL
  1 to 5 ms.
- "Before" boxes are sometimes one pixel narrower or shorter than "after" ones: the
  marker reduced by the renderer fades its last column or row below the marker's
  threshold. The "before" figure compares with a copy fitted to that box.
- The unit tests `a_preview_is_fitted_to_its_box_and_kept_for_reuse`,
  `fits_share_a_budget_of_each_span`, `the_kept_copies_stay_within_their_budget` and
  `a_resized_image_has_exactly_the_size_asked_for` check the copy's size, reuse, budget
  and edges.

## Video on Windows

Frames 3840 × 2160 and larger were already published at 30 frames a second. A shrunk 4K
frame was not: the converter's box filter ran on one thread at about 50 ms a frame. Frames
of at least 512 Ki output pixels that are not turned are now converted in up to four bands
of rows, one thread each (`media_foundation/convert.rs`). A test checks that the banded
output equals the single-thread output for every layout, natively and shrunk.

Old and new helpers were run in turn on the 3762 × 2088 canvas:

| Helper | Frames a second | Gaps, 5th / median / 99th / largest (ms) |
| --- | --- | --- |
| Before | 19.98 | 47.6 / 49.6 / 55.9 / 70.4 |
| After | 30.01 | 31.6 / 33.4 / 36.3 / 36.5 |

After the change, the 1920 × 1080 and 3840 × 2160 canvases also played at 30.00.

## Video on Linux

On Linux the time was not in the conversion: the helper converted a 4K frame in 7 ms
natively and in 14 ms shrunk to 3712 × 2088. The scaler mode (bilinear, fast bilinear,
area or point) changed that by less than 2 ms.

At the 3840 × 2160 canvas the helper used 66 % of a core and the viewer's reader 28 %,
yet a frame arrived only every 43.6 ms. Each 33 MB frame crossed the default 64 KiB pipe
in about 500 hand-offs.

The host now asks for a 1 MiB output pipe for the video helper
(`midnight_worker_platform::widen_output`), the most an unprivileged process may ask by
default. The capacity counts against the user's pipe budget, so other workers keep the
default.

Runs with 64 KiB and 1 MiB pipes were interleaved, with the pipe set through `/proc` in
each run:

| Pipe | 3840 × 2160 | 3762 × 2088 |
| --- | --- | --- |
| 64 KiB | 19.1–20.6 fps | 16.3–18.3 fps |
| 1 MiB | 26.1–26.3 fps | 22.3–23.4 fps |

A 1920 × 1080 canvas plays at 30.00 frames a second either way.

The rest of the gap is that every step happens in turn:
1. The host asks for one video frame at a time (`video_session.rs`).
2. The helper decodes and converts it, about 11 ms plus 7–14 ms.
3. The helper sends it through the pipe.
4. Only then does the host ask for the next frame.

A trial build wrote frames on a second helper thread, started before the sandbox, whose
seccomp policy refuses `clone` afterwards. It played the same as before: 25.3–25.9 and
22.4 frames a second. Nothing can overlap while the host waits for each frame before
asking for the next, so the change was not kept.

Overlap would need the host to ask for frames ahead. That changes playback scheduling and
is left for later; it is listed as a known issue of 0.7.8.

## 4K video on several threads

Measured after the 0.7.8 release on its build (`35ab8e43`), with 2160p30 clips of H.264,
VP9 and AV1 (12 s, `ffmpeg testsrc2`) on the maximized 3825 × 2250 canvas (a viewer on
the 4K display at 225 %; the video is shrunk to 3825 × 2152) and on 3840 × 2160, frames
a second:

| 0.7.8 | H.264 | VP9 | AV1 |
| --- | --- | --- | --- |
| Windows, maximized / 4K | 30 / 30 | 8.6 / 18.9 | 30 / 30 |
| Linux, maximized / 4K | 15.2 / 28.9 | 7.9 / 19.9 | 14.8 / 28.0 |

At 1920 × 1080 Linux played H.264 and AV1 at 30 and VP9 at 23.6. Windows decodes H.264
and AV1 in Media Foundation, on several threads already; VP9, and on Linux H.264 and
AV1 (with the distribution's FFmpeg), went through one FFmpeg thread.

The change (main after 0.7.8):

- The playback helpers that decode with FFmpeg ask it for frame and slice threads and
  scale in slices, one thread per logical processor up to eight
  (`playback_worker::playback_threads`). Thumbnails keep one thread.
- On Linux the playback helpers enter the sandbox with the worker SDK's new
  `enter_allowing_threads` (0.2.2), which admits threads of the helper's own process
  only ([SECURITY.md](../../SECURITY.md#playback-helper-threads)).
- On Linux the platform helper allows glibc two allocator arenas. With an arena per
  thread its address space peaked at 1,000 to 1,008 MiB of its 1 GiB limit, where a
  thread or frame could fail to start; with two it peaks at 681 to 700 MiB (428 to
  461 MiB on one thread, 17 threads now).
- The bundled FFmpeg was then still built without thread support (`--disable-pthreads`,
  `--disable-w32threads`) and without assembly (`--disable-x86asm`), so the bundled
  helper, which plays VP9, still decoded on one thread: VP9 did not change. The next
  change built it with threads ([VP9 on several threads](#vp9-on-several-threads)).

0.7.8 and this change were run in turn, each with its own probe and helpers. The machine
also ran other builds, so absolute rates vary between rows; the pairs ran back to back.
Linux (WSL), platform helper, after the arena change:

| Clip, canvas | 0.7.8 | Now |
| --- | --- | --- |
| H.264, 3825 × 2250 | 14.97 | 30.00 |
| H.264, 3840 × 2160 | 27.37 | 30.00 |
| AV1, 3825 × 2250 | 13.85 | 28.64 |
| AV1, 3840 × 2160 | 22.75 | 30.00 |

Under heavier load from other builds, before the arena change, the pairs were 9.5 / 19.2
(H.264) and 9.7 / 21.1 (AV1) maximized and 19.5 / 25.9 and 16.1 / 27.1 at 3840 × 2160.
VP9 stayed the same within the noise on both platforms (Linux 5.4 / 5.4 maximized, 10.9 /
9.9 at 4K; Windows 4.4 / 6.6 and 13.8 / 15.7, the older run under more load), and
Windows H.264 and AV1 stayed at 30.0. Every frame came at the size it is drawn
(3825 × 2152 on the maximized canvas, 3840 × 2160 and 1920 × 1080 on the others): no
frame is drawn smaller and stretched.

## VP9 on several threads

The bundled FFmpeg 9.0.2 is now configured with the platform's threads
(`--enable-pthreads` on Linux, `--enable-w32threads` with MSVC), still without assembly.
`build-media-ffmpeg.sh` stops when `config.h` lacks `HAVE_THREADS` or the platform's
thread model, and `prepare-thumbnail-ffmpeg.py` refuses a prefix without them, so a
prefix built before is rebuilt.

Method: the release `video_playback` probe and helpers of this change, and the same
12 s 2160p30 VP9 clip (`ffmpeg testsrc2`, libvpx-vp9 at 20 Mbit/s), on the three
canvases for 8 s after 2 s of warm-up. Only the five FFmpeg libraries beside the helper
differed between the runs: the 0.7.8 build without threads ("before") or the new one
("now"), in turn, three rounds each. Windows used the MSVC build; Linux ran under WSL
(Ubuntu 24.04, 20 logical processors). The helper was sampled every 100 ms: on Windows
its thread count and private bytes, on Linux its `/proc` `Threads` and `VmPeak`. Every
frame came at the size it is drawn. Frames a second:

| Canvas | Windows before | Windows now | Linux before | Linux now |
| --- | --- | --- | --- | --- |
| 3825 × 2250 (maximized, 225 %) | 7.25, 6.62, 7.29 | 15.62, 18.96, 16.75 | 6.00, 7.86, 7.87 | 18.78, 21.02, 21.46 |
| 3840 × 2160 | 14.31, 15.53, 15.18 | 20.37, 30.01, 22.50 | 8.98, 18.61, 18.01 | 30.65, 30.00, 29.34 |
| 1920 × 1080 | 11.10, 16.56, 13.57 | 29.90, 30.00, 30.00 | 18.34, 21.05, 20.32 | 30.00, 30.00, 30.00 |

The Windows machine also ran other work (processor load 2–86 % before a run), which
explains most of the spread in a column.

The bundled helper:

| | Windows before | Windows now | Linux before | Linux now |
| --- | --- | --- | --- | --- |
| Threads | 4 | 19 | 1 | 16 |
| Peak memory, 4K canvases | 133 MiB private | 231–235 MiB private | 140 MiB `VmPeak` | 392–443 MiB `VmPeak` |
| Peak memory, 1920 × 1080 | 85 MiB private | 185–186 MiB private | 92 MiB `VmPeak` | 334–397 MiB `VmPeak` |

On Linux the host limits the bundled helper's address space to 512 MiB. With glibc's
default of an allocator arena per thread (each reserving 64 MiB), every run of the
thread-enabled build failed with "Media worker failed during decoding" at all three
sizes, the last samples at 267 to 487 MiB with 9 threads. The bundled helper now allows
two arenas before any thread starts, as the platform helper already did
(`playback_worker::limit_malloc_arenas`); the table is with two. The largest peak,
443 MiB, leaves 69 MiB of the limit. On Windows the job limit of 512 MiB counts
committed memory; the helper peaked at 235 MiB.

The thumbnail helpers ask FFmpeg for one decoding and one scaling thread, so the
thread-enabled libraries start none. In the Linux sandbox, which a thumbnail helper
enters with `enter` and which kills it if it starts a thread, the bundled thumbnail
helper decoded samples 0, 3 and 5 of the 4K VP9 clip, and the sandboxed raw-video
fixtures (`midnight-thumbnail-host` `native_video` tests) passed. New plugin tests check
that a picture scaled on four threads equals the one scaled on one, and that the linked
runtime reports its thread option.

### Assembly

A maximized window still shows 16–21 frames a second. As an estimate of what assembly
would add, the distribution's FFmpeg 6.1 under WSL decoded the clip with its native VP9
decoder and scaled it bilinearly to RGBA, on 8 decoding and 8 scaling threads, with its
assembly and with it switched off (`-cpuflags 0`): 76.2 and 54.4 frames a second at
3825 × 2152, 247.4 and 150.2 at 3840 × 2160; decoding alone on one thread 90.2 and 45.9.
Assembly would make decoding and scaling 1.4 to 2 times as fast; the maximized canvas
needs 1.4 to 1.9 times. It needs NASM to build FFmpeg; the image decoder's dav1d build
already fetches the pinned NASM 2.16.03 (BSD-2-Clause) as a build tool. Not enabled
here: the owner decides.

## Sound on a busy computer

The probe and the helper it starts were confined to two logical processors with two,
one or no other processes spinning on them, to model a slow computer. The clips were
silent 1080p30 H.264 with AAC (Media Foundation) and 2160p30 VP9 with Opus (bundled
helper), played into a 1920 × 1080 canvas. The media position is the audio clock, so the
time it advanced less than the 8 s measured is time without sound. 0.7.8 and this change
ran in turn.

The change:
- one pull brings up to 500 ms of sound instead of 100 ms (`MAX_PCM_BLOCK_FRAMES`;
  playback profile `ffmpeg-9.0.2-playback-r6`): only one request is outstanding at a
  time, and on a busy computer a round trip took longer than the 100 ms it brought;
- the audio device holds 200 ms (WASAPI buffer 50 ms before, ALSA latency 100 ms), so
  a late wake-up of the worker that refills it does not empty it.

Seconds without sound in 8 s, per run:

| Clip | Spinners | 0.7.8 | Now |
| --- | --- | --- | --- |
| VP9 + Opus | 2 | 0.19, 0.09, 0.06, 0.27 | 0.06, 0, 0, 0.01 |
| VP9 + Opus | 1 | 0.01, 0.27, 0.03 | 0, 0, 0.01 |
| H.264 + AAC | 2 | 1.78, 1.22, 1.09, 2.18 | 1.77, 4.07, 1.64, 1.90 |
| H.264 + AAC | 1 | 0, 0, 0.01 | 0.01, 0.01, 1.26 |

With no spinner both kept the sound, except a run of each during a burst of other builds.
With two spinners the Media Foundation helper got too little processor time in either
build: the picture nearly stopped and a seventh to a half of the sound was lost, no better
now. A larger device buffer only bridges a late refill; it cannot make up for a decoder
that gets too little time.

Skipping late frames in the helper was tried and not kept. A pull carried the playback
position, and the FFmpeg helpers dropped late frames before converting them.
- Dropping every late frame made a 1080p H.264 video fall from 30 to 8 frames a second:
  a frame late by a few milliseconds cost a whole frame in Media Foundation, which
  converts while decoding, and made the next frame later still.
- Dropping only frames 100 ms late and only in the FFmpeg helpers kept VP9 with its
  sound, but showed 4.7 frames a second instead of 13 to 15: decoding alone was already
  slower than real time, so dropping conversions only discarded frames that would have
  been shown.
A video decoded slower than real time therefore still falls behind its sound.

### Sound from Media Foundation on a busy computer

Sound was still reported to break up on a slower computer after 0.7.9; that computer was
not available. Here, with two spinning processes on the two processors the release
`video_playback` probe and its helpers were confined to (as above), a temporary log of
the broker's pulls (not kept) showed where the sound went: with the 0.7.9 Media Foundation
helper, a pull for half a second of sound alone took 466 to 745 ms, with no source read
in it, where it took 1 to 2 ms without the spinners. The helper decoded sound slower
than real time even when it was asked for nothing else, so no buffer could keep it. Its
audio reader takes one compressed AAC frame per `ReadSample`, some twenty per half
second, and Media Foundation passes each between its work queues' threads, each hand-off
waiting for a time slice behind the spinners. Raising the helper process to above-normal
priority from outside made the same pull take 1.3 ms, and the video play at 27.8 frames
a second without losing sound.

The change: the playback helper registers Media Foundation's work queues with the
Multimedia Class Scheduler Service as `Playback` (`MFRegisterPlatformWithMMCSS`), which the
sandboxed helper may do. Its pulls for half a second of sound then took 2.3 to 2.4 ms under
the same load.

Measured on 1080p30 H.264 with AAC at 1920 × 1080, with the release probe of this change
(on main `76a84622`, with the feeding thread below), the 0.7.9 package's helpers, and its
Media Foundation playback helper and this change's in turn. Media seconds in the 8 s measured, frames a
second in brackets:

| Load | 0.7.9 helper | This change's helper |
| --- | --- | --- |
| Two spinners, round 1 | 7.72 (1.90) | 7.98 (15.81) |
| Two spinners, round 2 | 7.35 (1.75) | 8.03 (16.07) |
| Two spinners, round 3 | 7.68 (1.94) | 8.02 (15.84) |
| Two spinners, round 4 | 7.76 (1.92) | 8.01 (16.51) |
| No other work, rounds 1–2 | 7.99, 7.99 (30.0) | 7.99, 7.99 (30.0) |

An earlier six rounds with a probe that also asked for two seconds of sound ahead (not
kept, below) gave 5.69 to 6.99 s with 0 or 1 frame for the 0.7.9 helper, and 8.01 to 8.04 s with
22.0 to 23.6 frames a second for this one. With this helper, main's probe and that
probe lost no sound in four rounds each of both clips under the same load (VP9 + Opus
16.4–18.0 and H.264 + AAC 17.9–20.6 frames a second).

### A feeding thread (after 0.7.9)

The device was refilled by the window's worker as one of its jobs, beside pacing and
publishing frames and handling input, at the same priority as the helpers' decoding
threads; 0.7.9's larger device buffer was reported to make the sound better on the slower
computer, which points at refills that came late. `midnight_media_host::feed` now opens
the native output on a thread of its own, which every 5 ms moves sound to the device from
a queue of one second. The worker writes into that queue, so it can be a second late. On
Windows the thread runs at `THREAD_PRIORITY_TIME_CRITICAL`; Linux does not let an
unprivileged process raise it. The thread applies the volume as the sound enters the
device, so a change is still heard within 200 ms. `feeder_tests` show the mechanism: with
the queue full, the device is topped up after each 100 ms it plays for a second while
playback writes nothing.

This computer did not show such late refills: with the probe on one or two processors
and no other work, main lost no sound either (one processor: VP9 + Opus at 3825 × 2250
7.94–8.00 s, H.264 + AAC 7.98–7.99 s; with the feeding thread, and two seconds ahead,
7.97–8.06 s and 7.99–8.00 s, at the same frame rates).

Asking for pictures only with two seconds of sound buffered, instead of 500 ms, was tried
and not kept: with the 0.7.9 helper under the spinners, sound came slower than real time,
the buffer never reached two seconds, and no picture was asked for at all (0 frames in
five of eight rounds, where main showed a few). The feeding queue already keeps up to a
second more sound ahead of the device than 0.7.9 did.

### Robotic sound: rounded timestamps

With the feeding thread the sound was reported as still choppy, "like a robot voice":
a buzz at a steady rate rather than dropouts. Every decoder family hands the shared PCM
timeline (`pcm.rs` of the video helpers) one clip per decoded frame, about 21 ms of AAC,
placed by its own timestamp. Media Foundation gives timestamps in 100 ns units, so 1024
frames at 48 kHz (213,333.3 units) come out a frame early or late. The timeline filled
a frame early with silence and cut a frame late, a click at almost every seam.

`a_tone_plays_without_breaks_between_decoded_frames` (`tests/media_foundation.rs`) has
Media Foundation encode a 440 Hz tone as AAC in MP4 at 48 and 44.1 kHz, decodes it through
the playback decoder and counts steps between samples above 1000 (a 440 Hz tone at 8000
changes by at most 461 a sample). Before: 47 breaks in 1.6 s at 48 kHz, each a single zero
sample such as −5844, 0, −6149, the largest step 8004. Clip offsets from the end of the
clip before them were −1 frame (149 clips at both rates) or 0 (30). A clip within 5 ms
(240 frames) of the end of the one before it now continues it seamlessly; one further off
is still placed by its timestamp, so a real gap stays silent and sound never drifts more
than 5 ms from its timestamps. After: no breaks at either rate. The helper's 68 unit tests
(new: `clips_a_little_off_their_predecessor_continue_it_without_a_break`,
`a_gap_longer_than_the_jitter_is_silence_and_sound_returns_to_its_timestamps`) and its 13
Media Foundation tests pass. The bundled FFmpeg (Opus) and Linux families share the
timeline; their tests were not run for this change.

## Coverage

Every viewer, and every kind of image the application's windows draw, with where it is
measured. Text is drawn by the renderer at the window's full size in screen pixels; it
is never an image reduced or enlarged. The snapshots were checked at 1:1 for sharp glyph
edges.

| Surface | Drawn as | Windows | Linux (WSL, Xvfb) | Where |
| --- | --- | --- | --- | --- |
| Basic viewer: text, wrapped text, search highlight, binary | strips and frames at the canvas's size | 1.0000 | 1.0000 | [Viewers and comparison](#viewers-and-comparison) |
| Source viewer | the same | 1.0000 | 1.0000 | the same |
| Markdown viewer | the same | 1.0000 | 1.0000 | the same |
| Image viewer at 100 % (the fitted view drawn on several threads) | tiles | 1.0000 | 1.0000 | the same |
| PDF viewer | page tiles | 1.0000 | 1.0000 | the same |
| HTML viewer: page, zoom, resize | Chromium's frame | 1.0000 | 1.0000 | [both platforms](#html-office-documents-two-pictures-and-video-on-both-platforms) |
| Office documents (Word measured), through the HTML viewer | Chromium's frame | 1.0000 | 1.0000 | the same |
| Video: H.264, VP9, AV1 | frames at the canvas's size, or the largest that fits | yes | yes | [Video on Windows](#video-on-windows), [Video on Linux](#video-on-linux), [both platforms](#html-office-documents-two-pictures-and-video-on-both-platforms) |
| File comparison: text panes | clips at the pane's size | 1.0000 | 1.0000 | [Viewers and comparison](#viewers-and-comparison) |
| File comparison: two pictures, three modes | frames at the pane's size | 1.0000, `checker-exact` 1.000 | the same | [both platforms](#html-office-documents-two-pictures-and-video-on-both-platforms) |
| Details row and drive bar icons, the platform's own and file types' | host artwork at the box's edge | 1.000 | 1.000 | [Icons at the edges the host asks for](#icons-at-the-edges-the-host-asks-for) |
| Thumbnails tile icons | the same | 1.000 | 1.000 | the same |
| Thumbnails previews | a copy fitted to the box | 1.000 | 1.000 | [Real previews](#real-previews) |
| Application icon: toolbar, Options, About | copies made at the box's size | 1.000 (About: its cloud) | the same | [The application icon, Options and About](#the-application-icon-options-and-about), [System icons in dialogs](#system-icons-in-dialogs) |
| System icons beside dialog titles, in Jobs, the copy dialog, user commands | a copy fitted to the box | 1.000 | 1.000 | [System icons in dialogs](#system-icons-in-dialogs), [every image box](#every-image-box-in-the-main-window) |
| Every image in the main window, both densities, 110 to 225 % | whole device pixel boxes; bitmaps at their box's size | headless | headless | [Every image box in the main window](#every-image-box-in-the-main-window) |
| Every Options page; the narrow footers of Jobs, Find, the Find Log and Checksums; the viewer's toolbar in every mode and the video bar | whole device pixel boxes | headless | headless | the same |
| Interface glyphs: toolbars, function keys, menus, dialogs, viewer buttons (95 SVG files) | vector, drawn at the box's size | by construction; the viewer's Copy, Paste and Save as glyphs are tested on whole pixels | the same | [Icons at the edges the host asks for](#icons-at-the-edges-the-host-asks-for) |

The 60 PNG files in the interface are all the application icon and its themes, measured
above.

## Not covered

- The main-window probe used synthetic rows. Of the platform's artwork it measured the
  folder and drive icons and six file types' icons
  ([above](#icons-at-the-edges-the-host-asks-for)); every other type's icon comes from
  the same providers at the same edges. The application icon's probe
  used a checkerboard in place of the icon. Previews were measured with real photos at
  the size the host requests ([Real previews](#real-previews)), not decoded by the
  thumbnail plugins themselves: the probe scales the photo with the fit's own filter.
  It delivers what the plugins deliver: the picture fitted inside the requested box,
  aspect kept, never enlarged. The image thumbnailer's tests check this
  (`plugins/midnight-thumbnail-image/tests/decode.rs`: 40 × 20 into 10 × 10 is 10 × 5),
  and every video decoder family sizes its frame with `media::fit`
  (`plugins/midnight-thumbnail-video/src/media.rs`). Both plugins' tests passed in CI
  on `e0289274`, on Windows and Ubuntu.
- Of the places that draw system icons, the probe measured a dialog's title on screen.
  The main window's images, with every action's, a drive's and a user command's artwork,
  in both densities, and the job icons in Jobs were measured headless
  ([Every image box in the main window](#every-image-box-in-the-main-window)). The copy
  dialog's conflict icon was not measured on its own: it draws through the same
  `NativeActionImage`, whose box is whole device pixels by construction.
- Linux ran under WSL and Xvfb, not on a physical Linux desktop. Its first HTML and
  two-picture frames, made before the window settled, may differ on a desktop where the
  window has its scale and size when it opens. On 10 December the owner accepted the WSL
  measurements for Linux in place of a desktop check.
- The sound was measured by the media clock, not listened to, and on Windows only.

## 0.8.1 (11 December 2026)

0.8.0 and 0.8.1 changed the viewer and comparison code (the viewer engine's mailbox, the
comparison's scroll bars and file choice, the pickers, the Find and Options layout). The
measurements above were repeated on the 0.8.1 release, `ea53c475`, at the same window:
1700 × 1000 logical pixels, 3825 × 2250 screen pixels at 225 %.
- The probes (`native_acceptance`, `native_html_viewer`, `native_comparator`,
  `native_large_window`, `video_playback`) were built from `ea53c475`, release profile.
- **Windows:** they ran beside a copy of the signed 0.8.1 Windows archive (every file equal
  to the ZIP, whose SHA-256 matches `SHA256SUMS`), in a folder of the user profile, where
  `midnight-explorer --smoke-test` reported `installation: private`.
- **Linux:** they ran beside the unpacked 0.8.1 Linux archive (SHA-256 checked) under WSL
  and Xvfb, at `SLINT_SCALE_FACTOR=2.25` on Mesa's CPU Vulkan adapter; the HTML viewer in a
  `systemd-run --user --scope -p Delegate=yes` scope.
- The fixtures were those of 9 December, made again: the HTML page and Word document, the
  two 1600 × 1000 checkerboards and, for the text panes, two texts of 300 lines, every
  seventh changed. The 12 s 2160p30 VP9 and AV1 clips were those kept from 7 December.

| Surface | Windows | Linux (WSL, Xvfb) |
| --- | --- | --- |
| Text, wrapped text, search, binary, Source, Markdown (strips and frames) | 1.0000, 2 runs | 1.0000, 2 runs |
| Image at 100 % (tiles) | 1.0000 | 1.0000 |
| Image zoomed to 125 % (deliberately enlarged) | 0.8 | 0.8 |
| PDF, both pages (tiles) | 1.0000 | 1.0000 |
| HTML page when it opens (frame 3762 × 2007) | 1.0000, 3 runs | 1.0000, 6 runs |
| HTML page zoomed to 125 % and resized | 1.0000 (frame 1962 × 1148) | 1.0000 (frame 837 × 335) |
| Word document when it opens (frame 3762 × 2007) | 1.0000, 3 runs | 1.0000, 3 runs |
| Word document zoomed to 125 % and resized | 1.0000 (frame 1962 × 1148) | 1.0000 (frame 837 × 335) |
| File comparison, both text panes (1878 and 1879 × 1959) | 1.0000, 2 runs | 1.0000, 2 runs |
| Two pictures: Side by side, Swipe and Onion skin, 3 rounds each | 1.0000, `checker-exact` 1.000, 3 runs | 1.0000, `checker-exact` 1.000, 3 runs; in each, a first Side by side frame for the earlier canvas for 169–343 ms |
| Main window: Details icon, Thumbnails preview, tile icon, drive bar icon | 45, 230, 216, 45: exact 1.000 | the same |
| Main window: the platform's folder and drive artwork | 45, 216, 45: exact 1.000 | the same |
| Main window: real photos as previews (384-pixel frames in 322 × 215 and 322 × 161) | exact 1.000 | exact 1.000 |
| Application icon: toolbar, Options | 36, 72: exact 1.000 | the same |
| Application icon: About (162 × 162) | 0.978–0.991 (its cloud) | 0.978–0.990 (its cloud) |

- All thirteen viewer stages passed in every run; the comparison of two pictures drew
  each picture frame at its screen area's size (1899 × 1917 Side by side, 3798 × 1917
  Swipe and Onion skin), with the canvas's phase at −0.50, 0.25 as before.
- The only value below 1.0000 is the image zoomed to 125 %, enlarged on purpose.
- On Linux each run of the two pictures made its first Side by side frames (3757 × 1959
  together) before the window's layout settled at 3798 × 1917, as on 9 December; frames
  of the settled size followed 343, 169 and 171 ms later, and those were measured.
  Windows had none.
- On Linux no HTML or Word run made a first frame for another scale: every first frame
  fitted.

Video, over 8 s after 2 s of warm-up:

| Clip, canvas | Frames | Windows, a second | Linux, a second |
| --- | --- | --- | --- |
| VP9, 1920 × 1080 | 1920 × 1080 | 29.97 | 29.57 |
| VP9, 3840 × 2160 | 3840 × 2160 | 16.79 | 24.91 |
| VP9, 3762 × 2088 (maximized) | 3712 × 2088 | 10.60 | 19.16 |
| AV1, 1920 × 1080 | 1920 × 1080 | 25.30 | 30.00 |
| AV1, 3840 × 2160 | 3840 × 2160 | 14.28 | 22.53 |
| AV1, 3762 × 2088 (maximized) | 3712 × 2088 | 12.59 | 15.53 |

Every frame was the canvas's size, or the largest of the video's shape that fits it. The
frame rates are not comparable with those above: other builds kept the processor at
100 % during these runs.

The headless tests ran in CI on `ea53c475` (run 48730932779), on Windows and Ubuntu, and
passed: the four `image_pixel_grid` tests (every image box in the main window, Jobs, the
narrow footers, every Options page),
`the_viewer_toolbars_and_video_bar_draw_their_glyphs_on_whole_device_pixels_at_every_scale`,
`native_rasters_map_each_texel_to_one_physical_pixel_on_fractional_canvases`,
`native_rasters_draw_one_pixel_checkerboards_exactly_at_fractional_canvas_origins`, and the
fit's unit tests.

### The rest of the application

The same day, the surfaces not yet measured on 0.8.1 were measured with the same probes,
builds and copies of the archives, one run at a time. The window was 1700 × 1000 logical
pixels, with the scale set by `SLINT_SCALE_FACTOR`, on Windows (femtovg-wgpu) and on Linux
(Xvfb, Mesa's CPU Vulkan adapter).

**The main window at other scales and with touch density.** Each run also showed the
application icon and the two real photos as Thumbnails previews. The table gives the
boxes in screen pixels. Every box equals the edge or frame it was made for, except the
photos, whose 192-, 256- or 384-pixel frames are fitted to their boxes by the host:

| Scale, density | Details icon | Tile icon | Preview | Drive icon | Photos | Windows | Linux |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 125 %, normal | 25 | 120 | 128 | 25 | 179 × 119 / 179 × 90 | 1.000 | 1.000 |
| 150 %, normal | 30 | 144 | 153 | 30 | 215 × 144 / 215 × 108 | 1.000 | 1.000 |
| 175 %, normal | 35 | 168 | 179 | 35 | 251 × 168 / 251 × 126 | 1.000 | 1.000 |
| 225 %, touch | 86 | 216 | 230 | 59 | 319 × 213 / 319 × 160 | 1.000 | 1.000 |

- **The platform's own folder and drive artwork** (`MIDNIGHT_PROBE_REAL_ICONS`) measured
  exact 1.000 in the same boxes, on both platforms.
- **The application icon** on the toolbar and the Options page measured exact 1.000:
  20 and 40 pixels at 125 %, 24 and 48 at 150 %, 28 and 56 at 175 %, and 36 and 90 at 225 %
  with touch density.
- **About** measured 0.977–0.992, at 90, 108, 126 and 162 pixels (below).

**Action artwork in the operation dialog** (`MIDNIGHT_PROBE_ACTION_ICON`). The host's
fitted copy of the artwork was drawn one to one:

| Scale | Artwork | Drawn box | Windows | Linux |
| --- | --- | --- | --- | --- |
| 110 % | 35 × 35 | 26 × 26 | 1.000 | 1.000 |
| 125 % | 40 × 40 | 30 × 30 | 1.000 | 1.000 |
| 150 % | 48 × 48 | 36 × 36 | 1.000 | 1.000 |
| 175 % | 56 × 56 | 42 × 42 | 1.000 | 1.000 |
| 225 %, normal and touch | 72 × 72 | 54 × 54 | 1.000 | 1.000 |

**File types' own icons** (`MIDNIGHT_PROBE_REAL_ICON_TYPE`). The types were `.txt`, `.pdf`,
`.exe`, `.png`, `.zip` and a file without an extension, in the Details row and the tile:
- 125 % with thumbnail size 96: boxes 25 and 120;
- 225 % with thumbnail size 96: boxes 45 and 216;
- 225 % with thumbnail size 256: box 45, and a tile of 256 pixels on Windows and 512 on
  Linux.

Every one measured exact 1.000 on both platforms, each box equal to its artwork.

**Artwork limits.** Stand-ins were made at the platform's largest artwork
(`MIDNIGHT_PROBE_ICON_LIMIT`: 256 on Windows, 512 on Linux), and the platform's folder
artwork was loaded at large tiles. A tile icon drawn smaller than its box is drawn at its
own size, centred, as designed:

| Scale, thumbnail size | Tile icon box | Windows drawn | Linux drawn | Exact |
| --- | --- | --- | --- | --- |
| 110 %, 256 | 282 | 256 | 282 | 1.000 |
| 150 %, 256 | 384 | 256 | 384 | 1.000 |
| 225 %, 256 | 576 | 256 (512 with a 512 limit) | 512 | 1.000 |
| 225 %, 192 | 432 | 256 | 432 | 1.000 |
| 125 %, 192 | 240 | 240 | 240 | 1.000 |
| The platform's folder artwork: 110 % / 225 %, 256; 225 %, 192 | 282 / 576; 432 | 256 / 256; 256 | 282 / 512; 432 | 1.000 |

**H.264 with AAC.** The clip was 12 s at 2160p30 (`ffmpeg testsrc2` with a 440 Hz tone,
libx264 and AAC, made under WSL). It played through `video_playback` for 8 s after the
warm-up:

| Canvas | Frames | Windows, a second | Linux, a second |
| --- | --- | --- | --- |
| 1920 × 1080 | 1920 × 1080 | 30.00 | 30.00 |
| 3840 × 2160 | 3840 × 2160 | 30.00 | 30.49 |
| 3762 × 2088 (maximized) | 3712 × 2088 | 21.60 | 30.00 |

- Every frame was the canvas's size, or the largest of the video's shape that fits it.
- WSL has no sound device (ALSA: "cannot find card '0'"). The media clock still advanced
  7.98–7.99 s in each run.

**Why About measures 0.977–0.992.** This is not a scale or a stretch:
- **The probe.** It replaces the sky's frames (`AboutView.logo-frames`) with a ringed
  checkerboard of `logo-pixels`, `round(72px / 1phx)`: 162 at 225 %. The sky draws one
  frame of `logo-pixels` × `logo-pixels + 1` from that strip into a box of the same device
  size (`about-dialog.slint`, `ImageFit.fill`), so source and box are equal.
- **The ring.** The ring found in every snapshot was exactly 162 × 162 at 225 % (90, 108,
  126 and 79 pixels at 125, 150, 175 and 110 %).
- **The misses.** The snapshots of the 225 % run were written (`MIDNIGHT_UI_RENDER_DIR`)
  and every pixel was compared:
  - Every miss is in one band of 31 device rows, the 14 px height of the sky's second
    cloud (y 68 px, `#ffffff1c` at its middle), within the icon's first 57 columns.
  - In that band the checkerboard's black pixels read 24 to 28 and the ring's
    (255, 0, 128) reads (255, 25–27, 140–141): 11 % white over them, which is
    `#ffffff1c`. The probe tolerates 24 per channel.
  - The white pixels under the cloud stay 255. Every other pixel of the box is exact.
- **The band moves.** Its columns move from 1–14 to 1–36 and 18–57 between the three
  snapshots as the cloud drifts. When the icon floats 2 px up (from row 450 to 448) the
  band moves 2 rows down in the icon, so it stays at the same rows of the window.
- **Both platforms** gave the same result: Windows 211, 532 and 586 missed pixels of
  26,244; Linux 202, 558 and 589.

With the real icon, `about_logo::frames` makes the frames on the CPU at the box's device
size, from the icon's 256-pixel image, each step moved down by a sixteenth of a pixel.
The sky draws them one to one. The 0.977–0.992 is the cloud passing in front of the icon,
as designed.

Still not measured on screen:
- the sound, which was not listened to, and on Linux had no device;
- the copy dialog's conflict icon on its own, which draws through the same
  `NativeActionImage` as the operation dialog's icon measured above;
- 100 %, which was measured before 0.8.0 (above).
