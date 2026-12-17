//! Check the pinned decoder's block-only integrity path, independently of member CRCs.
use super::*;
use sevenz_rust2::{ArchiveWriter, EncoderConfiguration, SourceReader};
use std::io::Cursor;

fn solid_of(members: &[(&str, &[u8])]) -> Archive {
    let mut writer = ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
    writer.set_content_methods(vec![EncoderConfiguration::new(EncoderMethod::COPY)]);
    writer
        .push_archive_entries(
            members
                .iter()
                .map(|(name, _)| ArchiveEntry::new_file(name))
                .collect(),
            members
                .iter()
                .map(|(_, bytes)| SourceReader::new(Cursor::new(bytes.to_vec())))
                .collect(),
        )
        .unwrap();
    Archive::open(
        Format::SevenZip,
        writer.finish().unwrap().into_inner(),
        Limits::default(),
    )
    .unwrap()
}

fn solid() -> Archive {
    solid_of(&[("a", b"first"), ("b", b"other")])
}

fn empty_source() -> Reader {
    Reader::new(Box::new(Cursor::new(Vec::new())), 0)
}

#[test]
fn a_failed_decode_of_the_same_block_keeps_its_verified_siblings() {
    let mut archive = solid_of(&[("a", b"first"), ("b", b"other"), ("c", b"third")]);
    assert_eq!(archive.read(2, 0, 5).unwrap().0, b"first");
    let storage = archive.storage.clone();
    let content = archive.sevenzip_content.as_mut().unwrap();
    content.source = empty_source();
    // Decoding the block again (for example after the host evicted the lease of
    // `a`, or a cancelled preview) fails here, but must not discard `b` and `c`.
    assert_eq!(
        content.decode(2, storage, None).unwrap_err().code,
        ErrorCode::Corrupt
    );
    assert_eq!(archive.read(4, 0, 5).unwrap().0, b"third");
    assert_eq!(archive.read(3, 0, 5).unwrap().0, b"other");
}

#[test]
fn block_only_crc_is_verified_before_even_an_early_member_is_published() {
    for corrupt in [false, true] {
        let mut archive = solid();
        let content = archive.sevenzip_content.as_mut().unwrap();
        for file in &mut content.metadata.files {
            file.has_crc = false;
        }
        // Writer fixtures carry member CRCs. Exercise the alternate legal index form:
        // only one block CRC, covering the ten ASCII bytes "firstother".
        content.metadata.blocks[0].has_crc = true;
        content.metadata.blocks[0].crc = 0x738f_fa0f;
        if corrupt {
            content.metadata.blocks[0].crc ^= 1;
            assert_eq!(archive.read(2, 0, 1).unwrap_err().code, ErrorCode::Corrupt);
            assert!(archive.contents.is_empty());
            let content = archive.sevenzip_content.as_ref().unwrap();
            assert!(
                content.retained.members.is_empty(),
                "an unverified sibling must never be retained"
            );
        } else {
            assert_eq!(archive.read(2, 0, 1).unwrap().0, b"f");
        }
    }
}

#[test]
fn short_decode_is_rejected_even_when_no_checksum_is_present() {
    let mut archive = solid();
    let content = archive.sevenzip_content.as_mut().unwrap();
    for file in &mut content.metadata.files {
        file.has_crc = false;
    }
    content.metadata.blocks[0].has_crc = false;
    content.source = empty_source();
    assert_eq!(archive.read(2, 0, 1).unwrap_err().code, ErrorCode::Corrupt);
    assert!(archive.contents.is_empty());
}

#[test]
fn verified_solid_siblings_are_served_without_another_block_pass() {
    let mut archive = solid();
    assert_eq!(archive.read(2, 0, 1).unwrap().0, b"f");
    // The sibling was verified with the block: no source bytes are needed for it.
    archive.sevenzip_content.as_mut().unwrap().source = empty_source();
    assert_eq!(archive.read(3, 0, 5).unwrap().0, b"other");
    let content = archive.sevenzip_content.as_ref().unwrap();
    assert!(content.retained.members.is_empty());
    assert_eq!(content.retained.cost, 0);
    assert_eq!(archive.read(2, 0, 5).unwrap().0, b"first");
}

