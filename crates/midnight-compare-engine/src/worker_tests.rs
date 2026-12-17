use super::*;
use midnight_core::{
    DirectoryIndex, Entry, EntryId, EntryKind, FileCompareSource, SelectionSnapshot,
};
use std::{path::PathBuf, sync::Arc, time::Duration};

#[cfg(unix)]
#[path = "worker_raw_unix_tests.rs"]
mod raw_unix;
#[cfg(windows)]
#[path = "worker_raw_windows_tests.rs"]
mod raw_windows;

fn counterpart(directory: &str, names: &[&str]) -> FileCompareSource {
    let entries: Arc<[Entry]> = names
        .iter()
        .enumerate()
        .map(|(id, name)| {
            Entry::new(
                EntryId(id as u64),
                PathBuf::from(directory).join(name),
                EntryKind::File,
            )
        })
        .collect::<Vec<_>>()
        .into();
    FileCompareSource::SameName {
        directory: directory.into(),
        view: Arc::new(DirectoryIndex::from_entries(&entries)),
        entries,
    }
}

#[test]
fn same_name_finds_exact_unicode_in_either_opposite_panel_without_changing_order() {
    let comparator_snapshot = midnight_core::FileComparatorSnapshot::default();
    let name = "Žluťoučký 世界 🐈.txt";
    for active in 0..2 {
        let mut sources = vec![
            counterpart("left", &["unrelated.txt", name]),
            counterpart("right", &[name, "different.txt"]),
        ];
        sources[active] = FileCompareSource::Focused(
            PathBuf::from(if active == 0 { "left" } else { "right" }).join(name),
        );
        let launch = FileCompareLaunch {
            sources,
            disabled_plugins: Arc::from([]),
            comparators: comparator_snapshot.preferences.clone(),
            comparator_policy: comparator_snapshot.id,
        };
        assert_eq!(
            resolve(&launch, &AtomicBool::new(false)).unwrap(),
            [
                PathBuf::from("left").join(name),
                PathBuf::from("right").join(name)
            ]
        );
    }
}

#[test]
fn same_name_uses_the_single_selected_file_and_its_captured_snapshot() {
    let comparator_snapshot = midnight_core::FileComparatorSnapshot::default();
    let entries: Arc<[Entry]> = vec![
        Entry::new(EntryId(40), "left/focused.txt".into(), EntryKind::File),
        Entry::new(EntryId(90), "left/selected.txt".into(), EntryKind::File),
    ]
    .into();
    let view = Arc::new(DirectoryIndex::from_entries(&entries));
    let selection = Arc::new(SelectionSnapshot::from_bits(view.clone(), vec![2]).unwrap());
    let launch = FileCompareLaunch {
        sources: vec![
            FileCompareSource::Selected {
                entries,
                view,
                selection,
            },
            counterpart("right", &["focused.txt", "selected.txt"]),
        ],
        disabled_plugins: Arc::from([]),
        comparators: comparator_snapshot.preferences.clone(),
        comparator_policy: comparator_snapshot.id,
    };
    assert_eq!(
        resolve(&launch, &AtomicBool::new(false)).unwrap(),
        [
            PathBuf::from("left/selected.txt"),
            PathBuf::from("right/selected.txt")
        ]
    );
    assert!(resolve(&launch, &AtomicBool::new(true)).is_err());
}

