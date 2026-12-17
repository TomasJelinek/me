//! The running executable's launcher entry and icon, so the desktop shows its icon.
//!
//! GNOME and other desktops find a window's icon only through an installed desktop entry
//! whose name is the window's application ID (Wayland) or whose `StartupWMClass` is its
//! class (X11); winit sets no window icon on Wayland. A copy run from an extracted archive
//! or a build folder has no such entry, so its windows showed a generic icon. At a normal
//! start the application therefore makes sure that a per-user entry and icon exist
//! (`$XDG_DATA_HOME`, default `$HOME/.local/share`), as `scripts/install-linux-desktop.py`
//! writes them: an entry that already starts an existing executable is kept, so the
//! launcher keeps starting the copy it named, and an unrelated file is never replaced.
//! The `.deb` and `.rpm` packages install a system-wide entry. A stale generated entry
//! is removed so it cannot hide the system-wide entry. A copy that runs from an AppImage
//! names the AppImage file in its entry.

use rustix::{
    fs::{AtFlags, CWD, RenameFlags, linkat, renameat, renameat_with},
    io::Errno,
};
use std::{
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    time::SystemTime,
};

/// The application ID that `slint::set_xdg_app_id` gives every window.
pub const APP_ID: &str = "io.github.TomasJelinek.MidnightExplorer";
const TEMPLATE: &str =
    include_str!("../../../packaging/linux/io.github.TomasJelinek.MidnightExplorer.desktop");
const ICON: &[u8] = include_bytes!("../../../assets/branding/midnight-explorer.png");
/// An existing entry larger than this is not one this application wrote.
const MAX_ENTRY: u64 = 64 * 1024;
/// `MIDNIGHT_DESKTOP_ENTRY=0` leaves the desktop's entries alone, for packagers that
/// install their own.
pub const DISABLE_VARIABLE: &str = "MIDNIGHT_DESKTOP_ENTRY";