#[test]
fn a_cancelled_retained_sibling_retries_without_reading_the_source() {
    struct CancelSecondAppend;
    impl Storage for CancelSecondAppend {
        fn begin(&self, _: StagePurpose, _: Option<u64>, _: u64) -> io::Result<u64> {
            Ok(1)
        }
        fn append(&self, _: u64, offset: u64, bytes: &[u8]) -> io::Result<()> {
            if offset == 0 {
                assert_eq!(bytes.len(), MAX_READ as usize);
                Ok(())
            } else {
                assert_eq!(offset, u64::from(MAX_READ));
                assert_eq!(bytes, b"end");
                Err(io::ErrorKind::Interrupted.into())
            }
        }
        fn seal(&self, _: u64, _: u64) -> io::Result<()> {
            panic!("a cancelled stage cannot be sealed")
        }
        fn read(&self, _: u64, _: u64, _: u32) -> io::Result<Vec<u8>> {
            panic!("a cancelled stage cannot be read")
        }
    }
    let mut sibling = vec![3; MAX_READ as usize];
    sibling.extend_from_slice(b"end");
    let mut archive = solid_of(&[("a", b"first"), ("b", &sibling)]);
    archive.prepare(2).unwrap();
    let content = archive.sevenzip_content.as_mut().unwrap();
    content.source = empty_source();
    let error = content
        .decode(3, Rc::new(CancelSecondAppend), None)
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::Cancelled);
    assert_eq!(
        archive.read(3, u64::from(MAX_READ) - 1, 4).unwrap().0,
        b"\x03end"
    );
}

/// A solid archive of the five members "0" to "4" (IDs 2 to 6), ten bytes each.
fn five_members() -> Archive {
    let names = ["0", "1", "2", "3", "4"];
    let members: Vec<(&str, Vec<u8>)> = names
        .iter()
        .map(|name| (*name, name.repeat(10).into_bytes()))
        .collect();
    let members: Vec<(&str, &[u8])> = members
        .iter()
        .map(|(name, bytes)| (*name, bytes.as_slice()))
        .collect();
    solid_of(&members)
}

#[test]
fn retention_prefers_later_siblings_within_its_window() {
    let mut content = five_members().sevenzip_content.unwrap();
    let planned_after = |content: &mut Content, requested, staged: &[usize]| {
        content.staged = staged.iter().copied().collect();
        let mut planned: Vec<_> = content.retention(0, requested).into_keys().collect();
        planned.sort();
        planned
    };
    let planned = |content: &mut Content, requested| planned_after(content, requested, &[]);
    assert_eq!(planned(&mut content, 2), [0, 1, 3, 4]);
    // Members of a large block: the window holds exactly two siblings, later ones first.
    for file in &mut content.metadata.files {
        file.size = RETAINED_SIBLINGS / 2 - RETAINED_ENTRY_COST;
    }
    assert_eq!(planned(&mut content, 2), [3, 4]);
    // Copying out from the first member keeps the next two; the fourth decodes again.
    assert_eq!(planned(&mut content, 0), [1, 2]);
    // Reading backward: members already staged come last, so the window goes to the
    // earlier members still to come.
    assert_eq!(planned_after(&mut content, 2, &[3, 4]), [0, 1]);
    assert_eq!(planned_after(&mut content, 1, &[2, 3, 4]), [0, 2]);
    // Reading staged members again (the host dropped their stages) keeps the usual order.
    assert_eq!(planned_after(&mut content, 2, &[0, 1, 2, 3, 4]), [3, 4]);
    assert_eq!(planned(&mut content, 4), [2, 3]);
    // Siblings still retained from an earlier decode count against the window.
    content.retained.cost = RETAINED_SIBLINGS / 2;
    assert_eq!(planned(&mut content, 0), [1]);
    content.retained.cost = 0;
    for file in &mut content.metadata.files {
        file.size = RETAINED_SIBLINGS;
    }
    assert!(content.retention(0, 2).is_empty());
}

