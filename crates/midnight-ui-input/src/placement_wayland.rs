//! A child toplevel placed over its parent on native Wayland.
//!
//! xdg-shell lets no client choose where its toplevel appears, and winit gives a Wayland
//! toplevel no parent. Mutter centers a toplevel that has a parent over that parent (KWin
//! is expected to, not measured), so a child of the parent's size covers it exactly while
//! the parent lies within the work area; without one, Mutter cascades it 50 px from the
//! parent. The child gets its parent through xdg-foreign
//! (`zxdg_exporter_v2` and `zxdg_importer_v2`), which needs only the two `wl_surface`s
//! winit lends: from before the child's first frame until the compositor has mapped it,
//! which it shows by giving the child keyboard focus (or after `LINK_LIMIT`). The link is
//! then dropped, so the two windows stack and minimize independently again: the main
//! window can be raised above a viewer. A child that the compositor maximized on its own
//! because it covers most of the screen (Mutter's `auto-maximize`) is restored to that
//! placement then: it should cover its unmaximized parent, not the screen.
//!
//! Requests use winit's connection (guest mode) with a private event queue that only this
//! UI thread dispatches. Round trips: the registry's, once per process, and a parent
//! surface's first export, for its handle. The connection state is never dropped: winit's
//! display may already be closed when thread-local state is destroyed at exit.
use slint::platform::WindowAdapter;
use slint::winit_030::{
    WinitWindowAccessor,
    winit::raw_window_handle::{
        HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
    },
};
use std::{
    cell::{Cell, RefCell},
    future::Future,
    mem::ManuallyDrop,
    pin::pin,
    rc::{Rc, Weak},
    task::Poll,
    time::Duration,
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::{Backend, ObjectId},
    protocol::{
        wl_registry::{self, WlRegistry},
        wl_surface::WlSurface,
    },
};
use wayland_protocols::xdg::foreign::zv2::client::{
    zxdg_exported_v2::{self, ZxdgExportedV2},
    zxdg_exporter_v2::ZxdgExporterV2,
    zxdg_imported_v2::{self, ZxdgImportedV2},
    zxdg_importer_v2::ZxdgImporterV2,
};

/// How often a linked child is checked for focus, and the longest a link lasts.
const LINK_POLL: Duration = Duration::from_millis(25);
const LINK_LIMIT: Duration = Duration::from_secs(3);
/// How long after the child got focus a maximize by the compositor is still watched for:
/// its configure and the keyboard focus can arrive in either order.
const MAXIMIZE_GRACE: Duration = Duration::from_millis(250);
/// Parents whose exports are kept; a viewer's parent is the main window.
const MAX_EXPORTS: usize = 4;

/// A parent toplevel's exported handle, which a child imports.
#[derive(Clone, Debug)]
pub(crate) struct Parent {
    handle: String,
}

/// The parent's handle, exported once per parent surface; `None` off native Wayland or
/// when the compositor offers no xdg-foreign.
pub(crate) fn export(parent: &slint::Window) -> Option<Parent> {
    let (display, surface) = handles(parent)?;
    FOREIGN.with(|foreign| {
        let mut foreign = foreign.borrow_mut();
        let foreign = connect(&mut foreign, display)?;
        foreign.export(surface)
    })
}

/// Make `parent` the parent of the just shown `child` until the compositor placed it.
///
/// Slint creates the child's native window at the end of an event-loop pass after `show`
/// and draws its first frame, which maps it, only after the compositor's first configure,
/// a later pass. Slint wakes this task when the window exists, in between: a timer could
/// miss that moment. Slint drops that waker without waking it when the child closes before
/// its window exists, so a timer ends the wait after `LINK_LIMIT`; before, the task stayed
/// pending for ever, holding the closed adapter's allocation.
pub(crate) fn link(parent: &Parent, child: &slint::Window) {
    let child_window = child;
    let child = Rc::downgrade(&i_slint_core::window::WindowInner::from_pub(child).window_adapter());
    if child_window.has_winit_window() {
        // Built in an earlier pass: `show` draws, and so maps it, in this one; link now,
        // before that frame.
        link_created(&parent.handle, child);
        return;
    }
    let handle = parent.handle.clone();
    let waker = Rc::new(RefCell::new(None::<std::task::Waker>));
    let expired = Rc::new(Cell::new(false));
    let (task_waker, task_expired) = (waker.clone(), expired.clone());
    let created = std::future::poll_fn(move |context| {
        if task_expired.get() {
            return Poll::Ready(None);
        }
        let Some(adapter) = child.upgrade() else {
            return Poll::Ready(None);
        };
        let window = adapter.window();
        if window.has_winit_window() {
            return Poll::Ready(Some(child.clone()));
        }
        // Registers this task to be woken once the window exists; only a weak reference
        // is kept between polls, so a child closed before that is not kept alive.
        match pin!(window.winit_window()).poll(context) {
            Poll::Ready(Ok(_)) => Poll::Ready(Some(child.clone())),
            Poll::Ready(Err(_)) => Poll::Ready(None),
            Poll::Pending => {
                *task_waker.borrow_mut() = Some(context.waker().clone());
                Poll::Pending
            }
        }
    });
    // No event loop (a headless test platform): nothing is placed by a compositor.
    let spawned = slint::spawn_local(async move {
        if let Some(child) = created.await {
            link_created(&handle, child);
        }
    });
    if spawned.is_ok() {
        slint::Timer::single_shot(LINK_LIMIT, move || {
            expired.set(true);
            if let Some(waker) = waker.borrow_mut().take() {
                waker.wake();
            }
        });
    }
}

