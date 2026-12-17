//! UAC launches a dedicated helper; a local named pipe is bound to both process identities.
//! After its first listing the helper serves the authorization session over the same pipe.
use crate::{
    HelperDigest, cancelled, helper,
    protocol::{self, Reply, Request},
};
use midnight_core::Cancellation;
use std::{
    ffi::{OsStr, OsString},
    io::{self, Read, Write},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr, thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        DUPLICATE_CLOSE_SOURCE, DuplicateHandle, ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, FILETIME,
        GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, LocalFree, WAIT_TIMEOUT,
    },
    Security::{
        Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW, DuplicateToken,
        SECURITY_ATTRIBUTES, SecurityIdentification, TOKEN_DUPLICATE, TOKEN_QUERY,
    },
    Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_READ_ATTRIBUTES,
        FILE_READ_DATA, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_DISK,
        GetFileType, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
        SECURITY_SQOS_PRESENT, SYNCHRONIZE,
    },
    System::{
        Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize},
        Pipes::{
            CreateNamedPipeW, GetNamedPipeClientProcessId, GetNamedPipeServerProcessId,
            PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
            WaitNamedPipeW,
        },
        Threading::{
            GetCurrentProcess, GetCurrentProcessId, GetProcessId, GetProcessTimes, OpenProcess,
            OpenProcessToken, PROCESS_DUP_HANDLE, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SYNCHRONIZE, WaitForSingleObject,
        },
    },
    UI::{
        Shell::{
            SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
            ShellExecuteExW,
        },
        WindowsAndMessaging::SW_HIDE,
    },
};

#[path = "windows_channel.rs"]
mod channel;
#[path = "windows_children.rs"]
mod children;
#[path = "windows_listing.rs"]
mod listing;
#[path = "windows_trust.rs"]
mod trust;
use channel::{Channel, Monitor};
pub(crate) use listing::{
    Directory, Location, list_directory, open_directory, open_file_folder, open_file_in,
};

/// The requesting account, for whom files are opened: an identification token of the
/// requester's process.
pub(crate) type Invoker = OwnedHandle;
/// A file that the helper opened for the requester.
pub(crate) type Opened = OwnedHandle;

/// [`crate::read_denied`]: an open for reading data (sharing everything, so another
/// program's lock is no denial) refused for lack of permission. Nothing is read.
pub(crate) fn read_denied(path: &Path) -> bool {
    // The verbatim spelling that the helper opens: a path longer than MAX_PATH, or a name
    // that ends in a dot or a space, then reaches the same file here as there.
    let Ok(name) = listing::verbatim(path).or_else(|_| wide(path.as_os_str())) else {
        return false;
    };
    // SAFETY: a terminated path; a successful open's handle is closed at once.
    let raw = unsafe {
        CreateFileW(
            name.as_ptr(),
            FILE_READ_DATA,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        )
    };
    if raw == INVALID_HANDLE_VALUE {
        return io::Error::last_os_error().raw_os_error() == Some(ERROR_ACCESS_DENIED as i32);
    }
    // SAFETY: the new handle, closed once.
    drop(unsafe { OwnedHandle::from_raw_handle(raw) });
    false
}

