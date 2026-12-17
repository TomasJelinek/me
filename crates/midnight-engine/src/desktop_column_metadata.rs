//! Read optional metadata for the visible native file rows, off the input thread.
use super::*;
use crate::Snapshots;

/// Reject malformed or oversized paths while keeping the response in row order.
const MAX_PATH_BYTES: usize = 128 * 1024;

pub(super) struct Lookup {
    pub(super) request: DesktopRequestId,
    pub(super) pane: PaneId,
    pub(super) navigation: NavigationId,
    pub(super) creation_time: bool,
    pub(super) targets: Vec<DetailedColumnTarget>,
    pub(super) snapshots: Snapshots,
    pub(super) cancel: Cancellation,
}

pub(super) struct Reader {
    lookups: mpsc::Sender<Lookup>,
    latest: Option<Cancellation>,
}

impl Reader {
    pub(super) fn start(
        scope: &TaskLifetime,
        services: Arc<dyn DesktopServices>,
        locale: Option<Arc<dyn LocaleService>>,
        outbox: Outbox,
        tasks: &mut JoinSet<()>,
    ) -> Self {
        // Each panel has one request running and at most one queued. A replaced
        // request still receives a terminal event and stops between native calls.
        let (lookups, pending) = mpsc::channel(1);
        tasks.spawn(scope.future(run(scope.clone(), services, locale, outbox, pending)));
        Self {
            lookups,
            latest: None,
        }
    }

    pub(super) fn submit(&mut self, lookup: Lookup) -> bool {
        let token = lookup.cancel.clone();
        if self.lookups.try_send(lookup).is_err() {
            return false;
        }
        self.cancel();
        self.latest = Some(token);
        true
    }

    pub(super) fn cancel(&mut self) {
        if let Some(token) = self.latest.take() {
            token.cancel();
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.cancel();
    }
}

async fn run(
    scope: TaskLifetime,
    services: Arc<dyn DesktopServices>,
    locale: Option<Arc<dyn LocaleService>>,
    outbox: Outbox,
    mut pending: mpsc::Receiver<Lookup>,
) {
    while let Some(lookup) = pending.recv().await {
        let request = lookup.request;
        let pane = lookup.pane;
        let navigation = lookup.navigation;
        let snapshots = lookup.snapshots.clone();
        let cancel = lookup.cancel.clone();
        let services = services.clone();
        let locale = locale.clone();
        let mut values = tokio::task::spawn_blocking(
            scope.blocking(move || read(&lookup, services.as_ref(), locale.as_deref())),
        )
        .await
        .unwrap_or_default();
        if cancel.is_cancelled()
            || with_native_snapshot(&snapshots, pane, navigation, true, |_| ()).is_none()
        {
            values.clear();
        }
        if !outbox
            .send(Event::DetailedColumnMetadataRead {
                request,
                pane,
                navigation,
                values,
            })
            .await
        {
            break;
        }
    }
}

fn read(
    lookup: &Lookup,
    services: &dyn DesktopServices,
    locale: Option<&dyn LocaleService>,
) -> Vec<DetailedColumnMetadata> {
    let mut values = Vec::with_capacity(lookup.targets.len());
    for target in &lookup.targets {
        if lookup.cancel.is_cancelled() {
            return Vec::new();
        }
        let current = with_native_snapshot(
            &lookup.snapshots,
            lookup.pane,
            lookup.navigation,
            true,
            |root| valid_target(root, &target.path),
        );
        let Some(valid) = current else {
            return Vec::new();
        };
        let mut value = DetailedColumnMetadata::default();
        if valid {
            if lookup.creation_time {
                value.created = services.creation_time(&target.path).ok().flatten();
                value.localized_created =
                    value.created.and_then(|time| locale?.format_datetime(time));
            }
            if target.link_target && !lookup.cancel.is_cancelled() {
                value.link_target = services.read_link_target(&target.path).ok().flatten();
            }
        }
        values.push(value);
    }
    values
}

fn valid_target(root: &Path, path: &Path) -> bool {
    let raw = path.as_os_str().as_encoded_bytes();
    raw.len() <= MAX_PATH_BYTES
        && path.is_absolute()
        && !raw.contains(&0)
        && path
            .file_name()
            .is_some_and(|name| raw.ends_with(name.as_encoded_bytes()))
        && link_targets::below_root(root, path)
}