fn link_created(handle: &str, child: Weak<dyn WindowAdapter>) {
    let Some((display, surface)) = child
        .upgrade()
        .and_then(|adapter| handles(adapter.window()))
    else {
        return;
    };
    let imported = FOREIGN.with(|foreign| {
        let mut foreign = foreign.borrow_mut();
        let foreign = connect(&mut foreign, display)?;
        foreign.link(handle, surface)
    });
    if let Some((connection, imported)) = imported {
        poll_release(connection, imported, child, LINK_LIMIT, None);
    }
}

/// Release the link once the child has had keyboard focus for `MAXIMIZE_GRACE`, is
/// hidden or `remaining` ran out. `grace` is the rest of that grace once it has focus.
fn poll_release(
    connection: Connection,
    imported: ZxdgImportedV2,
    child: Weak<dyn WindowAdapter>,
    remaining: Duration,
    grace: Option<Duration>,
) {
    let release = |imported: ZxdgImportedV2| {
        imported.destroy();
        let _ = connection.flush();
    };
    let Some(adapter) = child
        .upgrade()
        .filter(|adapter| adapter.window().is_visible())
    else {
        release(imported);
        return;
    };
    let window = adapter.window();
    // winit's own state: Slint's copy follows only when it handles the next resize.
    let (focused, maximized) = window
        .with_winit_window(|native| (native.has_focus(), native.is_maximized()))
        .unwrap_or((true, false));
    let grace = grace.or(focused.then_some(MAXIMIZE_GRACE));
    if maximized && grace.is_some() {
        // The compositor maximized it on its own (a link exists only for a parent that is
        // neither maximized nor fullscreen, and the user could not act before the focus):
        // restoring it returns it to the spot it was placed at, over the parent.
        window.with_winit_window(|native| native.set_maximized(false));
        release(imported);
        return;
    }
    if remaining.is_zero() || grace.is_some_and(|grace| grace.is_zero()) {
        release(imported);
        return;
    }
    slint::Timer::single_shot(LINK_POLL, move || {
        poll_release(
            connection,
            imported,
            child,
            remaining.saturating_sub(LINK_POLL),
            grace.map(|grace| grace.saturating_sub(LINK_POLL)),
        );
    });
}

/// winit's `wl_display` and the window's `wl_surface`, for a native Wayland window.
fn handles(window: &slint::Window) -> Option<(usize, usize)> {
    window
        .with_winit_window(|native| {
            let RawWindowHandle::Wayland(surface) = native.window_handle().ok()?.as_raw() else {
                return None;
            };
            let RawDisplayHandle::Wayland(display) = native.display_handle().ok()?.as_raw() else {
                return None;
            };
            Some((
                display.display.as_ptr() as usize,
                surface.surface.as_ptr() as usize,
            ))
        })
        .flatten()
}

thread_local! {
    static FOREIGN: RefCell<Option<ManuallyDrop<Foreign>>> = const { RefCell::new(None) };
}

/// The xdg-foreign globals on winit's connection, or why there are none.
enum Foreign {
    Bound(Bound),
    /// The compositor offers no xdg-foreign v2: never asked again.
    Missing,
}

struct Bound {
    display: usize,
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
}

#[derive(Default)]
struct State {
    exporter: Option<ZxdgExporterV2>,
    importer: Option<ZxdgImporterV2>,
    exports: Vec<Export>,
}

