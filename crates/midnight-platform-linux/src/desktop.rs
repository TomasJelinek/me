use crate::LinuxFileSystem;
use midnight_core::{
    FsError, LocationKind, LocationService, NavigationLocation, PropertyService, ShellFlavor,
    TerminalMode, TerminalProcess, TerminalRequest, TerminalService,
};
use std::{
    ffi::OsString,
    fs,
    io::{self, Read},
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
use terminal_request::{TerminalPayload, TerminalStaging, WRAPPER};

/// The Debian/Ubuntu alternative is the user's configured terminal (policy requires
/// xterm-compatible `-e`). A recognized terminal behind it is launched directly (see
/// `configured_terminal`). Desktop terminals follow; xterm is the last resort.
const CONFIGURED_TERMINAL: &str = "/usr/bin/x-terminal-emulator";
/// Terminals whose own options `terminal_host_command` knows, by program name.
const RECOGNIZED_TERMINALS: &[&str] = &[
    "gnome-terminal",
    "konsole",
    "ptyxis",
    "xfce4-terminal",
    "xterm",
];
/// Each desktop's own terminals, in order: GNOME Terminal, then Ptyxis (GNOME's
/// default since GNOME 47, which may be the only one installed).
const DESKTOP_TERMINALS: &[(&str, &str)] = &[
    ("KDE", "/usr/bin/konsole"),
    ("GNOME", "/usr/bin/gnome-terminal"),
    ("GNOME", "/usr/bin/ptyxis"),
    ("XFCE", "/usr/bin/xfce4-terminal"),
];
const FALLBACK_TERMINAL: &str = "/usr/bin/xterm";
/// Where sudo is taken from for a root shell, in order; never from `PATH`.
const SUDO_CANDIDATES: [&str; 2] = ["/usr/bin/sudo", "/bin/sudo"];
const NO_SUDO: &str =
    "sudo is not installed in /usr/bin or /bin, so a root terminal cannot be opened.";

#[path = "terminal_request.rs"]
pub(crate) mod terminal_request;

#[cfg(test)]
#[path = "user_command_terminal_tests.rs"]
mod user_command_tests;

#[cfg(test)]
#[path = "terminal_shell_tests.rs"]
mod terminal_shell_tests;

#[cfg(test)]
#[path = "terminal_request_tests.rs"]
mod terminal_request_tests;

impl TerminalService for LinuxFileSystem {
    fn shell_flavor(&self) -> ShellFlavor {
        ShellFlavor::Posix
    }

    fn launch_terminal(
        &self,
        request: &TerminalRequest,
    ) -> Result<Box<dyn TerminalProcess>, FsError> {
        validate_terminal_request(request).map_err(|error| {
            FsError::from_io("launch terminal", &request.working_directory, error)
        })?;
        let sudo = match request.mode {
            TerminalMode::Standard => None,
            TerminalMode::Elevated => Some(sudo_executable(is_executable).ok_or_else(|| {
                FsError::from_io(
                    "find sudo",
                    &request.working_directory,
                    io::Error::new(io::ErrorKind::NotFound, NO_SUDO),
                )
            })?),
        };
        let executable = terminal_executable().map_err(|cause| {
            FsError::from_io("find system terminal", &request.working_directory, cause)
        })?;
        terminal_command(&executable, request, sudo)
            .and_then(TerminalLaunch::spawn)
            .map(|child| Box::new(child) as Box<dyn TerminalProcess>)
            .map_err(|error| FsError::from_io("launch terminal", &request.working_directory, error))
    }

    fn launch_terminal_with_environment(
        &self,
        request: &TerminalRequest,
        environment: &[(String, std::ffi::OsString)],
        cancel: &midnight_core::Cancellation,
    ) -> Result<Box<dyn TerminalProcess>, FsError> {
        let launch = prepare_user_terminal(request, environment, cancel)?;
        if cancel.is_cancelled() {
            return Err(FsError::from_io(
                "Custom Command terminal",
                &request.working_directory,
                io::ErrorKind::Interrupted.into(),
            ));
        }
        launch
            .spawn()
            .map(|child| Box::new(child) as Box<dyn TerminalProcess>)
            .map_err(|cause| {
                FsError::from_io("Custom Command terminal", &request.working_directory, cause)
            })
    }
}

/// A terminal to start: the terminal program with its own options, sudo for a root
/// shell, the folder, environment changes and what the constant wrapper script runs.
/// Nothing is written until it is spawned (or its `command` is taken), so preparing
/// one only validates.
#[derive(Debug)]
pub(crate) struct TerminalLaunch {
    terminal: PathBuf,
    sudo: Option<PathBuf>,
    directory: PathBuf,
    /// Applied in order; `None` removes the variable.
    environment: Vec<(OsString, Option<OsString>)>,
    /// Standard streams from and to `/dev/null` instead of the application's.
    detached: bool,
    payload: TerminalPayload,
}

impl TerminalLaunch {
    /// A terminal that runs `arguments[0]` with the rest as its arguments, in `directory`.
    pub(crate) fn run(terminal: &Path, arguments: Vec<OsString>, directory: &Path) -> Self {
        Self {
            terminal: terminal.to_path_buf(),
            sudo: None,
            directory: directory.to_path_buf(),
            environment: Vec::new(),
            detached: true,
            payload: TerminalPayload::Run { arguments },
        }
    }

    /// The terminal with its own options, then sudo, before the wrapper.
    fn host(&self) -> Command {
        let mut command = terminal_host_command(&self.terminal);
        if let Some(sudo) = &self.sudo {
            // Password interaction belongs entirely to sudo inside the external terminal.
            // No -S flag, password pipe, output capture, or implicit elevation is used.
            command.arg(sudo).arg("--");
        }
        command.current_dir(&self.directory);
        for (name, value) in &self.environment {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        if self.detached {
            command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
        }
        command
    }

    /// The wrapper's source and data as arguments (`/bin/sh -c WRAPPER midnight-terminal
    /// MODE FIELD...`): the form used when no private runtime folder is available. A
    /// terminal that rewrites its command's arguments (Ptyxis) corrupts this form.
    pub(crate) fn inline_command(&self) -> Command {
        let mut command = self.host();
        command
            .args(["/bin/sh", "-c", WRAPPER, "midnight-terminal"])
            .args(self.payload.fields());
        command
    }

    /// `/bin/sh WRAPPER-FILE REQUEST-FILE`: only plain paths reach the terminal. Also
    /// returns the request file, which the wrapper deletes once read.
    pub(crate) fn staged_command(
        &self,
        staging: &TerminalStaging,
    ) -> io::Result<(Command, PathBuf)> {
        let wrapper = staging.wrapper()?;
        let request = staging.request(self.payload.fields())?;
        let mut command = self.host();
        command.arg("/bin/sh").arg(wrapper).arg(&request);
        Ok((command, request))
    }

    /// The command to spawn now: staged in the private runtime folder when there is
    /// one, else inline. A request whose command is never spawned goes stale.
    pub(crate) fn command(self) -> Command {
        match TerminalStaging::current().map(|staging| self.staged_command(&staging)) {
            Some(Ok((command, _))) => command,
            _ => self.inline_command(),
        }
    }

    pub(crate) fn spawn(self) -> io::Result<Child> {
        self.spawn_with(TerminalStaging::current().as_ref())
    }

    /// Spawn staged in `staging` when it can be written, else inline; a request whose
    /// terminal does not start is deleted at once.
    pub(crate) fn spawn_with(self, staging: Option<&TerminalStaging>) -> io::Result<Child> {
        if let Some(staging) = staging
            && let Ok((mut command, request)) = self.staged_command(staging)
        {
            return command.spawn().inspect_err(|_| staging.discard(&request));
        }
        self.inline_command().spawn()
    }
}

pub(crate) fn prepare_user_terminal(
    request: &TerminalRequest,
    environment: &[(String, std::ffi::OsString)],
    cancel: &midnight_core::Cancellation,
) -> Result<TerminalLaunch, FsError> {
    let executable = terminal_executable().map_err(|cause| {
        FsError::from_io("find system terminal", &request.working_directory, cause)
    })?;
    prepare_user_terminal_with(&executable, request, environment, cancel)
}
fn prepare_user_terminal_with(
    executable: &Path,
    request: &TerminalRequest,
    environment: &[(String, std::ffi::OsString)],
    cancel: &midnight_core::Cancellation,
) -> Result<TerminalLaunch, FsError> {
    midnight_core::UserCommandProcess {
        working_directory: request.working_directory.clone(),
        invocation: midnight_core::UserCommandProcessInvocation::Terminal {
            shell: request.shell,
            script: request.command.clone(),
            environment: environment.to_vec(),
        },
    }
    .check(cancel)?;
    if request.mode != TerminalMode::Standard {
        return Err(FsError::from_io(
            "Custom Command terminal",
            &request.working_directory,
            io::Error::new(
                io::ErrorKind::Unsupported,
                "Custom Commands use normal-user terminals only.",
            ),
        ));
    }
    if !fs::metadata(&request.working_directory)
        .map_err(|cause| FsError::from_io("Custom Command cwd", &request.working_directory, cause))?
        .is_dir()
    {
        return Err(FsError::from_io(
            "Custom Command cwd",
            &request.working_directory,
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Command cwd is not a directory.",
            ),
        ));
    }
    let mut launch = terminal_command(executable, request, None).map_err(|cause| {
        FsError::from_io("Custom Command terminal", &request.working_directory, cause)
    })?;
    for key in midnight_core::USER_COMMAND_ENVIRONMENT {
        launch.environment.push((key.into(), None));
    }
    launch.environment.extend(
        environment
            .iter()
            .map(|(key, value)| (key.into(), Some(value.clone()))),
    );
    // The inline form is the longer one, so it bounds both.
    crate::user_commands::validate_os_arguments(&launch.inline_command()).map_err(|cause| {
        FsError::from_io("Custom Command terminal", &request.working_directory, cause)
    })?;
    Ok(launch)
}

/// The terminal for `request`: `sudo` is the system sudo for an elevated request.
fn terminal_command(
    executable: &Path,
    request: &TerminalRequest,
    sudo: Option<&Path>,
) -> io::Result<TerminalLaunch> {
    terminal_command_with_shell(
        executable,
        request,
        &interactive_shell(std::env::var_os("SHELL").as_deref()),
        sudo,
    )
}

/// The first installed sudo of `SUDO_CANDIDATES`.
fn sudo_executable(installed: impl Fn(&Path) -> bool) -> Option<&'static Path> {
    SUDO_CANDIDATES
        .into_iter()
        .map(Path::new)
        .find(|path| installed(path))
}

