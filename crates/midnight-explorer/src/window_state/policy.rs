use midnight_core::{WindowGeometry, WindowMonitor, WindowRect};

/// Current display data from the UI backend, including its available work area.
pub(super) struct Display {
    pub identity: WindowMonitor,
    pub work: WindowRect,
    pub primary: bool,
    pub current: bool,
}

pub(super) fn initial_bounds(
    size: (u32, u32),
    displays: &[Display],
    decoration: (u32, u32),
) -> Option<WindowRect> {
    if size.0 == 0 || size.1 == 0 {
        return None;
    }
    let area = target_display(displays)?.work;
    let (width, height) = fit_client(size, area, decoration);
    let (x, y) = centred_origin(area, (width, height), decoration);
    Some(WindowRect {
        x: x as i32,
        y: y as i32,
        width,
        height,
    })
}

pub(super) fn restore(
    saved: &WindowGeometry,
    displays: &[Display],
    decoration: (u32, u32),
) -> WindowGeometry {
    let mut restored = saved.clone();
    let matched = saved.monitor.as_ref().and_then(|monitor| {
        displays
            .iter()
            .find(|display| display.identity == *monitor)
            .or_else(|| {
                let mut same_name = displays.iter().filter(|display| {
                    monitor.name.is_some() && display.identity.name == monitor.name
                });
                let first = same_name.next()?;
                same_name.next().is_none().then_some(first)
            })
    });
    if let Some(display) = matched
        && saved.monitor.as_ref() == Some(&display.identity)
    {
        return restored;
    }
    // Windows renumbers its displays (`\\.\DISPLAYn`) across restarts and dock changes,
    // and two displays can swap names: the one display at the saved desktop bounds is
    // the saved display, so the window keeps its exact coordinates.
    if let Some(monitor) = &saved.monitor {
        let mut same_bounds = displays
            .iter()
            .filter(|display| display.identity.bounds == monitor.bounds);
        if let (Some(display), None) = (same_bounds.next(), same_bounds.next()) {
            restored.monitor = Some(display.identity.clone());
            return restored;
        }
    }
    // An unknown saved display (another layout, a renamed or removed display): the
    // display that shows most of the saved window keeps it where it was.
    // A session without an absolute position stores (0, 0) without a monitor.
    // That placeholder gives no evidence that the window belongs on the origin display.
    let has_origin = saved.monitor.is_some() || (saved.normal.x, saved.normal.y) != (0, 0);
    let showing = (matched.is_none() && has_origin)
        .then(|| showing(&saved.normal, displays))
        .flatten();
    let Some(display) = matched.or(showing).or_else(|| target_display(displays)) else {
        return restored;
    };
    let area = display.work;
    let (width, height) = fit_client((saved.normal.width, saved.normal.height), area, decoration);
    let (x, y) = if matched.is_some() {
        let old = saved
            .monitor
            .as_ref()
            .map(|monitor| monitor.bounds)
            .unwrap_or(area);
        (
            i64::from(display.identity.bounds.x) + i64::from(saved.normal.x) - i64::from(old.x),
            i64::from(display.identity.bounds.y) + i64::from(saved.normal.y) - i64::from(old.y),
        )
    } else if showing.is_some() {
        (i64::from(saved.normal.x), i64::from(saved.normal.y))
    } else {
        centred_origin(area, (width, height), decoration)
    };
    let right = i64::from(area.x) + i64::from(area.width.saturating_sub(width + decoration.0));
    let bottom = i64::from(area.y) + i64::from(area.height.saturating_sub(height + decoration.1));
    restored.normal = WindowRect {
        x: x.clamp(i64::from(area.x), right) as i32,
        y: y.clamp(i64::from(area.y), bottom) as i32,
        width,
        height,
    };
    restored.monitor = Some(display.identity.clone());
    restored
}

