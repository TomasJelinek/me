use super::*;
use crate::host::tests::fixture;
use crate::outbox::Output;

fn origin(id: u64) -> Origin {
    Origin {
        id,
        session: 9,
        generation: 3,
    }
}

fn encoded(reply: &messages::ReadReply) -> Vec<u8> {
    codec::encode(reply).unwrap()
}

/// Deliver a reply as the host does, with `length` content bytes; `retains` counts the
/// buffers retained (the fixture's content is empty).
fn reply(runtime: &Runtime, id: u64, payload: &[u8], length: u32, retains: &AtomicUsize) -> u32 {
    runtime.reply(Origin { id, ..origin(1) }, payload, length, || {
        retains.fetch_add(1, Ordering::Relaxed);
        Ok(Content::default())
    })
}

fn terminal(runtime: &Runtime, kind: u32) {
    let event = runtime.drain().unwrap().unwrap();
    assert_eq!(event.kind, kind);
    runtime.release(event.payload.id).unwrap();
    assert!(runtime.drain().unwrap().is_none());
}

#[test]
fn rejected_admission_has_no_event_and_accepted_work_finishes_once() {
    let (host, state, _) = fixture();
    let runtime = Runtime::new(host, Arc::new(AtomicU64::new(1)));
    assert_eq!(
        runtime.submit(origin(1), Box::new(|ctx| ctx.complete().unwrap())),
        abi::QUEUE_FULL
    );
    assert!(runtime.drain().unwrap().is_none());
    state.accept_work.store(true, Ordering::Relaxed);
    assert_eq!(
        runtime.submit(
            origin(1),
            Box::new(|ctx| {
                ctx.complete().unwrap();
                assert!(ctx.complete().is_err());
            })
        ),
        abi::OK
    );
    assert!(
        runtime.drain().unwrap().is_none(),
        "submit must not execute plugin work"
    );
    assert!(state.run_one());
    terminal(&runtime, abi::EVENT_COMPLETED);
    runtime.shutdown();
    assert!(runtime.quiescent());
}

#[test]
fn cancellation_before_run_sends_terminal_but_waits_for_job_cleanup() {
    let (host, state, _) = fixture();
    let runtime = Runtime::new(host, Arc::new(AtomicU64::new(1)));
    state.accept_work.store(true, Ordering::Relaxed);
    assert_eq!(
        runtime.submit(origin(1), Box::new(|_| panic!("cancelled work ran"))),
        abi::OK
    );
    runtime.cancel(1).unwrap();
    runtime.cancel(1).unwrap();
    terminal(&runtime, abi::EVENT_CANCELLED);
    runtime.shutdown();
    assert!(!runtime.quiescent());
    assert!(state.run_one());
    assert!(runtime.quiescent());
    assert_eq!(
        runtime.submit(origin(2), Box::new(|_| {})),
        abi::SHUTTING_DOWN
    );
}

#[test]
fn missing_completion_and_panics_produce_failure_instead_of_orphaned_requests() {
    let (host, state, _) = fixture();
    let runtime = Runtime::new(host, Arc::new(AtomicU64::new(1)));
    state.accept_work.store(true, Ordering::Relaxed);
    for (id, panic) in [(1, false), (2, true)] {
        assert_eq!(
            runtime.submit(
                origin(id),
                Box::new(move |_| {
                    assert!(!panic, "fixture plugin panic");
                })
            ),
            abi::OK
        );
        assert!(state.run_one());
        terminal(&runtime, abi::EVENT_FAILED);
    }
    runtime.shutdown();
    assert!(runtime.quiescent());
}

