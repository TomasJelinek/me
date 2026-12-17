use super::{decode_preferences, decode_settings_file, encode_preferences, encode_settings_file};
use midnight_core::{FilterMode, UserPreferences};
use serde_json::{Value, json};

fn markdown_full_width() -> Value {
    let mut preferences = UserPreferences::default();
    preferences.viewer.markdown_full_width = true;
    serde_json::from_slice(&encode_preferences(preferences).unwrap()).unwrap()
}

fn selection_pattern() -> Value {
    let mut preferences = UserPreferences::default();
    preferences.mask_selection.mode = FilterMode::Regex;
    preferences.mask_selection.pattern = "^report".into();
    preferences.mask_selection.case_sensitive = true;
    serde_json::from_slice(&encode_preferences(preferences).unwrap()).unwrap()
}

fn attributes_column() -> Value {
    let mut document = markdown_full_width();
    document["version"] = json!(50);
    document["show_attributes_column"] = json!(true);
    document["viewer"]
        .as_object_mut()
        .unwrap()
        .remove("markdown_full_width");
    document
}

#[test]
fn enabled_column_survives_profile_reload_and_configuration_exchange() {
    let document = attributes_column();
    let bytes = serde_json::to_vec(&document).unwrap();
    let reloaded = decode_preferences(&bytes).unwrap();
    let imported = decode_settings_file(&bytes).unwrap().preferences;
    assert!(reloaded.show_attributes_column);
    assert_eq!(reloaded, imported);
    for saved in [
        encode_preferences(reloaded).unwrap(),
        encode_settings_file(imported).unwrap(),
    ] {
        let value: Value = serde_json::from_slice(&saved).unwrap();
        assert_eq!(value["version"], 50);
        assert_eq!(value["show_attributes_column"], true);
        assert!(value["viewer"].get("markdown_full_width").is_none());
    }
}

#[test]
fn hiding_the_column_restores_the_minimum_schema_for_other_choices() {
    assert!(!UserPreferences::default().show_attributes_column);
    let older = selection_pattern();
    assert_eq!(older["version"], 49);
    let mut preferences = decode_preferences(&serde_json::to_vec(&older).unwrap()).unwrap();
    assert!(!preferences.show_attributes_column);

    preferences.show_attributes_column = true;
    let enabled = encode_preferences(preferences.clone()).unwrap();
    let enabled_document: Value = serde_json::from_slice(&enabled).unwrap();
    assert_eq!(enabled_document["version"], 50);
    assert_eq!(enabled_document["mask_selection"], older["mask_selection"]);
    let mut reloaded = decode_preferences(&enabled).unwrap();
    assert_eq!(reloaded, preferences);

    reloaded.show_attributes_column = false;
    let saved: Value = serde_json::from_slice(&encode_preferences(reloaded).unwrap()).unwrap();
    assert_eq!(saved, older);
}

#[test]
fn column_field_requires_schema_50_and_a_true_boolean() {
    let supported = attributes_column();
    let decode = |document: &Value| decode_preferences(&serde_json::to_vec(document).unwrap());
    assert!(decode(&supported).is_ok());

    let mut older = selection_pattern();
    older["show_attributes_column"] = json!(true);
    assert!(decode(&older).is_err());

    let mut missing = supported.clone();
    missing
        .as_object_mut()
        .unwrap()
        .remove("show_attributes_column");
    assert!(decode(&missing).is_err());

    for invalid in [json!(false), json!(null), json!("true"), json!(1)] {
        let mut malformed = supported.clone();
        malformed["show_attributes_column"] = invalid;
        assert!(decode(&malformed).is_err());
    }
}
