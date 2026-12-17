#[path = "support/window_input.rs"]
mod input;
use crate::support::modeless;
use midnight_core::*;
use midnight_ui::{ChecksumDraft, ChecksumWindow, MainWindow, Presenter};
use modeless::{Windows, click, draw};
use slint::{
    ComponentHandle,
    platform::{Key, WindowAdapter, WindowEvent},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

/// A run's rows from these chunks.
fn rows_of<const N: usize>(chunks: [Arc<ChecksumChunk>; N]) -> ChecksumRows {
    let mut rows = ChecksumRows::default();
    for chunk in chunks {
        rows.push(chunk);
    }
    rows
}

#[test]
fn checksum_window_offers_file_verification_and_browse() {
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(Windows(windows.clone()))).unwrap();
    let window = ChecksumWindow::new().unwrap();
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    draw(&native, 1000, 620, "checksum-verify-page");
    click(&native, "Verify");
    draw(&native, 1000, 620, "checksum-verify-input");
    assert_eq!(window.get_page(), 1);
    assert!(
        modeless::accessible_item(
            &native,
            i_slint_core::items::AccessibleRole::Button,
            "Browse checksum file",
        )
        .is_some()
    );
    window.hide().unwrap();
}

#[test]
fn empty_panel_can_choose_manifest_then_explicitly_start_verification() {
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(Windows(windows.clone()))).unwrap();
    let main = MainWindow::new().unwrap();
    let root = std::env::temp_dir();
    let state = Rc::new(RefCell::new(Presenter::new(root.clone(), root.clone())));
    let commands = Rc::new(RefCell::new(Vec::new()));
    midnight_ui::install(
        &main,
        state.clone(),
        Rc::new({
            let commands = commands.clone();
            move |command| {
                commands.borrow_mut().push(command);
                true
            }
        }),
    );
    main.show().unwrap();
    midnight_ui::refresh(&main, &state.borrow());
    main.invoke_calculate_checksums(0);
    assert_eq!(windows.borrow().len(), 2);
    let native = windows.borrow()[1].clone();
    // The shown folder is the Calculate target; Verify is the other page.
    draw(&native, 1000, 620, "checksum-calculate-empty-panel");
    click(&native, "Verify");
    draw(&native, 1000, 620, "checksum-verify-empty-panel");
    click(&native, "Browse checksum file");
    let request = commands
        .borrow()
        .iter()
        .find_map(|command| match command {
            Command::PickPath { request, input } if input.kind == PathPickerKind::ChecksumOpen => {
                Some(*request)
            }
            _ => None,
        })
        .unwrap();
    assert!(
        !commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::VerifyChecksumManifest(_)))
    );
    let manifest = root.join("checksums 日本語.sfv");
    state.borrow_mut().apply(Event::PathPicked {
        request,
        result: Ok(Some(manifest.clone())),
    });
    midnight_ui::refresh(&main, &state.borrow());
    draw(&native, 1000, 620, "checksum-verify-picked");
    // The page tab and the page's own button are both "Verify"; the button comes last.
    let start = modeless::accessible_items(
        &native,
        i_slint_core::items::AccessibleRole::Button,
        "Verify",
    )
    .into_iter()
    .last()
    .expect("the Verify button");
    modeless::click_item(&native, &start, "Verify");
    let verify = commands
        .borrow()
        .iter()
        .find_map(|command| match command {
            Command::VerifyChecksumManifest(request) => Some(request.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(verify.manifest, manifest);
    assert_eq!(verify.generation, ChecksumGeneration(1));
    state
        .borrow_mut()
        .apply(Event::Checksum(Box::new(ChecksumEvent {
            job: verify.job,
            generation: verify.generation,
            update: ChecksumUpdate::Verifying(ChecksumAlgorithm::Crc32),
        })));
    midnight_ui::refresh(&main, &state.borrow());
    draw(&native, 1000, 620, "checksum-verify-running");
    // Completed row states, not the presence of a digest, determine the result icon.
    let cases = [
        (ChecksumRowState::Verified, "Passed"),
        (ChecksumRowState::Mismatch, "Failed"),
        (ChecksumRowState::Missing, "Failed"),
        (ChecksumRowState::SourceChanged, "Failed"),
        (ChecksumRowState::ReadError, "Failed"),
        (ChecksumRowState::Calculated, ""),
        (ChecksumRowState::Skipped, ""),
        (ChecksumRowState::Cancelled, ""),
    ];
    let retention = ChecksumRetention::new(());
    let rows = cases
        .iter()
        .enumerate()
        .map(|(index, (status, _))| ChecksumRow {
            id: ChecksumRowId(index as u64 + 1),
            name: std::path::Path::new(&format!("{status:?}.txt")).into(),
            identity: None,
            kind: Some(EntryKind::File),
            state: *status,
            bytes_read: 3,
            digests: ChecksumDigests::default(),
            error: None,
        })
        .collect::<Vec<_>>();
    let chunk = Arc::new(ChecksumChunk {
        base: root.as_path().into(),
        rows: rows.into_boxed_slice(),
        retention: retention.clone(),
    });
    state
        .borrow_mut()
        .apply(Event::Checksum(Box::new(ChecksumEvent {
            job: verify.job,
            generation: verify.generation,
            update: ChecksumUpdate::Batch(chunk.clone()),
        })));
    midnight_ui::refresh(&main, &state.borrow());
    draw(&native, 1000, 620, "checksum-verification-icons");
    for (status, expected) in cases {
        for label in ["Passed", "Failed"] {
            assert_eq!(
                modeless::accessible_item(
                    &native,
                    i_slint_core::items::AccessibleRole::Image,
                    &format!("{label}: {status:?}.txt"),
                )
                .is_some(),
                label == expected,
                "Wrong {label} indicator for {status:?}"
            );
        }
    }
    // The verification finishes. Enter in its results verifies the same checksum file
    // again: it never calculates the captured folder in their place.
    state
        .borrow_mut()
        .apply(Event::Checksum(Box::new(ChecksumEvent {
            job: verify.job,
            generation: verify.generation,
            update: ChecksumUpdate::Finished(Arc::new(ChecksumRun {
                job: verify.job,
                generation: verify.generation,
                algorithms: ChecksumAlgorithms::new(&[ChecksumAlgorithm::Crc32]).unwrap(),
                captured_roots: vec![manifest.clone()].into(),
                rows: rows_of([chunk]),
                summary: ChecksumSummary {
                    completion: ChecksumCompletion::CompletedWithErrors,
                    progress: ChecksumProgress {
                        verified: 1,
                        mismatched: 1,
                        missing: 1,
                        ..Default::default()
                    },
                    diagnostics: vec![],
                },
                retention,
            })),
        })));
    midnight_ui::refresh(&main, &state.borrow());
    draw(&native, 1000, 620, "checksum-verification-finished");
    native.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Return.into(),
    });
    let verifications: Vec<_> = commands
        .borrow()
        .iter()
        .filter_map(|command| match command {
            Command::VerifyChecksumManifest(request) => {
                Some((request.manifest.clone(), request.generation))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        verifications,
        [
            (manifest.clone(), ChecksumGeneration(1)),
            (manifest.clone(), ChecksumGeneration(2))
        ],
        "Enter verifies the same checksum file again"
    );
    assert!(
        !commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::StartSelectedChecksums(_))),
        "Enter never calculates in place of a verification's results"
    );
    midnight_ui::refresh(&main, &state.borrow());
    draw(&native, 1000, 620, "checksum-verifying-again");
    click(&native, "Stop");
    assert!(commands.borrow().iter().any(|command| matches!(command,
        Command::CancelChecksums { job, generation }
            if *job == verify.job && *generation == ChecksumGeneration(2))));
    native.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    assert!(!native.window().is_visible());
    main.hide().unwrap();
    state.borrow_mut().retire_all();
}

