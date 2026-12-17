use midnight_core::{ShortcutBinding, ShortcutChord, ShortcutContext, ShortcutMap};

#[test]
fn image_zoom_and_fit_have_distinct_configurable_viewer_actions() {
    let map = ShortcutMap::new(&[]).unwrap();
    for (key, action) in [
        ("Ctrl+Plus", "viewer.zoom-in"),
        ("Ctrl+Equal", "viewer.zoom-in"),
        ("Ctrl+Minus", "viewer.zoom-out"),
        ("Ctrl+Digit0", "viewer.fit"),
        ("Ctrl+Digit1", "viewer.actual-pixels"),
        ("Ctrl+Y", "viewer.zoom-to"),
    ] {
        assert_eq!(
            map.resolve(&ShortcutChord::parse(key).unwrap(), ShortcutContext::Viewer)
                .map(|action| action.id.as_str()),
            Some(action)
        );
    }
}

#[test]
fn the_typed_zoom_default_yields_to_a_ctrl_y_saved_before_it_existed() {
    // Ctrl+Y was free before `viewer.zoom-to`: saved shortcuts on it stay valid and win.
    let chord = ShortcutChord::parse("Ctrl+Y").unwrap();
    let saved = ShortcutMap::new(&[ShortcutBinding {
        action: "viewer.copy".into(),
        keys: vec!["Ctrl+Y".into()],
    }])
    .unwrap();
    assert_eq!(
        saved.resolve(&chord, ShortcutContext::Viewer).unwrap().id,
        "viewer.copy"
    );
    // Assigned explicitly, the typed zoom still conflicts like any other action.
    assert!(
        ShortcutMap::new(&[
            ShortcutBinding {
                action: "viewer.copy".into(),
                keys: vec!["Ctrl+Y".into()],
            },
            ShortcutBinding {
                action: "viewer.zoom-to".into(),
                keys: vec!["Ctrl+Y".into()],
            },
        ])
        .is_err()
    );
}

#[test]
fn wrap_shortcut_is_configurable_and_scoped_to_the_viewer() {
    let chord = ShortcutChord::parse("Ctrl+W").unwrap();
    let map = ShortcutMap::new(&[]).unwrap();
    assert_eq!(
        map.resolve(&chord, ShortcutContext::Viewer)
            .map(|action| action.id.as_str()),
        Some("viewer.wrap")
    );
    let customized = ShortcutMap::new(&[ShortcutBinding {
        action: "viewer.wrap".into(),
        keys: vec!["Ctrl+Shift+W".into()],
    }])
    .unwrap();
    assert!(
        customized
            .resolve(&chord, ShortcutContext::Viewer)
            .is_none()
    );
}

#[test]
fn viewer_space_does_not_capture_search_field_text() {
    let map = ShortcutMap::new(&[]).unwrap();
    let space = ShortcutChord::parse("Space").unwrap();
    assert_eq!(
        map.resolve(&space, ShortcutContext::Viewer).unwrap().id,
        "viewer.next-file"
    );
    assert!(map.resolve(&space, ShortcutContext::ViewerSearch).is_none());
    let escape = ShortcutChord::parse("Escape").unwrap();
    assert_eq!(
        map.resolve(&escape, ShortcutContext::ViewerSearch)
            .unwrap()
            .id,
        "viewer.close"
    );
}

#[test]
fn view_commands_have_distinct_panel_and_viewer_meanings() {
    let map = ShortcutMap::new(&[]).unwrap();
    let f3 = ShortcutChord::parse("F3").unwrap();
    assert_eq!(
        map.resolve(&f3, ShortcutContext::Files).unwrap().id,
        "files.view"
    );
    assert_eq!(
        map.resolve(&f3, ShortcutContext::Viewer).unwrap().id,
        "viewer.find-next"
    );
}

#[test]
fn viewer_search_preserves_native_editing_when_shortcuts_are_customized() {
    for key in ["Space", "X", "Ctrl+C", "Left", "Enter"] {
        assert!(
            ShortcutMap::new(&[ShortcutBinding {
                action: "viewer.close".into(),
                keys: vec![key.into()],
            }])
            .is_err(),
            "{key} must remain native in the search field"
        );
    }
    assert!(
        ShortcutMap::new(&[ShortcutBinding {
            action: "viewer.close".into(),
            keys: vec!["Escape".into()],
        }])
        .is_ok()
    );
}

#[test]
fn previous_and_next_file_aliases_are_configurable_and_preserve_search_editing() {
    let defaults = ShortcutMap::new(&[]).unwrap();
    for (key, action) in [
        ("Backspace", "viewer.previous-file"),
        ("Alt+Left", "viewer.previous-file"),
        ("Space", "viewer.next-file"),
        ("Alt+Right", "viewer.next-file"),
    ] {
        let chord = ShortcutChord::parse(key).unwrap();
        assert_eq!(
            defaults
                .resolve(&chord, ShortcutContext::Viewer)
                .unwrap()
                .id,
            action
        );
        assert!(
            defaults
                .resolve(&chord, ShortcutContext::ViewerSearch)
                .is_none()
        );
    }
    assert_eq!(
        defaults
            .resolve(
                &ShortcutChord::parse("Backspace").unwrap(),
                ShortcutContext::Files
            )
            .unwrap()
            .id,
        "panel.parent"
    );
    let remapped = ShortcutMap::new(&[ShortcutBinding {
        action: "viewer.previous-file".into(),
        keys: vec!["Ctrl+Shift+B".into()],
    }])
    .unwrap();
    for key in ["Backspace", "Alt+Left"] {
        assert!(
            remapped
                .resolve(&ShortcutChord::parse(key).unwrap(), ShortcutContext::Viewer)
                .is_none()
        );
    }
    let chord = ShortcutChord::parse("Ctrl+Shift+B").unwrap();
    assert_eq!(
        remapped
            .resolve(&chord, ShortcutContext::Viewer)
            .unwrap()
            .id,
        "viewer.previous-file"
    );
    assert!(
        remapped
            .resolve(&chord, ShortcutContext::ViewerSearch)
            .is_none()
    );
    let disabled = ShortcutMap::new(&[ShortcutBinding {
        action: "viewer.previous-file".into(),
        keys: vec![],
    }])
    .unwrap();
    assert!(
        disabled
            .resolve(
                &ShortcutChord::parse("Backspace").unwrap(),
                ShortcutContext::Viewer
            )
            .is_none()
    );
}

