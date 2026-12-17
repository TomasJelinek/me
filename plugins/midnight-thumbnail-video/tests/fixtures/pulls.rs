//! Pulls through a `PlaybackDecoder` that tests of every decoder family share. They report a
//! failed check as an error, never a panic: a panic inside a bundled session would poison the
//! native decode lock for the other tests of the binary. The including module provides
//! `PlaybackDecoder`.
#![allow(dead_code)]

use super::PlaybackDecoder;
use std::io;

/// The PCM credit of each pull: the most one block may hold.
const CREDIT: u16 = 4_800;

/// Every PCM block until the end of the audio and its silent tail, which must follow each other
/// from the last seek target; the number of frames. Fails once more than `limit` frames arrived
/// instead of waiting for an end that does not come.
pub fn pcm_within(decoder: &mut dyn PlaybackDecoder, limit: u64) -> io::Result<u64> {
    pcm_after(decoder, 0, limit)
}

/// `pcm_within` without a limit.
pub fn pcm_to_the_end(decoder: &mut dyn PlaybackDecoder) -> io::Result<u64> {
    pcm_within(decoder, u64::MAX)
}

/// `pcm_within` for blocks that continue `frames` frames already pulled since the last seek;
/// the frame after the last block.
pub fn pcm_after(
    decoder: &mut dyn PlaybackDecoder,
    mut frames: u64,
    limit: u64,
) -> io::Result<u64> {
    while let Some(block) = decoder.pcm(CREDIT)? {
        if block.first_frame != frames {
            return Err(io::Error::other(format!(
                "PCM block at {} after {frames} frames",
                block.first_frame
            )));
        }
        frames += (block.samples.len() / 2) as u64;
        if frames > limit {
            return Err(io::Error::other(format!("PCM ran past {limit} frames")));
        }
    }
    Ok(frames)
}

/// One PCM block, which must continue `frames` frames already pulled since the last seek; the
/// frame after it.
pub fn pcm_block_after(decoder: &mut dyn PlaybackDecoder, frames: u64) -> io::Result<u64> {
    let block = decoder
        .pcm(CREDIT)?
        .ok_or_else(|| io::Error::other("the audio ended early"))?;
    expect("PCM block start", block.first_frame, frames)?;
    Ok(frames + (block.samples.len() / 2) as u64)
}

/// Every frame's time until the end of the video.
pub fn frame_times(decoder: &mut dyn PlaybackDecoder) -> io::Result<Vec<i64>> {
    let mut times = Vec::new();
    while let Some(frame) = decoder.next_frame()? {
        times.push(frame.presentation_micros);
    }
    Ok(times)
}

pub fn expect<T: PartialEq + std::fmt::Debug>(what: &str, seen: T, expected: T) -> io::Result<()> {
    if seen == expected {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{what}: {seen:?}, expected {expected:?}"
        )))
    }
}

/// The time, width and height of the next frame.
fn next_size(decoder: &mut dyn PlaybackDecoder) -> io::Result<(i64, u32, u32)> {
    let frame = decoder
        .next_frame()?
        .ok_or_else(|| io::Error::other("the video ended early"))?;
    Ok((frame.presentation_micros, frame.width, frame.height))
}

/// Resize a session whose video runs at `step` microseconds a frame for `frames` frames, with
/// audio for at least its first half second, and whose picture `width` x `height` fits 16 and
/// 80 pixel squares in whole pixels (160x90 does): before the first pull (16), between pulls
/// (1024, which holds the whole picture, then 80) and after the end. Every frame must fit the bounds of the
/// last resize before it, in order with none skipped or repeated, and the PCM must go on as if
/// no resize happened. Returns what was seen.
pub fn resize_through(
    decoder: &mut dyn PlaybackDecoder,
    (width, height): (u32, u32),
    step: i64,
    frames: usize,
) -> io::Result<String> {
    use super::OutputBounds;
    let fit = |edge: u32| {
        let scale = f64::from(edge) / f64::from(width.max(height));
        (
            (f64::from(width) * scale).round().max(1.0) as u32,
            (f64::from(height) * scale).round().max(1.0) as u32,
        )
    };
    let bounds = |edge: u32| OutputBounds {
        width: edge,
        height: edge,
    };
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    decoder.resize(bounds(16))?;
    seen.push(next_size(decoder)?);
    expected.push((0, fit(16).0, fit(16).1));
    let mut pcm = pcm_block_after(decoder, 0)?;
    // The whole picture (never enlarged), then half of it.
    for (index, (edge, size)) in [(1024, (width, height)), (80, fit(80))]
        .into_iter()
        .enumerate()
    {
        decoder.resize(bounds(edge))?;
        seen.push(next_size(decoder)?);
        expected.push((step * (index as i64 + 1), size.0, size.1));
        pcm = pcm_block_after(decoder, pcm)?;
    }
    let half = fit(80);
    while let Some(frame) = decoder.next_frame()? {
        seen.push((frame.presentation_micros, frame.width, frame.height));
    }
    expected.extend((3..frames as i64).map(|frame| (frame * step, half.0, half.1)));
    expect("frames", &seen, &expected)?;
    // After the end of the video: accepted, and the audio goes on.
    decoder.resize(bounds(64))?;
    expect(
        "a frame after the end",
        decoder.next_frame()?.is_none(),
        true,
    )?;
    let pcm = pcm_after(decoder, pcm, u64::MAX)?;
    Ok(format!("{} frames, {pcm} PCM frames", seen.len()))
}

/// Play to the end, then seek to each of `shown` frames' own time, as a paused redraw does:
/// the frame there must be that frame, with its time and pixels, and the next one must follow.
pub fn redraw_each(decoder: &mut dyn PlaybackDecoder, shown: &[usize]) -> io::Result<String> {
    let mut frames = Vec::new();
    while let Some(frame) = decoder.next_frame()? {
        frames.push(frame);
    }
    for &index in shown {
        let frame = frames
            .get(index)
            .ok_or_else(|| io::Error::other(format!("only {} frames", frames.len())))?;
        decoder.seek(frame.presentation_micros as u64)?;
        let again = decoder
            .next_frame()?
            .ok_or_else(|| io::Error::other("no frame at a shown frame's time"))?;
        expect(
            "redrawn time",
            again.presentation_micros,
            frame.presentation_micros,
        )?;
        expect("redrawn pixels", again.rgba == frame.rgba, true)?;
        let next = decoder.next_frame()?.map(|frame| frame.presentation_micros);
        let expected = frames.get(index + 1).map(|frame| frame.presentation_micros);
        expect("the frame after a redraw", next, expected)?;
    }
    let times: Vec<i64> = frames
        .iter()
        .map(|frame| frame.presentation_micros)
        .collect();
    Ok(format!("redrew {shown:?} of {times:?}"))
}
