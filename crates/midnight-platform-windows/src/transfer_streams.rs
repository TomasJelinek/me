//! Named data streams (alternate data streams) of a copied file. A copy reads the
//! source's named streams, writes them beside the stage's data and reads them back
//! (`VerifiedFileCopy`), so that a Move may remove a source whose streams the copy
//! carries: a downloaded file's `:Zone.Identifier:$DATA` above all, which Windows reads
//! as the file's origin. A Move removes such a source only while its named streams are
//! exactly those the copy carried (`Copied`, checked by `transfer_finalize`).
use super::*;
use midnight_core::TransferNamedStream;
use std::{
    ffi::OsStr,
    io::{Read, Write},
    mem::offset_of,
    os::windows::io::AsRawHandle,
    sync::Mutex,
};
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OVERWRITE_IF,
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_BAD_LENGTH, ERROR_BUFFER_OVERFLOW, ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA,
    },
    Storage::FileSystem::{FILE_STREAM_INFO, FileStreamInfo},
};

/// At most this many named streams, and this many bytes in all of them, are carried.
/// A source with more keeps them: Copy leaves them behind, and Move keeps the source.
const MAX_STREAMS: usize = 64;
const MAX_STREAM_BYTES: u64 = 16 * 1024 * 1024;
/// The unnamed stream: the file's ordinary contents.
pub(super) const DATA: &str = "::$DATA";

/// One data stream from a `FILE_STREAM_INFO` list.
pub(super) struct Info {
    pub name: String,
    pub size: u64,
}

/// Every data stream of `file`, its unnamed `::$DATA` included. The native error when
/// the list cannot be read (`ERROR_HANDLE_EOF` for a folder without streams).
pub(super) fn list(file: &File) -> io::Result<Vec<Info>> {
    // Most files have only the unnamed stream and perhaps a download marker.
    // A longer list gets a fresh query at the full limit, never a partial parse.
    match query(file, &mut [0; 1024 / 8]) {
        Err(error)
            if error.raw_os_error().is_some_and(|code| {
                matches!(
                    code as u32,
                    ERROR_MORE_DATA
                        | ERROR_INSUFFICIENT_BUFFER
                        | ERROR_BUFFER_OVERFLOW
                        | ERROR_BAD_LENGTH
                )
            }) =>
        {
            query(file, &mut vec![0; 64 * 1024 / 8])
        }
        result => result,
    }
}

fn query(file: &File, storage: &mut [u64]) -> io::Result<Vec<Info>> {
    let length = std::mem::size_of_val(storage);
    // SAFETY: live handle and an aligned, writable buffer of the stated size.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileStreamInfo,
            storage.as_mut_ptr().cast(),
            length as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the byte view covers exactly the initialized, aligned allocation.
    let bytes = unsafe { std::slice::from_raw_parts(storage.as_ptr().cast::<u8>(), length) };
    parse(bytes)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid native stream list"))
}

/// The streams of a `FILE_STREAM_INFO` list; None when an entry does not fit the buffer
/// or the chain does not move forward.
fn parse(buffer: &[u8]) -> Option<Vec<Info>> {
    let start = offset_of!(FILE_STREAM_INFO, StreamName);
    let size_at = offset_of!(FILE_STREAM_INFO, StreamSize);
    let mut streams = Vec::new();
    let mut offset = 0_usize;
    loop {
        let header = buffer.get(offset..offset.checked_add(start)?)?;
        let next = u32::from_ne_bytes(header[0..4].try_into().ok()?) as usize;
        let length = u32::from_ne_bytes(header[4..8].try_into().ok()?) as usize;
        let size = i64::from_ne_bytes(header[size_at..size_at + 8].try_into().ok()?);
        let name_start = offset + start;
        let name = buffer.get(name_start..name_start.checked_add(length)?)?;
        let (pairs, rest) = name.as_chunks::<2>();
        if !rest.is_empty() {
            return None;
        }
        let units: Vec<u16> = pairs.iter().map(|pair| u16::from_ne_bytes(*pair)).collect();
        streams.push(Info {
            name: String::from_utf16(&units).ok()?,
            size: u64::try_from(size).ok()?,
        });
        if next == 0 {
            return Some(streams);
        }
        if next < start {
            return None;
        }
        offset = offset.checked_add(next)?;
    }
}

