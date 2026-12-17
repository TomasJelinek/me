//! Manual timings of how long a one-file Copy or Move takes from submission to each state
//! it reports, on the native adapter of the running platform:
//! `cargo test -p midnight-engine --lib copy_operations::tests::start_latency -- --ignored --nocapture --test-threads=1`
//! `MIDNIGHT_TIMING_RUNS` (default 10) sets the number of jobs of each kind.
use super::*;
use std::time::Instant;

fn runs() -> usize {
    std::env::var("MIDNIGHT_TIMING_RUNS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(10)
}

/// Every distinct state, phase and wait reason with the time it was first seen.
async fn steps(h: &mut Harness, id: u64, started: Instant) -> Vec<(Duration, String)> {
    let mut steps = Vec::new();
    let mut last = String::new();
    loop {
        if let CopyEvent::Progress(progress) = h.next().await
            && progress.id == OperationId(id)
        {
            let label = format!(
                "{:?}/{:?}{}",
                progress.state,
                progress.phase,
                progress
                    .wait_reason
                    .map_or(String::new(), |reason| format!(" waiting {reason:?}"))
            );
            if label != last {
                steps.push((started.elapsed(), label.clone()));
                last = label;
            }
            if progress.state.is_terminal() {
                assert_eq!(
                    progress.state,
                    CopyOperationState::Completed,
                    "{progress:?}"
                );
                return steps;
            }
        }
    }
}

async fn measure(intent: &str) {
    let temp = fixture();
    let left = temp.path().join("left");
    let right = temp.path().join("right");
    fs::create_dir(&left).unwrap();
    fs::create_dir(&right).unwrap();
    let mut h = Harness::native();
    for index in 0..runs() {
        let name = format!("file-{index:03}.txt");
        fs::write(left.join(&name), b"one small file").unwrap();
        let id = index as u64 + 1;
        let request = request(id, &[left.join(&name)], &right);
        let started = Instant::now();
        if intent == "Move" {
            h.controller.enqueue_move(request).await;
        } else {
            h.controller.enqueue(request).await;
        }
        let steps = steps(&mut h, id, started).await;
        let line: Vec<String> = steps
            .iter()
            .map(|(at, label)| format!("{:.1} ms {label}", at.as_secs_f64() * 1e3))
            .collect();
        println!("{intent} {index}: {}", line.join(" | "));
        if intent == "Move" {
            assert!(right.join(&name).exists() && !left.join(&name).exists());
        } else {
            assert!(right.join(&name).exists());
        }
    }
    h.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "manual timing of a one-file Copy from submission to completion"]
async fn copy_of_one_file() {
    measure("Copy").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "manual timing of a one-file same-volume Move from submission to completion"]
async fn move_of_one_file() {
    measure("Move").await;
}
