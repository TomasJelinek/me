//! Native smoke: run beside trusted viewers/, pass two sources and an owned output directory.
use midnight_compare_ui::{ComparatorWindow, ComparatorWindows};
use midnight_core::{FileCompareLaunch, FileCompareSource, ViewerAppearance};
use slint::{
    ComponentHandle,
    platform::{Key, PointerEventButton, WindowEvent},
};
use std::{
    cell::{Cell, RefCell},
    io::Write,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

#[path = "../tests/support/resident.rs"]
mod resident;

/// Selects FemtoVG on wgpu (DX12 on Windows, as the application) with windows that open
/// without activation, so a probe never takes the keyboard from the desktop user.
fn select_inactive_backend() -> Result<(), slint::PlatformError> {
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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::var_os("MIDNIGHT_COMPARATOR_SIZE").is_some() {
        select_inactive_backend()?;
    }
    let paths: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if paths.len() != 3 {
        return Err("usage: native_comparator left right output-directory".into());
    }
    let runtime = resident::TestRuntime::new(tokio::runtime::Runtime::new()?);
    let manager = Rc::new(ComparatorWindows::new(
        midnight_compare_engine::Service::new(runtime.handle().clone(), runtime.spawner()),
    ));
    let comparator_snapshot = midnight_core::FileComparatorSnapshot::default();
    let window = manager.open(
        FileCompareLaunch {
            sources: paths[..2]
                .iter()
                .cloned()
                .map(FileCompareSource::Focused)
                .collect(),
            disabled_plugins: Arc::from([]),
            comparators: comparator_snapshot.preferences.clone(),
            comparator_policy: comparator_snapshot.id,
        },
        ViewerAppearance {
            family: "Consolas".into(),
            font_size: 15.0,
            foreground: [225, 229, 236, 255],
            background: [25, 29, 37, 255],
            selection: [55, 86, 124, 255],
            selection_text: [0; 4],
            accent: [133, 185, 244, 255],
        },
        // MIDNIGHT_COMPARATOR_SIZE=WIDTHxHEIGHT (logical) checks a larger window.
        std::env::var("MIDNIGHT_COMPARATOR_SIZE")
            .ok()
            .and_then(|size| {
                let (width, height) = size.split_once('x')?;
                Some(slint::LogicalSize::new(
                    width.parse().ok()?,
                    height.parse().ok()?,
                ))
            })
            .unwrap_or(slint::LogicalSize::new(1100.0, 720.0)),
        Rc::new(|chord, control| {
            midnight_core::ShortcutMap::new(&[])
                .ok()?
                .resolve(
                    chord,
                    if control {
                        midnight_core::ShortcutContext::ComparisonSearch
                    } else {
                        midnight_core::ShortcutContext::Comparison
                    },
                )
                .map(|action| action.id.clone())
        }),
    )?;
    let start = Instant::now();
    let stage = Rc::new(Cell::new(0));
    let last = Rc::new(Cell::new(start));
    let failure = Rc::new(RefCell::new(None));
    let failed = failure.clone();
    let writes = Rc::new(RefCell::new(Vec::new()));
    let pending = writes.clone();
    let writer = runtime.handle().clone();
    let directory = paths[2].clone();
    // Since when the picture frames shown were made for another canvas size.
    let unfit = Rc::new(Cell::new(None::<Instant>));
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(4),
        move || {
            let Some(window) = window.upgrade() else {
                return;
            };
            if window.get_choosing_files() && window.get_choice_error() {
                *failed.borrow_mut() = Some(format!(
                    "Comparison source error: {}",
                    window.get_choice_message()
                ));
                let _ = slint::quit_event_loop();
                return;
            }
            if start.elapsed() > Duration::from_secs(40) {
                *failed.borrow_mut() =
                    Some(format!("Comparison timed out: {}", window.get_status()));
                let _ = slint::quit_event_loop();
                return;
            }
            if window.get_surface().size().width == 0
                || window.get_geometry_revision() != window.get_frame_revision()
                || (window.get_image_mode() && window.get_rendered_mode() != stage.get() % 3)
            {
                return;
            }
            let image = match window.window().take_snapshot() {
                Ok(image) => image,
                Err(error) => {
                    *failed.borrow_mut() = Some(error.to_string());
                    let _ = slint::quit_event_loop();
                    return;
                }
            };
            if window.get_image_mode() {
                // Frames made for an earlier canvas (the window's layout settling) are
                // waited out and timed: what is measured is the frame that stays.
                let scale = window.window().scale_factor();
                let (left, right) = (
                    window.get_left_surface().size(),
                    window.get_right_surface().size(),
                );
                let across = if window.get_rendered_mode() == 0 {
                    left.width + right.width
                } else {
                    left.width
                };
                let canvas = (
                    window.get_content_width() * scale,
                    window.get_content_height() * scale,
                );
                if (across as f32 - canvas.0).abs() >= 1.0
                    || (left.height as f32 - canvas.1).abs() >= 1.0
                {
                    match unfit.get() {
                        None => {
                            eprintln!(
                                "image-unfit,mode={},frames {across}x{} on canvas {:.2}x{:.2}",
                                window.get_rendered_mode(),
                                left.height,
                                canvas.0,
                                canvas.1
                            );
                            unfit.set(Some(Instant::now()));
                            return;
                        }
                        Some(since) if since.elapsed() < Duration::from_secs(5) => return,
                        Some(_) => {}
                    }
                }
                if let Some(since) = unfit.take() {
                    eprintln!(
                        "image-fitted,ms={}",
                        since.elapsed().as_millis()
                    );
                }
            }
            eprintln!(
                "mode_ready_and_native_snapshot,stage={},mode={},ms={:.3}",
                stage.get(),
                stage.get() % 3,
                last.get().elapsed().as_secs_f64() * 1000.0
            );
            if window.get_text_view() && !window.get_image_mode() {
                // Texels of each pane's clip per physical pixel it is drawn on (1 is pixel
                // for pixel; below 1 a smaller frame stretched).
                let scale = window.window().scale_factor();
                let drawn = |texels: i32, length: f32| texels as f32 / (length * scale);
                eprintln!(
                    "texels,stage={},scale={scale},window={}x{},left={}x{} on {:.1}x{:.1} ({:.4}, {:.4}),right={} on {:.1} ({:.4})",
                    stage.get(),
                    image.width(),
                    image.height(),
                    window.get_view_left_width(),
                    window.get_view_height(),
                    window.get_view_left_length() * scale,
                    window.get_view_height_length() * scale,
                    drawn(window.get_view_left_width(), window.get_view_left_length()),
                    drawn(window.get_view_height(), window.get_view_height_length()),
                    window.get_view_right_width(),
                    window.get_view_right_length() * scale,
                    drawn(window.get_view_right_width(), window.get_view_right_length()),
                );
            }
            if window.get_image_mode() {
                // Texels of each picture frame per physical pixel it is drawn on, and the
                // canvas's sub-pixel phase (0 when it starts on a whole physical pixel).
                let scale = window.window().scale_factor();
                let (width, height) = (
                    window.get_content_width() * scale,
                    window.get_content_height() * scale,
                );
                let split = window.get_split_position();
                let (left, right) = (
                    window.get_left_surface().size(),
                    window.get_right_surface().size(),
                );
                let (left_on, right_on) = if window.get_rendered_mode() == 0 {
                    (width * split, width * (1.0 - split))
                } else {
                    (width, width)
                };
                let phase = |at: f32| at * scale - (at * scale).round();
                // A one-pixel checkerboard of two colors, shown at 100 %, keeps exactly those
                // colors only when it is drawn texel for pixel; resampled, it blends them.
                // The share of a 64 × 64 block in the left picture's middle that keeps them.
                let center = [
                    window.get_content_left() * scale
                        + if window.get_rendered_mode() == 0 { left_on / 2.0 } else { width / 2.0 - 300.0 },
                    window.get_content_top() * scale + height / 2.0,
                ];
                let mut kept = 0;
                for y in center[1] as usize - 32..center[1] as usize + 32 {
                    for x in center[0] as usize - 32..center[0] as usize + 32 {
                        let pixel = image.as_slice()[y * image.width() as usize + x];
                        kept += usize::from(matches!(
                            (pixel.r, pixel.g, pixel.b),
                            (40, 200, 220) | (200, 40, 40)
                        ));
                    }
                }
                eprintln!(
                    "image-texels,mode={},checker-exact={:.3},scale={scale},canvas={width:.2}x{height:.2},phase={:.2},{:.2},left={}x{} on {left_on:.2}x{height:.2} ({:.4}, {:.4}),right={}x{} on {right_on:.2} ({:.4})",
                    window.get_rendered_mode(),
                    kept as f32 / 4096.0,
                    phase(window.get_content_left()),
                    phase(window.get_content_top()),
                    left.width,
                    left.height,
                    left.width as f32 / left_on,
                    left.height as f32 / height,
                    right.width,
                    right.height,
                    right.width as f32 / right_on,
                );
            }
            if stage.get() >= 3 && stage.get() % 3 != 0 {
                for amount in [0.0, 0.25, 0.5, 0.75, 1.0, 0.5] {
                    let tick = Instant::now();
                    window.invoke_change_amount(amount);
                    if let Err(error) = window.window().take_snapshot() {
                        *failed.borrow_mut() = Some(error.to_string());
                        let _ = slint::quit_event_loop();
                        return;
                    }
                    eprintln!(
                        "amount_callback_and_native_snapshot,mode={},amount={amount},ms={:.3}",
                        stage.get() % 3,
                        tick.elapsed().as_secs_f64() * 1000.0
                    );
                }
                if let Err(error) = probe_drag(&window, stage.get() % 3) {
                    *failed.borrow_mut() = Some(error);
                    let _ = slint::quit_event_loop();
                    return;
                }
                window.invoke_change_amount(0.5);
            }
            if stage.get() < 3 {
                let path = directory.join(format!("comparison-{}.bmp", stage.get()));
                pending
                    .borrow_mut()
                    .push(writer.spawn_blocking(move || -> Result<(), String> {
                        std::fs::create_dir_all(path.parent().ok_or("Screenshot parent")?)
                            .map_err(|error| error.to_string())?;
                        let mut file = std::fs::OpenOptions::new()
                            .create_new(true)
                            .write(true)
                            .open(path)
                            .map_err(|error| error.to_string())?;
                        let mut bytes = b"BM".to_vec();
                        bytes.extend((54 + image.width() * image.height() * 4).to_le_bytes());
                        bytes.extend([0u8; 4]);
                        bytes.extend(54u32.to_le_bytes());
                        bytes.extend(40u32.to_le_bytes());
                        bytes.extend(image.width().to_le_bytes());
                        bytes.extend((-(image.height() as i32)).to_le_bytes());
                        bytes.extend(1u16.to_le_bytes());
                        bytes.extend(32u16.to_le_bytes());
                        bytes.extend([0u8; 24]);
                        for pixel in image.as_bytes().as_chunks::<4>().0 {
                            bytes.extend([pixel[2], pixel[1], pixel[0], 255]);
                        }
                        file.write_all(&bytes).map_err(|error| error.to_string())
                    }));
            }
            eprintln!("Comparator stage {}: {}", stage.get(), window.get_status());
            if window.get_image_mode() && stage.get() < 8 {
                stage.set(stage.get() + 1);
                last.set(Instant::now());
                window.set_mode(stage.get() % 3);
                window.invoke_change_mode(stage.get() % 3);
            } else {
                window.window().dispatch_event(WindowEvent::KeyPressed {
                    text: Key::Escape.into(),
                });
                window.window().dispatch_event(WindowEvent::KeyReleased {
                    text: Key::Escape.into(),
                });
                if window.window().is_visible() {
                    *failed.borrow_mut() = Some("Escape did not close comparison".into());
                }
                let _ = slint::quit_event_loop();
            }
        },
    );
    let event_loop_result = slint::run_event_loop();
    timer.stop();
    manager.close_all();
    event_loop_result?;
    for write in writes.borrow_mut().drain(..) {
        runtime.block_on(write)??;
    }
    if let Some(error) = failure.borrow_mut().take() {
        return Err(error.into());
    }
    Ok(())
}