/// Whether a named stream is Microsoft Defender for Endpoint DLP's verdict on the
/// contents (`:sec.endpointdlp:$DATA`). It describes the original's contents: a copy
/// does not carry it (Endpoint DLP scans the copy and writes its own), and a Move may
/// remove a source that has it.
pub(super) fn is_scan_verdict(name: &str) -> bool {
    name.eq_ignore_ascii_case(":sec.endpointdlp:$DATA")
}

/// A named data stream's list name (`:name:$DATA`) whose name is safe to open relative
/// to the file's handle: not empty, without separators, colons or NUL.
fn carriable(name: &str) -> bool {
    name.strip_prefix(':')
        .and_then(|rest| rest.strip_suffix(":$DATA"))
        .is_some_and(|inner| !inner.is_empty() && !inner.contains([':', '\\', '/', '\0']))
}

/// The streams a copy must carry or account for as left behind.
pub(super) fn named(streams: &[Info]) -> impl Iterator<Item = &Info> {
    streams
        .iter()
        .filter(|stream| stream.name != DATA && !is_scan_verdict(&stream.name))
}

/// The named streams of a stream list that a copy carries; None when they cannot all be
/// carried (too many, too large or an unexpected name).
pub(super) fn carried(streams: &[Info]) -> Option<Vec<&Info>> {
    let named: Vec<_> = named(streams).collect();
    let total = named
        .iter()
        .try_fold(0_u64, |sum, stream| sum.checked_add(stream.size))?;
    (named.len() <= MAX_STREAMS
        && total <= MAX_STREAM_BYTES
        && named.iter().all(|stream| carriable(&stream.name)))
    .then_some(named)
}

/// The named streams a copy of `file` carries, read whole: every stream but `::$DATA`
/// and the Endpoint DLP verdict. None when they cannot all be carried (too many, too
/// large, an unexpected name, or unreadable); a Move then keeps the source.
pub(super) fn read(file: &File) -> Option<Vec<TransferNamedStream>> {
    let streams = list(file).ok()?;
    let named = carried(&streams)?;
    let mut result = Vec::with_capacity(named.len());
    for stream in named {
        let mut opened = native::open_relative(
            file,
            OsStr::new(&stream.name),
            FILE_READ_DATA | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            FILE_OPEN,
            FILE_NON_DIRECTORY_FILE,
        )
        .ok()?;
        // One byte more than listed shows a stream that grew since the list.
        let mut data = Vec::with_capacity(stream.size as usize);
        (&mut opened)
            .take(stream.size + 1)
            .read_to_end(&mut data)
            .ok()?;
        if data.len() as u64 != stream.size {
            return None;
        }
        result.push(TransferNamedStream {
            name: stream.name.clone(),
            data,
        });
    }
    Some(result)
}

/// Whether the volume of `file` stores named streams (NTFS and ReFS do; FAT, exFAT and
/// some shares do not).
pub(super) fn stored(file: &File) -> bool {
    /// `GetVolumeInformation`'s flag of a volume that can store named streams.
    const FILE_NAMED_STREAMS: u32 = 0x0004_0000;
    super::link_destination::volume_facts(file)
        .is_ok_and(|(_, flags, _)| flags & FILE_NAMED_STREAMS != 0)
}

/// Write `stream` beside the data of `file` (a stage), replacing an earlier attempt's.
pub(super) fn write(file: &File, stream: &TransferNamedStream) -> io::Result<()> {
    if !carriable(&stream.name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid named stream",
        ));
    }
    let mut opened = native::open_relative(
        file,
        OsStr::new(&stream.name),
        FILE_READ_DATA | FILE_WRITE_DATA | SYNCHRONIZE,
        FILE_SHARE_READ | FILE_SHARE_DELETE,
        FILE_OVERWRITE_IF,
        FILE_NON_DIRECTORY_FILE,
    )?;
    opened.write_all(&stream.data)?;
    opened.sync_all()
}

