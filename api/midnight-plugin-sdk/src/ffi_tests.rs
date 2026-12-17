use super::*;
use crate::{Context, Request, Viewer, host::tests::fixture};
use std::sync::atomic::Ordering;

struct TestViewer;

impl Viewer for TestViewer {
    const ID: &'static str = "test.viewer";
    const VERSION: &'static str = "0.1.0";
    fn create(_: &[u8]) -> Result<Self, abi::Status> {
        Ok(Self)
    }
    fn handle(&self, request: Request, context: Context) {
        assert_eq!(request.kind(), abi::REQUEST_VIEWPORT);
        let viewport: midnight_plugin_api::messages::Viewport = request.decode().unwrap();
        assert_eq!(viewport.source_anchor, 1u64 << 35);
        context.complete().unwrap();
    }
}

fn empty() -> abi::ByteSlice {
    abi::ByteSlice {
        data: std::ptr::null(),
        len: 0,
        reserved: 0,
    }
}

#[test]
fn entry_rejects_short_tables_without_writing_and_exports_valid_descriptor() {
    let mut untouched = [0xa5u64; 16];
    assert_eq!(
        unsafe { entry::<TestViewer>(untouched.as_mut_ptr().cast(), 16) },
        abi::INVALID
    );
    assert_eq!(untouched, [0xa5u64; 16]);
    let mut table = std::mem::MaybeUninit::<abi::PluginApi>::uninit();
    assert_eq!(
        unsafe { entry::<TestViewer>(table.as_mut_ptr(), size_of::<abi::PluginApi>() as u32) },
        abi::OK
    );
    let table = unsafe { table.assume_init() };
    assert!(
        table
            .validate(size_of::<abi::PluginApi>() as u32, abi::KIND_VIEWER)
            .is_ok()
    );
}

#[test]
fn ffi_lifecycle_preserves_callbacks_buffers_and_requires_quiescent_shutdown() {
    let (host, state, _) = fixture();
    state.accept_work.store(true, Ordering::Relaxed);
    let mut instance = 0;
    assert_eq!(
        unsafe { create::<TestViewer>(&host.api(), empty(), &mut instance) },
        abi::OK
    );
    assert_ne!(instance, 0);
    let payload = midnight_plugin_api::codec::encode(&midnight_plugin_api::messages::Viewport {
        source_anchor: 1u64 << 35,
        backwards: false,
        max_bytes: 256,
        max_lines: 32,
    })
    .unwrap();
    let request = abi::Request {
        id: 17,
        session: 1,
        generation: 3,
        kind: abi::REQUEST_VIEWPORT,
        flags: 0,
        payload: abi::ByteSlice {
            data: payload.as_ptr(),
            len: payload.len() as u32,
            reserved: 0,
        },
        content: abi::Buffer {
            bytes: empty(),
            id: 0,
        },
    };
    assert_eq!(unsafe { submit(instance, &request) }, abi::OK);
    assert_eq!(destroy(instance), abi::NOT_QUIESCENT);
    assert!(state.run_one());
    assert_eq!(begin_shutdown(instance), abi::OK);
    assert_eq!(destroy(instance), abi::NOT_QUIESCENT);
    let mut event = std::mem::MaybeUninit::<abi::Event>::uninit();
    let mut count = 999;
    assert_eq!(
        unsafe { drain(instance, 1, event.as_mut_ptr(), &mut count) },
        abi::OK
    );
    assert_eq!(count, 1);
    let event = unsafe { event.assume_init() };
    assert_eq!(event.kind, abi::EVENT_COMPLETED);
    assert_eq!(release_buffer(instance, event.payload.id), abi::OK);
    assert_eq!(
        release_buffer(instance, event.payload.id),
        abi::UNKNOWN_HANDLE
    );
    assert_eq!(destroy(instance), abi::OK);
    assert_eq!(begin_shutdown(instance), abi::UNKNOWN_HANDLE);
    assert_eq!(destroy(instance), abi::UNKNOWN_HANDLE);
}

