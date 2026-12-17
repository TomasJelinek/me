//! The About dialog's license notices on one backend worker. Opening the Licenses
//! tab lists `licenses.zip` (its central directory and manifest); opening a library
//! extracts that library's entries. A newer request replaces a queued one,
//! `THIRD-PARTY.json` is parsed once, and nothing is ever read on the UI thread.
use crate::{Outbox, task_lifetime::TaskLifetime};
use midnight_core::{
    Event, LicenseArchiveListing, LicenseArchiveState, LicenseNotice, LicenseNoticeRequest,
};
use midnight_platform_common::license_notices::{self, AuthorIndex, NoticeSources};
use std::sync::{Arc, Mutex};
use tokio::{sync::Notify, task::JoinSet};

pub(crate) struct Controller {
    shared: Arc<Shared>,
}
struct Shared {
    state: Mutex<State>,
    work: Notify,
    stopping: Notify,
}
#[derive(Default)]
struct State {
    /// The Licenses tab opened and awaits the archive's listing.
    list: bool,
    pending: Option<LicenseNoticeRequest>,
    stopping: bool,
}

impl Controller {
    pub(crate) fn new(
        scope: TaskLifetime,
        sources: NoticeSources,
        outbox: Outbox,
        tasks: &mut JoinSet<()>,
    ) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            work: Notify::new(),
            stopping: Notify::new(),
        });
        let worker = shared.clone();
        tasks.spawn(scope.future(run(scope.clone(), Arc::new(sources), outbox, worker)));
        Self { shared }
    }

    /// Queue one request; an older request that has not started is dropped.
    pub(crate) fn request(&self, request: LicenseNoticeRequest) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.stopping {
            return;
        }
        state.pending = Some(request);
        drop(state);
        self.shared.work.notify_one();
    }

    /// Queue one listing of the archive; several queued requests are answered once.
    pub(crate) fn list(&self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.stopping {
            return;
        }
        state.list = true;
        drop(state);
        self.shared.work.notify_one();
    }

    pub(crate) fn shutdown(&self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.stopping = true;
        state.pending = None;
        drop(state);
        self.shared.stopping.notify_one();
        self.shared.work.notify_one();
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        self.shutdown();
    }
}

async fn run(
    scope: TaskLifetime,
    sources: Arc<NoticeSources>,
    outbox: Outbox,
    shared: Arc<Shared>,
) {
    let mut index: Option<Arc<AuthorIndex>> = None;
    loop {
        shared.work.notified().await;
        let (list, request) = {
            let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.stopping {
                return;
            }
            (std::mem::take(&mut state.list), state.pending.take())
        };
        if list {
            let listed = sources.clone();
            let listing =
                tokio::task::spawn_blocking(scope.blocking(move || license_notices::list(&listed)))
                    .await
                    // A failed listing still answers, so the tab does not wait forever.
                    .unwrap_or(LicenseArchiveListing {
                        state: LicenseArchiveState::Damaged,
                        components: 0,
                    });
            if !send(&outbox, &shared, Event::LicenseArchiveListed(listing)).await {
                return;
            }
        }
        let Some(request) = request else { continue };
        let id = request.id;
        let (sources, cached) = (sources.clone(), index.clone());
        let read = tokio::task::spawn_blocking(scope.blocking(move || {
            let index =
                cached.unwrap_or_else(|| Arc::new(AuthorIndex::load(sources.inventory.as_deref())));
            let notice = license_notices::read_notice(&sources, &index, &request);
            (index, notice)
        }))
        .await;
        // A failed read still answers, so the dialog does not wait forever.
        let notice = match read {
            Ok((loaded, notice)) => {
                index = Some(loaded);
                notice
            }
            Err(_) => LicenseNotice {
                id,
                ..LicenseNotice::default()
            },
        };
        if !send(
            &outbox,
            &shared,
            Event::LicenseNoticeReady(Box::new(notice)),
        )
        .await
        {
            return;
        }
    }
}

/// Send one answer unless the worker stops first; `false` once it is stopping.
async fn send(outbox: &Outbox, shared: &Shared, event: Event) -> bool {
    let permit = tokio::select! {
        permit = outbox.sender.reserve() => match permit { Ok(permit) => permit, Err(_) => return false },
        _ = shared.stopping.notified() => return false,
    };
    {
        let state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.stopping {
            return false;
        }
        permit.send(event);
    }
    (outbox.wakeup)();
    true
}

#[cfg(test)]
#[path = "license_notices_tests.rs"]
mod tests;
