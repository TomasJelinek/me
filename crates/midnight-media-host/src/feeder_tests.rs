use super::*;
use std::{
    sync::{
        Condvar,
        atomic::{AtomicBool, Ordering},
    },
    thread::ThreadId,
    time::Instant,
};

/// A device that holds what it is given until a test plays it, shared with the test.
#[derive(Default)]
struct Device {
    starts: usize,
    resets: usize,
    submitted: u64,
    written: Arc<Condvar>,
    played: u64,
    samples: Vec<i16>,
    pause_discards: bool,
    lost: bool,
    /// The thread that opened, used and dropped the device.
    threads: Vec<ThreadId>,
    dropped: bool,
}

impl Device {
    fn clock(&self) -> DeviceClock {
        DeviceClock {
            played_frames: self.played,
            queued_frames: (self.submitted - self.played) as usize,
        }
    }
}

struct Sink(Arc<Mutex<Device>>);

impl Sink {
    fn device(&self) -> MutexGuard<'_, Device> {
        let mut device = self.0.lock().unwrap();
        device.threads.push(thread::current().id());
        device
    }

    fn check(device: &Device) -> io::Result<()> {
        if device.lost {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "audio device removed",
            ));
        }
        Ok(())
    }
}

impl AudioSink for Sink {
    fn start(&mut self) -> io::Result<()> {
        let mut device = self.device();
        Self::check(&device)?;
        device.starts += 1;
        Ok(())
    }

    fn pause(&mut self) -> io::Result<AudioPause> {
        let mut device = self.device();
        Self::check(&device)?;
        let clock = device.clock();
        if device.pause_discards {
            device.submitted = device.played;
            Ok(AudioPause::Discarded(clock))
        } else {
            Ok(AudioPause::Retained(clock))
        }
    }

    fn reset(&mut self) -> io::Result<()> {
        let mut device = self.device();
        Self::check(&device)?;
        device.resets += 1;
        device.submitted = 0;
        device.played = 0;
        Ok(())
    }

    fn write(&mut self, interleaved: &[i16]) -> io::Result<usize> {
        let mut device = self.device();
        Self::check(&device)?;
        let frames = (interleaved.len() / PCM_CHANNELS)
            .min(MAX_OUTPUT_FRAMES - device.clock().queued_frames);
        device.submitted += frames as u64;
        device
            .samples
            .extend_from_slice(&interleaved[..frames * PCM_CHANNELS]);
        device.written.notify_all();
        Ok(frames)
    }

    fn sample_clock(&mut self) -> io::Result<DeviceClock> {
        let device = self.device();
        Self::check(&device)?;
        Ok(device.clock())
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        self.device().dropped = true;
    }
}

fn fed() -> (Box<dyn AudioSink>, Arc<Mutex<Device>>) {
    let device = Arc::new(Mutex::new(Device::default()));
    let opened = Arc::clone(&device);
    let sink = feed(move || {
        opened.lock().unwrap().threads.push(thread::current().id());
        Ok(Box::new(Sink(opened)) as Box<dyn AudioSink>)
    })
    .unwrap();
    (sink, device)
}

fn pcm(frames: usize, sample: i16) -> Vec<i16> {
    vec![sample; frames * PCM_CHANNELS]
}

/// Wait for the write that satisfies the test, even when it beats the waiter.
fn until(device: &Mutex<Device>, done: impl Fn(&Device) -> bool) {
    let device = device.lock().unwrap();
    let written = Arc::clone(&device.written);
    let (device, _) = written
        .wait_timeout_while(device, Duration::from_secs(10), |device| !done(device))
        .unwrap();
    assert!(done(&device), "the feeding thread did not get there");
}

#[test]
fn a_second_is_queued_and_moves_to_the_device_as_it_has_room() {
    let (mut sink, device) = fed();
    assert_eq!(
        sink.write(&pcm(FEED_FRAMES + 100, 7)).unwrap(),
        FEED_FRAMES,
        "the queue takes a second and pushes back on the rest"
    );
    // Nothing moves before a start.
    thread::sleep(FEED_PERIOD * 4);
    assert_eq!(device.lock().unwrap().submitted, 0);
    assert_eq!(
        sink.sample_clock().unwrap(),
        DeviceClock {
            played_frames: 0,
            queued_frames: FEED_FRAMES,
        }
    );
    sink.start().unwrap();
    until(&device, |device| {
        device.submitted == MAX_OUTPUT_FRAMES as u64
    });
    // The device plays some; the feeding thread tops it up from the queue.
    device.lock().unwrap().played = 4_800;
    until(&device, |device| {
        device.submitted == (MAX_OUTPUT_FRAMES + 4_800) as u64
    });
    let clock = sink.sample_clock().unwrap();
    assert_eq!(clock.played_frames, 4_800);
    assert_eq!(clock.queued_frames, FEED_FRAMES - 4_800);
    assert!(
        device
            .lock()
            .unwrap()
            .samples
            .iter()
            .all(|&sample| sample == 7)
    );
    // The device records a write just before the feeder drains its queue. Wait
    // for the feeder to finish that pass before measuring free space.
    assert!(matches!(sink.pause().unwrap(), AudioPause::Retained(_)));
    sink.start().unwrap();
    assert_eq!(
        sink.write(&pcm(20_000, 7)).unwrap(),
        MAX_OUTPUT_FRAMES + 4_800,
        "room in the queue for what moved to the device"
    );
}

