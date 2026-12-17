//! Tests of the Linux platform decoders against the libraries this system has installed.
//!
//! Every test that loads a decoder family runs in a child process, the test binary started
//! again: a process maps one FFmpeg series and initializes GStreamer once, exactly like a
//! helper, and a child can also enter the real worker sandbox. Fixtures are encoded at test time with the system's
//! `ffmpeg` command; nothing binary is committed. A test whose library or encoder is absent
//! says so and passes vacuously only for that part (the output names what was skipped).
//!
//! Optional private FFmpeg builds for the version-dispatch tests: set
//! `MIDNIGHT_TEST_FFMPEG_DIRS` to folders that each hold one release's five shared libraries
//! (see the plugin README, "Distribution FFmpeg and GStreamer").
use super::{
    Decoders, Options, Search, ffmpeg, gstreamer,
    library::{self, Trust},
};
use crate::{
    decode_budget,
    media::{AudioTrack, Codec, NoDecoder, OutputBounds, Tried},
    playback_worker::{PlaybackDecoder, Sources},
};
use midnight_thumbnail_sdk::{ReadSeek, api};
use std::{
    cell::RefCell,
    io::{self, Cursor, Read},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::process::{CommandExt, ExitStatusExt},
    },
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
};

// ---------------------------------------------------------------------------------------
// Child processes
//
// A child is the test binary started again, not a fork of the test process: a fork inherits
// the address space of every other test thread (each one's stack and malloc arena), which at
// default parallelism exceeds the worker sandbox's address-space limit, so a family that
// maps memory after lockdown crashed. The child runs only the calling test: that test's
// earlier `in_child` calls return what their own children reported, and the call at the
// requested index runs its body in the fresh process, reports and exits.

/// Set in a child: the index, within its test, of the `in_child` call it runs.
const CHILD_CALL: &str = "MIDNIGHT_LINUX_MEDIA_CHILD_CALL";
/// Set in a child: what the test's earlier `in_child` calls returned, encoded.
const CHILD_EARLIER: &str = "MIDNIGHT_LINUX_MEDIA_CHILD_EARLIER";
/// Set in a child: the parent's scratch folder, which holds the fixtures it encoded.
const CHILD_SCRATCH: &str = "MIDNIGHT_LINUX_MEDIA_CHILD_SCRATCH";
/// The child's descriptor for the write end of the report pipe.
const REPORT_FD: RawFd = 3;

thread_local! {
    /// The running test's name and what each of its `in_child` calls returned, in order.
    static CALLS: RefCell<(String, Vec<Result<String, String>>)> =
        const { RefCell::new((String::new(), Vec::new())) };
}

/// Where a child writes its result: the pipe, or stdout once the sandbox closed the pipe.
pub(super) struct Report {
    fd: RawFd,
}

impl Report {
    /// Before entering the sandbox, which closes every descriptor above stderr: move the
    /// result pipe onto stdout.
    fn keep_through_lockdown(&mut self) {
        // SAFETY: dup2 of our own pipe end onto descriptor 1 in this child.
        unsafe { libc::dup2(self.fd, 1) };
        self.fd = 1;
    }
}

/// Whether this process is a child started by `in_child`.
fn is_child() -> bool {
    std::env::var_os(CHILD_CALL).is_some()
}

/// Run `body` in a child process (the test binary started again for this one call) and
/// return what it reported.
pub(super) fn in_child(
    body: impl FnOnce(&mut Report) -> Result<String, String>,
) -> Result<String, String> {
    // libtest runs each test on a thread named after it.
    let test = std::thread::current()
        .name()
        .filter(|name| *name != "main")
        .expect("in_child runs on a test thread named after its test")
        .to_owned();
    let call = CALLS.with_borrow_mut(|(name, results)| {
        if *name != test {
            *name = test.clone();
            results.clear();
        }
        results.len()
    });
    let result = match std::env::var(CHILD_CALL) {
        Ok(target) if target == call.to_string() => run_and_exit(body),
        // An earlier call of the test this child runs: what the parent saw.
        Ok(_) => decode_results(&std::env::var(CHILD_EARLIER).unwrap_or_default())
            .into_iter()
            .nth(call)
            .unwrap_or_else(|| panic!("the parent sent no result for call {call}")),
        Err(_) => run_in_new_process(&test, call),
    };
    CALLS.with_borrow_mut(|(_, results)| results.push(result.clone()));
    result
}

/// In the child: run `body`, write its result to the report pipe and exit without running
/// the rest of the test.
fn run_and_exit(body: impl FnOnce(&mut Report) -> Result<String, String>) -> ! {
    let mut report = Report { fd: REPORT_FD };
    let result = catch_unwind(AssertUnwindSafe(|| body(&mut report))).unwrap_or_else(|panic| {
        let text = panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
            .unwrap_or_default();
        Err(format!("panicked: {text}"))
    });
    let text = encode_result(&result);
    let mut bytes = text.as_bytes();
    while !bytes.is_empty() {
        // SAFETY: writing our own buffer to our own descriptor.
        let written = unsafe { libc::write(report.fd, bytes.as_ptr().cast(), bytes.len()) };
        if written <= 0 {
            break;
        }
        bytes = &bytes[written as usize..];
    }
    // SAFETY: leave without running destructors, atexit handlers or the test harness.
    unsafe { libc::_exit(0) }
}

