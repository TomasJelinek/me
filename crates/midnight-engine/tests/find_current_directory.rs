//! The scanning line shows the folder a search is in while a provider call blocks.
//! These tests wait for events, never for a time: a provider call blocks until the
//! test has seen the folder it expects, so the folder was published while the call
//! had not returned, however slowly a busy machine runs the search.
use midnight_core::*;
use midnight_engine::Engine;
use midnight_platform::LocalFileSystem;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Notify, mpsc};

/// A provider call that blocks until the test releases it.
#[derive(Clone, Default)]
struct Block {
    entered: Arc<Notify>,
    released: Arc<AtomicBool>,
}
impl Block {
    fn wait(&self, cancel: &Cancellation) {
        self.entered.notify_one();
        while !self.released.load(Ordering::SeqCst) && !cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Starts `request` on an engine with `service`, waits until the provider call
/// blocks and until the scanning line shows `expected` (earlier folders are
/// skipped), then releases the call and lets the engine finish.
async fn scanning_line_while_blocked(
    service: Arc<dyn FindService>,
    block: &Block,
    request: FindRequest,
    expected: &Path,
) {
    let (events, mut receive) = mpsc::channel(16);
    let mut engine = Engine::new(
        Engine::lifetime().expect("engine cleanup worker"),
        Arc::new(LocalFileSystem::new(None)),
        events,
    );
    let (send, commands) = engine.command_channel(16).unwrap();
    engine.configure_find().unwrap().install(service);
    let engine = tokio::spawn(engine.run(commands));
    send.send(Command::StartFind(Box::new(request)))
        .await
        .unwrap();
    // Events are read meanwhile, so the bounded channel never stops the search.
    let entered = block.entered.notified();
    tokio::pin!(entered);
    let mut blocked = false;
    let mut shown = false;
    while !(blocked && shown) {
        tokio::select! {
            () = &mut entered, if !blocked => blocked = true,
            event = receive.recv() => {
                if let Event::Find(event) = event.expect("engine output")
                    && let FindUpdate::CurrentDirectory(directory) = event.update
                    && directory.as_path() == expected
                {
                    shown = true;
                }
            }
        }
    }
    // Shown before the release: the scanning line did not wait for the call.
    block.released.store(true, Ordering::SeqCst);
    drop(send);
    let drain = tokio::spawn(async move { while receive.recv().await.is_some() {} });
    engine.await.unwrap();
    drain.await.unwrap();
}

struct BlockedRoot(Block);
impl FindService for BlockedRoot {
    fn open_find_source(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<Box<dyn FindSource>, FsError> {
        self.0.wait(cancel);
        Ok(Box::new(EmptyRoot(FindEntry {
            path: path.to_owned(),
            kind: EntryKind::Directory,
            metadata: EntryMetadata::default(),
            identity: TransferIdentity {
                device: 1,
                object: [1; 16],
            },
            revision: FindRevision([0; 6]),
        })))
    }
}
struct EmptyRoot(FindEntry);
impl FindSource for EmptyRoot {
    fn entry(&self) -> &FindEntry {
        &self.0
    }
    fn revalidate(&self, _: &Cancellation) -> Result<(), FsError> {
        Ok(())
    }
    fn next_child(&mut self, _: &Cancellation) -> Result<Option<FindChild>, FsError> {
        Ok(None)
    }
    fn read_chunk(&mut self, _: &mut [u8], _: &Cancellation) -> Result<usize, FsError> {
        Ok(0)
    }
}

#[tokio::test]
async fn current_directory_arrives_while_root_open_is_still_blocked() {
    let temporary = tempfile::tempdir().unwrap();
    let path: PathBuf = temporary.path().to_owned();
    let block = Block::default();
    scanning_line_while_blocked(
        Arc::new(BlockedRoot(block.clone())),
        &block,
        FindRequest::new(FindSessionId(1), FindGeneration(1), vec![path.clone()]),
        &path,
    )
    .await;
}

struct NestedService {
    root: PathBuf,
    read: bool,
    block: Block,
}
struct NestedSource {
    entry: FindEntry,
    level: u8,
    consumed: bool,
    read: bool,
    block: Block,
}
impl NestedService {
    fn source(&self, path: PathBuf, level: u8) -> NestedSource {
        NestedSource {
            entry: FindEntry {
                path,
                kind: if level == 2 {
                    EntryKind::File
                } else {
                    EntryKind::Directory
                },
                metadata: EntryMetadata {
                    size: (level == 2).then_some(6),
                    ..Default::default()
                },
                identity: TransferIdentity {
                    device: 1,
                    object: [level; 16],
                },
                revision: FindRevision([0; 6]),
            },
            level,
            consumed: false,
            read: self.read,
            block: self.block.clone(),
        }
    }
}
impl FindService for NestedService {
    fn open_find_source(
        &self,
        path: &Path,
        _: &Cancellation,
    ) -> Result<Box<dyn FindSource>, FsError> {
        assert_eq!(path, self.root);
        Ok(Box::new(self.source(path.to_owned(), 0)))
    }
}
impl FindSource for NestedSource {
    fn entry(&self) -> &FindEntry {
        &self.entry
    }
    fn revalidate(&self, _: &Cancellation) -> Result<(), FsError> {
        Ok(())
    }
    fn next_child(&mut self, cancel: &Cancellation) -> Result<Option<FindChild>, FsError> {
        if self.consumed {
            return Ok(None);
        }
        self.consumed = true;
        if self.level == 1 && !self.read {
            self.block.wait(cancel);
        }
        let service = NestedService {
            root: self.entry.path.clone(),
            read: self.read,
            block: self.block.clone(),
        };
        Ok(Some(FindChild::Entry(Box::new(service.source(
            self.entry.path.join(if self.level == 0 {
                "nested 文档"
            } else {
                "content.txt"
            }),
            self.level + 1,
        )))))
    }
    fn read_chunk(&mut self, buffer: &mut [u8], cancel: &Cancellation) -> Result<usize, FsError> {
        assert_eq!(self.level, 2);
        if self.consumed {
            return Ok(0);
        }
        self.consumed = true;
        if self.read {
            self.block.wait(cancel);
        }
        buffer[..6].copy_from_slice(b"needle");
        Ok(6)
    }
}
async fn nested_status(read: bool) {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().to_owned();
    let block = Block::default();
    let service = Arc::new(NestedService {
        root: root.clone(),
        read,
        block: block.clone(),
    });
    let mut request = FindRequest::new(FindSessionId(1), FindGeneration(1), vec![root.clone()]);
    request.content = Some(FindContentQuery {
        text: "needle".into(),
        case_sensitive: true,
        whole_words: false,
        regex: false,
        legacy_code_page: None,
    });
    scanning_line_while_blocked(service, &block, request, &root.join("nested 文档")).await;
}
#[tokio::test]
async fn current_directory_tracks_nested_enumeration_before_it_unblocks() {
    nested_status(false).await;
}
#[tokio::test]
async fn current_directory_tracks_parent_during_blocked_content_read() {
    nested_status(true).await;
}
