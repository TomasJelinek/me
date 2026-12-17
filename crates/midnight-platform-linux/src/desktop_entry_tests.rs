use super::*;
use std::os::unix::fs::symlink;

struct Folders {
    _root: tempfile::TempDir,
    data_home: PathBuf,
    system: PathBuf,
    bin: PathBuf,
}

fn folders() -> Folders {
    let root = tempfile::tempdir().unwrap();
    let data_home = root.path().join("home/.local/share");
    let system = root.path().join("usr/share");
    let bin = root.path().join("opt/my apps");
    fs::create_dir_all(&bin).unwrap();
    Folders {
        data_home,
        system,
        bin,
        _root: root,
    }
}

impl Folders {
    fn environment(&self) -> Environment {
        Environment {
            data_home: Some(self.data_home.clone()),
            data_dirs: vec![self.system.clone()],
            disabled: false,
        }
    }
    fn executable(&self, name: &str) -> PathBuf {
        let path = self.bin.join(name);
        fs::write(&path, b"#!/bin/sh\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }
    fn entry(&self) -> PathBuf {
        self.data_home
            .join(format!("applications/{APP_ID}.desktop"))
    }
    fn icon(&self) -> PathBuf {
        self.data_home
            .join(format!("icons/hicolor/256x256/apps/{APP_ID}.png"))
    }
}

/// A start with no entry writes one that names this executable by its absolute path,
/// and the icon; the next start finds both and writes nothing.
#[test]
fn a_first_start_registers_the_executable_and_a_second_finds_it() {
    let folders = folders();
    let executable = folders.executable("midnight-explorer");
    let environment = folders.environment();
    assert_eq!(
        register(&environment, &executable).unwrap(),
        Registration::Written(folders.entry())
    );
    let text = fs::read_to_string(folders.entry()).unwrap();
    let path = executable.to_str().unwrap();
    assert!(text.contains(&format!("\nExec=\"{path}\"\n")), "{text}");
    assert!(text.contains(&format!("\nTryExec={path}\n")), "{text}");
    assert!(text.contains(&format!("\nIcon={APP_ID}\n")), "{text}");
    assert!(
        text.contains(&format!("\nStartupWMClass={APP_ID}\n")),
        "{text}"
    );
    assert_eq!(fs::read(folders.icon()).unwrap(), ICON);
    assert_eq!(
        fs::metadata(folders.entry()).unwrap().permissions().mode() & 0o777,
        0o644 & !crate::test_support::umask()
    );
    assert_eq!(
        register(&environment, &executable).unwrap(),
        Registration::Present
    );
    let leftovers: Vec<_> = fs::read_dir(folders.entry().parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(leftovers.len(), 1, "{leftovers:?}");
}

/// An entry that starts another existing copy by its absolute path is kept; one whose
/// executable is gone, or that names it without a folder (the desktop session's `PATH`
/// may not hold it, even when this process's does), is replaced by this executable's.
#[test]
fn an_entry_is_replaced_only_when_it_starts_nothing() {
    let folders = folders();
    let executable = folders.executable("midnight-explorer");
    let other = folders.executable("other-copy");
    let environment = folders.environment();
    let entry = |exec: &str, try_exec: &str| {
        fs::create_dir_all(folders.entry().parent().unwrap()).unwrap();
        fs::write(
            folders.entry(),
            TEMPLATE
                .replace(
                    "\nTryExec=midnight-explorer",
                    &format!("\nTryExec={try_exec}"),
                )
                .replace("\nExec=midnight-explorer", &format!("\nExec={exec}")),
        )
        .unwrap();
    };
    let other = other.to_str().unwrap();
    entry(&format!("\"{other}\""), other);
    assert_eq!(
        register(&environment, &executable).unwrap(),
        Registration::Written(folders.icon()),
        "only the icon was missing"
    );
    assert!(fs::read_to_string(folders.entry()).unwrap().contains(other));

    // The earlier README's entry names the program without a folder: it is replaced.
    entry("midnight-explorer", "midnight-explorer");
    assert_eq!(
        register(&environment, &executable).unwrap(),
        Registration::Written(folders.entry())
    );
    assert!(
        fs::read_to_string(folders.entry())
            .unwrap()
            .contains(&format!("TryExec={}", executable.display()))
    );

    let gone = folders.bin.join("removed");
    entry(&format!("\"{}\"", gone.display()), &gone.to_string_lossy());
    assert_eq!(
        register(&environment, &executable).unwrap(),
        Registration::Written(folders.entry())
    );
    assert!(
        fs::read_to_string(folders.entry())
            .unwrap()
            .contains(&format!("TryExec={}", executable.display()))
    );
}

/// Another program's file, a link at the entry's name, a system-wide entry or the
/// opt-out leave everything as it is.
#[test]
fn unrelated_files_system_entries_and_the_opt_out_are_left_alone() {
    let folders = folders();
    let executable = folders.executable("midnight-explorer");
    let environment = folders.environment();
    fs::create_dir_all(folders.entry().parent().unwrap()).unwrap();
    fs::write(
        folders.entry(),
        "[Desktop Entry]\nType=Application\nName=Other\n",
    )
    .unwrap();
    assert!(matches!(
        register(&environment, &executable).unwrap(),
        Registration::Skipped(_)
    ));
    assert!(!folders.icon().exists());

    fs::remove_file(folders.entry()).unwrap();
    let target = folders.bin.join("target.desktop");
    fs::write(&target, TEMPLATE).unwrap();
    symlink(&target, folders.entry()).unwrap();
    assert!(matches!(
        register(&environment, &executable).unwrap(),
        Registration::Skipped(_)
    ));
    assert_eq!(fs::read_to_string(&target).unwrap(), TEMPLATE);
    fs::remove_file(folders.entry()).unwrap();

    let system = folders.system.join("applications");
    fs::create_dir_all(&system).unwrap();
    fs::write(system.join(format!("{APP_ID}.desktop")), TEMPLATE).unwrap();
    assert!(matches!(
        register(&environment, &executable).unwrap(),
        Registration::Skipped(_)
    ));
    fs::remove_dir_all(&system).unwrap();

    let disabled = Environment {
        disabled: true,
        ..environment
    };
    assert!(matches!(
        register(&disabled, &executable).unwrap(),
        Registration::Skipped(_)
    ));
    assert!(!folders.entry().exists());
}

#[test]
fn a_stale_generated_launcher_stops_masking_the_system_entry() {
    let folders = folders();
    let old_executable = folders.executable("old-build");
    let installed_executable = folders.executable("midnight-explorer");
    let environment = folders.environment();
    register(&environment, &old_executable).unwrap();
    let generated = fs::read_to_string(folders.entry()).unwrap();
    let system_entry = folders
        .system
        .join(format!("applications/{APP_ID}.desktop"));
    let system_text = entry_text(&installed_executable).unwrap();
    fs::create_dir_all(system_entry.parent().unwrap()).unwrap();
    fs::write(&system_entry, &system_text).unwrap();

    register(&environment, &installed_executable).unwrap();
    assert_eq!(fs::read_to_string(folders.entry()).unwrap(), generated);

    fs::remove_file(old_executable).unwrap();
    let customized = format!("{generated}NoDisplay=true\n");
    fs::write(folders.entry(), &customized).unwrap();
    register(&environment, &installed_executable).unwrap();
    assert_eq!(fs::read_to_string(folders.entry()).unwrap(), customized);

    fs::write(folders.entry(), generated).unwrap();
    assert_eq!(
        register(&environment, &installed_executable).unwrap(),
        Registration::Removed(folders.entry())
    );
    assert!(!folders.entry().exists());
    assert_eq!(fs::read_to_string(system_entry).unwrap(), system_text);
    assert!(matches!(
        register(&environment, &installed_executable).unwrap(),
        Registration::Skipped(_)
    ));
    assert_eq!(
        fs::read_dir(folders.entry().parent().unwrap())
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn cleanup_restores_a_launcher_replaced_after_the_initial_check() {
    let folders = folders();
    let replacement = folders.executable("replacement");
    let text = entry_text(&replacement).unwrap();
    let entry = folders.entry();
    fs::create_dir_all(entry.parent().unwrap()).unwrap();
    fs::write(&entry, &text).unwrap();

    assert!(matches!(
        remove_stale_entry(entry.clone()).unwrap(),
        Registration::Skipped(_)
    ));
    assert_eq!(fs::read_to_string(entry).unwrap(), text);
}

/// Where the filesystem refuses `RENAME_NOREPLACE` (NFS, eCryptfs), the entry moves by a
/// hard link: never over an existing name, and only while the old name still holds it.
#[test]
fn a_move_by_link_never_replaces_a_name_and_reports_a_missing_source() {
    let folders = folders();
    let folder = folders.data_home.join("applications");
    fs::create_dir_all(&folder).unwrap();
    let (from, to) = (folder.join("a.desktop"), folder.join("b.desktop"));
    fs::write(&from, b"a").unwrap();
    assert_eq!(move_by_link(&from, &to).unwrap(), Moved::Done);
    assert!(!from.exists());
    assert_eq!(fs::read(&to).unwrap(), b"a");

    fs::write(&from, b"new").unwrap();
    assert!(
        move_by_link(&from, &to).is_err(),
        "an existing name was replaced"
    );
    assert_eq!(
        (fs::read(&from).unwrap(), fs::read(&to).unwrap()),
        (b"new".to_vec(), b"a".to_vec())
    );

    fs::remove_file(&from).unwrap();
    assert_eq!(move_by_link(&from, &to).unwrap(), Moved::Missing);
}

/// Where the filesystem refuses `RENAME_NOREPLACE`, the entry moves to this process's
/// private name by a plain rename: one atomic step, which cannot remove an entry that an
/// installer renamed onto the public name meanwhile, as a link's check and unlink could.
#[test]
fn a_move_to_the_private_name_by_rename_moves_once_and_reports_a_missing_source() {
    let folders = folders();
    let folder = folders.data_home.join("applications");
    fs::create_dir_all(&folder).unwrap();
    let (from, to) = (folder.join("a.desktop"), folder.join("a.desktop.7.stale"));
    fs::write(&from, b"a").unwrap();
    assert_eq!(move_by_rename(&from, &to).unwrap(), Moved::Done);
    assert!(!from.exists());
    assert_eq!(fs::read(&to).unwrap(), b"a");
    assert_eq!(move_by_rename(&from, &to).unwrap(), Moved::Missing);
    assert_eq!(fs::read(&to).unwrap(), b"a", "nothing was moved over it");
}

/// With a system-wide launcher, a per-user entry that cannot be read is left alone.
#[test]
fn an_unreadable_user_entry_beside_a_system_wide_one_is_skipped() {
    let folders = folders();
    let executable = folders.executable("midnight-explorer");
    let environment = folders.environment();
    let system_entry = folders
        .system
        .join(format!("applications/{APP_ID}.desktop"));
    fs::create_dir_all(system_entry.parent().unwrap()).unwrap();
    fs::write(&system_entry, entry_text(&executable).unwrap()).unwrap();
    let entry = folders.entry();
    fs::create_dir_all(entry.parent().unwrap()).unwrap();
    fs::write(&entry, b"[Desktop Entry]\n").unwrap();
    fs::set_permissions(&entry, fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads it anyway; the case needs an ordinary account.
    if fs::read(&entry).is_err() {
        assert!(matches!(
            register(&environment, &executable).unwrap(),
            Registration::Skipped(_)
        ));
    }
    fs::set_permissions(&entry, fs::Permissions::from_mode(0o644)).unwrap();
}

/// A changed icon is written again; a link at the icon's name is replaced, not followed.
#[test]
fn the_icon_is_rewritten_when_it_differs() {
    let folders = folders();
    let executable = folders.executable("midnight-explorer");
    let environment = folders.environment();
    register(&environment, &executable).unwrap();
    fs::write(folders.icon(), b"old").unwrap();
    assert_eq!(
        register(&environment, &executable).unwrap(),
        Registration::Written(folders.icon())
    );
    assert_eq!(fs::read(folders.icon()).unwrap(), ICON);
    let target = folders.bin.join("elsewhere.png");
    fs::write(&target, b"keep").unwrap();
    fs::remove_file(folders.icon()).unwrap();
    symlink(&target, folders.icon()).unwrap();
    register(&environment, &executable).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"keep");
    assert!(!fs::symlink_metadata(folders.icon()).unwrap().is_symlink());
}

/// Paths with spaces, quotes, `$`, backslashes and `%` are quoted for `Exec` and read
/// back as the same program; `=` and control characters cannot be named.
#[test]
fn exec_quoting_round_trips() {
    for path in [
        "/opt/my apps/midnight-explorer",
        "/opt/a\"b`c$d\\e/midnight-explorer",
        "/opt/100%/midnight-explorer",
    ] {
        let text = entry_text(Path::new(path)).unwrap();
        let exec = unescape(value(&text, "Exec").unwrap());
        let exec = exec.strip_prefix("/usr/bin/env -- ").unwrap_or(&exec);
        assert_eq!(first_argument(exec).unwrap().replace("%%", "%"), path);
        assert_eq!(unescape(value(&text, "TryExec").unwrap()), path);
        assert_eq!(path.contains('%'), text.contains("/usr/bin/env -- "));
    }
    assert!(entry_text(Path::new("/opt/a=b/midnight-explorer")).is_none());
    assert!(entry_text(Path::new("/opt/a\nb/midnight-explorer")).is_none());
    assert!(entry_text(Path::new("relative/midnight-explorer")).is_none());
}

/// A copy inside a running AppImage's mount registers the AppImage file, which outlives
/// the mount; anything short of the runtime's two variables keeps the executable.
#[test]
fn an_appimage_registers_the_image_file_not_its_mount() {
    let folders = folders();
    let image = folders.executable("Midnight_Explorer-x86_64.AppImage");
    let mount = folders.bin.join(".mount_Midnig1a2b3c");
    let inside = mount.join("opt/midnight-explorer/midnight-explorer");
    let os = |path: &Path| Some(path.as_os_str().to_owned());
    assert_eq!(
        appimage_launcher(&inside, os(&image), os(&mount)),
        Some(image.clone())
    );
    let environment = folders.environment();
    register(&environment, &image).unwrap();
    let text = fs::read_to_string(folders.entry()).unwrap();
    assert_eq!(
        unescape(value(&text, "TryExec").unwrap()),
        image.to_str().unwrap()
    );

    // Not below APPDIR, a variable missing or relative, or no image file there.
    let outside = folders.executable("midnight-explorer");
    assert_eq!(appimage_launcher(&outside, os(&image), os(&mount)), None);
    assert_eq!(appimage_launcher(&inside, None, os(&mount)), None);
    assert_eq!(appimage_launcher(&inside, os(&image), None), None);
    assert_eq!(
        appimage_launcher(&inside, Some("relative.AppImage".into()), os(&mount)),
        None
    );
    let missing = folders.bin.join("gone.AppImage");
    assert_eq!(appimage_launcher(&inside, os(&missing), os(&mount)), None);
}
