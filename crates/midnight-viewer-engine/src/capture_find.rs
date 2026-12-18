//! The Find window supplies an order of IDs. Only the retained Find capability
//! can provide the raw path and validate the native file behind each ID.
use crate::{
    NativeCapture,
    capture::{CaptureEntry, Captured, ORDER_BUDGET, Order, window},
};
use midnight_core::{
    Cancellation, CapturedFindFile, EntryKind, FindResult, FindResultId, ViewerLaunch,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(crate) fn prepare(
    launch: &ViewerLaunch,
    closed: &Arc<AtomicBool>,
    capture: NativeCapture,
) -> Result<Order, String> {
    if launch.archive.is_some() || launch.tree.is_some() || launch.generated.is_some() {
        return Err("Conflicting viewer source identities.".into());
    }
    let find = launch.find.as_ref().ok_or("Missing Find source.")?;
    let source = find.source.clone();
    if source.entry().kind != EntryKind::File {
        return Err("Only regular Find results can be viewed.".into());
    }

    // The focused row already has authority. Resolve only the other rows, skipping
    // folders and archive members. No file is opened while building the order.
    let focus = source.request().result;
    let mut rows = Vec::new();
    for &id in find.navigation.iter() {
        if closed.load(Ordering::Acquire) {
            return Err("Viewer closed".into());
        }
        if id == focus {
            rows.push(None);
        } else if let Some(result) = sibling(&*source, id) {
            rows.push(Some(result));
        }
    }
    if rows.is_empty() {
        rows.push(None);
    }
    let index = rows
        .iter()
        .position(Option::is_none)
        .ok_or("Missing focused Find result.")?;
    let path = |index: usize| {
        &rows[index]
            .as_ref()
            .map_or_else(|| source.entry(), |result| &result.entry)
            .path
    };
    let range = window(rows.len(), index, ORDER_BUDGET, |row| {
        path(row)
            .as_os_str()
            .len()
            .saturating_add(crate::capture::NATIVE_ENTRY + std::mem::size_of::<FindResultId>())
    });
    let current = index - range.start;
    let files: Arc<[_]> = range.clone().map(|row| path(row).clone()).collect();
    let ids: Vec<_> = rows[range]
        .iter()
        .map(|row| row.as_ref().map_or(focus, |r| r.id))
        .collect();
    let entry: CaptureEntry = Arc::new(move |index, closed| {
        let id = *ids
            .get(index)
            .ok_or("Find result is outside the captured order.")?;
        capture_result(&*source, id, closed, &capture)
    });
    let focused = entry(current, closed)?;
    Ok(Order {
        current,
        capture: (files.len() > 1).then_some(entry),
        files,
        focused: Ok(focused),
    })
}

fn sibling(source: &dyn CapturedFindFile, id: FindResultId) -> Option<Arc<FindResult>> {
    source.sibling(id).filter(|result| {
        result.id == id && result.archive.is_none() && result.entry.kind == EntryKind::File
    })
}

fn capture_result(
    source: &dyn CapturedFindFile,
    id: FindResultId,
    closed: &Arc<AtomicBool>,
    capture: &NativeCapture,
) -> Captured {
    if closed.load(Ordering::Acquire) {
        return Err("Viewer closed".into());
    }
    let cancel = Cancellation::observing(closed.clone());
    let focused = id == source.request().result;
    let validate = || {
        if focused {
            source.validate(&cancel)
        } else {
            source.validate_sibling(id, &cancel)
        }
    };
    validate().map_err(|error| error.to_string())?;
    let result;
    let entry = if focused {
        source.entry()
    } else {
        result = sibling(source, id).ok_or("The Find result is no longer available.")?;
        &result.entry
    };
    if closed.load(Ordering::Acquire) {
        return Err("Viewer closed".into());
    }
    let file = capture(&entry.path, closed)?;
    let rejection =
        if !midnight_native_filesystem_host::matches_find_entry(entry, &file.stable_version()) {
            Some("Find result identity or content revision changed before viewing.".to_owned())
        } else if let Err(error) = validate() {
            Some(error.to_string())
        } else if closed.load(Ordering::Acquire) {
            Some("Viewer closed".to_owned())
        } else {
            None
        };
    if let Some(reason) = rejection {
        // The provider handed us a lease even if the Find result changed
        // during capture. Explicit release also reports incomplete teardown.
        return Err(match file.release_on_worker() {
            Ok(()) => reason,
            Err(error) => format!("{reason} Captured content release failed ({error})."),
        });
    }
    Ok(file)
}