#[test]
fn checksum_rows_support_accessible_selection_and_algorithm_context_copy() {
    use i_slint_core::{accessibility::AccessibilityAction, items::AccessibleRole};
    use midnight_ui::ChecksumDisplayRow;
    use slint::platform::PointerEventButton;

    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(Windows(windows.clone()))).unwrap();
    let window = ChecksumWindow::new().unwrap();
    window.invoke_apply_preferences(1, 0, "".into(), 11, 15);
    window.set_draft(ChecksumDraft {
        sha256: true,
        sha512: true,
        md5: true,
        sha1: true,
        crc32: true,
        recursive: false,
    });
    window.set_generation_token("7".into());
    window.set_output_available(Rc::new(slint::VecModel::from(vec![true; 5])).into());
    window.set_rows(
        Rc::new(slint::VecModel::from(vec![ChecksumDisplayRow {
            token: "7:1".into(),
            name: "日本語.bin".into(),
            path: "fixture".into(),
            status: "Calculated".into(),
            bytes: "3 B".into(),
            digests: "hashes".into(),
            sha256: "42".repeat(32).into(),
            sha512: "43".repeat(64).into(),
            md5: "44".repeat(16).into(),
            sha1: "45".repeat(20).into(),
            crc32: "46".repeat(4).into(),
            calculated: true,
            verified: false,
            error: false,
            current: false,
            selected: false,
        }]))
        .into(),
    );
    let copies = Rc::new(RefCell::new(Vec::new()));
    window.on_copy_result({
        let copies = copies.clone();
        move |token, algorithm, whole, selection| {
            copies
                .borrow_mut()
                .push((token, algorithm, whole, selection))
        }
    });
    let picks = Rc::new(RefCell::new(Vec::new()));
    window.on_pick_row({
        let picks = picks.clone();
        move |row, control, shift| picks.borrow_mut().push((row, control, shift))
    });
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    draw(&native, 860, 620, "checksum-columns");
    let row = modeless::accessible_item(
        &native,
        AccessibleRole::ListItem,
        "日本語.bin · fixture · 3 B · Calculated · hashes",
    )
    .unwrap();
    // The default action selects the row alone, as a click does.
    row.accessible_action(&AccessibilityAction::Default);
    assert_eq!(*picks.borrow(), [(0, false, false)]);
    // Pointer is in the filename cell even when the table extends past the viewport.
    let rect = row.geometry();
    let origin = row.map_to_native_window(rect.origin);
    let position = slint::LogicalPosition::new(origin.x + 16.0, origin.y + 10.0);
    for (index, label) in ["SHA-256", "SHA-512", "MD5", "SHA-1", "CRC32", "full row"]
        .iter()
        .enumerate()
    {
        native.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Right,
        });
        native
            .window()
            .dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Right,
            });
        draw(&native, 860, 620, "checksum-context");
        click(&native, &format!("Copy {label}"));
        // The row is not selected: the menu acts on it alone.
        assert_eq!(
            copies.borrow().last().cloned(),
            Some((
                "7:1".into(),
                if index == 5 { 0 } else { index as i32 },
                index == 5,
                false
            ))
        );
    }
    // An open menu must disappear on generation changes, not redirect to new rows.
    native.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Right,
    });
    native
        .window()
        .dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Right,
        });
    window.set_generation_token("8".into());
    draw(&native, 860, 620, "checksum-new-generation");
    assert!(
        modeless::accessible_popup_item(&native, AccessibleRole::Button, "Copy SHA-256").is_none()
    );
    assert_eq!(copies.borrow().len(), 6);
    window.hide().unwrap();
}

