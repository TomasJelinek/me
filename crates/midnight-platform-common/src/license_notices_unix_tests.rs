use super::*;
use std::os::unix::fs::symlink;

#[test]
fn a_linked_archive_or_inventory_is_never_read() {
    let root = tempfile::tempdir().unwrap();
    let outside = root.path().join("outside");
    write(
        &outside.join("licenses/demo-1.0.0/LICENSE"),
        "SPOOFED license text",
    );
    seal(&outside.join("licenses"), &outside.join("licenses.zip"));
    write(
        &outside.join("THIRD-PARTY.json"),
        r#"[{"name": "demo", "version": "1.0.0", "authors": ["Mallory"]}]"#,
    );
    let package_root = root.path().join("package");
    fs::create_dir_all(&package_root).unwrap();
    symlink(
        outside.join("licenses.zip"),
        package_root.join("licenses.zip"),
    )
    .unwrap();
    symlink(
        outside.join("THIRD-PARTY.json"),
        package_root.join("THIRD-PARTY.json"),
    )
    .unwrap();
    let sources = package(&package_root);
    let index = AuthorIndex::load(sources.inventory.as_deref());
    let notice = read_notice(&sources, &index, &request("demo", "1.0.0", None));
    assert!(notice.text.is_empty(), "{}", notice.text);
    assert!(notice.authors.is_empty());
    assert_eq!(notice.archive, LicenseArchiveState::Damaged);
    // A FIFO would block a plain open; the type check refuses it first.
    let fifo = root.path().join("fifo");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(status.success());
    assert!(read_regular(&fifo, 16).is_err());
}