/// In the parent: start the test binary again to run call `call` of `test`, and return what
/// that child reports.
fn run_in_new_process(test: &str, call: usize) -> Result<String, String> {
    let mut pipe = [0; 2];
    // SAFETY: a new pipe. Close-on-exec keeps both ends out of every child, ours included;
    // ours receives the write end only as its copy on REPORT_FD.
    assert_eq!(
        unsafe { libc::pipe2(pipe.as_mut_ptr(), libc::O_CLOEXEC) },
        0
    );
    // SAFETY: both descriptors are new and owned only here.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(pipe[0]), OwnedFd::from_raw_fd(pipe[1])) };
    let write_fd = write.as_raw_fd();
    let earlier = CALLS.with_borrow(|(_, results)| {
        results
            .iter()
            .map(|result| hex(encode_result(result).as_bytes()))
            .collect::<Vec<_>>()
            .join(",")
    });
    let mut command = Command::new(std::env::current_exe().expect("the test binary's path"));
    command
        .args(["--exact", test, "--test-threads=1", "--quiet"])
        .env(CHILD_CALL, call.to_string())
        .env(CHILD_EARLIER, earlier)
        .env(CHILD_SCRATCH, scratch())
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    let report_fd = move || {
        // SAFETY: dup2 and fcntl are async-signal-safe; the copy on REPORT_FD (or the write
        // end itself, when it already is REPORT_FD) loses close-on-exec in this child only.
        let done = unsafe {
            if write_fd == REPORT_FD {
                libc::fcntl(REPORT_FD, libc::F_SETFD, 0) == 0
            } else {
                libc::dup2(write_fd, REPORT_FD) == REPORT_FD
            }
        };
        if done {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    };
    // SAFETY: the hook calls only async-signal-safe functions.
    unsafe { command.pre_exec(report_fd) };
    let mut child = command.spawn().expect("the test binary starts again");
    drop(write);
    let mut output = Vec::new();
    std::fs::File::from(read)
        .read_to_end(&mut output)
        .expect("the report pipe reads");
    let status = child.wait().expect("the child ends");
    if let Some(signal) = status.signal() {
        return Err(format!(
            "child ended by signal {signal} after reporting {:?}",
            String::from_utf8_lossy(&output)
        ));
    }
    let text = String::from_utf8_lossy(&output).into_owned();
    match text.split_once(':') {
        Some(("ok", rest)) => Ok(rest.to_owned()),
        Some(("err", rest)) => Err(rest.to_owned()),
        _ => Err(format!(
            "child ({status}) reported nothing usable: {text:?}"
        )),
    }
}

/// The report protocol: "ok:" or "err:", then the text.
fn encode_result(result: &Result<String, String>) -> String {
    match result {
        Ok(text) => format!("ok:{text}"),
        Err(text) => format!("err:{text}"),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The earlier results `run_in_new_process` passes: hexadecimal reports, comma-separated.
fn decode_results(encoded: &str) -> Vec<Result<String, String>> {
    encoded
        .split(',')
        .filter(|item| !item.is_empty())
        .map(|item| {
            let bytes: Vec<u8> = (0..item.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&item[at..at + 2], 16).expect("a hexadecimal report"))
                .collect();
            let text = String::from_utf8(bytes).expect("a UTF-8 report");
            match text.split_once(':') {
                Some(("ok", rest)) => Ok(rest.to_owned()),
                Some(("err", rest)) => Err(rest.to_owned()),
                _ => panic!("a report without its kind: {text:?}"),
            }
        })
        .collect()
}

fn check(condition: bool, message: impl FnOnce() -> String) -> Result<(), String> {
    if condition { Ok(()) } else { Err(message()) }
}

// ---------------------------------------------------------------------------------------
// Fixtures, encoded at test time

fn tool(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        .map(|folder| Path::new(folder).join(name))
        .find(|path| path.is_file())
}

/// The test process's scratch folder; a child uses its parent's.
fn scratch() -> PathBuf {
    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    FOLDER
        .get_or_init(|| {
            if let Some(folder) = std::env::var_os(CHILD_SCRATCH) {
                return PathBuf::from(folder);
            }
            let folder =
                std::env::temp_dir().join(format!("midnight-linux-media-{}", std::process::id()));
            std::fs::create_dir_all(&folder).expect("test scratch folder");
            folder
        })
        .clone()
}

/// Four seconds of solid colour: red, green, blue, white, one second each, 25 fps, 320x240.
const COLOURS: &str = "color=c=red:s=320x240:r=25:d=1[a];color=c=lime:s=320x240:r=25:d=1[b];\
color=c=blue:s=320x240:r=25:d=1[c];color=c=white:s=320x240:r=25:d=1[d];\
[a][b][c][d]concat=n=4:v=1:a=0[v]";

/// Encode `name` with the system's ffmpeg, once per test process; `None` without ffmpeg or
/// the encoder. A child reads what its parent encoded before starting it (the parent leaves
/// no file for a fixture it could not make), so it takes the same path through its test.
fn fixture(name: &str) -> Option<Vec<u8>> {
    static MADE: Mutex<Vec<(String, Option<Vec<u8>>)>> = Mutex::new(Vec::new());
    if is_child() {
        return std::fs::read(scratch().join(name)).ok();
    }
    let mut made = MADE.lock().unwrap_or_else(|error| error.into_inner());
    if let Some((_, bytes)) = made.iter().find(|(made, _)| made == name) {
        return bytes.clone();
    }
    let bytes = encode(name);
    if bytes.is_none() {
        let _ = std::fs::remove_file(scratch().join(name));
        eprintln!("fixture {name} unavailable: no ffmpeg command or encoder on this system");
    }
    made.push((name.to_owned(), bytes.clone()));
    bytes
}

fn encode(name: &str) -> Option<Vec<u8>> {
    let ffmpeg = tool("ffmpeg")?;
    let output = scratch().join(name);
    let sine = "sine=frequency=440:sample_rate=44100:duration=4";
    let colours = [
        "-f",
        "lavfi",
        "-i",
        sine,
        "-filter_complex",
        COLOURS,
        "-map",
        "[v]",
        "-map",
        "0:a",
    ];
    let mut arguments: Vec<String> = Vec::new();
    let mut push = |items: &[&str]| arguments.extend(items.iter().map(|item| (*item).to_owned()));
    match name {
        "h264-aac.mp4" => {
            push(&colours);
            push(&[
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-g",
                "25",
                "-c:a",
                "aac",
                "-movflags",
                "+faststart",
            ]);
        }
        "h264-aac-moov-last.mp4" => {
            push(&colours);
            push(&[
                "-c:v", "libx264", "-pix_fmt", "yuv420p", "-g", "25", "-c:a", "aac",
            ]);
        }
        "hevc-aac.mkv" => {
            push(&colours);
            push(&[
                "-c:v",
                "libx265",
                "-x265-params",
                "log-level=none",
                "-pix_fmt",
                "yuv420p",
                "-g",
                "25",
                "-c:a",
                "aac",
            ]);
        }
        "mpeg4-mp3.avi" => {
            push(&colours);
            push(&["-c:v", "mpeg4", "-g", "25", "-c:a", "libmp3lame"]);
        }
        // Windows Media Video 8 and Audio 2, and version 7 and 1, in ASF: the containers
        // of `.wmv` and `.asf` files. FFmpeg encodes no WMV 9 or VC-1, which it decodes.
        "wmv2-wmav2.wmv" => {
            push(&colours);
            push(&["-c:v", "wmv2", "-g", "25", "-c:a", "wmav2"]);
        }
        "wmv1-wmav1.asf" => {
            push(&colours);
            push(&["-c:v", "wmv1", "-g", "25", "-c:a", "wmav1", "-f", "asf"]);
        }
        // NTSC's 30000/1001 frames a second: frame times are not whole microseconds, and
        // B-frames come out of order.
        "h264-ntsc.mp4" => {
            push(&[
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=160x90:rate=30000/1001:duration=1",
            ]);
            push(&[
                "-c:v", "libx264", "-pix_fmt", "yuv420p", "-g", "12", "-bf", "2",
            ]);
        }
        "rotated.mp4" => {
            let base = scratch().join("rotation-base.mp4");
            let status = Command::new(&ffmpeg)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                ])
                .arg("testsrc=size=320x240:rate=25:duration=1")
                .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
                .arg(&base)
                .status()
                .ok()?;
            if !status.success() {
                return None;
            }
            let base = base.to_string_lossy().into_owned();
            push(&["-display_rotation", "90", "-i", &base, "-c", "copy"]);
        }
        _ => return None,
    }
    let status = Command::new(&ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(&arguments)
        .arg(&output)
        .status()
        .ok()?;
    if !status.success() {
        return None;
    }
    std::fs::read(&output).ok()
}

/// The MPEG-4 AVI with an unknown codec tag (no decoder anywhere knows it).
fn unknown_codec() -> Option<Vec<u8>> {
    let mut bytes = fixture("mpeg4-mp3.avi")?;
    let mut patched = 0;
    for tag in [*b"FMP4", *b"fmp4"] {
        let mut index = 0;
        while let Some(found) = bytes[index..].windows(4).position(|window| window == tag) {
            let at = index + found;
            bytes[at..at + 4].copy_from_slice(b"ZQ9X");
            index = at + 4;
            patched += 1;
        }
    }
    (patched > 0).then_some(bytes)
}

// ---------------------------------------------------------------------------------------
// Decoder harness

fn options(ffmpeg: Search, gstreamer: Search) -> Options {
    Options {
        ffmpeg,
        gstreamer,
        trust: Trust::ROOT,
    }
}

fn request(bytes: &[u8], frame: u8, edge: u32) -> api::Request {
    api::Request {
        id: 7,
        source_length: bytes.len() as u64,
        width: edge,
        height: edge,
        frame,
    }
}

fn thumbnail(decoders: &Decoders, bytes: &[u8], frame: u8, edge: u32) -> io::Result<api::Frame> {
    decoders.thumbnail(&request(bytes, frame, edge), &mut Cursor::new(bytes))
}

/// The dominant colour of an RGBA picture's centre: r, g, b or w (white), or '?'.
fn colour(width: u32, height: u32, rgba: &[u8]) -> char {
    let at = ((height / 2 * width + width / 2) * 4) as usize;
    let [r, g, b] = [rgba[at], rgba[at + 1], rgba[at + 2]];
    match (r > 180, g > 180, b > 180) {
        (true, true, true) => 'w',
        (true, false, false) if g < 90 && b < 90 => 'r',
        (false, true, false) if r < 90 && b < 90 => 'g',
        (false, false, true) if r < 90 && g < 90 => 'b',
        _ => '?',
    }
}

struct Memory(Vec<u8>);

impl Sources for Memory {
    fn length(&self) -> u64 {
        self.0.len() as u64
    }

    fn cursor(&self) -> Box<dyn ReadSeek + '_> {
        Box::new(Cursor::new(&self.0[..]))
    }
}

