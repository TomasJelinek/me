# Video thumbnail and playback plugin review — 30 November 2026

A review of `plugins/midnight-thumbnail-video` (the bundled FFmpeg helpers and the Linux
platform helpers with the distribution's FFmpeg and GStreamer) for panics and overflow on
crafted containers, unbounded decode work against the stated budgets, seek, cursor and
end-of-stream errors, audio bookkeeping, FFI ownership, threading inside the sandbox,
protocol misuse and dead code. It found and fixed four defects and removed one piece of
dead code; this record gives each defect's failing scenario, its regression test and the
validation that followed.

## Method

- Machine: Linux 7.0 (x86-64); toolchain 1.99.1; GStreamer 1.28 with its base and good
  plugins (no bad, ugly or gst-libav plugins) and its command-line tools; no distribution
  FFmpeg and no `ffmpeg`
  command, so the tests that encode fixtures with it skipped their parts. The pinned
  FFmpeg 9.0.2 build served the bundled profile and, loaded as a private build
  (`MIDNIGHT_TEST_FFMPEG_DIRS`), the platform helpers' FFmpeg family.
- Source reading of every module against the plugin README, the MMV2 and MTH1 contracts
  and the host's checks in `crates/midnight-media-host/src/video_transport.rs`, including
  the recent `queue.rs`, `decode_budget.rs` and the GStreamer graph's frame drop before a
  seek target.
- Probes, not kept in the tree: VP8, VP9, Theora and MJPEG video with Opus, MP3 and
  ticking audio in WebM, Matroska, MOV, AVI and Ogg, made with GStreamer's encoders
  (including one key frame for 200 s, and audio ending after 2 s of 200 s); and 35 crafted
  variants of an authored Matroska file (timestamp scale 0, 1 and 2^63, durations NaN,
  infinite, negative and 1e300, cluster times 2^62 and 2^64 - 1 and jumps, negative block
  times, zero and 65535 sizes, broken Opus headers, zero sample rates, truncations). Each
  ran six thumbnails and a playback session with seeks to 2 s, 0 and beyond the end
  through the bundled profile, the FFmpeg family and the GStreamer family, the last also
  inside the real worker sandbox. Apart from the defects below, no run panicked,
  crashed or hung, and the families agreed on frames, PCM counts and audio onsets after a
  seek (within the codecs' own delay).

## Defects fixed

| Family | Defect | Fix | Regression test |
| --- | --- | --- | --- |
| Bundled and distribution FFmpeg | A PCM pull failed ("audio packet traversal exceeded its decode-step budget") once the audio cursor had to read more than 4,096 packets of other streams without finding audio: audio ending more than about 4,096 video packets before the end of the file, or a seek past the end of the audio. The session then ended with a failure instead of playing the rest as silence up to the duration. | A PCM pull is bounded like a video pull, by `decode_budget` (256 MiB of demuxed bytes and 1,048,576 steps per pull), not by a packet count. | `audio_that_ends_long_before_the_video_continues_as_silence_to_the_duration` (`tests/playback.rs`); `audio_ending_long_before_the_video_continues_as_silence_to_the_duration` (`src/system/linux/tests.rs`) |
| GStreamer | A seek far into a long group of pictures failed the whole session ("audio preroll exceeded its decode-step budget"): the audio graph's key-unit seek moved its segment back to the video's key frame, so every audio clip from there reached the PCM timeline, which drops at most 4,096 clips per pull. | The audio graph seeks without snapping to a key unit; its decoder clips what precedes the segment. The video graph is unchanged. | `a_seek_far_into_a_long_group_of_pictures_keeps_the_audio` (`src/system/linux/tests.rs`) |
| GStreamer | Any Ogg source aborted the platform helper inside the sandbox (SIGTRAP): `oggdemux`, fed in push mode, starts a seek thread of its own when its input activates, the sandbox refuses it and GLib aborts. Outside the sandbox the same thread called the graph's single-threaded source handler. | The Ogg plugin is no longer loaded; GStreamer reports Ogg as a missing decoder, and Ogg reaches only FFmpeg. | `gstreamer_refuses_ogg_inside_the_sandbox_instead_of_aborting`, with `every_routed_extension_has_its_demuxer_in_both_families` updated (`src/system/linux/tests.rs`) |
| Bundled | A file whose Opus track's decoder cannot open (for example a channel mapping without its table) did not play at all: the open failed with cause 4, while both platform families play the video with the audio notice, as the README promises for unavailable audio. | When the audio cursor fails before the session starts, the video plays with an unqualified audio track. A failed source read stays latched in the broker and still ends the session as a source failure. | `an_opus_track_whose_decoder_cannot_open_plays_the_video_without_audio` (`tests/playback.rs`) |

Each regression test failed before its fix and passes after it: the PCM pulls failed with
the budget errors quoted above (the FFmpeg family's case with the pinned build as a private
build), the Ogg test's child ended by signal 5, and the bundled open failed with "Invalid
data found when processing input". The new tests use an authored Matroska file with raw
I420 video and silent 20 ms Opus frames (`tests/fixtures/matroska.rs`), so they need no
encoder; with neither FFmpeg family installed they cover GStreamer only.

Dead code removed: the GStreamer playback cursor kept its own copy of the seek target and
skipped frames before it in a 4,096-step loop, but the graph already drops those frames
before they are copied, so the check and its loop never ran.

## Validation

`bash scripts/validate.sh --offline --only thumbnail-video` (the bundled build's tests,
then the platform helpers' build one test at a time). The step refuses a `_build`
folder reached through a link, so the pinned FFmpeg build of another checkout was given
read-only through `MIDNIGHT_FFMPEG_PREFIX`, `MIDNIGHT_FFMPEG_SOURCE_ARCHIVE` and
`LIBCLANG_PATH`.

| Step | Before the fixes | After the fixes |
| --- | --- | --- |
| thumbnail-video | PASS, 123 passed | PASS, 128 passed |

The platform helpers' tests also pass with the pinned build as a private FFmpeg build
(`MIDNIGHT_TEST_FFMPEG_DIRS`): 66 unit tests and 8 helper tests. `cargo fmt --all --
--check` and `cargo clippy --all-targets -- -D warnings`, for the default features and for
`--no-default-features --features system,playback-worker`, reported nothing;
`scripts/check-source-size.sh` passed.

## Leftovers fixed afterwards

Three of the items this review left unchanged were fixed the same day, on the same machine
and with the same pinned FFmpeg build.

| Family | Defect | Fix | Regression test |
| --- | --- | --- | --- |
| Every family | Crafted timestamps that run backwards were forwarded in decode order, although `PlaybackDecoder::next_frame` promises nondecreasing times until a seek. | Each playback cursor (bundled, distribution FFmpeg, GStreamer, Media Foundation) passes its frame times through `media::PresentationTimes`: a frame earlier than its predecessor is still shown in its place, with the previous frame's time; a seek starts a new sequence. Frames before a seek target are still dropped as preroll. | `video_timestamps_that_run_backwards_keep_the_previous_frame_time` (`tests/playback.rs` and `src/system/linux/tests.rs`); `times_that_run_backwards_keep_the_previous_time_until_a_seek` (`src/media.rs`) |
| Every family | The PCM timelines (`system::pcm` and the bundled `playback_audio`) filled any gap with silence however long: an audio cluster at 10^12 ms gave silence for 31 years, so the session never reached the end of the media. | `media::resumption` bounds the silence for a gap. Audio that resumes past the container duration ends the track there, and the silent tail still reaches the duration. A forward jump of more than 10 minutes ends the track without the tail, because GStreamer's Matroska demuxer extends the duration to the last block it reads while the graph opens, here the jumped cluster (it reported 10^12 ms + 980 ms). The video plays to its end either way, and each pull stays bounded as before. | `an_audio_cluster_far_past_the_duration_ends_the_audio_and_the_session` (`tests/playback.rs` and `src/system/linux/tests.rs`); `audio_that_jumps_past_the_duration_ends_and_the_tail_stops_at_the_duration` (`src/system/pcm.rs`); `silence_for_a_gap_stops_at_the_end_of_the_media_and_at_an_absurd_jump` (`src/media.rs`) |
| Media Foundation | A video pull stopped after 4,096 decoded samples (`BUDGET` in `src/system/media_foundation/video.rs`), so a seek more than 4,096 frames past its key frame failed, which the other families decode. | A video pull is bounded by `decode_budget` like the other families: 65,536 frames dropped before the target and 1,048,576 sample reads, stream ticks included. Media Foundation demuxes on its own threads, so bytes are not counted. Thumbnails keep their 4,096-sample bound. | None: not built or run here (see below). |

The Matroska fixture gained crafted timestamps (`matroska::Crafted`): video blocks written
earlier than their place, one more cluster of audio at a given time, and a segment without
a duration. Each new integration test failed before its fix, with the sources reverted and
the tests kept: the bundled profile, GStreamer and the pinned build as a private FFmpeg
family each returned the times `[…, 400000, 250000, …, 1200000, 800000, …]`, and in each
the PCM of the session with the jumped cluster ran past the test's limit of 480,000 frames
(10 s); the `system::pcm` test ran past its 48,000-frame limit. After the fixes, the families that
report the stated 2 s duration (bundled and FFmpeg) play 1 s of audio and 1 s of silence,
and GStreamer plays the 1 s of audio; without a duration, the bundled profile plays the
1 s of audio. All play the 20 video frames to the end.

The Media Foundation change has no run evidence. It was type-checked for
`x86_64-pc-windows-msvc` with the installed Rust standard library for that target:
`cargo clippy --target x86_64-pc-windows-msvc --all-targets --no-default-features
--features system,playback-worker -- -D warnings` reported nothing. The Windows tests
(`tests/media_foundation.rs`) were not run.

| Step | Before these fixes | After these fixes |
| --- | --- | --- |
| thumbnail-video | FAIL, 54 passed and the 2 new bundled tests failed; the step stops before the platform helpers' build | PASS, 137 passed |

With the pinned build as a private FFmpeg build (`MIDNIGHT_TEST_FFMPEG_DIRS`), the
platform helpers' tests pass: 71 unit tests and 8 helper tests. `cargo fmt --all --
--check` and `cargo clippy --all-targets -- -D warnings`, for the default features and for
`--no-default-features --features system,playback-worker`, reported nothing;
`scripts/check-source-size.sh` passed.

## Not changed

- GStreamer refuses a seek beyond the data of a truncated file ("The demuxer cannot seek
  this source"), which ends the session as failed where FFmpeg reports the end of the
  media. Thumbnails whose sample lies beyond the data fail in every family, because the
  seek lands past the last decodable frame.
- A container duration that is itself crafted (a header stating decades) still gives a
  silent tail up to it after the audio ends, as the PCM contract states; only gaps inside
  the audio are bounded.
- The bundled profile creates a scaling context for every frame (and FFmpeg logs a line
  for each); the platform FFmpeg family caches its scaler. A cost, not a fault.
- Not exercised: the GStreamer ASF path inside the sandbox (no Windows Media encoder
  here). An MP3 track in AVI plays through GStreamer 129 ms later than its ticks, before
  and after these changes alike; MOV and WebM were aligned.
