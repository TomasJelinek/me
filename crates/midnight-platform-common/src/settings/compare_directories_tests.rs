//! Schema 46: the Compare directories dialog's last choices.
use super::{decode_preferences, encode_preferences};
use midnight_core::{
    CompareDirectoriesPreferences, PreferenceTheme, UpdatePreferences, UserPreferences,
};
use serde_json::{Value, json};

fn stored(preferences: &UserPreferences) -> Value {
    serde_json::from_slice(&encode_preferences(preferences.clone()).unwrap()).unwrap()
}

fn decoded(value: &Value) -> std::io::Result<UserPreferences> {
    decode_preferences(&serde_json::to_vec(value).unwrap())
}

fn chosen() -> CompareDirectoriesPreferences {
    CompareDirectoriesPreferences {
        by_size: false,
        by_modified: true,
        time_tolerance_seconds: 3600,
        ignore_dst_shifts: true,
        by_attributes: true,
        by_content: true,
        recursive: true,
        subfolder_attributes: true,
        unmatched_directories: true,
        case_sensitive: !CompareDirectoriesPreferences::default().case_sensitive,
        // A box that is off keeps the masks it shows.
        ignore_files: false,
        ignore_files_masks: "*.tmp; *.bak".into(),
        ignore_folders: true,
        ignore_folders_masks: ".git; node_modules".into(),
    }
}

#[test]
fn the_defaults_need_no_new_schema() {
    let value = stored(&UserPreferences::default());
    assert_eq!(value["version"], 10);
    assert!(value.get("compare_directories").is_none());
}

#[test]
fn choices_write_schema_46_and_round_trip() {
    let preferences = UserPreferences {
        compare_directories: chosen(),
        ..Default::default()
    };
    let value = stored(&preferences);
    assert_eq!(value["version"], 46);
    assert_eq!(
        value["compare_directories"],
        json!({
            "size": false,
            "time": true,
            "tolerance_seconds": 3600,
            "ignore_daylight_saving": true,
            "attributes": true,
            "content": true,
            "subfolders": true,
            "folder_attributes": true,
            "one_sided_folders": true,
            "exact_case": chosen().case_sensitive,
            "ignore_files": false,
            "ignore_files_masks": "*.tmp; *.bak",
            "ignore_folders": true,
            "ignore_folders_masks": ".git; node_modules",
        })
    );
    // The fields that schemas 30 to 45 require are present.
    assert_eq!(value["disk_io_concurrency"], json!({"mode": "automatic"}));
    assert!(value.get("dark_theme").is_some() && value.get("light_theme").is_some());
    assert!(value.get("theme").is_none());
    assert_eq!(decoded(&value).unwrap(), preferences);
}

#[test]
fn schema_46_keeps_the_theme_choices() {
    let preferences = UserPreferences {
        compare_directories: chosen(),
        dark_theme: PreferenceTheme::Nord,
        ..Default::default()
    };
    let value = stored(&preferences);
    assert_eq!(value["version"], 46);
    assert_eq!(decoded(&value).unwrap(), preferences);
}

#[test]
fn earlier_schemas_read_as_the_defaults() {
    let schema_40 = stored(&UserPreferences {
        updates: UpdatePreferences {
            check_at_startup: false,
            previews: true,
        },
        ..Default::default()
    });
    assert_eq!(schema_40["version"], 40);
    assert_eq!(
        decoded(&schema_40).unwrap().compare_directories,
        CompareDirectoriesPreferences::default()
    );
    let minimum = stored(&UserPreferences::default());
    assert_eq!(
        decoded(&minimum).unwrap().compare_directories,
        CompareDirectoriesPreferences::default()
    );
}

#[test]
fn malformed_choices_are_refused() {
    let value = stored(&UserPreferences {
        compare_directories: chosen(),
        ..Default::default()
    });
    // Version 46 without its field.
    let mut missing = value.clone();
    missing
        .as_object_mut()
        .unwrap()
        .remove("compare_directories");
    assert!(decoded(&missing).is_err());
    // A field missing, an unknown one, or a wrong type.
    let mut incomplete = value.clone();
    incomplete["compare_directories"]
        .as_object_mut()
        .unwrap()
        .remove("content");
    assert!(decoded(&incomplete).is_err());
    let mut unknown = value.clone();
    unknown["compare_directories"]["colour"] = json!(true);
    assert!(decoded(&unknown).is_err());
    let mut text = value.clone();
    text["compare_directories"]["size"] = json!("yes");
    assert!(decoded(&text).is_err());
    // Out of the storage bounds.
    let mut tolerance = value.clone();
    tolerance["compare_directories"]["tolerance_seconds"] = json!(86_401);
    assert!(decoded(&tolerance).is_err());
    let mut long = value.clone();
    long["compare_directories"]["ignore_files_masks"] = json!("*".repeat(1025));
    assert!(decoded(&long).is_err());
    let mut control = value.clone();
    control["compare_directories"]["ignore_folders_masks"] = json!("a\nb");
    assert!(decoded(&control).is_err());
    // The choices in an older schema.
    let mut older = stored(&UserPreferences {
        updates: UpdatePreferences {
            check_at_startup: false,
            previews: false,
        },
        ..Default::default()
    });
    older["compare_directories"] = value["compare_directories"].clone();
    assert!(decoded(&older).is_err());
    // A future schema.
    let mut future = value;
    future["version"] = (super::CURRENT_PREFERENCES_VERSION + 1).into();
    assert!(decoded(&future).is_err());
}

#[test]
fn unbounded_choices_are_not_saved() {
    let preferences = UserPreferences {
        compare_directories: CompareDirectoriesPreferences {
            ignore_files_masks: "x".repeat(1025),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(encode_preferences(preferences).is_err());
}
