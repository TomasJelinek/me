//! Audited pointer/callback boundary; native memory is trusted but metadata is bounded.
use crate::{
    Filesystem, Reply,
    api::{self, ErrorCode, Failure, Request, Response, abi::*},
    runtime,
};

/// Cancellation is borrowed for one synchronous call, never a stored native callback.
///
/// ```compile_fail
/// use midnight_filesystem_plugin_sdk::CallContext;
/// fn retain(context:&CallContext<'_>)->Box<dyn Fn()->bool>{
///     Box::new(move||context.is_cancelled())
/// }
/// ```
pub struct CallContext<'call> {
    cancel: &'call Cancellation,
    config: Config,
}
impl CallContext<'_> {
    pub fn is_cancelled(&self) -> bool {
        self.cancel.cancelled.is_some_and(|callback| {
            // SAFETY: the caller retains a thread-safe, non-reentrant callback/context
            // until this call returns; the safe context cannot escape that borrow.
            unsafe { callback(self.cancel.context) != 0 }
        })
    }
    pub fn config(&self) -> Config {
        self.config
    }
}
fn guarded(action: impl FnOnce() -> Status) -> Status {
    runtime::contain(action).unwrap_or(PANICKED)
}

/// Fill the v1 descriptor. All callbacks are optional pointers in its representation.
/// # Safety
/// `out` must be aligned, mapped and writable for `capacity` bytes during the call.
pub unsafe fn entry<F: Filesystem>(
    out: *mut Api,
    capacity: u32,
    id: &'static str,
    version: &'static str,
    capabilities: u64,
) -> Status {
    // SAFETY: the caller upholds the same contract.
    unsafe { entry_requiring_host_minor::<F>(out, capacity, id, version, capabilities, 0) }
}

