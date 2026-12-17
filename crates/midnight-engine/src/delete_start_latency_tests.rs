//! Manual timings of a one-file permanent Delete on the native adapter: from the request to
//! its confirmation preview, and from the confirmation to completion (a Delete to the
//! recycle bin or trash would fill the user's own):
//! `cargo test -p midnight-engine --lib operations::tests::start_latency -- --ignored --nocapture --test-threads=1`
//! `MIDNIGHT_TIMING_RUNS` (default 10) sets the number of Deletes.
use super::*;
use std::time::Instant;

async fn measure(mode: DeleteMode) {
    let runs = std::env::var("MIDNIGHT_TIMING_RUNS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(10);
    let root = std::env::temp_dir().join("midnight-delete-latency");
    std::fs::create_dir_all(&root).unwrap();
    let folder = tempfile::tempdir_in(root).unwrap();
    for index in 0..runs {
        let path = folder.path().join(format!("file-{index:03}.txt"));
        std::fs::write(&path, b"one small file").unwrap();
        let mut h = Harness::native(
            MutationKind::Delete(mode),
            folder.path(),
            Arc::from([Entry::new(EntryId(7), path.clone(), EntryKind::File)]),
        );
        let started = Instant::now();
        h.controller.prepare(h.request.clone()).await;
        h.preview().await;
        let previewed = started.elapsed();
        let confirmed = Instant::now();
        h.controller.confirm(h.request.id, None).await;
        let mut steps = Vec::new();
        let progress = loop {
            if let OperationEvent::Progress(progress) = h.next().await {
                steps.push(format!(
                    "{:.1} ms {:?}",
                    confirmed.elapsed().as_secs_f64() * 1e3,
                    progress.state
                ));
                if progress.state.is_terminal() {
                    break progress;
                }
            }
        };
        assert_eq!(
            progress.state,
            OperationState::Completed,
            "{}",
            progress.message
        );
        assert!(!path.exists());
        println!(
            "Delete {mode:?} {index}: preview {:.1} ms; after confirmation {}",
            previewed.as_secs_f64() * 1e3,
            steps.join(" | ")
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "manual timing of a one-file permanent Delete"]
async fn permanent_delete_of_one_file() {
    measure(DeleteMode::Permanent).await;
}
