use crate::*;
use std::io::{Cursor, Read, Write};

/// The u32 frame length in front of each frame. The writer builds it in the same buffer,
/// so a frame is one write.
const LENGTH_PREFIX: usize = 4;

fn validate_link(protocol: Protocol, node: &Node) -> io::Result<()> {
    if node.kind == Kind::SymbolicLink
        && (protocol != Protocol::V6
            || !matches!(node.size, Some(1..=MAX_LINK_TARGET))
            || node.readable
            || node.unreadable != Some(Unreadable::Link))
    {
        return Err(invalid());
    }
    Ok(())
}

pub fn write_message(writer: &mut impl Write, message: &Message) -> io::Result<()> {
    write_message_with_protocol(writer, Protocol::V1, message)
}

pub fn write_message_with_protocol(
    writer: &mut impl Write,
    protocol: Protocol,
    message: &Message,
) -> io::Result<()> {
    if protocol.supports_staging() {
        streaming::validate(message)?;
    } else if streaming::tag(message).is_some() {
        return Err(invalid());
    }
    if protocol.supports_passwords() {
        passwords::validate(message)?;
    } else if passwords::needs_v4(message) {
        return Err(invalid());
    }
    // A frame that carries a password is zeroized once written, or on any failure. Its
    // buffer is reserved up front, so it is not reallocated (and a copy left behind).
    let mut frame = passwords::Frame {
        bytes: Vec::with_capacity(capacity(message)),
        secret: matches!(message, Message::Unlock { .. }),
    };
    let data = &mut frame.bytes;
    data.extend([0; LENGTH_PREFIX]);
    data.extend((protocol as u16).to_le_bytes());
    let tag: u8 = match message {
        Message::Open { .. } => 1,
        Message::Opened { .. } => 2,
        Message::List { .. } => 3,
        Message::Entries { .. } => 4,
        Message::Read { .. } => 5,
        Message::Content { .. } => 6,
        Message::SourceRead { .. } => 7,
        Message::SourceData { .. } => 8,
        Message::Failed { .. } => 9,
        Message::Close { .. } => 10,
        other => streaming::tag(other)
            .or_else(|| passwords::tag(other))
            .ok_or_else(invalid)?,
    };
    data.push(tag);
    put64(data, message.request());
    match message {
        Message::Open { format, length, .. } => {
            data.push(*format as u8);
            put64(data, *length);
        }
        Message::Opened { root, .. } => put64(data, *root),
        Message::List {
            directory, after, ..
        } => {
            put64(data, *directory);
            put64(data, *after);
        }
        Message::Entries { entries, more, .. } => {
            if entries.len() > MAX_BATCH {
                return Err(invalid());
            }
            data.extend((entries.len() as u32).to_le_bytes());
            for node in entries {
                validate_link(protocol, node)?;
                put64(data, node.id);
                put64(data, node.parent);
                bytes(data, &node.name, MAX_NAME)?;
                bytes(data, node.display.as_bytes(), MAX_NAME)?;
                data.push(node.kind as u8);
                data.push(u8::from(node.size.is_some()));
                if let Some(size) = node.size {
                    put64(data, size);
                }
                data.push(u8::from(node.readable));
                if protocol.supports_staging() {
                    timestamp::write(data, node.modified)?;
                }
                if protocol.supports_passwords() {
                    passwords::write_node(data, node)?;
                }
                if protocol.supports_attributes() {
                    data.push(u8::from(node.attributes.unix_mode.is_some()));
                    if let Some(mode) = node.attributes.unix_mode {
                        if mode & !protocol.unix_mode_mask(node.kind) != 0 {
                            return Err(invalid());
                        }
                        data.extend(mode.to_le_bytes());
                    }
                    data.push(u8::from(node.attributes.windows.is_some()));
                    if let Some(attributes) = node.attributes.windows {
                        data.extend(attributes.to_le_bytes());
                    }
                }
            }
            data.push(u8::from(*more));
        }
        Message::Read {
            entry,
            offset,
            length,
            ..
        } => {
            put64(data, *entry);
            put64(data, *offset);
            read_len(data, *length)?;
        }
        Message::Content {
            bytes: value, eof, ..
        } => {
            bytes(data, value, MAX_READ as usize)?;
            data.push(u8::from(*eof));
        }
        Message::SourceRead { offset, length, .. } => {
            put64(data, *offset);
            read_len(data, *length)?;
        }
        Message::SourceData { bytes: value, .. } => bytes(data, value, MAX_READ as usize)?,
        Message::Failed { code, message, .. } => {
            data.push(*code as u8);
            bytes(data, message.as_bytes(), 4096)?;
        }
        Message::Close { .. } => {}
        other if passwords::tag(other).is_some() => passwords::write(data, other)?,
        other => streaming::write(data, other)?,
    }
    let length = data.len() - LENGTH_PREFIX;
    if length > MAX_FRAME {
        return Err(invalid());
    }
    data[..LENGTH_PREFIX].copy_from_slice(&(length as u32).to_le_bytes());
    writer.write_all(data)?;
    writer.flush()
}