#[test]
fn a_refill_preserves_channel_order_across_the_queue_wrap() {
    let mut queue = VecDeque::from([[0, 0], [1, -1], [2, -2], [3, -3]]);
    queue.pop_front();
    queue.push_back([4, -4]);
    assert!(!queue.as_slices().1.is_empty(), "fixture must wrap");
    let shared = Mutex::new(Shared {
        queue,
        ..Shared::default()
    });
    let device = Arc::new(Mutex::new(Device::default()));
    refill(
        &mut Sink(device.clone()),
        &shared,
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(device.lock().unwrap().samples, [1, -1, 2, -2, 3, -3, 4, -4]);
    assert!(lock(&shared).queue.is_empty());
}

#[test]
fn the_device_is_opened_used_and_dropped_only_on_the_feeding_thread() {
    let (mut sink, device) = fed();
    sink.write(&pcm(100, 1)).unwrap();
    sink.start().unwrap();
    until(&device, |device| device.submitted == 100);
    sink.pause().unwrap();
    sink.reset().unwrap();
    drop(sink);
    let device = device.lock().unwrap();
    assert!(device.dropped, "dropping the sink retires the device");
    let feeder = device.threads[0];
    assert_ne!(feeder, thread::current().id());
    assert!(device.threads.iter().all(|&thread| thread == feeder));
}

#[test]
fn a_pause_keeps_the_queue_unless_the_device_discarded_its_sound() {
    let (mut sink, device) = fed();
    sink.start().unwrap();
    sink.write(&pcm(MAX_OUTPUT_FRAMES + 2_000, 1)).unwrap();
    until(&device, |device| {
        device.submitted == MAX_OUTPUT_FRAMES as u64
    });
    device.lock().unwrap().played = 1_000;
    // The feeding thread may top the device up before the pause.
    let AudioPause::Retained(clock) = sink.pause().unwrap() else {
        panic!("the device kept its sound");
    };
    assert_eq!(
        clock,
        DeviceClock {
            played_frames: 1_000,
            queued_frames: MAX_OUTPUT_FRAMES + 1_000,
        },
        "the device and the queue together hold everything not played"
    );
    // Paused, nothing more moves; the queue resumes with the device.
    let submitted = device.lock().unwrap().submitted;
    device.lock().unwrap().played = submitted;
    thread::sleep(FEED_PERIOD * 4);
    assert_eq!(device.lock().unwrap().submitted, submitted);
    sink.start().unwrap();
    until(&device, |device| {
        device.submitted == (MAX_OUTPUT_FRAMES + 2_000) as u64
    });

    device.lock().unwrap().pause_discards = true;
    sink.write(&pcm(MAX_OUTPUT_FRAMES, 1)).unwrap();
    until(&device, |device| {
        device.clock().queued_frames == MAX_OUTPUT_FRAMES
    });
    let played = device.lock().unwrap().played;
    let AudioPause::Discarded(clock) = sink.pause().unwrap() else {
        panic!("the device dropped its sound");
    };
    assert_eq!(clock.played_frames, played);
    assert_eq!(
        sink.sample_clock().unwrap(),
        DeviceClock {
            played_frames: played,
            queued_frames: 0,
        },
        "the queue behind a device that dropped its sound goes too"
    );
}

#[test]
fn a_reset_empties_the_queue_and_restarts_the_clock() {
    let (mut sink, device) = fed();
    sink.write(&pcm(1_000, 1)).unwrap();
    sink.start().unwrap();
    until(&device, |device| device.submitted == 1_000);
    device.lock().unwrap().played = 400;
    sink.write(&pcm(500, 1)).unwrap();
    sink.reset().unwrap();
    assert_eq!(sink.sample_clock().unwrap(), DeviceClock::default());
    assert_eq!(device.lock().unwrap().resets, 1);
    // A reset stops the device: a start resumes feeding from the new sound only.
    sink.write(&pcm(300, 2)).unwrap();
    thread::sleep(FEED_PERIOD * 4);
    assert_eq!(device.lock().unwrap().submitted, 0);
    sink.start().unwrap();
    until(&device, |device| device.submitted == 300);
    assert!(device.lock().unwrap().samples.ends_with(&pcm(300, 2)));
}

#[test]
fn the_feeding_thread_applies_an_adopted_level_as_sound_enters_the_device() {
    let (mut sink, device) = fed();
    let volume = Arc::new(AudioVolume::default());
    assert!(sink.adopt_volume(&volume));
    volume.set(50, false).unwrap();
    sink.write(&pcm(100, 8_000)).unwrap();
    sink.start().unwrap();
    until(&device, |device| device.submitted == 100);
    // 50 % is the cubic curve's eighth: 1,000.
    assert!(
        device
            .lock()
            .unwrap()
            .samples
            .iter()
            .all(|&sample| sample == 1_000)
    );
    volume.set(50, true).unwrap();
    sink.write(&pcm(100, 8_000)).unwrap();
    until(&device, |device| device.submitted == 200);
    assert!(
        device.lock().unwrap().samples[200..]
            .iter()
            .all(|&sample| sample == 0)
    );
}

#[test]
fn a_lost_device_fails_the_sink_with_its_kind_until_a_reset_succeeds() {
    let (mut sink, device) = fed();
    sink.start().unwrap();
    sink.write(&pcm(100, 1)).unwrap();
    device.lock().unwrap().lost = true;
    let deadline = Instant::now() + Duration::from_secs(10);
    let error = loop {
        match sink.sample_clock() {
            Err(error) => break error,
            Ok(_) => {
                assert!(Instant::now() < deadline, "the loss was not reported");
                thread::sleep(FEED_PERIOD);
            }
        }
    };
    assert_eq!(error.kind(), io::ErrorKind::NotConnected);
    assert_eq!(
        sink.write(&pcm(1, 1)).unwrap_err().kind(),
        io::ErrorKind::NotConnected
    );
    assert_eq!(
        sink.reset().unwrap_err().kind(),
        io::ErrorKind::NotConnected
    );
    device.lock().unwrap().lost = false;
    assert_eq!(
        sink.start().unwrap_err().kind(),
        io::ErrorKind::NotConnected
    );
    sink.reset().unwrap();
    assert_eq!(sink.sample_clock().unwrap(), DeviceClock::default());
}

#[test]
fn an_output_that_does_not_open_reports_why_and_leaves_no_thread() {
    let finished = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&finished);
    let error = feed(move || {
        struct Mark(Arc<AtomicBool>);
        impl Drop for Mark {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }
        let _mark = Mark(flag);
        Err(io::Error::new(io::ErrorKind::NotFound, "no audio output"))
    })
    .err()
    .unwrap();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    assert!(finished.load(Ordering::Acquire));
}

