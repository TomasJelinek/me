//! Time opening an image in the installed image provider and drawing its fitted view as
//! the viewer engine requests a first paint (`image_scene::Scene::next_band`): one strip
//! per row of 256×256 tiles, one request at a time, through the real sandboxed process
//! and its pipes. No window is created.
//! Usage: image_fit_timing <trusted-app-executable> <WIDTHxHEIGHT> <image>... (read-only)
use midnight_image_viewer_host::{ImageSession, Source, Viewport};
use midnight_plugin_host::CapturedFile;
use std::{
    io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const EDGE: u32 = 256;

struct File(CapturedFile);
impl Source for File {
    fn length(&self) -> u64 {
        self.0.length()
    }
    fn version(&self) -> Vec<u8> {
        self.0.stable_version()
    }
    fn validate(&self) -> io::Result<()> {
        self.0.revalidate().map_err(io::Error::other)
    }
    fn read_at(&self, offset: u64, length: u32) -> io::Result<Vec<u8>> {
        self.0.read_at(offset, length).map_err(io::Error::other)
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let application = PathBuf::from(args.next().ok_or("application path required")?);
    let size = args.next().ok_or("WIDTHxHEIGHT required")?;
    let (width, height) = size
        .to_str()
        .and_then(|size| size.split_once('x'))
        .ok_or("WIDTHxHEIGHT required")?;
    let window = [width.parse::<u32>()?, height.parse::<u32>()?];
    let images: Vec<PathBuf> = args.map(PathBuf::from).collect();
    let providers = midnight_image_viewer_host::discover(&application)?;
    let provider = providers
        .iter()
        .find(|provider| provider.id == "midnight.viewer.image")
        .ok_or("image provider missing")?;
    for pass in 0..3 {
        for image in &images {
            let source = Arc::new(File(CapturedFile::capture(image)?));
            let cancel = AtomicBool::new(false);
            let began = Instant::now();
            let mut session =
                ImageSession::open(provider, source, &cancel, Duration::from_secs(30))?;
            let opened = began.elapsed();
            let metadata = session.metadata();
            let scale = (f64::from(window[0]) / f64::from(metadata.width))
                .min(f64::from(window[1]) / f64::from(metadata.height))
                .min(1.0);
            // `image_tiles::Plan` of a fitted view: the raster and one more fractional pixel.
            let tiles = |extent: u32, scale: f64| {
                ((f64::from(extent) * scale + 1.0) / f64::from(EDGE)).ceil() as u32
            };
            let (columns, rows) = (tiles(metadata.width, scale), tiles(metadata.height, scale));
            let mut render = |scale: f64| -> Result<(Duration, Duration), io::Error> {
                let began = Instant::now();
                let mut slowest = Duration::ZERO;
                for y in 0..rows {
                    let strip = Instant::now();
                    session.render(
                        Viewport {
                            width: columns * EDGE,
                            height: EDGE,
                            scale,
                            origin_x: 0.0,
                            origin_y: f64::from(y * EDGE) / scale,
                        },
                        &cancel,
                        Duration::from_secs(15),
                    )?;
                    slowest = slowest.max(strip.elapsed());
                }
                Ok((began.elapsed(), slowest))
            };
            let (fit, fit_slowest) = render(scale)?;
            // The same strips at 1:1 cost the provider only a copy: the transport.
            let (copies, _) = render(1.0)?;
            println!(
                "pass={pass} {} {}x{} open_ms={:.1} strips={} fit_ms={:.1} slowest_strip_ms={:.1} \
                 same_strips_1to1_ms={:.1} first_view_ms={:.1}",
                image.file_name().unwrap_or_default().to_string_lossy(),
                metadata.width,
                metadata.height,
                ms(opened),
                rows,
                ms(fit),
                ms(fit_slowest),
                ms(copies),
                ms(opened + fit),
            );
            cancel.store(true, Ordering::Release);
            session.close_checked()?;
        }
    }
    Ok(())
}
