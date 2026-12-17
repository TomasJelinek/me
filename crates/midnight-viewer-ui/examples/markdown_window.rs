//! Open one Markdown file in a native viewer window, snapshot it as it first paints and
//! after each PageDown, and report how its prepared strips cover the canvas.
//!
//! `markdown_window file output-directory [pages]`. Run beside a staged trusted `viewers/`
//! directory. `MIDNIGHT_ACCEPTANCE_SIZE=WxH` (logical pixels) sizes the window and opens it
//! inactive on the GPU renderer; `MIDNIGHT_MARKDOWN_FULL_WIDTH=1` turns Full width on and
//! `MIDNIGHT_MARKDOWN_FONT_SIZE` sets the font size. The probe never reads settings and
//! sends input only to its own window.
#[path = "support/resident.rs"]
mod resident;

use midnight_core::*;
use midnight_viewer_ui::{ViewerWindow, ViewerWindows, WindowPlacement};
use slint::{
    ComponentHandle, Model,
    platform::{Key, WindowEvent},
};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Selects FemtoVG on wgpu with windows that open without activation, as
/// `native_acceptance` does.
fn select_inactive_backend() -> std::result::Result<(), slint::PlatformError> {
    let mut graphics = slint::wgpu_30::WGPUSettings::default();
    graphics.backends = slint::wgpu_30::wgpu::Backends::from_env().unwrap_or(if cfg!(windows) {
        slint::wgpu_30::wgpu::Backends::DX12
    } else {
        slint::wgpu_30::wgpu::Backends::PRIMARY
    });
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .with_winit_window_attributes_hook(|attributes| attributes.with_active(false))
        .renderer_name("femtovg-wgpu".into())
        .require_wgpu_30(slint::wgpu_30::WGPUConfiguration::Automatic(graphics))
        .select()
}

/// How the prepared strips cover the canvas, in physical pixels: the leftmost and
/// rightmost strip edge against the canvas, and texels per screen pixel.
fn coverage(window: &ViewerWindow) -> (String, bool) {
    let scale = window.window().scale_factor();
    let canvas = [
        window.get_content_width() * scale,
        window.get_content_height() * scale,
    ];
    let viewport = [
        window.get_raster_viewport_width(),
        window.get_raster_viewport_height(),
    ];
    let left = window.get_raster_offset_x() * viewport[0] * scale;
    let mut right = f32::MIN;
    let mut texels = [f32::MAX, f32::MIN];
    let mut widths = Vec::new();
    let bands = window.get_raster_bands();
    for band in bands.iter() {
        let drawn = band.width * viewport[0] * scale;
        right = right.max(left + drawn);
        let size = band.image.size();
        let ratio = size.width as f32 / drawn.max(1.0);
        texels = [texels[0].min(ratio), texels[1].max(ratio)];
        if !widths.contains(&size.width) {
            widths.push(size.width);
        }
    }
    if bands.row_count() == 0 {
        // One frame instead of strips: it is drawn over the raster viewport.
        let size = window.get_surface().size();
        let drawn = viewport[0] * scale;
        let full = size.width > 0 && drawn >= canvas[0] - 0.5;
        return (
            format!(
                "canvas {:.0}x{:.0}; frame {}x{} drawn {drawn:.1} wide (retained {});                  texels per pixel {:.4}; horizontal extent {:.4}; {}",
                canvas[0],
                canvas[1],
                size.width,
                size.height,
                window.get_retained_raster(),
                size.width as f32 / drawn.max(1.0),
                window.get_horizontal_extent(),
                if full { "full width" } else { "NOT FULL WIDTH" },
            ),
            full,
        );
    }
    let full = left <= 0.5 && right >= canvas[0] - 0.5;
    (
        format!(
            "canvas {:.0}x{:.0}; {} strips {widths:?} px wide from x {left:.1} to {right:.1}; \
             texels per pixel {:.4}..{:.4}; horizontal extent {:.4}; {}",
            canvas[0],
            canvas[1],
            bands.row_count(),
            texels[0],
            texels[1],
            window.get_horizontal_extent(),
            if full { "full width" } else { "NOT FULL WIDTH" },
        ),
        full,
    )
}

