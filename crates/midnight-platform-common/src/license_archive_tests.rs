use super::*;
use std::io::{Cursor, Write};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

/// A ZIP of `entries` in order, deflated except the manifest, as the packager writes it.
pub(crate) fn archive_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, contents) in entries {
        let method = if *name == MANIFEST_NAME {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        writer
            .start_file(
                *name,
                SimpleFileOptions::default().compression_method(method),
            )
            .unwrap();
        writer.write_all(contents).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// The manifest of `components`: (folder, name, files below the folder).
pub(crate) fn manifest(components: &[(&str, &str, &[&str])]) -> String {
    let components: Vec<serde_json::Value> = components
        .iter()
        .map(|(folder, name, files)| {
            serde_json::json!({
                "folder": folder, "name": name, "version": "", "license": "MIT",
                "files": files.iter().map(|file| format!("{folder}/{file}")).collect::<Vec<_>>(),
            })
        })
        .collect();
    serde_json::json!({ "format": 1, "components": components }).to_string()
}

/// `licenses.zip` made from a `licenses` folder as the packager lays it out: every
/// folder below it is one component, and below `themes` every folder is one. Links
/// are left out, as a ZIP holds none.
pub(crate) fn seal(folder: &Path, archive: &Path) {
    fn files(folder: &Path, prefix: &str, out: &mut Vec<(String, Vec<u8>)>) {
        let mut entries: Vec<_> = fs::read_dir(folder).unwrap().flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = format!("{prefix}/{}", entry.file_name().to_string_lossy());
            let kind = entry.file_type().unwrap();
            if kind.is_file() {
                out.push((name, fs::read(entry.path()).unwrap()));
            } else if kind.is_dir() {
                files(&entry.path(), &name, out);
            }
        }
    }
    let mut components = Vec::new();
    let mut folders: Vec<_> = fs::read_dir(folder).unwrap().flatten().collect();
    folders.sort_by_key(|entry| entry.file_name());
    for entry in folders {
        if !entry.file_type().unwrap().is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "themes" {
            for theme in fs::read_dir(entry.path()).unwrap().flatten() {
                components.push((
                    format!("themes/{}", theme.file_name().to_string_lossy()),
                    theme.path(),
                ));
            }
        } else {
            components.push((name, entry.path()));
        }
    }
    let mut entries = Vec::new();
    let mut listed = Vec::new();
    for (component, path) in &components {
        let mut own = Vec::new();
        files(path, component, &mut own);
        listed.push(serde_json::json!({
            "folder": component, "name": component, "version": "", "license": "MIT",
            "files": own.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>(),
        }));
        entries.extend(own);
    }
    let manifest = serde_json::json!({ "format": 1, "components": listed }).to_string();
    let mut all: Vec<(&str, &[u8])> = vec![(MANIFEST_NAME, manifest.as_bytes())];
    all.extend(
        entries
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice())),
    );
    fs::write(archive, archive_bytes(&all)).unwrap();
}

fn write(directory: &Path, entries: &[(&str, &[u8])]) -> PathBuf {
    let path = directory.join(ARCHIVE_NAME);
    fs::write(&path, archive_bytes(entries)).unwrap();
    path
}

fn damaged(path: &Path) -> &'static str {
    match LicenseArchive::open(path) {
        Err(ArchiveProblem::Damaged(why)) => why,
        other => panic!("{path:?} opened as {other:?}"),
    }
}

use std::path::PathBuf;

#[test]
fn opening_lists_the_manifest_and_reading_inflates_one_entry() {
    let directory = tempfile::tempdir().unwrap();
    let manifest = manifest(&[
        (
            "demo-1.0.0",
            "demo",
            &["LICENSE-MIT", "LICENSES/Apache-2.0.txt"],
        ),
        ("themes/folke", "Tokyo Night palette", &["LICENSE"]),
    ]);
    let path = write(
        directory.path(),
        &[
            (MANIFEST_NAME, manifest.as_bytes()),
            ("demo-1.0.0/LICENSE-MIT", b"MIT terms"),
            ("demo-1.0.0/LICENSES/Apache-2.0.txt", b"Apache terms"),
            ("themes/folke/LICENSE", b"Apache License"),
        ],
    );
    let mut archive = LicenseArchive::open(&path).unwrap();
    assert_eq!(archive.len(), 2);
    let demo = archive.component("demo-1.0.0").unwrap();
    assert_eq!(demo.name, "demo");
    assert_eq!(
        demo.files,
        [
            "demo-1.0.0/LICENSE-MIT",
            "demo-1.0.0/LICENSES/Apache-2.0.txt"
        ]
    );
    assert!(archive.component("demo").is_none());
    assert_eq!(
        archive.read("themes/folke/LICENSE", 1024).unwrap(),
        (b"Apache License".to_vec(), false)
    );
    assert_eq!(
        archive.read("demo-1.0.0/LICENSE-MIT", 3).unwrap(),
        (b"MIT".to_vec(), true)
    );
    assert!(archive.read("absent", 1024).is_err());
}