/// What a playback session saw, for comparison between the families.
#[derive(Debug, Default)]
struct Session {
    duration: Option<u64>,
    size: (u32, u32),
    audio: Option<AudioTrack>,
    /// (time in ms, colour) of the first frames, then of the first frames after a 2.5 s seek.
    frames: Vec<(i64, char)>,
    after_seek: Vec<(i64, char)>,
    pcm_frames: u64,
    pcm_peak: i16,
    pcm_after_seek: Option<u64>,
}

fn play(decoders: &Decoders, bytes: Vec<u8>) -> io::Result<Session> {
    let sources = Memory(bytes);
    let mut seen = Session::default();
    decoders.playback(
        &sources,
        OutputBounds {
            width: 160,
            height: 160,
        },
        &mut |decoder: &mut dyn PlaybackDecoder| {
            let metadata = decoder.metadata();
            seen.duration = metadata.duration_micros;
            seen.size = (metadata.width, metadata.height);
            seen.audio = Some(decoder.audio_track());
            for _ in 0..30 {
                let Some(frame) = decoder.next_frame()? else {
                    break;
                };
                seen.frames.push((
                    frame.presentation_micros / 1000,
                    colour(frame.width, frame.height, &frame.rgba),
                ));
            }
            if decoder.audio_track() == AudioTrack::Qualified {
                for _ in 0..10 {
                    let Some(block) = decoder.pcm(4800)? else {
                        break;
                    };
                    seen.pcm_frames += (block.samples.len() / 2) as u64;
                    seen.pcm_peak = seen.pcm_peak.max(
                        block
                            .samples
                            .iter()
                            .map(|s| s.saturating_abs())
                            .max()
                            .unwrap_or(0),
                    );
                }
            }
            decoder.seek(2_500_000)?;
            for _ in 0..5 {
                let Some(frame) = decoder.next_frame()? else {
                    break;
                };
                seen.after_seek.push((
                    frame.presentation_micros / 1000,
                    colour(frame.width, frame.height, &frame.rgba),
                ));
            }
            if decoder.audio_track() == AudioTrack::Qualified {
                seen.pcm_after_seek = decoder.pcm(4800)?.map(|block| block.first_frame);
            }
            Ok(())
        },
    )?;
    Ok(seen)
}

/// Checks shared by both families on the four-colour H.264/AAC fixture.
fn check_four_colour_session(seen: &Session) -> Result<(), String> {
    check_four_colours_from(seen, 0)
}

/// The checks of `check_four_colour_session` for a fixture whose first video frame is at
/// `start` milliseconds of the container's timeline: 0 in MP4; one audio frame (46 ms)
/// in ASF as FFmpeg writes it, which starts the video after the first audio frame.
fn check_four_colours_from(seen: &Session, start: i64) -> Result<(), String> {
    check(seen.size == (320, 240), || format!("size {:?}", seen.size))?;
    check(
        seen.duration
            .is_some_and(|duration| (3_900_000..=4_200_000).contains(&duration)),
        || format!("duration {:?}", seen.duration),
    )?;
    check(seen.audio == Some(AudioTrack::Qualified), || {
        format!("audio {:?}", seen.audio)
    })?;
    check(seen.frames.len() == 30, || {
        format!("{} frames", seen.frames.len())
    })?;
    check(seen.frames[0] == (start, 'r'), || {
        format!("first frame {:?}", seen.frames[0])
    })?;
    check(
        seen.frames
            .windows(2)
            .all(|pair| pair[1].0 == pair[0].0 + 40),
        || {
            format!(
                "frame times {:?}",
                seen.frames.iter().map(|frame| frame.0).collect::<Vec<_>>()
            )
        },
    )?;
    check(seen.frames[25] == (start + 1000, 'g'), || {
        format!("frame 25 {:?}", seen.frames[25])
    })?;
    check(seen.pcm_frames == 48_000, || {
        format!("{} PCM frames", seen.pcm_frames)
    })?;
    check(seen.pcm_peak > 2_000, || {
        format!("PCM peak {}", seen.pcm_peak)
    })?;
    // The first frame at or after the 2.5 s target (2520 ms from a start at 0).
    let after = start + (2500 - start + 39) / 40 * 40;
    check(seen.after_seek.first() == Some(&(after, 'b')), || {
        format!("after seek {:?}", seen.after_seek)
    })?;
    check(seen.pcm_after_seek == Some(0), || {
        format!("PCM after seek {:?}", seen.pcm_after_seek)
    })
}

fn describe(error: &io::Error) -> String {
    match NoDecoder::find(error) {
        Some(missing) => format!(
            "NoDecoder(codec {:?}, tried {:#04x})",
            missing.codec, missing.tried.0
        ),
        None => format!("{:?}: {error}", error.kind()),
    }
}

// ---------------------------------------------------------------------------------------
// Tests: the distribution's FFmpeg

