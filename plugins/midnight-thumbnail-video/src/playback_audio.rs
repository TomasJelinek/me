//! A second seek cursor over the same brokered source keeps PCM demand independent
//! of video queue pressure. Only the qualified built-in Opus decoder is used.
pub use crate::media::{AudioTrack, Block, MAX_PCM_FRAMES};
use crate::{
    bundled::ffmpeg,
    decode_budget::DecodeBudget,
    native,
    pcm::{Clip, RATE, Timeline},
};
use ffmpeg::{ChannelLayout, codec, format::Sample, frame, media, software};
use midnight_thumbnail_sdk::ReadSeek;
use std::io;

const MAX_DECODED_FRAMES: usize = 5_760;
const PCM: Sample = Sample::I16(ffmpeg::format::sample::Type::Packed);

pub(crate) fn track(input: &ffmpeg::format::context::Input) -> AudioTrack {
    if opus(input).is_some() {
        AudioTrack::Qualified
    } else if input
        .streams()
        .any(|stream| stream.parameters().medium() == media::Type::Audio)
    {
        AudioTrack::Unqualified
    } else {
        AudioTrack::Absent
    }
}

fn opus<'a>(input: &'a ffmpeg::format::context::Input) -> Option<ffmpeg::Stream<'a>> {
    let qualifies = |stream: &ffmpeg::Stream<'_>| {
        let parameters = stream.parameters();
        parameters.medium() == media::Type::Audio && parameters.id() == codec::Id::OPUS
    };
    input
        .streams()
        .best(media::Type::Audio)
        .filter(qualifies)
        .or_else(|| input.streams().find(qualifies))
}

pub fn with_pcm<T>(
    source: &mut dyn ReadSeek,
    length: u64,
    duration_micros: Option<u64>,
    consume: impl FnOnce(&mut PcmCursor<'_>) -> io::Result<T>,
) -> io::Result<T> {
    // Called inside with_cursor's decoder lock. Both AVIO cursors obtain bytes
    // through the same retained source authority and one ordered read stream.
    native::with_input(source, length, |input| {
        let stream = opus(input)
            .ok_or_else(|| unsupported("the captured input has no qualified Opus track"))?;
        let index = stream.index();
        let time_base = stream.time_base();
        if time_base.numerator() <= 0 || time_base.denominator() <= 0 {
            return Err(invalid("invalid audio time base"));
        }
        let mut context = codec::context::Context::from_parameters(stream.parameters())
            .map_err(io::Error::other)?;
        native::limit_decoder(&mut context, 1);
        // FFmpeg applies Opus pre-skip to the frame PTS in this time base.
        let mut decoder = context.decoder();
        decoder.set_packet_time_base(time_base);
        let decoder = decoder.audio().map_err(io::Error::other)?;
        let origin_micros = native::start_time(input);
        consume(&mut PcmCursor {
            source: Source {
                input,
                decoder,
                index,
                time_base,
                origin_micros,
                resampler: None,
                pending: None,
                draining: false,
            },
            // The container's own duration: FFmpeg does not extend it to a timestamp jump.
            timeline: Timeline::new(duration_micros, true),
        })
    })
}

pub struct PcmCursor<'a> {
    source: Source<'a>,
    timeline: Timeline,
}

struct Source<'a> {
    input: &'a mut ffmpeg::format::context::Input,
    decoder: codec::decoder::Audio,
    index: usize,
    time_base: ffmpeg::Rational,
    origin_micros: i64,
    resampler: Option<software::resampling::Context>,
    pending: Option<ffmpeg::Packet>,
    draining: bool,
}

impl PcmCursor<'_> {
    pub fn seek(&mut self, target: u64) -> io::Result<()> {
        // Decode preroll before the requested sample; the timeline trims it by the adjusted
        // timestamp when producing the new epoch's PCM.
        let source = &mut self.source;
        let absolute = i64::try_from(target.saturating_sub(80_000))
            .ok()
            .and_then(|relative| source.origin_micros.checked_add(relative))
            .ok_or_else(|| invalid("audio seek timestamp is out of range"))?;
        native::seek_video(source.input, source.index, absolute)?;
        source.decoder.flush();
        source.resampler = None;
        source.pending = None;
        source.draining = false;
        self.timeline.seek(target);
        Ok(())
    }

    pub fn next(&mut self, credit: u16) -> io::Result<Option<Block>> {
        let Self { source, timeline } = self;
        // Bytes and steps, not packets: after the audio ends, or across a stretch without
        // audio, one pull reads past the other streams' packets to the next audio or the end.
        // A pull that spends them ends the audio (`pcm::Timeline`).
        let mut budget = DecodeBudget::audio();
        timeline.next(credit, || source.decode_clip(&mut budget))
    }
}

