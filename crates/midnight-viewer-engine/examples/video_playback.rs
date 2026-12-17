//! Video playback through the production viewer pipeline (helper, broker, pacing and
//! publication) without a native window or pixel upload: how many frames reach the window
//! in real time, and how evenly. `video_playback FILE [WIDTHxHEIGHT] [SECONDS]` plays FILE
//! on a canvas of WIDTHxHEIGHT physical pixels (1920x1080) and, after two seconds of warm-up,
//! counts the frames published over SECONDS (10). It needs the installed video runtime, so run
//! a copy of it placed beside the application's executable. Measurements:
//! docs/verification/2026-12-04-video-playback-speed.md.
#[path = "support/resident.rs"]
mod resident;

use midnight_core::*;
use midnight_viewer_engine::Service;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const WARM_UP: Duration = Duration::from_secs(2);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args_os().skip(1);
    let path = PathBuf::from(
        arguments
            .next()
            .ok_or("usage: video_playback FILE [WIDTHxHEIGHT] [SECONDS]")?,
    );
    let (width, height) = match arguments.next() {
        Some(size) => {
            let size = size.to_string_lossy().into_owned();
            let (width, height) = size.split_once('x').ok_or("size is WIDTHxHEIGHT")?;
            (width.parse()?, height.parse()?)
        }
        None => (1920, 1080),
    };
    let window = Duration::from_secs(match arguments.next() {
        Some(seconds) => seconds.to_string_lossy().parse()?,
        None => 10,
    });
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let runtime = resident::ResidentRuntime::new(runtime)?;
    let service = Service::new(runtime.handle().clone(), runtime.spawner());
    runtime.track_spare(&service);
    let entries: Arc<[Entry]> = vec![Entry::new(EntryId(1), path.clone(), EntryKind::File)].into();
    let session = service.open(
        ViewerLaunch {
            find: None,
            associations: Default::default(),
            tree: None,
            generated: None,
            preferences: Arc::default(),
            focused: path,
            view: Arc::new(DirectoryIndex::from_entries(&entries)),
            entries,
            archive: None,
            basic: false,
            disabled_plugins: Arc::from([]),
        },
        ViewerAppearance {
            family: "Segoe UI".into(),
            font_size: 13.0,
            foreground: [225, 229, 236, 255],
            background: [25, 29, 37, 255],
            selection: [55, 86, 124, 255],
            selection_text: [0; 4],
            accent: [133, 185, 244, 255],
        },
        ViewerGeometry {
            width,
            height,
            scale: 1.0,
        },
    )?;
    let opened = Instant::now();
    let mut play_sent = None;
    let mut first_frame = None;
    let mut size = (0, 0);
    // Publication times and media positions of the frames in the measured window.
    let mut arrivals: Vec<Instant> = Vec::new();
    let mut positions: Vec<Duration> = Vec::new();
    let mut ended = false;
    loop {
        for output in session.mailbox.take() {
            match output {
                ViewerOutput::MediaSnapshot(snapshot) => {
                    // A video plays as it opens; the measurement starts with its first
                    // playing snapshot. One that opens paused is started here.
                    if play_sent.is_none() && snapshot.phase == MediaPhase::Playing {
                        play_sent = Some(Instant::now());
                    }
                    if play_sent.is_none() && snapshot.phase == MediaPhase::Paused {
                        let control = MediaControl {
                            session: snapshot.session,
                            id: MediaControlId(snapshot.control.0 + 1),
                            action: MediaAction::SetPlaying(true),
                        };
                        if !session.send(ViewerInput::MediaControl(control)) {
                            return Err("play refused".into());
                        }
                        play_sent = Some(Instant::now());
                    }
                    if let MediaPhase::Failed(error) = &snapshot.phase {
                        return Err(format!("playback failed: {error}").into());
                    }
                    if let Some(started) = play_sent
                        && started.elapsed() >= WARM_UP
                    {
                        positions.push(snapshot.position);
                    }
                    ended |= snapshot.phase == MediaPhase::Ended;
                }
                ViewerOutput::Frame(frame) => {
                    if frame.mode == VIEWER_MODE_VIDEO {
                        first_frame.get_or_insert_with(Instant::now);
                        size = (frame.width, frame.height);
                        if play_sent.is_some_and(|started| started.elapsed() >= WARM_UP) {
                            arrivals.push(Instant::now());
                        }
                    }
                    service.retire(frame);
                }
                ViewerOutput::Status(status) if !status.is_empty() => eprintln!("status: {status}"),
                _ => {}
            }
        }
        if play_sent.is_some_and(|started| started.elapsed() >= WARM_UP + window) || ended {
            break;
        }
        if play_sent.is_none() && opened.elapsed() > Duration::from_secs(20) {
            return Err("the video did not open".into());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    session.close();
    let measured = arrivals
        .first()
        .zip(arrivals.last())
        .map_or(Duration::ZERO, |(first, last)| *last - *first);
    let mut intervals: Vec<f64> = arrivals
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).as_secs_f64() * 1000.0)
        .collect();
    intervals.sort_by(f64::total_cmp);
    let percentile = |fraction: f64| {
        intervals
            .get(((intervals.len() as f64 - 1.0) * fraction).round() as usize)
            .copied()
            .unwrap_or(0.0)
    };
    let media = positions
        .first()
        .zip(positions.last())
        .map_or(Duration::ZERO, |(first, last)| last.saturating_sub(*first));
    println!(
        "canvas {width}x{height}: frames {size:?}, first frame {:.0} ms after opening",
        first_frame.map_or(f64::NAN, |at| (at - opened).as_secs_f64() * 1000.0)
    );
    println!(
        "published {} frames in {:.2} s ({:.2} per second); media advanced {:.2} s",
        arrivals.len(),
        measured.as_secs_f64(),
        (arrivals.len().saturating_sub(1)) as f64 / measured.as_secs_f64().max(1e-9),
        media.as_secs_f64()
    );
    println!(
        "interval ms: 5th {:.2}, 25th {:.2}, median {:.2}, 75th {:.2}, 95th {:.2}, 99th {:.2}, max {:.2}",
        percentile(0.05),
        percentile(0.25),
        percentile(0.5),
        percentile(0.75),
        percentile(0.95),
        percentile(0.99),
        percentile(1.0)
    );
    drop(session);
    drop(service);
    runtime.shutdown_timeout(Duration::from_secs(15))?;
    Ok(())
}
