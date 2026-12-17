//! Settings for hidden entries, selection by mask and system folders in the drives panel.
use super::{decode_preferences, decode_settings_file, encode_preferences, encode_settings_file};
use midnight_core::{
    GlyphFitting, MaskSelectionPreferences, ThumbnailerAssociations, UserPreferences,
};
use serde_json::{Value, json};
use std::sync::Arc;

fn stored(preferences: &UserPreferences) -> Value {
    serde_json::from_slice(&encode_preferences(preferences.clone()).unwrap()).unwrap()
}

fn decoded(value: &Value) -> std::io::Result<UserPreferences> {
    decode_preferences(&serde_json::to_vec(value).unwrap())
}

#[test]
fn default_choices_keep_the_previous_minimum_schema_and_show_hidden_files() {
    let defaults = UserPreferences::default();
    assert!(defaults.show_hidden_files);
    assert_eq!(defaults.mask_selection, MaskSelectionPreferences::default());
    let value = stored(&defaults);
    assert_eq!(value["version"], 10);
    assert!(value.get("show_hidden_files").is_none());
    assert!(value.get("mask_selection").is_none());
    assert_eq!(decoded(&value).unwrap(), defaults);
}

#[test]
fn hidden_system_folders_round_trip_and_showing_them_restores_the_older_schema() {
    let defaults = UserPreferences::default();
    assert!(defaults.show_system_folders);
    let older = stored(&UserPreferences {
        show_attributes_column: true,
        ..defaults
    });
    assert_eq!(older["version"], 50);
    assert!(older.get("show_system_folders").is_none());

    let mut preferences = decoded(&older).unwrap();
    assert!(preferences.show_system_folders);
    preferences.show_system_folders = false;
    let document = stored(&preferences);
    assert_eq!(document["version"], 51);
    assert_eq!(document["show_system_folders"], false);
    assert_eq!(document["show_attributes_column"], true);
    assert_eq!(decoded(&document).unwrap(), preferences);
    let exported = encode_settings_file(preferences.clone()).unwrap();
    let mut imported = decode_settings_file(&exported).unwrap().preferences;
    assert_eq!(imported, preferences);

    imported.show_system_folders = true;
    assert_eq!(stored(&imported), older);
}

#[test]
fn system_folder_preference_requires_its_own_schema_and_a_false_boolean() {
    let document = stored(&UserPreferences {
        show_system_folders: false,
        ..Default::default()
    });
    let mut premature = document.clone();
    premature["version"] = json!(50);
    premature["show_attributes_column"] = json!(true);
    assert!(decoded(&premature).is_err());

    let mut missing = document.clone();
    missing
        .as_object_mut()
        .unwrap()
        .remove("show_system_folders");
    assert!(decoded(&missing).is_err());

    for value in [json!(true), Value::Null, json!("false")] {
        let mut malformed = document.clone();
        malformed["show_system_folders"] = value;
        assert!(decoded(&malformed).is_err());
    }
}

#[test]
fn hidden_files_choice_writes_schema_35_with_every_field_schemas_33_and_34_require() {
    let preferences = UserPreferences {
        show_hidden_files: false,
        ..Default::default()
    };
    let value = stored(&preferences);
    assert_eq!(value["version"], 35);
    assert_eq!(value["show_hidden_files"], false);
    assert!(value.get("mask_selection").is_none());
    assert_eq!(value["file_comparators"], json!({"rules": []}));
    assert_eq!(value["disk_io_concurrency"], json!({"mode": "automatic"}));
    assert_eq!(value["previews"]["archives"], true);
    assert!(value.get("thumbnailer_associations").is_none());
    assert!(value.get("glyph_fitting").is_none());
    assert_eq!(decoded(&value).unwrap(), preferences);

    // Showing hidden files again restores the previous minimum schema.
    let shown = stored(&UserPreferences::default());
    assert_ne!(shown["version"], 35);
}

#[test]
fn mask_choice_round_trips_with_unicode_and_the_folder_option() {
    let preferences = UserPreferences {
        mask_selection: MaskSelectionPreferences {
            mode: Default::default(),
            case_sensitive: false,
            pattern: "文档*.txt;*.md|draft*".into(),
            folders: true,
        },
        ..Default::default()
    };
    let value = stored(&preferences);
    assert_eq!(value["version"], 35);
    assert_eq!(
        value["mask_selection"],
        json!({"pattern": "文档*.txt;*.md|draft*", "folders": true})
    );
    assert!(value.get("show_hidden_files").is_none());
    assert_eq!(decoded(&value).unwrap(), preferences);

    let both = UserPreferences {
        show_hidden_files: false,
        glyph_fitting: GlyphFitting::Subpixel,
        thumbnailer_associations: Arc::new(ThumbnailerAssociations {
            overrides: [("image.lab".into(), vec!["png".into()])].into(),
        }),
        ..preferences
    };
    let value = stored(&both);
    assert_eq!(value["version"], 35);
    assert_eq!(value["glyph_fitting"], "subpixel");
    assert_eq!(decoded(&value).unwrap(), both);
}