/// The bytes a frame of `message` needs with its length prefix: exact for the bulk byte
/// messages, an upper estimate for listings, at most one frame.
fn capacity(message: &Message) -> usize {
    // Length prefix, protocol, tag, request ID and at most 41 bytes of fixed fields.
    const FIXED: usize = LENGTH_PREFIX + 2 + 1 + 8 + 41;
    let variable = match message {
        Message::Content { bytes, .. }
        | Message::SourceData { bytes, .. }
        | Message::StageAppend { bytes, .. }
        | Message::SpoolData { bytes, .. } => bytes.len(),
        Message::Entries { entries, .. } => entries
            .iter()
            .map(|node| {
                let method = match &node.unreadable {
                    Some(Unreadable::Compression(name)) => name.len(),
                    _ => 0,
                };
                // IDs, lengths, kind, size, flags, timestamp, encryption information and attributes.
                64 + node.name.len() + node.display.len() + method
            })
            .fold(0, usize::saturating_add),
        Message::Failed { message, .. } => message.len(),
        Message::Unlock { password, .. } => password.as_bytes().len(),
        _ => 0,
    };
    FIXED
        .saturating_add(variable)
        .min(LENGTH_PREFIX + MAX_FRAME)
}

pub fn read_message(reader: &mut impl Read) -> io::Result<Message> {
    read_message_with_protocol(reader, Protocol::V1)
}

