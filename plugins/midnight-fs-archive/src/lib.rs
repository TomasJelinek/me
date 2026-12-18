//! Read-only archive parsing. This code runs only inside the isolated worker.
pub mod broker;
mod formats;
#[cfg(test)]
mod reader;
mod sevenzip;
pub mod storage;
mod streams;
mod tar;
mod timestamps;
mod tree;
mod window;
use midnight_filesystem_api::{
    Encryption, ErrorCode, Format, Kind, MAX_BATCH, MAX_FRAME, MAX_READ, Node, Password,
    StagePurpose, UnlockStatus,
};
use std::rc::Rc;
use std::{
    collections::HashMap,
    io::{self, Read},
};
use storage::{Content, Reader, Stage, Storage};
use tree::{Access, Reason};

/// Encrypted members (7z: blocks) whose quick verifiers `Archive::unlock` checks:
/// every one of them must accept a password. A wrong ZipCrypto password passes one
/// check byte with probability 1/256 and four of them with 1/2^32; a WinZip AES
/// verification value is 16 bits.
pub(crate) const UNLOCK_CHECKS: usize = 4;

/// Process memory the host grants this worker: its memory policy for archive workers,
/// the largest the public worker SDK accepts. The worker cannot query its own limit
/// inside the sandbox, so the fixed memory budgets of the formats derive from this.
pub(crate) const WORKER_MEMORY: u64 = 1024 * 1024 * 1024;

/// Declared-size budgets. Production deliberately keeps them unlimited: content
/// length is bounded by the host's spool volume, not by an artificial ceiling. The
/// fields let embedders and tests bound output. Neither the number of members nor
/// the bytes of their names are budgeted: the index of an archive with millions of
/// members is bounded only by the worker's process memory, which the host sizes.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_entry: u64,
    pub max_total: u64,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            max_entry: u64::MAX,
            max_total: u64::MAX,
        }
    }
}

#[derive(Debug)]
pub struct Error {
    pub code: ErrorCode,
    pub message: String,
}
impl Error {
    pub(crate) fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
    pub(crate) fn limit() -> Self {
        Self::new(
            ErrorCode::Limit,
            "Archive exceeds the read-only worker budget",
        )
    }
    pub(crate) fn storage(error: io::Error) -> Self {
        let code = if error.kind() == io::ErrorKind::Interrupted {
            ErrorCode::Cancelled
        } else {
            ErrorCode::Io
        };
        Self::new(code, error.to_string())
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.message.fmt(f)
    }
}
impl std::error::Error for Error {}
/// Decoders report what they read as I/O errors; one that carries no `Failure` is
/// about the archive's bytes (a truncated or malformed structure).
impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        match Failure::of(&error) {
            Some(failure) => failure.clone().into(),
            None => Self::new(ErrorCode::Corrupt, error.to_string()),
        }
    }
}

/// A failure that says nothing about the archive's bytes: the host's failure reply to
/// a worker request, or a failed read of the captured source (a dropped share, a
/// removed drive). It travels inside `io::Error`s through the decoders and is reported
/// with its own code, never as a corrupt archive.
#[derive(Clone, Debug)]
pub(crate) struct Failure {
    pub(crate) code: ErrorCode,
    pub(crate) message: String,
}
impl Failure {
    /// The failure that `error` carries, if any.
    pub(crate) fn of(error: &io::Error) -> Option<&Self> {
        error.get_ref()?.downcast_ref()
    }
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.message.fmt(f)
    }
}
impl std::error::Error for Failure {}
impl From<Failure> for Error {
    fn from(failure: Failure) -> Self {
        Self::new(failure.code, failure.message)
    }
}

/// A corrupt-source failure of opening `format`, led by a plain sentence.
fn not_valid(format: Format, error: Error) -> Error {
    const LEAD: &str = "This file is not a valid ";
    if error.code != ErrorCode::Corrupt || error.message.starts_with(LEAD) {
        return error;
    }
    let kind = match format {
        Format::Zip => "ZIP archive",
        Format::Tar => "TAR archive",
        Format::SevenZip => "7z archive",
        Format::Gzip => "gzip file",
        Format::TarGzip => "gzip-compressed TAR archive",
        Format::Xz => "XZ file",
        Format::TarXz => "XZ-compressed TAR archive",
        Format::Bzip2 => "bzip2 file",
        Format::TarBzip2 => "bzip2-compressed TAR archive",
        Format::Zstd => "Zstandard file",
        Format::TarZstd => "Zstandard-compressed TAR archive",
    };
    Error::new(
        ErrorCode::Corrupt,
        format!("{LEAD}{kind}.\n{}", error.message),
    )
}

