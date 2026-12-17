//! Authored Matroska with raw I420 video (8x8 unless crafted larger) and Opus audio of silent 20 ms CELT frames: no
//! downloaded media or external encoder. Both the bundled profile (raw video and Opus) and the
//! Linux platform decoders read it. Cues name the video key frames only, as muxers write them.

/// What the movie holds. Video runs from zero at `fps`; audio runs from zero for
/// `audio_millis` and may end long before the video.
pub struct Movie {
    pub video_frames: u32,
    pub fps: u32,
    /// Every this many video frames is a key frame (the first always is).
    pub key_frame_interval: u32,
    pub audio_millis: u32,
}

impl Movie {
    pub fn duration_millis(&self) -> u64 {
        u64::from(self.video_frames) * 1000 / u64::from(self.fps)
    }
}

/// Timestamps a damaged or hostile muxer may write, applied to an otherwise regular movie.
#[derive(Default)]
pub struct Crafted {
    /// These video frames keep their place in the file but carry a time this many
    /// milliseconds earlier: (frame index, milliseconds back).
    pub video_back: Vec<(u32, u16)>,
    /// One more cluster after the regular ones, at this time in milliseconds, with one second
    /// of audio.
    pub audio_cluster_at: Option<u64>,
    /// Leave out the segment's duration.
    pub no_duration: bool,
    /// The picture's width and height in pixels, even; 8x8 when `None`.
    pub size: Option<(u16, u16)>,
}

impl Crafted {
    fn size(&self) -> (usize, usize) {
        let (width, height) = self.size.unwrap_or((WIDTH, HEIGHT));
        (usize::from(width), usize::from(height))
    }
}

/// A 20 ms stereo CELT frame that decodes to silence (TOC config 31, stereo, one frame).
const SILENT_OPUS: [u8; 3] = [0xfc, 0xff, 0xfe];
const WIDTH: u16 = 8;
const HEIGHT: u16 = 8;

fn size(length: usize) -> [u8; 8] {
    // An eight-byte EBML length: marker 0x01, then seven big-endian bytes.
    let mut bytes = (length as u64).to_be_bytes();
    bytes[0] = 0x01;
    bytes
}

fn element(id: &[u8], body: &[u8]) -> Vec<u8> {
    let mut bytes = id.to_vec();
    bytes.extend_from_slice(&size(body.len()));
    bytes.extend_from_slice(body);
    bytes
}

fn uint(id: &[u8], value: u64) -> Vec<u8> {
    // Always eight bytes, so a cue's size does not depend on the position it names.
    element(id, &value.to_be_bytes())
}

fn float(id: &[u8], value: f64) -> Vec<u8> {
    element(id, &value.to_be_bytes())
}

/// Each frame has its own luma, so a test can tell frames apart by their pixels.
fn video_frame(index: u32, (width, height): (usize, usize)) -> Vec<u8> {
    let luma = (index % 200) as u8 + 16;
    let mut frame = vec![luma; width * height];
    frame.resize(frame.len() * 3 / 2, 128);
    frame
}

fn simple_block(track: u8, relative_millis: i16, key: bool, data: &[u8]) -> Vec<u8> {
    let mut body = vec![0x80 | track];
    body.extend_from_slice(&relative_millis.to_be_bytes());
    body.push(if key { 0x80 } else { 0 });
    body.extend_from_slice(data);
    element(&[0xa3], &body)
}

fn header() -> Vec<u8> {
    let body = [
        uint(&[0x42, 0x86], 1),
        uint(&[0x42, 0xf7], 1),
        uint(&[0x42, 0xf2], 4),
        uint(&[0x42, 0xf3], 8),
        element(&[0x42, 0x82], b"matroska"),
        uint(&[0x42, 0x87], 4),
        uint(&[0x42, 0x85], 2),
    ]
    .concat();
    element(&[0x1a, 0x45, 0xdf, 0xa3], &body)
}

fn tracks(movie: &Movie, (width, height): (usize, usize)) -> Vec<u8> {
    let video = [
        uint(&[0xd7], 1),
        uint(&[0x73, 0xc5], 1),
        uint(&[0x83], 1),
        uint(&[0x9c], 0),
        element(&[0x86], b"V_UNCOMPRESSED"),
        uint(&[0x23, 0xe3, 0x83], 1_000_000_000 / u64::from(movie.fps)),
        element(
            &[0xe0],
            &[
                uint(&[0xb0], width as u64),
                uint(&[0xba], height as u64),
                element(&[0x2e, 0xb5, 0x24], b"I420"),
            ]
            .concat(),
        ),
    ]
    .concat();
    let mut opus_head = b"OpusHead".to_vec();
    opus_head.extend_from_slice(&[1, 2, 0, 0]);
    opus_head.extend_from_slice(&48_000u32.to_le_bytes());
    opus_head.extend_from_slice(&[0, 0, 0]);
    let audio = [
        uint(&[0xd7], 2),
        uint(&[0x73, 0xc5], 2),
        uint(&[0x83], 2),
        uint(&[0x9c], 0),
        element(&[0x86], b"A_OPUS"),
        element(&[0x63, 0xa2], &opus_head),
        element(
            &[0xe1],
            &[float(&[0xb5], 48_000.0), uint(&[0x9f], 2)].concat(),
        ),
    ]
    .concat();
    let mut entries = element(&[0xae], &video);
    if movie.audio_millis > 0 {
        entries.extend_from_slice(&element(&[0xae], &audio));
    }
    element(&[0x16, 0x54, 0xae, 0x6b], &entries)
}