#[test]
fn same_name_rejects_missing_ambiguous_hidden_or_nonidentical_native_names() {
    let comparator_snapshot = midnight_core::FileComparatorSnapshot::default();
    for names in [
        vec!["different.txt"],
        vec!["same.txt", "same.txt"],
        vec!["SAME.TXT"],
    ] {
        let launch = FileCompareLaunch {
            sources: vec![
                FileCompareSource::Focused("left/same.txt".into()),
                counterpart("right", &names),
            ],
            disabled_plugins: Arc::from([]),
            comparators: comparator_snapshot.preferences.clone(),
            comparator_policy: comparator_snapshot.id,
        };
        assert!(resolve(&launch, &AtomicBool::new(false)).is_err());
    }
    let mut hidden = counterpart("right", &["same.txt"]);
    if let FileCompareSource::SameName { view, .. } = &mut hidden {
        *view = Arc::new(DirectoryIndex::default());
    }
    let launch = FileCompareLaunch {
        sources: vec![FileCompareSource::Focused("left/same.txt".into()), hidden],
        disabled_plugins: Arc::from([]),
        comparators: comparator_snapshot.preferences.clone(),
        comparator_policy: comparator_snapshot.id,
    };
    assert!(resolve(&launch, &AtomicBool::new(false)).is_err());
    let launch = FileCompareLaunch {
        sources: vec![
            FileCompareSource::Focused("left/é.txt".into()),
            counterpart("right", &["e\u{301}.txt"]),
        ],
        disabled_plugins: Arc::from([]),
        comparators: comparator_snapshot.preferences.clone(),
        comparator_policy: comparator_snapshot.id,
    };
    assert!(resolve(&launch, &AtomicBool::new(false)).is_err());
}

#[test]
fn same_name_rejects_nonfiles_and_mismatched_folder_or_index() {
    let comparator_snapshot = midnight_core::FileComparatorSnapshot::default();
    for kind in [EntryKind::Directory, EntryKind::Symlink, EntryKind::Other] {
        let mut source = counterpart("right", &["same.txt"]);
        if let FileCompareSource::SameName { entries, .. } = &mut source {
            Arc::make_mut(entries)[0].kind = kind;
        }
        let launch = FileCompareLaunch {
            sources: vec![FileCompareSource::Focused("left/same.txt".into()), source],
            disabled_plugins: Arc::from([]),
            comparators: comparator_snapshot.preferences.clone(),
            comparator_policy: comparator_snapshot.id,
        };
        assert!(resolve(&launch, &AtomicBool::new(false)).is_err());
    }
    for invalid_folder in [false, true] {
        let mut source = counterpart("right", &["same.txt"]);
        if let FileCompareSource::SameName {
            directory, view, ..
        } = &mut source
        {
            if invalid_folder {
                *directory = "elsewhere".into();
            } else {
                Arc::make_mut(view).by_path.clear();
            }
        }
        let launch = FileCompareLaunch {
            sources: vec![FileCompareSource::Focused("left/same.txt".into()), source],
            disabled_plugins: Arc::from([]),
            comparators: comparator_snapshot.preferences.clone(),
            comparator_policy: comparator_snapshot.id,
        };
        assert!(resolve(&launch, &AtomicBool::new(false)).is_err());
    }
}

#[test]
fn same_name_preserves_long_paths_and_ignores_display_labels() {
    let comparator_snapshot = midnight_core::FileComparatorSnapshot::default();
    let directory = format!("right/{}", "long-directory/".repeat(30));
    let mut source = counterpart(&directory, &["same.txt"]);
    if let FileCompareSource::SameName { entries, .. } = &mut source {
        Arc::make_mut(entries)[0].display_name = "different display caption".into();
    }
    let launch = FileCompareLaunch {
        sources: vec![FileCompareSource::Focused("left/same.txt".into()), source],
        disabled_plugins: Arc::from([]),
        comparators: comparator_snapshot.preferences.clone(),
        comparator_policy: comparator_snapshot.id,
    };
    assert_eq!(
        resolve(&launch, &AtomicBool::new(false)).unwrap()[1],
        PathBuf::from(directory).join("same.txt")
    );
}