fn target_display(displays: &[Display]) -> Option<&Display> {
    displays
        .iter()
        .find(|display| display.current)
        .or_else(|| displays.iter().find(|display| display.primary))
        .or_else(|| displays.first())
}

fn fit_client(size: (u32, u32), area: WindowRect, decoration: (u32, u32)) -> (u32, u32) {
    (
        size.0.min(area.width.saturating_sub(decoration.0).max(1)),
        size.1.min(area.height.saturating_sub(decoration.1).max(1)),
    )
}

fn centred_origin(area: WindowRect, size: (u32, u32), decoration: (u32, u32)) -> (i64, i64) {
    let offset =
        |span: u32, client: u32, frame: u32| span.saturating_sub(client).saturating_sub(frame) / 2;
    (
        i64::from(area.x) + i64::from(offset(area.width, size.0, decoration.0)),
        i64::from(area.y) + i64::from(offset(area.height, size.1, decoration.1)),
    )
}

/// The display whose work area holds the largest part of `rect`, if any holds a part.
fn showing<'a>(rect: &WindowRect, displays: &'a [Display]) -> Option<&'a Display> {
    let span = |start: i32, length: u32| (i64::from(start), i64::from(start) + i64::from(length));
    let overlap = |(a0, a1): (i64, i64), (b0, b1): (i64, i64)| (a1.min(b1) - a0.max(b0)).max(0);
    displays
        .iter()
        .map(|display| {
            let work = display.work;
            let area = overlap(span(rect.x, rect.width), span(work.x, work.width))
                * overlap(span(rect.y, rect.height), span(work.y, work.height));
            (area, display)
        })
        .filter(|(area, _)| *area > 0)
        .max_by_key(|(area, _)| *area)
        .map(|(_, display)| display)
}