/// One bounded, immutable mount. ZIP members and 7z blocks are verified on first read.
/// Decoded bytes are staged through host capabilities; no native path is opened here.
pub struct Archive {
    members: Vec<tree::Member>,
    /// Raw member names, each followed by its label when that differs.
    names: Vec<u8>,
    contents: HashMap<u64, Content>,
    storage: Rc<dyn Storage>,
    /// Folders by parent and raw name, while members are indexed.
    directories: HashMap<(u64, Vec<u8>), u64>,
    /// The raw folder part of the last indexed name and the folder it resolved to, while
    /// members are indexed: archives list a folder's members together.
    last_folder: (Vec<u8>, u64),
    /// Member positions of each folder, in increasing ID order.
    children: HashMap<u64, Vec<usize>>,
    zip: Option<zip::ZipArchive<formats::Shared>>,
    /// The ZIP entry index of each file or symbolic link we can stage, in ID order.
    zip_members: Vec<(u64, usize)>,
    /// TAR keeps link targets in its headers, including GNU long links and PAX
    /// linkpath records. Only the bounded target bytes are needed after indexing.
    tar_links: Vec<(u64, Box<[u8]>)>,
    tar_content: Option<tar::Content>,
    sevenzip_content: Option<sevenzip::Content>,
    limits: Limits,
    total: u64,
    /// The first failed read of the source during the current open or member read.
    failure: window::Failures,
    /// Names of the compression methods that unreadable members name, and the index of
    /// each in it (`Archive::compression`).
    methods: Vec<String>,
    method_index: HashMap<String, u16>,
    /// The password that `unlock` verified, kept for the mount's lifetime and
    /// zeroized when replaced or dropped.
    password: Option<Password>,
    /// The source of a 7z archive whose names are encrypted, until it is unlocked.
    locked_names: Option<Reader>,
    /// Why the archive's index could not be built after its names were unlocked: every
    /// later list, read and unlock reports it, as opening reports an archive with the
    /// same damage and plain names.
    damaged: Option<(ErrorCode, String)>,
}
impl Archive {
    /// Owned in-memory fixtures. The executable uses `open_stream` with the host broker.
    pub fn open(format: Format, source: Vec<u8>, limits: Limits) -> Result<Self, Error> {
        let length = source.len() as u64;
        Self::open_stream(
            format,
            Box::new(std::io::Cursor::new(source)),
            length,
            Rc::new(storage::MemoryStorage::default()),
            limits,
        )
    }

    fn empty(storage: Rc<dyn Storage>, limits: Limits, failure: window::Failures) -> Self {
        Self {
            failure,
            members: Vec::new(),
            names: Vec::new(),
            contents: HashMap::new(),
            storage,
            directories: HashMap::new(),
            last_folder: (Vec::new(), 0),
            children: HashMap::new(),
            zip: None,
            zip_members: Vec::new(),
            tar_links: Vec::new(),
            tar_content: None,
            sevenzip_content: None,
            limits,
            total: 0,
            methods: Vec::new(),
            method_index: HashMap::new(),
            password: None,
            locked_names: None,
            damaged: None,
        }
    }

    /// The failure that left this archive without an index (`damaged`).
    fn damage(&self) -> Result<(), Error> {
        match &self.damaged {
            Some((code, message)) => Err(Error::new(*code, message.clone())),
            None => Ok(()),
        }
    }

    /// Production entry point: source and decoded storage are host-brokered streams.
    /// A source its decoder rejects as corrupt says first that it is no valid archive
    /// of `format` (an archive member named `.zip` may be any file); the decoder's own
    /// reason follows on the next line. A failed read of the source is reported as
    /// itself, whatever a decoder made of it.
    pub fn open_stream(
        format: Format,
        source: Box<dyn storage::ReadSeek>,
        source_length: u64,
        storage: Rc<dyn Storage>,
        limits: Limits,
    ) -> Result<Self, Error> {
        let source = Reader::new(source, source_length);
        let mut result = Self::empty(storage, limits, source.failures());
        if let Err(error) = result.open_format(format, source, source_length, limits) {
            return Err(match result.failure.take() {
                Some(failure) => failure.into(),
                None => not_valid(format, error),
            });
        }
        result.finish_index();
        Ok(result)
    }