/// An identification token of the process `peer`: whose rights decide whether a folder's
/// files may be opened for it ([`listing::open_file_in`]).
fn requester_token(peer: &OwnedHandle) -> io::Result<OwnedHandle> {
    let mut primary = ptr::null_mut();
    // SAFETY: a live process handle and an output that receives a new handle on success.
    if unsafe {
        OpenProcessToken(
            peer.as_raw_handle(),
            TOKEN_QUERY | TOKEN_DUPLICATE,
            &mut primary,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let primary = handle(primary)?;
    let mut identification = ptr::null_mut();
    // SAFETY: a live token handle and an output that receives a new handle on success.
    if unsafe {
        DuplicateToken(
            primary.as_raw_handle(),
            SecurityIdentification,
            &mut identification,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    handle(identification)
}

/// Change sessions are Linux only (`helper::Session::begin_changes` refuses them here).
pub(crate) fn rename_in(_: &Directory, _: &[u8], _: &[u8]) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}
/// See [`rename_in`].
pub(crate) fn delete_in(
    _: &Directory,
    _: &[u8],
    _: &midnight_core::Cancellation,
) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}
pub(crate) use trust::requirement;

const TIMEOUT: Duration = protocol::REQUEST_TIMEOUT;
/// Wait between attempts while another client holds the single pipe instance.
const BUSY_WAIT: Duration = Duration::from_millis(50);
/// How long a cancelled session request still waits for its reply, which keeps the session's
/// channel in step; a reply that takes longer ends the session.
const CANCEL_GRACE: Duration = Duration::from_secs(2);
/// How long ending a session waits to hand the helper its close request.
const CLOSE_WAIT: Duration = Duration::from_millis(200);

pub(crate) fn encode_path(path: &Path) -> Vec<u8> {
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}
pub(crate) fn decode_path(bytes: &[u8]) -> io::Result<PathBuf> {
    if !bytes.len().is_multiple_of(2) {
        return Err(protocol::invalid("Odd UTF-16 path byte count"));
    }
    let units: Vec<_> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .collect();
    if units.contains(&0) {
        return Err(protocol::invalid("NUL in native path"));
    }
    Ok(PathBuf::from(OsString::from_wide(&units)))
}
/// Refuse a helper that another account could change before it runs elevated, or (with the
/// shipped digest) whose content differs from the shipped helper.
pub(crate) fn protected_helper(helper: &Path, shipped: Option<&HelperDigest>) -> io::Result<()> {
    trust::pin_helper(helper, shipped).map(drop)
}
/// UAC itself needs no installed program.
pub(crate) fn system_authorization() -> io::Result<()> {
    Ok(())
}
fn wide(value: &OsStr) -> io::Result<Vec<u16>> {
    let mut result: Vec<_> = value.encode_wide().collect();
    if result.contains(&0) {
        return Err(protocol::invalid("NUL in helper argument"));
    }
    result.push(0);
    Ok(result)
}
fn handle(raw: HANDLE) -> io::Result<OwnedHandle> {
    if raw.is_null() || raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful native creation returned one owned handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}
fn stamp(process: HANDLE) -> io::Result<u64> {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: process has query rights and all output pointers are initialized.
    if unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}
fn nonce() -> io::Result<([u8; 32], String)> {
    let mut raw = [0; 32];
    getrandom::fill(&mut raw).map_err(|error| io::Error::other(error.to_string()))?;
    Ok((raw, raw.iter().map(|v| format!("{v:02x}")).collect()))
}
fn parse_nonce(value: &OsString) -> io::Result<([u8; 32], String)> {
    let text = value
        .to_str()
        .ok_or_else(|| protocol::invalid("Invalid channel nonce"))?;
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(protocol::invalid("Invalid channel nonce"));
    }
    let mut raw = [0; 32];
    for (index, byte) in raw.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16)
            .map_err(|_| protocol::invalid("Invalid channel nonce"))?;
    }
    Ok((raw, text.to_owned()))
}
fn pipe_name(nonce: &str) -> io::Result<Vec<u16>> {
    wide(OsStr::new(&format!(
        r"\\.\pipe\MidnightExplorer.List.{nonce}"
    )))
}
fn query_process(pid: u32) -> io::Result<OwnedHandle> {
    // SAFETY: query/wait access only; ownership is taken only after success.
    handle(unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        )
    })
}
fn server(name: &[u16]) -> io::Result<OwnedHandle> {
    let sddl = wide(OsStr::new("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;OW)"))?;
    let mut descriptor = ptr::null_mut();
    // SAFETY: a terminated static descriptor string and valid output pointer.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    // SAFETY: descriptor remains valid through creation; handles are never inheritable.
    let raw = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            64 * 1024,
            64 * 1024,
            0,
            &attributes,
        )
    };
    let error = io::Error::last_os_error();
    // SAFETY: ConvertStringSecurityDescriptorToSecurityDescriptorW allocated the descriptor.
    unsafe {
        LocalFree(descriptor);
    }
    if raw == INVALID_HANDLE_VALUE {
        Err(error)
    } else {
        handle(raw)
    }
}