#[test]
fn asynchronous_read_releases_worker_and_resumes_only_after_validated_reply() {
    let (host, state, _) = fixture();
    let runtime = Runtime::new(host, Arc::new(AtomicU64::new(1)));
    state.accept_work.store(true, Ordering::Relaxed);
    state.accept_service.store(true, Ordering::Relaxed);
    assert_eq!(
        runtime.submit(
            origin(1),
            Box::new(|ctx| {
                ctx.read(
                    messages::ReadAt {
                        reader: 7,
                        revision: 8,
                        offset: 1u64 << 34,
                        length: 4,
                    },
                    Box::new(|ctx, reply, content| {
                        assert_eq!(reply.offset, 1u64 << 34);
                        assert!(content.as_ref().is_empty());
                        ctx.complete().unwrap();
                    }),
                )
                .unwrap();
            })
        ),
        abi::OK
    );
    assert!(state.run_one());
    assert_eq!(
        runtime.0.jobs.active(),
        0,
        "a pending read must not block a worker"
    );
    assert!(runtime.drain().unwrap().is_none());
    let (id, _) = lock(&state.services).pop().unwrap();
    let reply = messages::ReadReply {
        revision: 8,
        offset: 1u64 << 34,
        bytes: 0,
        eof: true,
        status: 0,
    };
    assert_eq!(
        self::reply(&runtime, id, &encoded(&reply), 0, &AtomicUsize::new(0)),
        abi::OK
    );
    assert!(runtime.drain().unwrap().is_none());
    assert!(state.run_one());
    terminal(&runtime, abi::EVENT_COMPLETED);
    runtime.shutdown();
    assert!(runtime.quiescent());
}

fn progress() -> Output {
    Output::progress(&messages::Progress {
        completed: 1,
        total: Some(2),
        phase: 0,
    })
    .unwrap()
}

#[test]
fn output_backpressure_suspends_producers_and_resumes_after_drain_without_lost_wake() {
    let (host, state, _) = fixture();
    let runtime = Runtime::new(host, Arc::new(AtomicU64::new(1)));
    state.accept_work.store(true, Ordering::Relaxed);
    for id in 1..=33 {
        assert_eq!(
            runtime.submit(
                origin(id),
                Box::new(|ctx| {
                    ctx.send(progress(), Box::new(|ctx| ctx.complete().unwrap()))
                        .unwrap();
                })
            ),
            abi::OK
        );
        while state.run_one() {}
    }
    assert_eq!(
        runtime.0.jobs.active(),
        0,
        "blocked output cannot occupy a worker"
    );
    let first = runtime.drain().unwrap().unwrap();
    assert_eq!(first.kind, abi::EVENT_PROGRESS);
    runtime.release(first.payload.id).unwrap();
    assert!(
        state.run_one(),
        "draining data must resume the suspended producer"
    );
    let mut completed = 0;
    let mut data = 1;
    while let Some(event) = runtime.drain().unwrap() {
        if event.kind == abi::EVENT_COMPLETED {
            completed += 1;
        } else {
            data += 1;
        }
        runtime.release(event.payload.id).unwrap();
    }
    assert_eq!((data, completed), (33, 33));
    runtime.shutdown();
    assert!(runtime.quiescent());
}

#[test]
fn source_preparation_waits_for_result_queue_admission_before_completing() {
    let (host, state, _) = fixture();
    let runtime = Runtime::new(host, Arc::new(AtomicU64::new(1)));
    state.accept_work.store(true, Ordering::Relaxed);
    for id in 1..=32 {
        assert_eq!(
            runtime.submit(
                origin(id),
                Box::new(|ctx| {
                    ctx.send(progress(), Box::new(|ctx| ctx.complete().unwrap()))
                        .unwrap();
                })
            ),
            abi::OK
        );
        while state.run_one() {}
    }
    assert_eq!(
        runtime.submit(
            origin(33),
            Box::new(|ctx| {
                ctx.send(
                    Output {
                        kind: 8,
                        payload: vec![0xa3, 0x00, 0x09, 0x01, 0x17, 0x02, 0xf5].into_boxed_slice(),
                        content: None,
                    },
                    Box::new(|ctx| ctx.complete().unwrap()),
                )
                .unwrap();
                assert_eq!(ctx.complete(), Err(abi::INVALID));
            })
        ),
        abi::OK
    );
    assert!(state.run_one());
    assert!(!state.run_one());

    let mut preparation_events = Vec::new();
    while let Some(event) = runtime.drain().unwrap() {
        if event.request_id == 33 {
            preparation_events.push(event.kind);
        }
        runtime.release(event.payload.id).unwrap();
        while state.run_one() {}
    }
    assert_eq!(preparation_events, [8, abi::EVENT_COMPLETED]);
    runtime.shutdown();
    assert!(runtime.quiescent());
}

