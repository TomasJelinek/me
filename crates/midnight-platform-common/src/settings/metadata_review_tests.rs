use super::{decode_preferences, decode_settings_file, encode_preferences, encode_settings_file};
use midnight_core::UserPreferences;
use serde_json::{Value, json};

fn previous_schema() -> Value {
    let preferences = UserPreferences {
        show_attributes_column: true,
        show_system_folders: false,
        show_link_target_column: true,
        striped_rows: false,
        ..Default::default()
    };
    serde_json::from_slice(&encode_preferences(preferences).unwrap()).unwrap()
}

#[test]
fn direct_apply_survives_reload_and_settings_exchange() {
    let mut document = previous_schema();
    document["version"] = json!(54);
    document["review_metadata_changes"] = json!(false);
    let bytes = serde_json::to_vec(&document).unwrap();
    let reloaded = decode_preferences(&bytes).unwrap();
    let imported = decode_settings_file(&bytes).unwrap().preferences;
    assert!(!reloaded.review_metadata_changes);
    assert_eq!(reloaded, imported);
    for saved in [
        encode_preferences(reloaded).unwrap(),
        encode_settings_file(imported).unwrap(),
    ] {
        assert_eq!(serde_json::from_slice::<Value>(&saved).unwrap(), document);
    }
}

#[test]
fn enabling_review_restores_the_original_schema() {
    let mut preferences = UserPreferences::default();
    assert!(preferences.review_metadata_changes);
    let original = encode_preferences(preferences.clone()).unwrap();
    assert!(
        decode_preferences(&original)
            .unwrap()
            .review_metadata_changes
    );

    preferences.review_metadata_changes = false;
    let saved = encode_preferences(preferences.clone()).unwrap();
    let mut reloaded = decode_preferences(&saved).unwrap();
    assert_eq!(reloaded, preferences);

    reloaded.review_metadata_changes = true;
    assert_eq!(encode_preferences(reloaded).unwrap(), original);
}

#[test]
fn opting_out_requires_schema_54_and_a_false_boolean() {
    let decode = |document: &Value| decode_preferences(&serde_json::to_vec(document).unwrap());
    let mut document = previous_schema();
    assert_eq!(document["version"], 53);
    assert!(decode(&document).unwrap().review_metadata_changes);
    document["review_metadata_changes"] = json!(false);
    assert!(decode(&document).is_err());

    document["version"] = json!(54);
    assert!(decode(&document).is_ok());
    document
        .as_object_mut()
        .unwrap()
        .remove("review_metadata_changes");
    assert!(decode(&document).is_err());
    for invalid in [json!(true), json!(null), json!("false"), json!(0)] {
        document["review_metadata_changes"] = invalid;
        assert!(decode(&document).is_err());
    }
}
