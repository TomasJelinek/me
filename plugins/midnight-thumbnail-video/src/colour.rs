//! The colour tables and the frame type every decoder family shares.
use std::sync::OnceLock;

/// One oriented sRGB RGBA frame of a decoder family. The Media Foundation helpers convert
/// into an allocation they reuse instead.
#[cfg(any(
    feature = "bundled",
    all(feature = "system", target_os = "linux"),
    test
))]
pub(crate) struct Pixels {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
}

/// Whether a picture's colour is shown without gamut or tone mapping, by its
/// AVColorPrimaries and AVColorTransferCharacteristic (ISO/IEC 23091-2) code points.
/// Primaries: BT.709 (1), unspecified (2) and the SD gamuts BT.470BG (5) and SMPTE 170M (6),
/// which differ only slightly from BT.709. Transfers: BT.709/unspecified/BT.601 and sRGB,
/// plus the BT.470M/BG tags (4, 5) that PAL and NTSC-M SD streams carry for the same BT.601
/// camera curve and that are decoded like it. Wide-gamut and HDR input waits for a reviewed
/// tone mapper. The FFmpeg families and GStreamer decide with this.
#[cfg(any(feature = "bundled", all(feature = "system", target_os = "linux")))]
pub(crate) fn displayable(primaries: i32, transfer: i32) -> bool {
    matches!(primaries, 1 | 2 | 5 | 6) && matches!(transfer, 1 | 2 | 4 | 5 | 6 | 13)
}

/// Each 8-bit value unchanged: the table of a frame without a transfer to decode.
pub(crate) const IDENTITY: [u8; 256] = {
    let mut table = [0; 256];
    let mut value = 0;
    while value < 256 {
        table[value] = value as u8;
        value += 1;
    }
    table
};

/// The BT.709/BT.601 camera transfer decoded and re-encoded as sRGB, for each 8-bit value.
pub(crate) fn transfer_709() -> &'static [u8; 256] {
    static TABLE: OnceLock<[u8; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|value| {
            let encoded = value as f64 / 255.0;
            let linear = if encoded < 0.081 {
                encoded / 4.5
            } else {
                ((encoded + 0.099) / 1.099).powf(1.0 / 0.45)
            };
            let srgb = if linear <= 0.0031308 {
                linear * 12.92
            } else {
                1.055 * linear.powf(1.0 / 2.4) - 0.055
            };
            (srgb * 255.0).round().clamp(0.0, 255.0) as u8
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_transfer_table_is_monotonic_and_keeps_black_and_white() {
        let table = transfer_709();
        assert_eq!((table[0], table[255]), (0, 255));
        assert!(table.windows(2).all(|pair| pair[0] <= pair[1]));
        assert_eq!(IDENTITY[200], 200);
    }

    #[cfg(any(feature = "bundled", all(feature = "system", target_os = "linux")))]
    #[test]
    fn sd_tagged_streams_are_displayable_but_wide_gamut_and_hdr_are_not() {
        // The full BT.601 triplet that ffmpeg/libvpx write for smpte170m sources.
        assert!(displayable(6, 6));
        assert!(displayable(5, 6));
        assert!(displayable(1, 1) && displayable(2, 13));
        // DVD-PAL and NTSC-M transcodes that keep their BT.470BG/M transfer tags.
        assert!(displayable(5, 5) && displayable(6, 4));
        // BT.2020 gamut, linear light, PQ and HLG transfers.
        assert!(!displayable(9, 1));
        assert!(!displayable(1, 8));
        assert!(!displayable(1, 16));
        assert!(!displayable(9, 18));
    }
}