#[test]
fn cancelling_a_read_drops_its_capture_unlocked_but_keeps_the_service_until_reply() {
    struct Probe(Weak<Core>, Arc<AtomicUsize>);
    impl Drop for Probe {
        fn drop(&mut self) {
            let core = self.0.upgrade().unwrap();
            assert!(
                core.state.try_lock().is_ok(),
                "callback dropped under the SDK state lock"
            );
            self.1.fetch_add(1, Ordering::Relaxed);
        }
    }

    let (host, state, _) = fixture();
    let runtime = Runtime::new(host, Arc::new(AtomicU64::new(1)));
    state.accept_work.store(true, Ordering::Relaxed);
    state.accept_service.store(true, Ordering::Relaxed);
    let drops = Arc::new(AtomicUsize::new(0));
    let start = || {
        let probe = Probe(Arc::downgrade(&runtime.0), drops.clone());
        assert_eq!(
            runtime.submit(
                origin(7),
                Box::new(move |ctx| {
                    ctx.read(
                        messages::ReadAt {
                            reader: 1,
                            revision: 2,
                            offset: 0,
                            length: 4,
                        },
                        Box::new(move |_, _, _| {
                            drop(probe);
                            panic!("cancelled continuation ran")
                        }),
                    )
                    .unwrap();
                })
            ),
            abi::OK
        );
        assert!(state.run_one());
        lock(&state.services).pop().unwrap().0
    };
    let first = start();
    runtime.cancel(7).unwrap();
    runtime.cancel(7).unwrap();
    assert_eq!(drops.load(Ordering::Relaxed), 1);
    terminal(&runtime, abi::EVENT_CANCELLED);
    // The host may reuse the user request ID while the old service is still live.
    let second = start();
    let reply = encoded(&messages::ReadReply {
        revision: 2,
        offset: 0,
        bytes: 0,
        eof: true,
        status: 0,
    });
    let late = |id| {
        runtime.reply(Origin { id, ..origin(7) }, &reply, 0, || {
            panic!("late retain")
        })
    };
    assert_eq!(late(first), abi::OK);
    assert_eq!(late(first), abi::UNKNOWN_HANDLE);
    assert_eq!(drops.load(Ordering::Relaxed), 1);
    // Cancellation while the host is retaining the second reply can race
    // with backpressure. A retry still consumes the physical service.
    assert_eq!(
        runtime.reply(
            Origin {
                id: second,
                ..origin(7)
            },
            &reply,
            0,
            || {
                runtime.shutdown();
                Err(abi::QUEUE_FULL)
            }
        ),
        abi::QUEUE_FULL
    );
    assert_eq!(drops.load(Ordering::Relaxed), 2);
    terminal(&runtime, abi::EVENT_CANCELLED);
    assert!(!runtime.quiescent());
    assert_eq!(late(second), abi::OK);
    assert!(runtime.quiescent());
    assert!(!state.run_one());
}

#[test]
fn cancelled_pending_read_consumes_late_reply_without_running_continuation() {
    let (host, state, _) = fixture();
    let runtime = Runtime::new(host, Arc::new(AtomicU64::new(1)));
    state.accept_work.store(true, Ordering::Relaxed);
    state.accept_service.store(true, Ordering::Relaxed);
    assert_eq!(
        runtime.submit(
            origin(1),
            Box::new(|ctx| {
                ctx.read(
                    messages::ReadAt {
                        reader: 1,
                        revision: 2,
                        offset: 0,
                        length: 4,
                    },
                    Box::new(|_, _, _| panic!("cancelled continuation ran")),
                )
                .unwrap();
            })
        ),
        abi::OK
    );
    assert!(state.run_one());
    runtime.shutdown();
    terminal(&runtime, abi::EVENT_CANCELLED);
    assert!(!runtime.quiescent());
    let (id, _) = lock(&state.services).pop().unwrap();
    let late = messages::ReadReply {
        revision: 2,
        offset: 0,
        bytes: 0,
        eof: true,
        status: 0,
    };
    // Consumed without retaining its buffer, which the request no longer needs.
    assert_eq!(
        runtime.reply(Origin { id, ..origin(1) }, &encoded(&late), 0, || {
            panic!("a late reply was retained")
        }),
        abi::OK
    );
    assert!(!state.run_one());
    assert!(runtime.quiescent());
}

