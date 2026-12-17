//! A native audio output refilled by a thread of its own.
//!
//! The viewer's worker paces a video, publishes its frames and handles the window's input;
//! it pumped sound into the device as one of these jobs, and on a slow or busy computer a
//! late wake-up of that worker (behind the playback helper's decoding threads, or a frame
//! being published) let the device's 200 ms run dry, and the sound broke up. [`feed`] opens
//! the output on its own feeding thread. While playing, it moves sound from a queue of
//! [`FEED_FRAMES`] (one second) to the device every [`FEED_PERIOD`]. Playback writes into
//! that queue and reads the clock through the returned [`AudioSink`], so the worker can be
//! up to a second late before the device runs dry. The opener can raise the feeding
//! thread's priority before it opens the device: it then runs ahead of the decoding threads.
//!
//! The feeding thread applies the playback level ([`AudioSink::adopt_volume`]) as sound
//! enters the device, so a change is still heard within the device's own buffer
//! ([`MAX_OUTPUT_FRAMES`]), not after the second queued ahead of it.
use crate::{
    AudioPause, AudioSink, AudioVolume, DeviceClock, FEED_FRAMES, MAX_OUTPUT_FRAMES,
    MAX_PCM_BLOCK_FRAMES, PCM_CHANNELS,
    volume::{UNITY_GAIN, scale_pcm},
};
use std::{
    collections::VecDeque,
    io,
    sync::{
        Arc, Mutex, MutexGuard,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

/// How often the feeding thread refills the device: 5 ms, well within its 200 ms.
pub const FEED_PERIOD: Duration = Duration::from_millis(5);

/// Open an output with `open` on a new feeding thread, which owns it from then on and
/// retires it when the returned sink is dropped.
pub fn feed(
    open: impl FnOnce() -> io::Result<Box<dyn AudioSink>> + Send + 'static,
) -> io::Result<Box<dyn AudioSink>> {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let (commands, incoming) = mpsc::channel();
    let (reply, replies) = mpsc::channel();
    let feeder = Arc::clone(&shared);
    let thread = thread::Builder::new()
        .name("midnight-audio-feed".into())
        .spawn(move || {
            let sink = match open() {
                Ok(sink) => sink,
                Err(error) => {
                    let _ = reply.send(Err(error));
                    return;
                }
            };
            if reply.send(Ok(None)).is_ok() {
                run(sink, &feeder, &incoming, &reply);
            }
        })?;
    let fed = Fed {
        shared,
        commands: Some(commands),
        replies,
        thread: Some(thread),
    };
    fed.answer().map(|_| Box::new(fed) as Box<dyn AudioSink>)
}

/// What the feeding thread and the sink share. The thread only takes sound from the front
/// of `queue` and the sink only adds to its back, so neither waits on the other's device
/// calls: the lock is held only to copy.
#[derive(Default)]
struct Shared {
    queue: VecDeque<[i16; PCM_CHANNELS]>,
    /// The device's clock as the feeding thread last read it, with what it wrote since.
    output: DeviceClock,
    volume: Option<Arc<AudioVolume>>,
    /// A device call failed on the feeding thread; the sink reports it until a reset.
    failure: Option<(io::ErrorKind, String)>,
}

impl Shared {
    fn failed(&self) -> io::Result<()> {
        match &self.failure {
            Some((kind, message)) => Err(io::Error::new(*kind, message.clone())),
            None => Ok(()),
        }
    }

    /// The device's clock with the queue ahead of it: all sound written and not yet played.
    fn clock(&self, output: DeviceClock) -> DeviceClock {
        DeviceClock {
            played_frames: output.played_frames,
            queued_frames: output.queued_frames + self.queue.len(),
        }
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    // Neither side panics while holding the lock; a poisoned one still holds whole frames.
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

enum Command {
    Start,
    Pause,
    Reset,
}

type Reply = io::Result<Option<AudioPause>>;

fn run(
    mut sink: Box<dyn AudioSink>,
    shared: &Mutex<Shared>,
    incoming: &Receiver<Command>,
    reply: &Sender<Reply>,
) {
    let samples = MAX_OUTPUT_FRAMES.min(MAX_PCM_BLOCK_FRAMES) * PCM_CHANNELS;
    let mut block = Vec::with_capacity(samples);
    let mut scaled = Vec::with_capacity(samples);
    let mut running = false;
    loop {
        // Only a successful Start can resume feeding. A paused or reset stream and
        // a failed device wait for a command or disconnection without a timer.
        let next = if running {
            incoming.recv_timeout(FEED_PERIOD)
        } else {
            incoming.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match next {
            Ok(command) => {
                let start = matches!(command, Command::Start);
                let result = execute(&mut *sink, shared, command);
                running = start && result.is_ok();
                if reply.send(result).is_err() {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            // The sink was dropped: retire the device on this thread, below.
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if running && let Err(error) = refill(&mut *sink, shared, &mut block, &mut scaled) {
            running = false;
            lock(shared).failure = Some((error.kind(), error.to_string()));
        }
    }
}

fn execute(sink: &mut dyn AudioSink, shared: &Mutex<Shared>, command: Command) -> Reply {
    match command {
        Command::Start => {
            lock(shared).failed()?;
            sink.start()?;
            Ok(None)
        }
        Command::Pause => {
            let pause = sink.pause()?;
            let mut shared = lock(shared);
            Ok(Some(match pause {
                AudioPause::Retained(output) => {
                    shared.output = output;
                    AudioPause::Retained(shared.clock(output))
                }
                // The device dropped its sound, so the queue behind it goes too: playback
                // seeks to the position the device reached.
                AudioPause::Discarded(output) => {
                    let clock = shared.clock(output);
                    shared.queue.clear();
                    shared.output = DeviceClock {
                        played_frames: output.played_frames,
                        queued_frames: 0,
                    };
                    AudioPause::Discarded(clock)
                }
            }))
        }
        Command::Reset => {
            sink.reset()?;
            let mut shared = lock(shared);
            shared.queue.clear();
            shared.output = DeviceClock::default();
            shared.failure = None;
            Ok(None)
        }
    }
}

/// Read the device's clock and move what it has room for from the front of the queue,
/// scaled to the current level.
fn refill(
    sink: &mut dyn AudioSink,
    shared: &Mutex<Shared>,
    block: &mut Vec<i16>,
    scaled: &mut Vec<i16>,
) -> io::Result<()> {
    let output = sink.sample_clock()?;
    let gain = {
        let mut shared = lock(shared);
        shared.output = output;
        let frames = shared
            .queue
            .len()
            .min(MAX_PCM_BLOCK_FRAMES)
            .min(MAX_OUTPUT_FRAMES.saturating_sub(output.queued_frames));
        if frames == 0 {
            return Ok(());
        }
        let (head, tail) = shared.queue.as_slices();
        let first = head.len().min(frames);
        block.clear();
        block.extend_from_slice(head[..first].as_flattened());
        block.extend_from_slice(tail[..frames - first].as_flattened());
        shared
            .volume
            .as_ref()
            .map_or(UNITY_GAIN, |volume| volume.gain())
    };
    let accepted = if gain == UNITY_GAIN {
        sink.write(block)?
    } else {
        scale_pcm(block, gain, scaled);
        sink.write(scaled)?
    };
    if accepted > block.len() / PCM_CHANNELS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "audio device accepted more frames than supplied",
        ));
    }
    let mut shared = lock(shared);
    drop(shared.queue.drain(..accepted));
    shared.output.queued_frames += accepted;
    Ok(())
}

/// The playback side of a fed output.
struct Fed {
    shared: Arc<Mutex<Shared>>,
    commands: Option<Sender<Command>>,
    replies: Receiver<Reply>,
    thread: Option<JoinHandle<()>>,
}

impl Fed {
    fn answer(&self) -> Reply {
        self.replies.recv().unwrap_or_else(|_| {
            Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "the audio output's feeding thread stopped",
            ))
        })
    }

    fn command(&self, command: Command) -> Reply {
        let sent = self
            .commands
            .as_ref()
            .is_some_and(|commands| commands.send(command).is_ok());
        if !sent {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "the audio output's feeding thread stopped",
            ));
        }
        self.answer()
    }
}

impl AudioSink for Fed {
    fn start(&mut self) -> io::Result<()> {
        self.command(Command::Start).map(drop)
    }

    fn pause(&mut self) -> io::Result<AudioPause> {
        self.command(Command::Pause)?
            .ok_or_else(|| io::Error::other("the audio output's feeding thread did not pause"))
    }

    fn reset(&mut self) -> io::Result<()> {
        self.command(Command::Reset).map(drop)
    }

    fn write(&mut self, interleaved: &[i16]) -> io::Result<usize> {
        if !interleaved.len().is_multiple_of(PCM_CHANNELS) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "incomplete stereo PCM frame",
            ));
        }
        let mut shared = lock(&self.shared);
        shared.failed()?;
        let frames = (interleaved.len() / PCM_CHANNELS).min(FEED_FRAMES - shared.queue.len());
        shared.queue.extend(
            interleaved[..frames * PCM_CHANNELS]
                .as_chunks::<PCM_CHANNELS>()
                .0
                .iter()
                .copied(),
        );
        Ok(frames)
    }

    fn sample_clock(&mut self) -> io::Result<DeviceClock> {
        let shared = lock(&self.shared);
        shared.failed()?;
        Ok(shared.clock(shared.output))
    }

    fn adopt_volume(&mut self, volume: &Arc<AudioVolume>) -> bool {
        lock(&self.shared).volume = Some(Arc::clone(volume));
        true
    }
}

impl Drop for Fed {
    fn drop(&mut self) {
        // Closing the channel also wakes a paused feeder. It drops the device on
        // its own thread, as its owner must.
        self.commands.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
#[path = "feeder_tests.rs"]
mod tests;
