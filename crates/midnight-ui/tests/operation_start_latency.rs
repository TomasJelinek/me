//! How long Copy (F5), Move (F6) and permanent Delete (Shift+F8) of one file take through the
//! installed UI, presenter, production Engine and native watcher: from the key to the
//! dialog, and from Enter to the job's registration, its end, the panels showing the
//! result and panel input being released. Windows are software windows here, so the
//! GPU work of opening a job's progress window is not included (see
//! `examples/job_window_latency.rs`). Run in a release build:
//! `cargo test --release -p midnight-ui --test integration operation_start_latency -- --ignored --nocapture --test-threads=1`
//! `MIDNIGHT_TIMING_RUNS` (default 5) sets the rounds.
#[path = "support/window_input.rs"]
mod input;
#[path = "support/operations_native.rs"]
mod native;
use crate::support::ui;

use midnight_core::*;
use slint::{
    ComponentHandle,
    platform::{Key, WindowEvent},
};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(30);

/// Settles in short steps until `condition` holds; the time it took.
fn time_until(h: &mut native::Harness, condition: impl Fn(&native::Harness) -> bool) -> Duration {
    let start = Instant::now();
    loop {
        h.settle();
        if condition(h) {
            return start.elapsed();
        }
        assert!(start.elapsed() < LIMIT, "timed out");
        h.idle(Duration::from_millis(1));
    }
}

fn ms(duration: Duration) -> String {
    format!("{:.1} ms", duration.as_secs_f64() * 1e3)
}

fn shows(h: &native::Harness, pane: PaneId, name: &str) -> bool {
    h.rows(pane).iter().any(|row| row.name == name)
}

/// F5 or F6 on `name`, then Enter in the dialog.
fn transfer(h: &mut native::Harness, name: &str, intent: TransferIntent) -> String {
    h.focus(PaneId::Left, name, false);
    let start = h.copies.len();
    let pressed = Instant::now();
    ui::key(
        &h.ui.window,
        if intent == TransferIntent::Move {
            Key::F6
        } else {
            Key::F5
        },
    );
    time_until(h, |h| !h.ui.window.get_copy_draft_token().is_empty());
    let dialog = pressed.elapsed();
    let confirmed = Instant::now();
    input::key(&h.dialog(), Key::Return);
    let registered = time_until(h, |h| h.copies.len() > start);
    let finished = registered
        + time_until(h, |h| {
            h.copies.iter().skip(start).any(|p| p.state.is_terminal())
        });
    let progress = h
        .copies
        .iter()
        .skip(start)
        .find(|p| p.state.is_terminal())
        .unwrap()
        .clone();
    assert_eq!(
        progress.state,
        CopyOperationState::Completed,
        "{progress:?}"
    );
    let moved = intent == TransferIntent::Move;
    time_until(h, |h| {
        shows(h, PaneId::Right, name) && (!moved || !shows(h, PaneId::Left, name))
    });
    let shown = confirmed.elapsed();
    time_until(h, |h| {
        h.ui.window.get_copy_draft_token().is_empty() && !h.ui.window.get_mutation_input_blocked()
    });
    let released = confirmed.elapsed();
    format!(
        "dialog {}; after Enter: registered {}, finished {}, panels show it {}, input released {}",
        ms(dialog),
        ms(registered),
        ms(finished),
        ms(shown),
        ms(released)
    )
}

/// F8 (Shift+F8 when `permanent`) on `name`, then Enter in the confirmation.
fn delete(h: &mut native::Harness, name: &str, permanent: bool) -> String {
    h.focus(PaneId::Left, name, false);
    let pressed = Instant::now();
    if permanent {
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::KeyPressed {
                text: Key::Shift.into(),
            });
    }
    ui::key(&h.ui.window, Key::F8);
    if permanent {
        h.ui.window
            .window()
            .dispatch_event(WindowEvent::KeyReleased {
                text: Key::Shift.into(),
            });
    }
    time_until(h, |h| !h.ui.window.get_operation_token().is_empty());
    let dialog = pressed.elapsed();
    let start = h.operations.len();
    let confirmed = Instant::now();
    input::key(&h.dialog(), Key::Return);
    let registered = time_until(h, |h| h.operations.len() > start);
    let finished = registered
        + time_until(h, |h| {
            h.operations
                .iter()
                .skip(start)
                .any(|p| p.state.is_terminal())
        });
    let progress = h
        .operations
        .iter()
        .skip(start)
        .find(|p| p.state.is_terminal())
        .unwrap()
        .clone();
    assert_eq!(progress.state, OperationState::Completed, "{progress:?}");
    time_until(h, |h| !shows(h, PaneId::Left, name));
    let shown = confirmed.elapsed();
    time_until(h, |h| {
        h.ui.window.get_operation_token().is_empty() && !h.ui.window.get_mutation_input_blocked()
    });
    let released = confirmed.elapsed();
    format!(
        "dialog {}; after Enter: registered {}, finished {}, panel shows it {}, input released {}",
        ms(dialog),
        ms(registered),
        ms(finished),
        ms(shown),
        ms(released)
    )
}

#[test]
#[ignore = "measurement; run explicitly in a release build"]
fn operation_start_latency() {
    let runs: usize = std::env::var("MIDNIGHT_TIMING_RUNS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(5);
    let mut h = native::Harness::watched(0);
    h.until(|h| shows(h, PaneId::Left, "file-00.bin"));
    for round in 0..runs {
        let copied = format!("file-{:02}.bin", round * 3 % 16);
        println!(
            "Copy {round}: {}",
            transfer(&mut h, &copied, TransferIntent::Copy)
        );
        let moved = format!("file-{:02}.bin", (round * 3 + 1) % 16);
        println!(
            "Move {round}: {}",
            transfer(&mut h, &moved, TransferIntent::Move)
        );
        let deleted = format!("file-{:02}.bin", (round * 3 + 2) % 16);
        // Permanent only: a Delete to the recycle bin would fill the user's own.
        println!(
            "Delete (permanent) {round}: {}",
            delete(&mut h, &deleted, true)
        );
    }
    h.assert_sentinel();
}
