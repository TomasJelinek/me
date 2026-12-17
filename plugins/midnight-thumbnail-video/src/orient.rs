//! The last step the FFmpeg and GStreamer families share: scaled RGBA rows turned upright into
//! a tight sRGB RGBA frame, with the BT.709 camera transfer decoded to sRGB when asked. It runs
//! once per played frame, so an unturned frame goes row by row without per-pixel placement. The
//! Media Foundation helpers convert and turn their pictures themselves (`colour` only).
use crate::{
    colour::{IDENTITY, Pixels, transfer_709},
    media::output_length,
};
use std::io;

/// What a frame's fourth byte holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Alpha {
    /// The scaler's alpha, kept.
    Source,
    /// Undefined (an `x` byte): the frame is opaque. Only the Linux platform helpers have it.
    #[cfg_attr(
        not(all(feature = "system", target_os = "linux")),
        allow(
            dead_code,
            reason = "only the Linux platform helpers' formats lack alpha"
        )
    )]
    Opaque,
}

/// Scaled RGBA rows: `width` x `height` pixels in rows of `stride` bytes.
#[derive(Clone, Copy)]
pub(crate) struct Scaled<'a> {
    pub(crate) rows: &'a [u8],
    pub(crate) stride: usize,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// Turn `scaled` (rows of `stride` bytes, `width` x `height` RGBA) clockwise by `rotation`
/// (90, 180 or 270; anything else leaves it upright) into a new tight buffer, decoding the
/// BT.709 transfer to sRGB when asked. The Linux platform helpers use `orient_into`.
#[cfg(any(feature = "bundled", test))]
pub(crate) fn orient(
    scaled: &[u8],
    stride: usize,
    width: u32,
    height: u32,
    rotation: i32,
    transfer_709: bool,
    alpha: Alpha,
) -> io::Result<Pixels> {
    let scaled = Scaled {
        rows: scaled,
        stride,
        width,
        height,
    };
    orient_into(scaled, rotation, transfer_709, alpha, Vec::new())
}

/// `orient` into `rgba`, an earlier frame's allocation: a buffer of the frame's length is
/// reused as it is (every byte is written), any other is resized.
pub(crate) fn orient_into(
    scaled: Scaled<'_>,
    rotation: i32,
    transfer_709: bool,
    alpha: Alpha,
    mut rgba: Vec<u8>,
) -> io::Result<Pixels> {
    let Scaled {
        rows: scaled,
        stride,
        width,
        height,
    } = scaled;
    let (output_width, output_height) = if matches!(rotation, 90 | 270) {
        (height, width)
    } else {
        (width, height)
    };
    let length = output_length(output_width, output_height)?;
    let (width, height) = (width as usize, height as usize);
    if stride < width * 4 || scaled.len() < stride * (height - 1) + width * 4 {
        return Err(io::Error::other("Invalid scaled video stride"));
    }
    if rgba.len() != length {
        rgba.clear();
        rgba.resize(length, 0);
    }
    let table = if transfer_709 {
        self::transfer_709()
    } else {
        &IDENTITY
    };
    let pixel = |source: &[u8; 4]| {
        [
            table[usize::from(source[0])],
            table[usize::from(source[1])],
            table[usize::from(source[2])],
            if alpha == Alpha::Source {
                source[3]
            } else {
                255
            },
        ]
    };
    for y in 0..height {
        let row = scaled[y * stride..y * stride + width * 4]
            .as_chunks::<4>()
            .0;
        if !matches!(rotation, 90 | 180 | 270) {
            let target = rgba[y * width * 4..(y + 1) * width * 4]
                .as_chunks_mut::<4>()
                .0;
            for (target, source) in target.iter_mut().zip(row) {
                *target = pixel(source);
            }
            continue;
        }
        for (x, source) in row.iter().enumerate() {
            let (out_x, out_y) = match rotation {
                90 => (height - y - 1, x),
                180 => (width - x - 1, height - y - 1),
                _ => (y, width - x - 1),
            };
            let target = (out_y * output_width as usize + out_x) * 4;
            rgba[target..target + 4].copy_from_slice(&pixel(source));
        }
    }
    Ok(Pixels {
        width: output_width,
        height: output_height,
        rgba,
    })
}

