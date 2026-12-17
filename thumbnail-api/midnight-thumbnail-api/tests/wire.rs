use midnight_thumbnail_api::*;
use std::io::Cursor;

#[test]
fn bounded_request_and_rgba_frame_round_trip() {
    let messages = [
        Message::Request(Request {
            id: 42,
            source_length: u64::MAX,
            width: 128,
            height: 96,
            frame: 3,
        }),
        Message::Read {
            offset: 700,
            length: MAX_READ_BYTES as u32,
        },
        Message::Data(vec![1, 2, 3]),
        Message::Frame(Frame {
            id: 42,
            width: 2,
            height: 1,
            frame: 3,
            rgba: vec![1; 8],
        }),
        Message::Failed,
    ];
    for message in messages {
        let mut bytes = Vec::new();
        write_message(&mut bytes, &message).unwrap();
        assert_eq!(read_message(&mut Cursor::new(bytes)).unwrap(), message);
    }
}

#[test]
fn malformed_frame_and_excessive_allocations_are_rejected() {
    for message in [
        Message::Frame(Frame {
            id: 1,
            width: 2,
            height: 2,
            frame: 0,
            rgba: vec![0; 15],
        }),
        Message::Request(Request {
            id: 1,
            source_length: 5,
            width: MAX_EDGE + 1,
            height: 1,
            frame: 0,
        }),
        Message::Request(Request {
            id: 1,
            source_length: 5,
            width: 1,
            height: 1,
            frame: MAX_ANIMATION_FRAMES,
        }),
        Message::Read {
            offset: u64::MAX,
            length: 1,
        },
        Message::Data(vec![0; MAX_READ_BYTES + 1]),
    ] {
        assert!(write_message(&mut Vec::new(), &message).is_err());
    }
    let mut corrupt = b"MTH1".to_vec();
    corrupt.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(read_message(&mut Cursor::new(corrupt)).is_err());
}

#[test]
fn every_truncation_is_rejected() {
    let mut bytes = Vec::new();
    write_message(
        &mut bytes,
        &Message::Request(Request {
            id: 9,
            source_length: 12,
            width: 4,
            height: 5,
            frame: 0,
        }),
    )
    .unwrap();
    for length in 0..bytes.len() {
        assert!(read_message(&mut Cursor::new(&bytes[..length])).is_err());
    }
}

/// Records each write call; every call is accepted whole, so it counts `write_all` calls.
#[derive(Default)]
struct Writes(Vec<Vec<u8>>);
impl std::io::Write for Writes {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.push(bytes.to_vec());
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn fixed_fields_are_one_write_and_pixels_or_data_a_second_without_a_copy() {
    let rgba: Vec<u8> = (0..16).collect();
    let frame = Message::Frame(Frame {
        id: 7,
        width: 2,
        height: 2,
        frame: 1,
        rgba: rgba.clone(),
    });
    let mut writes = Writes::default();
    write_message(&mut writes, &frame).unwrap();
    assert_eq!(writes.0.len(), 2);
    assert_eq!(writes.0[0].len(), 8 + 18);
    assert_eq!(&writes.0[0][..4], b"MTH1");
    assert_eq!(writes.0[0][4..8], 34u32.to_le_bytes());
    assert_eq!(writes.0[1], rgba);
    let mut bytes = Vec::new();
    write_message(&mut bytes, &frame).unwrap();
    assert_eq!(bytes, writes.0.concat());

    let mut writes = Writes::default();
    write_message(&mut writes, &Message::Data(vec![9; 5])).unwrap();
    assert_eq!(writes.0, [b"MTH1\x06\0\0\0\x03".to_vec(), vec![9; 5]]);
    for message in [
        Message::Data(Vec::new()),
        Message::Failed,
        Message::Read {
            offset: 1,
            length: 2,
        },
    ] {
        let mut writes = Writes::default();
        write_message(&mut writes, &message).unwrap();
        assert_eq!(writes.0.len(), 1, "{message:?}");
    }
}