#[test]
fn a_missing_archive_is_missing_and_anything_else_unreadable_is_damaged() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(ARCHIVE_NAME);
    assert_eq!(
        LicenseArchive::open(&path).unwrap_err(),
        ArchiveProblem::Missing
    );
    fs::create_dir(&path).unwrap();
    assert_eq!(damaged(&path), "it is not a regular file");
    fs::remove_dir(&path).unwrap();
    fs::write(&path, b"not a zip at all").unwrap();
    assert_eq!(damaged(&path), "it is no ZIP archive");
    // A download cut short: the central directory is gone.
    let manifest = manifest(&[("demo-1.0.0", "demo", &["LICENSE"])]);
    let whole = archive_bytes(&[
        (MANIFEST_NAME, manifest.as_bytes()),
        ("demo-1.0.0/LICENSE", b"terms"),
    ]);
    fs::write(&path, &whole[..whole.len() / 2]).unwrap();
    assert_eq!(damaged(&path), "it is no ZIP archive");
    // Larger than any release's archive: refused before its directory is read.
    let large = File::create(&path).unwrap();
    large.set_len(MAX_ARCHIVE_BYTES + 1).unwrap();
    drop(large);
    assert_eq!(damaged(&path), "it is too large");
}

#[test]
fn the_manifest_must_be_present_well_formed_and_true() {
    let directory = tempfile::tempdir().unwrap();
    let license: &[u8] = b"terms";
    let cases: [(&str, String); 7] = [
        ("its manifest cannot be read", String::new()),
        ("its manifest is malformed", "{not json".into()),
        (
            "its manifest has another format",
            manifest(&[("demo-1.0.0", "demo", &["LICENSE"])])
                .replace("\"format\":1", "\"format\":2"),
        ),
        (
            "its manifest lists a file it does not hold",
            manifest(&[("demo-1.0.0", "demo", &["LICENSE", "COPYING"])]),
        ),
        (
            "its manifest lists a file it does not hold",
            manifest(&[("other-1.0.0", "other", &["../demo-1.0.0/LICENSE"])]),
        ),
        (
            "its manifest lists a file it does not hold",
            manifest(&[("../escape", "escape", &["LICENSE"])]),
        ),
        (
            "its manifest lists a file it does not hold",
            manifest(&[
                ("demo-1.0.0", "demo", &["LICENSE"]),
                ("demo-1.0.0", "again", &["LICENSE"]),
            ]),
        ),
    ];
    for (why, manifest) in cases {
        let mut entries = vec![("demo-1.0.0/LICENSE", license)];
        if !manifest.is_empty() {
            entries.insert(0, (MANIFEST_NAME, manifest.as_bytes()));
        }
        let path = write(directory.path(), &entries);
        assert_eq!(damaged(&path), why, "{manifest}");
    }
}

#[test]
fn an_unsafe_entry_name_damages_the_whole_archive() {
    let directory = tempfile::tempdir().unwrap();
    let manifest = manifest(&[("demo-1.0.0", "demo", &["LICENSE"])]);
    for name in [
        "../evil",
        "/etc/passwd",
        "demo-1.0.0/../../evil",
        "demo-1.0.0\\..\\evil",
        "C:evil",
        "demo-1.0.0//LICENSE",
        "demo-1.0.0/./LICENSE",
        "a/b/c/d/e/f/g/h/i",
    ] {
        let path = write(
            directory.path(),
            &[
                (MANIFEST_NAME, manifest.as_bytes()),
                ("demo-1.0.0/LICENSE", b"terms"),
                (name, b"payload"),
            ],
        );
        assert_eq!(damaged(&path), "an entry has an unsafe name", "{name}");
    }
}

#[test]
fn an_entry_inflates_no_further_than_its_cap_and_a_corrupt_one_fails() {
    let directory = tempfile::tempdir().unwrap();
    let manifest = manifest(&[("big-1.0.0", "big", &["LICENSE", "NOTICE"])]);
    let huge = vec![b'x'; 8 * 1024 * 1024];
    let path = write(
        directory.path(),
        &[
            (MANIFEST_NAME, manifest.as_bytes()),
            ("big-1.0.0/LICENSE", &huge),
            ("big-1.0.0/NOTICE", b"CORRUPT-ME-PLEASE"),
        ],
    );
    let mut archive = LicenseArchive::open(&path).unwrap();
    let (bytes, cut) = archive.read("big-1.0.0/LICENSE", 64 * 1024).unwrap();
    assert!(cut);
    assert_eq!(bytes.len(), 64 * 1024);
    drop(archive);
    // Damage the deflated notice: its bytes no longer inflate to its checksum.
    let mut bytes = fs::read(&path).unwrap();
    let start = {
        let mut zip = ZipArchive::new(Cursor::new(bytes.clone())).unwrap();
        let entry = zip.by_name("big-1.0.0/NOTICE").unwrap();
        entry.data_start().unwrap() as usize
    };
    for byte in &mut bytes[start..start + 4] {
        *byte ^= 0x55;
    }
    fs::write(&path, &bytes).unwrap();
    let mut archive = LicenseArchive::open(&path).unwrap();
    assert!(archive.read("big-1.0.0/NOTICE", 1024).is_err());
    assert!(archive.read("big-1.0.0/LICENSE", 16).is_ok());
}

#[cfg(unix)]
#[test]
fn a_linked_archive_or_a_fifo_is_never_read() {
    use std::os::unix::fs::symlink;
    let directory = tempfile::tempdir().unwrap();
    let manifest = manifest(&[("demo-1.0.0", "demo", &["LICENSE"])]);
    let real = directory.path().join("real.zip");
    fs::write(
        &real,
        archive_bytes(&[
            (MANIFEST_NAME, manifest.as_bytes()),
            ("demo-1.0.0/LICENSE", b"SPOOFED"),
        ]),
    )
    .unwrap();
    let link = directory.path().join(ARCHIVE_NAME);
    symlink(&real, &link).unwrap();
    assert_eq!(damaged(&link), "it is not a regular file");
    // A FIFO would block a plain open; the type check refuses it first.
    let fifo = directory.path().join("fifo.zip");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(damaged(&fifo), "it is not a regular file");
}
