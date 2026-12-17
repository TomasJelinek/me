//! The private request files: what the terminal receives, the folder's and files'
//! permissions and lifetime, and the real `/bin/sh` wrapper reading its data.
use super::*;
use std::{
    ffi::OsStr,
    os::unix::{
        ffi::OsStringExt,
        fs::{MetadataExt, symlink},
    },
    time::{Duration, SystemTime},
};
use terminal_request::{STALE_REQUEST, TerminalStaging, is_plain_argument, wrapper_name};

const TERMINALS: [&str; 6] = [
    "/usr/bin/xterm",
    "/usr/bin/konsole",
    "/usr/bin/gnome-terminal",
    "/usr/bin/ptyxis",
    "/usr/bin/xfce4-terminal",
    "/usr/bin/x-terminal-emulator",
];
const OPTIONS: [&str; 7] = [
    "-e",
    "--",
    "--wait",
    "--nofork",
    "-s",
    "--disable-server",
    "--execute",
];

/// A private folder (mode 0700 whatever the umask), as `$XDG_RUNTIME_DIR` is.
pub(super) fn base() -> tempfile::TempDir {
    let base = crate::test_support::workspace_temporary("terminal-request-");
    fs::set_permissions(base.path(), fs::Permissions::from_mode(0o700)).unwrap();
    base
}

fn folder(base: &tempfile::TempDir) -> PathBuf {
    base.path().join("midnight-explorer/terminal")
}

fn requests(base: &tempfile::TempDir) -> Vec<PathBuf> {
    fs::read_dir(folder(base))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .as_bytes()
                .starts_with(b"request-")
        })
        .collect()
}

/// Bytes a terminal or a shell could reinterpret, and bytes that are not UTF-8.
fn awkward(prefix: &str) -> OsString {
    let mut bytes =
        format!("{prefix} $HOME ${{HOME##*/}} $(id) `id` \"q\" 's' %s \\ \n%d ").into_bytes();
    bytes.extend_from_slice(b"\xff\xfe \xc3");
    OsString::from_vec(bytes)
}

fn request(command: &str, mode: TerminalMode) -> TerminalRequest {
    TerminalRequest {
        shell: ShellFlavor::Posix,
        mode,
        command: command.into(),
        working_directory: PathBuf::from("/srv/$HOME ${x} `id`"),
    }
}

/// Every launch kind: interactive and command shells, standard and elevated; an
/// executable's activation; a Custom Command terminal; the Console window.
fn launches(terminal: &Path) -> Vec<TerminalLaunch> {
    let shell = PathBuf::from(awkward("/opt/shell"));
    let command = "echo ${1:-x} $(id) `id` \"$HOME\" '$$'\nprintf %s \\$";
    let mut launches = Vec::new();
    for (text, mode) in [
        ("", TerminalMode::Standard),
        ("", TerminalMode::Elevated),
        (command, TerminalMode::Standard),
        (command, TerminalMode::Elevated),
    ] {
        launches.push(
            terminal_command_with_shell(
                terminal,
                &request(text, mode),
                &shell,
                Some(Path::new("/usr/bin/sudo")),
            )
            .unwrap(),
        );
    }
    launches.push(
        executable_terminal_with(terminal, Path::new(&awkward("/srv/script")), &shell).unwrap(),
    );
    let mut custom = terminal_command_with_shell(
        terminal,
        &request("\"$ME_FILE_PATH\" ${ME_FILE_NAME}", TerminalMode::Standard),
        &shell,
        None,
    )
    .unwrap();
    custom
        .environment
        .push(("ME_FILE_PATH".into(), Some(awkward("/srv/file"))));
    launches.push(custom);
    launches.push(TerminalLaunch::run(
        terminal,
        vec![
            "/opt/midnight/midnight-explorer".into(),
            "--run-and-wait".into(),
            awkward("/usr/bin/program"),
            awkward("argument"),
            OsString::new(),
        ],
        Path::new("/srv"),
    ));
    launches
}