#[test]
fn checksum_window_captures_selection_streams_and_closes_without_blocking_main() {
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(Windows(windows.clone()))).unwrap();
    let main = MainWindow::new().unwrap();
    let root = std::env::temp_dir();
    let state = Rc::new(RefCell::new(Presenter::new(root.clone(), root.clone())));
    let commands = Rc::new(RefCell::new(Vec::new()));
    let accepting = Rc::new(Cell::new(true));
    midnight_ui::install(
        &main,
        state.clone(),
        Rc::new({
            let commands = commands.clone();
            let accepting = accepting.clone();
            move |command| {
                if !accepting.get() {
                    return false;
                }
                commands.borrow_mut().push(command);
                true
            }
        }),
    );
    let navigation = commands
        .borrow()
        .iter()
        .find_map(|c| match c {
            Command::Navigate {
                pane: PaneId::Left,
                navigation,
                ..
            } => Some(*navigation),
            _ => None,
        })
        .unwrap();
    let path = root.join("Žluťoučký 日本語.txt");
    let entries: Arc<[Entry]> = vec![Entry::new(EntryId(1), path.clone(), EntryKind::File)].into();
    state.borrow_mut().apply(Event::ListingFinished {
        pane: PaneId::Left,
        navigation,
        index: Arc::new(DirectoryIndex::from_entries(&entries)),
        entries,
    });
    state
        .borrow_mut()
        .apply(Event::PreferencesLoaded(Ok(Box::new(
            midnight_core::AcceptedPreferences {
                preferences: UserPreferences {
                    checksum_algorithms: ChecksumAlgorithms::new(&[
                        ChecksumAlgorithm::Md5,
                        ChecksumAlgorithm::Sha256,
                    ])
                    .unwrap(),
                    ..Default::default()
                },
                comparators: midnight_core::FileComparatorSnapshot::default(),
            },
        ))));
    main.show().unwrap();
    midnight_ui::refresh(&main, &state.borrow());
    draw(&windows.borrow()[0], 1000, 700, "checksum-main");
    main.invoke_row_click(0, 1, false, false); // First non-parent entry.
    main.invoke_calculate_checksums(0);
    assert_eq!(
        windows.borrow().len(),
        2,
        "Checksums need an independent native window"
    );
    // Opening calculates nothing; the user presses Calculate in the new window.
    let child = windows.borrow()[1].clone();
    draw(&child, 1000, 620, "checksum-before-calculate");
    let calculate = modeless::accessible_items(
        &child,
        i_slint_core::items::AccessibleRole::Button,
        "Calculate",
    );
    modeless::click_item(&child, calculate.last().unwrap(), "Calculate");
    let request = commands
        .borrow()
        .iter()
        .find_map(|c| match c {
            Command::StartSelectedChecksums(r) => Some(r.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(request.files.fallback, Some(path.clone()));
    assert!(!request.recursive);
    // The MD5 + SHA-256 set saved by an earlier version is not the window's default.
    assert_eq!(request.algorithms, ChecksumAlgorithms::default());
    let retention = ChecksumRetention::new(());
    let chunk = Arc::new(ChecksumChunk {
        base: root.as_path().into(),
        rows: vec![ChecksumRow {
            id: ChecksumRowId(1),
            name: std::path::Path::new(path.file_name().unwrap()).into(),
            identity: None,
            kind: Some(EntryKind::File),
            state: ChecksumRowState::Calculated,
            bytes_read: 3,
            digests: ChecksumDigests::new(&[
                (ChecksumAlgorithm::Sha256, &[0x42; 32]),
                (ChecksumAlgorithm::Md5, &[0x43; 16]),
            ])
            .unwrap(),
            error: None,
        }]
        .into_boxed_slice(),
        retention: retention.clone(),
    });
    // The run lists its files first: the file being read shows its share, the
    // others wait, and the progress line counts files and bytes.
    let other = root.join("další 文档.txt");
    for update in [
        ChecksumUpdate::Planned(Arc::new(ChecksumPlanned {
            base: root.as_path().into(),
            files: vec![
                ChecksumPlannedFile {
                    name: std::path::Path::new(path.file_name().unwrap()).into(),
                    size: Some(3),
                },
                ChecksumPlannedFile {
                    name: std::path::Path::new(other.file_name().unwrap()).into(),
                    size: Some(5),
                },
            ]
            .into_boxed_slice(),
        })),
        ChecksumUpdate::Progress(ChecksumProgress {
            planned: 2,
            planned_bytes: 8,
            bytes_read: 1,
            current: Some(path.clone()),
            current_read: 1,
            current_size: Some(3),
            ..Default::default()
        }),
    ] {
        state
            .borrow_mut()
            .apply(Event::Checksum(Box::new(ChecksumEvent {
                job: request.job,
                generation: request.generation,
                update,
            })));
    }
    midnight_ui::refresh(&main, &state.borrow());
    let native = windows.borrow()[1].clone();
    draw(&native, 860, 620, "checksum-listed");
    let labels = row_labels(&native);
    assert_eq!(labels.len(), 2, "{labels:?}");
    assert!(labels[0].contains("Reading · 33 %"), "{labels:?}");
    assert!(labels[1].contains("Waiting"), "{labels:?}");
    assert!(
        modeless::accessible_item(
            &native,
            i_slint_core::items::AccessibleRole::Text,
            "Calculating… · 0 of 2 files · 1 of 8 B read"
        )
        .is_some()
    );
    state
        .borrow_mut()
        .apply(Event::Checksum(Box::new(ChecksumEvent {
            job: request.job,
            generation: request.generation,
            update: ChecksumUpdate::Batch(chunk.clone()),
        })));
    midnight_ui::refresh(&main, &state.borrow());
    draw(&native, 860, 620, "checksum-running");
    // The finished file's row takes its place; the other file still waits.
    let labels = row_labels(&native);
    assert!(labels[0].contains("Calculated"), "{labels:?}");
    assert!(labels[1].contains("Waiting"), "{labels:?}");
    click(&native, "Stop");
    assert!(
        commands
            .borrow()
            .iter()
            .any(|c| matches!(c, Command::CancelChecksums { job, .. } if *job == request.job))
    );
    let completed = Arc::new(ChecksumRun {
        job: request.job,
        generation: request.generation,
        algorithms: request.algorithms,
        captured_roots: vec![root.clone()].into(),
        rows: rows_of([chunk]),
        summary: ChecksumSummary {
            completion: ChecksumCompletion::Completed,
            progress: ChecksumProgress {
                discovered: 1,
                calculated: 1,
                bytes_read: 3,
                ..Default::default()
            },
            diagnostics: vec![],
        },
        retention,
    });
    state
        .borrow_mut()
        .apply(Event::Checksum(Box::new(ChecksumEvent {
            job: request.job,
            generation: request.generation,
            update: ChecksumUpdate::Finished(completed.clone()),
        })));
    midnight_ui::refresh(&main, &state.borrow());
    draw(&native, 1000, 620, "checksum-default-format");
    let pick_request = || {
        commands
            .borrow()
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::PickPath { request, input } => {
                    assert_eq!(
                        input.kind,
                        PathPickerKind::ChecksumSave(ChecksumAlgorithm::Sha256)
                    );
                    assert_eq!(input.initial_directory.as_ref(), Some(&root));
                    Some(*request)
                }
                _ => None,
            })
            .unwrap()
    };
    click(&native, "Save manifest…");
    state.borrow_mut().apply(Event::PathPicked {
        request: pick_request(),
        result: Ok(None),
    });
    midnight_ui::refresh(&main, &state.borrow());
    draw(&native, 1000, 620, "checksum-save-cancelled");
    assert!(
        !commands
            .borrow()
            .iter()
            .any(|command| matches!(command, Command::SaveChecksumManifest { .. }))
    );
    // Choosing a file saves at once; an existing file is asked about, not refused.
    click(&native, "Save manifest…");
    let chosen = root.join("Šek 日本語.sha256");
    let send = |command| {
        commands.borrow_mut().push(command);
        true
    };
    state.borrow_mut().apply_with_sender(
        Event::PathPicked {
            request: pick_request(),
            result: Ok(Some(chosen.clone())),
        },
        &send,
    );
    midnight_ui::refresh(&main, &state.borrow());
    draw(&native, 1000, 620, "checksum-save");
    let saves = || {
        commands
            .borrow()
            .iter()
            .filter_map(|c| match c {
                Command::SaveChecksumManifest {
                    save_id,
                    job,
                    generation,
                    request: save,
                } if *job == request.job
                    && *generation == request.generation
                    && save.destination == chosen
                    && save.algorithm == ChecksumAlgorithm::Sha256 =>
                {
                    Some((*save_id, save.overwrite.allowed()))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let first = saves();
    assert_eq!(first.len(), 1);
    assert!(!first[0].1, "the first attempt never replaces");
    state
        .borrow_mut()
        .apply(Event::ChecksumManifest(Box::new(ChecksumManifestEvent {
            save_id: first[0].0,
            job: request.job,
            generation: request.generation,
            update: ChecksumManifestUpdate::Finished(Err(FsError {
                operation: "save checksum manifest",
                path: chosen.clone(),
                message: "Manifest destination already exists.".into(),
                kind: std::io::ErrorKind::AlreadyExists,
            })),
        })));
    midnight_ui::refresh(&main, &state.borrow());
    draw(&native, 1000, 620, "checksum-replace-prompt");
    click(&native, "Replace");
    let all = saves();
    assert_eq!(all.len(), 2);
    assert!(all[1].1, "Replace confirms the overwrite");
    accepting.set(false);
    click(&native, "Close");
    assert!(native.window().is_visible());
    native.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(
        native.window().is_visible(),
        "native X must preserve an unreleased result owner"
    );
    accepting.set(true);
    native.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    assert!(!native.window().is_visible());
    assert!(main.window().is_visible());
    main.invoke_close_checksum_windows();
    midnight_ui::refresh(&main, &state.borrow());
    assert_eq!(windows.borrow().len(), 2);
    main.hide().unwrap();
    state.borrow_mut().retire_all();
}

#[test]
fn checksum_actions_keep_320_by_200_layout_in_every_theme_and_density() {
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(Windows(windows.clone()))).unwrap();
    let window = ChecksumWindow::new().unwrap();
    let closed = Rc::new(Cell::new(0));
    window.on_close_session({
        let closed = closed.clone();
        move || closed.set(closed.get() + 1)
    });
    window.set_draft(ChecksumDraft {
        sha256: true,
        ..Default::default()
    });
    window.set_has_output(true);
    window.set_output_available(Rc::new(slint::VecModel::from(vec![true; 4])).into());
    window.set_error("Access denied\n\nFile: C:\\Žluťoučký 日本語\\Long name.txt".into());
    window.set_attention(true);
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    // Themes select colours only (ui/theme.slint), so every theme is laid out and
    // clicked, but only the first one is software-rendered per density, size and page.
    let themes = midnight_core::PreferenceTheme::ALL.map(|theme| theme.index());
    for theme in themes {
        for density in 0..2 {
            window.invoke_apply_preferences(theme, density, "".into(), 11, 15);
            for (width, height) in [(860, 620), (320, 200)] {
                for page in 0..2 {
                    window.set_page(page);
                    modeless::draw_or_layout(
                        &native,
                        width,
                        height,
                        &format!("checksum-layout-theme{theme}-density{density}-page{page}"),
                        theme == themes[0],
                    );
                    if page == 0 {
                        let calculate = modeless::accessible_items(
                            &native,
                            i_slint_core::items::AccessibleRole::Button,
                            "Calculate",
                        );
                        modeless::click_item(&native, calculate.last().unwrap(), "Calculate");
                    }
                    let previous_closes = closed.get();
                    click(&native, "Close");
                    assert_eq!(closed.get(), previous_closes + 1);
                }
            }
        }
    }
    window.hide().unwrap();
}

/// Drag the left button horizontally by `dx` from `from`, in four moves.
fn drag(
    native: &slint::platform::software_renderer::MinimalSoftwareWindow,
    from: slint::LogicalPosition,
    dx: f32,
) {
    use slint::platform::PointerEventButton;
    let window = native.window();
    window.dispatch_event(WindowEvent::PointerMoved { position: from });
    window.dispatch_event(WindowEvent::PointerPressed {
        position: from,
        button: PointerEventButton::Left,
    });
    let mut to = from;
    for step in 1..=4 {
        to = slint::LogicalPosition::new(from.x + dx * step as f32 / 4.0, from.y);
        window.dispatch_event(WindowEvent::PointerMoved { position: to });
    }
    window.dispatch_event(WindowEvent::PointerReleased {
        position: to,
        button: PointerEventButton::Left,
    });
}

#[test]
fn result_columns_resize_by_dragging_their_header_separators() {
    use i_slint_core::items::AccessibleRole;
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(Windows(windows.clone()))).unwrap();
    let window = ChecksumWindow::new().unwrap();
    window.set_output_available(slint::ModelRc::new(slint::VecModel::from(vec![
        true, false, false, false, false,
    ])));
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    // Wide enough that the last grip stays in view after the other three drags: the
    // header is clipped to the visible width, and the digest column follows the
    // platform's monospace font, which is wider on Linux than on Windows.
    const WIDTH: u32 = 1400;
    draw(&native, WIDTH, 620, "checksum-columns");
    let edges = |item: &i_slint_core::item_tree::ItemRc| {
        let rect = item.geometry();
        let origin = item.map_to_native_window(rect.origin);
        (origin.x, origin.y, origin.x + rect.width(), rect.height())
    };
    // Header cells share the header row's vertical centre.
    let middle = |item: &i_slint_core::item_tree::ItemRc| {
        let (_, top, _, height) = edges(item);
        top + height / 2.0
    };
    let status_y =
        || middle(&modeless::accessible_item(&native, AccessibleRole::Text, "Status").unwrap());
    // The header cell of a column: the hash title also names the algorithm menu's box.
    let header = |title: &str| {
        modeless::accessible_items(&native, AccessibleRole::Text, title)
            .into_iter()
            .find(|item| (middle(item) - status_y()).abs() < 1.0)
            .unwrap_or_else(|| panic!("no {title} header"))
    };
    for title in ["File / folder", "Bytes read", "Status", "SHA-256"] {
        let (_, _, right, _) = edges(&header(title));
        let before = header(title).geometry().width();
        let next = (title != "SHA-256").then(|| edges(&header("SHA-256")).0);
        drag(
            &native,
            slint::LogicalPosition::new(right + 5.0, status_y()),
            40.0,
        );
        draw(&native, WIDTH, 620, "checksum-columns-dragged");
        assert!(
            (header(title).geometry().width() - before - 40.0).abs() <= 1.0,
            "{title} widens with the drag"
        );
        if let Some(next) = next {
            assert!(
                (edges(&header("SHA-256")).0 - next - 40.0).abs() <= 1.0,
                "later columns follow {title}"
            );
        }
    }
    let widths = window.get_column_widths();
    assert!(widths.hash > 0.0, "the dragged checksum width is kept");
    // Showing another algorithm fits its digest again.
    window.set_output_available(slint::ModelRc::new(slint::VecModel::from(vec![
        true, true, false, false, false,
    ])));
    window.set_output_algorithm(1);
    draw(&native, WIDTH, 620, "checksum-columns-sha512");
    assert_eq!(window.get_column_widths().hash, 0.0);
    assert_eq!(
        window.get_column_widths().name,
        widths.name,
        "other widths stay"
    );
}

/// Accessible labels of the shown result rows, top to bottom.
fn row_labels(native: &slint::platform::software_renderer::MinimalSoftwareWindow) -> Vec<String> {
    use i_slint_core::{
        accessibility::AccessibleStringProperty, item_tree::ItemRc, items::AccessibleRole,
        window::WindowInner,
    };
    fn collect(item: ItemRc, found: &mut Vec<(f32, String)>) {
        if item.accessible_role() == AccessibleRole::ListItem
            && let Some(label) = item.accessible_string_property(AccessibleStringProperty::Label)
            && label.contains(" · ")
        {
            let y = item.map_to_native_window(item.geometry().origin).y;
            found.push((y, label.to_string()));
        }
        let mut child = item.first_child();
        while let Some(next) = child {
            child = next.next_sibling();
            collect(next, found);
        }
    }
    let mut found = Vec::new();
    let root = WindowInner::from_pub(native.window()).component();
    collect(ItemRc::new_root(root), &mut found);
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, label)| label).collect()
}