#[test]
fn selected_pair_preserves_display_order_and_rejects_directories() {
    let comparator_snapshot = midnight_core::FileComparatorSnapshot::default();
    let entries: Arc<[Entry]> = vec![
        Entry::new(EntryId(0), PathBuf::from("z/český.txt"), EntryKind::File),
        Entry::new(EntryId(1), PathBuf::from("z/世界.txt"), EntryKind::File),
    ]
    .into();
    let view = Arc::new(DirectoryIndex::from_entries(&entries));
    let selection = Arc::new(SelectionSnapshot::from_bits(view.clone(), vec![3]).unwrap());
    let launch = FileCompareLaunch {
        sources: vec![FileCompareSource::Selected {
            entries: entries.clone(),
            view,
            selection,
        }],
        disabled_plugins: Arc::from([]),
        comparators: comparator_snapshot.preferences.clone(),
        comparator_policy: comparator_snapshot.id,
    };
    assert_eq!(
        resolve(&launch, &AtomicBool::new(false)).unwrap(),
        [entries[0].path.clone(), entries[1].path.clone()]
    );
    assert!(resolve(&launch, &AtomicBool::new(true)).is_err());
    let entries: Arc<[Entry]> = vec![Entry::new(
        EntryId(0),
        PathBuf::from("folder"),
        EntryKind::Directory,
    )]
    .into();
    let view = Arc::new(DirectoryIndex::from_entries(&entries));
    let selection = Arc::new(SelectionSnapshot::from_bits(view.clone(), vec![1]).unwrap());
    let launch = FileCompareLaunch {
        sources: vec![FileCompareSource::Selected {
            entries,
            view,
            selection,
        }],
        disabled_plugins: Arc::from([]),
        comparators: comparator_snapshot.preferences.clone(),
        comparator_policy: comparator_snapshot.id,
    };
    assert!(resolve(&launch, &AtomicBool::new(false)).is_err());
}

