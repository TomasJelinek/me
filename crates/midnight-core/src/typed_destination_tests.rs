use super::*;

fn folder() -> PathBuf {
    std::env::temp_dir().join("sources")
}

fn masked(mask: &str, name: &str) -> Option<String> {
    masked_name(mask, OsStr::new(name)).map(|name| name.to_string_lossy().into_owned())
}

#[test]
fn a_name_alone_is_resolved_in_the_items_own_folder() {
    let folder = folder();
    for name in [
        "report-old.txt",
        "report",
        ".hidden",
        "zpráva – kopie.txt",
        "a b",
    ] {
        assert_eq!(
            resolve_typed_destination(name, Some(&folder)),
            Ok(TypedDestination::Path(folder.join(name))),
            "{name}"
        );
    }
}

#[test]
fn a_name_alone_needs_the_items_own_folder() {
    assert_eq!(
        resolve_typed_destination("report-old.txt", None),
        Err(TypedDestinationError::NoSourceFolder)
    );
    assert_eq!(
        resolve_typed_destination("*.bak", None),
        Err(TypedDestinationError::NoSourceFolder)
    );
}

#[test]
fn a_name_and_a_separator_is_a_folder_in_the_items_own_folder() {
    let folder = folder();
    let separators: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };
    for separator in separators {
        let typed = format!("bundle{separator}");
        assert_eq!(
            resolve_typed_destination(&typed, Some(&folder)),
            Ok(TypedDestination::Path(folder.join("bundle"))),
            "{typed:?}"
        );
        assert_eq!(
            resolve_typed_destination(&typed, None),
            Err(TypedDestinationError::NoSourceFolder)
        );
    }
}

#[test]
fn relative_paths_dots_and_drives_are_not_names() {
    let folder = folder();
    for typed in [
        "",
        ".",
        "..",
        "sub/report.txt",
        "sub\\report.txt",
        "./report.txt",
        "..\\report.txt",
        "sub/report/",
        "*.bak/",
        "C:",
        "c:report.txt",
        "a\0b",
    ] {
        assert!(!is_bare_name(typed), "{typed:?}");
        assert_eq!(
            resolve_typed_destination(typed, Some(&folder)),
            Err(TypedDestinationError::NotAPath),
            "{typed:?}"
        );
    }
}

#[test]
fn absolute_paths_are_kept_as_typed() {
    let folder = folder();
    let out = std::env::temp_dir().join("out");
    for path in [out.clone(), out.join("report-2.txt")] {
        let typed = path.to_str().unwrap();
        assert_eq!(
            resolve_typed_destination(typed, Some(&folder)),
            Ok(TypedDestination::Path(path.clone()))
        );
    }
    // Ending with a separator, it is a folder even when its name looks like a mask.
    let typed = format!("{}{}", out.display(), std::path::MAIN_SEPARATOR);
    assert_eq!(
        resolve_typed_destination(&typed, None),
        Ok(TypedDestination::Path(PathBuf::from(&typed)))
    );
}

#[test]
fn a_mask_alone_applies_in_the_items_own_folder() {
    let folder = folder();
    for mask in ["*.bak", "*", "new_*", "???.*", "*_old.*"] {
        assert_eq!(
            resolve_typed_destination(mask, Some(&folder)),
            Ok(TypedDestination::Mask {
                folder: folder.clone(),
                mask: mask.into(),
            }),
            "{mask}"
        );
    }
}

#[test]
fn a_mask_after_a_folder_applies_in_that_folder() {
    let out = std::env::temp_dir().join("out");
    let typed = out.join("*.bak");
    assert_eq!(
        resolve_typed_destination(typed.to_str().unwrap(), Some(&folder())),
        Ok(TypedDestination::Mask {
            folder: out,
            mask: "*.bak".into(),
        })
    );
}

#[cfg(windows)]
#[test]
fn windows_refuses_names_and_masks_it_cannot_hold() {
    let folder = folder();
    for typed in [
        "CON", "nul.txt", "report.", "report ", "ab:c", "a|b", "a\"b",
    ] {
        assert_eq!(
            resolve_typed_destination(typed, Some(&folder)),
            Err(TypedDestinationError::InvalidName),
            "{typed}"
        );
    }
    for typed in ["*|.bak", "*<", "xy:*"] {
        assert_eq!(
            resolve_typed_destination(typed, Some(&folder)),
            Err(TypedDestinationError::InvalidName),
            "{typed}"
        );
    }
}