pub fn read_message_with_protocol(
    reader: &mut impl Read,
    protocol: Protocol,
) -> io::Result<Message> {
    let length = u32le(reader)? as usize;
    if length > MAX_FRAME {
        return Err(invalid());
    }
    // A frame that carries a password (`Unlock`) is zeroized once decoded or refused, also
    // under a protocol before 4, which refuses its tag. It is read into a zero-filled buffer:
    // filling spare capacity instead needs unsafe code or `read_to_end`, which may pass a
    // short frame through a stack buffer of its own that nothing wipes.
    let mut frame = passwords::Frame {
        bytes: vec![0; length],
        secret: true,
    };
    reader.read_exact(&mut frame.bytes)?;
    frame.secret = carries_password(&frame.bytes);
    let mut data = Cursor::new(frame.bytes.as_slice());
    let mut version = [0; 2];
    data.read_exact(&mut version)?;
    if u16::from_le_bytes(version) != protocol as u16 {
        return Err(invalid());
    }
    let tag = byte(&mut data)?;
    let request = u64le(&mut data)?;
    let message = match tag {
        1 => Message::Open {
            request,
            format: match byte(&mut data)? {
                1 => Format::Zip,
                2 => Format::Tar,
                3 => Format::Gzip,
                4 => Format::TarGzip,
                5 => Format::SevenZip,
                6 => Format::Xz,
                7 => Format::TarXz,
                8 => Format::Bzip2,
                9 => Format::TarBzip2,
                10 => Format::Zstd,
                11 => Format::TarZstd,
                _ => return Err(invalid()),
            },
            length: u64le(&mut data)?,
        },
        2 => Message::Opened {
            request,
            root: u64le(&mut data)?,
        },
        3 => Message::List {
            request,
            directory: u64le(&mut data)?,
            after: u64le(&mut data)?,
        },
        4 => {
            let count = u32le(&mut data)? as usize;
            if count > MAX_BATCH {
                return Err(invalid());
            }
            let mut entries = Vec::with_capacity(count);
            for _ in 0..count {
                let mut node = Node {
                    id: u64le(&mut data)?,
                    parent: u64le(&mut data)?,
                    name: blob(&mut data, MAX_NAME)?,
                    display: string(&mut data, MAX_NAME)?,
                    kind: match byte(&mut data)? {
                        1 => Kind::Directory,
                        2 => Kind::File,
                        3 => Kind::Link,
                        4 => Kind::Other,
                        5 => Kind::SymbolicLink,
                        _ => return Err(invalid()),
                    },
                    size: if boolean(&mut data)? {
                        Some(u64le(&mut data)?)
                    } else {
                        None
                    },
                    readable: boolean(&mut data)?,
                    modified: if protocol.supports_staging() {
                        timestamp::read(&mut data)?
                    } else {
                        None
                    },
                    encryption: Encryption::None,
                    contains_encrypted: false,
                    unreadable: None,
                    attributes: Attributes::default(),
                };
                if protocol.supports_passwords() {
                    passwords::read_node(&mut data, &mut node)?;
                }
                if protocol.supports_attributes() {
                    if boolean(&mut data)? {
                        let mut bytes = [0; 2];
                        data.read_exact(&mut bytes)?;
                        let mode = u16::from_le_bytes(bytes);
                        if mode & !protocol.unix_mode_mask(node.kind) != 0 {
                            return Err(invalid());
                        }
                        node.attributes.unix_mode = Some(mode);
                    }
                    if boolean(&mut data)? {
                        node.attributes.windows = Some(u32le(&mut data)?);
                    }
                }
                validate_link(protocol, &node)?;
                entries.push(node);
            }
            Message::Entries {
                request,
                entries,
                more: boolean(&mut data)?,
            }
        }
        5 => Message::Read {
            request,
            entry: u64le(&mut data)?,
            offset: u64le(&mut data)?,
            length: bounded_len(&mut data)?,
        },
        6 => Message::Content {
            request,
            bytes: blob(&mut data, MAX_READ as usize)?,
            eof: boolean(&mut data)?,
        },
        7 => Message::SourceRead {
            request,
            offset: u64le(&mut data)?,
            length: bounded_len(&mut data)?,
        },
        8 => Message::SourceData {
            request,
            bytes: blob(&mut data, MAX_READ as usize)?,
        },
        9 => Message::Failed {
            request,
            code: match byte(&mut data)? {
                1 => ErrorCode::Invalid,
                2 => ErrorCode::Unsupported,
                3 => ErrorCode::Limit,
                4 => ErrorCode::Cancelled,
                5 => ErrorCode::SourceChanged,
                6 => ErrorCode::NotFound,
                7 => ErrorCode::ReadOnly,
                8 => ErrorCode::Corrupt,
                9 => ErrorCode::Io,
                10 if protocol.supports_passwords() => ErrorCode::PasswordRequired,
                11 if protocol.supports_passwords() => ErrorCode::WrongPassword,
                _ => return Err(invalid()),
            },
            message: string(&mut data, 4096)?,
        },
        10 => Message::Close { request },
        11..=21 if protocol.supports_staging() => streaming::read(tag, request, &mut data)?,
        22..=23 if protocol.supports_passwords() => passwords::read(tag, request, &mut data)?,
        _ => return Err(invalid()),
    };
    if data.position() != length as u64 {
        return Err(invalid());
    }
    if protocol.supports_staging() {
        streaming::validate(&message)?;
    }
    if protocol.supports_passwords() {
        passwords::validate(&message)?;
    }
    Ok(message)
}

/// Whether a frame (without its length) carries a password: an `Unlock`, whatever the
/// protocol, since a protocol before 4 refuses it only after reading it.
fn carries_password(frame: &[u8]) -> bool {
    frame.get(2) == Some(&passwords::UNLOCK)
}

