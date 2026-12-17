use super::{decode_preferences, decode_settings_file, encode_preferences};
use midnight_core::{
    ShortcutBinding, ShortcutChord, ShortcutContext, ShortcutMap, UserPreferences,
};

#[test]
fn existing_custom_digit_shortcuts_survive_new_hot_path_defaults() {
    let mut stored: serde_json::Value =
        serde_json::from_slice(&encode_preferences(UserPreferences::default()).unwrap()).unwrap();
    stored["theme"] = serde_json::json!("light");
    stored["shortcuts"] = serde_json::json!([{ "action": "files.rename", "keys": ["Digit1"] }]);
    let preferences = decode_preferences(&serde_json::to_vec(&stored).unwrap()).unwrap();
    assert_eq!(preferences.shortcuts[0].keys, ["Digit1"]);
    let map = ShortcutMap::new(&preferences.shortcuts).unwrap();
    assert_eq!(
        map.resolve(&ShortcutChord::parse("1").unwrap(), ShortcutContext::Files)
            .unwrap()
            .id,
        "files.rename"
    );
    assert_eq!(
        map.resolve(&ShortcutChord::parse("2").unwrap(), ShortcutContext::Volume)
            .unwrap()
            .id,
        "bookmark.open.2"
    );
    assert_eq!(
        map.bindings("bookmark.open.1")
            .unwrap()
            .iter()
            .map(ShortcutChord::display)
            .collect::<Vec<_>>(),
        ["Ctrl+Digit1", "Digit1"]
    );
    assert_eq!(
        decode_preferences(&encode_preferences(preferences.clone()).unwrap()).unwrap(),
        preferences
    );
}

#[test]
fn retiring_the_attributes_shortcut_preserves_old_preferences_and_other_keys() {
    let mut document: serde_json::Value = serde_json::from_slice(
        &encode_preferences(UserPreferences {
            show_attributes_column: true,
            ..Default::default()
        })
        .unwrap(),
    )
    .unwrap();
    assert_eq!(document["version"], 50);
    document["shortcuts"] = serde_json::json!([
        {"action": "panel.attributes-column", "keys": ["Ctrl+Alt+Q"]},
        {"action": "files.rename", "keys": ["Ctrl+Shift+H"]}
    ]);

    let encoded = serde_json::to_vec(&document).unwrap();
    let preferences = decode_preferences(&encoded).unwrap();
    assert!(preferences.show_attributes_column);
    assert_eq!(
        preferences.shortcuts,
        [ShortcutBinding {
            action: "files.rename".into(),
            keys: vec!["Ctrl+Shift+H".into()]
        }]
    );
    let imported = decode_settings_file(&encoded).unwrap();
    assert_eq!(imported.preferences, preferences);
    assert_eq!(
        decode_preferences(&encode_preferences(preferences.clone()).unwrap()).unwrap(),
        preferences
    );
}

#[test]
fn shortcut_overrides_survive_roundtrip_with_disabled_actions_and_unicode_keys() {
    let preferences = UserPreferences {
        shortcuts: vec![
            ShortcutBinding {
                action: "files.rename".into(),
                keys: vec!["Ctrl+文".into()],
            },
            ShortcutBinding {
                action: "files.trash".into(),
                keys: vec![],
            },
        ],
        ..UserPreferences::default()
    };
    let bytes = encode_preferences(preferences.clone()).unwrap();
    let stored: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(stored["version"], 10);
    assert_eq!(stored["shortcuts"][0]["keys"][0], "Ctrl+文");
    let restored = decode_preferences(&bytes).unwrap();
    assert_eq!(restored, preferences);
    let map = ShortcutMap::new(&restored.shortcuts).unwrap();
    assert_eq!(
        map.resolve(
            &ShortcutChord::parse("Ctrl+文").unwrap(),
            ShortcutContext::Files
        )
        .unwrap()
        .id,
        "files.rename"
    );
    for removed in ["F2", "Delete", "F8"] {
        assert!(
            map.resolve(
                &ShortcutChord::parse(removed).unwrap(),
                ShortcutContext::Files
            )
            .is_none()
        );
    }
}