/// What a registration found or did.
#[derive(Debug, PartialEq, Eq)]
pub enum Registration {
    /// The entry and icon were there already.
    Present,
    /// The entry (and perhaps the icon) was written, at this path; or only the icon,
    /// at the icon's path.
    Written(PathBuf),
    /// A stale generated entry was removed, revealing the system-wide entry.
    Removed(PathBuf),
    /// Nothing was written, for this reason.
    Skipped(&'static str),
}

/// Where a registration looks: the process's environment, or a test's folders.
#[derive(Debug, Clone)]
pub struct Environment {
    /// `$XDG_DATA_HOME`, or `$HOME/.local/share`; `None` when neither is absolute.
    pub data_home: Option<PathBuf>,
    /// `$XDG_DATA_DIRS` (default `/usr/local/share:/usr/share`): system-wide entries.
    pub data_dirs: Vec<PathBuf>,
    /// `MIDNIGHT_DESKTOP_ENTRY`.
    pub disabled: bool,
}

impl Environment {
    pub fn from_process() -> Self {
        let absolute =
            |value: Option<OsString>| value.map(PathBuf::from).filter(|path| path.is_absolute());
        let data_home = absolute(std::env::var_os("XDG_DATA_HOME"))
            .or_else(|| absolute(std::env::var_os("HOME")).map(|home| home.join(".local/share")));
        let data_dirs = std::env::var_os("XDG_DATA_DIRS")
            .filter(|value| !value.is_empty())
            .map(|value| {
                std::env::split_paths(&value)
                    .filter(|path| path.is_absolute())
                    .collect()
            })
            .unwrap_or_else(|| vec!["/usr/local/share".into(), "/usr/share".into()]);
        Self {
            data_home,
            data_dirs,
            disabled: std::env::var_os(DISABLE_VARIABLE).is_some_and(|value| value == "0"),
        }
    }
}

/// Make sure the desktop can find this executable's launcher entry and icon.
pub fn register_desktop_entry() -> io::Result<Registration> {
    let executable = std::env::current_exe()?;
    let launcher = appimage_launcher(
        &executable,
        std::env::var_os("APPIMAGE"),
        std::env::var_os("APPDIR"),
    );
    register(
        &Environment::from_process(),
        launcher.as_ref().unwrap_or(&executable),
    )
}

/// The AppImage file that started `executable`, when it runs from one: the AppImage
/// runtime mounts the image at a new temporary folder for each start (`APPDIR`) and names
/// the image file in `APPIMAGE`. An entry naming the executable inside the mount would
/// start nothing once the program exits, so the launcher starts the image instead. `None`
/// unless both are absolute, `executable` lies below `APPDIR` and `APPIMAGE` is an
/// executable file.
pub fn appimage_launcher(
    executable: &Path,
    appimage: Option<OsString>,
    appdir: Option<OsString>,
) -> Option<PathBuf> {
    let appimage = PathBuf::from(appimage?);
    let appdir = PathBuf::from(appdir?);
    (appimage.is_absolute()
        && appdir.is_absolute()
        && executable.starts_with(&appdir)
        && !appimage.starts_with(&appdir)
        && is_executable(&appimage))
    .then_some(appimage)
}

/// [`register_desktop_entry`] for `executable` in `environment`.
pub fn register(environment: &Environment, executable: &Path) -> io::Result<Registration> {
    if environment.disabled {
        return Ok(Registration::Skipped("MIDNIGHT_DESKTOP_ENTRY=0"));
    }
    let Some(data_home) = &environment.data_home else {
        return Ok(Registration::Skipped(
            "neither XDG_DATA_HOME nor HOME is an absolute path",
        ));
    };
    let name = format!("{APP_ID}.desktop");
    let applications = data_home.join("applications");
    let entry_path = applications.join(&name);
    // A packaged installation owns the launcher: an entry of ours would override it. Only
    // a stale entry of ours is removed then; one that cannot be read is left alone.
    if environment
        .data_dirs
        .iter()
        .any(|dir| dir.join("applications").join(&name).is_file())
    {
        if let Ok(Existing::Ours(text)) = read_entry(&entry_path)
            && is_stale_generated_entry(&text)
        {
            return remove_stale_entry(entry_path);
        }
        return Ok(Registration::Skipped("a system-wide desktop entry exists"));
    }
    let entry = match read_entry(&entry_path)? {
        Existing::Unrelated => return Ok(Registration::Skipped("an unrelated file has its name")),
        // It starts a copy that exists, perhaps another one: the launcher keeps it.
        Existing::Ours(text) if starts_an_executable(&text) => None,
        Existing::Missing | Existing::Ours(_) => {
            // A replaced executable reads as "… (deleted)": no entry names it.
            if !is_executable(executable) {
                return Ok(Registration::Skipped("the executable is no longer there"));
            }
            let Some(text) = entry_text(executable) else {
                return Ok(Registration::Skipped(
                    "the executable's path cannot be named in a desktop entry",
                ));
            };
            Some(text)
        }
    };
    let theme = data_home.join("icons/hicolor");
    let icons = theme.join("256x256/apps");
    let icon_path = icons.join(format!("{APP_ID}.png"));
    let write_icon = !same_contents(&icon_path, ICON)?;
    if entry.is_none() && !write_icon {
        return Ok(Registration::Present);
    }
    if write_icon {
        fs::create_dir_all(&icons)?;
        publish(&icon_path, ICON)?;
        // GTK watches the theme folder's time, not its nested folders. Only the folder's
        // owner may set it; the icon is in place either way.
        let _ = fs::File::open(&theme).and_then(|folder| folder.set_modified(SystemTime::now()));
    }
    Ok(Registration::Written(match entry {
        Some(text) => {
            fs::create_dir_all(&applications)?;
            publish(&entry_path, text.as_bytes())?;
            entry_path
        }
        None => icon_path,
    }))
}

enum Existing {
    Missing,
    /// A desktop entry for Midnight Explorer, with its text.
    Ours(String),
    /// Any other file, or a link, at the entry's name.
    Unrelated,
}

/// The file at `path`, not following a link there.
fn read_entry(path: &Path) -> io::Result<Existing> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Existing::Missing),
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            return Ok(Existing::Unrelated);
        }
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_ENTRY {
        return Ok(Existing::Unrelated);
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_ENTRY + 1).read_to_end(&mut bytes)?;
    let Ok(text) = String::from_utf8(bytes) else {
        return Ok(Existing::Unrelated);
    };
    let ours = value(&text, "Type") == Some("Application")
        && value(&text, "Name") == Some("Midnight Explorer")
        && value(&text, "StartupWMClass") == Some(APP_ID);
    Ok(if ours {
        Existing::Ours(text)
    } else {
        Existing::Unrelated
    })
}