/// Submit one request whose work starts a 4-byte read at offset 0 of revision 2 and
/// return the read's service ID. Its continuation may run only if `expected` is set.
fn pending_read(runtime: &Runtime, state: &crate::host::tests::State, expected: bool) -> u64 {
    assert_eq!(
        runtime.submit(
            origin(1),
            Box::new(move |ctx| {
                ctx.read(
                    messages::ReadAt {
                        reader: 1,
                        revision: 2,
                        offset: 0,
                        length: 4,
                    },
                    Box::new(move |ctx, reply, _| {
                        assert!(expected, "continuation of a refused reply ran");
                        assert_eq!(reply.bytes, 4);
                        ctx.complete().unwrap();
                    }),
                )
                .unwrap();
            })
        ),
        abi::OK
    );
    assert!(state.run_one());
    lock(&state.services).pop().unwrap().0
}

#[test]
fn a_reply_is_checked_before_its_buffer_is_retained_and_an_invalid_one_fails_its_request() {
    let (host, state, _) = fixture();
    let runtime = Runtime::new(host, Arc::new(AtomicU64::new(1)));
    state.accept_work.store(true, Ordering::Relaxed);
    state.accept_service.store(true, Ordering::Relaxed);
    let retains = AtomicUsize::new(0);
    let valid = messages::ReadReply {
        revision: 2,
        offset: 0,
        bytes: 4,
        eof: true,
        status: 0,
    };
    let invalid = [
        vec![0xff],
        encoded(&messages::ReadReply {
            revision: 99,
            ..valid.clone()
        }),
        encoded(&messages::ReadReply {
            bytes: 3,
            ..valid.clone()
        }),
    ];
    for invalid in invalid {
        let id = pending_read(&runtime, &state, false);
        // An unknown service ID, and a reply naming another generation, are refused before
        // anything is retained; neither is this read's, so it stays pending.
        assert_eq!(
            reply(&runtime, id + 1000, &encoded(&valid), 4, &retains),
            abi::UNKNOWN_HANDLE
        );
        let other = Origin {
            id,
            generation: 4,
            ..origin(1)
        };
        assert_eq!(
            runtime.reply(other, &encoded(&valid), 4, || panic!("retained")),
            abi::INVALID
        );
        assert!(runtime.drain().unwrap().is_none());
        // A known ID whose reply does not decode or does not match consumes the read: the
        // host does not deliver it again, so the request fails instead of waiting forever.
        assert_eq!(reply(&runtime, id, &invalid, 4, &retains), abi::INVALID);
        assert_eq!(retains.load(Ordering::Relaxed), 0);
        terminal(&runtime, abi::EVENT_FAILED);
        assert_eq!(
            reply(&runtime, id, &encoded(&valid), 4, &retains),
            abi::UNKNOWN_HANDLE
        );
        assert!(!state.run_one());
    }
    // A buffer the host cannot retain fails the request too; QUEUE_FULL keeps the read for
    // the host's next delivery of the same reply.
    let id = pending_read(&runtime, &state, false);
    assert_eq!(
        runtime.reply(Origin { id, ..origin(1) }, &encoded(&valid), 4, || {
            Err(abi::UNKNOWN_HANDLE)
        }),
        abi::UNKNOWN_HANDLE
    );
    terminal(&runtime, abi::EVENT_FAILED);
    let id = pending_read(&runtime, &state, true);
    assert_eq!(
        runtime.reply(Origin { id, ..origin(1) }, &encoded(&valid), 4, || {
            Err(abi::QUEUE_FULL)
        }),
        abi::QUEUE_FULL
    );
    assert!(runtime.drain().unwrap().is_none());
    assert_eq!(reply(&runtime, id, &encoded(&valid), 4, &retains), abi::OK);
    assert_eq!(retains.load(Ordering::Relaxed), 1);
    assert!(state.run_one());
    terminal(&runtime, abi::EVENT_COMPLETED);
    runtime.shutdown();
    assert!(runtime.quiescent());
}