/// The contents of the named stream `name` of `file`, at most `limit` bytes and one more.
pub(super) fn read_one(file: &File, name: &str, limit: u64) -> io::Result<Vec<u8>> {
    if !carriable(name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid named stream",
        ));
    }
    let opened = native::open_relative(
        file,
        OsStr::new(name),
        FILE_READ_DATA | SYNCHRONIZE,
        FILE_SHARE_READ | FILE_SHARE_DELETE,
        FILE_OPEN,
        FILE_NON_DIRECTORY_FILE,
    )?;
    let mut data = Vec::new();
    opened.take(limit + 1).read_to_end(&mut data)?;
    Ok(data)
}

/// Whether a named stream only describes the original, so that a copy to a destination
/// without named streams leaves it behind without asking, as Open Salamander does: a
/// download's mark of origin (`Zone.Identifier`), and what Windows and antivirus software
/// cache about the file (`encryptable`, Windows 2000 thumbnails, Kaspersky's checksum).
pub(super) fn is_discardable(name: &str) -> bool {
    let inner = name
        .strip_prefix(':')
        .and_then(|rest| rest.strip_suffix(":$DATA"))
        .unwrap_or(name);
    [
        "Zone.Identifier",
        "encryptable",
        "{4c8cc155-6c1e-11d1-8e41-00c04fb9386d}",
        "\u{5}Q30lsldxJoudresxAaaqpcawXc",
        "KAVICHS",
    ]
    .iter()
    .any(|known| inner.eq_ignore_ascii_case(known))
}

/// A named stream's list name (`:name:$DATA`) as the user knows it.
pub(super) fn shown(name: &str) -> String {
    let inner = name
        .strip_prefix(':')
        .and_then(|rest| rest.strip_suffix(":$DATA"))
        .unwrap_or(name);
    format!("alternate data stream \"{}\"", inner.escape_default())
}

/// The named streams a verified copy carried, by name and SHA-256 of the contents,
/// shared by a Move's source and its capture: pending until a copy verified them, or
/// accepted as left behind (`TransferSource::accept_uncarried`).
#[derive(Clone, Default)]
pub(super) struct Copied(Arc<Mutex<Ledger>>);

#[derive(Default)]
enum Ledger {
    #[default]
    Pending,
    /// The latest loss report includes named streams. An extended attribute
    /// alone must never authorize leaving any stream behind.
    Offered,
    Carried(Vec<Digest>),
    /// The job leaves the file's named streams behind: the copy carries none, and a
    /// Move may remove the source without them.
    Accepted,
}

/// A carried stream's list name and the SHA-256 of its contents.
type Digest = (String, [u8; 32]);

