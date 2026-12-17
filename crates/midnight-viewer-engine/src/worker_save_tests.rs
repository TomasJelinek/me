use super::*;

fn read_all(file: &ViewedFile) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut buffer = vec![0; 3 * PIECE];
    loop {
        let count = file
            .content
            .read_at(bytes.len() as u64, &mut buffer)
            .unwrap();
        if count == 0 {
            return bytes;
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
}

#[test]
fn the_shown_file_is_handed_over_by_name_and_read_in_bounded_pieces() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("photo 文档.jpg");
    let expected: Vec<u8> = (0..(2 * PIECE + 17)).map(|value| value as u8).collect();
    std::fs::write(&path, &expected).unwrap();
    let captured = (1, Ok(CapturedFile::capture(&path).unwrap()));
    let file = viewed_file(Some(&captured), 1).unwrap();
    assert_eq!(file.name, "photo 文档.jpg");
    assert_eq!(file.content.length(), expected.len() as u64);
    let mut piece = vec![0; 3 * PIECE];
    assert_eq!(file.content.read_at(0, &mut piece).unwrap(), PIECE);
    assert_eq!(read_all(&file), expected);
}

#[test]
fn a_changed_file_fails_the_read_instead_of_saving_other_content() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("notes.txt");
    std::fs::write(&path, b"first").unwrap();
    let captured = (0, Ok(CapturedFile::capture(&path).unwrap()));
    let file = viewed_file(Some(&captured), 0).unwrap();
    std::fs::write(&path, b"second, longer").unwrap();
    let mut buffer = [0; 64];
    assert!(file.content.read_at(0, &mut buffer).is_err());
}

#[test]
fn nothing_is_handed_over_while_the_file_opens_or_after_its_capture_failed() {
    let other = (2, Err("gone".to_owned()));
    let reason = viewed_file(Some(&other), 1).unwrap_err();
    assert!(reason.contains("still opening"), "{reason}");
    assert!(viewed_file(None, 0).unwrap_err().contains("still opening"));
    let failed = (1, Err("The file was removed".to_owned()));
    assert_eq!(
        viewed_file(Some(&failed), 1).unwrap_err(),
        "This file cannot be saved: The file was removed"
    );
}