#[test]
fn reused_request_id_cannot_hide_a_retained_old_context_from_shutdown() {
    let (host, state, _) = fixture();
    let runtime = Runtime::new(host, Arc::new(AtomicU64::new(1)));
    state.accept_work.store(true, Ordering::Relaxed);
    let held = Arc::new(Mutex::new(None));
    let captured = held.clone();
    assert_eq!(
        runtime.submit(
            origin(1),
            Box::new(move |ctx| {
                ctx.complete().unwrap();
                *lock(&captured) = Some(ctx);
            })
        ),
        abi::OK
    );
    state.run_one();
    terminal(&runtime, abi::EVENT_COMPLETED);
    assert_eq!(
        runtime.submit(origin(1), Box::new(|ctx| ctx.complete().unwrap())),
        abi::OK
    );
    state.run_one();
    terminal(&runtime, abi::EVENT_COMPLETED);
    runtime.shutdown();
    assert!(
        !runtime.quiescent(),
        "old context can still call host services"
    );
    lock(&held).take();
    assert!(runtime.quiescent());
}

#[test]
fn completed_but_retained_contexts_are_bounded_even_after_terminal_release() {
    let (host, state, _) = fixture();
    let runtime = Runtime::new(host, Arc::new(AtomicU64::new(1)));
    state.accept_work.store(true, Ordering::Relaxed);
    let held = Arc::new(Mutex::new(Vec::new()));
    for _ in 0..128 {
        let captured = held.clone();
        assert_eq!(
            runtime.submit(
                origin(1),
                Box::new(move |ctx| {
                    ctx.complete().unwrap();
                    lock(&captured).push(ctx);
                })
            ),
            abi::OK
        );
        assert!(state.run_one());
        terminal(&runtime, abi::EVENT_COMPLETED);
    }
    assert_eq!(runtime.submit(origin(1), Box::new(|_| {})), abi::QUEUE_FULL);
    lock(&held).clear();
    runtime.shutdown();
    assert!(runtime.quiescent());
}

#[test]
fn a_panic_while_resuming_outputs_keeps_the_drained_event_and_poisons_the_instance() {
    let (host, state, _) = fixture();
    let runtime = Runtime::new(host, Arc::new(AtomicU64::new(1)));
    state.accept_work.store(true, Ordering::Relaxed);
    for id in 1..=2 {
        assert_eq!(
            runtime.submit(origin(id), Box::new(|ctx| ctx.complete().unwrap())),
            abi::OK
        );
        assert!(state.run_one());
    }
    runtime.panic_in_next_pump();
    let event = runtime
        .drain()
        .unwrap()
        .expect("the drained event still reaches the host");
    assert_eq!(event.kind, abi::EVENT_COMPLETED);
    assert!(runtime.panicked(), "the panic is recorded, not discarded");
    // The second completion stays queued: every later drain reports the panic.
    assert!(matches!(runtime.drain(), Err(abi::PANICKED)));
    assert!(matches!(runtime.drain(), Err(abi::PANICKED)));
}

#[test]
fn a_panic_while_resuming_outputs_after_a_release_poisons_the_instance() {
    let (host, state, _) = fixture();
    let runtime = Runtime::new(host, Arc::new(AtomicU64::new(1)));
    state.accept_work.store(true, Ordering::Relaxed);
    assert_eq!(
        runtime.submit(origin(1), Box::new(|ctx| ctx.complete().unwrap())),
        abi::OK
    );
    assert!(state.run_one());
    let event = runtime.drain().unwrap().unwrap();
    assert!(!runtime.panicked());
    runtime.panic_in_next_pump();
    // The buffer was released before the panic, so the release itself succeeds.
    assert_eq!(runtime.release(event.payload.id), Ok(()));
    assert_eq!(runtime.release(event.payload.id), Err(abi::UNKNOWN_HANDLE));
    assert!(runtime.panicked());
    assert!(matches!(runtime.drain(), Err(abi::PANICKED)));
}
