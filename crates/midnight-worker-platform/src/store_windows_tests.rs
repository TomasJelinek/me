use super::*;

/// The SDDL of `path`'s owner and DACL.
fn security(path: &Path) -> String {
    let file = OpenOptions::new()
        .access_mode(READ_CONTROL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .unwrap();
    let information = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut raw = ptr::null_mut();
    // SAFETY: a live handle opened for READ_CONTROL; the descriptor is freed below.
    let result = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            information,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut raw,
        )
    };
    assert_eq!(result, 0);
    let descriptor = Descriptor(raw);
    text(&descriptor, information)
}

/// The SDDL of `descriptor`'s parts named by `information`.
fn text(descriptor: &Descriptor, information: u32) -> String {
    let mut text = ptr::null_mut();
    let mut length = 0;
    // SAFETY: a live descriptor; Win32 allocates the terminated string it returns.
    assert_ne!(
        unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor.0,
                SDDL_REVISION_1,
                information,
                &mut text,
                &mut length,
            )
        },
        0
    );
    let _text = Descriptor(text.cast());
    // SAFETY: Win32 wrote `length` units, its terminator included.
    let units = unsafe { std::slice::from_raw_parts(text, length as usize) };
    String::from_utf16(units)
        .unwrap()
        .trim_end_matches('\0')
        .to_owned()
}

/// `sid` as a descriptor's SDDL names it: a well-known account by its alias (the built-in
/// Administrator, which CI's Windows runners use, is `LA`), any other by its SID.
fn as_written(sid: &str) -> String {
    let owner: Vec<u16> = format!("O:{sid}").encode_utf16().chain([0]).collect();
    let mut raw = ptr::null_mut();
    // SAFETY: a terminated SDDL and a valid output, freed below.
    assert_ne!(
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                owner.as_ptr(),
                SDDL_REVISION_1,
                &mut raw,
                ptr::null_mut(),
            )
        },
        0
    );
    let descriptor = Descriptor(raw);
    text(&descriptor, OWNER_SECURITY_INFORMATION)
        .strip_prefix("O:")
        .expect("an owner")
        .to_owned()
}

fn temporary_root() -> tempfile::TempDir {
    // As the integration tests: a root whose path has no link or reparse point.
    match std::env::var_os("MIDNIGHT_NATIVE_TEST_ROOT") {
        Some(root) => tempfile::tempdir_in(root).unwrap(),
        None => tempfile::tempdir().unwrap(),
    }
}

/// WP8 of the plugin review: every folder the root walk creates is owned by this process's
/// user and grants that user and SYSTEM, by name, to what it will contain. A folder made
/// only for Owner Rights would refuse this user once an elevated run made it.
#[test]
fn created_folders_are_owned_by_and_granted_to_the_user_by_name() {
    let temporary = temporary_root();
    let path = temporary.path().join("outer").join("cache");
    let root = Root::open(&path).unwrap();
    assert_eq!(as_written("S-1-5-18"), "SY");
    let user = as_written(&User::current().unwrap().sddl().unwrap());
    for folder in [temporary.path().join("outer"), path.clone()] {
        let sddl = security(&folder);
        assert!(sddl.starts_with(&format!("O:{user}D:P")), "{sddl}");
        assert!(sddl.contains(&format!("(A;OICI;FA;;;{user})")), "{sddl}");
        assert!(sddl.contains("(A;OICI;FA;;;SY)"), "{sddl}");
        assert!(!sddl.contains(";;;OW)"), "{sddl}");
    }
    // A file inside, and a bucket, inherit or carry the grant whoever comes to own them.
    let mut temporary_file = root.temporary().unwrap();
    use std::io::Write;
    temporary_file.file.write_all(b"record").unwrap();
    let name = "0".repeat(64) + ".mtc";
    root.publish(temporary_file, &name).unwrap();
    let sddl = security(&path.join(&name));
    assert!(sddl.contains(&format!(";FA;;;{user})")), "{sddl}");
    let bucket = root.bucket("00", true).unwrap().expect("a created bucket");
    let sddl = security(bucket.path());
    assert!(sddl.starts_with(&format!("O:{user}D:P")), "{sddl}");
    assert!(sddl.contains(&format!("(A;OICI;FA;;;{user})")), "{sddl}");
}

/// Folders made before the user was named, for Owner Rights and SYSTEM, still open.
#[test]
fn folders_made_for_owner_rights_still_open() {
    let temporary = temporary_root();
    let path = temporary.path().join("cache");
    let sddl: Vec<u16> = "D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)"
        .encode_utf16()
        .chain([0])
        .collect();
    let mut raw = ptr::null_mut();
    // SAFETY: a fixed terminated SDDL and a valid output, freed below.
    assert_ne!(
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut raw,
                ptr::null_mut(),
            )
        },
        0
    );
    let descriptor = Descriptor(raw);
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: a terminated path and the descriptor above, alive for the call.
    assert_ne!(unsafe { CreateDirectoryW(wide.as_ptr(), &attributes) }, 0);
    Root::open(&path).unwrap();
}

/// A folder that grants anyone else is refused.
#[test]
fn a_folder_that_grants_others_is_refused() {
    let temporary = temporary_root();
    let path = temporary.path().join("shared");
    fs::create_dir(&path).unwrap();
    // The temporary folder's inherited DACL names more than this user and SYSTEM.
    let error = Root::open(&path)
        .err()
        .expect("an inherited DACL is not private");
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
}
