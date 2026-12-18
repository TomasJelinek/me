use crate::*;
use std::{
    cell::RefCell,
    collections::HashSet,
    io::{Seek, SeekFrom},
};
use zip::{
    HasZipMetadata,
    read::{ArchiveOffset, Config},
    unstable::{format::flags::ZipFlags, read::ZipIterable},
};

impl Archive {
    pub(crate) fn zip(&mut self, source: Reader) -> Result<(), Error> {
        let source = Shared(Rc::new(RefCell::new(source)));
        let mut zip = zip::ZipArchive::new(source.clone()).map_err(not_zip)?;
        let duplicates = duplicate_entries(&zip, source)?;
        for index in 0..zip.len() {
            let raw = zip.by_index_raw(index).map_err(zip_error)?;
            let merged = duplicates.contains(&index);
            let mode = raw.unix_mode();
            let kind = if let Some(kind) = mode.and_then(tree::special_posix_kind) {
                kind
            } else if raw.is_dir() {
                Kind::Directory
            } else {
                Kind::File
            };
            let metadata = raw.get_metadata();
            // A ZIP may carry only DOS attributes; a zero POSIX field is absent
            // unless the producer marked the record as Unix.
            let recorded = metadata.external_attributes >> 16;
            let unix_mode = if metadata.system == zip::System::Unix {
                // zip's unix_mode() drops special bits. Keep the recorded bits
                // until set_unix_mode masks them for the final member kind.
                mode.map(|_| recorded)
            } else if recorded != 0 {
                mode
            } else {
                None
            };
            let windows = (metadata.external_attributes & 0xffff != 0
                || metadata.system == zip::System::Dos)
                .then_some(metadata.external_attributes & 0xffff);
            let aes = metadata.aes_settings().map(|(mode, _)| mode);
            let strong = raw.flags().matching(ZipFlags::StrongEncryption);
            let encryption = encryption(raw.encrypted(), strong, aes);
            // The real method: the AES extra field replaces method 99 with it.
            let method = compression_name(raw.compression());
            let reason = if !matches!(kind, Kind::File | Kind::Link) {
                Reason::None
            } else if merged {
                Reason::AmbiguousName
            } else if !decryptable(encryption) {
                Reason::Encryption
            } else if let Some(method) = method {
                self.compression(method.as_ref())
            } else {
                Reason::None
            };
            if raw.size() > self.limits.max_entry {
                return Err(Error::limit());
            }
            let size = raw.size();
            let modified = timestamps::zip_modified(raw.extra_data_fields(), raw.last_modified());
            let access = Access { encryption, reason };
            // The index copies both names from the entry; `raw` borrows only `zip`.
            let name = raw.name().map_err(zip_error)?;
            let id = self.add(raw.name_raw(), &name, kind, None, access)?;
            let Some(member) = self.member_mut(id) else {
                continue;
            };
            member.modified = modified;
            member.set_unix_mode(unix_mode);
            member.attributes.windows = windows;
            if member.readable || member.index_symlink(size) {
                let id = self.indexed_size(size)?;
                self.zip_members.push((id, index));
            } else if member.kind == Kind::File && !merged {
                // Merged records leave one entry standing for several sizes.
                self.declared_size(size);
            }
        }
        self.zip = Some(zip);
        Ok(())
    }
}

/// A member's encryption: the AES extra field names WinZip AES and its key length,
/// general-purpose bit 6 PKWARE strong encryption, and bit 0 alone ZipCrypto.
fn encryption(encrypted: bool, strong: bool, aes: Option<zip::AesMode>) -> Encryption {
    match aes {
        Some(zip::AesMode::Aes128) => Encryption::Aes128,
        Some(zip::AesMode::Aes192) => Encryption::Aes192,
        Some(zip::AesMode::Aes256) => Encryption::Aes256,
        None if !encrypted => Encryption::None,
        None if strong => Encryption::Unknown,
        None => Encryption::ZipCrypto,
    }
}

/// Whether this worker decrypts `encryption`: ZipCrypto, and WinZip AES through the
/// `zip` crate's `aes-crypto` feature. PKWARE strong encryption is not supported.
fn decryptable(encryption: Encryption) -> bool {
    encryption != Encryption::Unknown
}

