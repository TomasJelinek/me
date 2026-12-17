//! The playback reader's choices that only Media Foundation can show: its software fallback,
//! its decoder threads and decoding on the GPU under the helpers' image policy. Clips come from
//! Media Foundation's own encoders at test time.
use super::{
    super::{
        Answer, Command, Platform,
        gpu::Gpu,
        remote::{Reads, Remote},
    },
    DecodeBudget, OutputBounds, Purpose, VIDEO, VideoReader, set_worker_threads,
};
use std::{
    io,
    sync::{Arc, Mutex},
};
use windows::{
    Win32::{
        Foundation::{E_NOTIMPL, S_FALSE, S_OK},
        Media::MediaFoundation::{
            CODECAPI_AVDecNumWorkerThreads, ICodecAPI, ICodecAPI_Impl, IMFDXGIBuffer,
            IMFSourceReaderEx, MFVideoFormat_H264, MFVideoFormat_NV12,
        },
        System::{Com::IStream, Variant::VARIANT},
    },
    core::{Error, GUID, HRESULT, Interface, Ref, Result, implement},
};

#[path = "../../../tests/fixtures/mf_writer.rs"]
mod writer;

const BOUNDS: OutputBounds = OutputBounds {
    width: 640,
    height: 360,
};

fn clip() -> Vec<u8> {
    writer::Movie {
        audio: false,
        ..writer::Movie::new(BOUNDS.width, BOUNDS.height)
    }
    .write()
    .unwrap()
}

/// `work` on a Media Foundation thread that reads `bytes` through the pipe thread, as the
/// helper's decoder does. Its result comes back to the test thread, which asserts on it.
fn on_decoder_thread<T: Send + 'static>(
    bytes: Vec<u8>,
    work: impl FnOnce(&Reads) -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let result = Arc::new(Mutex::new(None));
    let shared = result.clone();
    let mut remote = Remote::spawn(bytes.len() as u64, move |reads, commands, replies| {
        let platform = Platform::start();
        let mut work = Some(work);
        while let Ok(command) = commands.recv() {
            let answer = match (&platform, command) {
                (_, Command::Close) => Ok(Answer::Closed),
                (Ok(_), Command::Next(_)) => {
                    let work = work.take().ok_or_else(|| io::Error::other("ran already"));
                    *shared.lock().unwrap() = Some(work.and_then(|work| work(&reads)));
                    Ok(Answer::Closed)
                }
                (Err(error), _) => Err(io::Error::new(error.kind(), error.to_string())),
                _ => Err(io::Error::other("unexpected test command")),
            };
            if !replies.send(answer) {
                break;
            }
        }
        drop(platform);
    })?;
    let mut source = io::Cursor::new(bytes);
    remote.call(&mut source, Command::Next(Vec::new()))?;
    let _ = remote.call(&mut source, Command::Close);
    let result = result.lock().unwrap().take();
    result.unwrap_or_else(|| Err(io::Error::other("the work did not run")))
}

/// What `open_session` did with `bytes`: the devices it made (and whether one opened), whether
/// the reader decodes on the device, whether its first sample is a GPU surface, and that
/// frame's time.
fn open_counting_devices(bytes: Vec<u8>) -> io::Result<(u32, bool, bool, bool, i64)> {
    on_decoder_thread(bytes, |reads| {
        let (mut devices, mut opened) = (0, false);
        let (mut video, _) = super::super::open_session(reads, BOUNDS, &mut || {
            devices += 1;
            let gpu = Gpu::open().ok();
            opened = gpu.is_some();
            gpu
        })?;
        let on_device = video.fallback.is_some();
        let Some((sample, time)) = video.read(&mut DecodeBudget::video())? else {
            return Err(io::Error::other("no sample"));
        };
        // SAFETY: a live sample; the buffer is a counted reference.
        let on_gpu = unsafe { sample.GetBufferByIndex(0) }
            .is_ok_and(|buffer| buffer.cast::<IMFDXGIBuffer>().is_ok());
        let frame = video.frame(&sample, time, Vec::new())?;
        Ok((
            devices,
            opened,
            on_device,
            on_gpu,
            frame.presentation_micros,
        ))
    })
}