    fn open_format(
        &mut self,
        format: Format,
        source: Reader,
        source_length: u64,
        limits: Limits,
    ) -> Result<(), Error> {
        let result = self;
        match format {
            Format::Zip => result.zip(source)?,
            Format::Tar => result.tar(source, source_length, None)?,
            Format::SevenZip => result.sevenzip(source, source_length)?,
            Format::Gzip
            | Format::TarGzip
            | Format::Xz
            | Format::TarXz
            | Format::Bzip2
            | Format::TarBzip2
            | Format::Zstd
            | Format::TarZstd => {
                // No artificial decoded-size ceiling: the free space of the host's
                // spool volume bounds the scratch stream.
                let mut stage = Stage::new(
                    result.storage.clone(),
                    StagePurpose::Scratch,
                    None,
                    limits.max_total,
                )?;
                if matches!(
                    format,
                    Format::TarGzip | Format::TarXz | Format::TarBzip2 | Format::TarZstd
                ) {
                    result.tar_stream(streams::reader(format, source)?, stage)?;
                } else {
                    streams::decode(format, source, &mut stage)?;
                    let content = stage.finish()?;
                    result.add(
                        b"content",
                        "content",
                        Kind::File,
                        Some(content),
                        Access::READABLE,
                    )?;
                }
            }
        }
        Ok(())
    }

    pub fn list(&self, directory: u64, after: u64) -> Result<Vec<Node>, Error> {
        Ok(self
            .children_after(directory, after)?
            .iter()
            .take(MAX_BATCH)
            .map(|position| self.node(*position))
            .collect())
    }

    /// One listing reply: at most `MAX_BATCH` children after `after` that fit the
    /// frame budget, and whether more children follow. Nodes are built once.
    pub fn page(&self, directory: u64, after: u64) -> Result<(Vec<Node>, bool), Error> {
        let children = self.children_after(directory, after)?;
        let mut bytes = PAGE_OVERHEAD;
        let mut page = Vec::new();
        for &position in children.iter().take(MAX_BATCH) {
            let node = self.node(position);
            bytes = bytes.saturating_add(encoded_len(&node));
            if bytes > MAX_FRAME {
                break;
            }
            page.push(node);
        }
        // A node's two bounded names always fit one frame, so a page is never empty
        // while children remain.
        let more = !page.is_empty() && page.len() < children.len();
        Ok((page, more))
    }

    /// Children of `directory` with IDs above `after`, in increasing ID order.
    fn children_after(&self, directory: u64, after: u64) -> Result<&[usize], Error> {
        self.damage()?;
        if self.locked_names.is_some() {
            return Err(Error::new(
                ErrorCode::PasswordRequired,
                "This archive's file names are encrypted; enter the archive's password to list them",
            ));
        }
        if directory != 1
            && self
                .member(directory)
                .is_none_or(|member| member.kind != Kind::Directory)
        {
            return Err(Error::new(ErrorCode::NotFound, "Unknown archive directory"));
        }
        // IDs are increasing and remain stable after sorting, filtering and pagination.
        let Some(children) = self.children.get(&directory) else {
            return Ok(&[]);
        };
        let start = children.partition_point(|position| *position as u64 + 2 <= after);
        Ok(&children[start..])
    }

