//! Optional kernel writeback for an unnamed regular-file stage.
use std::{fs::File, io, os::fd::AsRawFd};

#[allow(unsafe_code)]
pub(super) fn prepare(file: &File) -> io::Result<bool> {
    let flags = libc::SYNC_FILE_RANGE_WRITE | libc::SYNC_FILE_RANGE_WAIT_AFTER;
    // SAFETY: this is a live unnamed regular file. Both zero offsets select the whole
    // file. The flags wait for its submitted data pages, which contain the size-bounded
    // stage. The checked fsync still persists required metadata and flushes disk caches.
    let result = unsafe { libc::sync_file_range(file.as_raw_fd(), 0, 0, flags) };
    if result == 0 {
        return Ok(true);
    }
    let failure = io::Error::last_os_error();
    match failure.raw_os_error() {
        Some(libc::ENOSYS | libc::EOPNOTSUPP | libc::EINVAL | libc::EINTR) => Ok(false),
        _ => Err(failure),
    }
}
