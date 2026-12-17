//! What the destination typed in the Copy/Move dialog names. An absolute path names a
//! folder, or its folder and the name the one item's copy takes there (the dialog asks
//! the backend which). A name alone, without a folder, drive or separator
//! (`report-old.txt`), or a name and one separator (`bundle\`, a folder), is resolved
//! against the folder of the items being copied or moved: Copy then makes a copy beside
//! the item, Move renames it. A last part with `*` or `?` is a name mask (`*.bak`): each
//! item's copy takes the name the mask makes of its own name, as Salamander's operation
//! masks do, in the typed folder, or in the items' own folder when the mask is typed
//! alone. The mask `*.*` keeps every name.
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// What a typed Copy/Move destination names, resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypedDestination {
    /// An absolute path: a folder, or for one file its folder and new name.
    Path(PathBuf),
    /// Each item goes to `folder` under the name `mask` makes of its own name
    /// ([`masked_name`]).
    Mask { folder: PathBuf, mask: String },
}

/// Why a typed Copy/Move destination names nothing the dialog can use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypedDestinationError {
    /// Neither an absolute path nor a name alone: a relative path, `..`, a drive
    /// without a folder (`C:`), or nothing.
    NotAPath,
    /// A name alone, but the items do not come from one folder of their own (search
    /// results, an archive, the folder tree, the clipboard).
    NoSourceFolder,
    /// A name alone that this system cannot give a file.
    InvalidName,
}

/// Resolve `typed`, the text of the dialog's destination field. `source_folder` is the
/// folder that holds the items, against which a name alone is resolved; None where they
/// have no such folder.
pub fn resolve_typed_destination(
    typed: &str,
    source_folder: Option<&Path>,
) -> Result<TypedDestination, TypedDestinationError> {
    // `bundle\`: a folder of that name beside the items, as a path ending with a
    // separator is a folder.
    if let Some(name) = typed.strip_suffix(std::path::is_separator)
        && is_bare_name(name)
        && !is_name_mask(name)
    {
        let folder = source_folder.ok_or(TypedDestinationError::NoSourceFolder)?;
        if cfg!(windows) && !crate::is_windows_file_name(name) {
            return Err(TypedDestinationError::InvalidName);
        }
        return Ok(TypedDestination::Path(folder.join(name)));
    }
    if is_bare_name(typed) {
        let folder = source_folder.ok_or(TypedDestinationError::NoSourceFolder)?;
        if is_name_mask(typed) {
            if !is_mask_text(typed) {
                return Err(TypedDestinationError::InvalidName);
            }
            return Ok(TypedDestination::Mask {
                folder: folder.to_owned(),
                mask: typed.to_owned(),
            });
        }
        if cfg!(windows) && !crate::is_windows_file_name(typed) {
            return Err(TypedDestinationError::InvalidName);
        }
        return Ok(TypedDestination::Path(folder.join(typed)));
    }
    let path = PathBuf::from(typed);
    crate::validate_picked_path(&path).map_err(|_| TypedDestinationError::NotAPath)?;
    // `D:\out\*.bak`: a mask in the typed folder. A path that ends with a separator is
    // a folder, whatever its name.
    if !typed.ends_with(std::path::is_separator)
        && let (Some(parent), Some(name)) =
            (path.parent(), path.file_name().and_then(OsStr::to_str))
        && !parent.as_os_str().is_empty()
        && is_name_mask(name)
    {
        if !is_mask_text(name) {
            return Err(TypedDestinationError::InvalidName);
        }
        return Ok(TypedDestination::Mask {
            folder: parent.to_owned(),
            mask: name.to_owned(),
        });
    }
    Ok(TypedDestination::Path(path))
}

/// Whether `typed` is a name alone: not empty, without `/` or `\` (on every system),
/// without a NUL, not `.` or `..`, and not starting with a drive (`C:`).
pub fn is_bare_name(typed: &str) -> bool {
    let mut characters = typed.chars();
    let drive = matches!(
        (characters.next(), characters.next()),
        (Some(letter), Some(':')) if letter.is_ascii_alphabetic()
    );
    !typed.is_empty()
        && !drive
        && typed != "."
        && typed != ".."
        && !typed.contains(['/', '\\', '\0'])
}

/// Whether the name `name` is a mask: it holds `*` or `?`.
pub fn is_name_mask(name: &str) -> bool {
    name.contains(['*', '?'])
}

