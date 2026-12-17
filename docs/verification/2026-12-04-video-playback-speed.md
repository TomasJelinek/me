# Video playback speed — 4 December 2026

The goal: a video plays in the viewer as smoothly as in VLC, at its own rate, at 1080p and
above, with processor time and memory comparable to VLC's. This record measures the Windows
playback path in release builds, stage by stage and end to end, against VLC 3.0.23 on the
same clips, and what six changes saved with software decoding. Then, by the owner's
decision, the playback helper decodes on the GPU through DXVA when the machine can, on the
adapter Windows picks; [GPU decoding](#gpu-decoding) gives what that changed in the
sandbox and what it saves. Thumbnails still decode in software.

## Results in brief

Release build, the viewer pipeline without a window, 1920 × 1080 canvas. Gaps run from
the 5th percentile to the largest gap between published frames; CPU is the processor time
of the probe and its helper per frame.

| Clip | Before | After | VLC, software decoding |
| --- | --- | --- | --- |
| 1080p30 | 30 fps; gaps 12–57 ms; 25.5–27.0 ms CPU per frame | 30 fps; gaps 31–37 ms; 13.8–14.4 ms | 3.4–4.2 ms |
| 1080p60 | 48–54 fps; gaps 11–42 ms; 23.8–25.7 ms | 60 fps; gaps 15–20 ms; 14.4 ms | 3.4–3.6 ms |
| 2160p30 | 30 fps; gaps 18–53 ms; 68.8 ms | 30 fps; gaps 31–37 ms; 38.0–39.8 ms | 8.1–8.4 ms |

- Every clip now plays at its own rate with even gaps between frames. Before, 1080p60
  fell behind (48–54 frames a second), and 30 fps clips kept their rate with gaps from 12
  to 57 ms.
- Processor time per frame fell by 44–49%. It is still 3.4–4.7 times VLC's software
  playback (6.1–8.5 times before), and VLC's figure includes its window, which the probe
  has not. The Media Foundation decoder alone costs 1.4 to 3.5 times VLC's whole software
  playback; the rest is mostly the helper's conversion to RGBA and the pipe.
- Decoding on the GPU (the Intel adapter here) cut that by another 40–54%: 7.1–8.7 ms per
  1080p frame and 18.6 ms per 2160p frame, with the same even gaps. That is 1.4–2.6 times
  VLC's software playback; VLC with its own hardware decoding cost 1.1–5.5 ms. The
  helper's private memory grows by about 100 MB at 1080p and 170 MB at 2160p, and it now
  maps the display driver ([GPU decoding](#gpu-decoding)).
- Private memory of the probe and its helper: 115–129 MB at 1080p (223–236 MB before)
  and 306–311 MB at 2160p (721–736 MB before); VLC's was 252–258 and 695–699 MB. The
  probe holds no window's copy of the picture.
- One of the after runs at 1080p60 stalled ([round 2](#1920--1080-canvas)); four more
  runs of the same build and case held 60 frames a second with gaps of 14–21 ms. Its
  cause was not found; it looked like the runs on a saturated machine.
- On a machine whose every processor was busy with other work, both builds fell far
  behind at 1080p60 (8 frames a second before; after, 9–11 in five of six runs and 51 in
  one) while VLC reported no late picture. The helper is the side that starves: raising
  its priority class gave 14 and 37 frames a second, and raising both processes 35 and
  46 ([on a saturated machine](#on-a-saturated-machine)). Priorities stay as they are, by
  the owner's decision; GPU decoding did not run on a saturated machine.

## Method

- Machine: Windows 11, Intel Core i7-13800H (6 performance and 8 efficient cores, 20
  logical processors), 32 GB; toolchain 1.99.1; the `release` profile.
- Load: other sessions shared the machine. Each batch of runs started once the machine's
  total load had stayed under 30% for three 10 s samples, and every section gives the load
  sampled around its runs. Earlier runs under 80–100% load (other sessions' builds and a
  Linux virtual machine) are not used.
- Clips: three synthetic 30 s H.264 (High profile) + AAC MP4 files that a scratch tool
  wrote with Media Foundation's encoder from value noise with grain: 1080p30 at
  13.6 Mbit/s, 1080p60 at 20.8 Mbit/s and 2160p30 at 38.1 Mbit/s. They are not kept in
  the tree and hold no user data.
- "Before" is `895c3c03`; "after" is this change. The helpers and probes of both were
  built the same way and installed in turn into the same build tree.
- End to end, the new example `crates/midnight-viewer-engine/examples/video_playback.rs`:
  - It is the production viewer pipeline without a window. It opens the clip through the
    viewer service, which starts the playback helper in its AppContainer, and presses
    Play.
  - After 2 s of warm-up it counts the frames the worker publishes over 8 s and the gaps
    between them, and how far the media position advanced.
  - A script sampled the CPU time of the probe and its helper over the middle 5 s and
    their private memory. CPU per frame is that share of a core over the clip's frame
    rate.
  - The window's own per-frame copy and texture upload are not part of it.
- VLC 3.0.23 (64-bit) played each clip on a desktop of its own that was never shown, with
  its dummy interface and its settings and caches in the build tree. A script sampled its
  CPU time over 8 s after 3 s and counted late or dropped pictures in its log. Modes:
  - software decoding (`--avcodec-hw=none`), shown in its Direct3D 11 output;
  - software decoding with no output (`--vout=dummy`): demuxing, decoding and audio;
  - its hardware decoding (`--avcodec-hw=any`), for reference only.
- Stage probes, ignored tests in
  `plugins/midnight-thumbnail-video/src/system/media_foundation/video_probe_tests.rs`:
  - `measure_conversion`: the converter alone on a synthetic limited-range BT.709 NV12
    frame, thread CPU time per frame, the output memory reused as in playback.
  - `measure_media_foundation_stages`: 300 frames of a clip through the helper's own
    reader, as fast as the decoder goes. Decoding is the process time around the reads
    minus the conversions (Media Foundation decodes on its own threads), and conversion
    the thread time around each. `MIDNIGHT_VIDEO_PROBE_THREADS` sets the decoder's
    worker threads.
- Converter before and after: a temporary test, not kept, ran the previous converter
  (`895c3c03`) and the new one interleaved, 40 times each, on one pseudo-random
  limited-range BT.709 NV12 frame with the transfer, and kept each one's fastest wall
  time.
- The end-to-end matrix ran each clip before, after and in VLC in turn, in two rounds:
  round 1 from 11:38 (load 21–26% between clips), round 2 from 11:43 (14–50%).

## End to end

CPU is a share of one core, split between the helper and the probe; gaps are the 5th,
median, 95th percentile and largest gap between published frames.

### 1920 × 1080 canvas

| Clip | Build | Round | CPU (helper + probe) | Per frame | Frames a second | Gaps (ms) | Private MB |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1080p30 | before | 1 | 80.9% (64.6 + 16.4) | 27.0 ms | 29.95 | 12.3 / 33.5 / 55.0 / 57.0 | 236 |
| | | 2 | 76.6% (61.4 + 15.2) | 25.5 ms | 30.01 | 12.0 / 33.8 / 54.6 / 56.9 | 225 |
| | after | 1 | 41.3% (34.6 + 6.6) | 13.8 ms | 29.99 | 31.4 / 33.4 / 35.3 / 36.2 | 115 |
| | | 2 | 43.1% (37.2 + 5.9) | 14.4 ms | 30.01 | 31.2 / 33.3 / 35.5 / 36.5 | 120 |
| 1080p60 | before | 1 | 154.3% (124.8 + 29.4) | 25.7 ms | 48.27 | 11.1 / 21.8 / 34.0 / 41.7 | 223 |
| | | 2 | 142.7% (111.2 + 31.5) | 23.8 ms | 54.20 | 10.9 / 14.3 / 38.6 / 42.4 | 227 |
| | after | 1 | 86.5% (75.0 + 11.4) | 14.4 ms | 60.00 | 15.0 / 16.8 / 18.7 / 20.1 | 119 |
| | | 2 | 98.2% (87.7 + 10.5) | 16.4 ms | 33.27 | 14.9 / 17.1 / 111.1 / 196.9 | 129 |
| 2160p30 | before | 1 | 206.5% (190.0 + 16.5) | 68.8 ms | 30.03 | 17.9 / 30.8 / 50.9 / 53.0 | 721 |
| | | 2 | 159.8% (150.3 + 9.5) | 53.3 ms | 10.13 | 32.6 / 73.0 / 190.8 / 238.1 | 736 |
| | after | 1 | 114.1% (106.9 + 7.3) | 38.0 ms | 30.00 | 31.3 / 33.2 / 35.4 / 36.7 | 306 |
| | | 2 | 119.4% (113.2 + 6.2) | 39.8 ms | 30.00 | 31.1 / 33.2 / 35.6 / 36.5 | 311 |

- Round 2's 2160p30 "before" ran while another session compiled (load 50% just before
  it, and a compiler at about one core during the next run): it is not counted above.
- Round 2's 1080p60 "after" stalled: its media position advanced 7.53 s in 7.97 s, so the
  sound itself waited, and gaps of 100–200 ms left 266 frames. Its cause was not found:
  the four runs with the clock in [the clock comparison](#the-presentation-clock), the
  same build and case with the machine's load sampled during each, held 60 frames a
  second.
- Before, the 30 fps clips kept their rate on average but not their spacing: the worker
  woke on a 15.6 ms timer and the audio clock moved in 10 ms steps (see the changes).

### 1280 × 720 canvas

The helper shrinks each frame to the canvas.

| Clip | Build | Round | CPU (helper + probe) | Per frame | Frames a second | Gaps (ms) | Private MB |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1080p30 | before | 1 | 69.6% (59.6 + 9.9) | 23.2 ms | 30.00 | 29.9 / 33.3 / 37.8 / 55.5 | not sampled |
| | | 2 | 70.9% (61.2 + 9.7) | 23.6 ms | 30.01 | 11.5 / 33.3 / 55.5 / 57.2 | 202 |
| | after | 1 | 34.7% (31.9 + 2.9) | 11.6 ms | 29.99 | 31.1 / 33.4 / 35.1 / 36.6 | not sampled |
| | | 2 | 41.9% (36.5 + 5.4) | 14.0 ms | 30.00 | 31.5 / 33.4 / 35.2 / 36.4 | 95 |
| 1080p60 | before | 1 | not sampled | | 54.82 | 9.7 / 14.9 / 31.5 / 40.8 | 220 |
| | | 2 | 127.7% (109.9 + 17.8) | 21.3 ms | 56.44 | 9.4 / 12.4 / 31.2 / 38.3 | 204 |
| | after | 1 | not sampled | | 60.00 | 14.9 / 16.8 / 18.6 / 23.8 | 93 |
| | | 2 | 73.5% (68.9 + 4.6) | 12.2 ms | 60.01 | 14.8 / 16.8 / 18.6 / 20.0 | 95 |
| 2160p30 | before | 1 | 156.1% (144.9 + 11.2) | 52.0 ms | 30.07 | 15.5 / 34.9 / 50.8 / 53.1 | 688 |
| | | 2 | 203.0% (192.1 + 10.8) | 67.7 ms | 29.94 | 18.2 / 31.2 / 50.2 / 65.8 | 711 |
| | after | 1 | 98.3% (94.0 + 4.4) | 32.8 ms | 30.01 | 31.1 / 33.3 / 35.4 / 36.2 | 265 |
| | | 2 | 100.9% (95.3 + 5.6) | 33.6 ms | 30.00 | 31.1 / 33.3 / 35.7 / 36.6 | 270 |

"Not sampled": in round 1 the sampling script read these after the probe had exited; the
script was corrected for round 2.

### VLC

| Clip | Mode | CPU, rounds 1 / 2 | Per frame | Private MB | Late or dropped |
| --- | --- | --- | --- | --- | --- |
| 1080p30 | software, shown | 10.1% / 12.5% | 3.4 / 4.2 ms | 256 / 252 | none |
| | software, no output | 9.2% / 7.4% | 3.1 / 2.5 ms | 177 / 177 | none |
| | hardware (round 1) | 3.3% | 1.1 ms | 333 | none |
| 1080p60 | software, shown | 21.8% / 20.1% | 3.6 / 3.4 ms | 258 / 258 | none |
| | software, no output | 13.6% / 16.5% | 2.3 / 2.8 ms | 178 / 178 | none |
| | hardware (round 1) | 6.2% | 1.0 ms | 336 | none |
| 2160p30 | software, shown | 24.4% / 25.3% | 8.1 / 8.4 ms | 695 / 699 | none |
| | software, no output | 32.9% / 25.4% | 11.0 / 8.5 ms | 573 / 577 | none |
| | hardware (round 1) | 3.3% | 1.1 ms | 834 | none |

### Against VLC

CPU per frame on the 1920 × 1080 canvas over VLC's software playback in the same round:

| Clip | Before | After |
| --- | --- | --- |
| 1080p30 | 7.9 / 6.1 | 4.1 / 3.4 |
| 1080p60 | 7.1 / 7.0 (behind real time) | 4.0 / not counted (stalled) |
| 2160p30 | 8.5 / not counted | 4.7 / 4.7 |

- The four runs with the clock in [the clock comparison](#the-presentation-clock) cost
  12.9–14.4 ms a frame at 27–30% load and 18.1 ms at 54%: 3.6–4.2 times VLC's 3.4–3.6 ms
  where the load was low.
- The probe has no window, and VLC's figure includes its output, so the real
  application's factor is higher by whatever the window's copy and upload cost.

### On a saturated machine

Sixteen busy processes of normal priority, started for the test, took every logical
processor: the machine's load stayed at 100% through each run. Each build played 1080p60
on the 1920 × 1080 canvas, and VLC played it in software, shown; two rounds, interleaved,
from 12:09.

| Player | Round | Frames a second | Media advanced | Gaps (ms) |
| --- | --- | --- | --- | --- |
| before | 1 | 8.24 | 6.57 s in 7.89 s | 108.3 / 118.0 / 149.7 / 163.4 |
| | 2 | 8.22 | 5.95 s in 7.91 s | 56.0 / 136.1 / 174.0 / 186.8 |
| after | 1 | 11.40 | 7.92 s in 7.98 s | 65.6 / 86.4 / 115.7 / 173.2 |
| | 2 | 10.05 | 7.51 s in 7.86 s | 70.5 / 89.8 / 144.8 / 233.1 |

- Both builds fell far behind: 8 frames a second before and 10–11 after. Before, the
  sound fell behind as well; after, it nearly kept time.
- VLC used 46.2% and 44.4% of a core, 7.4–7.7 ms a frame at 60 frames a second, about
  twice its cost on a quiet machine. Its log, at debug verbosity, had no line about a late
  or dropped picture in either round.
- The processor time of the two builds was sampled from 3.5 s after start, around their
  first frame, which came 2.9–4.4 s after opening under this load, so it is not given.

Which side starves: the same load (each busy process now ending after 40 s), the after
build, with the probe, its helper, both or neither raised to the above-normal priority
class as soon as each was seen; two rounds from 12:19.

| Raised | Round | Frames a second | Media advanced | Gaps (ms) |
| --- | --- | --- | --- | --- |
| neither | 1 | 11.41 | 8.00 s in 7.89 s | 67.9 / 85.9 / 115.3 / 130.0 |
| | 2 | 9.60 | 7.38 s in 7.92 s | 74.8 / 97.5 / 163.5 / 199.1 |
| the probe | 1 | 9.90 | 7.42 s in 7.88 s | 70.7 / 96.2 / 148.3 / 171.1 |
| | 2 | 7.04 | 5.60 s in 7.81 s | 107.4 / 141.2 / 191.9 / 224.8 |
| the helper | 1 | 37.01 | 8.00 s in 7.97 s | 4.9 / 23.1 / 59.9 / 84.7 |
| | 2 | 14.15 | 7.99 s in 7.91 s | 57.2 / 71.6 / 81.7 / 87.4 |
| both | 1 | 46.05 | 7.99 s in 7.95 s | 9.2 / 17.0 / 40.3 / 66.6 |
| | 2 | 34.89 | 7.99 s in 7.97 s | 15.4 / 17.1 / 66.7 / 114.4 |

- Under this load the rate swings from run to run. Left alone, the after build gave
  8.97–11.41 frames a second in five runs (the two tables above and the throttling runs
  below) and 50.66 in one. Two runs a variant show a direction, not a size.
- Raising the helper gave 14 and 37 frames a second, raising both processes 35 and 46,
  and raising the probe alone 7 and 10: the helper is the side that starves. No variant
  kept 60 frames a second.
- Thread priorities while 1080p60 played on a quiet machine, sampled once: VLC's process
  ran in the normal class with 38 threads, one at base priority 10, two at 9 and 35 at 8
  (normal). The after build's probe ran 16 threads and its helper 15, all at 8. Nothing
  in the application or the helpers sets a thread or process priority.
- So priority is part of the difference, not all of it: VLC reported no late picture
  with 35 of its 38 threads at normal priority, while this build did not keep up even
  with both of its processes raised above normal. VLC also needs about a quarter of the
  processor time per frame.
- Windows' execution-speed throttling is not the cause. With both processes opted out
  of it as soon as each was seen (`SetProcessInformation`, `ProcessPowerThrottling`; two
  rounds from 12:29 under the same load), the after build gave 11.07 and 5.92 frames a
  second, against 50.66 and 8.97 left alone in the same rounds. The quiet runs of that
  comparison met 29–71% load from other work, too uneven to compare their cost.
- The stalled run in [round 2 above](#1920--1080-canvas) looked like these runs: its
  media advanced 7.53 s in 7.97 s with gaps of 100–200 ms. A burst of other load at that
  time would explain it, but that was not shown.

## Stage costs

### Conversion

The temporary A/B test, wall time, fastest of 40 interleaved runs (load 12%):

| Frame | Bounds | Previous | New, new allocation | New, reused allocation |
| --- | --- | --- | --- | --- |
| 1920 × 1080 | own size | 6.39 ms | 3.68 ms | 2.21 ms |
| 1920 × 1080 | 1600 × 900 | 8.74 ms | 6.84 ms | 5.94 ms |
| 1920 × 1080 | 1280 × 720 | 6.37 ms | 4.62 ms | 4.05 ms |
| 3840 × 2160 | 1920 × 1080 | 18.46 ms | 12.64 ms | 10.90 ms |
| 3840 × 2160 | 1280 × 720 | 12.84 ms | 7.41 ms | 6.86 ms |

`measure_conversion`, thread CPU per frame, reused allocation (load 29%): 2.34 ms at
1080p's own size, 6.25 ms to 1600 × 900, 4.43 ms to 1280 × 720, 11.72 ms from 2160p to
1080p and 7.29 ms from 2160p to 720p. Playback converts into a reused allocation, so the
last column is what it now costs. Allocating the 8 MB output of a 1080p frame took
1.5–1.7 ms of it.

On decoded frames (`measure_media_foundation_stages`, below) the same conversions took
longer: 2.7–5.0 ms at 1080p's own size and 17.5–28.8 ms from 2160p to 1080p. Those frames
come from the decoder's threads; the cause of the difference was not measured.

### Decoding and the decoder's threads

`measure_media_foundation_stages`, 300 frames as fast as the decoder goes, with the
decoder choosing its own number of worker threads (`-1`; the helper before this change set
nothing, which ran as many threads) and with this change's limit (2 threads for all three
clips). Process CPU per frame for decoding, and the wall time the helper waited for each
sample; two rounds, interleaved (load 10% at the start):

| Clip | Decoder's choice | Limited (2 threads) | Waiting, decoder's choice | Waiting, limited |
| --- | --- | --- | --- | --- |
| 1080p30 | 11.15 / 13.75 ms | 5.68 / 6.61 ms | 0.56 / 0.60 ms | 0.39 / 0.45 ms |
| 1080p60 | 11.77 / 10.89 ms | 6.46 / 6.46 ms | 0.47 / 0.51 ms | 0.44 / 0.43 ms |
| 2160p30 | 36.46 / 39.22 ms | 38.28 / 28.23 ms | 1.18 / 1.32 ms | 3.84 / 1.28 ms |

- At 1080p two threads decode a frame for about half the processor time of the decoder's
  choice, and the helper waits no longer for it.
- At 2160p the rounds disagree. Round 1's limited run also converted 64% slower than the
  run before it (28.8 against 17.5 ms), which points to other load at the time.

A second sweep from 11:54 set 2, 3, 4 and 6 threads and `-1` in turn, in two rounds; the
load before each run was 14–47% in round 1 and 9–26% in round 2. Decoding,
process CPU per frame, rounds 1 / 2:

| Clip | 2 threads | 3 | 4 | 6 | Decoder's choice |
| --- | --- | --- | --- | --- | --- |
| 1080p60 | 8.80 / 5.52 ms | 6.98 / 6.88 ms | 9.22 / 6.35 ms | 8.54 / 6.15 ms | 10.16 / 10.31 ms |
| 2160p30 | 21.15 / 20.78 ms | 23.23 / 20.94 ms | 32.24 / 21.67 ms | 25.68 / 25.78 ms | 33.75 / 41.72 ms |

- Two to six threads cost about the same within the rounds' spread. In the quieter round
  2 the decoder's choice cost 1.9 times as much as two threads at 1080p60 and 2.0 times at
  2160p30.
- Waiting for a sample, as fast as the decoder goes: 0.34–0.69 ms per 1080p60 frame
  whatever the count; per 2160p frame 1.55–1.67 ms with two threads and 0.97–1.29 ms with
  more. Paced playback of 2160p30 with two threads kept its rate (end to end above).
- Threads, sampled three times while playing (load under 30%): the helper had 27 threads
  before this change and 14–15 after, at 1080p60 and at 2160p30; the stage probe's
  process had 27 with `-1` and 15 with two. Left to choose, the decoder ran about twelve
  threads more. Paced at 60 frames a second over 600 frames, one run each, decoding cost
  9.97 ms of processor time per frame with `-1` and 6.46 ms with two.

### Host

`measure_worker_hot_paths` (engine tests, release, load 48%): publishing an opaque 1080p
video frame takes 0.001 ms; the [2026-11-29 hot-path record](2026-11-29-viewer-worker-hot-paths.md)
measured 1.471 ms when `publish_video` copied the frame. The transport's pooled buffers and
the broker's skipped copy were not timed alone; the probe's share of a core at 1080p60
fell from 29.4–31.5% to 10.5–11.4%.

### The presentation clock

The after build against the same build without `PresentationClock` (its
`video_session.rs` before that change, everything else the same), 1080p60 on the
1920 × 1080 canvas, interleaved in four rounds from 11:53. The machine's load was sampled
every second over each run and includes the run itself (about 5%).

| Build | Round | Load (mean / max) | CPU | Frames a second | Gaps (ms): 5th / 25th / median / 75th / 95th / max |
| --- | --- | --- | --- | --- | --- |
| without the clock | 1 | 17% / 20% | 76.9% | 60.01 | 7.2 / 14.6 / 17.2 / 19.8 / 22.0 / 28.0 |
| with the clock | 1 | 54% / 60% | 108.6% | 60.00 | 14.3 / 15.6 / 17.0 / 17.4 / 18.8 / 20.0 |
| without the clock | 2 | 38% / 62% | 92.2% | 59.97 | 8.0 / 14.3 / 17.3 / 19.9 / 23.4 / 28.3 |
| with the clock | 2 | 30% / 36% | 77.4% | 59.99 | 14.5 / 15.7 / 16.8 / 17.4 / 18.8 / 20.4 |
| without the clock | 3 | 24% / 27% | 81.6% | 60.07 | 7.5 / 15.1 / 17.4 / 19.7 / 21.9 / 28.7 |
| with the clock | 3 | 27% / 32% | 84.1% | 60.00 | 14.3 / 15.8 / 16.8 / 17.6 / 18.8 / 21.4 |
| without the clock | 4 | 24% / 29% | 85.7% | 59.92 | 7.7 / 14.9 / 17.7 / 20.3 / 23.1 / 27.1 |
| with the clock | 4 | 28% / 32% | 86.4% | 60.00 | 14.5 / 15.7 / 16.7 / 17.5 / 18.8 / 20.3 |

- Both keep 60 frames a second. The clock narrows the middle half of the gaps from
  14.3–20.3 ms to 15.6–17.6 ms, and the gaps overall from 7–29 ms to 14–21 ms.
- Processor time is the same within the runs' spread; the highest, 108.6%, ran at 54%
  load.
- None of the four runs with the clock stalled like round 2 of the matrix.

## Changes

- **Converter** (`plugins/midnight-thumbnail-video/src/system/media_foundation/convert.rs`).
  - A frame at its own size computes the chroma terms once per pair of pixels instead of
    once per pixel, and re-encodes through one 2,048-entry table indexed by the fixed-point
    value instead of a clamp and a lookup per channel. Upright rows are written straight
    into the output instead of through a row buffer.
  - A shrunk frame totals chroma once per sample pair instead of once per column, and runs
    each output row's column totals into prefix sums: any box's total is the difference of
    two prefix sums, where each box summed its columns one by one before.
  - The output goes into memory the caller passes (`convert_into`) instead of a new
    zero-filled allocation per frame.
  - Output is bit for bit the previous converter's. The temporary test also compared the
    two on 4,000 random frames: all 5 layouts, sizes up to 300 × 200 with crop offsets and
    padded strides, both matrices and ranges, with and without the transfer, every
    rotation, and bounds that keep the size or shrink it, into new and into reused memory.
    The kept `the_fast_converter_matches_the_sample_by_sample_reference` still passes.
- **Recycled frame memory in the helper** (`playback_session.rs`, `media_foundation/mod.rs`,
  `video.rs`). After a frame is written to the pipe, its allocation goes back to the decoder
  (`PlaybackDecoder::recycle`), which converts the next frame into it: a playing video
  allocates no frame memory once it runs.
- **Decoder worker threads** (`video.rs`). The Media Foundation decoder gets one worker
  thread per 1080p60 of pictures, from the stream's size and frame rate, at least two and at
  most the logical processors (`CODECAPI_AVDecNumWorkerThreads`, set before the first read).
  This needs the `Win32_System_Ole` feature of the `windows` crate the helper already
  uses; no crate is added.
- **No copy in the host** (`crates/midnight-media-host/src/video_transport.rs`,
  `crates/midnight-viewer-engine/src/video_actor.rs`, `worker_loop.rs`).
  - The transport reads each frame into one of up to eight pooled buffers of the frame's
    size (`FrameBuffers`), reused only once nothing else holds it. Before, each frame
    allocated and zero-filled 8 MB.
  - The frame's pixels are that shared buffer (`Arc<[u8]>`) from the pipe to the published
    frame. Before, `publish_video` copied each frame into a new shared slice.
  - The broker premultiplies only a frame with a pixel that is not opaque, and then as a
    copy; an opaque frame is checked 16 bytes at a time (`image_pixels::opaque`).
  - In the development build the [3 December record](2026-12-03-video-playback-cpu.md)
    measured the removed copy at about 4.4 ms and the buffer's zeroing at about 2 ms per
    1080p frame; the development build was not measured again here.
- **Waking when a frame is due** (`video_actor.rs`, `video_session.rs`,
  `crates/midnight-media-output/src/lib.rs`).
  - The worker woke every 12 ms and showed the latest due frame. It now sleeps until the
    next queued frame is due (`VideoTick::next_frame`), at least 1 ms and at most 12 ms.
  - While a video plays or buffers, the worker holds `PreciseTimers`: on Windows, 1 ms
    timer resolution for the process (`timeBeginPeriod`). Without it every wait rounds up
    to the 15.6 ms timer period, so a 60 fps video, a frame every 16.7 ms, waited up to two
    periods for some frames and skipped others.
- **Presentation clock** (`video_session.rs`). The audio clock moves in device periods
  (10 ms for shared WASAPI output): frames due between two advances waited for the next
  one, so 60 fps frames came 7–29 ms apart instead of every 16.7 ms
  ([the clock comparison](#the-presentation-clock)). They are now presented on a clock that runs
  on monotonic time between the audio clock's advances, never behind it and never further
  ahead than its last advance (at most 40 ms), so a stalled device holds the picture within
  one period of the sound (`PresentationClock`). The media bar's position stays the audio
  clock's.

## GPU decoding

The owner decided on 4 December to decode on the GPU when the machine can, on the adapter
Windows picks; the playback helper now does. Thumbnails still decode in software.

### What changed

- The playback helper opens a Direct3D 11 device with video support on the adapter
  Windows picks by default (`D3D11CreateDevice` with no adapter named) and gives Media
  Foundation's source reader a DXGI device manager for it
  (`plugins/midnight-thumbnail-video/src/system/media_foundation/gpu.rs`). Microsoft's
  own decoder then decodes through DXVA; hardware transforms (vendor decoders registered
  with Media Foundation) stay off.
- Each decoded picture is read back from the GPU. The helper converts the read-back copy
  where it is mapped (`IMF2DBuffer2::Lock2DSize`), at the mapping's pitch with the chroma
  plane after the texture's rows; locking it as one contiguous buffer, as software
  pictures are, would copy it once more. Any other buffer is converted as before.
- When there is no such device, or opening the reader with it fails, the reader is
  opened again in software. The thumbnail helper and the audio reader keep DXVA disabled.
- The binary signature policy is unchanged: before any content, each helper admits only
  Microsoft-signed images. [SECURITY.md](../../SECURITY.md) now describes the playback
  helper's new attack surface: the adapter's user-mode driver in the helper, and
  content-controlled bitstreams reaching the kernel graphics driver through it.

### In the sandbox

- This machine has two adapters: the processor's Intel Iris Xe, which Windows picks by
  default, and a discrete GPU. Everything below ran on the Intel adapter.
- The release playback helper, started by the viewer service in its AppContainer and job,
  played 1080p60 at 60 frames a second and mapped Direct3D 11 and DXGI, Microsoft's H.264
  decoder (`msmpeg2vdec.dll`) and ten modules of the Intel display driver from Windows'
  driver store, among them its user-mode Direct3D driver (`igd10iumd64.dll`), its DXVA
  driver (`igd11dxva64.dll`) and its shader compiler (`igc64.dll`).
- They loaded under the Microsoft-signed-only policy because the driver is WHQL-signed:
  Windows verifies its files through the driver package's catalog, signed by Microsoft's
  Windows Hardware Compatibility Publisher. The discrete GPU's driver is WHQL-signed the
  same way; it was not run.
- The signed-only test (`tests/media_foundation.rs`,
  `media_foundation_decodes_with_only_signed_images_and_loads_only_windows_code`) now
  also checks that its thumbnails add no module from the driver store. Its own process,
  outside the sandbox, has five modules of the Intel driver mapped before it decodes
  anything (among them `igd10um64xe.dll` and `mfx_media_merit_64.dll`); what maps them
  was not found, so the check counts only what the thumbnails add. The real thumbnail
  helper's modules were not listed.
- Both helpers now import `d3d11.dll`, so it and `dxgi.dll` map when either starts.
  Loading `d3d11.dll` into a fresh process mapped those two and no driver code; only
  creating a device loads the display driver, and only the playback helper does.

### Same pictures

`compare_gpu_with_software` decoded 300 frames of each clip through DXVA and in
software, both converted by the helper's converter: 1080p60 and 2160p30 each gave 300
frames from the GPU and 0 differing bytes.

### Playback against software decoding and VLC

The method of [End to end](#end-to-end), 1920 × 1080 canvas: the software helper (this
change before GPU decoding), the GPU helper and VLC, interleaved per clip, two rounds:
round 1 from 12:53 (load 14–25% between clips), round 2 from 12:56 (11–29%). The GPU
helper was built before its last change, which takes the chroma plane's offset from the
texture's height instead of the mapping's length; the stage probe saw both give the same
rows (1088 at 1080p, 2160 at 2160p).

| Clip | Decoding | Round | CPU (helper + probe) | Per frame | Frames a second | Gaps (ms) | Private MB |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1080p30 | software | 1 | 46.7% (37.6 + 9.1) | 15.6 ms | 30.00 | 31.3 / 33.3 / 35.5 / 36.7 | 126 |
| | | 2 | 39.7% (35.5 + 4.2) | 13.2 ms | 30.00 | 31.3 / 33.3 / 35.4 / 36.6 | 116 |
| | GPU | 1 | 26.2% (16.5 + 9.7) | 8.7 ms | 30.00 | 31.0 / 33.4 / 35.7 / 36.5 | 238 |
| | | 2 | 23.6% (16.6 + 7.0) | 7.9 ms | 30.00 | 31.2 / 33.3 / 35.3 / 36.4 | 228 |
| 1080p60 | software | 1 | 81.1% (72.4 + 8.7) | 13.5 ms | 60.00 | 14.4 / 16.8 / 18.7 / 19.9 | not counted |
| | | 2 | 77.8% (65.7 + 12.1) | 13.0 ms | 60.00 | 14.6 / 16.6 / 18.9 / 20.1 | 133 |
| | GPU | 1 | 42.5% (33.4 + 9.1) | 7.1 ms | 59.99 | 14.5 / 16.8 / 18.7 / 20.1 | 228 |
| | | 2 | 46.7% (34.8 + 11.9) | 7.8 ms | 60.02 | 14.5 / 16.7 / 18.9 / 25.8 | 228 |
| 2160p30 | software | 1 | 121.0% (112.1 + 8.9) | 40.3 ms | 30.00 | 31.5 / 33.3 / 35.4 / 36.6 | 304 |
| | | 2 | 115.3% (108.5 + 6.8) | 38.4 ms | 30.00 | 31.4 / 33.3 / 35.3 / 36.3 | 287 |
| | GPU | 1 | 55.9% (48.7 + 7.2) | 18.6 ms | 30.00 | 31.4 / 33.4 / 35.4 / 36.7 | 472 |
| | | 2 | 55.7% (48.8 + 6.9) | 18.6 ms | 30.00 | 31.4 / 33.3 / 35.2 / 36.6 | 467 |

| Clip | VLC | CPU, rounds 1 / 2 | Per frame | Private MB |
| --- | --- | --- | --- | --- |
| 1080p30 | software, shown | 9.8% / 9.9% | 3.3 / 3.3 ms | 255 / 256 |
| | hardware, shown | 4.7% / 9.1% | 1.6 / 3.0 ms | 329 / 332 |
| 1080p60 | software, shown | 24.2% / 22.5% | 4.0 / 3.8 ms | 257 / 257 |
| | hardware, shown | 9.8% / 10.8% | 1.6 / 1.8 ms | 326 / 335 |
| 2160p30 | software, shown | 39.9% / 28.9% | 13.3 / 9.6 ms | 696 / 699 |
| | hardware, shown | 16.6% / 3.3% | 5.5 / 1.1 ms | 859 / 854 |

- GPU decoding cut the processor time per frame by 40–47% at 1080p and 52–54% at
  2160p. Every run kept its rate with the same even gaps; one GPU run's largest gap was
  25.8 ms.
- Against VLC's software playback in the same round it costs 2.4–2.6 times at 1080p30,
  1.8–2.1 at 1080p60 and 1.4–1.9 at 2160p30 (software decoding: 4.0–4.7, 3.4, 3.0–4.0).
  VLC's figure still includes its window and the probe's does not. VLC's own hardware
  decoding cost 1.1–5.5 ms a frame, unevenly from run to run.
- The helper's private memory grows by 95–112 MB at 1080p and 168–180 MB at 2160p with
  the Direct3D device, its driver and the decoder's pictures; VLC with hardware decoding
  used 69–78 and 155–163 MB more than in software. Round 1's 1080p60 software memory is
  not counted: the script's process tree took in unrelated processes that had reused a
  process number; the CPU column counts only the helper and the probe.
- The first frame came 1.1–3.7 s after opening in both modes, with no consistent
  difference.

### Stages

`measure_media_foundation_stages`, release, 300 frames as fast as the decoder goes,
converted to the 1920 × 1080 bounds, from 13:01, once the machine's load had stayed under
25% for 30 s. "Signed" runs first admit only Microsoft-signed images, as the helpers do.
For a GPU picture the conversion includes reading it back. An earlier run of the same
probes under other load is not used.

| Clip | Decoding | Decode, CPU | Waiting for a sample | Read back and convert, CPU / wall |
| --- | --- | --- | --- | --- |
| 1080p60 | software | 5.99 ms | 0.51 ms | 2.76 / 3.40 ms |
| | software, signed | 6.15 ms | 0.50 ms | 2.71 / 3.46 ms |
| | GPU | 0.99 ms | 0.24 ms | 2.29 / 5.04 ms |
| | GPU, signed | 0.99 ms | 0.21 ms | 1.82 / 4.91 ms |
| 2160p30 | software | 20.16 ms | 1.56 ms | 15.21 / 15.32 ms |
| | software, signed | 20.52 ms | 1.76 ms | 15.57 / 15.89 ms |
| | GPU | 1.51 ms | 0.28 ms | 11.20 / 17.41 ms |
| | GPU, signed | 1.41 ms | 0.27 ms | 11.67 / 18.08 ms |

- Decoding's processor time falls from about 6 to 1 ms per 1080p frame and from about 20
  to 1.5 ms per 2160p frame, and the helper waits less for each sample.
- Reading a GPU picture back and converting it took less processor time than converting a
  software picture, but 1.5–2.2 ms longer: the thread waits for the GPU's copy. Playback
  had that time; it kept its rate in every run above.
- Admitting only Microsoft-signed images made no difference these runs could show.

### What remains

- After decoding moved to the GPU, the helper's share is mostly reading each picture
  back, converting it to RGBA and writing it to the pipe, and the probe's share reading
  it. Sending NV12 over the pipe and converting on the GPU in the window would remove the
  conversion and five eighths of the pipe traffic (MEDIA-05).
- A device lost during playback (a driver update or reset) is not replaced by software
  decoding: the helper falls back only when it opens the reader.
- Not run: the discrete GPU or any other vendor's adapter, a saturated machine with GPU
  decoding, 10-bit (P010) or other codecs through DXVA, and Linux, where the helpers still
  decode in software. The GPU's own load and power were not measured.

## Tests and checks

Development profile unless named; Windows only.

- `crates/midnight-media-host`: `cargo test -p midnight-media-host --lib`: 65 tests
  passed.
- `crates/midnight-media-output`: `cargo test -p midnight-media-output`: 5 passed,
  1 ignored.
- `crates/midnight-viewer-engine`, `cargo test -p midnight-viewer-engine --lib` with the
  filters `video` (14 passed, among them the layout test that publishes a video frame),
  `image_pixels` (3 passed) and `layout_opening` (15 passed).
- `cargo clippy -p midnight-media-host -p midnight-media-output -p midnight-viewer-engine
  --all-targets --locked -- -D warnings` and `cargo fmt -- --check` for the three crates
  were clean.
- `plugins/midnight-thumbnail-video`, with the pinned FFmpeg 9.0.2 build, on the final
  tree with GPU decoding:
  - `cargo test --features system,playback-worker`: 59 unit tests passed and 3 ignored
    (the probes), 4 decode, 10 Media Foundation (1 ignored) and 16 playback tests
    passed.
  - `cargo test --no-default-features --features system`: 47 unit tests passed and 3
    ignored, 10 Media Foundation tests passed and 1 ignored.
  - The probes `compare_gpu_with_software` and `measure_media_foundation_stages`, release,
    as in [GPU decoding](#gpu-decoding).
  - `cargo clippy --all-targets --locked -- -D warnings` was clean for these feature
    sets: `system,playback-worker`; `system,playback-worker` and `system` without default
    features; and `playback-worker` (the bundled profile).
  - `cargo fmt -- --check` was clean.
- Not run: full validation, the acceptance suite and anything on Linux.

## Not measured, not changed

- The window's own share: Slint copies each published frame into its pixel buffer
  (`SharedPixelBuffer::clone_from_slice`, 8 MB at 1080p) and uploads it as a texture.
  The probe has no window, so neither is in the end-to-end numbers. The release
  application was not run with a window: a release build reads and writes the signed-in
  user's own settings folder, which this measurement had to leave alone.
- Linux: the presentation clock, the frame pool and the wake-up at the frame's time are
  platform-neutral and `PreciseTimers` does nothing there, but nothing was built or run on
  Linux in this change. The Media Foundation changes are Windows-only.
- The pipe still carries RGBA, 4 bytes a pixel, written by the helper and read by the
  host: about 8 MB a frame at 1080p.
- The converter is scalar; it has no SIMD path.
- Priorities: nothing raises the helper's or the playback threads' priority, by the
  owner's decision, although raising the helper's priority class helped on a saturated
  machine in both runs ([on a saturated machine](#on-a-saturated-machine)).
- Full validation and the acceptance suite were not run.