#[path = "checksum_windows/selection.rs"]
mod selection;

/// U-D22: at the minimum size and a wider one, every footer action is a whole button 8 px
/// from the next one; where the captions do not fit beside Close, Save… and then Copy show
/// their glyphs alone, named by their captions, and run as before.
#[test]
fn checksum_footer_keeps_whole_evenly_spaced_actions_as_glyphs_where_captions_do_not_fit() {
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(Windows(windows.clone()))).unwrap();
    let window = ChecksumWindow::new().unwrap();
    window.set_has_output(true);
    window.set_output_available(Rc::new(slint::VecModel::from(vec![true; 5])).into());
    // One selected calculated row: Copy is available.
    window.set_copy_lines(1);
    window.set_copy_lines_text("1".into());
    let copies = Rc::new(Cell::new(0));
    window.on_copy_checksum_file({
        let copies = copies.clone();
        move |_| copies.set(copies.get() + 1)
    });
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    // The labels of the footer buttons that show their glyphs alone (24 px of padding and
    // the 14 px, touch 20 px, icon).
    let glyph_only = |density: i32| -> Vec<String> {
        let glyph = if density == 1 { 44.5 } else { 38.5 };
        modeless::footer_row(&native, "Close")
            .into_iter()
            .filter(|(_, item)| {
                let (left, _, right, _) = modeless::edges(item);
                right - left <= glyph
            })
            .map(|(label, _)| label)
            .collect()
    };
    let mut glyphed = false;
    for (theme, density, width, height) in [
        (PreferenceTheme::Blue, 0, 320, 200),
        (PreferenceTheme::Dark, 1, 320, 200),
        (PreferenceTheme::Blue, 0, 640, 480),
        (PreferenceTheme::Dark, 1, 640, 480),
    ] {
        window.invoke_apply_preferences(theme.index(), density, "".into(), 12, 15);
        let case = format!("{theme:?} density {density} {width}x{height}");
        draw(&native, width, height, "checksum-footer-fit");
        // Every footer button whole, 8 px from the next one, Close last.
        let row = modeless::fitted_footer(&native, "Close", &case);
        let actions = if width < 460 {
            ["Calculate", "Copy", "Save…"]
        } else {
            ["Calculate", "Copy SHA-256", "Save manifest…"]
        };
        // Every action is a button, in its order, whatever its width.
        assert_eq!(row[..row.len() - 1], actions, "{case}: {row:?}");
        let glyphs = glyph_only(density);
        // Save… shows its glyph alone first, then Copy, and Calculate last.
        let step = |label: &str| u8::from(glyphs.iter().any(|glyph| glyph == label));
        assert!(
            step(actions[2]) >= step(actions[1]) && step(actions[1]) >= step(actions[0]),
            "{case}: glyph-only {glyphs:?}"
        );
        glyphed |= !glyphs.is_empty();
    }
    assert!(glyphed, "320×200 shows actions as their glyphs alone");
    // A glyph-only Copy still copies.
    window.invoke_apply_preferences(PreferenceTheme::Blue.index(), 0, "".into(), 12, 15);
    draw(&native, 320, 200, "checksum-footer-fit-glyphs");
    click(&native, "Copy");
    assert_eq!(copies.get(), 1);
    // Several selected rows: the counted caption is measured as well, so at 640 px it is a
    // whole button, with its caption or its glyph alone, never cut.
    window.set_copy_lines(12_345);
    window.set_copy_lines_text("12,345".into());
    draw(&native, 640, 480, "checksum-footer-fit-counted");
    let row = modeless::fitted_footer(&native, "Close", "640x480 counted");
    let counted = "Copy 12,345 SHA-256";
    assert!(
        row.iter().any(|label| label == counted),
        "{counted} is not a button: {row:?}"
    );
    window.hide().unwrap();
}