/// The value of `key` in the `[Desktop Entry]` group.
fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut in_group = false;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.starts_with('[') {
            in_group = line == "[Desktop Entry]";
        } else if in_group
            && let Some((name, value)) = line.split_once('=')
            && name.trim_end() == key
        {
            return Some(value.trim_start());
        }
    }
    None
}

/// Whether the entry's `TryExec` (or else the program of its `Exec`) names an executable
/// file by its absolute path. A folder-less name is looked up in the desktop session's
/// `PATH`, which this process (often started from a terminal) cannot see, so such an
/// entry is rewritten with this executable's path.
fn starts_an_executable(text: &str) -> bool {
    let program = match value(text, "TryExec") {
        Some(program) => unescape(program),
        None => {
            let Some(exec) = value(text, "Exec") else {
                return false;
            };
            match first_argument(&unescape(exec)) {
                Some(program) => program,
                None => return false,
            }
        }
    };
    let program = Path::new(&program);
    program.is_absolute() && is_executable(program)
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

/// A desktop entry string value with its escapes (`\s`, `\n`, `\t`, `\r`, `\\`) undone.
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        match characters.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// The first argument of an unescaped `Exec` value, its quoting undone.
fn first_argument(exec: &str) -> Option<String> {
    let exec = exec.trim_start();
    let Some(quoted) = exec.strip_prefix('"') else {
        return exec.split_whitespace().next().map(str::to_owned);
    };
    let mut out = String::new();
    let mut characters = quoted.chars();
    while let Some(character) = characters.next() {
        match character {
            '"' => return Some(out),
            '\\' => out.push(characters.next()?),
            _ => out.push(character),
        }
    }
    None
}

/// The packaged entry with `Exec` and `TryExec` naming `executable` by its absolute path,
/// or `None` when the specification cannot name it (not UTF-8, `=` or a control
/// character).
fn entry_text(executable: &Path) -> Option<String> {
    let path = std::str::from_utf8(executable.as_os_str().as_bytes()).ok()?;
    if !executable.is_absolute()
        || path.contains('=')
        || path.chars().any(|character| character.is_control())
    {
        return None;
    }
    // String escapes are undone before Exec's quoting, and `%` before argv[0] is checked:
    // a path with `%` is started through env, as the script does.
    let quoted: String = path
        .chars()
        .flat_map(|character| {
            let escape = matches!(character, '\\' | '"' | '`' | '$');
            escape.then_some('\\').into_iter().chain([character])
        })
        .collect();
    let mut command = escape(&format!("\"{}\"", quoted.replace('%', "%%")));
    if path.contains('%') {
        command = format!("/usr/bin/env -- {command}");
    }
    let mut text = String::with_capacity(TEMPLATE.len() + 2 * path.len());
    for line in TEMPLATE.lines() {
        match line.split_once('=').map(|(key, _)| key) {
            Some("Exec") => text.push_str(&format!("Exec={command}")),
            Some("TryExec") => text.push_str(&format!("TryExec={}", escape(path))),
            _ => text.push_str(line),
        }
        text.push('\n');
    }
    Some(text)
}

/// Only remove a launcher that still matches the generated text for its old executable.
fn is_stale_generated_entry(text: &str) -> bool {
    let Some(program) = value(text, "TryExec").map(unescape) else {
        return false;
    };
    let executable = Path::new(&program);
    entry_text(executable).as_deref() == Some(text)
        && matches!(fs::metadata(executable), Err(error) if error.kind() == io::ErrorKind::NotFound)
}

fn remove_stale_entry(path: PathBuf) -> io::Result<Registration> {
    let inactive = path.with_extension(format!("desktop.{}.stale", std::process::id()));
    // Move the file out of the desktop's lookup before rechecking it. A concurrent
    // installer or editor may have published a replacement since the first read.
    match move_aside(&path, &inactive, Target::Private)? {
        Moved::Done => {}
        Moved::Missing => return Ok(Registration::Skipped("the per-user entry disappeared")),
        Moved::Replaced => return Ok(Registration::Skipped("the per-user entry changed")),
    }
    if matches!(read_entry(&inactive), Ok(Existing::Ours(text)) if is_stale_generated_entry(&text))
    {
        fs::remove_file(&inactive)?;
        return Ok(Registration::Removed(path));
    }
    // Keep the moved file recoverable if another writer has reclaimed the original name.
    move_aside(&inactive, &path, Target::Shared)?;
    Ok(Registration::Skipped("the per-user entry changed"))
}

#[derive(Debug, PartialEq, Eq)]
enum Moved {
    Done,
    /// `from` was gone.
    Missing,
    /// Another writer replaced `from` during the move: its file stays where it is.
    Replaced,
}

/// Whose name a move goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    /// This process's own name (`.desktop.<pid>.stale`), which nothing else writes.
    Private,
    /// The public name, which an installer or editor may claim meanwhile.
    Shared,
}

