use super::*;
use std::time::Duration;

#[test]
fn cancellation_releases_a_worker_even_while_the_ui_result_queue_is_full() {
    let (sender, receiver) = mpsc::channel(1);
    sender
        .try_send(Event::FontFamiliesLoaded(Ok(Vec::new())))
        .unwrap();
    let outbox = Outbox {
        sender,
        wakeup: Arc::new(|| {}),
    };
    let cancel = Cancellation::default();
    let worker_cancel = cancel.clone();
    let (entered, started) = std::sync::mpsc::channel();
    let (finished, result) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        entered.send(()).unwrap();
        let sent = outbox.blocking_send(Event::FontFamiliesLoaded(Ok(Vec::new())), &worker_cancel);
        finished.send(sent).unwrap();
    });
    started.recv_timeout(Duration::from_secs(1)).unwrap();
    assert!(matches!(
        result.recv_timeout(Duration::from_millis(30)),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    ));
    cancel.cancel();
    let cancelled_result = result.recv_timeout(Duration::from_secs(1));
    drop(receiver); // Always release a regressed blocking sender before joining.
    worker.join().unwrap();
    assert!(!cancelled_result.unwrap());
}

/// A scan's final answer waits for room in a full UI queue. Aborted there, it has not
/// marked itself finished, so the engine that drops it answers in its place; once
/// marked, its answer is queued.
#[tokio::test(flavor = "current_thread")]
async fn a_send_aborted_while_the_queue_is_full_leaves_its_event_unmarked() {
    let (sender, mut receiver) = mpsc::channel(1);
    sender
        .try_send(Event::FontFamiliesLoaded(Ok(Vec::new())))
        .unwrap();
    let outbox = Outbox {
        sender,
        wakeup: Arc::new(|| {}),
    };
    let finished = Arc::new(AtomicBool::new(false));
    let (task_outbox, marked) = (outbox.clone(), finished.clone());
    let waiting = tokio::spawn(async move {
        task_outbox
            .send_marked(Event::FontFamiliesLoaded(Ok(Vec::new())), &marked)
            .await
    });
    tokio::task::yield_now().await;
    assert!(
        !waiting.is_finished(),
        "the full queue must hold the send back"
    );
    waiting.abort();
    assert!(waiting.await.unwrap_err().is_cancelled());
    assert!(!finished.load(Ordering::Acquire));

    receiver.recv().await.unwrap();
    assert!(receiver.try_recv().is_err(), "the aborted event was queued");
    assert!(
        outbox
            .send_marked(Event::FontFamiliesLoaded(Ok(Vec::new())), &finished)
            .await
    );
    assert!(finished.load(Ordering::Acquire));
    assert!(receiver.try_recv().is_ok());
}