pub(crate) fn put64(out: &mut Vec<u8>, n: u64) {
    out.extend(n.to_le_bytes());
}
pub(crate) fn read_len(out: &mut Vec<u8>, n: u32) -> io::Result<()> {
    if n == 0 || n > MAX_READ {
        return Err(invalid());
    }
    out.extend(n.to_le_bytes());
    Ok(())
}
/// Append a length-prefixed blob to `out`, a frame behind its length prefix.
pub(crate) fn bytes(out: &mut Vec<u8>, value: &[u8], limit: usize) -> io::Result<()> {
    if value.len() > limit
        || out
            .len()
            .checked_add(4)
            .and_then(|n| n.checked_add(value.len()))
            .is_none_or(|n| n > LENGTH_PREFIX + MAX_FRAME)
    {
        return Err(invalid());
    }
    out.extend((value.len() as u32).to_le_bytes());
    out.extend(value);
    Ok(())
}
pub(crate) fn byte(input: &mut impl Read) -> io::Result<u8> {
    let mut b = [0];
    input.read_exact(&mut b)?;
    Ok(b[0])
}
pub(crate) fn boolean(input: &mut impl Read) -> io::Result<bool> {
    match byte(input)? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(invalid()),
    }
}
fn u32le(input: &mut impl Read) -> io::Result<u32> {
    let mut b = [0; 4];
    input.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}
pub(crate) fn u64le(input: &mut impl Read) -> io::Result<u64> {
    let mut b = [0; 8];
    input.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}
pub(crate) fn bounded_len(input: &mut impl Read) -> io::Result<u32> {
    let n = u32le(input)?;
    if n == 0 || n > MAX_READ {
        return Err(invalid());
    }
    Ok(n)
}
pub(crate) fn blob(input: &mut Cursor<&[u8]>, max: usize) -> io::Result<Vec<u8>> {
    let n = u32le(input)? as usize;
    if n > max
        || n > input
            .get_ref()
            .len()
            .saturating_sub(input.position() as usize)
    {
        return Err(invalid());
    }
    // One copy out of the frame, without zero-filling the new buffer first.
    let start = input.position() as usize;
    let data = input.get_ref()[start..start + n].to_vec();
    input.set_position((start + n) as u64);
    Ok(data)
}
fn string(input: &mut Cursor<&[u8]>, max: usize) -> io::Result<String> {
    String::from_utf8(blob(input, max)?).map_err(|_| invalid())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records each write call; every call is accepted whole, so it counts `write_all` calls.
    #[derive(Default)]
    struct Writes(Vec<Vec<u8>>);
    impl Write for Writes {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.push(bytes.to_vec());
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_frame_is_one_write_into_a_buffer_reserved_up_front() {
        let message = Message::StageAppend {
            request: 3,
            stage: 4,
            offset: 5,
            bytes: vec![7; MAX_READ as usize],
        };
        assert_eq!(capacity(&message), 4 + 2 + 1 + 8 + 41 + MAX_READ as usize);
        let mut writes = Writes::default();
        write_message_with_protocol(&mut writes, Protocol::V2, &message).unwrap();
        assert_eq!(writes.0.len(), 1);
        let frame = &writes.0[0];
        assert!(frame.len() <= capacity(&message));
        assert_eq!(frame[..4], ((frame.len() - 4) as u32).to_le_bytes());
        let decoded = read_message_with_protocol(&mut frame.as_slice(), Protocol::V2).unwrap();
        assert_eq!(decoded, message);
    }

    #[test]
    fn an_unlock_frame_is_secret_under_every_protocol() {
        let mut bytes = Vec::new();
        let unlock = Message::Unlock {
            request: 1,
            password: Password::new(b"secret".to_vec()),
        };
        write_message_with_protocol(&mut bytes, Protocol::V4, &unlock).unwrap();
        assert!(carries_password(&bytes[4..]));
        for protocol in [Protocol::V1, Protocol::V2, Protocol::V3] {
            // The protocol's version differs, but the tag alone makes the frame secret.
            let mut frame = bytes[4..].to_vec();
            frame[..2].copy_from_slice(&(protocol as u16).to_le_bytes());
            assert!(carries_password(&frame));
            let mut framed = bytes[..4].to_vec();
            framed.extend(frame);
            assert!(read_message_with_protocol(&mut framed.as_slice(), protocol).is_err());
        }
        assert!(!carries_password(&[4, 0, 5]));
        assert!(!carries_password(&[4, 0]));
    }
}