#[test]
fn a_small_h264_clip_plays_in_software_without_a_device() {
    // 640x360 at 10 frames a second.
    let opened = open_counting_devices(clip()).unwrap();
    assert_eq!(opened, (0, false, false, false, 0));
}

#[test]
fn a_large_h264_clip_still_decodes_on_the_gpu_where_one_opens() {
    let bytes = writer::Movie {
        frames: 6,
        rate: 60,
        audio: false,
        ..writer::Movie::new(1920, 1080)
    }
    .write()
    .unwrap();
    let (devices, opened, on_device, on_gpu, time) = open_counting_devices(bytes).unwrap();
    println!("devices {devices}, opened {opened}, on device {on_device}, GPU sample {on_gpu}");
    assert_eq!((devices, time), (1, 0));
    if !opened {
        println!("SKIPPED: no GPU device");
        return;
    }
    assert!(on_device && on_gpu, "1080p60 H.264 decodes on the device");
}

#[test]
fn only_a_layout_or_a_registered_decoder_is_decodable() {
    let (nv12, h264, unknown) = on_decoder_thread(clip(), |_| {
        Ok((
            super::decodable(&MFVideoFormat_NV12)?,
            super::decodable(&MFVideoFormat_H264)?,
            super::decodable(&GUID::from_u128(0x5a5a_5a5a_0000_0010_8000_00aa_0038_9b71))?,
        ))
    })
    .unwrap();
    assert_eq!((nv12, h264, unknown), (true, true, false));
}

/// Media Foundation's software decoder decodes every frame from the key frame before a seek
/// target within one pull; a step budget of 4096 failed such a seek.
#[test]
fn a_seek_into_a_group_of_pictures_longer_than_4096_frames_reaches_its_target() {
    let bytes = writer::Movie {
        frames: 5_000,
        rate: 100,
        audio: false,
        key_frame_interval: Some(10_000),
        ..writer::Movie::new(128, 72)
    }
    .write()
    .unwrap();
    // 49.9 s: frame 4,990.
    const TARGET: u64 = 49_900_000;
    let (preroll, shown, next) = on_decoder_thread(bytes, |reads| {
        let mut reader = VideoReader::open(reads, BOUNDS, Purpose::Playback(None))?;
        // The frames Media Foundation decodes before the target: the group of pictures.
        super::seek(&reader.reader, TARGET as i64 * 10)?;
        let mut budget = DecodeBudget::video();
        let mut preroll = 0;
        while let Some((_, time)) = reader.read(&mut budget)? {
            if time >= TARGET as i64 * 10 {
                break;
            }
            preroll += 1;
        }
        reader.seek(TARGET)?;
        let shown = reader
            .next(Vec::new())?
            .map(|frame| frame.presentation_micros);
        let next = reader
            .next(Vec::new())?
            .map(|frame| frame.presentation_micros);
        Ok((preroll, shown, next))
    })
    .unwrap();
    assert!(preroll > 4096, "only {preroll} frames precede the target");
    assert_eq!((shown, next), (Some(49_900_000), Some(49_910_000)));
}