struct Probe {
    output: PathBuf,
    pages: usize,
    step: usize,
    since: Option<Instant>,
    last: String,
    started: Instant,
    narrow: usize,
    writes: Vec<tokio::task::JoinHandle<std::result::Result<(), String>>>,
    writer: tokio::runtime::Handle,
    error: Option<String>,
}

impl Probe {
    /// One timer tick: wait until the window has been quiet for a second, then snapshot
    /// it and page down. `Ok(true)` when done.
    fn tick(&mut self, window: &ViewerWindow) -> Result<bool> {
        if self.started.elapsed() > Duration::from_secs(120) {
            return Err(format!(
                "Timed out at step {}: {}; markdown {}, retained {}, {} strips, last {}",
                self.step,
                window.get_status(),
                window.get_markdown_mode(),
                window.get_retained_raster(),
                window.get_raster_bands().row_count(),
                self.last
            )
            .into());
        }
        if !window.get_markdown_mode() || window.get_status().starts_with("Opening") {
            return Ok(false);
        }
        let state = format!(
            "{}|{}|{}|{}",
            window.get_status(),
            window.get_raster_bands().row_count(),
            window.get_raster_offset_y(),
            window.get_position()
        );
        if state != self.last {
            self.last = state;
            self.since = Some(Instant::now());
            return Ok(false);
        }
        if self
            .since
            .is_some_and(|since| since.elapsed() < Duration::from_secs(1))
        {
            return Ok(false);
        }
        let (report, full) = coverage(window);
        let name = format!("{:02}-page", self.step);
        eprintln!(
            "Markdown {name} position {:.4} status {}: {report}",
            window.get_position(),
            window.get_status()
        );
        if !full {
            self.narrow += 1;
        }
        let image = window.window().take_snapshot()?;
        let path = self.output.join(format!("{name}.png"));
        self.writes.push(self.writer.spawn_blocking(move || {
            let file = std::fs::File::create(path).map_err(|error| error.to_string())?;
            let mut encoder = png::Encoder::new(file, image.width(), image.height());
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .map_err(|error| error.to_string())?
                .write_image_data(image.as_bytes())
                .map_err(|error| error.to_string())
        }));
        if self.step == self.pages || window.get_position() >= 0.9999 {
            return Ok(true);
        }
        self.step += 1;
        self.since = None;
        window.invoke_focus_content();
        let text: slint::SharedString = Key::PageDown.into();
        window
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        Ok(false)
    }
}