#[test]
fn reading_a_block_backward_through_prepare_decodes_it_once_per_window() {
    let mut archive = five_members();
    let content = archive.sevenzip_content.as_mut().unwrap();
    // Leave room for exactly two of the ten-byte siblings beside the first decode.
    content.retained.block = Some(0);
    content.retained.cost = RETAINED_SIBLINGS - 2 * (10 + RETAINED_ENTRY_COST);
    // The production worker stages each member with `prepare` and never fills
    // `Archive::contents`: the host serves the stage.
    let expected = |id: u64| ((id - 2).to_string().repeat(10)).into_bytes();
    let staged = |archive: &mut Archive, id: u64| {
        let content = archive.prepare(id).unwrap();
        let bytes = archive
            .storage
            .read(content.stage, content.offset, content.length as u32)
            .unwrap();
        assert_eq!(bytes, expected(id), "member {id}");
    };
    // The first decode keeps "3" and "2"; the second, for "1", keeps "0" before the
    // later members it would otherwise prefer, which are already staged.
    for id in [6, 5, 4, 3] {
        staged(&mut archive, id);
    }
    assert!(archive.contents.is_empty());
    archive.sevenzip_content.as_mut().unwrap().source = empty_source();
    staged(&mut archive, 2);
}

#[test]
fn an_undecodable_block_only_makes_its_own_members_unreadable() {
    let mut writer = ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
    writer.set_content_methods(vec![EncoderConfiguration::new(EncoderMethod::COPY)]);
    for (name, bytes) in [("a", b"first"), ("b", b"other")] {
        writer
            .push_archive_entry(ArchiveEntry::new_file(name), Some(Cursor::new(bytes)))
            .unwrap();
    }
    let bytes = writer.finish().unwrap().into_inner();
    let length = bytes.len() as u64;
    let mut source = Reader::new(Box::new(Cursor::new(bytes)), length);
    let mut metadata = sevenz_rust2::Archive::read(&mut source, &Password::empty()).unwrap();
    assert_eq!(metadata.blocks.len(), 2);
    let mut archive = Archive::empty(
        Rc::new(storage::MemoryStorage::default()),
        Limits::default(),
        source.failures(),
    );
    assert!(
        archive
            .block_access(&metadata.blocks[1], MAX_DICTIONARY)
            .is_none()
    );
    let limited = archive.block_access(&metadata.blocks[1], MAX_DICTIONARY + 1);
    assert_eq!(limited.map(|access| access.reason), Some(Reason::Limit));
    // An empty method ID stands for any codec the worker does not enable (PPMd...).
    metadata.blocks[1].coders = vec![sevenz_rust2::Coder::default()];
    archive.index_sevenzip(source, metadata).unwrap();
    let nodes = archive.list(1, 0).unwrap();
    assert_eq!(
        nodes.iter().map(|node| node.readable).collect::<Vec<_>>(),
        [true, false]
    );
    // The unreadable member keeps the length its index declares, and says why.
    assert_eq!(nodes[1].size, Some(5));
    assert_eq!(
        nodes[1].unreadable,
        Some(midnight_filesystem_api::Unreadable::Compression(
            "an unknown method".into()
        ))
    );
    assert_eq!(archive.read(nodes[0].id, 0, 5).unwrap().0, b"first");
    let error = archive.read(nodes[1].id, 0, 5).unwrap_err();
    assert_eq!(error.code, ErrorCode::Unsupported);
    assert!(
        error.message.contains("an unknown method"),
        "{}",
        error.message
    );
}

