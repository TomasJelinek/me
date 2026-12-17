//! Find launches capture only their retained result, through the installed native provider.
use crate::{NativeCapture, capture::Order};
use midnight_core::{Cancellation, EntryKind, ViewerLaunch};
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
    let source = launch.find.as_ref().ok_or("Missing Find source.")?;
    let entry = source.entry();
    if entry.kind != EntryKind::File {
        return Err("Only regular Find results can be viewed.".into());
    }
    if closed.load(Ordering::Acquire) {
        return Err("Viewer closed".into());
    }
    let cancel = Cancellation::observing(closed.clone());
    source
        .validate(&cancel)
        .map_err(|error| error.to_string())?;
    if closed.load(Ordering::Acquire) {
        return Err("Viewer closed".into());
    }
    let file = capture(&entry.path, closed)?;
    let rejection =
        if !midnight_native_filesystem_host::matches_find_entry(entry, &file.stable_version()) {
            Some("Find result identity or content revision changed before viewing.".to_owned())
        } else if let Err(error) = source.validate(&cancel) {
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
    Ok(Order {
        files: Arc::from([entry.path.clone()]),
        current: 0,
        focused: Ok(file),
        capture: None,
    })
}