/// Renames `from` to `to` unless `to` exists. NFS, eCryptfs and FUSE file systems refuse
/// `renameat2(RENAME_NOREPLACE)` with EINVAL (others answer ENOSYS or EOPNOTSUPP), and
/// an entry left there would keep hiding the system-wide launcher. There a move to a
/// private name is a plain rename, which is atomic; [`move_by_link`] checks and unlinks
/// in two steps, and would delete an entry that an installer renamed onto the public
/// name between them. A move to the public name goes by link, which never replaces it.
fn move_aside(from: &Path, to: &Path, target: Target) -> io::Result<Moved> {
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(Moved::Done),
        Err(Errno::NOENT) => Ok(Moved::Missing),
        Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => match target {
            Target::Private => move_by_rename(from, to),
            Target::Shared => move_by_link(from, to),
        },
        Err(error) => Err(error.into()),
    }
}

/// A plain rename, for a name that nothing else writes.
fn move_by_rename(from: &Path, to: &Path) -> io::Result<Moved> {
    match renameat(CWD, from, CWD, to) {
        Ok(()) => Ok(Moved::Done),
        Err(Errno::NOENT) => Ok(Moved::Missing),
        Err(error) => Err(error.into()),
    }
}

/// A hard link under the new name, which fails if that name exists, then the old name's
/// removal if it still names the linked file.
fn move_by_link(from: &Path, to: &Path) -> io::Result<Moved> {
    match linkat(CWD, from, CWD, to, AtFlags::empty()) {
        Ok(()) => {}
        Err(Errno::NOENT) => return Ok(Moved::Missing),
        Err(error) => return Err(error.into()),
    }
    let linked = fs::symlink_metadata(to)?;
    match fs::symlink_metadata(from) {
        Ok(current) if (current.dev(), current.ino()) == (linked.dev(), linked.ino()) => {
            fs::remove_file(from)?;
            Ok(Moved::Done)
        }
        _ => {
            fs::remove_file(to)?;
            Ok(Moved::Replaced)
        }
    }
}

/// A desktop entry string value for `value`.
fn escape(value: &str) -> String {
    value.replace('\\', "\\\\")
}

/// Whether `path` is a regular file (not a link) holding exactly `contents`.
fn same_contents(path: &Path, contents: &[u8]) -> io::Result<bool> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
    {
        Ok(file) => file,
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                || error.raw_os_error() == Some(libc::ELOOP) =>
        {
            return Ok(false);
        }
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() != contents.len() as u64 {
        return Ok(false);
    }
    let mut existing = Vec::with_capacity(contents.len());
    file.take(contents.len() as u64 + 1)
        .read_to_end(&mut existing)?;
    Ok(existing == contents)
}

/// Write `contents` to a new file beside `path`, then rename it over `path`: a reader
/// never sees part of it, and a link at `path` is replaced, not followed.
fn publish(path: &Path, contents: &[u8]) -> io::Result<()> {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::other("no folder to publish into"));
    };
    let mut temporary_name = OsString::from(".");
    temporary_name.push(name);
    temporary_name.push(format!(".{}.tmp", std::process::id()));
    let temporary = folder.join(temporary_name);
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&temporary)?;
        file.write_all(contents)?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
#[path = "desktop_entry_tests.rs"]
mod tests;
