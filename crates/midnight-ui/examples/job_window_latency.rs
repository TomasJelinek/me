//! Run explicitly on a desktop: cargo run -p midnight-ui --example job_window_latency.
//! Measures how long opening a job progress window holds the UI thread, as each Copy,
//! Move or Delete opens one when its job starts: the component's construction (which
//! creates its renderer), `show` (native window and surface) and the first presented
//! frame. The main window is shown and drawn first, as in the application, so the
//! renderer's pipelines of the first window are already built. Renderer selection matches
//! the application (FemtoVG on WGPU, one shared device on Windows, without Slint's
//! per-window adapter check). `MIDNIGHT_PROBE_ADAPTER_CHECK=1` restores that check, as
//! before 0.6.5, for comparison. `MIDNIGHT_PROBE_REPEAT=N` opens N windows one after
//! another (default 8). `MIDNIGHT_PROBE_WINDOW=find` or `checksums` opens the Find or
//! Checksums window instead of a job window (default `job`). Results:
//! docs/verification/2026-11-28-job-window-opening.md.
use midnight_ui::{ChecksumWindow, FindWindow, JobProgressWindow, MainWindow};
use slint::ComponentHandle;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

/// One window the probe opens: its Slint window, shown and hidden as the application does.
trait Probe {
    fn window(&self) -> &slint::Window;
    fn show(&self) -> Result<(), slint::PlatformError>;
    fn hide(&self) -> Result<(), slint::PlatformError>;
}
macro_rules! probe {
    ($($component:ty),*) => {$(
        impl Probe for $component {
            fn window(&self) -> &slint::Window { ComponentHandle::window(self) }
            fn show(&self) -> Result<(), slint::PlatformError> { ComponentHandle::show(self) }
            fn hide(&self) -> Result<(), slint::PlatformError> { ComponentHandle::hide(self) }
        }
    )*};
}
probe!(JobProgressWindow, FindWindow, ChecksumWindow);

/// Builds one probed window.
type Constructor = fn() -> Result<Box<dyn Probe>, slint::PlatformError>;

/// The window `MIDNIGHT_PROBE_WINDOW` names and its constructor.
fn chosen() -> (&'static str, Constructor) {
    match std::env::var("MIDNIGHT_PROBE_WINDOW").as_deref() {
        Ok("find") => ("Find window", || Ok(Box::new(FindWindow::new()?))),
        Ok("checksums") => ("Checksums window", || Ok(Box::new(ChecksumWindow::new()?))),
        _ => ("Job progress window", || {
            Ok(Box::new(JobProgressWindow::new()?))
        }),
    }
}

fn select_renderer() -> Result<(), Box<dyn std::error::Error>> {
    let selector = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("femtovg-wgpu".into());
    #[cfg(windows)]
    let selector = selector.require_wgpu_30(midnight_ui::windows_gpu_configuration(true));
    #[cfg(windows)]
    if std::env::var_os("MIDNIGHT_PROBE_ADAPTER_CHECK").is_some_and(|value| value == "1") {
        // SAFETY: changing the process environment is always safe on Windows.
        unsafe { std::env::remove_var("SLINT_WGPU_CPU") };
    }
    selector.select()?;
    Ok(())
}

struct Opening {
    window: Option<Box<dyn Probe>>,
    started: Instant,
    constructed: Duration,
    shown: Duration,
    framed: Rc<Cell<Option<Duration>>>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    select_renderer()?;
    let (name, create) = chosen();
    let repeat: usize = std::env::var("MIDNIGHT_PROBE_REPEAT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(8);
    let main = MainWindow::new()?;
    main.window()
        .set_size(slint::LogicalSize::new(1200.0, 760.0));
    let results = Rc::new(RefCell::new(
        Vec::<(Duration, Duration, Duration, Duration)>::new(),
    ));
    let current = Rc::new(RefCell::new(None::<Opening>));
    let timer = slint::Timer::default();
    let tick_results = results.clone();
    let tick_current = current.clone();
    let mut ticks = 0u32;
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(400),
        move || {
            ticks += 1;
            // The first ticks let the main window draw and settle.
            if ticks < 3 {
                return;
            }
            if let Some(opening) = tick_current.borrow_mut().take() {
                let Some(framed) = opening.framed.get() else {
                    eprintln!("no frame within the tick; waiting longer");
                    *tick_current.borrow_mut() = Some(opening);
                    return;
                };
                // Closing: hiding and dropping the window, as a finished job's closes.
                let closing = Instant::now();
                if let Some(window) = opening.window {
                    let _ = window.hide();
                    drop(window);
                }
                tick_results.borrow_mut().push((
                    opening.constructed,
                    opening.shown,
                    framed,
                    closing.elapsed(),
                ));
            }
            if tick_results.borrow().len() >= repeat {
                let _ = slint::quit_event_loop();
                return;
            }
            let started = Instant::now();
            let window = match create() {
                Ok(window) => window,
                Err(error) => {
                    eprintln!("cannot create the window: {error}");
                    let _ = slint::quit_event_loop();
                    return;
                }
            };
            let constructed = started.elapsed();
            let framed = Rc::new(Cell::new(None));
            let notified = framed.clone();
            let _ = window.window().set_rendering_notifier(move |state, _| {
                if matches!(state, slint::RenderingState::AfterRendering)
                    && notified.get().is_none()
                {
                    notified.set(Some(started.elapsed()));
                }
            });
            let _ = window.show();
            let shown = started.elapsed();
            *tick_current.borrow_mut() = Some(Opening {
                window: Some(window),
                started,
                constructed,
                shown,
                framed,
            });
        },
    );
    main.run()?;
    let _ = current.borrow().as_ref().map(|opening| opening.started);
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    let check = if std::env::var_os("SLINT_WGPU_CPU").is_some() {
        "adapter check skipped"
    } else {
        "adapter check per window"
    };
    println!("{name}, femtovg-wgpu, {profile}, {check}:");
    for (index, (constructed, shown, framed, closed)) in results.borrow().iter().enumerate() {
        println!(
            "  {index}: constructed {:.1} ms, shown {:.1} ms, first frame {:.1} ms; closed in {:.1} ms",
            constructed.as_secs_f64() * 1e3,
            shown.as_secs_f64() * 1e3,
            framed.as_secs_f64() * 1e3,
            closed.as_secs_f64() * 1e3
        );
    }
    Ok(())
}