#[test]
fn invalid_host_and_request_metadata_fail_before_plugin_work() {
    let (host, state, _) = fixture();
    let mut api = host.api();
    api.header.abi_major = 999;
    let mut instance = 44;
    assert_eq!(
        unsafe { create::<TestViewer>(&api, empty(), &mut instance) },
        abi::INCOMPATIBLE
    );
    assert_eq!(instance, 0);
    assert_eq!(
        unsafe { create::<TestViewer>(&host.api(), empty(), &mut instance) },
        abi::OK
    );
    assert_eq!(unsafe { submit(instance, std::ptr::null()) }, abi::INVALID);
    let request = abi::Request {
        id: 1,
        session: 1,
        generation: 1,
        kind: abi::REQUEST_CLOSE,
        flags: 0,
        payload: empty(),
        content: abi::Buffer {
            bytes: empty(),
            id: 88,
        },
    };
    assert_eq!(unsafe { submit(instance, &request) }, abi::INVALID);
    assert!(!state.run_one());
    assert_eq!(begin_shutdown(instance), abi::OK);
    assert_eq!(destroy(instance), abi::OK);
}

static SHUTDOWNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Keeps its request's context until the host shuts the instance down.
struct HoldingViewer(std::sync::Mutex<Option<Context>>);

impl Viewer for HoldingViewer {
    const ID: &'static str = "test.holding";
    const VERSION: &'static str = "0.1.0";
    fn create(_: &[u8]) -> Result<Self, abi::Status> {
        Ok(Self(std::sync::Mutex::new(None)))
    }
    fn handle(&self, _: Request, context: Context) {
        *self.0.lock().unwrap() = Some(context);
    }
    fn shutdown(&self) {
        SHUTDOWNS.fetch_add(1, Ordering::Relaxed);
        self.0.lock().unwrap().take();
    }
}

#[test]
fn begin_shutdown_lets_the_viewer_drop_retained_contexts_once() {
    let (host, state, _) = fixture();
    state.accept_work.store(true, Ordering::Relaxed);
    let mut instance = 0;
    assert_eq!(
        unsafe { create::<HoldingViewer>(&host.api(), empty(), &mut instance) },
        abi::OK
    );
    let request = abi::Request {
        id: 21,
        session: 1,
        generation: 1,
        kind: abi::REQUEST_CLOSE,
        flags: 0,
        payload: empty(),
        content: abi::Buffer {
            bytes: empty(),
            id: 0,
        },
    };
    assert_eq!(unsafe { submit(instance, &request) }, abi::OK);
    assert!(state.run_one());
    assert_eq!(begin_shutdown(instance), abi::OK);
    assert_eq!(SHUTDOWNS.load(Ordering::Relaxed), 1);
    let mut event = std::mem::MaybeUninit::<abi::Event>::uninit();
    let mut count = 0;
    assert_eq!(
        unsafe { drain(instance, 1, event.as_mut_ptr(), &mut count) },
        abi::OK
    );
    assert_eq!(count, 1);
    let event = unsafe { event.assume_init() };
    assert_eq!(event.kind, abi::EVENT_CANCELLED);
    assert_eq!(release_buffer(instance, event.payload.id), abi::OK);
    assert_eq!(begin_shutdown(instance), abi::OK);
    assert_eq!(SHUTDOWNS.load(Ordering::Relaxed), 1, "the hook runs once");
    // Without the hook the retained context would keep the instance from quiescing.
    assert_eq!(destroy(instance), abi::OK);
}

struct PreparationViewer;

impl Viewer for PreparationViewer {
    const ID: &'static str = "test.preparation";
    const VERSION: &'static str = "0.1.0";

    fn create(_: &[u8]) -> Result<Self, abi::Status> {
        Ok(Self)
    }

