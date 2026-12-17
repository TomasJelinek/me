//! The sessions of archives opened from native files that tabs and viewers hold, and the
//! session that a tab let go of, which its next such archive may replace
//! (`Command::ArchiveNavigate::replaces`).
use super::*;
use std::rc::Rc;

#[derive(Default)]
pub(crate) struct State {
    /// The archive sessions (`ArchiveMount::id`) that open viewers hold, each with every
    /// session that encloses it.
    viewers: Option<Rc<dyn Fn() -> Vec<u64>>>,
    /// Per pane: the session of an archive opened from a native file that its tab let go
    /// of last.
    released: [Option<u64>; 2],
    /// The session that the next such archive replaces whoever else showed it: the one
    /// that the user closed to open it (`archive_prompt`).
    closed: Option<u64>,
}

impl State {
    /// `pane`'s tab let go of the archive session `session`.
    pub(super) fn released(&mut self, pane: PaneId, session: u64) {
        self.released[pane.index()] = Some(session);
    }
    /// The next archive opened from a native file replaces `session`, which the user
    /// closed for it.
    pub(super) fn replace_next(&mut self, session: u64) {
        self.closed = Some(session);
    }
}

impl Presenter {
    /// Where the sessions that open viewers hold are read (`ViewerWindows`).
    pub fn set_viewer_archives(&mut self, viewers: Rc<dyn Fn() -> Vec<u64>>) {
        self.archive_sessions.viewers = Some(viewers);
    }

    /// The session that the next archive that `pane` opens from a native file replaces:
    /// the one the user just closed for it (`replace_next`), else the one its tab holds,
    /// or else the one it let go of last, unless the other panel, a tab or a viewer holds
    /// it too. Asking changes nothing: a navigation the queue accepted consumes them
    /// (`replacement_sent`), and a refused one leaves them for the next attempt.
    pub(super) fn replaceable_session(&self, pane: PaneId) -> Option<u64> {
        if let Some(closed) = self.archive_sessions.closed {
            return Some(closed);
        }
        self.panes[pane.index()]
            .archive_native_session()
            .or(self.archive_sessions.released[pane.index()])
            .filter(|session| !self.archive_session_shared(pane, *session))
    }

    /// `pane` sent the navigation that opens a new archive session: the session it let go
    /// of and the one the user closed are answered.
    pub(super) fn replacement_sent(&mut self, pane: PaneId) {
        self.archive_sessions.released[pane.index()] = None;
        self.archive_sessions.closed = None;
    }

    /// The sessions that open viewers hold, one entry per viewer and session.
    pub(super) fn viewer_archive_sessions(&self) -> Vec<u64> {
        self.archive_sessions
            .viewers
            .as_ref()
            .map(|viewers| viewers())
            .unwrap_or_default()
    }

    fn archive_session_shared(&self, pane: PaneId, session: u64) -> bool {
        self.panes[pane.other().index()].holds_archive_session(session)
            || self.parked_tabs_hold(session)
            || self
                .archive_sessions
                .viewers
                .as_ref()
                .is_some_and(|viewers| viewers().contains(&session))
    }
}