fn interactive_shell(preferred: Option<&std::ffi::OsStr>) -> PathBuf {
    preferred
        .map(Path::new)
        .filter(|path| {
            path.is_absolute() && !path.as_os_str().as_bytes().contains(&0) && is_executable(path)
        })
        .or_else(|| {
            [Path::new("/bin/bash"), Path::new("/bin/sh")]
                .into_iter()
                .find(|path| is_executable(path))
        })
        .unwrap_or(Path::new("/bin/sh"))
        .to_path_buf()
}

pub(crate) fn terminal_executable() -> io::Result<PathBuf> {
    let candidate = terminal_candidates(std::env::var_os("XDG_CURRENT_DESKTOP").as_deref())
        .into_iter()
        .find(|path| is_executable(path))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "No supported system terminal is installed.",
            )
        })?;
    Ok(if candidate == Path::new(CONFIGURED_TERMINAL) {
        configured_terminal(fs::canonicalize(candidate).ok().as_deref(), is_executable)
    } else {
        candidate.to_path_buf()
    })
}

/// The program to launch for the configured alternative resolving to `target`.
/// A recognized terminal, also behind its Debian `*.wrapper` script, is launched
/// itself when `installed` beside the target, so its own options keep the launched
/// process alive until the window closes (the wrappers and plain `-e` would return
/// at once). Any other target keeps the alternative and its policy-defined `-e`.
fn configured_terminal(target: Option<&Path>, installed: impl Fn(&Path) -> bool) -> PathBuf {
    target
        .and_then(|target| {
            let name = target.file_name()?.to_str()?;
            let name = name.strip_suffix(".wrapper").unwrap_or(name);
            RECOGNIZED_TERMINALS
                .contains(&name)
                .then(|| target.with_file_name(name))
        })
        .filter(|program| installed(program))
        .unwrap_or_else(|| PathBuf::from(CONFIGURED_TERMINAL))
}