    fn handle(&self, request: Request, context: Context) {
        assert_eq!(request.kind(), 7);
        context
            .send(
                crate::Output {
                    kind: 8,
                    payload: vec![0xa3, 0x00, 0x09, 0x01, 0x17, 0x02, 0xf5].into_boxed_slice(),
                    content: None,
                },
                Box::new(|context| context.complete().unwrap()),
            )
            .unwrap();
    }
}

#[test]
fn source_preparation_request_delivers_a_result_before_completed_through_abi_1_0() {
    let (host, state, _) = fixture();
    state.accept_work.store(true, Ordering::Relaxed);
    let mut instance = 0;
    assert_eq!(
        unsafe { create::<PreparationViewer>(&host.api(), empty(), &mut instance) },
        abi::OK
    );
    let mut table = std::mem::MaybeUninit::<abi::PluginApi>::uninit();
    assert_eq!(
        unsafe {
            entry::<PreparationViewer>(table.as_mut_ptr(), size_of::<abi::PluginApi>() as u32)
        },
        abi::OK
    );
    let table = unsafe { table.assume_init() };
    assert_eq!(table.header.abi_major, 1);
    assert_eq!(table.header.abi_minor, 0);
    assert_eq!(table.header.minimum_host_minor, 0);
    let payload = [
        0xa3, 0x00, 0x09, 0x01, 0xa4, 0x00, 0x17, 0x01, 0xf5, 0x02, 0x18, 0x18, 0x03, 0x02, 0x02,
        0x1a, 0x00, 0x04, 0x00, 0x00,
    ];
    let request = abi::Request {
        id: 18,
        session: 3,
        generation: 5,
        kind: 7,
        flags: 0,
        payload: abi::ByteSlice {
            data: payload.as_ptr(),
            len: payload.len() as u32,
            reserved: 0,
        },
        content: abi::Buffer {
            bytes: empty(),
            id: 0,
        },
    };
    assert_eq!(unsafe { submit(instance, &request) }, abi::OK);
    assert!(state.run_one());
    assert!(state.run_one());
    assert!(!state.run_one());
    let mut events = std::mem::MaybeUninit::<[abi::Event; 2]>::uninit();
    let mut count = 0;
    assert_eq!(
        unsafe { drain(instance, 2, events.as_mut_ptr().cast(), &mut count) },
        abi::OK
    );
    assert_eq!(count, 2);
    let [result, completed] = unsafe { events.assume_init() };
    assert_eq!(result.kind, 8);
    assert_eq!(completed.kind, abi::EVENT_COMPLETED);
    for event in [result, completed] {
        assert_eq!(event.request_id, 18);
        assert_eq!(event.session, 3);
        assert_eq!(event.generation, 5);
        assert_eq!(event.flags, 0);
        assert_eq!(event.content.id, 0);
        assert_eq!(event.content.bytes.len, 0);
    }
    assert_eq!(begin_shutdown(instance), abi::OK);
    assert_eq!(release_buffer(instance, completed.payload.id), abi::OK);
    assert_eq!(destroy(instance), abi::NOT_QUIESCENT);
    assert_eq!(release_buffer(instance, result.payload.id), abi::OK);
    assert_eq!(destroy(instance), abi::OK);
}