/// Run the consent launch on its own short-lived STA: Shell verbs may be delegated to COM
/// extensions, and a backend worker thread must not keep an apartment afterwards.
fn launch_elevated(
    executable: Vec<u16>,
    parameters: Vec<u16>,
    directory: Vec<u16>,
) -> io::Result<OwnedHandle> {
    let verb = wide(OsStr::new("runas"))?;
    thread::Builder::new()
        .name("authorization-launch".into())
        .spawn(move || {
            // SAFETY: this new thread initializes and later uninitializes its own apartment.
            let apartment = unsafe {
                CoInitializeEx(
                    ptr::null(),
                    (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
                )
            };
            // SAFETY: SHELLEXECUTEINFOW is a plain C structure; all-zero is a valid start.
            let mut launch: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
            launch.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
            launch.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
            launch.lpVerb = verb.as_ptr();
            launch.lpFile = executable.as_ptr();
            launch.lpParameters = parameters.as_ptr();
            launch.lpDirectory = directory.as_ptr();
            launch.nShow = SW_HIDE;
            // SAFETY: all terminated strings remain live; this is the sole explicit UAC launch.
            let result = if unsafe { ShellExecuteExW(&mut launch) } == 0 {
                Err(io::Error::last_os_error())
            } else if launch.hProcess.is_null() {
                // A successful launch may hand over no process (a DDE or reused instance);
                // the thread's last error would then name an unrelated or no failure.
                Err(io::Error::other(
                    "Windows started no authorization helper process",
                ))
            } else {
                handle(launch.hProcess)
            };
            if apartment >= 0 {
                // SAFETY: balances the successful initialization on this thread.
                unsafe { CoUninitialize() };
            }
            result
        })?
        .join()
        .map_err(|_| io::Error::other("Authorization launch failed"))?
}

/// The requester's end of a helper's session. Dropping it hands the helper a close request,
/// closes the pipe (the helper ends on either) and then releases its authorization slot.
pub(crate) struct Connection {
    io: Channel,
    /// `None` only for an in-process test helper, which takes no slot.
    _child: Option<children::Reservation>,
}

impl Connection {
    /// One more request of the session. Cancellation is honoured once the reply has not
    /// arrived within a short grace, which ends the session.
    pub(crate) fn exchange(
        &mut self,
        request: &Request,
        cancel: &Cancellation,
    ) -> io::Result<Reply> {
        self.io
            .begin(cancel.clone(), Instant::now() + TIMEOUT, CANCEL_GRACE);
        protocol::write_request(&mut self.io, request)?;
        protocol::read_reply(&mut self.io)
    }

    /// The handle that follows a successful `Open` reply, within the same exchange's
    /// deadline and cancellation grace: its value in this process, which the helper
    /// duplicated here read-only. Only a file on a disk is accepted; anything else is closed.
    pub(crate) fn receive_handle(&mut self) -> io::Result<OwnedHandle> {
        let mut value = [0u8; 8];
        self.io.read_exact(&mut value)?;
        let raw = u64::from_le_bytes(value) as usize as HANDLE;
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            return Err(protocol::invalid("The authorization helper sent no file"));
        }
        // SAFETY: the helper duplicated this handle into this process for this reply and
        // keeps no claim on it; it is owned here from now on.
        let file = unsafe { OwnedHandle::from_raw_handle(raw) };
        // SAFETY: a live handle; the query has no other effect.
        if unsafe { GetFileType(file.as_raw_handle()) } != FILE_TYPE_DISK {
            return Err(protocol::invalid(
                "The authorization helper returned an unexpected file",
            ));
        }
        Ok(file)
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.io.begin(
            Cancellation::default(),
            Instant::now() + CLOSE_WAIT,
            Duration::ZERO,
        );
        let _ = protocol::write_request(&mut self.io, &Request::Close);
    }
}

