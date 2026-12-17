use super::*;
use midnight_core::{LicenseArchiveListing, LicenseArchiveState, LicenseNoticeId};
use std::{path::Path, time::Duration};
use tokio::sync::mpsc;

fn setup(root: &Path) -> (Controller, JoinSet<()>, mpsc::Receiver<Event>) {
    let (sender, events) = mpsc::channel(4);
    let mut tasks = JoinSet::new();
    let controller = Controller::new(
        TaskLifetime::testing(()),
        NoticeSources {
            archive: Some(root.join("licenses.zip")),
            inventory: Some(root.join("THIRD-PARTY.json")),
            registries: Vec::new(),
        },
        Outbox {
            sender,
            wakeup: Arc::new(|| {}),
        },
        &mut tasks,
    );
    (controller, tasks, events)
}

fn request(id: u64, name: &str) -> LicenseNoticeRequest {
    LicenseNoticeRequest {
        id: LicenseNoticeId(id),
        name: name.into(),
        version: "1.0.0".into(),
        folder: None,
    }
}

/// `licenses.zip` holding `files` (path, text) of one component per folder.
fn archive(root: &Path, files: &[(&str, &str)]) {
    use std::io::Write;
    let mut folders: Vec<&str> = files
        .iter()
        .map(|(path, _)| path.split('/').next().unwrap())
        .collect();
    folders.dedup();
    let components: Vec<serde_json::Value> = folders
        .iter()
        .map(|folder| {
            let own: Vec<&str> = files
                .iter()
                .map(|(path, _)| *path)
                .filter(|path| path.starts_with(&format!("{folder}/")))
                .collect();
            serde_json::json!({"folder": folder, "name": folder, "files": own})
        })
        .collect();
    let manifest = serde_json::json!({"format": 1, "components": components}).to_string();
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    writer.start_file("MANIFEST.json", options).unwrap();
    writer.write_all(manifest.as_bytes()).unwrap();
    for (path, text) in files {
        writer.start_file(*path, options).unwrap();
        writer.write_all(text.as_bytes()).unwrap();
    }
    std::fs::write(
        root.join("licenses.zip"),
        writer.finish().unwrap().into_inner(),
    )
    .unwrap();
}

fn inventory(root: &Path, author: &str) {
    std::fs::write(
        root.join("THIRD-PARTY.json"),
        format!(r#"[{{"name": "demo", "version": "1.0.0", "authors": ["{author}"]}}]"#),
    )
    .unwrap();
}

async fn next(events: &mut mpsc::Receiver<Event>) -> LicenseNotice {
    let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap();
    let Event::LicenseNoticeReady(notice) = event else {
        panic!("expected a license notice")
    };
    *notice
}

#[tokio::test]
async fn the_newest_request_is_answered_from_the_package_and_the_inventory_is_read_once() {
    let root = tempfile::tempdir().unwrap();
    archive(root.path(), &[("demo-1.0.0/LICENSE", "Demo license text")]);
    inventory(root.path(), "Ada");
    let (controller, mut tasks, mut events) = setup(root.path());
    // Both requests are queued before the worker runs: only the newer one is read.
    controller.request(request(1, "missing"));
    controller.request(request(2, "demo"));
    let notice = next(&mut events).await;
    assert_eq!(notice.id, LicenseNoticeId(2));
    assert!(notice.text.contains("Demo license text"), "{}", notice.text);
    assert_eq!(notice.authors, ["Ada"]);
    assert!(
        tokio::time::timeout(Duration::from_millis(100), events.recv())
            .await
            .is_err(),
        "the replaced request is never answered"
    );
    // The inventory was parsed with the first read and is not read again.
    inventory(root.path(), "Mallory");
    controller.request(request(3, "demo"));
    let again = next(&mut events).await;
    assert_eq!(
        (again.id, again.authors),
        (LicenseNoticeId(3), vec![String::from("Ada")])
    );
    // A missing library still gets an (empty) answer.
    controller.request(request(4, "missing"));
    let missing = next(&mut events).await;
    assert_eq!(missing.id, LicenseNoticeId(4));
    assert!(missing.text.is_empty() && missing.authors.is_empty());
    controller.shutdown();
    controller.request(request(5, "demo"));
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(result) = tasks.join_next().await {
            result.unwrap();
        }
    })
    .await
    .unwrap();
    assert!(events.try_recv().is_err(), "no answer after shutdown");
}

async fn next_listing(events: &mut mpsc::Receiver<Event>) -> LicenseArchiveListing {
    let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap();
    let Event::LicenseArchiveListed(listing) = event else {
        panic!("expected the archive's listing")
    };
    listing
}

#[tokio::test]
async fn opening_the_tab_lists_the_archive_before_a_queued_notice_is_read() {
    let root = tempfile::tempdir().unwrap();
    let (controller, mut tasks, mut events) = setup(root.path());
    controller.list();
    assert_eq!(
        next_listing(&mut events).await.state,
        LicenseArchiveState::Missing
    );
    archive(
        root.path(),
        &[
            ("demo-1.0.0/LICENSE", "Demo license text"),
            ("other-2.0.0/COPYING", "Other terms"),
        ],
    );
    controller.list();
    controller.request(request(1, "demo"));
    assert_eq!(
        next_listing(&mut events).await,
        LicenseArchiveListing {
            state: LicenseArchiveState::Listed,
            components: 2
        }
    );
    let notice = next(&mut events).await;
    assert_eq!(notice.id, LicenseNoticeId(1));
    assert!(notice.text.contains("Demo license text"), "{}", notice.text);
    assert!(!notice.text.contains("Other terms"), "{}", notice.text);
    // A damaged archive is reported, and its notices answer with its state.
    std::fs::write(root.path().join("licenses.zip"), b"damaged").unwrap();
    controller.list();
    assert_eq!(
        next_listing(&mut events).await.state,
        LicenseArchiveState::Damaged
    );
    controller.request(request(2, "demo"));
    let damaged = next(&mut events).await;
    assert_eq!(
        (damaged.id, damaged.archive),
        (LicenseNoticeId(2), LicenseArchiveState::Damaged)
    );
    assert!(damaged.text.is_empty());
    controller.shutdown();
    controller.list();
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(result) = tasks.join_next().await {
            result.unwrap();
        }
    })
    .await
    .unwrap();
    assert!(events.try_recv().is_err(), "no listing after shutdown");
}
