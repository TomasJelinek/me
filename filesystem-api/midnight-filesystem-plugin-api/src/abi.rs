//! Synchronous C declarations; pointers are borrowed only during calls unless leased.
pub const ABI_MAJOR: u16 = 1;
pub const ABI_MINOR: u16 = 5;
/// The host minor that defines storage kind 4, `StorageKind::Local`. It adds no
/// capability: a provider that may report it requires this host minor in its manifest
/// and descriptor (the SDK's `entry_requiring_host_minor`), since an older host rejects
/// the value.
pub const LOCAL_STORAGE_HOST_MINOR: u16 = 4;
pub const KIND_FILESYSTEM: u32 = 2;
pub const ENTRY_SYMBOL: &std::ffi::CStr = c"midnight_filesystem_entry_v1";
pub type Status = u32;
pub const OK: Status = 0;
pub const INVALID: Status = 1;
pub const INCOMPATIBLE: Status = 2;
pub const BUSY: Status = 3;
pub const UNSUPPORTED: Status = 4;
pub const RESOURCE_LIMIT: Status = 5;
pub const UNKNOWN_HANDLE: Status = 6;
pub const SHUTTING_DOWN: Status = 7;
pub const PANICKED: Status = 8;
pub const CAP_BROWSE: u64 = 1;
pub const CAP_READ: u64 = 2;
pub const CAP_STAT: u64 = 4;
pub const CAP_VOLUMES: u64 = 8;
pub const CAP_STORAGE: u64 = 16;
pub const CAP_NATIVE_ADDRESS: u64 = 32;
pub const CAP_VOLUME_DETAILS: u64 = 64;
/// Explicit navigation handoff; requires host minor version 2.
pub const CAP_ACTIVATE: u64 = 128;
pub const CAP_REFRESH: u64 = 256;
pub const CAP_RESOLVE_TEXT: u64 = 512;
/// Prepared same-parent Rename; requires host minor version 3.
pub const CAP_PREPARED_RENAME: u64 = 1024;
/// Explicit authenticated activation. Requires host minor version 5.
pub const CAP_SIGN_IN: u64 = 2048;
/// Capabilities that ABI minor 1 defines. Older hosts reject their manifest spelling
/// before loading, so they do not raise the minimum host minor.
const MINOR_ONE_CAPABILITIES: u64 = CAP_VOLUME_DETAILS;
/// Capabilities that require host minor version 2.
const MINOR_TWO_CAPABILITIES: u64 = CAP_ACTIVATE | CAP_REFRESH | CAP_RESOLVE_TEXT;
/// Every capability this ABI minor defines; any other bit is unsupported.
const KNOWN_CAPABILITIES: u64 = CAP_BROWSE
    | CAP_READ
    | CAP_STAT
    | CAP_VOLUMES
    | CAP_STORAGE
    | CAP_NATIVE_ADDRESS
    | MINOR_ONE_CAPABILITIES
    | MINOR_TWO_CAPABILITIES
    | CAP_PREPARED_RENAME
    | CAP_SIGN_IN;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Slice {
    pub data: *const u8,
    pub len: u64,
}
impl Slice {
    pub fn validate(&self, maximum: u64) -> Result<(), Status> {
        if self.len > maximum || (self.len != 0 && self.data.is_null()) {
            Err(INVALID)
        } else {
            Ok(())
        }
    }
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Buffer {
    pub id: u64,
    pub bytes: Slice,
}
impl Buffer {
    pub fn validate(&self, maximum: u64) -> Result<(), Status> {
        self.bytes.validate(maximum)?;
        if self.id == 0 && self.bytes.len != 0 {
            Err(INVALID)
        } else {
            Ok(())
        }
    }
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Header {
    pub struct_size: u32,
    pub abi_major: u16,
    pub abi_minor: u16,
    pub kind: u32,
    pub minimum_host_minor: u16,
    pub reserved: u16,
}
impl Header {
    pub fn v1(struct_size: u32) -> Self {
        Self {
            struct_size,
            abi_major: ABI_MAJOR,
            abi_minor: ABI_MINOR,
            kind: KIND_FILESYSTEM,
            minimum_host_minor: 0,
            reserved: 0,
        }
    }
    /// Check a header read from `capacity` bytes against a structure of `required` bytes.
    /// Another ABI major or service kind is INCOMPATIBLE whatever its sizes, since its
    /// layout is not this one; only then are the sizes checked (INVALID when short),
    /// followed by the minimum host minor and reserved field (INCOMPATIBLE). This is the
    /// viewer API's order.
    pub fn validate(&self, capacity: u32, required: u32) -> Result<(), Status> {
        if required < size_of::<Header>() as u32 || capacity < size_of::<Header>() as u32 {
            return Err(INVALID);
        }
        if self.abi_major != ABI_MAJOR || self.kind != KIND_FILESYSTEM {
            return Err(INCOMPATIBLE);
        }
        if capacity < required || self.struct_size < required {
            return Err(INVALID);
        }
        if self.minimum_host_minor > ABI_MINOR || self.reserved != 0 {
            return Err(INCOMPATIBLE);
        }
        Ok(())
    }
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Cancellation {
    pub context: u64,
    pub cancelled: Option<unsafe extern "C" fn(u64) -> u32>,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Call {
    pub struct_size: u32,
    pub operation: u32,
    pub payload: Slice,
    pub cancel: Cancellation,
}
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub struct_size: u32,
    pub reserved: u32,
    pub request_bytes: u64,
    pub reply_bytes: u64,
    pub retained_buffer_bytes: u64,
    pub max_buffers: u32,
    pub max_calls: u32,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            struct_size: size_of::<Self>() as u32,
            reserved: 0,
            request_bytes: crate::DEFAULT_REQUEST_BYTES,
            reply_bytes: crate::DEFAULT_REPLY_BYTES,
            retained_buffer_bytes: 16 * 1024 * 1024,
            max_buffers: 64,
            max_calls: 8,
        }
    }
}
impl Config {
    pub fn validate(&self) -> Result<(), Status> {
        if self.struct_size < size_of::<Self>() as u32
            || self.reserved != 0
            || !(1..=crate::DEFAULT_REQUEST_BYTES).contains(&self.request_bytes)
            || !(1..=crate::DEFAULT_REPLY_BYTES).contains(&self.reply_bytes)
            || !(1..=16 * 1024 * 1024).contains(&self.retained_buffer_bytes)
            || self.retained_buffer_bytes < self.reply_bytes
            || !(1..=64).contains(&self.max_buffers)
            || !(1..=8).contains(&self.max_calls)
        {
            Err(INVALID)
        } else {
            Ok(())
        }
    }
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Api {
    pub header: Header,
    pub capabilities: u64,
    pub id: Slice,
    pub version: Slice,
    pub create: Option<unsafe extern "C" fn(*const Config, *mut u64) -> Status>,
    pub call: Option<unsafe extern "C" fn(u64, *const Call, *mut Buffer) -> Status>,
    pub release_buffer: Option<unsafe extern "C" fn(u64, u64) -> Status>,
    pub destroy: Option<unsafe extern "C" fn(u64) -> Status>,
}
pub type Entry = unsafe extern "C" fn(*mut Api, u32) -> Status;

// The v1 layout, checked when this crate compiles; `include/midnight_filesystem.h` asserts
// the same sizes and offsets for C.
const _: () = {
    assert!(
        size_of::<usize>() == 8,
        "filesystem ABI v1 supports 64-bit targets"
    );
    assert!(size_of::<Slice>() == 16 && align_of::<Slice>() == 8);
    assert!(size_of::<Buffer>() == 24 && align_of::<Buffer>() == 8);
    assert!(size_of::<Header>() == 16 && align_of::<Header>() == 4);
    assert!(size_of::<Cancellation>() == 16 && align_of::<Cancellation>() == 8);
    assert!(size_of::<Call>() == 40 && align_of::<Call>() == 8);
    assert!(size_of::<Config>() == 40 && align_of::<Config>() == 8);
    assert!(size_of::<Api>() == 88 && align_of::<Api>() == 8);
    assert!(std::mem::offset_of!(Call, payload) == 8);
    assert!(std::mem::offset_of!(Call, cancel) == 24);
    assert!(std::mem::offset_of!(Config, request_bytes) == 8);
    assert!(std::mem::offset_of!(Config, max_buffers) == 32);
    assert!(std::mem::offset_of!(Api, capabilities) == 16);
    assert!(std::mem::offset_of!(Api, id) == 24);
    assert!(std::mem::offset_of!(Api, version) == 40);
    assert!(std::mem::offset_of!(Api, create) == 56);
    assert!(std::mem::offset_of!(Api, destroy) == 80);
};
impl Api {
    /// Rejects unsupported capability bits and an extension advertised by a
    /// descriptor whose ABI minor is below the minor that defines it: 1 for
    /// VolumeDetails, 2 for Activate, Refresh and ResolveText, 3 for PreparedRename,
    /// and 5 for SignIn. Those extensions also require their defining host minor;
    /// VolumeDetails may keep 0.
    pub fn validate(&self, capacity: u32) -> Result<(), Status> {
        self.header.validate(capacity, size_of::<Self>() as u32)?;
        let host_minor = if self.capabilities & CAP_SIGN_IN != 0 {
            5
        } else if self.capabilities & CAP_PREPARED_RENAME != 0 {
            3
        } else if self.capabilities & MINOR_TWO_CAPABILITIES != 0 {
            2
        } else {
            0
        };
        let defining_minor = if self.capabilities & MINOR_ONE_CAPABILITIES != 0 {
            host_minor.max(1)
        } else {
            host_minor
        };
        if self.capabilities & !KNOWN_CAPABILITIES != 0
            || self.header.minimum_host_minor < host_minor
            || self.header.abi_minor < defining_minor
        {
            return Err(INCOMPATIBLE);
        }
        self.id.validate(128)?;
        self.version.validate(64)?;
        if self.id.len == 0
            || self.version.len == 0
            || self.create.is_none()
            || self.call.is_none()
            || self.release_buffer.is_none()
            || self.destroy.is_none()
        {
            Err(INVALID)
        } else {
            Ok(())
        }
    }
}
