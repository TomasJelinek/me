//! Media Foundation decoding for the Windows platform helpers. Media Foundation reads only a
//! byte stream over the host-brokered capture (no URL, path or network source) and runs in the
//! same AppContainer and job as the bundled helpers. Thumbnails decode in software (no Direct3D
//! device, no DXVA, no hardware transforms). Playback decodes pictures above 1080p30, and HEVC,
//! VP9 and AV1 at any size, on the GPU through DXVA when the machine has a Direct3D 11 device
//! for it (`gpu`), else in software; the media is probed before any device is made (`probe`).
//! Before any
//! content is read, the helper accepts only Microsoft-signed images, so a codec pack's decoder
//! cannot load into it; Microsoft's own Store codec extensions (HEVC, AV1, VP9, MPEG-2) are
//! Microsoft-signed and still load.
mod audio;
mod convert;
mod gpu;
mod probe;
mod remote;
mod stream;
mod video;

use crate::{
    media::{
        AudioTrack, Block, Codec, Frame, Metadata, NoDecoder, OutputBounds, Tried, output_length,
    },
    playback_worker::{PlaybackDecoder, Session, Sources},
};
use midnight_thumbnail_sdk::{ReadSeek, api};
use remote::{Reads, Remote, Replies};
use std::{io, sync::mpsc};
use windows::{
    Win32::{
        Media::MediaFoundation::{
            IMFAttributes, IMFSourceReader, MF_SOURCE_READER_D3D_MANAGER,
            MF_SOURCE_READER_DISABLE_DXVA, MF_VERSION, MFCreateAttributes,
            MFCreateSourceReaderFromByteStream, MFRegisterPlatformWithMMCSS, MFSTARTUP_LITE,
            MFShutdown, MFStartup, MFUnregisterPlatformFromMMCSS,
        },
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
            SystemServices::PROCESS_MITIGATION_BINARY_SIGNATURE_POLICY,
            Threading::{ProcessSignaturePolicy, SetProcessMitigationPolicy},
        },
    },
    core::{HRESULT, w},
};

/// `PROCESS_MITIGATION_BINARY_SIGNATURE_POLICY.MicrosoftSignedOnly`: from now on only images
/// signed by Microsoft load. Windows components and Microsoft's Store codec extensions qualify;
/// a third party's decoder or byte-stream handler registered system-wide does not. (A process
/// that is not a Store app cannot switch on `StoreSignedOnly` at run time, and Windows refuses
/// both flags together.)
const MICROSOFT_SIGNED_ONLY: u32 = 1;

/// The thumbnail helper: one MTH1 request per process.
pub fn thumbnail_main() -> io::Result<()> {
    restrict_images()?;
    midnight_thumbnail_sdk::serve(thumbnail)
}

/// The playback helper: one MMV2 session per process.
#[cfg(feature = "playback-worker")]
pub fn playback_main() -> io::Result<()> {
    restrict_images()?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    midnight_worker_sdk::enter(&mut input, &mut output)?;
    crate::playback_worker::serve(input, output, open)
}

/// From here on the process loads only Microsoft-signed images. The helper's own executable
/// and its runtime are already loaded; every decoder, source and converter that Media
/// Foundation loads later must pass the check.
pub fn restrict_images() -> io::Result<()> {
    let mut policy = PROCESS_MITIGATION_BINARY_SIGNATURE_POLICY::default();
    policy.Anonymous.Flags = MICROSOFT_SIGNED_ONLY;
    // SAFETY: a fully initialized policy structure of the size passed.
    unsafe {
        SetProcessMitigationPolicy(
            ProcessSignaturePolicy,
            (&raw const policy).cast(),
            size_of_val(&policy),
        )
    }
    .map_err(|error| {
        io::Error::other(format!(
            "Cannot restrict the video helper to signed images ({:#010x})",
            error.code().0
        ))
    })
}

