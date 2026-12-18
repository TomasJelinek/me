use midnight_filesystem_api::{ErrorCode, Format, Kind};
use midnight_fs_archive::{Archive, Limits};
use std::io::{Cursor, Write};

fn tar_fixture() -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(5);
    header.set_mode(0o644);
    header.set_cksum();
    builder
        .append_data(
            &mut header,
            format!("{}日本語.txt", "long/".repeat(60)),
            &b"hello"[..],
        )
        .unwrap();
    let mut link = tar::Header::new_gnu();
    link.set_entry_type(tar::EntryType::Symlink);
    link.set_size(0);
    link.set_mode(0o777);
    link.set_cksum();
    builder
        .append_link(&mut link, "link", "../../secret")
        .unwrap();
    builder.into_inner().unwrap()
}
fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut writer = flate2::GzBuilder::new()
        .filename("../untrusted-name")
        .write(Vec::new(), flate2::Compression::default());
    writer.write_all(bytes).unwrap();
    writer.finish().unwrap()
}
#[test]
fn tar_gnu_long_names_and_links_are_preserved_without_following() {
    let mut archive = Archive::open(Format::Tar, tar_fixture(), Limits::default()).unwrap();
    let link = archive
        .list(1, 0)
        .unwrap()
        .into_iter()
        .find(|n| n.kind == Kind::SymbolicLink)
        .unwrap();
    assert!(!link.readable);
    assert_eq!(
        archive.read(link.id, 0, 16).unwrap_err().code,
        ErrorCode::Unsupported
    );
    let mut directory = 1;
    for _ in 0..60 {
        directory = archive
            .list(directory, 0)
            .unwrap()
            .into_iter()
            .find(|n| n.kind == Kind::Directory)
            .unwrap()
            .id;
    }
    let file = archive.list(directory, 0).unwrap().remove(0);
    assert_eq!(file.display, "日本語.txt");
    assert_eq!(archive.read(file.id, 0, 16).unwrap().0, b"hello");
}

fn check_link(format: Format, bytes: Vec<u8>, expected: &[u8]) {
    use midnight_fs_archive::storage::{MemoryStorage, Storage};
    use std::rc::Rc;
    let storage = Rc::new(MemoryStorage::default());
    let length = bytes.len() as u64;
    let mut archive = Archive::open_stream(
        format,
        Box::new(Cursor::new(bytes)),
        length,
        storage.clone(),
        Limits::default(),
    )
    .unwrap();
    let link = archive.list(1, 0).unwrap().remove(0);
    assert_eq!(link.kind, Kind::SymbolicLink);
    assert_eq!(link.size, Some(expected.len() as u64));
    assert!(!link.readable);
    assert_eq!(
        link.unreadable,
        Some(midnight_filesystem_api::Unreadable::Link)
    );
    let content = archive.prepare(link.id).unwrap();
    assert_eq!(content.length, expected.len() as u64);
    assert_eq!(
        storage
            .read(content.stage, content.offset, content.length as u32)
            .unwrap(),
        expected
    );
    assert_eq!(
        archive.read(link.id, 0, 16).unwrap_err().code,
        ErrorCode::Unsupported
    );
}

#[test]
fn tar_stages_the_gnu_or_pax_link_target_even_in_a_compressed_stream() {
    for pax in [false, true] {
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        let target = format!("./{}日本語.so", "long".repeat(32));
        if pax {
            tar.append_pax_extensions([("linkpath", target.as_bytes())])
                .unwrap();
        }
        tar.append_link(&mut header, "link", if pax { "short" } else { &target })
            .unwrap();
        let bytes = tar.into_inner().unwrap();
        check_link(Format::TarGzip, gzip(&bytes), target.as_bytes());
        check_link(Format::Tar, bytes, target.as_bytes());
    }
}

#[test]
fn tar_never_stages_a_hard_link_or_an_oversized_target() {
    let mut tar = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(0);
    header.set_entry_type(tar::EntryType::Link);
    tar.append_link(&mut header, "hard", "target").unwrap();
    header.set_entry_type(tar::EntryType::Symlink);
    tar.append_link(&mut header, "long", "a".repeat(4096))
        .unwrap();
    let mut archive =
        Archive::open(Format::Tar, tar.into_inner().unwrap(), Limits::default()).unwrap();
    let nodes = archive.list(1, 0).unwrap();
    assert_eq!(nodes.len(), 2);
    for node in nodes {
        assert_eq!(node.kind, Kind::Link);
        assert_eq!(
            archive.prepare(node.id).unwrap_err().code,
            ErrorCode::Unsupported
        );
    }
}