#[cfg(not(windows))]
#[test]
fn linux_takes_any_name_without_a_separator() {
    let folder = folder();
    for typed in ["CON", "report.", "ab:c", "a|b"] {
        assert_eq!(
            resolve_typed_destination(typed, Some(&folder)),
            Ok(TypedDestination::Path(folder.join(typed))),
            "{typed}"
        );
    }
}

/// Salamander's operation-mask rules (`MaskName`): the mask's first period divides it,
/// `*` copies the rest of the name's part, `?` one character, `.` moves to the
/// extension, and any other character replaces one character of the name.
#[test]
fn masks_follow_salamanders_operation_mask_rules() {
    for (mask, name, made) in [
        ("*.bak", "report.txt", "report.bak"),
        ("*.bak", "README", "README.bak"),
        ("*.bak", "archive.tar.gz", "archive.tar.bak"),
        ("*.bak", ".profile", ".bak"),
        ("*", "report.txt", "report.txt"),
        ("*.*", "report.txt", "report.txt"),
        ("*.*", "README", "README"),
        ("*.TXT", "report.txt", "report.TXT"),
        ("new_*", "report.txt", "new_rt.txt"),
        ("x*", "report.txt", "xeport.txt"),
        ("*_old.*", "report.txt", "report_old.txt"),
        ("???.*", "report.txt", "rep.txt"),
        ("?????????.*", "ab.txt", "ab.txt"),
        ("*.", "report.txt", "report"),
        ("*.?", "report.txt", "report.t"),
        ("*.*.old", "a.b.c.d", "a.b.c.d.old"),
        ("x*y*", "abc", "xbcy"),
        ("*.bak", "zpráva.txt", "zpráva.bak"),
        ("??*", "žluť.txt", "žluť.txt"),
        ("?-*", "žluť", "ž-uť"),
        // Without `*` or `?`, the mask is the name every item takes.
        ("renamed", "report.txt", "renamed"),
        ("renamed.md", "report.txt", "renamed.md"),
    ] {
        assert_eq!(masked(mask, name).as_deref(), Some(made), "{mask} {name}");
    }
}

#[test]
fn masks_that_make_no_name_are_refused() {
    for (mask, name) in [("?.", ".x"), ("*.", "."), (".*", "README"), ("...", "a")] {
        assert_eq!(masked(mask, name), None, "{mask} {name}");
    }
}

#[cfg(unix)]
#[test]
fn only_the_keep_names_mask_takes_a_name_not_in_unicode() {
    use std::os::unix::ffi::OsStrExt;
    let name = OsStr::from_bytes(b"caf\xe9.txt");
    let made = masked_name(KEEP_NAMES_MASK, name).unwrap();
    assert_eq!(made.as_bytes(), name.as_bytes());
    assert_eq!(masked_name("*.bak", name), None);
    assert_eq!(masked_name("?*.bak", name), None);
}

#[test]
fn the_source_itself_is_recognized() {
    let folder = folder();
    let source = folder.join("report.txt");
    assert!(is_the_source_itself(
        &folder,
        OsStr::new("report.txt"),
        &source,
        false
    ));
    assert!(is_the_source_itself(
        &folder,
        OsStr::new("report.txt"),
        &source,
        true
    ));
    assert!(!is_the_source_itself(
        &folder,
        OsStr::new("report-old.txt"),
        &source,
        false
    ));
    assert!(!is_the_source_itself(
        &std::env::temp_dir().join("out"),
        OsStr::new("report.txt"),
        &source,
        false
    ));
    // Only the case differs: on Windows the same file for Copy, a rename for Move.
    let upper = OsStr::new("REPORT.txt");
    assert_eq!(
        is_the_source_itself(&folder, upper, &source, false),
        cfg!(windows)
    );
    assert!(!is_the_source_itself(&folder, upper, &source, true));
}