/// Fixed absolute candidates in priority order; `desktop` is `XDG_CURRENT_DESKTOP`
/// (a colon-separated list such as `ubuntu:GNOME`), which only reorders them.
fn terminal_candidates(desktop: Option<&std::ffi::OsStr>) -> Vec<&'static Path> {
    let current = desktop.map(|value| value.as_bytes()).unwrap_or_default();
    let own = |name: &str| {
        current
            .split(|byte| *byte == b':')
            .any(|part| part.eq_ignore_ascii_case(name.as_bytes()))
    };
    let mut candidates = vec![Path::new(CONFIGURED_TERMINAL)];
    candidates.extend(
        DESKTOP_TERMINALS
            .iter()
            .filter(|(name, _)| own(name))
            .chain(DESKTOP_TERMINALS.iter().filter(|(name, _)| !own(name)))
            .map(|(_, path)| Path::new(*path)),
    );
    candidates.push(Path::new(FALLBACK_TERMINAL));
    candidates
}

pub(crate) fn executable_terminal(path: &Path) -> io::Result<Command> {
    executable_terminal_with(
        &terminal_executable()?,
        path,
        &interactive_shell(std::env::var_os("SHELL").as_deref()),
    )
    .map(TerminalLaunch::command)
}

pub(crate) fn executable_terminal_with(
    executable: &Path,
    path: &Path,
    shell: &Path,
) -> io::Result<TerminalLaunch> {
    if [executable, path, shell]
        .into_iter()
        .any(|path| !path.is_absolute() || path.as_os_str().as_bytes().contains(&0))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "executable activation requires absolute native paths without NUL",
        ));
    }
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "executable has no parent directory",
        )
    })?;
    // The executable path is data for the fixed wrapper, which invokes it directly,
    // letting the kernel honor its shebang; legacy .sh files retain the POSIX command
    // fallback. No filename is parsed as command source or shell options.
    Ok(TerminalLaunch {
        terminal: executable.to_path_buf(),
        sudo: None,
        directory: parent.to_path_buf(),
        environment: Vec::new(),
        detached: true,
        payload: TerminalPayload::Program {
            program: path.to_path_buf(),
            shell: shell.to_path_buf(),
        },
    })
}