/// One thumbnail at 10% to 85% of the duration, like the bundled profile.
pub fn thumbnail(request: &api::Request, source: &mut dyn ReadSeek) -> io::Result<api::Frame> {
    api::rgba_length(request.width, request.height)?;
    if request.frame >= api::MAX_ANIMATION_FRAMES || request.source_length > i64::MAX as u64 {
        return Err(io::Error::other("Invalid video request"));
    }
    let mut remote = Remote::spawn(request.source_length, decode)?;
    let answer = remote.call(
        source,
        Command::Thumbnail {
            output: OutputBounds {
                width: request.width,
                height: request.height,
            },
            frame: request.frame,
        },
    );
    // Release the readers while their reads can still be served.
    let _ = remote.call(source, Command::Close);
    let Answer::Thumbnail(frame) = answer? else {
        return Err(unexpected());
    };
    Ok(api::Frame {
        id: request.id,
        frame: request.frame,
        width: frame.width,
        height: frame.height,
        rgba: frame.rgba,
    })
}

/// Open one playback session over `sources`.
pub fn open(sources: &dyn Sources, output: OutputBounds, session: Session<'_>) -> io::Result<()> {
    output_length(output.width, output.height)?;
    if sources.length() > i64::MAX as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Video source length exceeds the seek range",
        ));
    }
    let mut cursor = sources.cursor();
    let mut remote = Remote::spawn(sources.length(), decode)?;
    let opened = remote.call(&mut *cursor, Command::Open { output });
    let (metadata, audio) = match opened {
        Ok(Answer::Opened { metadata, audio }) => (metadata, audio),
        Ok(_) => return Err(unexpected()),
        Err(error) => {
            let _ = remote.call(&mut *cursor, Command::Close);
            return Err(error);
        }
    };
    let mut playback = Playback {
        remote,
        cursor,
        metadata,
        audio,
        spare: Vec::new(),
    };
    let result = session(&mut playback);
    let _ = playback.remote.call(&mut *playback.cursor, Command::Close);
    result
}

#[derive(Debug)]
pub(super) enum Command {
    Open {
        output: OutputBounds,
    },
    /// The next frame, converted into the spare allocation (empty when there is none).
    Next(Vec<u8>),
    Seek(u64),
    Pcm(u16),
    /// Convert later frames within these bounds.
    Resize(OutputBounds),
    Thumbnail {
        output: OutputBounds,
        frame: u8,
    },
    Close,
}

#[derive(Debug)]
pub(super) enum Answer {
    Opened {
        metadata: Metadata,
        audio: AudioTrack,
    },
    Frame(Option<Frame>),
    Seeked,
    Pcm(Option<Block>),
    Resized,
    Thumbnail(Frame),
    Closed,
}

/// The pipe thread's view of a session that decodes on the Media Foundation thread.
struct Playback<'a> {
    remote: Remote,
    cursor: Box<dyn ReadSeek + 'a>,
    metadata: Metadata,
    audio: AudioTrack,
    /// A sent frame's pixels, for the next frame to reuse.
    spare: Vec<u8>,
}

impl Playback<'_> {
    fn call(&mut self, command: Command) -> io::Result<Answer> {
        self.remote.call(&mut *self.cursor, command)
    }
}

impl PlaybackDecoder for Playback<'_> {
    fn metadata(&self) -> Metadata {
        self.metadata
    }

    fn audio_track(&self) -> AudioTrack {
        self.audio
    }

    fn next_frame(&mut self) -> io::Result<Option<Frame>> {
        let spare = std::mem::take(&mut self.spare);
        match self.call(Command::Next(spare))? {
            Answer::Frame(frame) => Ok(frame),
            _ => Err(unexpected()),
        }
    }

    fn seek(&mut self, position_micros: u64) -> io::Result<()> {
        match self.call(Command::Seek(position_micros))? {
            Answer::Seeked => Ok(()),
            _ => Err(unexpected()),
        }
    }

    fn pcm(&mut self, credit: u16) -> io::Result<Option<Block>> {
        if self.audio != AudioTrack::Qualified {
            return Ok(None);
        }
        match self.call(Command::Pcm(credit))? {
            Answer::Pcm(block) => Ok(block),
            _ => Err(unexpected()),
        }
    }

    fn recycle(&mut self, rgba: Vec<u8>) {
        self.spare = rgba;
    }

    fn resize(&mut self, bounds: OutputBounds) -> io::Result<()> {
        output_length(bounds.width, bounds.height)?;
        match self.call(Command::Resize(bounds))? {
            Answer::Resized => Ok(()),
            _ => Err(unexpected()),
        }
    }
}