impl Source<'_> {
    fn decode_clip(&mut self, budget: &mut DecodeBudget) -> io::Result<Option<Clip>> {
        let mut decoded = frame::Audio::empty();
        loop {
            budget.step()?;
            match self.decoder.receive_frame(&mut decoded) {
                Ok(()) => return self.convert(&decoded).map(Some),
                Err(ffmpeg::Error::Eof) => return Ok(None),
                Err(error) if again(error) => {}
                Err(error) => return Err(io::Error::other(error)),
            }
            if let Some(packet) = self.pending.take() {
                match self.decoder.send_packet(&packet) {
                    Ok(()) => (),
                    Err(error) if again(error) => self.pending = Some(packet),
                    Err(error) => return Err(io::Error::other(error)),
                }
            } else if self.draining {
                return Err(invalid("audio decoder did not drain"));
            } else {
                let mut packet = ffmpeg::Packet::empty();
                match packet.read(self.input) {
                    Ok(()) => {
                        budget.read(packet.size() as u64)?;
                        if packet.stream() == self.index {
                            self.pending = Some(packet);
                        }
                    }
                    Err(ffmpeg::Error::Eof) => {
                        self.decoder.send_eof().map_err(io::Error::other)?;
                        self.draining = true;
                    }
                    Err(error) => return Err(io::Error::other(error)),
                }
            }
        }
    }

    fn convert(&mut self, input: &frame::Audio) -> io::Result<Clip> {
        let layout = input.channel_layout();
        if input.rate() != RATE
            || input.samples() == 0
            || input.samples() > MAX_DECODED_FRAMES
            || !(1..=8).contains(&input.channels())
            || layout.channels() != i32::from(input.channels())
        {
            return Err(invalid(
                "Opus frame has an unqualified sample rate, layout or size",
            ));
        }
        if self.resampler.as_ref().is_none_or(|context| {
            context.input().format != input.format() || context.input().channel_layout != layout
        }) {
            self.resampler = Some(
                software::resampling::Context::get(
                    input.format(),
                    layout,
                    RATE,
                    PCM,
                    ChannelLayout::STEREO,
                    RATE,
                )
                .map_err(io::Error::other)?,
            );
        }
        let context = self.resampler.as_mut().expect("qualified PCM resampler");
        let mut output = frame::Audio::empty();
        context.run(input, &mut output).map_err(io::Error::other)?;
        if output.samples() != input.samples() || output.format() != PCM || output.channels() != 2 {
            return Err(invalid(
                "Opus conversion did not preserve the sample timeline",
            ));
        }
        let bytes = output
            .data(0)
            .get(..output.samples() * 4)
            .ok_or_else(|| invalid("Opus conversion returned short PCM"))?;
        let samples = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| i16::from_ne_bytes(*pair))
            .collect();
        let timestamp = input
            .timestamp()
            .or_else(|| input.pts())
            .ok_or_else(|| invalid("Opus frame lacks a presentation timestamp"))?;
        let rate = i128::from(RATE);
        let raw = i128::from(timestamp) * i128::from(self.time_base.numerator()) * rate;
        let start = raw.div_euclid(i128::from(self.time_base.denominator()))
            - (i128::from(self.origin_micros) * rate).div_euclid(1_000_000);
        Ok(Clip { start, samples })
    }
}

fn again(error: ffmpeg::Error) -> bool {
    matches!(error, ffmpeg::Error::Other {errno} if errno == ffmpeg::error::EAGAIN)
}

fn invalid(detail: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, detail)
}

fn unsupported(detail: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, detail)
}

#[cfg(test)]
#[path = "playback_audio_tests.rs"]
mod tests;