fn terminal_command_with_shell(
    executable: &Path,
    request: &TerminalRequest,
    shell: &Path,
    sudo: Option<&Path>,
) -> io::Result<TerminalLaunch> {
    validate_terminal_request(request)?;
    if !executable.is_absolute()
        || !request.working_directory.is_absolute()
        || request.command.contains('\0')
        || request
            .working_directory
            .as_os_str()
            .as_bytes()
            .contains(&0)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "terminal requires absolute native paths and arguments without NUL",
        ));
    }
    let sudo = match request.mode {
        TerminalMode::Standard => None,
        TerminalMode::Elevated => Some(
            sudo.filter(|sudo| sudo.is_absolute())
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, NO_SUDO))?
                .to_path_buf(),
        ),
    };
    let shell = shell.to_path_buf();
    // The wrapper is not composed from filenames or user source. The submitted command
    // is data, explicitly evaluated by the wrapper only after submission.
    let payload = if request.command.is_empty() {
        TerminalPayload::Shell { shell }
    } else {
        TerminalPayload::Command {
            command: request.command.clone(),
            shell,
        }
    };
    Ok(TerminalLaunch {
        terminal: executable.to_path_buf(),
        sudo,
        directory: request.working_directory.clone(),
        environment: Vec::new(),
        detached: false,
        payload,
    })
}

