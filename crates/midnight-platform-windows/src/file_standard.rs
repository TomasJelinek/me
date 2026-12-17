//! `FileStandardInfo` of a held handle, read without trusting its BOOLEAN members.
use std::{
    fs::File,
    io,
    mem::{offset_of, size_of},
    os::windows::io::AsRawHandle,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_STANDARD_INFO, FileStandardInfo, GetFileInformationByHandleEx,
};

/// `FILE_STANDARD_INFO` with its two BOOLEAN members as bytes. windows-sys declares them
/// `bool`, but a filesystem driver or an SMB server may send a byte other than 0 or 1,
/// which a Rust `bool` must never hold.
#[repr(C)]
#[derive(Default)]
struct Raw {
    _allocation_size: i64,
    _end_of_file: i64,
    number_of_links: u32,
    delete_pending: u8,
    directory: u8,
}

const _: () = {
    assert!(size_of::<Raw>() == size_of::<FILE_STANDARD_INFO>());
    assert!(offset_of!(Raw, _end_of_file) == offset_of!(FILE_STANDARD_INFO, EndOfFile));
    assert!(offset_of!(Raw, number_of_links) == offset_of!(FILE_STANDARD_INFO, NumberOfLinks));
    assert!(offset_of!(Raw, delete_pending) == offset_of!(FILE_STANDARD_INFO, DeletePending));
    assert!(offset_of!(Raw, directory) == offset_of!(FILE_STANDARD_INFO, Directory));
};

/// What `FileStandardInfo` reports for an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StandardInfo {
    /// The entry's names (hard links).
    pub links: u32,
    pub delete_pending: bool,
    pub directory: bool,
}

/// `FileStandardInfo` of the entry `file` holds; needs no access beyond the handle's.
pub(crate) fn standard_info(file: &File) -> io::Result<StandardInfo> {
    let mut raw = Raw::default();
    // SAFETY: file owns a live handle, and the writable output has FILE_STANDARD_INFO's
    // exact size and layout (asserted above) with byte members any value fits.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileStandardInfo,
            (&mut raw as *mut Raw).cast(),
            size_of::<Raw>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(StandardInfo {
        links: raw.number_of_links,
        delete_pending: raw.delete_pending != 0,
        directory: raw.directory != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn a_file_and_a_folder_report_their_links_and_kind() {
        let root = crate::test_fixtures::build_temp("midnight-standard-");
        let path = root.path().join("file");
        std::fs::write(&path, b"12345").unwrap();
        std::fs::hard_link(&path, root.path().join("alias")).unwrap();
        let info = standard_info(&File::open(&path).unwrap()).unwrap();
        assert_eq!(
            info,
            StandardInfo {
                links: 2,
                delete_pending: false,
                directory: false,
            }
        );
        let folder = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS)
            .open(root.path())
            .unwrap();
        assert!(standard_info(&folder).unwrap().directory);
    }
}