#[test]
fn selection_modes_and_case_use_schema_49_and_round_trip() {
    for (mode, pattern, case_sensitive) in [
        (midnight_core::FilterMode::Regex, r"\.(txt|md)$", false),
        (midnight_core::FilterMode::Expression, "size >= 10MiB", true),
        (midnight_core::FilterMode::Masks, "*.TXT", true),
    ] {
        let preferences = UserPreferences {
            mask_selection: MaskSelectionPreferences {
                mode,
                pattern: pattern.into(),
                case_sensitive,
                folders: true,
            },
            ..Default::default()
        };
        let mut value = stored(&preferences);
        assert_eq!(value["version"], 49);
        assert_eq!(decoded(&value).unwrap(), preferences);
        value["version"] = 35.into();
        assert!(decoded(&value).is_err());
    }
}

#[test]
fn schema_33_and_34_documents_load_unchanged_with_hidden_files_shown() {
    let thumbnails = UserPreferences {
        thumbnailer_associations: Arc::new(ThumbnailerAssociations {
            overrides: [("image.lab".into(), vec!["bmp".into()])].into(),
        }),
        ..Default::default()
    };
    let schema_34 = stored(&thumbnails);
    assert_eq!(schema_34["version"], 34);
    let loaded = decoded(&schema_34).unwrap();
    assert_eq!(loaded, thumbnails);
    assert!(loaded.show_hidden_files);
    assert_eq!(loaded.mask_selection, MaskSelectionPreferences::default());

    let mut schema_33 = schema_34.clone();
    schema_33["version"] = 33.into();
    schema_33
        .as_object_mut()
        .unwrap()
        .remove("thumbnailer_associations");
    let loaded = decoded(&schema_33).unwrap();
    assert!(loaded.show_hidden_files);
    assert_eq!(loaded.mask_selection, MaskSelectionPreferences::default());
}

#[test]
fn schema_35_fields_are_versioned_strict_and_future_versions_stay_refused() {
    let valid = stored(&UserPreferences {
        show_hidden_files: false,
        mask_selection: MaskSelectionPreferences {
            mode: Default::default(),
            case_sensitive: false,
            pattern: "*.log".into(),
            folders: false,
        },
        ..Default::default()
    });
    assert!(decoded(&valid).is_ok());

    // A schema 35 document needs one of its own fields.
    let mut missing = valid.clone();
    let object = missing.as_object_mut().unwrap();
    object.remove("show_hidden_files");
    object.remove("mask_selection");
    assert!(decoded(&missing).is_err());

    // Earlier schemas cannot carry the new fields.
    for version in [33, 34] {
        let mut premature = valid.clone();
        premature["version"] = version.into();
        premature["glyph_fitting"] = "subpixel".into();
        assert!(decoded(&premature).is_err(), "version {version}");
    }

    for (field, invalid) in [
        ("show_hidden_files", Value::Null),
        ("show_hidden_files", json!("false")),
        ("mask_selection", Value::Null),
        ("mask_selection", json!({"pattern": "*"})),
        (
            "mask_selection",
            json!({"pattern": "*", "folders": false, "case": true}),
        ),
        (
            "mask_selection",
            json!({"pattern": "*\u{7}", "folders": false}),
        ),
    ] {
        let mut mutated = valid.clone();
        mutated[field] = invalid.clone();
        assert!(decoded(&mutated).is_err(), "{field}: {invalid}");
    }

    let duplicate = serde_json::to_string(&valid).unwrap().replacen(
        "\"show_hidden_files\":false",
        "\"show_hidden_files\":false,\"show_hidden_files\":true",
        1,
    );
    assert!(decode_preferences(duplicate.as_bytes()).is_err());

    let mut future = valid;
    future["version"] = (super::CURRENT_PREFERENCES_VERSION + 1).into();
    let error = decoded(&future).unwrap_err();
    assert_eq!(error.to_string(), "unsupported preferences version");
}