#[test]
fn every_terminal_receives_only_its_options_and_plain_paths() {
    let base = base();
    let staging = TerminalStaging::open(base.path()).unwrap();
    for terminal in TERMINALS {
        for launch in launches(Path::new(terminal)) {
            let (command, request) = launch.staged_command(&staging).unwrap();
            assert_eq!(command.get_program(), terminal);
            let arguments: Vec<_> = command.get_args().collect();
            for argument in &arguments {
                assert!(!argument.as_bytes().contains(&b'$'), "{arguments:?}");
                assert!(
                    OPTIONS.iter().any(|option| argument == option) || is_plain_argument(argument),
                    "{terminal}: {argument:?}"
                );
            }
            // The wrapper and request paths close the argv.
            let tail = &arguments[arguments.len() - 3..];
            assert_eq!(tail[0], "/bin/sh");
            assert_eq!(tail[1], folder(&base).join(wrapper_name()).as_os_str());
            assert_eq!(tail[2], request.as_os_str());
            let metadata = fs::symlink_metadata(&request).unwrap();
            assert!(metadata.is_file());
            assert_eq!(metadata.mode() & 0o777, 0o600);
            assert_eq!(metadata.uid(), rustix::process::geteuid().as_raw());
            staging.discard(&request);
            assert!(!request.exists());
        }
    }
    let metadata = fs::metadata(folder(&base).join(wrapper_name())).unwrap();
    assert_eq!(metadata.mode() & 0o777, 0o600);
    assert_eq!(
        fs::read(folder(&base).join(wrapper_name())).unwrap(),
        WRAPPER.as_bytes()
    );
}

