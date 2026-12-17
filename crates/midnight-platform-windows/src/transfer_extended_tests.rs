use super::*;
use std::os::windows::fs::OpenOptionsExt;

fn fixture() -> tempfile::TempDir {
    let root = std::env::temp_dir().join("midnight-extended");
    std::fs::create_dir_all(&root).unwrap();
    tempfile::tempdir_in(root).unwrap()
}

/// Write the EAs `attributes` to `path` through a FILE_WRITE_EA handle.
fn set_eas(path: &Path, attributes: &[(Vec<u8>, Vec<u8>)]) {
    let file = std::fs::OpenOptions::new()
        .access_mode(FILE_WRITE_EA | SYNCHRONIZE)
        .share_mode(SHARE_ALL)
        .open(path)
        .unwrap();
    let list = build(attributes).unwrap();
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: a live FILE_WRITE_EA handle and a complete EA list of the given length.
    let code = unsafe {
        NtSetEaFile(
            file.as_raw_handle(),
            &mut status,
            list.as_ptr().cast(),
            list.len() as u32,
        )
    };
    assert!(code >= 0, "NtSetEaFile {code:#x}");
}

/// Everyone (S-1-1-0) may read: one explicit ACCESS_ALLOWED_ACE.
fn everyone_reads() -> Vec<u8> {
    let mut ace = vec![0, 0, 20, 0];
    ace.extend_from_slice(&0x0012_0089_u32.to_le_bytes());
    ace.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0]);
    ace
}

/// Give `path` an explicit entry in front of its inherited ones.
fn add_explicit(path: &Path) {
    let file = std::fs::OpenOptions::new()
        .access_mode(READ_CONTROL | WRITE_DAC)
        .share_mode(SHARE_ALL)
        .open(path)
        .unwrap();
    let current = security(&file, path).unwrap();
    let now = parts(&current, path).unwrap();
    let dacl = now.dacl.unwrap();
    let mut entries = everyone_reads();
    entries.extend(aces(dacl, false).unwrap());
    entries.extend(aces(dacl, true).unwrap());
    // SAFETY: the ACL is valid within its storage.
    let list = acl(unsafe { (*dacl).AclRevision }, &entries).unwrap();
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let pointer: PSECURITY_DESCRIPTOR = (&mut descriptor as *mut SECURITY_DESCRIPTOR).cast();
    // SAFETY: an absolute descriptor whose ACL outlives the call.
    let set = unsafe {
        InitializeSecurityDescriptor(pointer, 1) != 0
            && SetSecurityDescriptorDacl(pointer, 1, list.as_ptr().cast(), 0) != 0
            && SetSecurityDescriptorControl(pointer, SE_DACL_AUTO_INHERITED, SE_DACL_AUTO_INHERITED)
                != 0
            && SetKernelObjectSecurity(file.as_raw_handle(), DACL_SECURITY_INFORMATION, pointer)
                != 0
    };
    assert!(set, "{}", io::Error::last_os_error());
}

fn explicit_aces(path: &Path) -> Vec<u8> {
    let file = std::fs::OpenOptions::new()
        .access_mode(READ_CONTROL)
        .share_mode(SHARE_ALL)
        .open(path)
        .unwrap();
    let storage = security(&file, path).unwrap();
    aces(parts(&storage, path).unwrap().dacl.unwrap(), false).unwrap()
}

#[test]
fn ea_lists_are_built_and_parsed_alike() {
    let attributes = vec![
        (b"MIDNIGHT.A".to_vec(), b"one".to_vec()),
        (b"B".to_vec(), vec![0, 1, 2, 3, 4]),
    ];
    let list = build(&attributes).unwrap();
    let parsed: Vec<_> = parse(&list)
        .unwrap()
        .into_iter()
        .map(|entry| (entry.name.to_vec(), entry.value.to_vec()))
        .collect();
    assert_eq!(parsed, attributes);
    assert!(parse(&list[..list.len() - 1]).is_none());
    assert!(is_system(b"$KERNEL.PURGE.SEC.FILEHASH") && !is_system(b"$KERNELX"));
}

/// A copy gets the source's EAs and explicit access entries; `$KERNEL.*` EAs are not
/// named, and a file without EAs names none.
#[test]
fn extended_attributes_and_explicit_permissions_reach_the_copy() {
    let temp = fixture();
    let source = temp.path().join("source.txt");
    let target = temp.path().join("target.txt");
    std::fs::write(&source, b"data").unwrap();
    std::fs::write(&target, b"data").unwrap();
    let open = |path: &Path| std::fs::File::open(path).unwrap();
    assert!(ea_names(&open(&source), &source).unwrap().is_empty());
    let attributes = vec![(b"MIDNIGHT.ORIGIN".to_vec(), b"test value".to_vec())];
    set_eas(&source, &attributes);
    add_explicit(&source);
    assert_eq!(
        ea_names(&open(&source), &source).unwrap(),
        ["MIDNIGHT.ORIGIN"]
    );
    let metadata = read(&open(&source), &source).unwrap();
    assert_eq!(metadata.attributes, attributes);
    assert!(!explicit_aces(&source).is_empty());
    assert_ne!(explicit_aces(&source), explicit_aces(&target));
    apply(&open(&target), &target, &metadata).unwrap();
    let copied = read(&open(&target), &target).unwrap();
    assert_eq!(copied.attributes, attributes);
    assert_eq!(explicit_aces(&target), explicit_aces(&source));
}

#[test]
fn accepting_an_extended_attribute_loss_keeps_the_named_stream_verification() {
    let temp = fixture();
    let path = temp.path().join("download.bin");
    std::fs::write(&path, b"data").unwrap();
    let zone = b"[ZoneTransfer]\r\nZoneId=3\r\n";
    std::fs::write(temp.path().join("download.bin:Zone.Identifier"), zone).unwrap();
    set_eas(&path, &[(b"MIDNIGHT.ORIGIN".to_vec(), b"value".to_vec())]);

    let cancel = Cancellation::default();
    let mut source = crate::transfer::source::Source::open_for_move(
        Arc::new(native::open_parent(temp.path()).unwrap()),
        temp.path().to_owned(),
        path.file_name().unwrap(),
        CopyLinkPolicy::Reject,
        &cancel,
    )
    .unwrap();
    let copied = source.copied_streams();
    let extras = midnight_core::TransferExtras::default();
    // A previous proposal for a destination without streams must not carry over.
    let without_streams = source.uncarried(extras, false, &cancel).unwrap();
    assert_eq!(
        without_streams.dropped,
        ["alternate data stream \"Zone.Identifier\""]
    );

    let loss = source.uncarried(extras, true, &cancel).unwrap();
    assert_eq!(loss.asked, ["extended attribute \"MIDNIGHT.ORIGIN\""]);
    assert!(loss.dropped.is_empty());
    source.accept_uncarried();
    let streams = source.named_streams(&cancel);
    assert_eq!(
        streams,
        [midnight_core::TransferNamedStream {
            name: ":Zone.Identifier:$DATA".into(),
            data: zone.to_vec(),
        }]
    );
    // The Move capture must still require the copy's stream readback proof.
    let file = source.native_file();
    assert!(!copied.carries(&file));
    source.named_streams_copied(&streams);
    assert!(copied.carries(&file));
}
