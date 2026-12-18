use midnight_core::{Cancellation, FsError, TransferLinkRepresentation};
use std::{ffi::OsString, os::unix::ffi::OsStringExt};

pub(super) fn native_name(raw: &[u8]) -> Result<OsString, FsError> {
    Ok(OsString::from_vec(raw.to_vec()))
}

pub(super) fn symbolic_link(
    _: &super::Source,
    target: &[u8],
    _: &Cancellation,
) -> Result<TransferLinkRepresentation, FsError> {
    TransferLinkRepresentation::linux_symbolic_link(target)
}