#[test]
fn the_private_folder_is_the_accounts_own_and_never_reached_through_a_link() {
    let base = base();
    TerminalStaging::open(base.path()).unwrap();
    for path in [base.path().join("midnight-explorer"), folder(&base)] {
        let metadata = fs::symlink_metadata(&path).unwrap();
        assert!(metadata.is_dir());
        assert_eq!(metadata.mode() & 0o777, 0o700, "{path:?}");
    }
    // A folder others can enter is refused, not repaired.
    fs::set_permissions(folder(&base), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(TerminalStaging::open(base.path()).is_err());
    fs::set_permissions(folder(&base), fs::Permissions::from_mode(0o700)).unwrap();
    TerminalStaging::open(base.path()).unwrap();
    // A link in place of either folder is refused, and its target is left alone.
    let linked = self::base();
    let elsewhere = linked.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    symlink(&elsewhere, linked.path().join("midnight-explorer")).unwrap();
    assert!(TerminalStaging::open(linked.path()).is_err());
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
    // A runtime folder others can write to, or whose path a terminal could rewrite.
    let shared = self::base();
    fs::set_permissions(shared.path(), fs::Permissions::from_mode(0o777)).unwrap();
    assert!(TerminalStaging::open(shared.path()).is_err());
    let awkward = self::base();
    for name in ["with space", "dollar$x", "percent%h", "tilde~"] {
        let path = awkward.path().join(name);
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(TerminalStaging::open(&path).is_err(), "{name}");
    }
    assert!(TerminalStaging::open(Path::new("relative")).is_err());
}

#[test]
fn the_wrapper_is_rewritten_only_when_missing_or_changed() {
    let base = base();
    let staging = TerminalStaging::open(base.path()).unwrap();
    let wrapper = staging.wrapper().unwrap();
    let inode = fs::metadata(&wrapper).unwrap().ino();
    assert_eq!(staging.wrapper().unwrap(), wrapper);
    assert_eq!(fs::metadata(&wrapper).unwrap().ino(), inode);
    // Changed content is replaced by a new file: a shell reading the old one is unaffected.
    fs::write(&wrapper, b"echo changed\n").unwrap();
    staging.wrapper().unwrap();
    assert_eq!(fs::read(&wrapper).unwrap(), WRAPPER.as_bytes());
    assert_ne!(fs::metadata(&wrapper).unwrap().ino(), inode);
    // A link in its place is replaced, never written through.
    let target = base.path().join("target");
    fs::write(&target, WRAPPER).unwrap();
    fs::remove_file(&wrapper).unwrap();
    symlink(&target, &wrapper).unwrap();
    staging.wrapper().unwrap();
    assert!(fs::symlink_metadata(&wrapper).unwrap().is_file());
    assert_eq!(fs::read(&target).unwrap(), WRAPPER.as_bytes());
    // No temporary copy is left behind.
    assert_eq!(fs::read_dir(folder(&base)).unwrap().count(), 1);
}

#[test]
fn stale_requests_are_deleted_by_the_next_launch_and_fresh_ones_kept() {
    let base = base();
    let staging = TerminalStaging::open(base.path()).unwrap();
    let stale = staging
        .request([OsStr::new("shell"), OsStr::new("/bin/sh")])
        .unwrap();
    let fresh = staging
        .request([OsStr::new("shell"), OsStr::new("/bin/sh")])
        .unwrap();
    let old = SystemTime::now() - STALE_REQUEST - Duration::from_secs(60);
    fs::File::options()
        .write(true)
        .open(&stale)
        .unwrap()
        .set_modified(old)
        .unwrap();
    let interrupted = folder(&base).join(".wrapper-1-1.tmp");
    fs::write(&interrupted, b"").unwrap();
    fs::File::options()
        .write(true)
        .open(&interrupted)
        .unwrap()
        .set_modified(old)
        .unwrap();
    // A folder and other names are not the launcher's to delete.
    let folder_named_like_a_request = folder(&base).join("request-folder");
    fs::create_dir(&folder_named_like_a_request).unwrap();
    fs::File::options()
        .read(true)
        .open(&folder_named_like_a_request)
        .unwrap()
        .set_modified(old)
        .unwrap();
    let other = folder(&base).join("other");
    fs::write(&other, b"").unwrap();
    fs::File::options()
        .write(true)
        .open(&other)
        .unwrap()
        .set_modified(old)
        .unwrap();
    let next = staging
        .request([OsStr::new("shell"), OsStr::new("/bin/sh")])
        .unwrap();
    assert!(!stale.exists());
    assert!(!interrupted.exists());
    assert!(fresh.exists() && next.exists());
    assert!(folder_named_like_a_request.is_dir() && other.exists());
}

#[test]
fn a_terminal_that_does_not_start_leaves_no_request() {
    let base = base();
    let staging = TerminalStaging::open(base.path()).unwrap();
    let missing = base.path().join("no-terminal");
    let launch = terminal_command_with_shell(
        &missing,
        &request("echo secret", TerminalMode::Standard),
        Path::new("/bin/sh"),
        None,
    )
    .unwrap();
    assert!(launch.spawn_with(Some(&staging)).is_err());
    assert!(requests(&base).is_empty());
}

/// Runs the terminal's command (after xterm's `-e`) with `/bin/sh`, no terminal, in
/// `cwd`; returns its exit status.
fn run(command: &Command, cwd: &Path, environment: &[(&str, &Path)]) -> std::process::ExitStatus {
    let mut arguments = command.get_args();
    assert_eq!(arguments.next(), Some(OsStr::new("-e")));
    let mut child = Command::new(arguments.next().unwrap());
    child
        .args(arguments)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    for (name, value) in environment {
        child.env(name, value);
    }
    child.status().unwrap()
}

/// A program at an awkward path that writes its `$0` and arguments, NUL-terminated, to
/// the file named by the environment variable `report`.
fn reporter(directory: &Path, name: &str, report: &str) -> PathBuf {
    // A file name cannot hold `/`.
    let mut file_name = awkward(name).into_vec();
    file_name
        .iter_mut()
        .filter(|byte| **byte == b'/')
        .for_each(|byte| *byte = b'|');
    let path = directory.join(OsString::from_vec(file_name));
    fs::write(
        &path,
        format!("#!/bin/sh\nprintf '%s\\0' \"$0\" \"$@\" > \"${report}\"\n"),
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    path
}

fn report(path: &Path) -> Vec<Vec<u8>> {
    let mut fields: Vec<_> = fs::read(path)
        .unwrap()
        .split(|byte| *byte == 0)
        .map(<[u8]>::to_vec)
        .collect();
    assert_eq!(fields.pop(), Some(Vec::new()));
    fs::remove_file(path).unwrap();
    fields
}

#[test]
fn the_real_wrapper_reads_its_request_as_data_and_deletes_it() {
    let base = base();
    let staging = TerminalStaging::open(base.path()).unwrap();
    let work = self::base();
    let shell = reporter(work.path(), "shell", "ME_TEST_REPORT");
    let program = reporter(work.path(), "program", "ME_TEST_PROGRAM");
    let output = work.path().join("report");
    let program_output = work.path().join("program report");
    let evaluated = work.path().join("evaluated");
    // A command that writes the text it was evaluated from, then expands `${HOME##*/}`
    // (the expansion Ptyxis performed too early) and ends the wrapper.
    let mut command = String::from("# `id` \"dq\" 'sq' ${1:-x} $(touch SENTINEL) \\ é %s %d\n");
    command.push_str(
        "printf '%s' \"$_me_command\" > \"$ME_TEST_EVALUATED\"; \
         printf '%s' \"${HOME##*/}\" > \"$ME_TEST_REPORT\"; exit 0",
    );
    let home = work.path().join("home name");
    let environment = [
        ("ME_TEST_REPORT", output.as_path()),
        ("ME_TEST_EVALUATED", evaluated.as_path()),
        ("ME_TEST_PROGRAM", program_output.as_path()),
        ("HOME", home.as_path()),
    ];
    let launches = [
        terminal_command_with_shell(
            Path::new("/usr/bin/xterm"),
            &request("", TerminalMode::Standard),
            &shell,
            None,
        )
        .unwrap(),
        terminal_command_with_shell(
            Path::new("/usr/bin/xterm"),
            &request(&command, TerminalMode::Standard),
            &shell,
            None,
        )
        .unwrap(),
        executable_terminal_with(Path::new("/usr/bin/xterm"), &program, &shell).unwrap(),
        TerminalLaunch::run(
            Path::new("/usr/bin/xterm"),
            vec![
                program.clone().into_os_string(),
                awkward("first"),
                OsString::new(),
                "x\ny".into(),
            ],
            Path::new("/"),
        ),
    ];
    for (index, launch) in launches.iter().enumerate() {
        // Staged, then inline: both forms deliver the same data.
        for staged in [true, false] {
            let terminal = if staged {
                launch.staged_command(&staging).unwrap().0
            } else {
                launch.inline_command()
            };
            let status = run(&terminal, work.path(), &environment);
            assert!(status.success(), "{index} staged {staged}: {status:?}");
            match index {
                // The shell, exactly, opened interactively.
                0 => assert_eq!(report(&output), [shell.as_os_str().as_bytes(), b"-i"]),
                1 => {
                    assert_eq!(fs::read_to_string(&evaluated).unwrap(), command);
                    assert_eq!(fs::read(&output).unwrap(), b"home name");
                    fs::remove_file(&output).unwrap();
                }
                // The executable without arguments, then the shell.
                2 => {
                    assert_eq!(report(&program_output), [program.as_os_str().as_bytes()]);
                    assert_eq!(report(&output), [shell.as_os_str().as_bytes(), b"-i"]);
                }
                _ => assert_eq!(
                    report(&program_output),
                    [
                        program.as_os_str().as_bytes(),
                        awkward("first").as_bytes(),
                        b"",
                        b"x\ny"
                    ]
                ),
            }
            assert!(requests(&base).is_empty(), "{index} staged {staged}");
        }
    }
    assert!(!work.path().join("SENTINEL").exists());
}

#[test]
fn the_wrapper_refuses_a_missing_or_damaged_request_without_running_anything() {
    let base = base();
    let staging = TerminalStaging::open(base.path()).unwrap();
    let wrapper = staging.wrapper().unwrap();
    let work = self::base();
    let shell = reporter(work.path(), "shell", "ME_TEST_REPORT");
    let output = work.path().join("report");
    let damaged = folder(&base).join("request-damaged");
    let valid = terminal_request::encode_request([OsStr::new("shell"), shell.as_os_str()]);
    let mut wrong_header = valid.clone();
    wrong_header[0] = b'M';
    let mut not_escaped = valid.clone();
    not_escaped.extend_from_slice(b"\\163x\n");
    for content in [
        None,
        Some(wrong_header),
        Some(not_escaped),
        Some(b"".to_vec()),
    ] {
        if let Some(content) = &content {
            fs::write(&damaged, content).unwrap();
        }
        let status = Command::new("/bin/sh")
            .arg(&wrapper)
            .arg(&damaged)
            .env("ME_TEST_REPORT", &output)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(1));
        assert!(!output.exists());
        assert!(!damaged.exists());
    }
}