    pub fn read(&mut self, entry: u64, offset: u64, length: u32) -> Result<(Vec<u8>, bool), Error> {
        if length == 0 || length > MAX_READ {
            return Err(Error::limit());
        }
        if self
            .member(entry)
            .is_some_and(|node| node.kind == Kind::SymbolicLink)
        {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "A link has no file content",
            ));
        }
        let content = if let Some(content) = self.contents.get(&entry) {
            *content
        } else {
            let content = self.prepare(entry)?;
            self.contents.insert(entry, content);
            content
        };
        let offset = offset.min(content.length);
        let length = (content.length - offset).min(u64::from(length)) as u32;
        let bytes = if length == 0 {
            Vec::new()
        } else {
            self.storage
                .read(content.stage, content.offset + offset, length)
                .map_err(Error::storage)?
        };
        Ok((bytes, offset + u64::from(length) == content.length))
    }

    /// Stage a regular file or a protocol 6 symbolic link's raw target, without
    /// following it. Complete integrity checks before publishing a sealed range. A
    /// failed read of the source is reported as itself, whatever a decoder made of it.
    pub fn prepare(&mut self, entry: u64) -> Result<Content, Error> {
        self.failure.take();
        let result = self.prepare_member(entry);
        match (result, self.failure.take()) {
            (Err(_), Some(failure)) => Err(failure.into()),
            // Unlock's quick checks cannot prove a password: a ZipCrypto check byte
            // passes one wrong password in 256, and a 7z block is decoded only in part.
            // Encrypted data that fails its checks is the first sign of a wrong one.
            (Err(error), None)
                if error.code == ErrorCode::Corrupt
                    && self
                        .member(entry)
                        .is_some_and(|member| member.encryption != Encryption::None) =>
            {
                Err(Error::new(
                    ErrorCode::Corrupt,
                    format!(
                        "The encrypted data failed its checks: the password is wrong or the archive is damaged ({})",
                        error.message
                    ),
                ))
            }
            (result, _) => result,
        }
    }

    fn prepare_member(&mut self, entry: u64) -> Result<Content, Error> {
        self.damage()?;
        let member = self
            .member(entry)
            .ok_or_else(|| Error::new(ErrorCode::NotFound, "Unknown archive member"))?;
        if member.kind == Kind::Directory {
            return Err(Error::new(
                ErrorCode::Unsupported,
                "A folder has no byte content",
            ));
        }
        let symlink = member.kind == Kind::SymbolicLink;
        if !member.readable && !symlink {
            let message = unreadable_message(member.reason, member.encryption, &self.methods);
            return Err(Error::new(ErrorCode::Unsupported, message));
        }
        let declared_size = member.size();
        let encrypted = member.encryption != Encryption::None;
        if let Some(content) = self.contents.get(&entry) {
            return Ok(*content);
        }
        // Nothing is staged for an encrypted member before its password is unlocked.
        if encrypted && self.password.is_none() {
            return Err(password_required());
        }
        if let Some(tar) = &mut self.tar_content {
            if symlink {
                let target = tree::find(&self.tar_links, entry)
                    .ok_or_else(|| Error::new(ErrorCode::Corrupt, "Missing TAR link target"))?;
                let mut stage = Stage::new(
                    self.storage.clone(),
                    StagePurpose::Member { entry },
                    declared_size,
                    target.len() as u64,
                )?;
                stage.append(target)?;
                return stage.finish();
            }
            return tar.prepare(entry, self.storage.clone());
        }
        if let Some(sevenzip) = &mut self.sevenzip_content {
            let password = self.password.as_ref().filter(|_| encrypted);
            return sevenzip.decode(entry, self.storage.clone(), password);
        }
        if let Some(index) = tree::find(&self.zip_members, entry).copied() {
            let zip = self
                .zip
                .as_mut()
                .ok_or_else(|| Error::new(ErrorCode::Corrupt, "Missing ZIP source"))?;
            // The member's reader is opened, and an encrypted member's password checked,
            // before its stage begins: a missing or refused password stages nothing.
            let reader = if encrypted {
                let password = self.password.as_ref().ok_or_else(password_required)?;
                zip.by_index_decrypt(index, password.as_bytes())
                    .map_err(formats::decrypt_error)?
            } else {
                zip.by_index(index).map_err(formats::zip_error)?
            };
            let mut stage = Stage::new(
                self.storage.clone(),
                StagePurpose::Member { entry },
                declared_size,
                declared_size.unwrap_or(u64::MAX),
            )?;
            // The ZIP reader checks the member's CRC-32 at its end, so a password that
            // passed the check byte but is wrong fails here, before anything is sealed.
            stage.copy(reader)?;
            return stage.finish();
        }
        Err(Error::new(
            ErrorCode::Unsupported,
            "Archive member has no byte content",
        ))
    }

    /// Protocol 4 `Unlock`: verify `password` and keep it when it opens this archive's
    /// encrypted content. A refused password changes nothing; a failed read of the
    /// source is reported as itself.
    pub fn unlock(&mut self, password: Password) -> Result<UnlockStatus, Error> {
        self.failure.take();
        let result = self.verify_password(&password);
        let status = match (result, self.failure.take()) {
            (Err(_), Some(failure)) => return Err(failure.into()),
            (result, _) => result?,
        };
        if status == UnlockStatus::Unlocked {
            self.password = Some(password);
        }
        Ok(status)
    }

    /// 7z names are verified by decrypting the header (its CRC-32), 7z blocks by
    /// decoding the start of each of the first `UNLOCK_CHECKS` encrypted blocks (up
    /// to 1 MiB of its first member, whose CRC-32 is checked when it is no longer),
    /// ZIP members by the quick verifiers (ZipCrypto check byte, WinZip AES password
    /// verification value) of the first `UNLOCK_CHECKS` encrypted members: all of
    /// them must accept the password.
    fn verify_password(&mut self, password: &Password) -> Result<UnlockStatus, Error> {
        self.damage()?;
        if self.locked_names.is_some() {
            return self.unlock_names(password);
        }
        if let Some(status) = self.unlock_blocks(password)? {
            return Ok(status);
        }
        let encrypted = self
            .members
            .iter()
            .any(|member| member.encryption != Encryption::None);
        if !encrypted {
            return Ok(UnlockStatus::NotEncrypted);
        }
        let checks: Vec<usize> = self
            .zip_members
            .iter()
            .filter(|(id, _)| {
                self.member(*id)
                    .is_some_and(|member| member.encryption != Encryption::None)
            })
            .map(|(_, index)| *index)
            .take(UNLOCK_CHECKS)
            .collect();
        if checks.is_empty() {
            // Encrypted members exist, but none with a method this worker decrypts.
            return Ok(UnlockStatus::Unsupported);
        }
        self.verify(&checks, password)
    }

    fn verify(&mut self, checks: &[usize], password: &Password) -> Result<UnlockStatus, Error> {
        let zip = self
            .zip
            .as_mut()
            .ok_or_else(|| Error::new(ErrorCode::Corrupt, "Missing ZIP source"))?;
        for index in checks {
            match zip.by_index_decrypt(*index, password.as_bytes()) {
                Ok(_) => {}
                Err(zip::result::ZipError::InvalidPassword) => {
                    return Ok(UnlockStatus::WrongPassword);
                }
                Err(error) => return Err(formats::zip_error(error)),
            }
        }
        Ok(UnlockStatus::Unlocked)
    }

    /// Whether a password was unlocked.
    pub fn unlocked(&self) -> bool {
        self.password.is_some()
    }
}