/// Ask for consent, start the helper and send it the session's first request.
pub(crate) fn start(
    helper: &Path,
    request: &Request,
    cancel: &Cancellation,
    shipped: Option<&HelperDigest>,
) -> io::Result<(Connection, Reply)> {
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    let mut child = children::Reservation::acquire()?;
    // The pins prevent replacement of every validated component until this call returns,
    // which is after the elevated process has opened its image. The helper's digest is
    // computed through its pin, so the launched image is the verified content.
    let pins = trust::pin_helper(helper, shipped)?;
    let pinned = pins
        .first()
        .ok_or_else(|| protocol::invalid("Missing authorization helper"))?;
    let executable = trust::shell_path(helper, pinned);
    let (nonce, text) = nonce()?;
    let pipe = server(&pipe_name(&text)?)?;
    let directory = executable
        .parent()
        .ok_or_else(|| protocol::invalid("Missing helper parent"))?;
    // SAFETY: querying our own process identity does not transfer a handle.
    let parent = unsafe { GetCurrentProcessId() };
    let created = stamp(unsafe { GetCurrentProcess() })?;
    let parameters = wide(OsStr::new(&format!("--pipe {text} {parent} {created}")))?;
    let process = launch_elevated(
        wide(executable.as_os_str())?,
        parameters,
        wide(directory.as_os_str())?,
    )?;
    let peer = child.launched(process)?;
    let mut io = Channel::new(pipe, cancel.clone(), Instant::now() + TIMEOUT)?;
    io.connect(peer.as_raw_handle())?;
    let mut client_pid = 0;
    // SAFETY: pipe and retained launched-process handles are live; output is initialized.
    if unsafe { GetNamedPipeClientProcessId(io.pipe().as_raw_handle(), &mut client_pid) } == 0
        || client_pid != unsafe { GetProcessId(peer.as_raw_handle()) }
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Unexpected helper process",
        ));
    }
    // The nonce is visible in the pipe name and command line; the PID and process-time checks
    // above and in the helper bind the channel. Matching it rejects a stale or foreign helper.
    io.write_all(&nonce)?;
    let mut proof = [0; 32];
    io.read_exact(&mut proof)?;
    if proof != nonce {
        return Err(protocol::invalid("Helper nonce mismatch"));
    }
    protocol::write_request(&mut io, request)?;
    let reply = protocol::read_reply(&mut io)?;
    drop(pins);
    Ok((
        Connection {
            io,
            _child: Some(child),
        },
        reply,
    ))
}

/// Open the requester's pipe as an elevated client. Identification-only quality of service
/// means no pipe server, even one that squats on the name, can impersonate this process.
fn connect_client(name: &[u16], requester: HANDLE, deadline: Instant) -> io::Result<OwnedHandle> {
    loop {
        if Instant::now() >= deadline {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "Helper timeout"));
        }
        // SAFETY: requester is retained by the caller; a zero timeout never blocks.
        if unsafe { WaitForSingleObject(requester, 0) } != WAIT_TIMEOUT {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "Requesting process ended",
            ));
        }
        // SAFETY: a terminated pipe name; ownership is taken only on success.
        let raw = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                ptr::null_mut(),
            )
        };
        if raw != INVALID_HANDLE_VALUE {
            return handle(raw);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_PIPE_BUSY as i32) {
            return Err(error);
        }
        // SAFETY: a terminated pipe name; this bounded wait returns when an instance listens.
        unsafe { WaitNamedPipeW(name.as_ptr(), channel::millis(BUSY_WAIT)) };
    }
}

pub(crate) fn serve(args: &[OsString]) -> io::Result<()> {
    serve_with(args, || std::process::exit(1), &helper::Limits::SESSION)
}

/// The helper's end of the pipe, with the requester's process for its watch and the
/// requesting account for file opens (`None` opens no file).
struct PipeRequester {
    io: Channel,
    peer: OwnedHandle,
    terminate: fn(),
    invoker: Option<OwnedHandle>,
}

