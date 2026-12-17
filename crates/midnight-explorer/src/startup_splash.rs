//! Start a software-rendered splash alongside GUI initialization so it can paint
//! while the main thread loads preferences or initializes the graphics driver.
//! A pipe ties its lifetime to the launch that owns it.
use crate::startup_gate::{Gate, WaitError};
use midnight_ui::StartupSplash;
use slint::{ComponentHandle, winit_030::WinitWindowAccessor};
use std::{
    io::{self, Read, Write},
    process::{Command, Stdio},
    sync::Arc,
    thread,
    time::Duration,
};

pub(crate) const ARGUMENT: &str = "--startup-splash";
const SHOW: u8 = b'+';

pub(crate) fn start(gate: Arc<Gate>) {
    let result = thread::Builder::new()
        .name("midnight-splash".into())
        .spawn(move || {
            if let Err(error) = launch(&gate) {
                tracing::warn!("Cannot display startup splash: {error}");
            }
        });
    if let Err(error) = result {
        tracing::warn!("Cannot start splash thread: {error}");
    }
}

fn launch(gate: &Gate) -> io::Result<()> {
    let mut command = Command::new(std::env::current_exe()?);
    command.arg(ARGUMENT).stdin(Stdio::piped());
    let mut child = midnight_worker_platform::spawn_command(&mut command)?;
    let result = match child.stdin.take() {
        Some(control) => keep_visible(gate, control),
        None => Err(io::Error::other("Missing splash pipe")),
    };
    // The control pipe has closed. Reap the helper here, off the main thread.
    child.wait()?;
    result
}

fn keep_visible(gate: &Gate, mut control: impl Write) -> io::Result<()> {
    // Startup might have finished while spawning the helper.
    if gate.wait(Duration::ZERO) == Err(WaitError::TimedOut) {
        control.write_all(&[SHOW])?;
        gate.wait_until_finished();
    }
    Ok(())
}

pub(crate) fn run_window() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = io::stdin().lock();
    let mut grant = [0];
    if input.read(&mut grant)? == 0 || grant != [SHOW] {
        return Ok(());
    }
    drop(input);
    // This process owns only the splash. EOF must dismiss it even if the window
    // system is blocked or the parent has crashed before the first event.
    thread::Builder::new()
        .name("splash-control".into())
        .spawn(|| {
            let _ = io::stdin().read_exact(&mut [0]);
            std::process::exit(0);
        })?;
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(|attributes| attributes.with_active(false))
        .select()?;
    let window = StartupSplash::new()?;
    window.set_application_version(crate::application_version().into());
    window.set_reduce_motion(midnight_ui::system_reduces_motion());
    let weak = window.as_weak();
    let _task = slint::spawn_local(async move {
        let Some(window) = weak.upgrade() else { return };
        if let Err(error) = show(&window).await {
            eprintln!("Midnight Explorer splash: {error}");
            let _ = slint::quit_event_loop();
        }
    })?;
    slint::run_event_loop()?;
    Ok(())
}

async fn show(window: &StartupSplash) -> Result<(), Box<dyn std::error::Error>> {
    let native = window.window().winit_window().await?;
    if let Some(monitor) = native.current_monitor() {
        let origin = monitor.position();
        let screen = monitor.size();
        let size = native.inner_size();
        window.window().set_position(slint::PhysicalPosition::new(
            origin.x + (screen.width.saturating_sub(size.width) / 2) as i32,
            origin.y + (screen.height.saturating_sub(size.height) / 2) as i32,
        ));
    }
    drop(native);

    window.show()?;
    Ok(())
}

#[cfg(test)]
#[path = "startup_splash_tests.rs"]
mod tests;
