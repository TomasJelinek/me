//! Presentation of virtual devices/shares; none of these rows authorizes file operations.
use super::*;

const NETWORK_QUEUE_BUSY: &str = "The network location is still opening. Try again.";

pub(crate) struct NetworkSignInPrompt {
    pane: PaneId,
    navigation: NavigationId,
    pub(crate) address: NetworkAddress,
    pub(crate) error: String,
}

impl NetworkSignInPrompt {
    pub(crate) fn token(&self) -> String {
        format!("{}:{}", self.pane.index(), self.navigation.0)
    }
}

#[derive(Clone)]
pub(super) struct NetworkPane {
    pub(super) address: NetworkAddress,
    /// The published ancestors of `address`, the outermost first and the parent last
    /// (`NetworkListing::ancestors`); empty until the provider publishes them.
    pub(super) ancestors: Arc<[NetworkAddress]>,
    pub(super) origin: PathBuf,
    pub(super) history: Vec<NetworkAddress>,
    pub(super) history_index: usize,
    requested_history: Option<usize>,
    wanted_cursor: Option<NetworkAddress>,
}
#[derive(Clone)]
pub(super) struct NetworkReturn {
    pub(super) root: PathBuf,
    pub(super) context: NetworkPane,
}
impl NetworkPane {
    pub(super) fn restored(address: NetworkAddress, origin: PathBuf) -> Self {
        Self {
            address: address.clone(),
            ancestors: Arc::from([]),
            origin,
            history: vec![address],
            history_index: 0,
            requested_history: None,
            wanted_cursor: None,
        }
    }
    /// The provider's parent, which Up opens.
    pub(super) fn parent(&self) -> Option<&NetworkAddress> {
        self.ancestors.last()
    }
}

impl Pane {
    /// Sorting/refreshing/copying a pending location must never repeat share activation.
    pub(super) fn pending_network_browse(&self) -> Option<NetworkAction> {
        self.network_pending
            .as_ref()
            .and_then(|action| match action {
                NetworkAction::Activate(_)
                | NetworkAction::Parse(_)
                | NetworkAction::SignIn(..) => None,
                action => Some(action.clone()),
            })
    }

    /// The pending caption is never parsed into a filesystem path or provider identity.
    pub(super) fn pending_network_text(&self) -> Option<&str> {
        self.network_pending.as_ref().map(|action| match action {
            NetworkAction::OpenRoot => NETWORK_NEIGHBORHOOD_LABEL,
            NetworkAction::Parse(text) => text.as_str(),
            NetworkAction::Browse(address)
            | NetworkAction::Activate(address)
            | NetworkAction::SignIn(address, _)
            | NetworkAction::Parent(address)
            | NetworkAction::Refresh(address) => address.display.as_str(),
        })
    }

    pub(super) fn network_hides_rows(&self) -> bool {
        self.network_pending.as_ref().is_some_and(|action| {
            !matches!(action, NetworkAction::Browse(address) | NetworkAction::Refresh(address)
                if self.network.as_ref().is_some_and(|network|
                    network.address.provider == address.provider
                        && network.address.opaque == address.opaque))
        })
    }

    fn finish_failed_network_request(&mut self, retired: &mut Vec<DeferredDrop>) {
        self.loading = false;
        self.network_request = false;
        retired.push(Box::new(self.network_pending.take()));
        // Tab activation uses the common navigation transition, but its
        // pending native placeholder grants no authority.
        retired.push(Box::new(self.pending.take()));
        self.retire_stream(retired);
        if let Some(network) = &mut self.network {
            network.requested_history = None;
            network.wanted_cursor = None;
        }
    }
}

impl Presenter {
    pub(crate) fn network_sign_in_prompt(&self) -> Option<&NetworkSignInPrompt> {
        self.network_sign_in
            .as_ref()
            .filter(|prompt| self.panes[prompt.pane.index()].generation == prompt.navigation.0)
    }