/// One cluster per second; returns the clusters and each video key frame's time and cluster
/// offset (from the first cluster).
fn clusters(movie: &Movie, crafted: &Crafted) -> (Vec<u8>, Vec<(u64, u64)>) {
    let mut bytes = Vec::new();
    let mut keys = Vec::new();
    let mut frame = 0u32;
    let mut audio = 0u32;
    let seconds = movie.duration_millis().div_ceil(1000);
    for second in 0..seconds {
        let start = second * 1000;
        let end = start + 1000;
        let mut body = uint(&[0xe7], start);
        loop {
            let video_time = u64::from(frame) * 1000 / u64::from(movie.fps);
            let audio_time = u64::from(audio) * 20;
            let video_next = frame < movie.video_frames && video_time < end;
            let audio_next = audio_time < u64::from(movie.audio_millis) && audio_time < end;
            if video_next && (!audio_next || video_time <= audio_time) {
                let key = frame.is_multiple_of(movie.key_frame_interval);
                if key {
                    keys.push((video_time, bytes.len() as u64));
                }
                let back = crafted
                    .video_back
                    .iter()
                    .find(|(index, _)| *index == frame)
                    .map_or(0, |(_, back)| i64::from(*back));
                let relative = i16::try_from(video_time as i64 - start as i64 - back)
                    .expect("block time within its cluster's range");
                body.extend_from_slice(&simple_block(
                    1,
                    relative,
                    key,
                    &video_frame(frame, crafted.size()),
                ));
                frame += 1;
            } else if audio_next {
                let relative = (audio_time - start) as i16;
                body.extend_from_slice(&simple_block(2, relative, true, &SILENT_OPUS));
                audio += 1;
            } else {
                break;
            }
        }
        bytes.extend_from_slice(&element(&[0x1f, 0x43, 0xb6, 0x75], &body));
    }
    if let Some(at) = crafted.audio_cluster_at {
        let mut body = uint(&[0xe7], at);
        for block in 0..50 {
            body.extend_from_slice(&simple_block(2, block * 20, true, &SILENT_OPUS));
        }
        bytes.extend_from_slice(&element(&[0x1f, 0x43, 0xb6, 0x75], &body));
    }
    (bytes, keys)
}

fn cues(keys: &[(u64, u64)], first_cluster: u64) -> Vec<u8> {
    let points: Vec<u8> = keys
        .iter()
        .flat_map(|(time, offset)| {
            let position = [uint(&[0xf7], 1), uint(&[0xf1], first_cluster + offset)].concat();
            element(
                &[0xbb],
                &[uint(&[0xb3], *time), element(&[0xb7], &position)].concat(),
            )
        })
        .collect();
    element(&[0x1c, 0x53, 0xbb, 0x6b], &points)
}

/// The authored file: header, then a segment of info, tracks, cues (before the clusters, so a
/// reader that only streams forward has them) and the clusters.
pub fn movie(movie: &Movie) -> Vec<u8> {
    crafted(movie, &Crafted::default())
}

/// `movie` with crafted timestamps.
pub fn crafted(movie: &Movie, crafted: &Crafted) -> Vec<u8> {
    let mut info = uint(&[0x2a, 0xd7, 0xb1], 1_000_000);
    if !crafted.no_duration {
        info.extend_from_slice(&float(&[0x44, 0x89], movie.duration_millis() as f64));
    }
    info.extend_from_slice(&element(&[0x4d, 0x80], b"midnight-test"));
    info.extend_from_slice(&element(&[0x57, 0x41], b"midnight-test"));
    let info = element(&[0x15, 0x49, 0xa9, 0x66], &info);
    let tracks = tracks(movie, crafted.size());
    let (clusters, keys) = clusters(movie, crafted);
    // Cue sizes do not depend on the positions they hold.
    let before = (info.len() + tracks.len() + cues(&keys, 0).len()) as u64;
    let segment = [info, tracks, cues(&keys, before), clusters].concat();
    [header(), element(&[0x18, 0x53, 0x80, 0x67], &segment)].concat()
}