#[test]
fn forty_live_instances_of_one_library_each_finish_their_own_work() {
    // There is no instance count limit: the old library allowed 16 at once.
    const INSTANCES: usize = 40;
    let (host, state, _) = fixture();
    state.accept_work.store(true, Ordering::Relaxed);
    let instances: Vec<u64> = (0..INSTANCES)
        .map(|_| {
            let mut instance = 0;
            assert_eq!(
                unsafe { create::<TestViewer>(&host.api(), empty(), &mut instance) },
                abi::OK
            );
            assert_ne!(instance, 0);
            instance
        })
        .collect();
    let mut distinct = instances.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), INSTANCES, "instance handles are unique");
    let payload = midnight_plugin_api::codec::encode(&midnight_plugin_api::messages::Viewport {
        source_anchor: 1u64 << 35,
        backwards: false,
        max_bytes: 256,
        max_lines: 32,
    })
    .unwrap();
    for (index, &instance) in instances.iter().enumerate() {
        let request = abi::Request {
            id: 100 + index as u64,
            session: 1 + index as u64,
            generation: 1,
            kind: abi::REQUEST_VIEWPORT,
            flags: 0,
            payload: abi::ByteSlice {
                data: payload.as_ptr(),
                len: payload.len() as u32,
                reserved: 0,
            },
            content: abi::Buffer {
                bytes: empty(),
                id: 0,
            },
        };
        assert_eq!(unsafe { submit(instance, &request) }, abi::OK);
    }
    for _ in 0..INSTANCES {
        assert!(state.run_one());
    }
    assert!(!state.run_one());
    for (index, &instance) in instances.iter().enumerate() {
        let mut event = std::mem::MaybeUninit::<abi::Event>::uninit();
        let mut count = 0;
        assert_eq!(
            unsafe { drain(instance, 1, event.as_mut_ptr(), &mut count) },
            abi::OK
        );
        assert_eq!(count, 1, "instance {index} drains its own completion");
        let event = unsafe { event.assume_init() };
        assert_eq!(event.kind, abi::EVENT_COMPLETED);
        assert_eq!(event.request_id, 100 + index as u64);
        assert_eq!(event.session, 1 + index as u64);
        assert_eq!(release_buffer(instance, event.payload.id), abi::OK);
    }
    for &instance in &instances {
        assert_eq!(begin_shutdown(instance), abi::OK);
        assert_eq!(destroy(instance), abi::OK);
        assert_eq!(destroy(instance), abi::UNKNOWN_HANDLE);
    }
}

/// Completes every request.
struct CompletingViewer;

impl Viewer for CompletingViewer {
    const ID: &'static str = "test.completing";
    const VERSION: &'static str = "0.1.0";
    fn create(_: &[u8]) -> Result<Self, abi::Status> {
        Ok(Self)
    }
    fn handle(&self, _: Request, context: Context) {
        context.complete().unwrap();
    }
}

fn close_request(id: u64) -> abi::Request {
    abi::Request {
        id,
        session: 1,
        generation: 1,
        kind: abi::REQUEST_CLOSE,
        flags: 0,
        payload: empty(),
        content: abi::Buffer {
            bytes: empty(),
            id: 0,
        },
    }
}

/// Every entry call on a poisoned instance reports the panic; none of them is refused for
/// another reason first, and destroy never answers NOT_QUIESCENT.
fn assert_poisoned(instance: u64, buffer: u64) {
    let mut event = std::mem::MaybeUninit::<abi::Event>::uninit();
    let mut count = 999;
    assert_eq!(
        unsafe { drain(instance, 1, event.as_mut_ptr(), &mut count) },
        abi::PANICKED
    );
    assert_eq!(count, 0);
    assert_eq!(release_buffer(instance, buffer), abi::PANICKED);
    assert_eq!(cancel(instance, 1), abi::PANICKED);
    assert_eq!(
        unsafe { submit(instance, &close_request(99)) },
        abi::PANICKED
    );
    assert_eq!(begin_shutdown(instance), abi::PANICKED);
    assert_eq!(destroy(instance), abi::PANICKED);
    assert_eq!(destroy(instance), abi::PANICKED);
}

