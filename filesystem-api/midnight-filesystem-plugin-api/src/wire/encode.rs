use super::{PREFIX, validate};
use crate::*;

/// Encodes one request. The caller must wipe a SignIn frame after the call (even
/// on failure) and must never log or store the bytes. The complete frame size is
/// checked and reserved before any fields are written.
pub fn encode_request(value: &Request, maximum: usize) -> Result<Vec<u8>, WireError> {
    validate::request(value)?;
    Writer::frame(maximum, |out| write_request(out, value))
}
fn write_request(out: &mut Writer, value: &Request) -> Result<(), WireError> {
    match value {
        Request::Resolve { address }
        | Request::StorageKind { address }
        | Request::SpaceInfo { address }
        | Request::VolumeLabel { address }
        | Request::VolumeInformation { address } => out.address(address)?,
        Request::Stat { mount, node }
        | Request::Activate { mount, node }
        | Request::Refresh { mount, node }
        | Request::Parent { mount, node }
        | Request::OpenRead { mount, node }
        | Request::PrepareRename { mount, node } => {
            out.u64(*mount)?;
            out.u64(*node)?;
        }
        Request::SignIn {
            mount,
            node,
            credentials,
        } => {
            out.u64(*mount)?;
            out.u64(*node)?;
            out.text(&credentials.username)?;
            out.text(&credentials.domain)?;
            out.blob(credentials.password())?;
        }
        Request::ListBegin {
            mount,
            directory,
            max_entries,
        } => {
            out.u64(*mount)?;
            out.u64(*directory)?;
            out.u32(*max_entries)?;
        }
        Request::ListNext {
            cursor,
            expected_page,
            max_entries,
        } => {
            out.u64(*cursor)?;
            out.u64(*expected_page)?;
            out.u32(*max_entries)?;
        }
        Request::CloseList { cursor } => out.u64(*cursor)?,
        Request::CloseRead { reader } | Request::ValidateRead { reader } => out.u64(*reader)?,
        Request::CloseMount { mount } => out.u64(*mount)?,
        Request::ReadAt {
            reader,
            offset,
            length,
        } => {
            out.u64(*reader)?;
            out.u64(*offset)?;
            out.u32(*length)?;
        }
        Request::Rename {
            prepared,
            attempt,
            name,
            policy,
        } => {
            out.u64(*prepared)?;
            out.u64(*attempt)?;
            out.rename_name(name)?;
            match policy {
                RenamePolicy::NoReplace => out.u8(0)?,
                RenamePolicy::RecoverableCurrentEntry { conflict } => {
                    out.u8(1)?;
                    out.u64(*conflict)?;
                }
            }
        }
        Request::GetRenameState { prepared } | Request::CloseRename { prepared } => {
            out.u64(*prepared)?
        }
        Request::Volumes => {}
        Request::ResolveText { text } => out.text(text)?,
    }
    Ok(())
}