#[test]
fn m_mutes_video_in_viewer_content_but_not_while_typing_a_search() {
    let map = ShortcutMap::new(&[]).unwrap();
    let m = ShortcutChord::parse("M").unwrap();
    assert_eq!(
        map.resolve(&m, ShortcutContext::Viewer).unwrap().id,
        "viewer.mute"
    );
    assert!(map.resolve(&m, ShortcutContext::ViewerSearch).is_none());
    assert!(map.resolve(&m, ShortcutContext::Comparison).is_none());
    assert!(map.resolve(&m, ShortcutContext::Files).is_none());
}

#[test]
fn the_mute_default_yields_to_an_m_saved_before_it_existed() {
    // M was free in viewers before `viewer.mute`: a saved assignment stays valid and wins.
    let saved = ShortcutMap::new(&[ShortcutBinding {
        action: "viewer.reload".into(),
        keys: vec!["M".into()],
    }])
    .unwrap();
    assert_eq!(
        saved
            .resolve(&ShortcutChord::parse("M").unwrap(), ShortcutContext::Viewer)
            .unwrap()
            .id,
        "viewer.reload"
    );
}

#[test]
fn alt_enter_toggles_full_screen_in_the_viewer_also_from_its_controls() {
    let map = ShortcutMap::new(&[]).unwrap();
    let alt_enter = ShortcutChord::parse("Alt+Enter").unwrap();
    // ViewerSearch is any viewer control with the focus, such as a video's Play button.
    for context in [ShortcutContext::Viewer, ShortcutContext::ViewerSearch] {
        assert_eq!(
            map.resolve(&alt_enter, context).unwrap().id,
            "viewer.fullscreen"
        );
    }
    // The file panels keep it for Properties.
    assert_eq!(
        map.resolve(&alt_enter, ShortcutContext::Files).unwrap().id,
        "files.properties"
    );
    assert!(
        map.resolve(
            &ShortcutChord::parse("Enter").unwrap(),
            ShortcutContext::Viewer
        )
        .is_none_or(|action| action.id != "viewer.fullscreen")
    );
}

#[test]
fn the_full_screen_default_yields_to_an_alt_enter_saved_before_it_existed() {
    // Alt+Enter was free in viewers before `viewer.fullscreen`: a saved assignment stays
    // valid and wins.
    let alt_enter = ShortcutChord::parse("Alt+Enter").unwrap();
    let saved = ShortcutMap::new(&[ShortcutBinding {
        action: "viewer.reload".into(),
        keys: vec!["Alt+Enter".into()],
    }])
    .unwrap();
    assert_eq!(
        saved
            .resolve(&alt_enter, ShortcutContext::Viewer)
            .unwrap()
            .id,
        "viewer.reload"
    );
    let moved = ShortcutMap::new(&[ShortcutBinding {
        action: "viewer.fullscreen".into(),
        keys: vec!["F11".into()],
    }])
    .unwrap();
    assert!(moved.resolve(&alt_enter, ShortcutContext::Viewer).is_none());
    assert_eq!(
        moved
            .resolve(
                &ShortcutChord::parse("F11").unwrap(),
                ShortcutContext::Viewer
            )
            .unwrap()
            .id,
        "viewer.fullscreen"
    );
}

/// Ctrl+Space stays reserved for the input method everywhere but a viewer's content,
/// which takes no typed text: there it opens the next selected file, as in Salamander's
/// image viewer. Ctrl+Backspace opens the previous one; the panel keeps its root key.
#[test]
fn ctrl_space_and_ctrl_backspace_step_through_selected_files_in_viewer_content_only() {
    let map = ShortcutMap::new(&[]).unwrap();
    let resolve = |key: &str, context| {
        map.resolve(&ShortcutChord::parse(key).unwrap(), context)
            .map(|action| action.id.as_str())
    };
    assert_eq!(
        resolve("Ctrl+Space", ShortcutContext::Viewer),
        Some("viewer.next-selected")
    );
    assert_eq!(
        resolve("Ctrl+Backspace", ShortcutContext::Viewer),
        Some("viewer.previous-selected")
    );
    assert_eq!(
        resolve("Insert", ShortcutContext::Viewer),
        Some("viewer.select-file")
    );
    for context in [ShortcutContext::ViewerSearch, ShortcutContext::Files] {
        assert_eq!(resolve("Ctrl+Space", context), None);
        assert_ne!(resolve("Insert", context), Some("viewer.select-file"));
    }
    assert_eq!(
        resolve("Ctrl+Backspace", ShortcutContext::Files),
        Some("panel.root")
    );
    let elsewhere = ShortcutMap::new(&[ShortcutBinding {
        action: "viewer.find".into(),
        keys: vec!["Ctrl+Space".into()],
    }]);
    assert!(elsewhere.unwrap_err().contains("input method"));
}