#[test]
fn coders_are_named_as_users_know_them() {
    assert_eq!(coder_name(EncoderMethod::ID_PPMD), "PPMd");
    assert_eq!(coder_name(EncoderMethod::ID_BZIP2), "BZIP2");
    assert_eq!(coder_name(&[0x7f, 0x01]), "method 7F01");
    assert_eq!(coder_name(&[]), "an unknown method");
}

#[test]
fn dictionary_budget_uses_public_coder_properties() {
    // 7-Zip's normal level: LZMA2 property 24 is a 16 MiB dictionary.
    assert_eq!(
        coder_dictionary(EncoderMethod::ID_LZMA2, &[24], 0),
        16 << 20
    );
    assert_eq!(
        coder_dictionary(EncoderMethod::ID_LZMA2, &[25], 0),
        24 << 20
    );
    assert_eq!(
        coder_dictionary(EncoderMethod::ID_LZMA2, &[40], 0),
        u64::from(u32::MAX)
    );
    assert!(coder_dictionary(EncoderMethod::ID_LZMA2, &[34], 0) > MAX_DICTIONARY);
    // Malformed properties are rejected by the decoder itself when read.
    assert_eq!(coder_dictionary(EncoderMethod::ID_LZMA2, &[41], 0), 0);
    assert_eq!(coder_dictionary(EncoderMethod::ID_LZMA2, &[], 0), 0);
    // LZMA keeps at most its own output as history.
    let lzma = [0x5d, 0, 0, 0, 0x40];
    assert_eq!(
        coder_dictionary(EncoderMethod::ID_LZMA, &lzma, u64::MAX),
        1 << 30
    );
    assert_eq!(coder_dictionary(EncoderMethod::ID_LZMA, &lzma, 1000), 1000);
    assert_eq!(coder_dictionary(EncoderMethod::ID_LZMA, &lzma[..4], 0), 0);
    assert_eq!(coder_dictionary(EncoderMethod::ID_COPY, &[], 1 << 40), 0);
}

/// When the unlocked names of a 7z archive cannot be indexed (a damaged header behind a
/// correct password), nothing indexed in part stays: listing, reading and unlocking
/// again all report that failure instead of a partial list or "no byte content".
#[test]
fn a_failed_index_after_unlock_leaves_the_archive_reporting_its_damage() {
    let mut archive = solid();
    assert!(archive.list(1, 0).is_ok());
    archive.discard_failed_index(&Error::new(ErrorCode::Corrupt, "damaged header"));
    for error in [
        archive.list(1, 0).err().unwrap(),
        archive.prepare(2).err().unwrap(),
        archive
            .unlock(midnight_filesystem_api::Password::new(b"secret".to_vec()))
            .err()
            .unwrap(),
    ] {
        assert_eq!(error.code, ErrorCode::Corrupt);
        assert_eq!(error.message, "damaged header");
    }
}

#[test]
fn method_names_are_kept_once_and_never_past_the_index_type() {
    let mut archive = Archive::empty(
        Rc::new(storage::MemoryStorage::default()),
        Limits::default(),
        empty_source().failures(),
    );
    assert_eq!(archive.compression("PPMd"), Reason::Compression(0));
    assert_eq!(archive.compression("Brotli"), Reason::Compression(1));
    assert_eq!(archive.compression("PPMd"), Reason::Compression(0));
    for number in 2..=u16::MAX {
        assert_eq!(
            archive.compression(&format!("method {number}")),
            Reason::Compression(number)
        );
    }
    // A name beyond what the index holds makes its members beyond bounds, and is not
    // kept; names already kept still resolve.
    assert_eq!(archive.compression("one more"), Reason::Limit);
    assert_eq!(archive.methods.len(), usize::from(u16::MAX) + 1);
    assert_eq!(archive.compression("Brotli"), Reason::Compression(1));
}
