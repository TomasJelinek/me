use crate::{Failure, Response, api::ErrorCode, runtime};
use std::sync::Weak;

pub(crate) type Completion = Box<dyn FnOnce(bool) -> Result<(), Failure> + Send>;

/// A response owns newly created resources until its encoded buffer is published.
/// The completion runs exactly once: `true` commits publication, `false` rolls back.
/// Cleanup must ignore request cancellation and must not call back into this instance.
pub struct Reply {
    pub(crate) response: Response,
    pub(crate) completion: Option<Completion>,
    /// The instance whose handler built an owned reply, to stop if its rollback fails.
    owner: Option<Weak<runtime::Instance>>,
}
impl Reply {
    /// Resource-free responses need no publication transaction.
    pub fn stateless(response: Response) -> Result<Self, Failure> {
        if matches!(
            response,
            Response::Resolved { .. }
                | Response::Opened { .. }
                | Response::Page { .. }
                | Response::RenamePrepared(_)
        ) {
            return Err(Failure::new(
                ErrorCode::Invalid,
                "Resource response requires publication ownership.",
            ));
        }
        Ok(Self {
            response,
            completion: None,
            owner: None,
        })
    }
    /// When publication loses a race with mount closure or refresh, the completion
    /// may return `StaleReference` from `completion(true)` ONLY after fully rolling
    /// back the unpublished resources. The SDK releases the encoded buffer and
    /// reports `UNKNOWN_HANDLE` without poisoning unrelated mounts. Every other
    /// error, and any failure of `completion(false)`, shuts down admission.
    ///
    /// A reply dropped before publication, for example when the handler builds it and
    /// then returns an error instead, rolls back with `completion(false)`. If that fails
    /// or panics, the instance whose handler built the reply stops admission too. A reply
    /// built outside a handler call (on another thread) has no instance to stop: there a
    /// failed rollback is only discarded.
    pub fn owned(
        response: Response,
        completion: impl FnOnce(bool) -> Result<(), Failure> + Send + 'static,
    ) -> Self {
        Self {
            response,
            completion: Some(Box::new(completion)),
            owner: runtime::handling(),
        }
    }
    pub(crate) fn into_parts(mut self) -> (Response, Option<Completion>) {
        (
            std::mem::replace(&mut self.response, Response::Unit),
            self.completion.take(),
        )
    }
}
impl Drop for Reply {
    fn drop(&mut self) {
        if let Some(completion) = self.completion.take() {
            // A handler can unwind after constructing a reply; never double-unwind.
            let rollback = runtime::contain(|| completion(false));
            if !matches!(rollback, Ok(Ok(())))
                && let Some(owner) = &self.owner
            {
                runtime::poison(owner);
            }
        }
    }
}