/// [`entry`] for a provider that also reports a value that a later host minor defines
/// without a capability, such as `StorageKind::Local` (`LOCAL_STORAGE_HOST_MINOR`): the
/// descriptor requires at least `minimum_host_minor`, and the package manifest must
/// require the same. A minor above this ABI's own is INVALID. A descriptor that a host
/// older than `LOCAL_STORAGE_HOST_MINOR` may load reports `Local` as `Unknown`.
/// # Safety
/// `out` must be aligned, mapped and writable for `capacity` bytes during the call.
pub unsafe fn entry_requiring_host_minor<F: Filesystem>(
    out: *mut Api,
    capacity: u32,
    id: &'static str,
    version: &'static str,
    capabilities: u64,
    minimum_host_minor: u16,
) -> Status {
    guarded(|| {
        if out.is_null() || !out.is_aligned() || capacity < size_of::<Api>() as u32 {
            return INVALID;
        }
        if id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
            || version.is_empty()
            || version.len() > 64
            || version.contains('\0')
            || minimum_host_minor > ABI_MINOR
        {
            return INVALID;
        }
        let mut header = Header::v1(size_of::<Api>() as u32);
        if capabilities & (CAP_ACTIVATE | CAP_REFRESH | CAP_RESOLVE_TEXT) != 0 {
            header.minimum_host_minor = 2;
        }
        if capabilities & CAP_PREPARED_RENAME != 0 {
            header.minimum_host_minor = 3;
        }
        let sign_in = capabilities & CAP_SIGN_IN != 0;
        if sign_in {
            header.minimum_host_minor = 5;
        }
        header.minimum_host_minor = header.minimum_host_minor.max(minimum_host_minor);
        let local_storage = header.minimum_host_minor >= LOCAL_STORAGE_HOST_MINOR;
        let table = Api {
            header,
            capabilities,
            id: Slice {
                data: id.as_ptr(),
                len: id.len() as u64,
            },
            version: Slice {
                data: version.as_ptr(),
                len: version.len() as u64,
            },
            create: Some(create::<F>),
            call: Some(if sign_in {
                call::<F, true, true>
            } else if local_storage {
                call::<F, true, false>
            } else {
                call::<F, false, false>
            }),
            release_buffer: Some(release::<F>),
            destroy: Some(destroy::<F>),
        };
        // SAFETY: checked alignment/capacity and caller's writable mapping contract.
        unsafe { out.write(table) };
        OK
    })
}
unsafe extern "C" fn create<F: Filesystem>(config: *const Config, out: *mut u64) -> Status {
    guarded(|| {
        if out.is_null() || !out.is_aligned() {
            return INVALID;
        }
        // SAFETY: caller owns a writable aligned u64 for the duration of this entry.
        unsafe { out.write(0) };
        if config.is_null() || !config.is_aligned() {
            return INVALID;
        }
        // SAFETY: the caller maps at least the leading struct_size field.
        if unsafe { config.cast::<u32>().read() } < size_of::<Config>() as u32 {
            return INVALID;
        }
        // SAFETY: the caller maps its declared capacity; all Config bit patterns are valid.
        let config = unsafe { config.read() };
        match runtime::create::<F>(config) {
            Ok(id) => {
                // SAFETY: `out` was checked non-null and aligned and written above; the caller
                // keeps it mapped and writable until this entry returns.
                unsafe { out.write(id) };
                OK
            }
            Err(status) => status,
        }
    })
}
/// `LOCAL_STORAGE`: the descriptor requires a host minor that knows `StorageKind::Local`.
/// `SIGN_IN`: this provider advertised `CAP_SIGN_IN`.
unsafe extern "C" fn call<F: Filesystem, const LOCAL_STORAGE: bool, const SIGN_IN: bool>(
    id: u64,
    input: *const Call,
    out: *mut Buffer,
) -> Status {
    guarded(|| {
        if out.is_null() || !out.is_aligned() {
            return INVALID;
        }
        // SAFETY: caller maps this aligned writable Buffer until return.
        unsafe { out.write(Buffer::default()) };
        if input.is_null() || !input.is_aligned() {
            return INVALID;
        }
        // SAFETY: caller maps the leading struct_size field.
        if unsafe { input.cast::<u32>().read() } < size_of::<Call>() as u32 {
            return INVALID;
        }
        // SAFETY: the Call declaration and any optional callback pointer are caller-valid.
        let input = unsafe { input.read() };
        let instance = match runtime::acquire::<F>(id) {
            Ok(instance) => instance,
            Err(status) => return status,
        };
        if input.operation == api::Operation::SignIn as u32 && !SIGN_IN {
            return UNSUPPORTED;
        }
        if input
            .payload
            .validate(instance.config.request_bytes)
            .is_err()
        {
            return INVALID;
        }
        let length = match usize::try_from(input.payload.len) {
            Ok(length) => length,
            Err(_) => return INVALID,
        };
        let bytes = if length == 0 {
            &[]
        } else {
            // SAFETY: non-null bounded slice metadata and caller's immutable mapped borrow.
            unsafe { std::slice::from_raw_parts(input.payload.data, length) }
        };
        let decode = || {
            api::decode_request(
                input.operation,
                bytes,
                instance.config.request_bytes as usize,
            )
            .map_err(|error| {
                if error == api::WireError::Unsupported {
                    UNSUPPORTED
                } else {
                    INVALID
                }
            })
        };
        // Only the new family decodes before changing its reserved control share.
        // Legacy requests retain their existing quota/decoding precedence.
        let decoded = if (20..=23).contains(&input.operation) {
            match decode() {
                Ok(request) => Some(request),
                Err(status) => return status,
            }
        } else {
            None
        };
        let effectful = input.operation == 21;
        let mut permit = match runtime::Permit::acquire(instance.clone(), input.operation) {
            Ok(permit) => permit,
            Err(status) => return status,
        };
        let request = match decoded {
            Some(request) => request,
            None => match decode() {
                Ok(request) => request,
                Err(status) => return status,
            },
        };
        let context = CallContext {
            cancel: &input.cancel,
            config: instance.config,
        };
        let cleanup = matches!(
            request,
            Request::CloseList { .. }
                | Request::CloseRead { .. }
                | Request::CloseMount { .. }
                | Request::GetRenameState { .. }
                | Request::CloseRename { .. }
        );
        let response = if !cleanup && context.is_cancelled() {
            Reply::stateless(Response::Failed(Failure::new(
                ErrorCode::Cancelled,
                "Filesystem request canceled.",
            )))
            .map_err(|_| INVALID)
        } else {
            match permit.run(request, &context) {
                Ok(response) => Ok(response),
                Err(status) => return status,
            }
        };
        let response = match response {
            Ok(response) => response,
            Err(status) => return status,
        };
        let (mut response, completion) = response.into_parts();
        let mut publication = permit.completion(completion);
        if !cleanup && !effectful && context.is_cancelled() {
            if let Err(status) = publication.finish(false) {
                return status;
            }
            response = Response::Failed(Failure::new(
                ErrorCode::Cancelled,
                "Filesystem request canceled.",
            ));
        }
        let paired = match input.operation {
            20 => matches!(response, Response::RenamePrepared(_) | Response::Failed(_)),
            21 | 22 => matches!(response, Response::RenameState(_) | Response::Failed(_)),
            23 => matches!(response, Response::Unit | Response::Failed(_)),
            _ => true,
        };
        if !paired {
            return INVALID;
        }
        runtime::bound_diagnostics(&mut response);
        if !LOCAL_STORAGE {
            runtime::without_local_storage(&mut response);
        }
        let bytes = match permit.encode(&response) {
            Ok(bytes) => bytes,
            Err(status) => return status,
        };
        drop(response);
        match permit.publish(bytes) {
            Ok(buffer) => {
                if let Err(status) = publication.finish(true) {
                    let _ = runtime::release::<F>(id, buffer.id);
                    return status;
                }
                // SAFETY: `out` was checked non-null and aligned and written at entry; the
                // caller keeps the Buffer mapped and writable until this call returns.
                unsafe { out.write(buffer) };
                OK
            }
            Err(status) => status,
        }
    })
}
unsafe extern "C" fn release<F: Filesystem>(instance: u64, id: u64) -> Status {
    guarded(|| runtime::release::<F>(instance, id).map_or_else(|status| status, |()| OK))
}
unsafe extern "C" fn destroy<F: Filesystem>(instance: u64) -> Status {
    guarded(|| runtime::destroy::<F>(instance).map_or_else(|status| status, |()| OK))
}
