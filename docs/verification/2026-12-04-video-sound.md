# Video sound that broke up during playback, 4 December 2026

The owner reported choppy sound while a video played. On Windows the audio device ran
out of sound because the sound waited behind video decoding. A playing session now
refills its sound before it asks for pictures, and asks for one picture per pull, so
sound plays without gaps and pictures arrive as soon as they are decoded
([frame pacing and delivery](../developer/viewer-presentation.md#frame-pacing-and-delivery)).

## Cause

The sandboxed helper answers one pull at a time and sends a pull's PCM only after its
video frames. `VideoSession::next_request` asked for as many frames as the queue had room
for (up to four) together with at most 100 ms of PCM, while the host held at most 250 ms.
After a slow pull the host had about 100 ms left, the next pull again asked for three or
four frames, and whenever decoding them took more than 100 ms the device ran dry. The
buffer never got ahead again. The device's own 50 ms buffer was rarely the cause: the
worker refilled it every 12–15 ms, and almost every empty device came after a pump that
had no PCM to give.

## Change

- `video_session.rs`: after the first picture since opening or a seek, which is asked
  for alone, a playing session asks for frames only with at least 500 ms of sound
  buffered in the host and on the device (`SOUND_AHEAD`), and for PCM alone below that.
  The helper's audio decoder answers a PCM-only pull in a few milliseconds.
- `video_session.rs`: a pull asks for one frame (the queue still holds four). The helper
  answers a pull only after all its frames, so on a busy machine the first frames of a
  four-frame pull arrived after their time and were skipped.
- `playback.rs`: the host's PCM queue (`MAX_HOST_FRAMES`) holds one second instead of
  250 ms. The level still applies when a block goes to the device, so a volume change is
  heard as soon as before.

No message of the helper's protocol and no audio output changed.

## Method

- Machine, toolchain and clips as in the
  [playback speed record](2026-12-04-video-playback-speed.md#method): Windows 11, Core
  i7-13800H with 20 logical processors, release builds, three synthetic 30 s H.264 + AAC
  MP4 clips. Other sessions shared the machine.
- The `video_playback` probe (the viewer pipeline without a window, 1920 × 1080 canvas)
  played each clip for 2 s of warm-up and 10 s measured, with the Media Foundation
  helper decoding through DXVA ("GPU") or in software.
- A temporary trace, not committed, counted in the Windows output each time the device
  was found empty while playing, whether the previous pump had PCM to write, the gaps
  between pumps, and in the session each pull's round trip and the sound buffered. The
  traced builds wrote silence, so nothing was heard.
- "Busy": 20 spinning processes, one per logical processor, at normal priority.
- "Before" is `465733c3`; "sound first" is the first commit of this change, which still
  asked for up to four frames a pull; "after" is this change. The busy comparison ran the
  three builds interleaved, in two rounds.

## Results

Empty device is the number of pumps that found the device without sound while playing;
in every "before" case nearly all of them came after a pump with no PCM to write. Media
is how far the clock advanced in the 10 s measured.

### Quiet machine

| Clip | Decoding | Before: frames a second, media, empty device | After |
| --- | --- | --- | --- |
| 1080p30 | GPU | 30.0, 9.98 s, 0 (1 in an earlier run) | 30.0, 10.00 s, 0 |
| 1080p60 | GPU | 60.0, 9.99 s, 0 | 60.0, 9.99 s, 0 |
| 2160p30 | GPU | 21.0, 8.80 s, 158 | 30.0, 9.99 s, 0 |
| 1080p30 | software | 30.0, 9.98 s, 0 | 30.0, 9.98 s, 0 |
| 1080p60 | software | 60.0, 9.99 s, 0 | 60.0, 9.99 s, 0 |
| 2160p30 | software | 29.8, 10.00 s, 4 | 30.0, 9.99 s, 0 |

Before, every clip also started with about 100 ms of sound buffered when Play was
pressed, and the first pull of four frames could empty the device within 0.1–0.2 s.

### Every processor busy

Two rounds, three builds interleaved; frames a second, then empty device.

| Clip | Decoding | Before | Sound first | After |
| --- | --- | --- | --- | --- |
| 1080p30 | software | 30.0, 7; 24.0, 67 | 15.2, 1; 30.0, 0 | 30.0, 1; 30.0, 1 |
| 1080p60 | software | 12.9, 163; 9.9, 70 | 11.4, 4; 11.7, 1 | 64.3, 0; 50.7, 1 |
| 1080p60 | GPU | 10.2, 192; 10.6, 27 | 12.2, 1; 10.4, 1 | 60.0, 0; 26.5, 7 |

- Before, the media clock advanced 8.8–10.0 s in 10 s: the sound stopped and restarted,
  and the picture waited for it. After, it advanced 9.95–10.0 s in every run.
- After, no empty device came after a pump without PCM. The few left (at most 7 in a
  run) came after pumps that had written sound: the worker, at normal priority, woke up
  to 38 ms late on the saturated machine.
- The probe counted 643 published frames in one 10 s run of the 60 fps clip (64.3 a
  second); why it counted more than the clip's rate was not found.
- In a first matrix, 2160p30 on the busy machine played its sound in time with the
  sound-first build while showing 2–3 frames a second (before: 5.5–10.3 frames a second,
  but the clock advanced only 2.8–4.6 s in 10 s). The one-frame pull was not run at
  2160p under load.

## Tests

| Command | Result |
| --- | --- |
| `cargo test -p midnight-media-host --lib` | 66 passed |
| `cargo test -p midnight-media-output` | 5 passed, 1 ignored (the native device test) |
| `cargo test -p midnight-viewer-engine --lib video` | 14 passed |
| `cargo clippy -p midnight-media-host -p midnight-media-output -p midnight-viewer-engine --all-targets -- -D warnings`; `cargo fmt --all -- --check` | clean |

`a_playing_session_refills_its_sound_before_it_asks_for_frames` plays a session with a
qualified track: the first request asks for one frame and a PCM block; after Play,
requests ask for PCM alone until 500 ms are buffered, then for one frame with the PCM
there is room for. It was not run against the former code, which asked for four frames
at the first request after Play.

## Limits

- Only Windows ran. The Linux output and helpers take the same requests; their sound
  was not measured.
- Nobody listened: the trace counted an empty device, which is a gap in the sound, and
  the traced builds wrote silence.
- The 50 ms Windows device buffer is unchanged; on a saturated machine the worker's late
  wake-ups still emptied it a few times a run.
- Under load the frame rates vary much from run to run (26–60 frames a second for GPU
  1080p60 after the change).
