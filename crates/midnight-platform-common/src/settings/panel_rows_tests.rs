//! Schema 53: plain panel rows and thumbnail sizes outside the former drop-down.
use super::{decode_preferences, decode_settings_file, encode_preferences, encode_settings_file};
use midnight_core::{LEGACY_THUMBNAIL_SIZES, UserPreferences};
use serde_json::{Value, json};

fn stored(preferences: &UserPreferences) -> Value {
    serde_json::from_slice(&encode_preferences(preferences.clone()).unwrap()).unwrap()
}

fn decoded(value: &Value) -> std::io::Result<UserPreferences> {
    decode_preferences(&serde_json::to_vec(value).unwrap())
}

#[test]
fn plain_rows_round_trip_and_striping_again_restores_the_older_schema() {
    let defaults = UserPreferences::default();
    assert!(defaults.striped_rows);
    let older = stored(&UserPreferences {
        show_file_type_column: true,
        ..defaults
    });
    assert_eq!(older["version"], 52);
    assert!(older.get("striped_rows").is_none());

    let mut preferences = decoded(&older).unwrap();
    assert!(preferences.striped_rows);
    preferences.striped_rows = false;
    let document = stored(&preferences);
    assert_eq!(document["version"], 53);
    assert_eq!(document["striped_rows"], false);
    assert_eq!(document["show_file_type_column"], true);
    assert_eq!(decoded(&document).unwrap(), preferences);
    let exported = encode_settings_file(preferences.clone()).unwrap();
    let mut imported = decode_settings_file(&exported).unwrap().preferences;
    assert_eq!(imported, preferences);

    imported.striped_rows = true;
    assert_eq!(stored(&imported), older);
}

#[test]
fn a_size_the_former_drop_down_offered_keeps_its_schema_and_others_need_53() {
    for size in LEGACY_THUMBNAIL_SIZES {
        let document = stored(&UserPreferences {
            thumbnail_size: size,
            ..Default::default()
        });
        assert!(document["version"].as_u64().unwrap() < 53, "{size}");
        assert_eq!(decoded(&document).unwrap().thumbnail_size, size);
    }
    for size in [56, 104, 320, 512] {
        let preferences = UserPreferences {
            thumbnail_size: size,
            ..Default::default()
        };
        let document = stored(&preferences);
        assert_eq!(document["version"], 53, "{size}");
        assert_eq!(document["thumbnail_size"], size);
        assert!(document.get("striped_rows").is_none());
        assert_eq!(decoded(&document).unwrap(), preferences);
        // An earlier schema never holds it.
        let mut premature = document.clone();
        premature["version"] = json!(52);
        premature["show_link_target_column"] = json!(true);
        assert!(decoded(&premature).is_err(), "{size}");
    }
    for size in [40, 100, 520, 1024] {
        let mut document = stored(&UserPreferences {
            thumbnail_size: 104,
            ..Default::default()
        });
        document["thumbnail_size"] = json!(size);
        assert!(decoded(&document).is_err(), "{size}");
    }
}

#[test]
fn schema_53_requires_one_of_its_choices_and_a_false_boolean() {
    let document = stored(&UserPreferences {
        striped_rows: false,
        ..Default::default()
    });
    let mut premature = document.clone();
    premature["version"] = json!(52);
    premature["show_link_target_column"] = json!(true);
    assert!(decoded(&premature).is_err());

    let mut missing = document.clone();
    missing.as_object_mut().unwrap().remove("striped_rows");
    assert!(decoded(&missing).is_err());

    for value in [json!(true), Value::Null, json!("false")] {
        let mut malformed = document.clone();
        malformed["striped_rows"] = value;
        assert!(decoded(&malformed).is_err());
    }
}