#[test]
fn version_six_migrates_to_default_keys_and_seven_requires_explicit_overrides_array() {
    let mut legacy: serde_json::Value =
        serde_json::from_slice(&encode_preferences(UserPreferences::default()).unwrap()).unwrap();
    legacy["version"] = 6.into();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("disabled_viewer_plugins");
    legacy.as_object_mut().unwrap().remove("editor");
    legacy.as_object_mut().unwrap().remove("shortcuts");
    legacy.as_object_mut().unwrap().remove("panel_filters");
    let preferences = decode_preferences(&serde_json::to_vec(&legacy).unwrap()).unwrap();
    assert!(preferences.shortcuts.is_empty());
    assert_eq!(
        ShortcutMap::new(&preferences.shortcuts)
            .unwrap()
            .resolve(
                &ShortcutChord::parse("Ctrl+C").unwrap(),
                ShortcutContext::Files
            )
            .unwrap()
            .id,
        "files.copy"
    );
    legacy["version"] = 7.into();
    assert!(decode_preferences(&serde_json::to_vec(&legacy).unwrap()).is_err());
    legacy["shortcuts"] = serde_json::json!([]);
    assert!(decode_preferences(&serde_json::to_vec(&legacy).unwrap()).is_ok());
    legacy["version"] = 6.into();
    assert!(decode_preferences(&serde_json::to_vec(&legacy).unwrap()).is_err());
}

#[test]
fn shortcut_codec_rejects_invalid_data_without_partially_applying() {
    let defaults: serde_json::Value =
        serde_json::from_slice(&encode_preferences(UserPreferences::default()).unwrap()).unwrap();
    for invalid in [
        serde_json::Value::Null,
        serde_json::json!({}),
        serde_json::json!([{"action":"files.rename","keys":["Ctrl+C"]}]),
        serde_json::json!([{"action":"files.rename","keys":["F99"]}]),
        serde_json::json!([{"action":"unknown","keys":[]}]),
        serde_json::json!([{"action":"files.rename","keys":[],"unknown":true}]),
        serde_json::json!([{"action":"files.rename","keys":[]},{"action":"files.rename","keys":[]}]),
    ] {
        let mut input = defaults.clone();
        input["shortcuts"] = invalid;
        assert!(
            decode_preferences(&serde_json::to_vec(&input).unwrap()).is_err(),
            "{input}"
        );
    }
    let invalid = UserPreferences {
        shortcuts: vec![ShortcutBinding {
            action: "files.rename".into(),
            keys: vec!["Ctrl+C".into()],
        }],
        ..UserPreferences::default()
    };
    assert!(invalid.validate().is_err());
    assert!(encode_preferences(invalid).is_err());
}

#[test]
fn panel_view_salamander_defaults_preserve_saved_chords_during_preferences_roundtrip() {
    for (id, previous, added) in [
        ("view.brief", "Ctrl+Shift+B", "Alt+2"),
        ("view.detailed", "Ctrl+Shift+L", "Alt+3"),
        ("view.thumbnails", "Ctrl+Shift+T", "Alt+5"),
    ] {
        for explicit_view in [false, true] {
            let mut preferences = UserPreferences::default();
            preferences.shortcuts.push(ShortcutBinding {
                action: "files.rename".into(),
                keys: vec![added.into()],
            });
            if explicit_view {
                preferences.shortcuts.push(ShortcutBinding {
                    action: id.into(),
                    keys: vec![previous.into()],
                });
            }
            let restored =
                decode_preferences(&encode_preferences(preferences.clone()).unwrap()).unwrap();
            assert_eq!(restored, preferences);
            let map = ShortcutMap::new(&restored.shortcuts).unwrap();
            assert_eq!(
                map.resolve(
                    &ShortcutChord::parse(added).unwrap(),
                    ShortcutContext::Files
                )
                .unwrap()
                .id,
                "files.rename"
            );
            // Thumbnail view's former Ctrl+Shift+T is now Reopen closed tab's default, and
            // Brief view's former Ctrl+Shift+B View image from clipboard's; each gives way
            // to a saved assignment instead of conflicting with it.
            let unassigned = match previous {
                "Ctrl+Shift+T" => Some("tab.reopen"),
                "Ctrl+Shift+B" => Some("app.view-clipboard-image"),
                _ => None,
            };
            assert_eq!(
                map.resolve(
                    &ShortcutChord::parse(previous).unwrap(),
                    ShortcutContext::Files
                )
                .map(|definition| definition.id.as_str()),
                if explicit_view { Some(id) } else { unassigned }
            );
            assert_eq!(map.bindings(id).unwrap().len(), usize::from(explicit_view));
            for action in ["tab.reopen", "app.view-clipboard-image"] {
                let gives_way = explicit_view && unassigned == Some(action);
                assert_eq!(map.bindings(action).unwrap().len(), usize::from(!gives_way));
            }
        }
    }
}