    pub(super) fn retire_network_sign_in(&mut self, pane: PaneId) {
        if self
            .network_sign_in
            .as_ref()
            .is_some_and(|prompt| prompt.pane == pane)
        {
            self.retired.push(Box::new(self.network_sign_in.take()));
        }
    }

    pub(crate) fn cancel_network_sign_in(&mut self, token: &str) {
        if let Some(prompt) = self
            .network_sign_in_prompt()
            .filter(|prompt| prompt.token() == token)
        {
            self.retire_network_sign_in(prompt.pane);
        }
    }

    pub(crate) fn submit_network_sign_in(
        &mut self,
        token: &str,
        username: String,
        domain: String,
        password: String,
        send: &dyn Fn(Command) -> bool,
    ) {
        // Wrap the password even when the dialog was superseded.
        let credentials = NetworkCredentials::new(username, domain, password);
        let Some(prompt) = self
            .network_sign_in_prompt()
            .filter(|prompt| prompt.token() == token)
        else {
            return;
        };
        match credentials {
            Ok(credentials) => {
                let pane = prompt.pane;
                let action = NetworkAction::SignIn(prompt.address.clone(), Arc::new(credentials));
                if !self.network_navigate(pane, action, send)
                    && let Some(prompt) = &mut self.network_sign_in
                {
                    prompt.error = NETWORK_QUEUE_BUSY.into();
                }
            }
            Err(error) => {
                if let Some(prompt) = &mut self.network_sign_in {
                    prompt.error = error.into();
                }
            }
        }
    }

    pub(crate) fn network_navigate(
        &mut self,
        pane: PaneId,
        action: NetworkAction,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let p = &mut self.panes[pane.index()];
        let same = p.network.as_ref().is_some_and(|network| matches!(&action,
            NetworkAction::Browse(address) | NetworkAction::Refresh(address)
                if address.provider == network.address.provider && address.opaque == network.address.opaque));
        let activated = match &action {
            NetworkAction::Activate(address) | NetworkAction::SignIn(address, _) => {
                Some(address.clone())
            }
            _ => None,
        };
        let signing_in = matches!(&action, NetworkAction::SignIn(..));
        // Only the submitted command owns credentials. The pending view needs
        // the same target and cursor behavior as ordinary activation.
        let pending = match &action {
            NetworkAction::SignIn(address, _) => NetworkAction::Activate(address.clone()),
            action => action.clone(),
        };
        let Some(navigation) = p.generation.checked_add(1).map(NavigationId) else {
            return false;
        };
        if !send(Command::NetworkNavigate {
            pane,
            navigation,
            action,
            sort: p.sort,
        }) {
            if !signing_in {
                p.set_error(NETWORK_QUEUE_BUSY, &mut self.retired);
            }
            return false;
        }
        if self.feed(pane).is_some() {
            self.feed_close(pane);
        }
        self.retire_network_sign_in(pane);
        self.clear_tree(pane, Some(navigation));
        let p = &mut self.panes[pane.index()];
        p.generation = navigation.0;
        p.network_request = true;
        self.retired
            .push(Box::new(p.network_pending.replace(pending)));
        p.archive_request = false;
        p.loading = true;
        p.set_error("", &mut self.retired);
        self.retired.push(Box::new(p.pending.take()));
        self.retired.push(Box::new(mem::take(&mut p.streaming)));
        self.retired
            .push(Box::new(mem::take(&mut p.streaming_index)));
        if let Some(network) = &mut p.network {
            network.requested_history = None;
            // A native share return restores the activated row, even if opening
            // it did not first move the keyboard cursor.
            network.wanted_cursor = activated;
        }
        if let Some(scan) = p.size_scan.take() {
            send(Command::CancelFolderSizes { pane, scan });
        }
        self.search_navigation_accepted(pane, !same, send);
        drag_drop::invalidate(&self.drag_drop.targets);
        true
    }