#[test]
fn a_reader_that_fails_before_its_first_frame_decodes_again_in_software_at_its_target() {
    let (recovered, kept, later, failed) = on_decoder_thread(clip(), |reads| {
        // A software reader stands in for one on the device whose decoder cannot be made:
        // its first read fails as DXVA's does.
        let mut reader = VideoReader::open(reads, BOUNDS, Purpose::Playback(None))?;
        reader.fallback = Some(reads.clone());
        reader.failing_reads = 1;
        // The clip runs at 10 frames a second; frame 10 is due at 1 s.
        reader.seek(1_000_000)?;
        let recovered = reader
            .next(Vec::new())?
            .map(|frame| frame.presentation_micros);
        let kept = reader.fallback.is_some();
        // A reader that has shown a frame reports a failure instead of reopening.
        let mut reader = VideoReader::open(reads, BOUNDS, Purpose::Playback(None))?;
        reader.fallback = Some(reads.clone());
        let later = reader
            .next(Vec::new())?
            .map(|frame| frame.presentation_micros);
        reader.failing_reads = 1;
        let failed = reader.next(Vec::new()).is_err() && reader.fallback.is_none();
        Ok((recovered, kept, later, failed))
    })
    .unwrap();
    assert_eq!(recovered, Some(1_000_000));
    assert!(!kept, "the fallback is spent");
    assert_eq!(later, Some(0));
    assert!(failed, "a failure after the first frame is not retried");
}

/// The decoder's worker-thread setting, when it has one.
fn decoder_threads(reader: &VideoReader) -> Option<i32> {
    // SAFETY: the live reader on its owning thread; the transform and the codec interface are
    // counted references released at the end of the block.
    unsafe {
        let mut transform = None;
        reader
            .reader
            .cast::<IMFSourceReaderEx>()
            .ok()?
            .GetTransformForStream(VIDEO, 0, None, &mut transform)
            .ok()?;
        let codec = transform?.cast::<ICodecAPI>().ok()?;
        i32::try_from(&codec.GetValue(&CODECAPI_AVDecNumWorkerThreads).ok()?).ok()
    }
}

#[test]
fn only_playback_limits_the_decoders_threads() {
    let (thumbnail, playback) = on_decoder_thread(clip(), |reads| {
        let thumbnail = VideoReader::open(reads, BOUNDS, Purpose::Thumbnail)?;
        let playback = VideoReader::open(reads, BOUNDS, Purpose::Playback(None))?;
        Ok((decoder_threads(&thumbnail), decoder_threads(&playback)))
    })
    .unwrap();
    let parallelism = std::thread::available_parallelism().map_or(1, usize::from);
    let limited = super::worker_threads(BOUNDS.width, BOUNDS.height, (10, 1), parallelism);
    println!("decoder threads: thumbnail {thumbnail:?}, playback {playback:?}");
    // Media Foundation's H.264 decoder has the setting; a thumbnail keeps its own choice.
    assert_eq!(playback, Some(limited));
    assert_ne!(thumbnail, Some(limited));
}

/// A decoder's settings: `IsSupported` answers `supported` for every setting, and `SetValue`
/// records the worker threads it was given.
#[implement(ICodecAPI)]
struct Settings {
    supported: HRESULT,
    threads: Arc<Mutex<Option<i32>>>,
}

impl ICodecAPI_Impl for Settings_Impl {
    fn IsSupported(&self, _api: *const GUID) -> Result<()> {
        if self.supported == S_OK {
            Ok(())
        } else {
            Err(Error::from_hresult(self.supported))
        }
    }

    fn IsModifiable(&self, _api: *const GUID) -> HRESULT {
        E_NOTIMPL
    }