impl PipeRequester {
    /// The requester's process, opened to receive a handle: the same process as `peer`
    /// (its creation time is compared), so a reused process ID never receives one.
    fn receiver(&self) -> io::Result<OwnedHandle> {
        // SAFETY: a live process handle; querying its ID transfers nothing.
        let pid = unsafe { GetProcessId(self.peer.as_raw_handle()) };
        // SAFETY: ownership is taken only on success.
        let target = handle(unsafe {
            OpenProcess(
                PROCESS_DUP_HANDLE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                pid,
            )
        })?;
        if stamp(target.as_raw_handle())? != stamp(self.peer.as_raw_handle())? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Requesting process changed",
            ));
        }
        Ok(target)
    }
}
impl Read for PipeRequester {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.io.read(data)
    }
}
impl Write for PipeRequester {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.io.write(data)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.io.flush()
    }
}
impl helper::Requester for PipeRequester {
    type Watch = Monitor;
    fn set_deadline(&mut self, deadline: Instant) {
        self.io
            .begin(Cancellation::default(), deadline, Duration::ZERO);
    }
    fn watch(&self, deadline: Instant, cancel: &Cancellation) -> io::Result<Monitor> {
        Monitor::start(
            self.io.pipe(),
            self.peer.try_clone()?,
            deadline,
            cancel.clone(),
            self.terminate,
        )
    }

    fn invoker(&self) -> Option<Invoker> {
        self.invoker
            .as_ref()
            .and_then(|token| token.try_clone().ok())
    }

    /// Duplicate `file` into the requester's process with read access only and send the
    /// new handle's value. If the value cannot be sent, the handle is closed in the
    /// requester again, so a lost reply leaves nothing open there.
    fn send_handle(&mut self, file: &OwnedHandle) -> io::Result<()> {
        let target = self.receiver()?;
        let mut duplicate = ptr::null_mut();
        // SAFETY: live handles of this process and the target; the duplicate belongs to the
        // target process and is only named here.
        if unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                file.as_raw_handle(),
                target.as_raw_handle(),
                &mut duplicate,
                FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                0,
                0,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let sent = self
            .io
            .write_all(&(duplicate as usize as u64).to_le_bytes())
            .and_then(|()| self.io.flush());
        if sent.is_err() {
            // SAFETY: closes the handle created above in the target; nothing else uses it.
            unsafe {
                DuplicateHandle(
                    target.as_raw_handle(),
                    duplicate,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    0,
                    0,
                    DUPLICATE_CLOSE_SOURCE,
                )
            };
        }
        sent
    }
}

fn serve_with(args: &[OsString], terminate: fn(), limits: &helper::Limits) -> io::Result<()> {
    if args.len() != 4 || args[0] != "--pipe" {
        return Err(protocol::invalid("Invalid helper arguments"));
    }
    let (nonce, text) = parse_nonce(&args[1])?;
    let parent_pid: u32 = args[2]
        .to_str()
        .and_then(|v| v.parse().ok())
        .filter(|pid| *pid != 0)
        .ok_or_else(|| protocol::invalid("Invalid parent PID"))?;
    let created: u64 = args[3]
        .to_str()
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| protocol::invalid("Invalid parent identity"))?;
    let peer = query_process(parent_pid)?;
    if stamp(peer.as_raw_handle())? != created {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Parent process changed",
        ));
    }
    let started = Instant::now();
    let deadline = started + limits.request;
    let pipe = connect_client(&pipe_name(&text)?, peer.as_raw_handle(), deadline)?;
    let mut server_pid = 0;
    // SAFETY: the live pipe handle and an initialized output.
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut server_pid) } == 0
        || server_pid != parent_pid
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Unexpected requesting process",
        ));
    }
    let mut io = Channel::new(pipe, Cancellation::default(), deadline)?;
    let mut challenge = [0; 32];
    io.read_exact(&mut challenge)?;
    if challenge != nonce {
        return Err(protocol::invalid("Request nonce mismatch"));
    }
    io.write_all(&nonce)?;
    // Without the requesting account's token (another account approved the prompt and may
    // not query it), the session lists folders and opens no file.
    let invoker = requester_token(&peer).ok();
    let mut requester = PipeRequester {
        io,
        peer,
        terminate,
        invoker,
    };
    helper::serve_session(&mut requester, started, deadline, limits)
}

#[cfg(test)]
#[path = "windows_tests.rs"]
mod tests;