impl Copied {
    /// A new preparation attempt replaces the previous proposal.
    pub(super) fn propose_omission(&self, omitted: bool) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = if omitted {
            Ledger::Offered
        } else {
            Ledger::Pending
        };
    }

    pub(super) fn accept(&self) {
        let mut ledger = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*ledger, Ledger::Offered) {
            *ledger = Ledger::Accepted;
        }
    }

    pub(super) fn accepted(&self) -> bool {
        matches!(
            *self.0.lock().unwrap_or_else(|e| e.into_inner()),
            Ledger::Accepted
        )
    }

    pub(super) fn record(&self, streams: &[TransferNamedStream]) {
        let digests = streams
            .iter()
            .map(|stream| {
                (
                    stream.name.clone(),
                    midnight_platform_common::sha256(&stream.data),
                )
            })
            .collect();
        let mut ledger = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if !matches!(*ledger, Ledger::Accepted) {
            *ledger = Ledger::Carried(digests);
        }
    }

    /// Whether the named streams of `file` now are exactly those a verified copy
    /// carried, with the same contents, or the job accepted leaving them behind. A source
    /// without named streams needs no copy.
    pub(super) fn carries(&self, file: &File) -> bool {
        if self.accepted() {
            return true;
        }
        let Some(current) = read(file) else {
            return false;
        };
        if current.is_empty() {
            return true;
        }
        let ledger = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let Ledger::Carried(copied) = &*ledger else {
            return false;
        };
        current.len() == copied.len()
            && current.iter().all(|stream| {
                let digest = midnight_platform_common::sha256(&stream.data);
                copied
                    .iter()
                    .any(|(name, copied)| name == &stream.name && *copied == digest)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Copied, carriable, parse, read};
    use std::mem::offset_of;
    use windows_sys::Win32::Storage::FileSystem::FILE_STREAM_INFO;

    fn entry(name: &str, size: i64, last: bool) -> Vec<u8> {
        let start = offset_of!(FILE_STREAM_INFO, StreamName);
        let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_ne_bytes).collect();
        let mut bytes = vec![0; start];
        bytes[4..8].copy_from_slice(&(units.len() as u32).to_ne_bytes());
        let at = offset_of!(FILE_STREAM_INFO, StreamSize);
        bytes[at..at + 8].copy_from_slice(&size.to_ne_bytes());
        bytes.extend(units);
        if !last {
            while !bytes.len().is_multiple_of(8) {
                bytes.push(0);
            }
            let next = bytes.len() as u32;
            bytes[0..4].copy_from_slice(&next.to_ne_bytes());
        }
        bytes
    }

    #[test]
    fn names_and_sizes_are_read_in_order() {
        let mut list = entry("::$DATA", 1234, false);
        list.extend(entry(":Zone.Identifier:$DATA", 26, true));
        let streams = parse(&list).unwrap();
        let read: Vec<_> = streams
            .iter()
            .map(|stream| (stream.name.as_str(), stream.size))
            .collect();
        assert_eq!(read, [("::$DATA", 1234), (":Zone.Identifier:$DATA", 26)]);
        assert!(parse(&list[..list.len() - 2]).is_none());
    }

    #[test]
    fn long_native_stream_lists_include_every_named_stream() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("streams.bin");
        std::fs::write(&path, b"data").unwrap();
        // These names alone need more than a KiB of UTF-16 storage.
        let names: Vec<_> = (0..4)
            .map(|id| format!("test{id}{}", "x".repeat(140)))
            .collect();
        for name in &names {
            let mut stream = path.as_os_str().to_os_string();
            stream.push(format!(":{name}"));
            std::fs::write(&stream, b"abc").unwrap();
        }
        let file = std::fs::File::open(&path).unwrap();
        let listed = super::list(&file).unwrap();
        let carried = super::carried(&listed).unwrap();
        assert_eq!(carried.len(), names.len());
        for name in names {
            let name = format!(":{name}:$DATA");
            assert!(
                carried
                    .iter()
                    .any(|info| info.name == name && info.size == 3)
            );
        }
    }

    #[test]
    fn only_plain_stream_names_are_carried() {
        assert!(carriable(":Zone.Identifier:$DATA"));
        assert!(carriable(":notes:$DATA"));
        for name in [
            "::$DATA",
            ":a:b:$DATA",
            ":..\\x:$DATA",
            ":a/b:$DATA",
            ":notes",
            "notes:$DATA",
        ] {
            assert!(!carriable(name), "{name}");
        }
    }

    /// The record of a verified copy matches a source only while its named streams are
    /// the same ones with the same contents; a file without them needs no record.
    #[test]
    fn a_copy_record_matches_only_unchanged_streams() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("downloaded.jpg");
        std::fs::write(&path, b"picture").unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let copied = Copied::default();
        assert!(copied.carries(&file), "no named streams");
        let zone = format!("{}:Zone.Identifier", path.display());
        std::fs::write(&zone, b"[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
        assert!(!copied.carries(&file), "nothing was copied yet");
        let streams = read(&file).unwrap();
        assert_eq!(streams.len(), 1);
        assert_eq!(streams[0].name, ":Zone.Identifier:$DATA");
        copied.record(&streams);
        assert!(copied.carries(&file));
        std::fs::write(&zone, b"[ZoneTransfer]\r\nZoneId=4\r\n").unwrap();
        assert!(!copied.carries(&file), "changed contents");
        std::fs::write(&zone, b"[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
        std::fs::write(format!("{}:notes", path.display()), b"x").unwrap();
        assert!(!copied.carries(&file), "one stream more");
    }
}