/// The name of a compression method that this worker cannot decode, or None when it
/// decodes it (APPNOTE 4.4.5 numbers the methods).
fn compression_name(method: zip::CompressionMethod) -> Option<std::borrow::Cow<'static, str>> {
    #[allow(deprecated)]
    let number = match method {
        zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated => return None,
        zip::CompressionMethod::Unsupported(number) => number,
        // Variants of methods whose `zip` features this worker does not enable.
        other => return Some(other.to_string().into()),
    };
    Some(match number {
        1 => "Shrink".into(),
        2..=5 => "Reduce".into(),
        6 => "Implode".into(),
        9 => "Deflate64".into(),
        10 => "PKWARE DCL Implode".into(),
        12 => "BZIP2".into(),
        14 => "LZMA".into(),
        16 => "IBM z/OS CMPSC".into(),
        18 => "IBM TERSE".into(),
        19 => "IBM LZ77".into(),
        20 | 93 => "Zstandard".into(),
        94 => "MP3".into(),
        95 => "XZ".into(),
        96 => "JPEG".into(),
        97 => "WavPack".into(),
        98 => "PPMd".into(),
        99 => "AES".into(),
        number => format!("method {number}").into(),
    })
}

/// ZipArchive keeps the last record of a name in its first index slot. For archives
/// with duplicates, use the same decoder's streaming metadata reader to find those
/// slots so their names stay visible and their content stays unreadable.
fn duplicate_entries(
    zip: &zip::ZipArchive<Shared>,
    source: Shared,
) -> Result<HashSet<usize>, Error> {
    let mut duplicates = HashSet::new();
    if !zip.has_duplicate_names() {
        return Ok(duplicates);
    }
    let config = Config {
        archive_offset: ArchiveOffset::Known(zip.offset()),
    };
    let mut iterable = ZipIterable::try_new(source, config).map_err(zip_error)?;
    let mut survivors = 0;
    for (position, entry) in iterable.files().map_err(zip_error)?.enumerate() {
        let entry = entry.map_err(zip_error)?;
        let offset = entry.central_header_start();
        if position == 0 && offset != zip.central_directory_start() {
            return Err(ambiguous());
        }
        let index = zip
            .index_for_name_raw(entry.name_raw())
            .ok_or_else(ambiguous)?;
        let last = zip
            .by_index_data(index)
            .map_err(zip_error)?
            .central_header_start();
        match offset.cmp(&last) {
            std::cmp::Ordering::Less => {
                duplicates.try_reserve(1).map_err(|_| Error::limit())?;
                duplicates.insert(index);
            }
            std::cmp::Ordering::Equal => survivors += 1,
            std::cmp::Ordering::Greater => return Err(ambiguous()),
        }
    }
    if survivors != zip.len() || duplicates.is_empty() {
        return Err(ambiguous());
    }
    Ok(duplicates)
}

fn ambiguous() -> Error {
    Error::new(
        ErrorCode::Unsupported,
        "Ambiguous ZIP central directory: its records do not match the indexed members",
    )
}

/// The ZIP archive and its metadata iterator share one read window. Both seek before
/// reading, and no borrow outlives a single read or seek.
#[derive(Clone)]
pub(crate) struct Shared(Rc<RefCell<Reader>>);
impl Shared {
    fn reader(&self) -> io::Result<std::cell::RefMut<'_, Reader>> {
        self.0
            .try_borrow_mut()
            .map_err(|_| io::Error::other("ZIP source is already in use"))
    }
}
impl Read for Shared {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        self.reader()?.read(output)
    }
}
impl Seek for Shared {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.reader()?.seek(from)
    }
    fn stream_position(&mut self) -> io::Result<u64> {
        self.reader()?.stream_position()
    }
}

/// Opening found no ZIP structure. The host shows the first line as the reason and the
/// reader's own wording below it as details.
fn not_zip(error: zip::result::ZipError) -> Error {
    match error {
        zip::result::ZipError::InvalidArchive(_) => Error::new(
            ErrorCode::Corrupt,
            format!("This file is not a valid ZIP archive.\n{error}"),
        ),
        error => zip_error(error),
    }
}

/// Opening an encrypted member: a password that its verifier refuses keeps the session.
pub(crate) fn decrypt_error(error: zip::result::ZipError) -> Error {
    match error {
        zip::result::ZipError::InvalidPassword => Error::new(
            ErrorCode::WrongPassword,
            "The archive's password does not open this member; it may use another password",
        ),
        error => zip_error(error),
    }
}

pub(crate) fn zip_error(error: zip::result::ZipError) -> Error {
    if let zip::result::ZipError::Io(io) = &error
        && let Some(failure) = Failure::of(io)
    {
        return failure.clone().into();
    }
    let code = match error {
        zip::result::ZipError::UnsupportedArchive(_) => ErrorCode::Unsupported,
        _ => ErrorCode::Corrupt,
    };
    Error::new(code, error.to_string())
}