/// Whether a mask holds only characters a name may hold besides `*` and `?`: on Windows
/// none of `< > : " |` and no control character.
fn is_mask_text(mask: &str) -> bool {
    !cfg!(windows)
        || !mask
            .chars()
            .any(|character| u32::from(character) < 0x20 || "<>:\"|".contains(character))
}

/// The mask the Copy/Move dialog proposes after the other panel's folder: every item
/// keeps its name exactly.
pub const KEEP_NAMES_MASK: &str = "*.*";

/// The name `mask` makes of `name`, or None when it makes none this system can hold
/// (empty, `.`, `..`, or on Windows a name Windows refuses). The rules are those of
/// Salamander's operation masks.
///
/// The mask's first period divides it into a part for the name and a part for the
/// extension; the name's extension is what follows its last period that the mask's
/// period stands for (with one period in the mask, the name's last one: `*.bak` makes
/// `archive.tar.bak` of `archive.tar.gz`). `*` copies the rest of the name's current
/// part, `?` its next character, `.` ends the part and moves to the extension, and any
/// other character is written as it is, standing in for one character of the name. So
/// `*.bak` makes `report.bak` of `report.txt`, `*_old.*` makes `report_old.txt`, `???.*`
/// makes `rep.txt`, `x*` makes `xeport.txt`, `*.*.old` makes `a.b.c.d.old` of `a.b.c.d`,
/// and a mask without `*` or `?` is the name itself. Periods left at the end are dropped
/// (`*.` makes `report`). [`KEEP_NAMES_MASK`] keeps every name exactly, also one not in
/// Unicode; any other mask needs a name in Unicode, as does `*` alone.
pub fn masked_name(mask: &str, name: &OsStr) -> Option<OsString> {
    if mask == KEEP_NAMES_MASK {
        return Some(name.to_owned());
    }
    let made = mask_text(mask, name.to_str()?);
    let plain = !made.is_empty()
        && made != ".."
        && !made.contains(['/', '\\', '\0'])
        && (!cfg!(windows) || crate::is_windows_file_name(&made));
    plain.then(|| made.into())
}

/// [`masked_name`] on text: `mask` applied to `name`, before its result is checked.
fn mask_text(mask: &str, name: &str) -> String {
    // Periods of the name that belong to its first part: all but those the mask's one
    // meaningful period stands for.
    let name_periods = name.matches('.').count();
    let mut inner_periods = name_periods.saturating_sub(usize::from(mask.contains('.')));
    let mut rest = name.chars().peekable();
    let mut made = String::with_capacity(name.len() + mask.len());
    for character in mask.chars() {
        match character {
            '*' => {
                while let Some(next) = next_in_part(&mut rest, &mut inner_periods) {
                    made.push(next);
                }
            }
            '?' => {
                if let Some(next) = next_in_part(&mut rest, &mut inner_periods) {
                    made.push(next);
                }
            }
            '.' => {
                made.push('.');
                // Skip to the period that ends the current part, and past it.
                while next_in_part(&mut rest, &mut inner_periods).is_some() {}
                if rest.peek() == Some(&'.') {
                    rest.next();
                }
            }
            other => {
                made.push(other);
                // A character of the mask stands in for one of the name's current part.
                next_in_part(&mut rest, &mut inner_periods);
            }
        }
    }
    made.truncate(made.trim_end_matches('.').len());
    made
}

/// The name's next character, unless it is the period that ends its current part;
/// `inner` counts the periods still inside the first part.
fn next_in_part(
    rest: &mut std::iter::Peekable<std::str::Chars<'_>>,
    inner: &mut usize,
) -> Option<char> {
    match rest.peek() {
        Some('.') if *inner == 0 => None,
        Some('.') => {
            *inner -= 1;
            rest.next()
        }
        _ => rest.next(),
    }
}

/// Whether the copy of `source` in `folder` under `name` would be `source` itself. A
/// Move may change only the case of a name on Windows (`allow_case_change`): that renames
/// it; a Copy there would meet the file itself.
pub fn is_the_source_itself(
    folder: &Path,
    name: &OsStr,
    source: &Path,
    allow_case_change: bool,
) -> bool {
    let target = folder.join(name);
    if target == source {
        return true;
    }
    cfg!(windows)
        && !allow_case_change
        && target.to_string_lossy().to_lowercase() == source.to_string_lossy().to_lowercase()
}

#[cfg(test)]
#[path = "typed_destination_tests.rs"]
mod tests;
