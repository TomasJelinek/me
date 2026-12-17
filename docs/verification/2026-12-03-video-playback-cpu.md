# Video playback CPU — 3 December 2026

Playing a 1080p clip in the viewer took about a full core in the Windows video helper,
and the development build fell behind real time. This record measures where the time
went and what three changes saved. GPU decoding stays off: the playback helper still
decodes in software and loads no GPU driver code. That keeps the sandbox contract in
[SECURITY.md](../../SECURITY.md) unchanged.

## Method

- Machine: Windows 11 (x64), Intel Core Ultra 9 285K, integrated Intel graphics;
  toolchain 1.99.1.
- Clip: a synthetic 30 s 1080p30 H.264 + AAC MP4 at about 14.6 Mbit/s. A scratch tool
  made it with Media Foundation's encoder; it is not kept in the tree and holds no user
  data.
- Stage costs: scratch benchmarks, not kept in the tree.
  - Each decoder or converter stage ran over the clip's frames, and the record gives
    process user + kernel time per frame.
  - The host's buffer operations ran in a development (unoptimized) build of the crate.
- End to end: the development build of the application (`_build/debug`), with the helpers
  redeployed by `scripts/deploy-build.ps1 -Profile debug`.
  - A script started the application on a desktop of its own that was never shown, with
    an access list that also admits the AppContainer helpers.
  - The clip's folder was a temporary drive root, so the cursor started on the clip.
  - UI Automation invoked **F3 View** and **Play**.
  - Two seconds after Play, the script sampled each process's CPU time over 10 s and read
    how far the **Playback position** slider moved.

## Stage costs before the change

Per 1080p frame; the last column is the share of one core at 30 fps.

| Stage | CPU per frame | At 30 fps |
| --- | --- | --- |
| Media Foundation H.264 decode, software (as shipped) | 10.9 ms | 33% |
| Media Foundation H.264 decode with DXVA, NV12 read back (not used) | 2.2 ms | 7% |
| DXVA decode with GPU colour conversion to RGB32, read back (not used) | 4.2 ms | 13% |
| The helper's YCbCr → RGBA converter, release | 24.6 ms | 74% |
| The same converter, development build (opt-level 0) | 177 ms | about 5 fps at most |
| Host `grow` of an 8 MB frame buffer (`Vec::resize`), development build | 17 ms | 51% |

The helper's own colour conversion, not the decoder, was the main cost. The development
build was far worse, because the video plugin's workspace did not optimize its dev
profile.

## Changes

- **Media Foundation converter**
  (`plugins/midnight-thumbnail-video/src/system/media_foundation/convert.rs`).
  - Each output column's source box is computed once per frame, and box rows are summed
    once per source row.
  - Means and the YCbCr matrix use 12-bit fixed point instead of floating point.
  - A frame at its own size (one source row per output row) goes through per-value lookup
    tables.
  - Output is the same as before within 1 per channel, or 4 where the BT.709 transfer
    curve steepens a difference.
    - The test `the_fast_converter_matches_the_sample_by_sample_reference` checks this
      against the previous sample-by-sample converter.
    - It covers 5 layouts, 6 geometries, 4 rotations and 4 colour settings: 480 cases.
    - With a deliberately broken green coefficient, it failed.
- **Shared final step.**
  - The bundled FFmpeg helpers and the Linux platform helpers now share one orientation
    and transfer step (`src/orient.rs`), with a row fast path for upright frames.
  - The colour tables and the frame type moved to `src/colour.rs`, which the
    Media Foundation helpers also use.
  - The transfer table is built once per process, not once per frame.
- **Optimized development profile.** The plugin's `Cargo.toml` sets `opt-level = 2`
  for its own code and 3 for dependencies, so `build.bat` without `release` gives
  helpers that keep up.
- **Host frame buffer** (`crates/midnight-media-host/src/video_transport.rs`).
  - `grow` fills new length from a 64 KiB block of zeros instead of `Vec::resize`.
  - It takes about 2 ms instead of 17 ms for an 8 MB frame in the development build.
  - The test `grow_lengthens_with_zeros_in_blocks_and_shortens_a_reused_buffer` checks it.

## Results

Converter, release, per frame:

| Frame size | Before | After |
| --- | --- | --- |
| 1080p | 24.6 ms | about 6.6 ms, of which about 1.2 ms is allocating the output |
| 720p | not measured | about 5.5 ms |

End to end in the development build: the same clip and 10 s window, CPU as a share of one
core.

| Run | Video helper | Application | Clip played per 10 s |
| --- | --- | --- | --- |
| Before | 93–101% | 17–18% | 2.7–3.1 s (about 0.3 × real time) |
| Converter and dev profile | 57–60% | 62–63% | 10.0 s |
| Also the host `grow` fix | 57–65% | 40–42% | 10.0 s |

- Before the change, the application's share was low only because it received about
  a third of the frames.
- At full speed, the remaining helper time is mostly the software H.264 decoder: about
  a third of a core at 30 fps.
- The application's remaining time is its unoptimized development build:
  - premultiplying each frame (about 1.4 ms);
  - copying it into a shared buffer (about 4.4 ms);
  - the Slint texture upload.
- The release build was not measured end to end.

## Tests and checks

- `plugins/midnight-thumbnail-video`, with the pinned FFmpeg 9.0.2 build:
  - `cargo test --features system,playback-worker`: 58 unit, 4 decode, 9 Media Foundation
    (1 ignored) and 14 playback tests passed.
  - `cargo test --no-default-features --features system`: 46 unit and 9 Media Foundation
    (1 ignored) tests passed.
- `cargo clippy --all-targets --locked -- -D warnings` was clean for these feature sets:
  - `system,playback-worker`
  - `playback-worker`
  - `system,playback-worker` without default features
  - `system` without default features
- `cargo fmt --all -- --check` was clean.
- `crates/midnight-media-host`:
  - `cargo test -p midnight-media-host video_transport`: 10 tests passed.
  - `cargo clippy -p midnight-media-host --all-targets --locked -- -D warnings` was clean.
  - `cargo fmt -p midnight-media-host -- --check` was clean.
- Not run:
  - The Linux platform helpers now call the shared `orient` step. That code was not
    compiled or tested on Linux in this change; only the Windows target was available.
  - Full validation.

## Not changed

GPU decoding inside the video helper sandbox stays off. DXVA would cut the decode to
about 2.2 ms per frame. However, it loads the GPU driver's user-mode code into the
AppContainer process, and [SECURITY.md](../../SECURITY.md) excludes that. Turning it on is a separate security decision.
