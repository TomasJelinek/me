use super::*;
use crate::{Input, Output, Service, Session};
use midnight_core::{DirectoryIndex, Entry, EntryId, FsError, ViewerAppearance, ViewerGeometry};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

#[derive(Debug)]
struct MemberMount;

impl midnight_core::ArchiveMount for MemberMount {
    fn id(&self) -> u64 {
        7
    }
    fn validate(&self) -> Result<(), FsError> {
        Ok(())
    }
    fn list(&self, _: u64, _: &Cancellation) -> Result<Vec<midnight_core::ArchiveNode>, FsError> {
        panic!("comparison must use the captured listing")
    }
    fn read(
        &self,
        entry: u64,
        offset: u64,
        length: u32,
        _: &Cancellation,
    ) -> Result<Vec<u8>, FsError> {
        assert_eq!(entry, 22);
        let bytes = b"old member text\n";
        Ok(bytes[offset as usize..offset as usize + length as usize].to_vec())
    }
}

fn member() -> ArchiveCompareMember {
    ArchiveCompareMember {
        folder: ArchiveCompareFolder {
            mount: Arc::new(MemberMount),
            directory: 3,
            source_version: vec![11],
        },
        node: midnight_core::ArchiveNode {
            id: midnight_core::VirtualEntryId {
                mount: 7,
                entry: 22,
            },
            parent: 3,
            raw_name: Arc::from(b"real.txt".as_slice()),
            display_name: "Caption.txt".into(),
            kind: EntryKind::File,
            size: Some(16),
            readable: true,
            modified: None,
            access: Default::default(),
            unix_mode: None,
            windows_attributes: None,
        },
    }
}

#[test]
fn archive_decoder_uses_the_original_extension_even_with_an_opaque_stem() {
    let mut member = member();
    member.node.raw_name = Arc::from(b"caf\x82.png".as_slice());
    let input = FileInput::Archive(member);
    assert!(input.routing_name(false).as_os_str().is_empty());
    assert_eq!(input.routing_name(true).extension().unwrap(), "png");
}

#[test]
fn archive_counterpart_uses_raw_names_and_rejects_ambiguous_or_stale_member_ids() {
    let member = member();
    let source = FileCompareSource::Focused(PathBuf::from("test/real.txt"));
    for (id, parent, duplicate, ok) in [
        (7, 3, false, true),
        (9, 3, false, false),
        (7, 8, false, false),
        (7, 3, true, false),
    ] {
        let mut node = member.node.clone();
        node.id.mount = id;
        node.parent = parent;
        let mut entries = vec![Entry::from_archive(node.clone())];
        if duplicate {
            node.id.entry += 1;
            entries.push(Entry::from_archive(node));
        }
        let entries: Arc<[Entry]> = entries.into();
        let archive = FileCompareSource::ArchiveSameName {
            folder: member.folder.clone(),
            view: Arc::new(DirectoryIndex::from_entries(&entries)),
            entries,
            visible: None,
        };
        let (inputs, message) = resolve_inputs(
            &launch(vec![source.clone(), archive]),
            &AtomicBool::new(false),
        );
        assert_eq!(ok, message.is_none());
        if ok {
            assert!(
                matches!(&inputs[1], FileInput::Archive(found) if found.node.id == member.node.id)
            );
        }
    }
}

#[test]
fn archive_choice_preserves_original_member_on_native_retry_and_compares_its_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let native = directory.path().join("chosen.txt");
    std::fs::write(&native, "new native text\n").unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (_owner, spawner) = crate::resident_test_support::workers();
    let policy = crate::policy_test_support::FakePolicySource::new();
    let (snapshot, probe) = policy.publish(midnight_core::FileComparatorTarget::External(
        midnight_core::FileComparatorProgram {
            executable: directory.path().join("external-comparator"),
            arguments: vec!["{left}".into(), "{right}".into()],
            working_directory: None,
        },
    ));
    let service = Service::new(runtime.handle().clone(), spawner).with_comparator_policies(policy);
    let mut request = launch(vec![
        FileCompareSource::ArchiveMember(member()),
        FileCompareSource::Unspecified,
    ]);
    request.comparators = snapshot.preferences;
    request.comparator_policy = snapshot.id;
    let session = open(&service, request);
    let mut paths = choice(&session).paths;
    assert!(paths[0].display().to_string().contains("Caption.txt"));
    paths[1] = native.clone();
    session.send(Input::Compare(paths)).unwrap();
    match next_result(&session) {
        Output::Frame { frame, .. } => {
            assert!(frame.accessible_text.contains("old member text"));
            assert!(frame.accessible_text.contains("new native text"));
        }
        Output::ChooseFiles(choice) => panic!("unexpected prompt: {choice:?}"),
        _ => panic!("expected a built-in comparison"),
    }
    assert_eq!(
        *probe.seen.lock().unwrap(),
        vec![[PathBuf::from("real.txt"), native]]
    );
    session.close();
}