#[test]
fn zip_verifies_the_target_crc_before_staging_a_symlink() {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let target = "libaddress_sorting.so.1";
    zip.add_symlink(
        "libaddress_sorting.so",
        target,
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    let mut bytes = zip.finish().unwrap().into_inner();
    check_link(Format::Zip, bytes.clone(), target.as_bytes());
    let at = bytes
        .windows(target.len())
        .position(|w| w == target.as_bytes())
        .unwrap();
    bytes[at] ^= 1;
    let mut archive = Archive::open(Format::Zip, bytes, Limits::default()).unwrap();
    assert_eq!(archive.prepare(2).unwrap_err().code, ErrorCode::Corrupt);
}

#[test]
fn sevenzip_stages_a_posix_symlink_as_raw_bytes() {
    let mut writer = sevenz_rust2::ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
    let target = b"lib\xff.so.1";
    let mut entry = sevenz_rust2::ArchiveEntry::new_file("link");
    entry.has_windows_attributes = true;
    entry.windows_attributes = (0o120777 << 16) | 0x8000;
    writer.push_archive_entry(entry, Some(&target[..])).unwrap();
    check_link(
        Format::SevenZip,
        writer.finish().unwrap().into_inner(),
        target,
    );
}
#[test]
fn gzip_multimember_ignores_untrusted_fname_and_validates_trailer() {
    let mut bytes = gzip(b"hello");
    bytes.extend(gzip(b" world"));
    let mut archive = Archive::open(Format::Gzip, bytes.clone(), Limits::default()).unwrap();
    let node = archive.list(1, 0).unwrap().remove(0);
    assert_eq!(node.name, b"content");
    assert_eq!(archive.read(node.id, 0, 100).unwrap().0, b"hello world");
    let end = bytes.len();
    bytes[end - 5] ^= 1;
    assert!(Archive::open(Format::Gzip, bytes, Limits::default()).is_err());
}
#[test]
fn tar_gzip_is_a_standalone_format_and_truncated_inputs_fail() {
    let bytes = gzip(&tar_fixture());
    let archive = Archive::open(Format::TarGzip, bytes.clone(), Limits::default()).unwrap();
    assert_eq!(archive.list(1, 0).unwrap().len(), 2);
    assert!(
        Archive::open(
            Format::TarGzip,
            bytes[..bytes.len() - 3].to_vec(),
            Limits::default()
        )
        .is_err()
    );
}
#[test]
fn sevenzip_solid_members_are_read_once_then_addressed_independently() {
    let mut writer = sevenz_rust2::ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
    writer
        .push_archive_entries(
            vec![
                sevenz_rust2::ArchiveEntry::new_file("a.txt"),
                sevenz_rust2::ArchiveEntry::new_file("a.txt"),
            ],
            vec![
                sevenz_rust2::SourceReader::new(Cursor::new(b"first")),
                sevenz_rust2::SourceReader::new(Cursor::new(b"other")),
            ],
        )
        .unwrap();
    let bytes = writer.finish().unwrap().into_inner();
    let mut archive = Archive::open(Format::SevenZip, bytes.clone(), Limits::default()).unwrap();
    let entries = archive.list(1, 0).unwrap();
    assert_eq!(entries.len(), 2);
    assert_ne!(entries[0].id, entries[1].id);
    assert_eq!(archive.read(entries[1].id, 0, 5).unwrap().0, b"other");
    assert_eq!(archive.read(entries[0].id, 0, 5).unwrap().0, b"first");
    assert!(Archive::open(Format::SevenZip, bytes[..20].to_vec(), Limits::default()).is_err());
}
#[test]
fn high_expansion_ratio_is_supported_without_an_artificial_size_ceiling() {
    let bytes = gzip(&vec![0; 128 * 1024]);
    let mut archive = Archive::open(Format::Gzip, bytes, Limits::default()).unwrap();
    assert_eq!(archive.list(1, 0).unwrap()[0].size, Some(128 * 1024));
    assert_eq!(archive.read(2, 128 * 1024 - 1, 1).unwrap().0, [0]);
}