fn probe_drag(window: &ComparatorWindow, mode: i32) -> Result<(), String> {
    let size = window
        .window()
        .size()
        .to_logical(window.window().scale_factor());
    // Bottom padding + status + spacing are fixed; content height comes from Slint.
    let canvas_top = size.height - 35.0 - window.get_content_height();
    let y = if mode == 1 {
        canvas_top + window.get_content_height() / 2.0
    } else {
        canvas_top - 18.0
    };
    let position =
        |fraction| slint::LogicalPosition::new(6.0 + window.get_content_width() * fraction, y);
    let start = position(0.35);
    let end = position(0.8);
    let tick = Instant::now();
    for event in [
        WindowEvent::PointerMoved { position: start },
        WindowEvent::PointerPressed {
            position: start,
            button: PointerEventButton::Left,
        },
        WindowEvent::PointerMoved { position: end },
        WindowEvent::PointerReleased {
            position: end,
            button: PointerEventButton::Left,
        },
    ] {
        window.window().dispatch_event(event);
    }
    let callback_ms = tick.elapsed().as_secs_f64() * 1000.0;
    let amount = window.get_amount();
    if !(0.65..=0.95).contains(&amount) {
        return Err(format!(
            "Mode {mode} pointer drag failed to move the visible control: {amount}"
        ));
    }
    window
        .window()
        .take_snapshot()
        .map_err(|error| error.to_string())?;
    eprintln!(
        "pointer_drag_and_native_snapshot,mode={mode},amount={amount:.3},dispatch_ms={callback_ms:.3},total_ms={:.3}",
        tick.elapsed().as_secs_f64() * 1000.0
    );
    Ok(())
}