#[test]
fn the_distribution_ffmpeg_is_found_by_soname_and_checked_against_its_series() {
    let result = in_child(|_| {
        let loaded =
            ffmpeg::load(&Search::System, Trust::ROOT).map_err(|error| error.to_string())?;
        let versions = loaded.api.versions;
        let mapped = library::ffmpeg_sonames();
        // One series only: every mapped FFmpeg library belongs to the loaded set.
        check(
            mapped.iter().all(|(stem, major)| match stem.as_str() {
                "libavcodec" => *major == versions.avcodec >> 16,
                "libavformat" => *major == versions.avformat >> 16,
                "libavutil" => *major == versions.avutil >> 16,
                "libswscale" => *major == versions.swscale >> 16,
                "libswresample" => *major == versions.swresample >> 16,
                _ => false,
            }),
            || format!("mapped {mapped:?} for {versions}"),
        )?;
        // A second load in the same process is refused rather than mapping another series.
        check(
            matches!(
                ffmpeg::load(&Search::System, Trust::ROOT),
                Err(ffmpeg::Unavailable::Mixed(_))
            ),
            || "a second FFmpeg load was not refused".into(),
        )?;
        Ok(format!("{versions}; mapped {mapped:?}"))
    });
    match result {
        Ok(found) => eprintln!("distribution FFmpeg: {found}"),
        Err(error) if error.contains("no supported FFmpeg") => {
            eprintln!("skipped: no distribution FFmpeg installed ({error})")
        }
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn the_distribution_ffmpeg_decodes_h264_and_aac_thumbnails_and_playback() {
    let Some(bytes) = fixture("h264-aac.mp4") else {
        return;
    };
    let result = in_child(move |_| {
        let decoders = Decoders::load(&options(Search::System, Search::Hidden));
        check(decoders.ffmpeg.is_some(), || {
            "no distribution FFmpeg".into()
        })?;
        let mut colours = String::new();
        for frame in 0..6 {
            let thumbnail =
                thumbnail(&decoders, &bytes, frame, 64).map_err(|error| describe(&error))?;
            check((thumbnail.width, thumbnail.height) == (64, 48), || {
                format!("thumbnail size {}x{}", thumbnail.width, thumbnail.height)
            })?;
            colours.push(colour(thumbnail.width, thumbnail.height, &thumbnail.rgba));
        }
        // 10%, 25%, 40%, 55%, 70% and 85% of four seconds.
        check(colours == "rggbbw", || {
            format!("thumbnail colours {colours}")
        })?;
        let seen = play(&decoders, bytes).map_err(|error| describe(&error))?;
        check_four_colour_session(&seen)?;
        Ok(format!("{colours} {seen:?}"))
    });
    result.unwrap();
}

#[test]
fn hevc_mpeg4_and_mp3_decode_through_the_distribution_ffmpeg() {
    for name in ["hevc-aac.mkv", "mpeg4-mp3.avi"] {
        let Some(bytes) = fixture(name) else { continue };
        let result = in_child(move |_| {
            let decoders = Decoders::load(&options(Search::System, Search::Hidden));
            let frame = thumbnail(&decoders, &bytes, 0, 64).map_err(|error| describe(&error))?;
            check(
                colour(frame.width, frame.height, &frame.rgba) == 'r',
                || "first sample is not red".into(),
            )?;
            let seen = play(&decoders, bytes).map_err(|error| describe(&error))?;
            check(
                seen.audio == Some(AudioTrack::Qualified) && seen.pcm_peak > 2_000,
                || format!("{seen:?}"),
            )?;
            check(
                seen.after_seek
                    .first()
                    .is_some_and(|frame| frame.1 == 'b' && frame.0 >= 2500),
                || format!("{seen:?}"),
            )?;
            Ok(String::new())
        });
        result.unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

/// The extensions that `thumbnailer.json` routes to the video helpers.
fn routed_extensions() -> Vec<String> {
    let manifest = include_str!("../../../thumbnailer.json");
    let list = manifest
        .split_once("\"extensions\"")
        .and_then(|(_, rest)| rest.split_once('['))
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(list, _)| list)
        .expect("thumbnailer.json lists extensions");
    list.split(',')
        .map(|item| item.trim().trim_matches('"').to_owned())
        .collect()
}

#[test]
fn every_routed_extension_has_its_demuxer_in_both_families() {
    let whitelist: Vec<&str> = ffmpeg::FORMATS.to_str().unwrap().split(',').collect();
    let extensions = routed_extensions();
    assert!(extensions.iter().any(|extension| extension == "wmv"));
    for extension in &extensions {
        // FFmpeg's demuxer name and GStreamer's plugin of each extension's container. Ogg
        // has none in GStreamer: its demuxer starts a thread, which the sandbox refuses.
        let (demuxer, plugin) = match extension.as_str() {
            "webm" | "mkv" | "mk3d" => ("matroska", Some("matroska")),
            "avi" => ("avi", Some("avi")),
            "ogg" | "ogv" => ("ogg", None),
            "mp4" | "m4v" | "mov" | "qt" | "3gp" | "3g2" => ("mov", Some("isomp4")),
            "wmv" | "asf" => ("asf", Some("asf")),
            other => panic!("no container known for the routed extension {other}"),
        };
        assert!(
            whitelist.contains(&demuxer),
            "{extension}: FFmpeg {demuxer}"
        );
        assert_eq!(
            plugin.is_some_and(|plugin| gstreamer::PLUGINS.contains(&plugin)),
            plugin.is_some(),
            "{extension}: GStreamer {plugin:?}"
        );
    }
    assert!(!gstreamer::PLUGINS.contains(&"ogg"));
}

/// The first page of an Ogg Theora stream (its identification header, for a 32x32 picture
/// at 25 fps): what typefind recognizes as Ogg video.
fn ogg_page() -> Vec<u8> {
    let mut header = b"\x80theora\x03\x02\x01".to_vec();
    header.extend_from_slice(&[0, 2, 0, 2]); // 2x2 macroblocks
    header.extend_from_slice(&[0, 0, 32, 0, 0, 32, 0, 0]); // 32x32 picture at 0, 0
    header.extend_from_slice(&[0, 0, 0, 25, 0, 0, 0, 1]); // 25 fps
    header.extend_from_slice(&[0, 0, 1, 0, 0, 1, 0]); // square pixels, no colour space
    header.extend_from_slice(&[0, 0, 0, 0xc0, 0]); // no bitrate, quality 48
    let mut page = b"OggS\0\x02".to_vec();
    page.extend_from_slice(&[0; 8]); // granule position
    page.extend_from_slice(&1u32.to_le_bytes()); // serial number
    page.extend_from_slice(&[0; 8]); // sequence number, checksum
    page.extend_from_slice(&[1, header.len() as u8]);
    page.extend_from_slice(&header);
    page
}

#[cfg(feature = "playback-worker")]
#[test]
fn gstreamer_refuses_ogg_inside_the_sandbox_instead_of_aborting() {
    // GStreamer's Ogg demuxer, fed in push mode, starts a thread when its input activates;
    // inside the sandbox GLib aborts the helper when that thread is refused.
    let result = in_child(|report| {
        let decoders = Decoders::load(&options(Search::Hidden, Search::System));
        if decoders.gstreamer.is_none() {
            return Ok("skipped: GStreamer is not installed".into());
        }
        lockdown(report, false)?;
        let bytes = ogg_page();
        let missing = Some(NoDecoder {
            codec: Codec::Unknown,
            tried: Tried::GSTREAMER,
        });
        let error = thumbnail(&decoders, &bytes, 0, 64)
            .err()
            .ok_or("an Ogg page decoded")?;
        check(NoDecoder::find(&error) == missing, || describe(&error))?;
        let error = decoders
            .playback(
                &Memory(bytes),
                OutputBounds {
                    width: 32,
                    height: 32,
                },
                &mut |_: &mut dyn PlaybackDecoder| Err(io::Error::other("an Ogg page played")),
            )
            .unwrap_err();
        check(NoDecoder::find(&error) == missing, || describe(&error))?;
        Ok("refused".into())
    });
    match result {
        Ok(outcome) => eprintln!("{outcome}"),
        Err(error) => panic!("{error}"),
    }
}

/// Thumbnails at the six sample positions and a playback session of the four-colour
/// Windows Media fixture, checked as for H.264.
fn decode_windows_media(decoders: &Decoders, bytes: Vec<u8>) -> Result<String, String> {
    let mut colours = String::new();
    for frame in 0..6 {
        let thumbnail = thumbnail(decoders, &bytes, frame, 64).map_err(|error| describe(&error))?;
        check((thumbnail.width, thumbnail.height) == (64, 48), || {
            format!("thumbnail size {}x{}", thumbnail.width, thumbnail.height)
        })?;
        colours.push(colour(thumbnail.width, thumbnail.height, &thumbnail.rgba));
    }
    check(colours == "rggbbw", || {
        format!("thumbnail colours {colours}")
    })?;
    let seen = play(decoders, bytes).map_err(|error| describe(&error))?;
    // FFmpeg's ASF muxer starts the video one Windows Media Audio frame (2048 samples at
    // 44.1 kHz, 46 ms in ASF's millisecond time base) after the audio.
    check_four_colours_from(&seen, 46)?;
    Ok(format!("{colours} {seen:?}"))
}

#[test]
fn windows_media_in_asf_decodes_through_the_distribution_ffmpeg() {
    for name in ["wmv2-wmav2.wmv", "wmv1-wmav1.asf"] {
        let Some(bytes) = fixture(name) else { continue };
        let result = in_child(move |_| {
            let decoders = Decoders::load(&options(Search::System, Search::Hidden));
            check(decoders.ffmpeg.is_some(), || {
                "no distribution FFmpeg".into()
            })?;
            decode_windows_media(&decoders, bytes)
        });
        result.unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

// ---------------------------------------------------------------------------------------
// Tests: GStreamer, with the FFmpeg libraries hidden from the helper

#[test]
fn without_ffmpeg_gstreamer_decodes_windows_media_with_its_asf_demuxer() {
    let Some(bytes) = fixture("wmv2-wmav2.wmv") else {
        return;
    };
    let result = in_child(move |_| {
        let decoders = Decoders::load(&options(Search::Hidden, Search::System));
        let gstreamer = decoders.gstreamer.ok_or("GStreamer is not installed")?;
        let asf = gstreamer.plugins.contains(&"asf");
        let libav = gstreamer.plugins.contains(&"libav");
        if asf && libav {
            return decode_windows_media(&decoders, bytes);
        }
        // Without gst-plugins-ugly's demuxer, or without gst-libav's decoders, the report
        // is precise: a missing plugin for the container, or the codec.
        let error = thumbnail(&decoders, &bytes, 0, 64)
            .err()
            .ok_or("decoded without the plugins")?;
        let codec = if asf { Codec::Vc1 } else { Codec::Unknown };
        check(
            NoDecoder::find(&error)
                == Some(NoDecoder {
                    codec,
                    tried: Tried::GSTREAMER,
                }),
            || describe(&error),
        )?;
        Ok(format!(
            "skipped decoding: asf {asf}, libav {libav} (plugins {:?}, skipped {:?})",
            gstreamer.plugins, gstreamer.skipped
        ))
    });
    match result {
        Ok(outcome) => eprintln!("{outcome}"),
        Err(error) if error.contains("GStreamer is not installed") => eprintln!("skipped: {error}"),
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn without_ffmpeg_gstreamer_decodes_h264_and_aac_thumbnails_and_playback() {
    let Some(bytes) = fixture("h264-aac.mp4") else {
        return;
    };
    let result = in_child(move |_| {
        let decoders = Decoders::load(&options(Search::Hidden, Search::System));
        check(decoders.ffmpeg.is_none(), || "FFmpeg was not hidden".into())?;
        let gstreamer = decoders.gstreamer.ok_or("GStreamer is not installed")?;
        let mut colours = String::new();
        for frame in 0..6 {
            let thumbnail =
                thumbnail(&decoders, &bytes, frame, 64).map_err(|error| describe(&error))?;
            check((thumbnail.width, thumbnail.height) == (64, 48), || {
                format!("thumbnail size {}x{}", thumbnail.width, thumbnail.height)
            })?;
            colours.push(colour(thumbnail.width, thumbnail.height, &thumbnail.rgba));
        }
        check(colours == "rggbbw", || {
            format!("thumbnail colours {colours}")
        })?;
        let seen = play(&decoders, bytes).map_err(|error| describe(&error))?;
        check_four_colour_session(&seen)?;
        Ok(format!("plugins {:?}", gstreamer.plugins))
    });
    match result {
        Err(error) if error.contains("GStreamer is not installed") => eprintln!("skipped: {error}"),
        other => {
            other.unwrap();
        }
    }
}

#[test]
fn gstreamer_seeks_an_mp4_whose_index_follows_the_media() {
    // The demuxer must fetch the index from the end through a byte seek on our source pad,
    // then seek back: push-mode seeking in both directions, on one thread.
    let Some(bytes) = fixture("h264-aac-moov-last.mp4") else {
        return;
    };
    in_child(move |_| {
        let decoders = Decoders::load(&options(Search::Hidden, Search::System));
        let mut colours = String::new();
        for frame in [0, 5] {
            let thumbnail =
                thumbnail(&decoders, &bytes, frame, 64).map_err(|error| describe(&error))?;
            colours.push(colour(thumbnail.width, thumbnail.height, &thumbnail.rgba));
        }
        check(colours == "rw", || format!("colours {colours}"))?;
        Ok(String::new())
    })
    .unwrap();
}

#[test]
fn both_families_orient_a_rotated_video_alike() {
    let Some(bytes) = fixture("rotated.mp4") else {
        return;
    };
    in_child(move |_| {
        let decoders = Decoders::load(&options(Search::System, Search::Hidden));
        let frame = thumbnail(&decoders, &bytes, 0, 64).map_err(|error| describe(&error))?;
        check((frame.width, frame.height) == (48, 64), || {
            format!("FFmpeg {}x{}", frame.width, frame.height)
        })?;
        Ok(String::new())
    })
    .unwrap();
    let rotated = fixture("rotated.mp4").expect("fixture made above");
    in_child(move |_| {
        let decoders = Decoders::load(&options(Search::Hidden, Search::System));
        let frame = thumbnail(&decoders, &rotated, 0, 64).map_err(|error| describe(&error))?;
        check((frame.width, frame.height) == (48, 64), || {
            format!("GStreamer {}x{}", frame.width, frame.height)
        })?;
        Ok(String::new())
    })
    .unwrap();
}

// ---------------------------------------------------------------------------------------
// Tests: precise reports

#[test]
fn a_codec_no_family_decodes_is_reported_with_what_was_tried() {
    let Some(bytes) = unknown_codec() else { return };
    let result = in_child(move |_| {
        let decoders = Decoders::load(&options(Search::System, Search::System));
        let error = thumbnail(&decoders, &bytes, 0, 64)
            .err()
            .ok_or("decoded an unknown codec")?;
        let missing = NoDecoder::find(&error).ok_or_else(|| describe(&error))?;
        let mut expected = Tried::default();
        if decoders.ffmpeg.is_some() {
            expected = expected.union(Tried::DISTRIBUTION_FFMPEG);
        }
        if decoders.gstreamer.is_some() {
            expected = expected.union(Tried::GSTREAMER);
        }
        check(
            missing
                == NoDecoder {
                    codec: Codec::Unknown,
                    tried: expected,
                },
            || format!("{missing:?}"),
        )?;
        let sources = Memory(bytes);
        let error = decoders
            .playback(
                &sources,
                OutputBounds {
                    width: 64,
                    height: 64,
                },
                &mut |_| Ok(()),
            )
            .err()
            .ok_or("playback opened an unknown codec")?;
        check(NoDecoder::find(&error) == Some(missing), || {
            describe(&error)
        })?;
        Ok(String::new())
    });
    result.unwrap();
}

#[test]
fn with_no_family_installed_a_known_codec_is_still_a_missing_decoder() {
    let Some(bytes) = fixture("h264-aac.mp4") else {
        return;
    };
    in_child(move |_| {
        let decoders = Decoders::load(&options(Search::Hidden, Search::Hidden));
        let error = thumbnail(&decoders, &bytes, 0, 64)
            .err()
            .ok_or("decoded without decoders")?;
        // Nothing here could name the codec; the host keeps the bundled helper's name.
        check(
            NoDecoder::find(&error)
                == Some(NoDecoder {
                    codec: Codec::Unknown,
                    tried: Tried::default(),
                }),
            || describe(&error),
        )?;
        Ok(String::new())
    })
    .unwrap();
}

#[test]
fn garbage_is_invalid_data_not_a_missing_decoder() {
    let bytes = b"this is not a video container at all, just text".repeat(64);
    in_child(move |_| {
        let decoders = Decoders::load(&options(Search::System, Search::System));
        if decoders.ffmpeg.is_none() && decoders.gstreamer.is_none() {
            return Ok("no family installed".into());
        }
        let error = thumbnail(&decoders, &bytes, 0, 64)
            .err()
            .ok_or("decoded text")?;
        check(
            error.kind() == io::ErrorKind::InvalidData && NoDecoder::find(&error).is_none(),
            || describe(&error),
        )?;
        Ok(String::new())
    })
    .unwrap();
}

// ---------------------------------------------------------------------------------------
// Tests: the sandbox

#[test]
fn gstreamer_loads_only_listed_plugins_and_never_touches_the_registry() {
    let result = in_child(|_| {
        let home = scratch().join("home");
        std::fs::create_dir_all(&home).map_err(|error| error.to_string())?;
        // SAFETY: this child process runs only this test, and no other thread reads the
        // environment while it does.
        unsafe {
            std::env::set_var("HOME", &home);
            std::env::set_var("XDG_CACHE_HOME", home.join("cache"));
            std::env::set_var("GST_PLUGIN_PATH", "/tmp");
        }
        let loaded = gstreamer::load(&Search::System, Trust::ROOT, true)
            .map_err(|error| error.to_string())?;
        let disabled = std::env::var("GST_REGISTRY_DISABLE").ok();
        check(disabled.as_deref() == Some("yes"), || {
            format!("GST_REGISTRY_DISABLE {disabled:?}")
        })?;
        check(
            std::env::var("GST_PLUGIN_PATH").ok().as_deref() == Some(""),
            || "user plugin path kept".into(),
        )?;
        check(
            std::fs::read_dir(&home)
                .map(|entries| entries.count())
                .unwrap_or(0)
                == 0,
            || "something was written below HOME".into(),
        )?;
        check(!loaded.plugins.is_empty(), || "no plugin loaded".into())?;
        // Installed plugins that are not on the list stay unloaded: no network source (the
        // ASF plugin's RTSP extension has no RTSP source to extend), no VA-API decoder.
        for element in [
            c"souphttpsrc",
            c"rtspsrc",
            c"udpsrc",
            c"vah264dec",
            c"v4l2src",
            c"playbin",
        ] {
            // SAFETY: a factory lookup on the loaded GStreamer.
            check(!gstreamer::has_element(loaded, element), || {
                format!("{element:?} is available")
            })?;
        }
        check(loaded.incomplete.is_empty(), || {
            format!("missing elements {:?}", loaded.incomplete)
        })?;
        Ok(format!(
            "GStreamer {:?} from {}; loaded {:?}; skipped {:?}",
            loaded.version,
            loaded.plugin_folder.display(),
            loaded.plugins,
            loaded.skipped
        ))
    });
    match result {
        Ok(found) => eprintln!("{found}"),
        Err(error) if error.contains("not installed") => eprintln!("skipped: {error}"),
        Err(error) => panic!("{error}"),
    }
}

/// Enter the worker sandbox as the thumbnail helper does (`threads` false) or as the playback
/// helper does, which may start threads (`threads` true).
#[cfg(feature = "playback-worker")]
fn lockdown(report: &mut Report, threads: bool) -> Result<(), String> {
    report.keep_through_lockdown();
    let mut policy = Vec::new();
    midnight_worker_sdk::write_policy(
        &mut policy,
        midnight_worker_sdk::ResourcePolicy {
            memory_bytes: 1024 * 1024 * 1024,
            cpu: midnight_worker_sdk::CpuBudget::Seconds(60),
        },
    )
    .map_err(|error| error.to_string())?;
    let mut input = Cursor::new(policy);
    if threads {
        midnight_worker_sdk::enter_allowing_threads(&mut input, &mut Vec::new())
    } else {
        midnight_worker_sdk::enter(&mut input, &mut Vec::new())
    }
    .map_err(|error| error.to_string())?;
    // Proof that the sandbox is in force: no file opens any more.
    check(std::fs::File::open("/etc/hostname").is_err(), || {
        "a file opened after lockdown".into()
    })
}

#[cfg(feature = "playback-worker")]
#[test]
fn both_families_decode_inside_the_worker_sandbox() {
    let Some(bytes) = fixture("h264-aac.mp4") else {
        return;
    };
    // The thumbnail helper's sandbox admits no thread; the playback helper's admits threads
    // of its own process, which its decoder and scaler use.
    for (name, ffmpeg_search) in [("FFmpeg", true), ("GStreamer", false)] {
        for threads in [false, true] {
            let bytes = bytes.clone();
            let result = in_child(move |report| {
                let decoders = if ffmpeg_search {
                    Decoders::load(&options(Search::System, Search::Hidden))
                } else {
                    Decoders::load(&options(Search::Hidden, Search::System))
                };
                if decoders.ffmpeg.is_none() && decoders.gstreamer.is_none() {
                    return Ok("family not installed".into());
                }
                lockdown(report, threads)?;
                if !threads {
                    let frame =
                        thumbnail(&decoders, &bytes, 3, 64).map_err(|error| describe(&error))?;
                    return check(
                        colour(frame.width, frame.height, &frame.rgba) == 'b',
                        || "sample 3 is not blue".into(),
                    )
                    .map(|()| String::new());
                }
                let seen = play(&decoders, bytes).map_err(|error| describe(&error))?;
                check_four_colour_session(&seen)?;
                Ok(String::new())
            });
            result.unwrap_or_else(|error| panic!("{name}, threads {threads}: {error}"));
        }
    }
}

#[test]
fn every_mapped_object_passes_the_read_rules_after_loading_both_families() {
    in_child(|_| {
        let decoders = Decoders::load(&Options::SYSTEM);
        library::audit(Trust::ROOT).map_err(|error| error.to_string())?;
        let objects = library::loaded_objects();
        Ok(format!(
            "ffmpeg {} gstreamer {}; {} objects mapped",
            decoders.ffmpeg.is_some(),
            decoders.gstreamer.is_some(),
            objects.len()
        ))
    })
    .map(|summary| eprintln!("{summary}"))
    .unwrap();
}

// ---------------------------------------------------------------------------------------
// Tests: version dispatch against private FFmpeg builds of other series

fn private_builds() -> Vec<PathBuf> {
    std::env::var("MIDNIGHT_TEST_FFMPEG_DIRS")
        .map(|dirs| {
            dirs.split(':')
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default()
}

fn test_trust() -> Trust {
    Trust {
        // SAFETY: getuid has no preconditions.
        also_owner: Some(unsafe { libc::getuid() }),
    }
}

#[test]
fn each_private_build_loads_as_its_own_series_and_decodes() {
    let builds = private_builds();
    if builds.is_empty() {
        eprintln!("skipped: MIDNIGHT_TEST_FFMPEG_DIRS names no private FFmpeg build");
        return;
    }
    let Some(bytes) = fixture("h264-aac.mp4") else {
        return;
    };
    for folder in builds {
        let bytes = bytes.clone();
        let folder_text = folder.display().to_string();
        let result = in_child(move |_| {
            let loaded = ffmpeg::load(&Search::Folder(folder.clone()), test_trust())
                .map_err(|error| error.to_string())?;
            let versions = loaded.api.versions;
            let mapped = library::ffmpeg_sonames();
            check(mapped.len() == 5, || format!("mapped {mapped:?}"))?;
            let decoders = Decoders {
                ffmpeg: Some(loaded),
                gstreamer: None,
            };
            // Private builds carry the native H.264 and AAC decoders (see the recipe).
            let frame = thumbnail(&decoders, &bytes, 3, 64).map_err(|error| describe(&error))?;
            check(
                colour(frame.width, frame.height, &frame.rgba) == 'b',
                || "sample 3 is not blue".into(),
            )?;
            let seen = play(&decoders, bytes).map_err(|error| describe(&error))?;
            check_four_colour_session(&seen)?;
            Ok(format!("{versions}"))
        });
        match result {
            Ok(versions) => eprintln!("{folder_text}: {versions}"),
            Err(error) => panic!("{folder_text}: {error}"),
        }
    }
}

#[test]
fn a_codec_missing_from_the_distribution_ffmpeg_falls_through_to_gstreamer() {
    // MIDNIGHT_TEST_FFMPEG_NO_HEVC names a private build without the HEVC and MPEG-4 Part 2
    // decoders, like a distribution FFmpeg built without patent-encumbered codecs.
    let Some(folder) = std::env::var_os("MIDNIGHT_TEST_FFMPEG_NO_HEVC").map(PathBuf::from) else {
        eprintln!("skipped: MIDNIGHT_TEST_FFMPEG_NO_HEVC is not set");
        return;
    };
    let (Some(hevc), Some(mpeg4)) = (fixture("hevc-aac.mkv"), fixture("mpeg4-mp3.avi")) else {
        return;
    };
    let result = in_child(move |_| {
        let decoders = Decoders::load(&Options {
            ffmpeg: Search::Folder(folder),
            gstreamer: Search::System,
            trust: test_trust(),
        });
        check(decoders.ffmpeg.is_some(), || {
            "private build did not load".into()
        })?;
        let gstreamer = decoders.gstreamer.ok_or("GStreamer is not installed")?;
        // gst-libav would map a second FFmpeg: never loaded beside the distribution's.
        check(!gstreamer.plugins.contains(&"libav"), || {
            "gst-libav loaded beside FFmpeg".into()
        })?;
        let mut outcome = String::new();
        // HEVC: GStreamer's libde265 decoder plays it when installed.
        match thumbnail(&decoders, &hevc, 0, 64) {
            Ok(frame) => {
                check(
                    colour(frame.width, frame.height, &frame.rgba) == 'r',
                    || "HEVC not red".into(),
                )?;
                outcome.push_str("hevc decoded by GStreamer; ");
            }
            Err(error) => {
                check(
                    NoDecoder::find(&error)
                        == Some(NoDecoder {
                            codec: Codec::Hevc,
                            tried: Tried::DISTRIBUTION_FFMPEG.union(Tried::GSTREAMER),
                        }),
                    || describe(&error),
                )?;
                outcome.push_str("hevc reported missing; ");
            }
        }
        // MPEG-4 Part 2: no GStreamer decoder without gst-libav, so it is named precisely.
        let error = thumbnail(&decoders, &mpeg4, 0, 64)
            .err()
            .ok_or("MPEG-4 decoded")?;
        check(
            NoDecoder::find(&error)
                == Some(NoDecoder {
                    codec: Codec::Mpeg4Part2,
                    tried: Tried::DISTRIBUTION_FFMPEG.union(Tried::GSTREAMER),
                }),
            || describe(&error),
        )?;
        Ok(outcome)
    });
    match result {
        Ok(outcome) => eprintln!("{outcome}"),
        Err(error) if error.contains("GStreamer is not installed") => eprintln!("skipped: {error}"),
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn a_source_read_failure_is_reported_as_itself() {
    let Some(bytes) = fixture("h264-aac.mp4") else {
        return;
    };
    struct Failing(Cursor<Vec<u8>>, u64);
    impl Read for Failing {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let position = self.0.position();
            if position >= self.1 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "broker denied read",
                ));
            }
            // Never return bytes past the failure point, however much is asked for.
            let allowed = (self.1 - position).min(buffer.len() as u64) as usize;
            self.0.read(&mut buffer[..allowed])
        }
    }
    impl io::Seek for Failing {
        fn seek(&mut self, from: io::SeekFrom) -> io::Result<u64> {
            self.0.seek(from)
        }
    }
    for hide_ffmpeg in [false, true] {
        let bytes = bytes.clone();
        in_child(move |_| {
            let decoders = if hide_ffmpeg {
                Decoders::load(&options(Search::Hidden, Search::System))
            } else {
                Decoders::load(&options(Search::System, Search::Hidden))
            };
            let length = bytes.len() as u64;
            let mut source = Failing(Cursor::new(bytes), length / 2);
            let request = api::Request {
                id: 1,
                source_length: length,
                width: 64,
                height: 64,
                frame: 5,
            };
            let error = decoders
                .thumbnail(&request, &mut source)
                .err()
                .ok_or("decoded past a failed read")?;
            check(error.kind() == io::ErrorKind::PermissionDenied, || {
                describe(&error)
            })?;
            Ok(String::new())
        })
        .unwrap_or_else(|error| panic!("hide FFmpeg {hide_ffmpeg}: {error}"));
    }
}

#[test]
fn gstreamer_constants_and_struct_offsets_match_the_installed_library() {
    let result = in_child(|_| {
        let loaded = gstreamer::load(&Search::System, Trust::ROOT, true)
            .map_err(|error| error.to_string())?;
        gstreamer::check_abi(loaded)
    });
    match result {
        Ok(summary) => eprintln!("{summary}"),
        Err(error) if error.contains("not installed") => eprintln!("skipped: {error}"),
        Err(error) => panic!("{error}"),
    }
}

// ---------------------------------------------------------------------------------------
// Tests: audio across long stretches without it, on authored Matroska (raw video and Opus)

#[path = "../../../tests/fixtures/matroska.rs"]
mod matroska;
#[path = "../../../tests/fixtures/pulls.rs"]
mod pulls;
use pulls::{expect, frame_times, pcm_to_the_end, pcm_within};

/// Each family that plays the authored movies: GStreamer alone, the distribution's FFmpeg and
/// each private FFmpeg build (`MIDNIGHT_TEST_FFMPEG_DIRS`).
fn families() -> Vec<(String, Options)> {
    let mut families = vec![
        (
            "GStreamer".to_owned(),
            options(Search::Hidden, Search::System),
        ),
        (
            "distribution FFmpeg".to_owned(),
            options(Search::System, Search::Hidden),
        ),
    ];
    for folder in private_builds() {
        let name = folder.display().to_string();
        let options = Options {
            ffmpeg: Search::Folder(folder),
            gstreamer: Search::Hidden,
            trust: test_trust(),
        };
        families.push((name, options));
    }
    families
}

/// Play `movie` in each family from `seek_micros`: the first frame's time and the PCM frames
/// to the end must be `expected`.
fn play_after_seek(movie: &matroska::Movie, seek_micros: u64, expected: (i64, u64)) {
    let bytes = matroska::movie(movie);
    for (name, options) in families() {
        let bytes = bytes.clone();
        let result = in_child(move |_| {
            let decoders = Decoders::load(&options);
            if decoders.ffmpeg.is_none() && decoders.gstreamer.is_none() {
                return Ok("skipped: not installed".into());
            }
            let sources = Memory(bytes);
            let mut seen = (None, None, 0);
            let played = decoders.playback(
                &sources,
                OutputBounds {
                    width: 32,
                    height: 32,
                },
                &mut |decoder: &mut dyn PlaybackDecoder| {
                    seen.0 = Some(decoder.audio_track());
                    if seen.0 != Some(AudioTrack::Qualified) {
                        return Ok(());
                    }
                    decoder.seek(seek_micros)?;
                    seen.1 = decoder.next_frame()?.map(|frame| frame.presentation_micros);
                    seen.2 = pcm_to_the_end(decoder)?;
                    Ok(())
                },
            );
            // A build without the raw video or Opus decoder (a private build may have
            // neither) cannot play the movie: that part is skipped.
            match played {
                Err(error) if NoDecoder::find(&error).is_some() => {
                    return Ok(format!("skipped: {}", describe(&error)));
                }
                Err(error) => return Err(describe(&error)),
                Ok(()) if seen.0 != Some(AudioTrack::Qualified) => {
                    return Ok(format!("skipped: audio {:?}", seen.0));
                }
                Ok(()) => {}
            }
            check((seen.1, seen.2) == (Some(expected.0), expected.1), || {
                format!("first frame {:?}, {} PCM frames", seen.1, seen.2)
            })?;
            Ok("played".into())
        });
        match result {
            Ok(outcome) => eprintln!("{name}: {outcome}"),
            Err(error) => panic!("{name}: {error}"),
        }
    }
}

#[test]
fn audio_ending_long_before_the_video_continues_as_silence_to_the_duration() {
    // One second of Opus, then 4,900 packets of video alone: the audio demuxer reads past
    // them all, within one pull, to find the end of its track.
    let movie = matroska::Movie {
        video_frames: 5_000,
        fps: 100,
        key_frame_interval: 100,
        audio_millis: 1_000,
    };
    play_after_seek(&movie, 0, (0, movie.duration_millis() * 48));
    // Past the end of the audio, silence starts at the target.
    play_after_seek(&movie, 30_000_000, (30_000_000, 20 * 48_000));
}

#[test]
fn audio_that_ends_early_ends_where_a_pull_spends_its_read_budget() {
    // As above, with 16 KiB a pull: reading past the 49 seconds of video alone (about 500 KiB)
    // spends a PCM pull's budget, which ends the audio there instead of failing the session;
    // the silent tail still reaches the duration.
    let movie = matroska::Movie {
        video_frames: 5_000,
        fps: 100,
        key_frame_interval: 100,
        audio_millis: 1_000,
    };
    let expected = movie.duration_millis() * 48;
    in_each_family(&matroska::movie(&movie), |decoder| {
        let audio = decoder.audio_track();
        if audio != AudioTrack::Qualified {
            return Ok(format!("skipped: audio {audio:?}"));
        }
        let frames = decode_budget::with_read_limit(16 * 1024, || pcm_to_the_end(decoder))?;
        expect("PCM frames", frames, expected)?;
        Ok("played".into())
    });
}

#[test]
fn a_seek_far_into_a_long_group_of_pictures_keeps_the_audio() {
    // One key frame in 100 seconds: the video restarts at the start and drops 95 seconds of
    // frames; the audio must not restart there with it.
    let movie = matroska::Movie {
        video_frames: 1_000,
        fps: 10,
        key_frame_interval: 100_000,
        audio_millis: 100_000,
    };
    play_after_seek(&movie, 95_000_000, (95_000_000, 5 * 48_000));
}

// ---------------------------------------------------------------------------------------
// Tests: crafted timestamps, on authored Matroska

/// Play `bytes` in each family and run `body` on the session; it reports what it checked, or
/// an error for a failed check. A family that cannot play the movie is skipped.
fn in_each_family(bytes: &[u8], body: impl Fn(&mut dyn PlaybackDecoder) -> io::Result<String>) {
    for (name, options) in families() {
        let result = in_child(|_| {
            let decoders = Decoders::load(&options);
            if decoders.ffmpeg.is_none() && decoders.gstreamer.is_none() {
                return Ok("skipped: not installed".into());
            }
            let sources = Memory(bytes.to_vec());
            let mut outcome = String::new();
            let played = decoders.playback(
                &sources,
                OutputBounds {
                    width: 32,
                    height: 32,
                },
                &mut |decoder: &mut dyn PlaybackDecoder| {
                    outcome = body(decoder)?;
                    Ok(())
                },
            );
            match played {
                Err(error) if NoDecoder::find(&error).is_some() => {
                    Ok(format!("skipped: {}", describe(&error)))
                }
                Err(error) => Err(describe(&error)),
                Ok(()) => Ok(outcome),
            }
        });
        match result {
            Ok(outcome) => eprintln!("{name}: {outcome}"),
            Err(error) => panic!("{name}: {error}"),
        }
    }
}

#[test]
fn video_timestamps_that_run_backwards_keep_the_previous_frame_time() {
    // Frame 5 (500 ms) claims 250 ms and frame 13 (1,300 ms) claims 800 ms; each is shown in
    // its place in the file with the time of the frame before it.
    let movie = matroska::Movie {
        video_frames: 20,
        fps: 10,
        key_frame_interval: 10,
        audio_millis: 0,
    };
    let crafted = matroska::Crafted {
        video_back: vec![(5, 250), (13, 500)],
        ..matroska::Crafted::default()
    };
    in_each_family(&matroska::crafted(&movie, &crafted), |decoder| {
        let expected: Vec<i64> = (0..20)
            .map(|frame| match frame {
                5 => 400_000,
                13 => 1_200_000,
                _ => frame * 100_000,
            })
            .collect();
        expect("times", frame_times(decoder)?, expected)?;
        // After a seek the times start at the target and stay nondecreasing; frame 13 now
        // claims a time before the target, so it is preroll.
        decoder.seek(1_000_000)?;
        let times = frame_times(decoder)?;
        expect("first time after the seek", times.first(), Some(&1_000_000))?;
        expect("sorted after the seek", times.is_sorted(), true)?;
        Ok("played".into())
    });
}

#[test]
fn an_audio_cluster_far_past_the_duration_ends_the_audio_and_the_session() {
    // One second of audio, then one more second in a cluster at 10^12 ms (31 years): the
    // audio ends where the jump starts and the video still plays to its end. FFmpeg reports
    // the stated 2 s duration, and the silent tail reaches it. GStreamer's demuxer extends the
    // duration to the last block it read while the graph opened, here the jumped cluster, so
    // the jump ends the audio without a tail.
    let movie = matroska::Movie {
        video_frames: 20,
        fps: 10,
        key_frame_interval: 10,
        audio_millis: 1_000,
    };
    let crafted = matroska::Crafted {
        audio_cluster_at: Some(1_000_000_000_000),
        ..matroska::Crafted::default()
    };
    in_each_family(&matroska::crafted(&movie, &crafted), |decoder| {
        let audio = decoder.audio_track();
        if audio != AudioTrack::Qualified {
            return Ok(format!("skipped: audio {audio:?}"));
        }
        let duration = decoder.metadata().duration_micros;
        // PCM frames from the start and from a seek into the gap, at 1.5 s.
        let expected = match duration {
            Some(2_000_000) => (2 * 48_000, 24_000),
            Some(1_000_000_000_980_000) => (48_000, 0),
            _ => return Err(io::Error::other(format!("duration {duration:?}"))),
        };
        expect("PCM frames", pcm_within(decoder, 10 * 48_000)?, expected.0)?;
        expect("video frames", frame_times(decoder)?.len(), 20)?;
        decoder.seek(1_500_000)?;
        expect(
            "PCM after the seek",
            pcm_within(decoder, 10 * 48_000)?,
            expected.1,
        )?;
        Ok(format!("played, duration {duration:?}"))
    });
}

#[test]
fn a_seek_to_the_end_shows_the_last_frame_at_the_target_then_ends() {
    // Twenty frames at 10 per second: the last is at 1.9 s, the end at 2 s. A seek to the end
    // finds no frame at or after it; the last frame comes instead, at the target's time.
    let movie = matroska::Movie {
        video_frames: 20,
        fps: 10,
        key_frame_interval: 10,
        audio_millis: 0,
    };
    in_each_family(&matroska::movie(&movie), |decoder| {
        let end = decoder.metadata().duration_micros.unwrap_or(2_000_000);
        decoder.seek(end)?;
        let target = i64::try_from(end).map_err(io::Error::other)?;
        expect(
            "times after a seek to the end",
            frame_times(decoder)?,
            vec![target],
        )?;
        expect("the end stays", decoder.next_frame()?.is_none(), true)?;
        // An ordinary seek read to the end shows no skipped frame again.
        decoder.seek(1_500_000)?;
        expect(
            "times after a seek to 1.5 s",
            frame_times(decoder)?,
            (15..20).map(|frame| frame * 100_000).collect(),
        )?;
        Ok("played".into())
    });
}

#[test]
fn a_seek_to_the_end_of_a_group_of_pictures_longer_than_4096_frames_shows_its_last_frame() {
    // One key frame for 5,000 frames (50 s at 100 per second), each its own grey: the last
    // frame lies 4,999 frames after the key frame. A seek to the end must show that frame,
    // not one from the middle of the group, and then end.
    let movie = matroska::Movie {
        video_frames: 5_000,
        fps: 100,
        key_frame_interval: 100_000,
        audio_millis: 0,
    };
    in_each_family(&matroska::movie(&movie), |decoder| {
        let end = decoder.metadata().duration_micros.unwrap_or(50_000_000);
        decoder.seek(end)?;
        let shown = decoder
            .next_frame()?
            .ok_or_else(|| io::Error::other("no frame after a seek to the end"))?;
        let target = i64::try_from(end).map_err(io::Error::other)?;
        expect(
            "time after a seek to the end",
            shown.presentation_micros,
            target,
        )?;
        expect("the end follows", decoder.next_frame()?.is_none(), true)?;
        // The last frame itself, from a seek to its time.
        decoder.seek(49_990_000)?;
        let last = decoder
            .next_frame()?
            .ok_or_else(|| io::Error::other("no frame at 49.99 s"))?;
        expect(
            "time of the last frame",
            last.presentation_micros,
            49_990_000,
        )?;
        expect(
            "the end shows the last frame",
            shown.rgba == last.rgba,
            true,
        )?;
        Ok("played".into())
    });
}

#[test]
fn a_last_frame_that_runs_back_before_the_seek_target_is_not_shown_at_the_end() {
    // The last frame (1,900 ms) claims 900 ms. After a seek to 1 s, frames 10 to 18 play;
    // the last is preroll, and the end must not show it after them as if the seek had
    // passed the last frame.
    let movie = matroska::Movie {
        video_frames: 20,
        fps: 10,
        key_frame_interval: 10,
        audio_millis: 0,
    };
    let crafted = matroska::Crafted {
        video_back: vec![(19, 1_000)],
        ..matroska::Crafted::default()
    };
    in_each_family(&matroska::crafted(&movie, &crafted), |decoder| {
        decoder.seek(1_000_000)?;
        expect(
            "times after a seek to 1 s",
            frame_times(decoder)?,
            (10..19).map(|frame| frame * 100_000).collect(),
        )?;
        Ok("played".into())
    });
}

// ---------------------------------------------------------------------------------------
// Tests: what the host's viewer relies on (a resize, and a paused redraw)

#[test]
fn a_resize_fits_the_next_frames_and_leaves_the_frames_and_the_audio_in_order() {
    // Before the first pull, between pulls (larger, then smaller) and after the end: each
    // frame fits the bounds of the last resize before it, and the PCM goes on unbroken.
    let movie = matroska::Movie {
        video_frames: 20,
        fps: 10,
        key_frame_interval: 10,
        audio_millis: 2_000,
    };
    let crafted = matroska::Crafted {
        size: Some((160, 90)),
        ..matroska::Crafted::default()
    };
    in_each_family(&matroska::crafted(&movie, &crafted), |decoder| {
        let audio = decoder.audio_track();
        if audio != AudioTrack::Qualified {
            return Ok(format!("skipped: audio {audio:?}"));
        }
        pulls::resize_through(decoder, (160, 90), 100_000, 20)
    });
}

#[test]
fn a_seek_to_a_shown_frames_own_time_shows_that_frame_again() {
    // A paused redraw seeks to the shown frame's own time and must show that frame, not the
    // next one. At 30000/1001 frames a second, frame times are not whole microseconds.
    match fixture("h264-ntsc.mp4") {
        Some(bytes) => in_each_family(&bytes, |decoder| {
            pulls::redraw_each(decoder, &[0, 1, 7, 13, 28])
        }),
        None => eprintln!("skipped: no H.264 encoder"),
    }
    // Whole milliseconds, in each frame's own grey.
    let movie = matroska::Movie {
        video_frames: 20,
        fps: 10,
        key_frame_interval: 10,
        audio_millis: 0,
    };
    in_each_family(&matroska::movie(&movie), |decoder| {
        pulls::redraw_each(decoder, &[0, 4, 10, 19])
    });
}