/// The terminal program with the options after which its command's arguments follow.
/// Ptyxis runs as its own instance (`-s`), so the process lasts as long as its window,
/// as GNOME Terminal's `--wait`, Konsole's `--nofork` and Xfce's `--disable-server` do.
pub(crate) fn terminal_host_command(executable: &Path) -> Command {
    let mut command = Command::new(executable);
    crate::open_files::with_original_open_file_limit(&mut command);
    match executable.file_name().and_then(|name| name.to_str()) {
        Some("gnome-terminal") => {
            command.args(["--wait", "--"]);
        }
        Some("konsole") => {
            command.args(["--nofork", "-e"]);
        }
        Some("ptyxis") => {
            command.args(["-s", "--"]);
        }
        Some("xfce4-terminal") => {
            command.args(["--disable-server", "--execute"]);
        }
        _ => {
            command.arg("-e");
        }
    }
    command
}

fn validate_terminal_request(request: &TerminalRequest) -> io::Result<()> {
    if request.shell != ShellFlavor::Posix {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "This Linux adapter supports only its POSIX terminal",
        ));
    }
    Ok(())
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

impl PropertyService for LinuxFileSystem {
    fn show_properties(&self, _paths: &[PathBuf]) -> Result<bool, FsError> {
        Ok(false)
    }

    fn property_details(
        &self,
        path: &Path,
    ) -> Result<Option<midnight_core::PropertyDetails>, FsError> {
        crate::metadata::details(path).map(Some)
    }
}

impl LocationService for LinuxFileSystem {
    fn supports_system_location(&self, location: midnight_core::SystemLocation) -> bool {
        crate::open::supports_system_location(location)
    }

    fn locations(&self) -> Result<Vec<NavigationLocation>, FsError> {
        let mut locations: Vec<_> = crate::platform_volumes()?
            .into_iter()
            .map(|volume| NavigationLocation {
                id: volume.id,
                label: volume.label,
                path: volume.root,
                kind: LocationKind::Volume,
                drive_letter: None,
            })
            .collect();
        let temporary = std::env::temp_dir();
        if temporary.is_absolute() && temporary.is_dir() {
            locations.push(NavigationLocation {
                id: "temporary".into(),
                label: "Temporary files".into(),
                path: temporary,
                kind: LocationKind::Temporary,
                drive_letter: None,
            });
        }
        let Some(home) = self.home.as_ref().filter(|home| home.is_absolute()) else {
            return Ok(locations);
        };
        locations.push(NavigationLocation {
            id: "home".into(),
            label: "Home".into(),
            path: home.clone(),
            kind: LocationKind::Home,
            drive_letter: None,
        });
        let config_root = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        let config = read_bounded(&config_root.join("user-dirs.dirs"), 64 * 1024)
            .and_then(|bytes| String::from_utf8(bytes).ok());
        for (key, label, kind) in [
            ("DESKTOP", "Desktop", LocationKind::Desktop),
            ("DOCUMENTS", "Documents", LocationKind::Documents),
            ("DOWNLOAD", "Downloads", LocationKind::Downloads),
            ("PICTURES", "Pictures", LocationKind::Pictures),
            ("VIDEOS", "Videos", LocationKind::Videos),
            ("MUSIC", "Music", LocationKind::Music),
        ] {
            // When configured to $HOME, XDG marks a location disabled. Do not fabricate
            // an English directory in that case. Conventional defaults apply only when
            // the configuration itself is unavailable.
            let path = match config.as_deref() {
                Some(input) => user_directory(input, key, home),
                None => Some(home.join(label)),
            };
            if let Some(path) = path.filter(|path| path.is_dir()) {
                locations.push(NavigationLocation {
                    id: label.to_ascii_lowercase(),
                    label: label.into(),
                    path,
                    kind,
                    drive_letter: None,
                });
            }
        }
        Ok(locations)
    }
}

pub(crate) fn read_bounded(path: &Path, limit: usize) -> Option<Vec<u8>> {
    use rustix::fs::{Mode, OFlags, open};

    // A config symlink can resolve to a FIFO. Open without waiting for a writer,
    // then validate the opened descriptor, so a path replacement cannot bypass
    // the regular-file check. Regular-file symlinks remain supported.
    let descriptor = open(
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let file = fs::File::from(descriptor);
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= limit).then_some(bytes)
}

