#[cfg(any(target_os = "linux", test))]
use midnight_core::EntryMetadata;

// POSIX mode bits carry no Hidden/System attributes. Do not infer them from names.
#[cfg(target_os = "linux")]
pub(crate) fn dim_icon(_metadata: &EntryMetadata) -> bool {
    false
}

#[cfg(target_os = "linux")]
pub(crate) fn explanation(_metadata: &EntryMetadata) -> String {
    String::new()
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn fields(metadata: &EntryMetadata) -> Vec<(&'static str, String)> {
    let Some(mode) = metadata.unix_mode else {
        return Vec::new();
    };
    vec![permission_field(file_type(mode), mode)]
}

#[cfg(target_os = "linux")]
pub(super) fn column_value(metadata: &EntryMetadata) -> Option<String> {
    metadata
        .unix_mode
        .map(|mode| permission_text(file_type(mode), mode))
}

#[cfg(any(target_os = "linux", test))]
fn file_type(mode: u32) -> char {
    match mode & 0o170000 {
        0o040000 => 'd',
        0o120000 => 'l',
        0o020000 => 'c',
        0o060000 => 'b',
        0o010000 => 'p',
        0o140000 => 's',
        _ => '-',
    }
}

pub(super) fn permission_field(kind: char, mode: u32) -> (&'static str, String) {
    let mut text = permission_text(kind, mode);
    text.push_str(&format!(" ({:04o})", mode & 0o7777));
    ("Permissions", text)
}

pub(super) fn permission_text(kind: char, mode: u32) -> String {
    let mut text = String::from(kind);
    for (read, write, execute, special, special_on, special_off) in [
        (0o400, 0o200, 0o100, 0o4000, 's', 'S'),
        (0o040, 0o020, 0o010, 0o2000, 's', 'S'),
        (0o004, 0o002, 0o001, 0o1000, 't', 'T'),
    ] {
        text.push(if mode & read != 0 { 'r' } else { '-' });
        text.push(if mode & write != 0 { 'w' } else { '-' });
        text.push(match (mode & execute != 0, mode & special != 0) {
            (true, true) => special_on,
            (false, true) => special_off,
            (true, false) => 'x',
            (false, false) => '-',
        });
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn permissions_include_file_type_octal_and_special_mode_bits() {
        for (mode, expected) in [
            (0o100755, "-rwxr-xr-x (0755)"),
            (0o041777, "drwxrwxrwt (1777)"),
            (0o104644, "-rwSr--r-- (4644)"),
            (0o102750, "-rwxr-s--- (2750)"),
        ] {
            let metadata = EntryMetadata {
                unix_mode: Some(mode),
                ..Default::default()
            };
            assert_eq!(fields(&metadata)[0].1, expected);
        }
        assert!(fields(&EntryMetadata::default()).is_empty());
    }
}