#[test]
fn service_reads_and_renders_real_unicode_sources_off_thread() {
    let comparator_snapshot = midnight_core::FileComparatorSnapshot::default();
    let directory = tempfile::tempdir().unwrap();
    let name = "Žluťoučký 世界 🐈.txt";
    let paths = [
        directory.path().join("left").join(name),
        directory.path().join("right").join(name),
    ];
    for path in &paths {
        std::fs::create_dir(path.parent().unwrap()).unwrap();
    }
    std::fs::write(&paths[0], "shared\nčeský 🐈 old\n").unwrap();
    std::fs::write(&paths[1], "shared\nčeský 🐈 new\n").unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (_owner, spawner) = crate::resident_test_support::workers();
    let service = crate::Service::new(runtime.handle().clone(), spawner);
    let session = service
        .open(
            FileCompareLaunch {
                sources: vec![
                    FileCompareSource::Focused(paths[0].clone()),
                    counterpart(paths[1].parent().unwrap().to_str().unwrap(), &[name]),
                ],
                disabled_plugins: Arc::from([]),
                comparators: comparator_snapshot.preferences.clone(),
                comparator_policy: comparator_snapshot.id,
            },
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
        .unwrap();
    let start = std::time::Instant::now();
    let mut last_status = None;
    loop {
        match session.mailbox.take() {
            Some(Output::Frame { frame, .. }) => {
                assert!(frame.accessible_text.contains("český 🐈"));
                assert!(
                    frame.accessible_text.contains("old") && frame.accessible_text.contains("new")
                );
                assert!(frame.status.contains("Difference 1 of 1"));
                assert_eq!(
                    frame.pixels.len(),
                    (frame.width * frame.height * 4) as usize
                );
                let (width, height, _) = frame.view_pixels();
                assert_eq!((width, height), (640, 200));
                assert!(!frame.image);
                break;
            }
            Some(Output::Status(error)) => {
                assert!(!error.contains("Cannot"), "{error}");
                last_status = Some(error);
            }
            Some(Output::ChooseFiles(choice)) => panic!("Unexpected file choice: {choice:?}"),
            Some(Output::ExternalStarted { .. }) => {
                panic!("Built-in fixture launched an external program")
            }
            None => {}
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "Comparison frame timed out after {:?}; last status: {last_status:?}",
            start.elapsed()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    session.close();
}

#[test]
fn unresolved_pair_keeps_session_available_for_manual_file_selection() {
    let comparator_snapshot = midnight_core::FileComparatorSnapshot::default();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (_owner, spawner) = crate::resident_test_support::workers();
    let service = crate::Service::new(runtime.handle().clone(), spawner);
    let session = service
        .open(
            FileCompareLaunch {
                sources: Vec::new(),
                disabled_plugins: Arc::from([]),
                comparators: comparator_snapshot.preferences.clone(),
                comparator_policy: comparator_snapshot.id,
            },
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
        .unwrap();
    // A missing pair must wait for the user instead of terminating its receiver.
    let start = std::time::Instant::now();
    loop {
        if let Some(Output::ChooseFiles(choice)) = session.mailbox.take() {
            assert!(choice.paths.iter().all(|path| path.as_os_str().is_empty()));
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "No file choice was offered"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        session.send(Input::Resize(
            ViewerGeometry {
                width: 640,
                height: 200,
                scale: 1.0
            },
            1,
        )),
        Ok(()),
        "Missing files should open the file chooser, not terminate the session"
    );
    session.close();
}

#[test]
fn root_same_name_uses_only_visible_native_aliases_and_preserves_opposite_file() {
    let comparator_snapshot = midnight_core::FileComparatorSnapshot::default();
    for visible in [false, true] {
        let FileCompareSource::SameName {
            directory,
            entries,
            view,
        } = counterpart("right", &["文档.txt", "other"])
        else {
            unreachable!()
        };
        let launch = FileCompareLaunch {
            disabled_plugins: Arc::from([]),
            comparators: comparator_snapshot.preferences.clone(),
            comparator_policy: comparator_snapshot.id,
            sources: vec![
                FileCompareSource::Focused("left/文档.txt".into()),
                FileCompareSource::RootSameName {
                    directory,
                    entries,
                    view,
                    visible: if visible {
                        Arc::from([EntryId(0)])
                    } else {
                        Arc::from([EntryId(1)])
                    },
                },
            ],
        };
        let result = resolve(&launch, &AtomicBool::new(false));
        if visible {
            assert_eq!(
                result.unwrap(),
                [
                    PathBuf::from("left/文档.txt"),
                    PathBuf::from("right/文档.txt")
                ]
            );
        } else {
            let choice = result.unwrap_err();
            assert_eq!(choice.paths[0], PathBuf::from("left/文档.txt"));
            assert!(choice.paths[1].as_os_str().is_empty());
        }
    }
}

/// A maximized window on a 4K or 5K display is painted at its own scale, so its text is
/// drawn one surface pixel per device pixel; only a larger content area is painted
/// smaller, reduced alike on both axes and in its scale.
#[test]
fn large_high_dpi_windows_are_painted_at_their_own_scale() {
    let geometry = |width, height, scale| ViewerGeometry {
        width,
        height,
        scale,
    };
    let parts = |geometry: ViewerGeometry| (geometry.width, geometry.height, geometry.scale);
    for (width, height) in [(3840, 2160), (5120, 2880), (8192, 2048)] {
        assert_eq!(
            parts(bounded(geometry(width, height, 2.0))),
            (width, height, 2.0)
        );
    }
    let reduced = bounded(geometry(7680, 4320, 2.0));
    assert!(u64::from(reduced.width) * u64::from(reduced.height) <= 16_777_216);
    assert!((reduced.scale / 2.0 - reduced.width as f32 / 7680.0).abs() < 0.001);
    assert!((reduced.scale / 2.0 - reduced.height as f32 / 4320.0).abs() < 0.001);
    let wide = bounded(geometry(10_000, 400, 1.0));
    assert_eq!((wide.width, wide.height), (8192, 327));
    assert!((wide.scale - 0.8192).abs() < 0.0001);
    assert_eq!(parts(bounded(geometry(0, 0, f32::NAN))), (2, 1, 1.0));
}