pub fn encode_response(value: &Response, maximum: usize) -> Result<Vec<u8>, WireError> {
    validate::response(value)?;
    Writer::frame(maximum, |out| write_response(out, value))
}
fn write_response(out: &mut Writer, value: &Response) -> Result<(), WireError> {
    match value {
        Response::RenamePrepared(value) => {
            out.u16(15)?;
            out.u64(value.handle)?;
            out.rename_object(&value.source)?;
            out.blob(&value.parent_identity)?;
            out.bool(value.recoverable_replace)?;
        }
        Response::RenameState(value) => {
            out.u16(16)?;
            out.u64(value.prepared)?;
            out.u64(value.attempt)?;
            out.rename_outcome(&value.outcome)?;
        }
        Response::Activated(target) => {
            out.u16(14)?;
            let (kind, address) = match target {
                ActivationTarget::WithinProvider(address) => (1, address),
                ActivationTarget::Native(address) => (2, address),
            };
            out.u8(kind)?;
            out.address(address)?;
        }
        Response::Unit => out.u16(1)?,
        Response::Resolved { mount, node } => {
            out.u16(2)?;
            out.u64(*mount)?;
            out.node(node)?;
        }
        Response::Node(node) => {
            out.u16(3)?;
            out.node(node)?;
        }
        Response::Page {
            cursor,
            page,
            done,
            entries,
        } => {
            out.u16(4)?;
            out.u64(*cursor)?;
            out.u64(*page)?;
            out.bool(*done)?;
            out.u32(entries.len() as u32)?;
            for node in entries {
                out.node(node)?;
            }
        }
        Response::Parent(node) => {
            out.u16(5)?;
            out.bool(node.is_some())?;
            if let Some(node) = node {
                out.node(node)?;
            }
        }
        Response::Opened {
            reader,
            length,
            revision,
        } => {
            out.u16(6)?;
            out.u64(*reader)?;
            out.u64(*length)?;
            out.blob(revision)?;
        }
        Response::Content { bytes, eof } => {
            out.u16(7)?;
            out.blob(bytes)?;
            out.bool(*eof)?;
        }
        Response::Volumes(volumes) => {
            out.u16(8)?;
            out.u32(volumes.len() as u32)?;
            for volume in volumes {
                out.text(&volume.id)?;
                out.text(&volume.display)?;
                out.address(&volume.root)?;
            }
        }
        Response::StorageKind(kind) => {
            out.u16(9)?;
            out.u8(*kind as u8)?;
        }
        Response::SpaceInfo { available, total } => {
            out.u16(10)?;
            out.u64(*available)?;
            out.u64(*total)?;
        }
        Response::Failed(failure) => {
            out.u16(11)?;
            out.failure(failure)?;
        }
        Response::VolumeLabel(label) => {
            out.u16(12)?;
            out.native_text(label)?;
        }
        Response::VolumeInformation(info) => {
            out.u16(13)?;
            out.bool(info.root.is_some())?;
            if let Some(root) = &info.root {
                out.address(root)?;
            }
            out.native_text(&info.label)?;
            out.native_text(&info.filesystem)?;
            out.native_text(&info.source)?;
            for value in [
                info.capacity.total,
                info.capacity.free,
                info.capacity.available,
            ] {
                out.bool(value.is_some())?;
                if let Some(value) = value {
                    out.u64(value)?;
                }
            }
            out.u8(info.storage as u8)?;
            out.bool(info.read_only.is_some())?;
            if let Some(value) = info.read_only {
                out.bool(value)?;
            }
            out.u32(info.properties.len() as u32)?;
            for property in &info.properties {
                out.u8(*property as u8)?;
            }
            out.u32(info.unavailable.len() as u32)?;
            for diagnostic in &info.unavailable {
                out.text(diagnostic)?;
            }
        }
    }
    Ok(())
}

