//! Run explicitly on a desktop: cargo run --release -p midnight-viewer-ui --example viewer_component_cost.
//! How long constructing a viewer component holds the UI thread: the work that the spare
//! viewer component (`ViewerWindows::prepare_spare_window`) moves off an opening. Nothing
//! is shown. The renderer is the application's (FemtoVG on WGPU, one shared device on
//! Windows, without Slint's per-window adapter check); `MIDNIGHT_PROBE_ADAPTER_CHECK=1`
//! restores that check for comparison. `MIDNIGHT_PROBE_REPEAT=N` builds N components
//! (default 8). Results: docs/verification/2026-11-28-job-window-opening.md.
#[cfg(windows)]
#[path = "../../midnight-ui/src/window_gpu_windows.rs"]
mod native_windows;

use midnight_viewer_ui::ViewerWindow;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let selector = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("femtovg-wgpu".into());
    #[cfg(windows)]
    let selector = selector.require_wgpu_30(native_windows::windows_gpu_configuration(true));
    #[cfg(windows)]
    if std::env::var_os("MIDNIGHT_PROBE_ADAPTER_CHECK").is_some_and(|value| value == "1") {
        // SAFETY: changing the process environment is always safe on Windows.
        unsafe { std::env::remove_var("SLINT_WGPU_CPU") };
    }
    selector.select()?;
    let repeat: usize = std::env::var("MIDNIGHT_PROBE_REPEAT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(8);
    let check = if std::env::var_os("SLINT_WGPU_CPU").is_some() {
        "adapter check skipped"
    } else {
        "adapter check per window"
    };
    let mut times = Vec::with_capacity(repeat);
    for _ in 0..repeat {
        let started = Instant::now();
        let window = ViewerWindow::new()?;
        times.push(started.elapsed().as_secs_f64() * 1e3);
        drop(window);
    }
    let shown: Vec<String> = times.iter().map(|ms| format!("{ms:.1}")).collect();
    println!("Viewer component, {check}: {} ms", shown.join(", "));
    Ok(())
}
