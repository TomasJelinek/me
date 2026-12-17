//! Three bounded coalescing lanes: draft validation and one paint job per pane.
use crate::{Coalesced, Outbox};
use midnight_core::{
    Entry, EntryId, Event, FilenameColorsRequest, FilenameColorsResult, FilenameColorsValidation,
    FilenameStyle,
};
use midnight_platform_common::filename_colors::CompiledFilenameColors;
use std::{collections::HashMap, sync::Arc};
use tokio::{sync::watch, task::JoinSet};
#[cfg(test)]
mod tests;

#[derive(Clone)]
enum Work {
    Clear(u64),
    Validate(FilenameColorsValidation),
    Match(FilenameColorsRequest),
}

impl Work {
    fn id(&self) -> u64 {
        match self {
            Self::Clear(id) => *id,
            Self::Validate(request) => request.id,
            Self::Match(request) => request.id,
        }
    }
}

pub(crate) struct Controller {
    inputs: [watch::Sender<Option<Arc<Work>>>; 3],
}

impl Controller {
    pub(crate) fn new(outbox: Outbox, tasks: &mut JoinSet<()>) -> Self {
        Self {
            inputs: std::array::from_fn(|_| {
                let (input, receiver) = watch::channel(None);
                tasks.spawn(run(outbox.clone(), receiver));
                input
            }),
        }
    }
    pub(crate) fn validate(&self, request: FilenameColorsValidation) {
        self.submit(2, Work::Validate(request));
    }
    pub(crate) fn matches(&self, request: FilenameColorsRequest) {
        self.submit(request.pane.index(), Work::Match(request));
    }
    pub(crate) fn clear(&self, pane: midnight_core::PaneId, id: u64) {
        self.submit(pane.index(), Work::Clear(id));
    }
    fn submit(&self, lane: usize, work: Work) {
        self.inputs[lane].send_if_modified(|previous| {
            if previous.as_ref().is_some_and(|old| old.id() >= work.id()) {
                return false;
            }
            *previous = Some(Arc::new(work));
            true
        });
    }
}

fn compute(work: &Work, cancelled: &dyn Fn() -> bool) -> Option<Event> {
    match work {
        Work::Clear(_) => None,
        Work::Validate(request) => Some(Event::FilenameColorsValidated {
            request: request.clone(),
            result: CompiledFilenameColors::new(&request.rules).map(|_| ()),
        }),
        Work::Match(request) => {
            let result = (|| {
                if let Some(tree) = &request.tree
                    && (request.pane != tree.stamp.pane
                        || request.pane != tree.root.pane
                        || tree.root.navigation != tree.stamp.navigation
                        || !Arc::ptr_eq(&request.source, &tree.root.entries))
                {
                    return Err("Filename color tree does not match its root snapshot".into());
                }
                let compiled = CompiledFilenameColors::new(&request.rules)?;
                let styles = if let Some(tree) = &request.tree {
                    match_entries(tree.rows.iter().map(|row| &row.entry), &compiled, cancelled)?
                } else {
                    match_entries(request.source.iter(), &compiled, cancelled)?
                };
                Ok(Arc::new(FilenameColorsResult {
                    request: request.clone(),
                    styles,
                }))
            })();
            (!cancelled()).then(|| Event::FilenameColorsReady {
                request: request.clone(),
                result,
            })
        }
    }
}

fn match_entries<'a>(
    entries: impl Iterator<Item = &'a Entry>,
    compiled: &CompiledFilenameColors,
    cancelled: &dyn Fn() -> bool,
) -> Result<HashMap<EntryId, FilenameStyle>, String> {
    let mut styles = HashMap::new();
    let mut ids = std::collections::HashSet::new();
    for (index, entry) in entries.enumerate() {
        if index.is_multiple_of(256) && cancelled() {
            return Err("Cancelled".into());
        }
        if !ids.insert(entry.id) {
            return Err("Ambiguous filename color identity".into());
        }
        if let Some(style) = compiled.style(&entry.name, entry.kind) {
            styles.insert(entry.id, style);
        }
    }
    Ok(styles)
}

async fn run(outbox: Outbox, mut input: watch::Receiver<Option<Arc<Work>>>) {
    let mut pending = false;
    loop {
        if !pending && input.changed().await.is_err() {
            return;
        }
        pending = false;
        let Some(work) = input.borrow_and_update().clone() else {
            continue;
        };
        let worker = work.clone();
        let observer = input.clone();
        let result = tokio::task::spawn_blocking(move || {
            compute(&worker, &|| observer.has_changed().unwrap_or(true))
        })
        .await;
        let event = match result {
            Ok(Some(event)) => event,
            Ok(None) => continue,
            Err(error) => match work.as_ref() {
                Work::Clear(_) => continue,
                Work::Validate(request) => Event::FilenameColorsValidated {
                    request: request.clone(),
                    result: Err(error.to_string()),
                },
                Work::Match(request) => Event::FilenameColorsReady {
                    request: request.clone(),
                    result: Err(error.to_string()),
                },
            },
        };
        let latest = |latest: &Option<Arc<Work>>| {
            latest
                .as_ref()
                .is_some_and(|latest| latest.id() == work.id())
        };
        match outbox.send_if_latest(&mut input, latest, event).await {
            Coalesced::Done => {}
            Coalesced::Newer => pending = true,
            Coalesced::Closed => return,
        }
    }
}