/// A maximized or fullscreen window keeps its previous normal bounds. When it now lives
/// on another monitor, move those bounds by the monitors' origin difference and fit them
/// to the new monitor, so the saved pair stays consistent and restores where it was.
pub(super) fn retarget_normal(
    normal: WindowRect,
    from: Option<&WindowMonitor>,
    to: Option<&WindowMonitor>,
) -> WindowRect {
    let (Some(from), Some(to)) = (from, to) else {
        return normal;
    };
    if from == to {
        return normal;
    }
    let area = to.bounds;
    let width = normal.width.min(area.width.max(1));
    let height = normal.height.min(area.height.max(1));
    let x = i64::from(area.x) + i64::from(normal.x) - i64::from(from.bounds.x);
    let y = i64::from(area.y) + i64::from(normal.y) - i64::from(from.bounds.y);
    let right = i64::from(area.x) + i64::from(area.width.saturating_sub(width));
    let bottom = i64::from(area.y) + i64::from(area.height.saturating_sub(height));
    WindowRect {
        x: x.clamp(i64::from(area.x), right) as i32,
        y: y.clamp(i64::from(area.y), bottom) as i32,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(name: &str, x: i32, width: u32, primary: bool) -> Display {
        let bounds = WindowRect {
            x,
            y: 0,
            width,
            height: 1080,
        };
        Display {
            identity: WindowMonitor {
                name: Some(name.into()),
                bounds,
            },
            work: WindowRect {
                height: 1040,
                ..bounds
            },
            primary,
            current: false,
        }
    }
    fn saved(display: &Display) -> WindowGeometry {
        WindowGeometry {
            normal: WindowRect {
                x: -1800,
                y: 123,
                width: 970,
                height: 610,
            },
            monitor: Some(display.identity.clone()),
            maximized: true,
            fullscreen: false,
        }
    }
    #[test]
    fn unchanged_monitor_restores_exact_physical_origin_size_and_state_without_y_drift() {
        let displays = [
            display("left", -1920, 1920, false),
            display("main", 0, 1920, true),
        ];
        let original = saved(&displays[0]);
        let mut current = original.clone();
        for _ in 0..20 {
            current = restore(&current, &displays, (16, 39));
        }
        assert_eq!(current, original);
    }

    #[test]
    fn initial_window_is_centred_on_the_current_work_area_with_its_frame() {
        let mut displays = [
            display("main", 0, 1920, true),
            display("left", -1920, 1920, false),
        ];
        displays[1].current = true;
        displays[1].work.y = 56;
        displays[1].work.height = 984;
        assert_eq!(
            initial_bounds((970, 610), &displays, (16, 39)),
            Some(WindowRect {
                x: -1453,
                y: 223,
                width: 970,
                height: 610
            })
        );
    }

    #[test]
    fn initial_window_fits_the_primary_or_first_available_work_area() {
        let unselected = display("other", -1920, 1920, false);
        let primary = display("main", 0, 800, true);
        assert_eq!(
            initial_bounds((970, 1200), &[unselected, primary], (16, 39)),
            Some(WindowRect {
                x: 0,
                y: 0,
                width: 784,
                height: 1001
            })
        );
        let display = display("first", 1920, 1920, false);
        assert_eq!(
            initial_bounds((970, 610), &[display], (16, 39)).unwrap().x,
            2387
        );
        assert_eq!(initial_bounds((970, 610), &[], (16, 39)), None);
    }
    #[test]
    fn removed_monitor_centres_on_the_primary_work_area_including_frame() {
        let original = saved(&display("removed", -1920, 1920, false));
        let displays = [
            display("other", 1920, 1920, false),
            display("main", 0, 800, true),
        ];
        let restored = restore(&original, &displays, (16, 39));
        assert_eq!(
            restored.normal,
            WindowRect {
                x: 0,
                y: (1040 - 610 - 39) / 2,
                width: 784,
                height: 610
            }
        );
        assert_eq!(restored.monitor, Some(displays[1].identity.clone()));
        assert!(restored.maximized);
    }

    #[test]
    fn a_recorded_origin_at_zero_on_its_saved_display_is_kept() {
        let displays = [display("main", 0, 1920, true)];
        let mut original = saved(&displays[0]);
        (original.normal.x, original.normal.y) = (0, 0);
        assert_eq!(restore(&original, &displays, (16, 39)), original);
    }

    #[test]
    fn a_window_left_on_a_detached_display_is_centred_not_put_in_the_corner() {
        // Saved on an external display to the right; the next start has the laptop only.
        let external = display("\\\\.\\DISPLAY2", 1920, 1920, false);
        let mut original = saved(&external);
        original.normal.x = 2100;
        original.maximized = false;
        let displays = [display("\\\\.\\DISPLAY1", 0, 1920, true)];
        let restored = restore(&original, &displays, (16, 39));
        assert_eq!(
            restored.normal,
            WindowRect {
                x: (1920 - 970 - 16) / 2,
                y: (1040 - 610 - 39) / 2,
                width: 970,
                height: 610
            }
        );
        assert_eq!(restored.monitor, Some(displays[0].identity.clone()));
    }

    #[test]
    fn a_saved_size_without_an_observed_origin_is_centred() {
        let displays = [
            display("other", 0, 1920, false),
            display("main", -1920, 1920, true),
        ];
        let mut original = saved(&displays[0]);
        original.monitor = None;
        (original.normal.x, original.normal.y) = (0, 0);
        let restored = restore(&original, &displays, (16, 39));
        assert_eq!(
            restored.normal,
            WindowRect {
                x: -1453,
                y: 195,
                width: 970,
                height: 610,
            }
        );
        assert_eq!(restored.monitor, Some(displays[1].identity.clone()));
        assert!(restored.maximized);
    }

    #[test]
    fn renumbered_displays_that_swapped_names_keep_the_window_on_its_display() {
        // Saved on the external display, DISPLAY2 at x 1920; after a reboot the external
        // display is DISPLAY1 and the laptop panel DISPLAY2, at the same desktop bounds.
        let mut original = saved(&display("\\\\.\\DISPLAY2", 1920, 1920, false));
        (original.normal.x, original.maximized) = (2148, false);
        let displays = [
            display("\\\\.\\DISPLAY2", 0, 1920, true),
            display("\\\\.\\DISPLAY1", 1920, 1920, false),
        ];
        let restored = restore(&original, &displays, (16, 39));
        assert_eq!(restored.normal, original.normal);
        assert_eq!(restored.monitor, Some(displays[1].identity.clone()));
        assert_eq!(restore(&restored, &displays, (16, 39)), restored);
    }

    #[test]
    fn an_unknown_display_identity_keeps_a_window_that_a_current_display_shows() {
        // The same panel under another name and resolution: the window stays put.
        let mut original = saved(&display("\\\\.\\DISPLAY1", 0, 1920, true));
        (original.normal.x, original.normal.y) = (228, 130);
        let displays = [
            display("\\\\.\\DISPLAY3", -1280, 1280, false),
            display("\\\\.\\DISPLAY4", 0, 2560, true),
        ];
        let restored = restore(&original, &displays, (16, 39));
        assert_eq!(
            restored.normal,
            WindowRect {
                x: 228,
                y: 130,
                width: 970,
                height: 610
            }
        );
        assert_eq!(restored.monitor, Some(displays[1].identity.clone()));
        // Once saved there it restores unchanged.
        assert_eq!(restore(&restored, &displays, (16, 39)), restored);
    }
    #[test]
    fn monitor_move_uses_saved_offset_and_bounds_reduction_clamps_frame() {
        let original = saved(&display("left", -1920, 1920, false));
        let displays = [display("left", 100, 800, false)];
        let restored = restore(&original, &displays, (16, 39));
        assert_eq!(
            restored.normal,
            WindowRect {
                x: 100,
                y: 123,
                width: 784,
                height: 610
            }
        );
    }

    #[test]
    fn maximized_window_moved_to_another_monitor_restores_there() {
        let displays = [
            display("left", -1920, 1920, false),
            display("main", 0, 1280, true),
        ];
        let original = saved(&displays[0]);
        // Win+Shift+Right moves the maximized window to "main": the next capture keeps
        // the previous normal rectangle but must move it along with the monitor.
        let normal = retarget_normal(
            original.normal,
            original.monitor.as_ref(),
            Some(&displays[1].identity),
        );
        assert_eq!(
            normal,
            WindowRect {
                x: 120,
                y: 123,
                width: 970,
                height: 610
            }
        );
        let captured = WindowGeometry {
            normal,
            monitor: Some(displays[1].identity.clone()),
            ..original.clone()
        };
        let restored = restore(&captured, &displays, (16, 39));
        assert_eq!(restored.monitor, Some(displays[1].identity.clone()));
        assert!(restored.normal.x >= 0 && restored.normal.x < 1280);
        assert!(restored.maximized);
        // An unchanged or unknown monitor keeps the saved rectangle.
        for to in [original.monitor.as_ref(), None] {
            assert_eq!(
                retarget_normal(original.normal, original.monitor.as_ref(), to),
                original.normal
            );
        }
        // A larger rectangle is fitted inside a smaller destination.
        let fitted = retarget_normal(
            WindowRect {
                width: 1900,
                ..original.normal
            },
            original.monitor.as_ref(),
            Some(&displays[1].identity),
        );
        assert_eq!((fitted.x, fitted.width), (0, 1280));
    }

    #[test]
    fn moved_monitor_offset_does_not_add_a_taskbar_offset_twice() {
        let original = saved(&display("left", -1920, 1920, false));
        let mut current = display("left", 100, 1920, false);
        current.work.x += 40;
        current.work.width -= 40;
        let restored = restore(&original, &[current], (16, 39));
        assert_eq!(restored.normal.x, 220);
        assert_eq!(restored.normal.y, 123);
    }
}