/// The Media Foundation thread: COM and Media Foundation live and end here.
fn decode(reads: Reads, commands: mpsc::Receiver<Command>, replies: Replies) {
    let platform = Platform::start();
    let scheduled = platform.as_ref().ok().and_then(|_| Scheduled::register());
    let mut session: Option<(video::VideoReader, Option<audio::AudioReader>)> = None;
    while let Ok(command) = commands.recv() {
        let answer = match (&platform, command) {
            (_, Command::Close) => {
                session = None;
                Ok(Answer::Closed)
            }
            (Err(error), _) => Err(io::Error::new(error.kind(), error.to_string())),
            (Ok(_), Command::Open { output }) => {
                open_session(&reads, output, &mut || gpu::Gpu::open().ok()).map(|opened| {
                    let answer = Answer::Opened {
                        metadata: opened.0.metadata(),
                        audio: opened
                            .1
                            .as_ref()
                            .map_or(AudioTrack::Absent, audio::AudioReader::track),
                    };
                    session = Some((
                        opened.0,
                        opened
                            .1
                            .filter(|audio| audio.track() == AudioTrack::Qualified),
                    ));
                    answer
                })
            }
            (Ok(_), Command::Thumbnail { output, frame }) => {
                video::VideoReader::open(&reads, output, video::Purpose::Thumbnail)
                    .and_then(|mut reader| reader.thumbnail(frame))
                    .map(Answer::Thumbnail)
            }
            (Ok(_), command) => match (&mut session, command) {
                (Some((video, _)), Command::Next(spare)) => video.next(spare).map(Answer::Frame),
                (Some((video, audio)), Command::Seek(position)) => video
                    .seek(position)
                    .and_then(|()| audio.as_mut().map_or(Ok(()), |audio| audio.seek(position)))
                    .map(|()| Answer::Seeked),
                (Some((_, Some(audio))), Command::Pcm(credit)) => {
                    audio.pcm(credit).map(Answer::Pcm)
                }
                (Some((_, None)), Command::Pcm(_)) => Ok(Answer::Pcm(None)),
                (Some((video, _)), Command::Resize(bounds)) => {
                    video.resize(bounds).map(|()| Answer::Resized)
                }
                _ => Err(unexpected()),
            },
        };
        if !replies.send(answer) {
            break;
        }
    }
    // Readers shut their sources down before Media Foundation stops.
    drop(session);
    drop(scheduled);
    drop(platform);
}

/// Media Foundation's work queues registered with the Multimedia Class Scheduler Service as
/// playback. The source readers hand every sample between those queues' threads: a pull of
/// half a second of sound passes some twenty compressed audio frames across them, and with
/// every processor busy each hand-off waited for a time slice, so the sound took 600 ms to
/// decode and broke up, while it took 2 ms on an idle computer. Registered, the queues run
/// above programs at normal priority; the decoders' own threads stay at normal priority.
/// Without the service (or where the sandbox refuses it), playback runs unregistered.
struct Scheduled;

impl Scheduled {
    fn register() -> Option<Self> {
        let mut task = 0;
        // SAFETY: Media Foundation is started on this thread; `task` outlives the call.
        unsafe { MFRegisterPlatformWithMMCSS(w!("Playback"), &mut task, 0) }
            .ok()
            .map(|()| Self)
    }
}

impl Drop for Scheduled {
    fn drop(&mut self) {
        // SAFETY: balances the successful registration, before Media Foundation stops.
        let _ = unsafe { MFUnregisterPlatformFromMMCSS() };
    }
}