/// A member read before its archive's password was unlocked.
fn password_required() -> Error {
    Error::new(
        ErrorCode::PasswordRequired,
        "This archive member is password-protected; enter the archive's password to read it",
    )
}

/// Why a member cannot be read, as a `Read` of it reports.
fn unreadable_message(reason: Reason, encryption: Encryption, methods: &[String]) -> String {
    match reason {
        Reason::None => "This archive member cannot be read".into(),
        Reason::Encryption => format!(
            "This archive member is encrypted with {}, which this archive plugin cannot decrypt",
            encryption_name(encryption)
        ),
        Reason::Compression(index) => format!(
            "This archive member is compressed with {}, which this archive plugin cannot decompress",
            methods
                .get(usize::from(index))
                .map_or("an unknown method", String::as_str)
        ),
        Reason::Link => "This archive member is a link; links are not read".into(),
        Reason::UnsafeName => {
            "This archive member's name is unsafe (an absolute path, `..`, a backslash, a drive or stream colon or NUL)".into()
        }
        Reason::AmbiguousName => {
            "Several records of this archive share this member's name, and the reader cannot tell them apart".into()
        }
        Reason::SpecialFile => "This archive member is a device, pipe or other special record".into(),
        Reason::Limit => {
            "Decoding this archive member needs more memory than the archive worker's bounds allow".into()
        }
    }
}

/// How users know an encryption method.
pub(crate) fn encryption_name(encryption: Encryption) -> &'static str {
    match encryption {
        Encryption::None => "no encryption",
        Encryption::ZipCrypto => "traditional ZIP encryption (ZipCrypto)",
        Encryption::Aes128 => "WinZip AES-128",
        Encryption::Aes192 => "WinZip AES-192",
        Encryption::Aes256 => "WinZip AES-256",
        Encryption::SevenZipAes256 => "7-Zip AES-256",
        Encryption::Unknown => "an unsupported method (such as PKWARE strong encryption)",
    }
}

/// A listing reply's bytes besides its nodes: the frame header, request, count and flag.
const PAGE_OVERHEAD: usize = 32;

/// The most bytes `node` takes in a protocol 6 `Entries` reply (`wire.rs` in the
/// filesystem API): its two names, a compression method's name and the fixed fields at
/// their largest. A page is cut by this, so its frame never exceeds `MAX_FRAME`.
fn encoded_len(node: &Node) -> usize {
    use midnight_filesystem_api::Unreadable;
    // id, parent, two name lengths, kind, size flag and size, readable, the largest
    // timestamp (tag, seconds, nanoseconds), encryption, contains-encrypted, reason tag.
    const FIXED: usize = 8 + 8 + 4 + 4 + 1 + 1 + 8 + 1 + 13 + 1 + 1 + 1 + 8;
    let method = match &node.unreadable {
        Some(Unreadable::Compression(method)) => 4 + method.len(),
        _ => 0,
    };
    FIXED + node.name.len() + node.display.len() + method
}