/// The clockwise turn, in whole degrees from 0 to 359, that a display matrix (FFmpeg's nine
/// integers: 16.16 fixed point, the last column 2.30) shows a picture at. `angle` gives the
/// matrix's counterclockwise angle in degrees (`av_display_rotation_get`); it is asked only
/// for a matrix that is a pure rotation with uniform scaling. Perspective, reflections and
/// nonuniform scaling are refused rather than silently ignored, as is an angle that is not
/// a whole number of degrees. Both FFmpeg families turn their pictures with this.
pub(crate) fn display_rotation(
    matrix: &[i32; 9],
    angle: impl FnOnce(&[i32; 9]) -> f64,
) -> io::Result<i32> {
    let [a, b, c, d] = [matrix[0], matrix[1], matrix[3], matrix[4]].map(i128::from);
    let determinant = a * d - b * c;
    if matrix[2] != 0
        || matrix[5] != 0
        || matrix[8] != 1 << 30
        || determinant <= 0
        || a * a + b * b != c * c + d * d
        || a * c + b * d != 0
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Unsupported video display transform",
        ));
    }
    let angle = -angle(matrix);
    if !angle.is_finite() || (angle - angle.round()).abs() > 0.01 {
        return Err(io::Error::other("Invalid video rotation"));
    }
    Ok((angle.round() as i32).rem_euclid(360))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_moves_pixels_clockwise_and_the_transfer_maps_to_srgb() {
        // 2x1: red, green.
        let scaled = [255, 0, 0, 0, 0, 255, 0, 0];
        let upright = orient(&scaled, 8, 2, 1, 0, false, Alpha::Opaque).unwrap();
        assert_eq!(upright.rgba, [255, 0, 0, 255, 0, 255, 0, 255]);
        let turned = orient(&scaled, 8, 2, 1, 90, false, Alpha::Opaque).unwrap();
        assert_eq!((turned.width, turned.height), (1, 2));
        assert_eq!(turned.rgba, [255, 0, 0, 255, 0, 255, 0, 255]);
        let flipped = orient(&scaled, 8, 2, 1, 180, false, Alpha::Opaque).unwrap();
        assert_eq!(flipped.rgba, [0, 255, 0, 255, 255, 0, 0, 255]);
        let back = orient(&scaled, 8, 2, 1, 270, false, Alpha::Opaque).unwrap();
        assert_eq!(back.rgba, [0, 255, 0, 255, 255, 0, 0, 255]);
        let mid = orient(&[128, 128, 128, 0], 4, 1, 1, 0, true, Alpha::Opaque).unwrap();
        assert!(mid.rgba[0] > 128 && mid.rgba[0] == mid.rgba[1]);
        assert_eq!(
            orient(
                &[0, 0, 0, 0, 255, 255, 255, 0],
                8,
                2,
                1,
                0,
                true,
                Alpha::Opaque
            )
            .unwrap()
            .rgba,
            [0, 0, 0, 255, 255, 255, 255, 255]
        );
    }

    #[test]
    fn rows_beyond_the_picture_in_the_stride_are_skipped_and_source_alpha_can_be_kept() {
        // 2x2 with four padding bytes after each row, alpha 1 to 4.
        let scaled = [
            1, 1, 1, 1, 2, 2, 2, 2, 9, 9, 9, 9, //
            3, 3, 3, 3, 4, 4, 4, 4, 9, 9, 9, 9,
        ];
        let kept = orient(&scaled, 12, 2, 2, 0, false, Alpha::Source).unwrap();
        assert_eq!(kept.rgba, [1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4]);
        let turned = orient(&scaled, 12, 2, 2, 90, false, Alpha::Source).unwrap();
        assert_eq!(
            turned.rgba,
            [3, 3, 3, 3, 1, 1, 1, 1, 4, 4, 4, 4, 2, 2, 2, 2]
        );
        assert!(orient(&scaled[..19], 12, 2, 2, 0, false, Alpha::Source).is_err());
        assert!(orient(&scaled, 4, 2, 2, 0, false, Alpha::Source).is_err());
    }

    #[test]
    fn a_reused_buffer_of_the_frames_length_is_overwritten_and_another_is_resized() {
        let scaled = Scaled {
            rows: &[1, 2, 3, 4, 5, 6, 7, 8],
            stride: 8,
            width: 2,
            height: 1,
        };
        let earlier = vec![9; 8];
        let address = earlier.as_ptr().addr();
        let reused = orient_into(scaled, 90, false, Alpha::Source, earlier).unwrap();
        assert_eq!(reused.rgba.as_ptr().addr(), address);
        assert_eq!(reused.rgba, [1, 2, 3, 4, 5, 6, 7, 8]);
        for other in [Vec::new(), vec![9; 3], vec![9; 64]] {
            let pixels = orient_into(scaled, 0, false, Alpha::Opaque, other).unwrap();
            assert_eq!(pixels.rgba, [1, 2, 3, 255, 5, 6, 7, 255]);
        }
    }

    /// FFmpeg's matrix for a counterclockwise turn of `degrees` (a quarter turn or none), at
    /// `scale` times unity.
    fn matrix(degrees: i32, scale: i32) -> [i32; 9] {
        let unit = 65536 * scale;
        let (cos, sin) = match degrees.rem_euclid(360) {
            0 => (unit, 0),
            90 => (0, unit),
            180 => (-unit, 0),
            _ => (0, -unit),
        };
        [cos, -sin, 0, sin, cos, 0, 0, 0, 1 << 30]
    }

    #[test]
    fn display_matrices_turn_clockwise_by_whole_degrees() {
        for (degrees, clockwise) in [(0, 0), (90, 270), (180, 180), (270, 90)] {
            let turn = display_rotation(&matrix(degrees, 1), |_| f64::from(degrees)).unwrap();
            assert_eq!(turn, clockwise, "{degrees}");
        }
        // Uniform scaling is a turn too; a nearly whole angle rounds.
        assert_eq!(display_rotation(&matrix(90, 2), |_| 90.004).unwrap(), 270);
        for angle in [45.5, f64::NAN] {
            let error = display_rotation(&matrix(0, 1), |_| angle).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::Other, "{angle}");
        }
    }

    #[test]
    fn reflections_perspective_and_nonuniform_scaling_are_refused_before_the_angle() {
        let changed = |index: usize, value: i32| {
            let mut changed = matrix(0, 1);
            changed[index] = value;
            changed
        };
        // Mirrored, perspective, stretched and sheared.
        for refused in [
            changed(0, -65536),
            changed(2, 1),
            changed(4, 2 * 65536),
            changed(1, 65536),
        ] {
            let error = display_rotation(&refused, |_| panic!("angle asked")).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::Unsupported, "{refused:?}");
        }
    }
}
