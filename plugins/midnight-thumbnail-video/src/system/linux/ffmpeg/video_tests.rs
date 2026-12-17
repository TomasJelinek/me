//! The scaler and buffers a decoder keeps from frame to frame, against the installed FFmpeg.
use super::*;
use crate::system::linux::{Search, ffmpeg::load, library::Trust, tests::in_child};

/// AV_PIX_FMT_YUV444P.
const YUV444P: c_int = 5;
/// AVCOL_RANGE_MPEG and AVCOL_RANGE_JPEG.
const LIMITED: c_int = 1;
const FULL: c_int = 2;
const EDGE: c_int = 16;
const LINE: c_int = 64;

/// A decoder without a codec whose frame holds a flat 16 x 16 BT.709 YUV 4:4:4 picture of
/// `planes` in `range`.
///
/// # Safety
/// `planes` must outlive every conversion of the frame.
unsafe fn flat(decoder: &Decoder, planes: &[Vec<u8>; 3], range: c_int) -> Result<(), String> {
    let layout = decoder.api.layout;
    let mut data = [ptr::null::<u8>(); 8];
    let mut linesize = [0; 8];
    for (plane, bytes) in planes.iter().enumerate() {
        data[plane] = bytes.as_ptr();
        linesize[plane] = LINE;
    }
    let frame = decoder.frame;
    let bt709: c_int = 1;
    // SAFETY: the decoder's own frame, written through this series' offsets.
    let written = unsafe {
        [
            set_field(frame, layout.frame_width, EDGE),
            set_field(frame, layout.frame_height, EDGE),
            set_field(frame, layout.frame_format, YUV444P),
            set_field(frame, layout.frame_data, data),
            set_field(frame, layout.frame_linesize, linesize),
            set_field(frame, layout.frame_color_primaries, bt709),
            set_field(frame, layout.frame_color_trc, bt709),
            set_field(frame, layout.frame_colorspace, bt709),
            set_field(frame, layout.frame_color_range, range),
        ]
    };
    if written.contains(&false) {
        return Err("a frame field is missing from this FFmpeg series".into());
    }
    Ok(())
}

#[test]
fn the_scaler_and_buffers_are_kept_until_the_range_or_size_changes() {
    let result = in_child(|_| {
        let ffmpeg = load(&Search::System, Trust::ROOT).map_err(|error| error.to_string())?;
        let api = &ffmpeg.api;
        let single = scale_flat_pictures(api, 1)?;
        // A playback decoder on several threads scales on as many where this libswscale can
        // (5.0 and later), into its own output frame, with the same pixels as one thread.
        let threaded = scale_flat_pictures(api, 4)?;
        check(
            threaded.threaded == api.threaded_scaling.is_some(),
            "threaded scaling was not used where this libswscale offers it",
        )?;
        check(!single.threaded, "one thread used the threaded scaler")?;
        check(
            threaded.pixels == single.pixels,
            "threaded scaling changed the pixels",
        )?;
        Ok(format!(
            "{} (threaded scaling: {})",
            api.versions,
            api.threaded_scaling.is_some()
        ))
    });
    match result {
        Ok(found) => eprintln!("distribution FFmpeg: {found}"),
        Err(error) if error.contains("no supported FFmpeg") => {
            eprintln!("skipped: no distribution FFmpeg installed ({error})")
        }
        Err(error) => panic!("{error}"),
    }
}

/// What converting flat limited and full range pictures on `threads` threads produced.
struct Scaled {
    /// The black (limited range) and dark grey (full range) RGBA pixels.
    pixels: [Vec<u8>; 2],
    /// Whether the slice-threaded scaler converted them.
    threaded: bool,
}

/// Convert a flat picture twice in the limited range and once in the full range with a
/// decoder of `threads` threads, checking that the scaler and the sent pixels are reused
/// until the range changes.
fn scale_flat_pictures(api: &'static Api, threads: usize) -> Result<Scaled, String> {
    // SAFETY: frames owned by the decoder, which frees them on drop; no codec is opened.
    let mut decoder = unsafe {
        Decoder {
            api,
            context: ptr::null_mut(),
            frame: (api.av_frame_alloc)(),
            earlier: (api.av_frame_alloc)(),
            packet: ptr::null_mut(),
            scaler: None,
            scaled: Vec::new(),
            spare: Vec::new(),
            threads,
        }
    };
    if decoder.frame.is_null() || decoder.earlier.is_null() {
        return Err("frame allocation failed".into());
    }
    let length = (LINE * EDGE) as usize + 64;
    // Luma 16, chroma neutral: black in the limited range, dark grey in the full range.
    let planes = [vec![16; length], vec![128; length], vec![128; length]];
    let bounds = OutputBounds {
        width: 64,
        height: 64,
    };
    let convert = |decoder: &mut Decoder, range| {
        // SAFETY: `planes` outlives the conversion.
        unsafe { flat(decoder, &planes, range) }?;
        let frame = decoder.frame;
        let pixels = decoder
            .convert(frame, bounds, 0)
            .map_err(|error| error.to_string())?;
        let context = decoder.scaler.as_ref().map(|scaler| scaler.context);
        Ok::<_, String>((pixels, context))
    };
    let (black, scaler) = convert(&mut decoder, LIMITED)?;
    check((black.width, black.height) == (16, 16), "not 16 x 16")?;
    check(
        black.rgba[0] <= 2,
        &format!("limited black is {:?}", &black.rgba[..4]),
    )?;
    let threaded = decoder
        .scaler
        .as_ref()
        .is_some_and(|scaler| !scaler.output.is_null());
    let black_pixels = black.rgba.clone();
    // The same picture again: the same scaler, and the sent pixels are reused.
    let address = black.rgba.as_ptr().addr();
    decoder.recycle(black.rgba);
    let (again, same) = convert(&mut decoder, LIMITED)?;
    check(
        same == scaler,
        "the scaler was made again for the same picture",
    )?;
    check(
        again.rgba.as_ptr().addr() == address,
        "the sent pixels were not reused",
    )?;
    // Only the range changes: the new range applies to this frame.
    let (grey, _) = convert(&mut decoder, FULL)?;
    check(
        grey.rgba[0] >= 16,
        &format!("full-range luma 16 is {:?}", &grey.rgba[..4]),
    )?;
    // SAFETY: the frame no longer points at `planes` once they are dropped.
    unsafe { set_field(decoder.frame, api.layout.frame_data, [ptr::null::<u8>(); 8]) };
    Ok(Scaled {
        pixels: [black_pixels, grey.rgba],
        threaded,
    })
}

fn check(condition: bool, message: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(message.to_owned())
    }
}
