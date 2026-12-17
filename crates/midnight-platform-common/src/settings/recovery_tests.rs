use super::{decode_preferences, decode_settings_file, encode_preferences, encode_settings_file};
use midnight_core::UserPreferences;
use serde_json::{Value, json};

#[test]
fn keep_replaced_files_is_opt_in_for_reload_and_settings_exchange() {
    for review_metadata_changes in [true, false] {
        let mut preferences = UserPreferences {
            review_metadata_changes,
            ..Default::default()
        };
        assert!(!preferences.keep_replaced_files);
        let original = encode_preferences(preferences.clone()).unwrap();
        assert!(!decode_preferences(&original).unwrap().keep_replaced_files);
        let document: Value = serde_json::from_slice(&original).unwrap();
        assert!(document.get("keep_replaced_files").is_none());
        preferences.keep_replaced_files = true;
        let saved = encode_preferences(preferences.clone()).unwrap();
        let document: Value = serde_json::from_slice(&saved).unwrap();
        assert_eq!(document["version"], 55);
        assert_eq!(document["keep_replaced_files"], true);
        assert_eq!(decode_preferences(&saved).unwrap(), preferences);
        let exported = encode_settings_file(preferences.clone()).unwrap();
        let mut imported = decode_settings_file(&exported).unwrap().preferences;
        assert_eq!(imported, preferences);
        imported.keep_replaced_files = false;
        assert_eq!(encode_preferences(imported).unwrap(), original);
    }
}

#[test]
fn keep_replaced_files_requires_schema_55_and_a_true_boolean() {
    let decode = |document: &Value| decode_preferences(&serde_json::to_vec(document).unwrap());
    let previous = UserPreferences {
        review_metadata_changes: false,
        ..Default::default()
    };
    let mut document: Value =
        serde_json::from_slice(&encode_preferences(previous).unwrap()).unwrap();
    assert_eq!(document["version"], 54);
    document["keep_replaced_files"] = json!(true);
    assert!(decode(&document).is_err());
    document["version"] = json!(55);
    assert!(decode(&document).is_ok());
    document
        .as_object_mut()
        .unwrap()
        .remove("keep_replaced_files");
    assert!(decode(&document).is_err());
    for invalid in [json!(false), json!(null), json!("true"), json!(1)] {
        document["keep_replaced_files"] = invalid;
        assert!(decode(&document).is_err());
    }
}