/// Parse the documented quoted user-directory format as data, never as shell code.
fn user_directory(input: &str, key: &str, home: &Path) -> Option<PathBuf> {
    let wanted = format!("XDG_{key}_DIR");
    for line in input.lines().rev() {
        let Some((name, value)) = line.trim().split_once('=') else {
            continue;
        };
        if name.trim() != wanted {
            continue;
        }
        let value = value.trim().strip_prefix('"')?;
        let mut escaped = false;
        let mut end = None;
        for (index, ch) in value.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                end = Some(index);
                break;
            }
        }
        let end = end?;
        let tail = value[end + 1..].trim();
        if !tail.is_empty() && !tail.starts_with('#') {
            return None;
        }
        let raw = &value[..end];
        if raw == "$HOME" {
            return None;
        }
        let (relative, body) = match raw.strip_prefix("$HOME/") {
            Some(body) => (true, body),
            None => (false, raw),
        };
        let mut decoded = String::new();
        let mut chars = body.chars();
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => {
                    let escaped = chars.next()?;
                    if !['\\', '"', '$', '`'].contains(&escaped) {
                        return None;
                    }
                    decoded.push(escaped);
                }
                '$' | '`' | '\0' => return None,
                _ => decoded.push(ch),
            }
        }
        let path = if relative {
            // The shell reads `$HOME//x` as `~/x`; an absolute body must not
            // replace the home directory.
            home.join(decoded.trim_start_matches('/'))
        } else {
            PathBuf::from(decoded)
        };
        return (path.is_absolute() && path != home).then_some(path);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn empty_terminal_launch_uses_interactive_shell_without_command_evaluation() {
        let directory = PathBuf::from("/home/文档/👩🏽‍💻 ; $()");
        for (executable, prefix) in [
            ("/usr/bin/xterm", vec!["-e"]),
            ("/usr/bin/konsole", vec!["--nofork", "-e"]),
            ("/usr/bin/gnome-terminal", vec!["--wait", "--"]),
            ("/usr/bin/ptyxis", vec!["-s", "--"]),
            (
                "/usr/bin/xfce4-terminal",
                vec!["--disable-server", "--execute"],
            ),
            ("/usr/bin/x-terminal-emulator", vec!["-e"]),
        ] {
            for mode in [TerminalMode::Standard, TerminalMode::Elevated] {
                let request = TerminalRequest {
                    shell: ShellFlavor::Posix,
                    mode,
                    command: String::new(),
                    working_directory: directory.clone(),
                };
                let command = terminal_command_with_shell(
                    Path::new(executable),
                    &request,
                    Path::new("/bin/bash"),
                    Some(Path::new("/usr/bin/sudo")),
                )
                .unwrap()
                .inline_command();
                let mut expected = prefix.clone();
                if mode == TerminalMode::Elevated {
                    expected.extend(["/usr/bin/sudo", "--"]);
                }
                expected.extend([
                    "/bin/sh",
                    "-c",
                    WRAPPER,
                    "midnight-terminal",
                    "shell",
                    "/bin/bash",
                ]);
                let arguments: Vec<_> = command.get_args().collect();
                assert_eq!(
                    arguments,
                    expected.iter().map(OsStr::new).collect::<Vec<_>>()
                );
                assert_eq!(command.get_program(), executable);
                assert_eq!(command.get_current_dir(), Some(directory.as_path()));
            }
        }
    }

    #[test]
    fn empty_terminal_launch_keeps_native_path_and_nul_validation() {
        for (command, directory) in [
            ("", "relative"),
            ("", "/bad\0path"),
            ("echo\0bad", "/valid"),
        ] {
            let request = TerminalRequest {
                shell: ShellFlavor::Posix,
                mode: TerminalMode::Standard,
                command: command.into(),
                working_directory: directory.into(),
            };
            assert_eq!(
                terminal_command(Path::new("/usr/bin/xterm"), &request, None)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }

    fn assert_fifo_read_does_not_wait_for_a_writer(use_symlink: bool) {
        use rustix::fs::{CWD, Mode, OFlags, mkfifoat, open};
        use std::{os::unix::fs::symlink, sync::mpsc, thread, time::Duration};

        let temporary = tempfile::tempdir().unwrap();
        let fifo = temporary.path().join("config-fifo");
        mkfifoat(CWD, &fifo, Mode::RUSR | Mode::WUSR).unwrap();
        let path = if use_symlink {
            let link = temporary.path().join("user-dirs.dirs");
            symlink(&fifo, &link).unwrap();
            link
        } else {
            fifo.clone()
        };
        let (started_tx, started_rx) = mpsc::channel();
        let (result_tx, result_rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            started_tx.send(()).unwrap();
            let result = read_bounded(&path, 64 * 1024);
            result_tx.send(result).unwrap();
        });
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let immediate = result_rx.recv_timeout(Duration::from_millis(500));
        if let Ok(result) = &immediate {
            assert_eq!(result, &None);
        } else {
            // Release the original blocking File::open before failing this regression.
            // NONBLOCK on this writer keeps the test cleanup from itself waiting.
            let writer = open(
                &fifo,
                OFlags::WRONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .unwrap();
            assert_eq!(
                result_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
                None
            );
            drop(writer);
        }
        worker.join().unwrap();
        assert!(
            immediate.is_ok(),
            "read_bounded waited for a FIFO writer (symlink: {use_symlink})"
        );
    }

    #[test]
    fn bounded_config_read_rejects_fifo_without_waiting_for_writer() {
        assert_fifo_read_does_not_wait_for_a_writer(false);
    }

    #[test]
    fn bounded_config_read_rejects_symlink_to_fifo_without_waiting_for_writer() {
        assert_fifo_read_does_not_wait_for_a_writer(true);
    }

    #[test]
    fn bounded_config_read_accepts_regular_file_symlink_and_enforces_byte_limit() {
        let temporary = tempfile::tempdir().unwrap();
        let regular = temporary.path().join("regular-config");
        let link = temporary.path().join("config-link");
        fs::write(&regular, b"abc").unwrap();
        std::os::unix::fs::symlink(&regular, &link).unwrap();
        assert_eq!(read_bounded(&link, 3), Some(b"abc".to_vec()));
        assert_eq!(read_bounded(&link, 2), None);
        assert_eq!(read_bounded(temporary.path(), 3), None);
        assert_eq!(read_bounded(Path::new("/dev/null"), 3), None);
    }

    #[test]
    fn terminal_passes_command_as_data_and_preserves_native_working_directory() {
        let directory = PathBuf::from("/home/文档/‘ ’ ; $()");
        let text = "printf '%s' '👩🏽‍💻 e\u{301}'; echo done";
        let request = TerminalRequest {
            shell: ShellFlavor::Posix,
            mode: midnight_core::TerminalMode::Standard,
            command: text.into(),
            working_directory: directory.clone(),
        };
        let command = terminal_command(Path::new("/usr/bin/xterm"), &request, None)
            .unwrap()
            .inline_command();
        assert_eq!(command.get_current_dir(), Some(directory.as_path()));
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(
            &args[..3],
            &[OsStr::new("-e"), OsStr::new("/bin/sh"), OsStr::new("-c")]
        );
        assert_eq!(args[5], OsStr::new("command"));
        assert_eq!(args[6], OsStr::new(text));
        assert!(!args[3].to_str().unwrap().contains(text));
        assert!(
            !args[3]
                .to_str()
                .unwrap()
                .contains(directory.to_str().unwrap())
        );
    }

    #[test]
    fn sudo_mode_is_explicit_and_passes_only_exact_positional_command_to_terminal() {
        let source = "printf '%s' '文档 👩🏽‍💻 e\u{301} ! $x'";
        let request = TerminalRequest {
            command: source.into(),
            working_directory: PathBuf::from("/home/文档 ; $()"),
            shell: ShellFlavor::Posix,
            mode: midnight_core::TerminalMode::Elevated,
        };
        let command = terminal_command(
            Path::new("/usr/bin/xterm"),
            &request,
            Some(Path::new("/usr/bin/sudo")),
        )
        .unwrap()
        .inline_command();
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(
            &args[..5],
            &[
                OsStr::new("-e"),
                OsStr::new("/usr/bin/sudo"),
                OsStr::new("--"),
                OsStr::new("/bin/sh"),
                OsStr::new("-c")
            ]
        );
        assert_eq!(args[5], OsStr::new(WRAPPER));
        assert_eq!(args[6], OsStr::new("midnight-terminal"));
        assert_eq!(args[7], OsStr::new("command"));
        assert_eq!(args[8], OsStr::new(source));
        assert_eq!(args.len(), 10);
        assert_eq!(
            command.get_current_dir(),
            Some(request.working_directory.as_path())
        );
        assert!(!args.iter().any(|argument| *argument == OsStr::new("-S")));
    }

    #[test]
    fn a_root_shell_takes_sudo_from_the_system_directories_and_runs_in_the_folder_as_argv() {
        // Found in this order, never through PATH.
        assert_eq!(sudo_executable(|_| true), Some(Path::new("/usr/bin/sudo")));
        assert_eq!(
            sudo_executable(|path| path == Path::new("/bin/sudo")),
            Some(Path::new("/bin/sudo"))
        );
        assert_eq!(sudo_executable(|_| false), None);
        // A folder named `x" & calc & "`: data on the process, never shell source.
        let directory = PathBuf::from("/srv/x\" & calc & \"/文档 ; $(id)");
        let request = TerminalRequest {
            shell: ShellFlavor::Posix,
            mode: TerminalMode::Elevated,
            command: String::new(),
            working_directory: directory.clone(),
        };
        let terminal = |sudo| {
            terminal_command_with_shell(
                Path::new("/usr/bin/xterm"),
                &request,
                Path::new("/bin/bash"),
                sudo,
            )
        };
        let command = terminal(Some(Path::new("/bin/sudo")))
            .unwrap()
            .inline_command();
        let arguments: Vec<_> = command.get_args().collect();
        assert_eq!(
            arguments,
            [
                "-e",
                "/bin/sudo",
                "--",
                "/bin/sh",
                "-c",
                WRAPPER,
                "midnight-terminal",
                "shell",
                "/bin/bash",
            ]
            .map(OsStr::new)
        );
        assert_eq!(command.get_program(), "/usr/bin/xterm");
        assert_eq!(command.get_current_dir(), Some(directory.as_path()));
        // Without sudo there is no root shell, and the reason says so.
        let error = terminal(None).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert_eq!(error.to_string(), NO_SUDO);
    }

    #[test]
    fn linux_rejects_foreign_shells_without_implicit_fallback() {
        for shell in [ShellFlavor::PowerShell, ShellFlavor::Cmd] {
            let request = TerminalRequest {
                command: "echo 文档".into(),
                working_directory: PathBuf::from("/tmp"),
                shell,
                mode: midnight_core::TerminalMode::Standard,
            };
            assert_eq!(
                terminal_command(Path::new("/usr/bin/xterm"), &request, None)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::Unsupported
            );
        }
    }

    #[test]
    fn xdg_config_is_parsed_without_shell_expansion_or_loss_of_unicode() {
        let home = Path::new("/home/Žluťoučký");
        assert_eq!(
            user_directory("XDG_DESKTOP_DIR=\"$HOME/文档\\\" 👩🏽‍💻\"", "DESKTOP", home),
            Some(home.join("文档\" 👩🏽‍💻"))
        );
        assert_eq!(
            user_directory("XDG_DOWNLOAD_DIR=\"/srv/Downloads\"", "DOWNLOAD", home),
            Some(PathBuf::from("/srv/Downloads"))
        );
        assert_eq!(
            user_directory("XDG_DESKTOP_DIR=\"$HOME//etc\"", "DESKTOP", home),
            Some(home.join("etc"))
        );
        for bad in [
            "XDG_DESKTOP_DIR=\"$(touch /tmp/pwn)\"",
            "XDG_DESKTOP_DIR=\"$OTHER/path\"",
            "XDG_DESKTOP_DIR=\"relative\"",
            "XDG_DESKTOP_DIR=\"$HOME\"",
            "XDG_DESKTOP_DIR=\"$HOME//\"",
            "XDG_DESKTOP_DIR=\"$HOME/x\"; evil",
        ] {
            assert!(user_directory(bad, "DESKTOP", home).is_none(), "{bad}");
        }
    }
}