/// Writes one bounded frame in two passes over the same immutable value: the first
/// only measures it, the second fills one allocation of exactly that size. A page
/// has thousands of fields, and SDK reply budgets charge the buffer's capacity, so
/// this avoids both per-field reallocation and retained spare capacity.
struct Writer {
    /// `None` while measuring.
    bytes: Option<Vec<u8>>,
    length: usize,
    maximum: usize,
}
impl Writer {
    fn frame(
        maximum: usize,
        write: impl Fn(&mut Self) -> Result<(), WireError>,
    ) -> Result<Vec<u8>, WireError> {
        let mut measure = Self {
            bytes: None,
            length: 0,
            maximum,
        };
        measure.put(PREFIX)?;
        write(&mut measure)?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(measure.length)
            .map_err(|_| WireError::Limit)?;
        let mut out = Self {
            bytes: Some(bytes),
            length: 0,
            maximum,
        };
        out.put(PREFIX)?;
        write(&mut out)?;
        let bytes = out.bytes.unwrap_or_default();
        debug_assert_eq!(bytes.len(), measure.length);
        Ok(bytes)
    }
    fn put(&mut self, bytes: &[u8]) -> Result<(), WireError> {
        let size = self
            .length
            .checked_add(bytes.len())
            .ok_or(WireError::Limit)?;
        if size > self.maximum {
            return Err(WireError::Limit);
        }
        self.length = size;
        if let Some(out) = &mut self.bytes {
            out.extend_from_slice(bytes);
        }
        Ok(())
    }
    fn u8(&mut self, value: u8) -> Result<(), WireError> {
        self.put(&[value])
    }
    fn u16(&mut self, value: u16) -> Result<(), WireError> {
        self.put(&value.to_le_bytes())
    }
    fn u32(&mut self, value: u32) -> Result<(), WireError> {
        self.put(&value.to_le_bytes())
    }
    fn u64(&mut self, value: u64) -> Result<(), WireError> {
        self.put(&value.to_le_bytes())
    }
    fn bool(&mut self, value: bool) -> Result<(), WireError> {
        self.u8(u8::from(value))
    }
    fn blob(&mut self, value: &[u8]) -> Result<(), WireError> {
        self.u64(value.len() as u64)?;
        self.put(value)
    }
    fn text(&mut self, value: &str) -> Result<(), WireError> {
        self.blob(value.as_bytes())
    }
    fn address(&mut self, value: &Address) -> Result<(), WireError> {
        self.u8(value.encoding as u8)?;
        self.blob(&value.bytes)
    }
    fn native_text(&mut self, value: &Option<NativeText>) -> Result<(), WireError> {
        self.bool(value.is_some())?;
        if let Some(value) = value {
            self.u8(value.encoding as u8)?;
            self.blob(&value.bytes)?;
        }
        Ok(())
    }
    fn rename_name(&mut self, value: &NativeText) -> Result<(), WireError> {
        self.u8(value.encoding as u8)?;
        self.blob(&value.bytes)
    }
    fn rename_object(&mut self, value: &RenameObject) -> Result<(), WireError> {
        self.blob(&value.identity)?;
        self.blob(&value.revision)?;
        self.rename_name(&value.name)?;
        self.u8(value.kind as u8)?;
        self.metadata(&value.metadata)
    }
    fn failure(&mut self, value: &Failure) -> Result<(), WireError> {
        self.u16(value.code as u16)?;
        self.bool(value.os_code.is_some())?;
        if let Some(code) = value.os_code {
            self.put(&code.to_le_bytes())?;
        }
        self.text(&value.message)
    }
    fn rename_recovery(&mut self, values: &[RenameRecovery]) -> Result<(), WireError> {
        self.u32(values.len() as u32)?;
        for value in values {
            self.u8(value.role as u8)?;
            self.address(&value.address)?;
            self.blob(&value.identity)?;
        }
        Ok(())
    }
    fn rename_outcome(&mut self, value: &RenameOutcome) -> Result<(), WireError> {
        match value {
            RenameOutcome::Ready => self.u8(0),
            RenameOutcome::Executing => self.u8(1),
            RenameOutcome::Conflict(value) => {
                self.u8(2)?;
                self.u64(value.token)?;
                self.rename_object(&value.target)?;
                self.bool(value.can_replace)
            }
            RenameOutcome::Unchanged(error) => {
                self.u8(3)?;
                self.failure(error)
            }
            RenameOutcome::Renamed {
                name,
                same_entry,
                recovery,
                durability_confirmed,
            } => {
                self.u8(4)?;
                self.rename_name(name)?;
                self.bool(*same_entry)?;
                self.rename_recovery(recovery)?;
                self.bool(*durability_confirmed)
            }
            RenameOutcome::RecoveryRequired {
                source_location,
                destination_name,
                recovery,
                error,
            } => {
                self.u8(5)?;
                self.u8(*source_location as u8)?;
                self.bool(destination_name.is_some())?;
                if let Some(name) = destination_name {
                    self.rename_name(name)?;
                }
                self.rename_recovery(recovery)?;
                self.failure(error)
            }
        }
    }
    fn metadata(&mut self, value: &Metadata) -> Result<(), WireError> {
        self.u16(
            u16::from(value.size.is_some())
                | (u16::from(value.modified.is_some()) << 1)
                | (u16::from(value.native_attributes.is_some()) << 2)
                | (u16::from(value.unix_mode.is_some()) << 3),
        )?;
        if let Some(size) = value.size {
            self.u64(size)?;
        }
        if let Some(time) = value.modified {
            self.put(&time.seconds.to_le_bytes())?;
            self.u32(time.nanos)?;
        }
        if let Some(attributes) = value.native_attributes {
            self.u32(attributes)?;
        }
        if let Some(mode) = value.unix_mode {
            self.u32(mode)?;
        }
        self.u8(value.compression as u8)
    }
    fn node(&mut self, value: &Node) -> Result<(), WireError> {
        self.u64(value.id)?;
        self.address(&value.address)?;
        self.u8(value.name_encoding as u8)?;
        self.blob(&value.raw_name)?;
        self.text(&value.display)?;
        self.u8(value.kind as u8)?;
        self.metadata(&value.metadata)
    }
}