struct Export {
    /// The exported surface's id, kept as this export's key for the rest of the process
    /// (or until `MAX_EXPORTS` newer exports evict it), also after its window is gone. It
    /// is only compared then: winit's surfaces belong to the same wayland-backend, so the
    /// id holds the proxy's liveness flag, and a later surface never equals it, even at
    /// the same address.
    surface: ObjectId,
    exported: ZxdgExportedV2,
    handle: Option<String>,
}

fn connect(foreign: &mut Option<ManuallyDrop<Foreign>>, display: usize) -> Option<&mut Bound> {
    if foreign.is_none() {
        *foreign = Some(ManuallyDrop::new(bind(display)));
    }
    match &mut **foreign.as_mut()? {
        // One winit event loop, and so one display, per process: Slint never replaces its
        // backend, so an equal address is the same live display.
        Foreign::Bound(bound) if bound.display == display => Some(bound),
        _ => None,
    }
}

fn bind(display: usize) -> Foreign {
    // SAFETY: winit's live `wl_display`, which stays connected while its event loop and
    // windows exist; a guest backend never disconnects it, and this state is never
    // dropped, so nothing here touches the display after winit closed it.
    let backend = unsafe { Backend::from_foreign_display(display as *mut _) };
    let connection = Connection::from_backend(backend);
    let mut queue = connection.new_event_queue::<State>();
    connection.display().get_registry(&queue.handle(), ());
    let mut state = State::default();
    if queue.roundtrip(&mut state).is_err() || state.exporter.is_none() || state.importer.is_none()
    {
        return Foreign::Missing;
    }
    Foreign::Bound(Bound {
        display,
        connection,
        queue,
        state,
    })
}

impl Bound {
    fn surface(&self, surface: usize) -> Option<WlSurface> {
        // SAFETY: the window's live surface proxy from winit. The returned proxy is a
        // request argument only while that window exists; its id can outlive the window as
        // an export's key (`Export::surface`), which is compared and never dereferenced.
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface as *mut _) }.ok()?;
        WlSurface::from_id(&self.connection, id).ok()
    }

    fn export(&mut self, surface: usize) -> Option<Parent> {
        let surface = self.surface(surface)?;
        let known = self
            .state
            .exports
            .iter()
            .position(|export| export.surface == surface.id());
        if known.is_none() {
            let exporter = self.state.exporter.as_ref()?;
            let exported = exporter.export_toplevel(&surface, &self.queue.handle(), ());
            if self.state.exports.len() == MAX_EXPORTS {
                self.state.exports.remove(0).exported.destroy();
            }
            self.state.exports.push(Export {
                surface: surface.id(),
                exported,
                handle: None,
            });
        }
        let index = known.unwrap_or(self.state.exports.len() - 1);
        if self.state.exports[index].handle.is_none() {
            // The handle event answers the export request.
            self.queue.roundtrip(&mut self.state).ok()?;
        }
        let handle = self.state.exports.get(index)?.handle.clone()?;
        Some(Parent { handle })
    }

    fn link(&mut self, handle: &str, surface: usize) -> Option<(Connection, ZxdgImportedV2)> {
        let surface = self.surface(surface)?;
        let importer = self.state.importer.as_ref()?;
        let imported = importer.import_toplevel(handle.to_owned(), &self.queue.handle(), ());
        imported.set_parent_of(&surface);
        // Sent before the child's first frame, which maps it. A full socket leaves the
        // requests buffered for winit's next flush; the link is still released later.
        let _ = self.connection.flush();
        // Earlier links' `destroyed` events, if any; nothing waits for them.
        let _ = self.queue.dispatch_pending(&mut self.state);
        Some((self.connection.clone(), imported))
    }
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            if interface == ZxdgExporterV2::interface().name && state.exporter.is_none() {
                state.exporter = Some(registry.bind(name, 1, queue, ()));
            } else if interface == ZxdgImporterV2::interface().name && state.importer.is_none() {
                state.importer = Some(registry.bind(name, 1, queue, ()));
            }
        }
    }
}

impl Dispatch<ZxdgExportedV2, ()> for State {
    fn event(
        state: &mut Self,
        exported: &ZxdgExportedV2,
        event: zxdg_exported_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_exported_v2::Event::Handle { handle } = event
            && let Some(export) = state
                .exports
                .iter_mut()
                .find(|export| export.exported.id() == exported.id())
        {
            export.handle = Some(handle);
        }
    }
}

impl Dispatch<ZxdgImportedV2, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZxdgImportedV2,
        // The parent is gone or the handle was stale: the child is placed as any window.
        _: zxdg_imported_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

wayland_client::delegate_noop!(State: ignore ZxdgExporterV2);
wayland_client::delegate_noop!(State: ignore ZxdgImporterV2);
