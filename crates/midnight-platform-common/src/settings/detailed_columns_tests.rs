use super::{decode_preferences, decode_settings_file, encode_preferences, encode_settings_file};
use midnight_core::UserPreferences;
use serde_json::{Value, json};

const COLUMN_FIELDS: [&str; 3] = [
    "show_creation_time_column",
    "show_file_type_column",
    "show_link_target_column",
];

fn stored(preferences: &UserPreferences) -> Value {
    serde_json::from_slice(&encode_preferences(preferences.clone()).unwrap()).unwrap()
}

fn decoded(value: &Value) -> std::io::Result<UserPreferences> {
    decode_preferences(&serde_json::to_vec(value).unwrap())
}

#[test]
fn optional_columns_round_trip_independently_and_keep_older_choices() {
    let mut preferences = UserPreferences {
        show_attributes_column: true,
        show_system_folders: false,
        ..Default::default()
    };
    let legacy = stored(&preferences);
    assert_eq!(legacy["version"], 51);
    assert_eq!(decoded(&legacy).unwrap(), preferences);
    for (index, field) in COLUMN_FIELDS.into_iter().enumerate() {
        assert!(legacy.get(field).is_none());
        preferences.show_creation_time_column = index == 0;
        preferences.show_file_type_column = index == 1;
        preferences.show_link_target_column = index == 2;

        let document = stored(&preferences);
        assert_eq!(document["version"], 52);
        assert_eq!(document["show_attributes_column"], true);
        assert_eq!(document["show_system_folders"], false);
        assert_eq!(document[field], true);
        for other_field in COLUMN_FIELDS.into_iter().filter(|&other| other != field) {
            assert!(document.get(other_field).is_none());
        }
        assert_eq!(decoded(&document).unwrap(), preferences);
    }

    preferences.show_creation_time_column = true;
    preferences.show_file_type_column = true;
    let exported = encode_settings_file(preferences.clone()).unwrap();
    let mut imported = decode_settings_file(&exported).unwrap().preferences;
    assert_eq!(imported, preferences);
    imported.show_creation_time_column = false;
    imported.show_file_type_column = false;
    imported.show_link_target_column = false;
    assert_eq!(stored(&imported), legacy);
}

#[test]
fn schema_52_requires_at_least_one_true_column_and_rejects_earlier_versions() {
    let mut missing = stored(&UserPreferences {
        show_creation_time_column: true,
        show_system_folders: false,
        ..Default::default()
    });
    missing.as_object_mut().unwrap().remove(COLUMN_FIELDS[0]);
    assert!(decoded(&missing).is_err());

    for field in COLUMN_FIELDS {
        let mut document = missing.clone();
        document[field] = json!(true);
        assert!(decoded(&document).is_ok());
        let mut early = document.clone();
        early["version"] = json!(51);
        assert!(decoded(&early).is_err());

        for invalid in [json!(false), Value::Null, json!("true"), json!(1)] {
            let mut malformed = document.clone();
            malformed[field] = invalid;
            assert!(decoded(&malformed).is_err());
        }

        let entry = format!("\"{field}\":true");
        let duplicate = serde_json::to_string(&document).unwrap().replacen(
            &entry,
            &format!("{entry},{entry}"),
            1,
        );
        assert!(decode_preferences(duplicate.as_bytes()).is_err());
    }
}