fn launch(sources: Vec<FileCompareSource>) -> FileCompareLaunch {
    let comparator_snapshot = midnight_core::FileComparatorSnapshot::default();
    FileCompareLaunch {
        sources,
        disabled_plugins: Arc::from([]),
        comparators: comparator_snapshot.preferences.clone(),
        comparator_policy: comparator_snapshot.id,
    }
}

fn open(service: &Service, launch: FileCompareLaunch) -> Session {
    service
        .open(
            launch,
            ViewerAppearance {
                family: "monospace".into(),
                font_size: 14.0,
                foreground: [255; 4],
                background: [30, 30, 30, 255],
                selection: [50, 80, 120, 255],
                selection_text: [0; 4],
                accent: [90, 150, 220, 255],
            },
            ViewerGeometry {
                width: 640,
                height: 200,
                scale: 1.0,
            },
        )
        .unwrap()
}

fn next_result(session: &Session) -> Output {
    let start = Instant::now();
    let mut last_status = None;
    loop {
        match session.mailbox.take() {
            Some(Output::Status(status)) => last_status = Some(status),
            None => {}
            Some(result) => return result,
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "No interactive result from comparator after {:?}; last status: {last_status:?}",
            start.elapsed()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn choice(session: &Session) -> FileChoice {
    match next_result(session) {
        Output::ChooseFiles(choice) => choice,
        _ => panic!("Expected an editable file choice"),
    }
}

#[test]
fn incomplete_pair_preserves_the_known_side_and_never_substitutes_an_opposite_cursor() {
    for active in 0..2 {
        let known = PathBuf::from("known/Žluťoučký 世界.txt");
        let mut sources = vec![FileCompareSource::Unspecified; 2];
        sources[active] = FileCompareSource::Focused(known.clone());
        let partial = resolve(&launch(sources), &AtomicBool::new(false)).unwrap_err();
        assert_eq!(partial.paths[active], known);
        assert!(partial.paths[1 - active].as_os_str().is_empty());
    }
}

#[test]
fn missing_same_name_preserves_selected_source_but_does_not_pick_a_different_file() {
    let directory = PathBuf::from("opposite");
    let entries: Arc<[Entry]> = vec![Entry::new(
        EntryId(0),
        directory.join("unrelated.txt"),
        EntryKind::File,
    )]
    .into();
    let partial = resolve(
        &launch(vec![
            FileCompareSource::SameName {
                directory,
                view: Arc::new(DirectoryIndex::from_entries(&entries)),
                entries,
            },
            FileCompareSource::Focused("active/chosen.txt".into()),
        ]),
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(partial.paths[0].as_os_str().is_empty());
    assert_eq!(partial.paths[1], PathBuf::from("active/chosen.txt"));
    assert!(partial.message.contains("same-name"));
}

/// A listing and its index in another (the panel's) order.
fn listing(directory: &str, names: &[(&str, EntryKind)], order: &[usize]) -> FileCompareSource {
    let entries: Arc<[Entry]> = names
        .iter()
        .enumerate()
        .map(|(id, (name, kind))| {
            Entry::new(EntryId(id as u64), Path::new(directory).join(name), *kind)
        })
        .collect();
    let shown: Vec<Entry> = order.iter().map(|index| entries[*index].clone()).collect();
    FileCompareSource::SameName {
        directory: directory.into(),
        view: Arc::new(DirectoryIndex::from_entries(&shown)),
        entries,
    }
}

fn listed(source: FileCompareSource, focused: &str) -> FileCompareSource {
    let FileCompareSource::SameName { entries, view, .. } = source else {
        unreachable!()
    };
    FileCompareSource::Listed {
        path: focused.into(),
        entries,
        view,
    }
}

/// The comparator steps through the listing it was opened from in the panel's order,
/// wrapping as the viewer does, and skips files without an ordinary same-name file in
/// the other panel; the pair keeps the panels' A/B sides.
#[test]
fn steps_visit_the_listed_files_that_have_a_same_name_file_in_panel_order() {
    use EntryKind::{Directory, File};
    let opposite = listing(
        "opposite",
        &[("a", File), ("c", Directory), ("d", File), ("hidden", File)],
        &[0, 1, 2],
    );
    // The panel shows d, a, the folder e, b, c.
    let active = listing(
        "active",
        &[
            ("a", File),
            ("b", File),
            ("c", File),
            ("d", File),
            ("e", Directory),
        ],
        &[3, 0, 4, 1, 2],
    );
    let opened = launch(vec![opposite.clone(), listed(active.clone(), "active/b")]);
    let cancel = AtomicBool::new(false);
    let steps = Steps::new(&opened, &cancel).unwrap().unwrap();
    let pair = |name: &str| {
        Some([
            PathBuf::from("opposite").join(name),
            PathBuf::from("active").join(name),
        ])
    };
    let from = |name: &str| steps.adjacent(&pair(name).unwrap(), &cancel).unwrap();
    // After b: c has only a folder opposite, so the next is d, around the end.
    assert_eq!(
        from("b"),
        AdjacentPairs {
            listed: true,
            previous: pair("a"),
            next: pair("d")
        }
    );
    assert_eq!(
        from("d"),
        AdjacentPairs {
            listed: true,
            previous: pair("a"),
            next: pair("a")
        }
    );
    assert_eq!(
        from("a"),
        AdjacentPairs {
            listed: true,
            previous: pair("d"),
            next: pair("d")
        }
    );
    // A typed or browsed file is not in the listing.
    let typed = [PathBuf::from("opposite/a"), PathBuf::from("elsewhere/a")];
    assert_eq!(
        steps.adjacent(&typed, &cancel).unwrap(),
        AdjacentPairs::default()
    );
    // The listing on side A pairs the same way, the other way round.
    let opened = launch(vec![listed(active.clone(), "active/b"), opposite.clone()]);
    let steps = Steps::new(&opened, &cancel).unwrap().unwrap();
    let swapped = |name: &str| pair(name).map(|[a, b]| [b, a]);
    assert_eq!(
        steps.adjacent(&swapped("b").unwrap(), &cancel).unwrap(),
        AdjacentPairs {
            listed: true,
            previous: swapped("a"),
            next: swapped("d")
        }
    );
    // Only one file with a counterpart: nothing to step to.
    let alone = launch(vec![
        listed(listing("active", &[("a", File)], &[0]), "active/a"),
        listing("opposite", &[("a", File)], &[0]),
    ]);
    let steps = Steps::new(&alone, &cancel).unwrap().unwrap();
    let paths = [PathBuf::from("active/a"), PathBuf::from("opposite/a")];
    assert_eq!(
        steps.adjacent(&paths, &cancel).unwrap(),
        AdjacentPairs {
            listed: true,
            ..AdjacentPairs::default()
        }
    );
    // A focused file without its listing, or two selected files, do not step.
    for sources in [
        vec![
            FileCompareSource::Focused("active/b".into()),
            opposite.clone(),
        ],
        vec![listed(active, "active/b")],
    ] {
        assert!(Steps::new(&launch(sources), &cancel).unwrap().is_none());
    }
}

#[test]
fn manual_choice_retries_invalid_paths_and_compares_real_unicode_files_without_modifying_them() {
    let directory = tempfile::tempdir().unwrap();
    let paths = [
        directory.path().join("Žluťoučký.txt"),
        directory.path().join("世界.txt"),
    ];
    let bytes = ["old 🐈\n", "new 🐈\n"];
    for side in 0..2 {
        std::fs::write(&paths[side], bytes[side]).unwrap();
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (_owner, spawner) = crate::resident_test_support::workers();
    let service = Service::new(runtime.handle().clone(), spawner);
    let session = open(
        &service,
        launch(vec![
            FileCompareSource::Focused(paths[0].clone()),
            FileCompareSource::Unspecified,
        ]),
    );
    assert_eq!(choice(&session).paths, [paths[0].clone(), PathBuf::new()]);
    for invalid in [
        PathBuf::new(),
        PathBuf::from("relative.txt"),
        directory.path().to_owned(),
        directory.path().join("missing"),
    ] {
        let requested = [paths[0].clone(), invalid];
        session.send(Input::Compare(requested.clone())).unwrap();
        let rejected = choice(&session);
        assert_eq!(rejected.paths, requested);
        assert!(rejected.message.contains("File B"), "{}", rejected.message);
    }
    session
        .send(Input::Resize(
            ViewerGeometry {
                width: 360,
                height: 160,
                scale: 1.0,
            },
            42,
        ))
        .unwrap();
    let appearance_revision = session
        .restore_palette(&crate::appearance_tests::changed())
        .unwrap();
    session.send(Input::Compare(paths.clone())).unwrap();
    let (frame, names) = match next_result(&session) {
        Output::Frame {
            frame,
            names,
            appearance_revision: painted_revision,
        } => {
            assert_eq!(painted_revision, appearance_revision);
            assert!(
                frame
                    .pixels
                    .as_chunks::<4>()
                    .0
                    .contains(&[12, 82, 162, 255])
            );
            (frame, names)
        }
        Output::ChooseFiles(choice) => panic!("Expected text comparison: {choice:?}"),
        Output::Status(status) => panic!("Expected text comparison: {status}"),
        Output::ExternalStarted { .. } => panic!("Built-in fixture launched an external program"),
    };
    assert!(frame.accessible_text.contains("old 🐈") && frame.accessible_text.contains("new 🐈"));
    // The view at the requested geometry; the surface holds content painted around it.
    let (width, height, _) = frame.view_pixels();
    assert_eq!((width, height, frame.geometry_revision), (360, 160, 42));
    assert_eq!(
        names,
        paths.each_ref().map(|path| path.display().to_string())
    );
    session.close();
    for side in 0..2 {
        assert_eq!(std::fs::read(&paths[side]).unwrap(), bytes[side].as_bytes());
    }
}

#[test]
fn palette_update_in_the_chooser_replays_neither_browse_nor_chooser_output() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (calls, called) = mpsc::channel();
    let (done, _finished) = mpsc::channel();
    let (_owner, spawner) = crate::resident_test_support::workers();
    let service =
        Service::new(runtime.handle().clone(), spawner).with_path_picker(Arc::new(FakePicker {
            calls,
            done,
            result: None,
            wait_for_cancel: false,
        }));
    let session = open(&service, launch(Vec::new()));
    let draft = choice(&session).paths;
    assert!(
        session
            .send(Input::Browse {
                side: 0,
                paths: draft.clone(),
                owner: PathPickerOwner::None,
            })
            .is_ok()
    );
    assert_eq!(choice(&session).paths, draft);
    let (_, picker_thread) = called.recv_timeout(Duration::from_secs(5)).unwrap();

    assert_eq!(
        session
            .restore_palette(&crate::appearance_tests::changed())
            .unwrap(),
        1
    );
    let (entered, reached) = mpsc::sync_channel(1);
    assert!(session.send(Input::ChooserBarrier(entered)).is_ok());
    assert_eq!(
        reached.recv_timeout(Duration::from_secs(5)).unwrap(),
        picker_thread
    );
    assert!(
        session.mailbox.take().is_none(),
        "palette update replayed the chooser"
    );
    assert!(matches!(called.try_recv(), Err(mpsc::TryRecvError::Empty)));
}

struct FakePicker {
    calls: mpsc::Sender<(PathPickerRequest, std::thread::ThreadId)>,
    result: Option<PathBuf>,
    wait_for_cancel: bool,
    done: mpsc::Sender<()>,
}
impl PathPickerService for FakePicker {
    fn pick_path(
        &self,
        request: &PathPickerRequest,
        cancel: &Cancellation,
    ) -> Result<Option<PathBuf>, FsError> {
        self.calls
            .send((request.clone(), std::thread::current().id()))
            .unwrap();
        if self.wait_for_cancel {
            let start = Instant::now();
            while !cancel.is_cancelled() {
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "Closing comparator did not cancel picker"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        self.done.send(()).unwrap();
        Ok(self.result.clone())
    }
}

#[test]
fn browse_is_off_thread_preserves_other_side_and_cancelled_browse_keeps_fields() {
    let directory = tempfile::tempdir().unwrap();
    let paths = [
        directory.path().join("α.txt"),
        directory.path().join("β.txt"),
    ];
    for side in 0..2 {
        for result in [None, Some(directory.path().join("picked 世界.txt"))] {
            let (calls, called) = mpsc::channel();
            let (done, finished) = mpsc::channel();
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let (_owner, spawner) = crate::resident_test_support::workers();
            let service = Service::new(runtime.handle().clone(), spawner).with_path_picker(
                Arc::new(FakePicker {
                    calls,
                    done,
                    result: result.clone(),
                    wait_for_cancel: false,
                }),
            );
            let session = open(&service, launch(Vec::new()));
            choice(&session);
            let owner = PathPickerOwner::X11(123);
            session
                .send(Input::Browse {
                    side,
                    paths: paths.clone(),
                    owner,
                })
                .unwrap();
            let chosen = choice(&session);
            let (request, thread) = called.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_ne!(thread, std::thread::current().id());
            assert_eq!(request.owner, owner);
            assert_eq!(request.kind, PathPickerKind::File);
            assert_eq!(request.initial_name.as_deref(), paths[side].file_name());
            assert_eq!(request.initial_directory.as_deref(), Some(directory.path()));
            assert_eq!(chosen.paths[1 - side], paths[1 - side]);
            assert_eq!(
                chosen.paths[side],
                result.unwrap_or_else(|| paths[side].clone())
            );
            assert!(chosen.message.is_empty());
            finished.recv_timeout(Duration::from_secs(2)).unwrap();
            session.close();
        }
    }
}

#[test]
fn closing_comparator_cancels_a_running_native_picker() {
    let (calls, called) = mpsc::channel();
    let (done, finished) = mpsc::channel();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (_owner, spawner) = crate::resident_test_support::workers();
    let service =
        Service::new(runtime.handle().clone(), spawner).with_path_picker(Arc::new(FakePicker {
            calls,
            done,
            result: None,
            wait_for_cancel: true,
        }));
    let session = open(&service, launch(Vec::new()));
    choice(&session);
    session
        .send(Input::Browse {
            side: 0,
            paths: Default::default(),
            owner: PathPickerOwner::None,
        })
        .unwrap();
    called.recv_timeout(Duration::from_secs(2)).unwrap();
    session.close();
    finished.recv_timeout(Duration::from_secs(2)).unwrap();
}

#[test]
fn unavailable_picker_and_malformed_picker_result_remain_recoverable() {
    let paths = [PathBuf::from("keep A"), PathBuf::from("keep B")];
    let no_service = Picker {
        service: None,
        cancel: Cancellation::default(),
    };
    let failure = no_service.browse(0, paths.clone(), PathPickerOwner::None);
    assert_eq!(failure.paths, paths);
    assert!(!failure.message.is_empty());
    let (calls, _called) = mpsc::channel();
    let (done, _finished) = mpsc::channel();
    let picker = Picker {
        service: Some(Arc::new(FakePicker {
            calls,
            done,
            result: Some("relative".into()),
            wait_for_cancel: false,
        })),
        cancel: Cancellation::default(),
    };
    for side in [0, 1, usize::MAX] {
        let failure = picker.browse(side, paths.clone(), PathPickerOwner::None);
        assert_eq!(failure.paths, paths);
        assert!(!failure.message.is_empty());
    }
}

/// What stepping costs in a large folder: preparing the steps once per window and the
/// adjacent pairs of each compared pair, with 100,000 files on each side.
/// `cargo test -p midnight-compare-engine --lib measure_steps_in_a_large_folder -- --ignored --nocapture`
#[test]
#[ignore = "measurement: prints timings"]
fn measure_steps_in_a_large_folder() {
    const FILES: usize = 100_000;
    let names: Vec<String> = (0..FILES)
        .map(|index| format!("file {index:06}.txt"))
        .collect();
    let kinds: Vec<(&str, EntryKind)> = names
        .iter()
        .map(|name| (name.as_str(), EntryKind::File))
        .collect();
    let order: Vec<usize> = (0..FILES).rev().collect();
    let opposite = listing("opposite", &kinds, &order);
    let focused = format!("active/{}", names[FILES / 2]);
    let opened = launch(vec![
        opposite,
        listed(listing("active", &kinds, &order), &focused),
    ]);
    let cancel = AtomicBool::new(false);
    for _ in 0..3 {
        let started = Instant::now();
        let steps = Steps::new(&opened, &cancel).unwrap().unwrap();
        let prepared = started.elapsed();
        // The listing's own spelling, as a pair from a panel or a step has.
        let paths = [
            PathBuf::from("opposite").join(&names[FILES / 2]),
            PathBuf::from("active").join(&names[FILES / 2]),
        ];
        let started = Instant::now();
        let adjacent = steps.adjacent(&paths, &cancel).unwrap();
        println!(
            "steps prepared in {prepared:?}, adjacent pairs in {:?}",
            started.elapsed()
        );
        assert!(adjacent.next.is_some() && adjacent.previous.is_some());
    }
}