/// The readers of one playback session. The media is probed first, in software; `device` makes
/// the Direct3D device, and is called only for media that decodes on the GPU
/// (`probe::decodes_on_gpu`) and that a decoder is registered for: a missing decoder is reported
/// without a device.
fn open_session(
    reads: &Reads,
    output: OutputBounds,
    device: &mut dyn FnMut() -> Option<gpu::Gpu>,
) -> io::Result<(video::VideoReader, Option<audio::AudioReader>)> {
    output_length(output.width, output.height)?;
    let probe = probe::Probe::open(reads)?;
    let gpu = if probe.decodes_on_gpu() {
        if !video::decodable(&probe.subtype)? {
            return Err(NoDecoder {
                codec: probe.codec(),
                tried: Tried::MEDIA_FOUNDATION,
            }
            .into());
        }
        device()
    } else {
        None
    };
    // The reader keeps its own reference to the device.
    let video = video::VideoReader::open_probed(reads, probe, output, gpu.as_ref())?;
    // Audio decodes through its own reader, so PCM demand stays independent of the video.
    let audio = audio::AudioReader::open(reads, video.metadata().duration_micros)?;
    Ok((video, audio))
}

/// COM (multithreaded) and Media Foundation without its network components.
struct Platform;

impl Platform {
    fn start() -> io::Result<Self> {
        // SAFETY: once per decoder thread, paired with the uninitialization in Drop.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(failure)?;
        // SAFETY: COM is initialized on this thread.
        if let Err(error) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) } {
            // SAFETY: balances the successful initialization above.
            unsafe { CoUninitialize() };
            return Err(failure(error));
        }
        Ok(Self)
    }
}

impl Drop for Platform {
    fn drop(&mut self) {
        // SAFETY: balances start on the same thread after every reader was released.
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

/// A source reader over its own byte stream. With `gpu`, Media Foundation's decoder may decode
/// through DXVA on that device; without it, DXVA is disabled and decoding is software only.
/// Hardware transforms (vendor decoders) are never enabled.
fn source_reader(reads: &Reads, gpu: Option<&gpu::Gpu>) -> io::Result<IMFSourceReader> {
    let stream = stream::Stream::create(reads.clone());
    let attributes = reader_attributes(gpu)?;
    // SAFETY: live stream and attributes; the reader keeps its own references.
    unsafe { MFCreateSourceReaderFromByteStream(&stream, &attributes) }.map_err(open_failure)
}

/// With `gpu`, the device manager DXVA decodes through; without it, DXVA disabled.
fn reader_attributes(gpu: Option<&gpu::Gpu>) -> io::Result<IMFAttributes> {
    let mut attributes: Option<IMFAttributes> = None;
    // SAFETY: valid output pointer; the attributes are used only on this thread.
    unsafe { MFCreateAttributes(&mut attributes, 1) }.map_err(failure)?;
    let attributes = attributes.ok_or_else(unexpected)?;
    // SAFETY: a live attribute store, static keys and a live manager the store references.
    match gpu {
        Some(gpu) => unsafe { attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, gpu.manager()) },
        None => unsafe { attributes.SetUINT32(&MF_SOURCE_READER_DISABLE_DXVA, 1) },
    }
    .map_err(failure)?;
    Ok(attributes)
}

/// A reader that cannot be made: a missing decoder when Media Foundation recognized no
/// container in the bytes.
fn open_failure(error: windows::core::Error) -> io::Error {
    if unrecognized(error.code()) {
        NoDecoder {
            codec: Codec::Unknown,
            tried: Tried::MEDIA_FOUNDATION,
        }
        .into()
    } else {
        failure(error)
    }
}

/// Media Foundation recognized no container in the bytes.
fn unrecognized(code: HRESULT) -> bool {
    use windows::Win32::Media::MediaFoundation::{
        MF_E_END_OF_STREAM, MF_E_INVALID_FORMAT, MF_E_UNSUPPORTED_BYTESTREAM_TYPE,
        MF_E_UNSUPPORTED_FORMAT,
    };
    // Too few bytes to recognize anything ends the stream before a container is found.
    [
        MF_E_UNSUPPORTED_BYTESTREAM_TYPE,
        MF_E_INVALID_FORMAT,
        MF_E_UNSUPPORTED_FORMAT,
        MF_E_END_OF_STREAM,
    ]
    .contains(&code)
}

/// A Media Foundation error, by its HRESULT. Helpers never send text; this reaches tests and
/// the helper's own diagnostics only.
fn failure(error: windows::core::Error) -> io::Error {
    io::Error::other(format!(
        "Media Foundation failed ({:#010x})",
        error.code().0
    ))
}

fn unexpected() -> io::Error {
    io::Error::other("Unexpected Media Foundation decoder answer")
}