fn main() -> Result<()> {
    if std::env::var_os("MIDNIGHT_ACCEPTANCE_SIZE").is_some() {
        select_inactive_backend()?;
    }
    let mut arguments = std::env::args_os().skip(1);
    let usage = "usage: markdown_window file output-directory [pages]";
    let path = std::path::absolute(PathBuf::from(arguments.next().ok_or(usage)?))?;
    let output = PathBuf::from(arguments.next().ok_or(usage)?);
    let pages = match arguments.next() {
        Some(value) => value.to_str().ok_or("non-Unicode number")?.parse()?,
        None => 12,
    };
    std::fs::create_dir_all(&output)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let runtime = resident::ResidentRuntime::new(runtime)?;
    let service = midnight_viewer_engine::Service::new(runtime.handle().clone(), runtime.spawner());
    runtime.track_spare(&service);
    let manager = Rc::new(ViewerWindows::new(service));
    let parent = ViewerWindow::new()?;
    parent.set_caption("Markdown window probe — no preferences".into());
    let size = std::env::var("MIDNIGHT_ACCEPTANCE_SIZE")
        .ok()
        .and_then(|size| {
            let (width, height) = size.split_once('x')?;
            Some((width.parse().ok()?, height.parse().ok()?))
        })
        .unwrap_or((1000.0, 700.0));
    parent
        .window()
        .set_size(slint::LogicalSize::new(size.0, size.1));
    parent
        .window()
        .set_position(slint::PhysicalPosition::new(90, 90));
    parent.show()?;
    let entries: Arc<[Entry]> = vec![Entry::new(EntryId(1), path.clone(), EntryKind::File)].into();
    let font_size: u16 = std::env::var("MIDNIGHT_MARKDOWN_FONT_SIZE")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(16);
    let defaults = ViewerPreferences::default();
    let preferences = ViewerPreferences {
        markdown_full_width: std::env::var("MIDNIGHT_MARKDOWN_FULL_WIDTH").is_ok_and(|v| v == "1"),
        markdown_font: ViewerFontPreferences {
            size: font_size,
            ..defaults.markdown_font.clone()
        },
        ..defaults
    };
    let bindings = ShortcutMap::new(&[])?;
    let opening_manager = manager.clone();
    let mut open = Some(move |parent: &ViewerWindow| {
        opening_manager.open(
            ViewerLaunch {
                find: None,
                associations: Default::default(),
                tree: None,
                generated: None,
                preferences: Arc::new(preferences),
                focused: path,
                view: Arc::new(DirectoryIndex::from_entries(&entries)),
                entries,
                archive: None,
                basic: false,
                disabled_plugins: Arc::from([]),
            },
            ViewerAppearance {
                family: "system-ui".into(),
                font_size: f32::from(font_size),
                foreground: [31, 35, 40, 255],
                background: [255; 4],
                selection: [180, 210, 250, 255],
                selection_text: [0; 4],
                accent: [9, 105, 218, 255],
            },
            WindowPlacement::capture(parent.window()),
            Rc::new(move |chord, search| {
                bindings
                    .resolve(
                        chord,
                        if search {
                            ShortcutContext::ViewerSearch
                        } else {
                            ShortcutContext::Viewer
                        },
                    )
                    .map(|action| action.id.clone())
            }),
            Rc::new(|_| {}),
        )
    });
    let probe = Rc::new(RefCell::new(Probe {
        output,
        pages,
        step: 0,
        since: None,
        last: String::new(),
        started: Instant::now(),
        narrow: 0,
        writes: Vec::new(),
        writer: runtime.handle().clone(),
        error: None,
    }));
    let active = probe.clone();
    let mut window: Option<slint::Weak<ViewerWindow>> = None;
    let parent_weak = parent.as_weak();
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(50),
        move || {
            let Some(parent) = parent_weak.upgrade() else {
                return;
            };
            if let Some(open) = open.take() {
                match open(&parent) {
                    Ok(opened) => window = Some(opened),
                    Err(error) => {
                        active.borrow_mut().error = Some(error);
                        let _ = slint::quit_event_loop();
                    }
                }
                return;
            }
            let Some(window) = window.as_ref().and_then(slint::Weak::upgrade) else {
                return;
            };
            let mut probe = active.borrow_mut();
            match probe.tick(&window) {
                Ok(false) => {}
                result => {
                    probe.error = result.err().map(|error| error.to_string());
                    let _ = slint::quit_event_loop();
                }
            }
        },
    );
    slint::run_event_loop()?;
    timer.stop();
    manager.close_all();
    parent.hide()?;
    let mut probe = probe.borrow_mut();
    for write in probe.writes.drain(..) {
        runtime.block_on(write)??;
    }
    if let Some(error) = probe.error.take() {
        return Err(error.into());
    }
    if probe.narrow > 0 {
        return Err(format!("{} snapshots were not drawn at full width", probe.narrow).into());
    }
    eprintln!("PASS: every snapshot was drawn at full width");
    Ok(())
}