#[test]
fn a_panicking_read_capture_poisons_the_instance_on_cancel_or_shutdown() {
    struct PanicOnDrop;
    impl Drop for PanicOnDrop {
        fn drop(&mut self) {
            panic!("fixture read cleanup panic");
        }
    }

    for shutdown in [false, true] {
        let (host, state, _) = fixture();
        state.accept_work.store(true, Ordering::Relaxed);
        state.accept_service.store(true, Ordering::Relaxed);
        let mut instance = 0;
        // SAFETY: the fixture owns the callback table and the output slot.
        assert_eq!(
            unsafe { create::<CompletingViewer>(&host.api(), empty(), &mut instance) },
            abi::OK
        );
        plugin::with_instance(instance, |instance| {
            let origin = Origin {
                id: 8,
                session: 1,
                generation: 1,
            };
            let result = instance.runtime.submit(
                origin,
                Box::new(|ctx| {
                    let capture = PanicOnDrop;
                    let request = midnight_plugin_api::messages::ReadAt {
                        reader: 1,
                        revision: 1,
                        offset: 0,
                        length: 4,
                    };
                    ctx.read(request, Box::new(move |_, _, _| drop(capture)))
                        .unwrap();
                }),
            );
            assert_eq!(result, abi::OK);
            Ok(())
        })
        .unwrap();
        assert!(state.run_one());
        let status = if shutdown {
            begin_shutdown(instance)
        } else {
            cancel(instance, 8)
        };
        assert_eq!(status, abi::PANICKED);
        assert_poisoned(instance, 1);
    }
}

#[test]
fn a_panic_while_resuming_outputs_is_reported_after_its_drained_event() {
    let (host, state, _) = fixture();
    state.accept_work.store(true, Ordering::Relaxed);
    let mut instance = 0;
    assert_eq!(
        unsafe { create::<CompletingViewer>(&host.api(), empty(), &mut instance) },
        abi::OK
    );
    for id in [31, 32] {
        assert_eq!(unsafe { submit(instance, &close_request(id)) }, abi::OK);
        assert!(state.run_one());
    }
    plugin::with_instance(instance, |instance| {
        instance.runtime.panic_in_next_pump();
        Ok(())
    })
    .unwrap();
    let mut events = [std::mem::MaybeUninit::<abi::Event>::uninit(); 2];
    let mut count = 999;
    // The first event leaves the queue before the panic and still reaches the host; the
    // next slot of the same drain reports the panic.
    assert_eq!(
        unsafe { drain(instance, 2, events[0].as_mut_ptr(), &mut count) },
        abi::PANICKED
    );
    assert_eq!(count, 1);
    let first = unsafe { events[0].assume_init() };
    assert_eq!(first.kind, abi::EVENT_COMPLETED);
    assert_poisoned(instance, first.payload.id);
}

static PANICKING_SHUTDOWNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Keeps its request's context, and panics instead of dropping it at shutdown.
struct PanickingShutdownViewer(std::sync::Mutex<Option<Context>>);

impl Viewer for PanickingShutdownViewer {
    const ID: &'static str = "test.panicking-shutdown";
    const VERSION: &'static str = "0.1.0";
    fn create(_: &[u8]) -> Result<Self, abi::Status> {
        Ok(Self(std::sync::Mutex::new(None)))
    }
    fn handle(&self, _: Request, context: Context) {
        *self.0.lock().unwrap() = Some(context);
    }
    fn shutdown(&self) {
        PANICKING_SHUTDOWNS.fetch_add(1, Ordering::Relaxed);
        panic!("fixture shutdown panic");
    }
}

#[test]
fn a_panicking_shutdown_hook_is_reported_by_every_later_call() {
    let (host, state, _) = fixture();
    state.accept_work.store(true, Ordering::Relaxed);
    let mut instance = 0;
    assert_eq!(
        unsafe { create::<PanickingShutdownViewer>(&host.api(), empty(), &mut instance) },
        abi::OK
    );
    assert_eq!(unsafe { submit(instance, &close_request(41)) }, abi::OK);
    assert!(state.run_one());
    assert_eq!(begin_shutdown(instance), abi::PANICKED);
    assert_eq!(PANICKING_SHUTDOWNS.load(Ordering::Relaxed), 1);
    // The retained context would keep destroy at NOT_QUIESCENT forever; the poisoned
    // instance reports the panic instead, and the hook does not run again.
    assert_poisoned(instance, 1);
    assert_eq!(PANICKING_SHUTDOWNS.load(Ordering::Relaxed), 1);
}