#[test]
fn playback_writes_unscaled_sound_to_a_sink_that_adopted_the_level() {
    let (sink, device) = fed();
    let volume = Arc::new(AudioVolume::default());
    volume.set(50, false).unwrap();
    let mut player =
        crate::Playback::with_audio_volume(Duration::ZERO, sink, Arc::clone(&volume)).unwrap();
    let epoch = player.snapshot().epoch;
    player.play(Instant::now()).unwrap();
    player
        .enqueue_pcm(epoch, 0, pcm(100, 8_000).into_boxed_slice())
        .unwrap();
    let live = AtomicBool::new(false);
    player.pump(Instant::now(), &live).unwrap();
    until(&device, |device| device.submitted == 100);
    // Scaled once, by the feeding thread.
    assert!(
        device
            .lock()
            .unwrap()
            .samples
            .iter()
            .all(|&sample| sample == 1_000)
    );
}

#[test]
fn the_device_stays_full_for_a_second_while_playback_writes_nothing() {
    let (mut sink, device) = fed();
    sink.write(&pcm(FEED_FRAMES, 3)).unwrap();
    sink.start().unwrap();
    until(&device, |device| {
        device.submitted == MAX_OUTPUT_FRAMES as u64
    });
    // The device plays a second in steps of 100 ms while the playback side, a late worker,
    // calls nothing: after each step the feeding thread has filled it up again.
    let step = 4_800;
    for played in (1..)
        .map(|steps| steps * step)
        .take_while(|&played| played + MAX_OUTPUT_FRAMES <= FEED_FRAMES)
    {
        device.lock().unwrap().played = played as u64;
        until(&device, |device| {
            device.clock().queued_frames == MAX_OUTPUT_FRAMES
        });
    }
}
