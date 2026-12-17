//! The file names Windows refuses or reserves, in one place for every check of them:
//! the Windows platform's renames, creations and transfers, the shell's property sheets,
//! checksum manifests and the copy dialog's new name.

/// Characters a Windows file name cannot hold, besides the controls U+0000 to U+001F.
const FORBIDDEN: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// Names Windows reserves for devices, besides `COM` and `LPT` with a digit.
const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];

/// Whether Windows reserves `name` for a DOS device: `CON`, `PRN`, `AUX`, `NUL`,
/// `CONIN$`, `CONOUT$`, and `COM` or `LPT` followed by `0` to `9`, `¹`, `²` or `³`, in any
/// case, with or without an extension or a stream (`nul.txt`, `com1:x`) and with spaces
/// before either (`con .txt`), which Win32 drops.
pub fn is_windows_device_name(name: &str) -> bool {
    let stem = name
        .split(['.', ':'])
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    let numbered = |prefix: &str| {
        stem.get(..3)
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
            && stem.get(3..).is_some_and(|number| {
                let mut chars = number.chars();
                matches!(
                    (chars.next(), chars.next()),
                    (Some('0'..='9' | '¹' | '²' | '³'), None)
                )
            })
    };
    DEVICES
        .iter()
        .any(|device| stem.eq_ignore_ascii_case(device))
        || numbered("COM")
        || numbered("LPT")
}

/// Whether `name` names a file on Windows exactly as written: not empty, without a
/// control character or any of `< > : " / \ | ? *`, not ending with a period or a space
/// (Win32 would drop them) and not a device name.
pub fn is_windows_file_name(name: &str) -> bool {
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|character| u32::from(character) < 0x20 || FORBIDDEN.contains(&character))
        && !is_windows_device_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_names_are_reserved_with_extensions_streams_and_spaces_in_any_case() {
        for name in [
            "CON",
            "con",
            "Prn",
            "aux.txt",
            "NUL.tar.gz",
            "nul:stream",
            "CON .txt",
            "con  ",
            "CONIN$",
            "conout$.log",
            "COM0",
            "com1",
            "COM9.txt",
            "LPT0",
            "lpt9",
            "COM¹",
            "LPT³",
            "com² .x",
        ] {
            assert!(is_windows_device_name(name), "{name}");
            assert!(!is_windows_file_name(name), "{name}");
        }
        for name in [
            "CONSOLE", "con-1", "COM10", "LPT", "COMa", "xCON", "NULL.txt", "AUX_", "com1x",
            "COM⁴", "文档", "",
        ] {
            assert!(!is_windows_device_name(name), "{name}");
        }
    }

    #[test]
    fn a_file_name_has_no_forbidden_character_or_trailing_period_or_space() {
        for name in [
            "report.txt",
            "Žlutý kůň.md",
            "a b",
            ".hidden",
            "x\u{7f}y",
            "文档 👩🏽‍💻",
        ] {
            assert!(is_windows_file_name(name), "{name}");
        }
        for name in [
            "", "a.", "a ", "a<b", "a>b", "a:b", "a\"b", "a/b", "a\\b", "a|b", "a?b", "a*b",
            "a\tb", "a\u{0}b", "a\u{1f}b",
        ] {
            assert!(!is_windows_file_name(name), "{name:?}");
        }
    }
}
