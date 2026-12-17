//! Rows that the authorization helper read (**Retry with authorization**).
//!
//! This process may not read their folder, so the pane keeps them as listed:
//! the backend neither watches nor checks the folder, and nothing re-reads it
//! on its own (a watch hint, Show hidden files, a finished operation, a removed
//! drive or a dropped tree), because each re-read with ordinary rights would be
//! denied and its recovery would move the pane to a parent folder. A re-sort
//! keeps the rows.
//!
//! One consent covers the folder and its subfolders for a while: the backend
//! keeps the retry's session for the pane and lists a subfolder, or the folder
//! again, through it when ordinary rights are denied, and says so before the
//! rows (`Event::ListingAuthorized`); entering a subfolder or Refresh then
//! shows rows without a prompt. Refresh asks as a navigation: once the session
//! has ended, the denial offers authorization again as opening the folder did,
//! and only that explicit retry prompts. A denial never moves the pane
//! elsewhere.
use super::*;

/// The pane's status row while it shows such rows.
const AUTHORIZED: &str = "Listed with authorization; not updated automatically. Folders inside \
    it open without asking again while this panel stays here.";
/// What the authorization covers, and until when.
#[cfg(target_os = "linux")]
const AUTHORIZED_DETAILS: &str = "The authorization helper listed this folder with root \
    permission. Your account cannot read it, so Midnight Explorer neither watches it for \
    changes nor lists it again on its own. While this panel stays in the folder you \
    authorized, its subfolders, Refresh and the subfolder marks of its folders use the same \
    authorization without asking again, as a sudo session would, and the viewers and \
    thumbnails read its files through it (the plugins receive the content, never root \
    permission). Copying, Properties, checksums and folder sizes still use your account's \
    rights. The authorization ends when the panel leaves the folder, after 5 minutes without \
    use, or 30 minutes after you gave it; Refresh then lists the folder with your account's \
    rights first and, while access is still denied, offers Retry with authorization.";
#[cfg(not(target_os = "linux"))]
const AUTHORIZED_DETAILS: &str = "The authorization helper listed this folder. Your account \
    cannot read it, so Midnight Explorer neither watches it for changes nor lists it again on \
    its own. While this panel stays in the folder you authorized, its subfolders, Refresh and \
    the subfolder marks of its folders use the same authorization without asking again. \
    Files in it still cannot be opened, viewed or copied. The authorization ends when the \
    panel leaves the folder, after 5 minutes without use, or 30 minutes after you gave it; \
    Refresh then lists the folder with your account's rights first and, while access is \
    still denied, offers Retry with authorization.";

impl Pane {
    /// The pane shows the committed rows of an authorized listing.
    pub(crate) fn shows_authorized_rows(&self) -> bool {
        self.native_capabilities()
            && self.successful_generation.is_some()
            && self.authorized_rows == self.successful_generation
    }
}

impl Presenter {
    /// The status-row note of a pane that shows rows the authorization helper
    /// read (flat rows; a tree reports its own status).
    pub(super) fn authorized_notice(&self, pane: PaneId) -> Option<watch_status::WatchNotice> {
        let p = &self.panes[pane.index()];
        (p.shows_authorized_rows() && p.tree_view().is_none()).then(|| watch_status::WatchNotice {
            text: AUTHORIZED,
            details: AUTHORIZED_DETAILS.to_owned(),
        })
    }

    /// A denied re-read of rows the authorization helper read is reported in
    /// place: it never moves the pane to the parent folder that the backend's
    /// recovery suggests (`apply_navigation_fallback`).
    pub(super) fn keeps_authorized_rows(&self, pane: PaneId, error: &FsError) -> bool {
        let p = &self.panes[pane.index()];
        error.kind == std::io::ErrorKind::PermissionDenied
            && p.shows_authorized_rows()
            && p.pending
                .as_ref()
                .is_some_and(|request| request.keep_rows && request.path == p.path)
    }

    /// The pane's pending listing reads its folder through the pane's
    /// authorization session: its rows commit as an authorized listing.
    pub(super) fn apply_authorized_listing(&mut self, event: Event) -> Option<Event> {
        let Event::ListingAuthorized { pane, navigation } = event else {
            return Some(event);
        };
        let p = &mut self.panes[pane.index()];
        if p.generation == navigation.0
            && let Some(request) = p
                .pending
                .as_mut()
                .filter(|request| request.navigation == navigation)
        {
            request.authorized = true;
        }
        None
    }
}