    pub(super) fn network_open(
        &mut self,
        pane: PaneId,
        row: usize,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let p = &self.panes[pane.index()];
        if row == 0 && p.has_parent() {
            return self.network_up(pane, send);
        }
        let Some(address) = row
            .checked_sub(p.parent_offset())
            .and_then(|row| p.display_entry(row))
            .and_then(|entry| entry.network_node.as_ref())
            .map(|node| node.address.clone())
        else {
            return false;
        };
        self.network_navigate(pane, NetworkAction::Activate(address), send)
    }
    pub(super) fn network_up(&mut self, pane: PaneId, send: &dyn Fn(Command) -> bool) -> bool {
        if self.panes[pane.index()].network_hides_rows() {
            let p = &self.panes[pane.index()];
            if let Some(network) = &p.network {
                return self.network_navigate(
                    pane,
                    NetworkAction::Browse(network.address.clone()),
                    send,
                );
            }
            return self.navigate(pane, p.path.clone(), None, send);
        }
        let Some(network) = &self.panes[pane.index()].network else {
            return false;
        };
        if let Some(parent) = network.parent() {
            let action = NetworkAction::Browse(parent.clone());
            let child = Some(network.address.clone());
            self.network_visit(pane, action, child, send)
        } else {
            self.navigate(pane, network.origin.clone(), None, send)
        }
    }
    /// Request a location for Up or a path bar part. When it is an ancestor of the shown
    /// one, `child` is the next location toward that, and the cursor rests on it once
    /// the ancestor is listed.
    pub(super) fn network_visit(
        &mut self,
        pane: PaneId,
        action: NetworkAction,
        child: Option<NetworkAddress>,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        if !self.network_navigate(pane, action, send) {
            return false;
        }
        if child.is_some()
            && let Some(network) = &mut self.panes[pane.index()].network
        {
            network.wanted_cursor = child;
        }
        true
    }
    pub(super) fn network_history(
        &mut self,
        pane: PaneId,
        delta: isize,
        send: &dyn Fn(Command) -> bool,
    ) -> bool {
        let Some(network) = &self.panes[pane.index()].network else {
            return false;
        };
        let Some(index) = network
            .history_index
            .checked_add_signed(delta)
            .filter(|i| *i < network.history.len())
        else {
            return false;
        };
        let action = NetworkAction::Browse(network.history[index].clone());
        if !self.network_navigate(pane, action, send) {
            return false;
        }
        self.panes[pane.index()]
            .network
            .as_mut()
            .expect("existing network pane")
            .requested_history = Some(index);
        true
    }
    pub(super) fn apply_network_event(&mut self, event: Event) -> Option<Event> {
        match event {
            Event::NetworkAvailability(available) => {
                if self.network_available != available {
                    self.network_available = available;
                    self.sync_navigation_choices();
                }
            }
            Event::NetworkUpdated {
                pane,
                navigation,
                update,
            } => {
                let p = &mut self.panes[pane.index()];
                if p.generation != navigation.0 || !p.network_request {
                    self.retired.push(Box::new(update));
                    return None;
                }
                match *update {
                    NetworkUpdate::Failed(error) => {
                        p.finish_failed_network_request(&mut self.retired);
                        p.set_error(error.to_string(), &mut self.retired);
                    }
                    NetworkUpdate::SignInRequired { address, rejected } => {
                        // Only an explicit activation or a manually entered
                        // address is allowed to open the credential dialog.
                        let requested = match p.network_pending.as_ref() {
                            Some(NetworkAction::Activate(target)) => {
                                target.provider == address.provider
                                    && target.opaque == address.opaque
                            }
                            Some(NetworkAction::Parse(_)) => true,
                            _ => false,
                        };
                        p.finish_failed_network_request(&mut self.retired);
                        if requested && self.network_sign_in.is_none() {
                            self.network_sign_in = Some(NetworkSignInPrompt {
                                pane,
                                navigation,
                                address,
                                error: if rejected {
                                    "Sign-in failed. Check your credentials and try again.".into()
                                } else {
                                    String::new()
                                },
                            });
                        } else {
                            self.retired.push(Box::new(address));
                            p.set_error(
                                if requested {
                                    "Sign-in required. Open the device again to sign in."
                                } else {
                                    "Invalid network sign-in response."
                                },
                                &mut self.retired,
                            );
                        }
                    }
                    NetworkUpdate::Native(_) => {
                        self.retired.push(Box::new(update));
                    }
                    NetworkUpdate::Listing {
                        listing,
                        done,
                        error,
                    } => {
                        let focused = p
                            .cursor
                            .and_then(|id| p.entry_by_id(id))
                            .and_then(|entry| entry.network_node.as_ref())
                            .map(|node| node.address.clone());
                        self.retired.push(Box::new(p.network_pending.take()));
                        let same = p.network.as_ref().is_some_and(|network| {
                            network.address.opaque == listing.address.opaque
                                && network.address.provider == listing.address.provider
                        });
                        if let Some(network) = &mut p.network {
                            if let Some(index) = network.requested_history.take() {
                                network.history_index = index;
                            } else if !same {
                                self.retired.push(Box::new(
                                    network.history.split_off(network.history_index + 1),
                                ));
                                network.history.push(listing.address.clone());
                                if network.history.len() > 128 {
                                    self.retired.push(Box::new(network.history.remove(0)));
                                }
                                network.history_index = network.history.len() - 1;
                            }
                            network.address = listing.address;
                            self.retired.push(Box::new(mem::replace(
                                &mut network.ancestors,
                                listing.ancestors,
                            )));
                        } else {
                            let mut network = p
                                .network_return
                                .as_ref()
                                .filter(|previous| {
                                    previous.context.address.provider == listing.address.provider
                                        && previous.context.address.opaque == listing.address.opaque
                                })
                                .map(|previous| previous.context.clone())
                                .unwrap_or_else(|| {
                                    NetworkPane::restored(listing.address.clone(), p.path.clone())
                                });
                            network.address = listing.address;
                            self.retired.push(Box::new(mem::replace(
                                &mut network.ancestors,
                                listing.ancestors,
                            )));
                            network.requested_history = None;
                            p.network = Some(network);
                        }
                        self.retired.push(Box::new(p.network_return.take()));
                        let left = p.archive.take();
                        if let Some(session) =
                            left.as_ref().and_then(|a| a.native_session(&p.history))
                        {
                            self.archive_sessions.released(pane, session);
                        }
                        self.retired.push(Box::new(left));
                        super::history::release_sessions(&mut p.history, &mut self.retired);
                        self.retired.push(Box::new(p.pending.take()));
                        self.retired
                            .push(Box::new(mem::replace(&mut p.entries, listing.entries)));
                        self.retired
                            .push(Box::new(mem::replace(&mut p.index, listing.index)));
                        self.retired.push(Box::new(mem::take(&mut p.selected)));
                        self.retired.push(Box::new(mem::take(&mut p.streaming)));
                        self.retired.push(Box::new(mem::take(&mut p.metadata)));
                        p.folder_column_samples = SizeColumnSamples::default();
                        self.retired.push(Box::new(mem::take(&mut p.folder_sizes)));
                        p.selection_preview.clear();
                        p.selection_rebase_pending = false;
                        p.successful_generation = Some(navigation);
                        p.committed_sort = p.sort;
                        let wanted = p
                            .network
                            .as_ref()
                            .and_then(|network| network.wanted_cursor.clone())
                            .or_else(|| focused.filter(|_| same));
                        p.cursor = wanted.and_then(|focused| {
                            p.entries
                                .iter()
                                .find(|entry| {
                                    entry
                                        .network_node
                                        .as_ref()
                                        .is_some_and(|node| node.address.opaque == focused.opaque)
                                })
                                .map(|entry| entry.id)
                        });
                        if done {
                            p.network
                                .as_mut()
                                .expect("published network pane")
                                .wanted_cursor = None;
                        }
                        p.parent_cursor = p.cursor.is_none();
                        p.loading = !done;
                        p.network_request = !done;
                        p.set_error(
                            error.map_or_else(String::new, |error| error.to_string()),
                            &mut self.retired,
                        );
                    }
                }
            }
            other => return Some(other),
        }
        None
    }
}