/// A focused footer action that a footer narrower than its glyphs takes out of the row
/// gives the keyboard to Close, the footer's own default, where Escape still arrives; while
/// it only changes to its glyph alone, it keeps the keyboard.
#[test]
fn narrowing_the_focused_copy_out_of_the_footer_gives_the_keyboard_to_close() {
    use i_slint_core::{
        accessibility::AccessibleStringProperty, item_tree::ParentItemTraversalMode,
        window::WindowInner,
    };
    let windows = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(Windows(windows.clone()))).unwrap();
    let window = ChecksumWindow::new().unwrap();
    window.set_has_output(true);
    window.set_output_available(Rc::new(slint::VecModel::from(vec![true; 5])).into());
    // One selected calculated row: Copy is enabled, so Tab reaches it.
    window.set_copy_lines(1);
    window.set_copy_lines_text("1".into());
    let closed = Rc::new(Cell::new(0));
    window.on_close_session({
        let closed = closed.clone();
        move || closed.set(closed.get() + 1)
    });
    window.show().unwrap();
    let native = windows.borrow()[0].clone();
    let focused = || {
        let mut item = WindowInner::from_pub(native.window())
            .focus_item
            .borrow()
            .upgrade()?;
        loop {
            if let Some(label) = item
                .accessible_string_property(AccessibleStringProperty::Label)
                .filter(|label| !label.is_empty())
            {
                return Some((label.to_string(), item.is_visible()));
            }
            item = item.parent_item(ParentItemTraversalMode::StopAtPopups)?;
        }
    };
    let key = |key: Key| {
        let text: slint::SharedString = key.into();
        native
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        native
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    };
    draw(&native, 1000, 620, "checksum-footer-focus");
    let mut tabs = 0;
    while focused().is_none_or(|(label, _)| label != "Copy SHA-256") {
        assert!(tabs < 60, "Tab never reached Copy: {:?}", focused());
        key(Key::Tab);
        tabs += 1;
    }
    // Below 460 px the caption is plain Copy, the same button: at 320×200 it shows its
    // glyph alone and keeps the keyboard.
    draw(&native, 320, 200, "checksum-footer-focus");
    assert_eq!(focused(), Some(("Copy".to_owned(), true)));
    // A footer narrower than Calculate, Copy and Close as glyphs: Copy (rank 2) leaves the
    // row after Save… (rank 1), and Close takes the keyboard.
    draw(&native, 90, 200, "checksum-footer-focus");
    let row = modeless::footer_row(&native, "Close");
    assert!(
        !row.iter().any(|(label, _)| label == "Copy"),
        "Copy leaves the row: {:?}",
        row.iter().map(|(label, _)| label).collect::<Vec<_>>()
    );
    assert_eq!(focused(), Some(("Close".to_owned(), true)));
    key(Key::Escape);
    assert_eq!(closed.get(), 1, "Escape still closes the window");
    window.hide().unwrap();
}