    fn GetParameterRange(
        &self,
        _api: *const GUID,
        _minimum: *mut VARIANT,
        _maximum: *mut VARIANT,
        _step: *mut VARIANT,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetParameterValues(
        &self,
        _api: *const GUID,
        _values: *mut *mut VARIANT,
        _count: *mut u32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetDefaultValue(&self, _api: *const GUID) -> Result<VARIANT> {
        Err(E_NOTIMPL.into())
    }

    fn GetValue(&self, _api: *const GUID) -> Result<VARIANT> {
        Err(E_NOTIMPL.into())
    }

    fn SetValue(&self, api: *const GUID, value: *const VARIANT) -> Result<()> {
        // SAFETY: the caller passes a valid GUID and variant for the call.
        let (api, value) = unsafe { (*api, &*value) };
        assert_eq!(api, CODECAPI_AVDecNumWorkerThreads);
        *self.threads.lock().unwrap() = Some(i32::try_from(value)?);
        Ok(())
    }

    fn RegisterForEvent(&self, _api: *const GUID, _data: isize) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn UnregisterForEvent(&self, _api: *const GUID) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetAllDefaults(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetValueWithNotify(
        &self,
        _api: *const GUID,
        _value: *const VARIANT,
        _changed: *mut *mut GUID,
        _count: *mut u32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetAllDefaultsWithNotify(&self, _changed: *mut *mut GUID, _count: *mut u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetAllSettings(&self, _stream: Ref<IStream>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetAllSettings(&self, _stream: Ref<IStream>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetAllSettingsWithNotify(
        &self,
        _stream: Ref<IStream>,
        _changed: *mut *mut GUID,
        _count: *mut u32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

#[test]
fn a_decoder_that_answers_s_false_keeps_its_threads() {
    for (supported, expected) in [(S_OK, Some(3)), (S_FALSE, None), (E_NOTIMPL, None)] {
        let threads = Arc::new(Mutex::new(None));
        let codec: ICodecAPI = Settings {
            supported,
            threads: threads.clone(),
        }
        .into();
        set_worker_threads(&codec, 3);
        assert_eq!(*threads.lock().unwrap(), expected, "{supported:?}");
    }
}

/// This test's name for `--exact`: its module path without the crate's name.
fn signed_only_test() -> String {
    let (_, module) = module_path!().split_once("::").unwrap();
    format!("{module}::playback_decodes_on_the_gpu_with_only_signed_images")
}

const SIGNED_ONLY_CHILD: &str = "MIDNIGHT_MF_GPU_SIGNED_ONLY_CHILD";

/// Whether a playback reader's first sample is a GPU surface, and its first frame's time.
fn first_sample_on_gpu(bytes: Vec<u8>) -> io::Result<Option<(bool, Option<i64>)>> {
    on_decoder_thread(bytes, |reads| {
        let Ok(gpu) = Gpu::open() else {
            return Ok(None);
        };
        let mut reader = VideoReader::open(reads, BOUNDS, Purpose::Playback(Some(&gpu)))?;
        let Some((sample, time)) = reader.read(&mut DecodeBudget::video())? else {
            return Err(io::Error::other("no sample"));
        };
        // SAFETY: a live sample; the buffer is a counted reference.
        let on_gpu = unsafe { sample.GetBufferByIndex(0) }
            .is_ok_and(|buffer| buffer.cast::<IMFDXGIBuffer>().is_ok());
        let frame = reader.frame(&sample, time, Vec::new())?;
        Ok(Some((on_gpu, Some(frame.presentation_micros))))
    })
}

/// The helpers admit only Microsoft-signed images; the display driver DXVA loads must pass,
/// or playback that decodes on the GPU here unrestricted would quietly fall back to software.
/// Skipped where no device opens or the device does not decode the clip.
#[test]
fn playback_decodes_on_the_gpu_with_only_signed_images() {
    if std::env::var_os(SIGNED_ONLY_CHILD).is_none() {
        // The policy cannot be undone, so it runs in a child copy of this test.
        match first_sample_on_gpu(clip()).unwrap() {
            None => {
                println!("SKIPPED: no GPU device");
                return;
            }
            Some((false, _)) => {
                println!("SKIPPED: the GPU does not decode the clip");
                return;
            }
            Some((true, _)) => {}
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &signed_only_test(),
                "--nocapture",
                "--test-threads=1",
            ])
            .env(SIGNED_ONLY_CHILD, "1")
            .output()
            .unwrap();
        print!("{}", String::from_utf8_lossy(&output.stdout));
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        assert!(output.status.success(), "{:?}", output.status);
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    }
    // The clip is written before the policy, as the helpers' captures come from outside.
    let bytes = clip();
    super::super::restrict_images().unwrap();
    let decoded = first_sample_on_gpu(bytes).unwrap();
    println!("with the policy: {decoded:?}");
    assert_eq!(decoded, Some((true, Some(0))));
}
