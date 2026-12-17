//! Schema 48: Markdown's full width, written only when on.
use super::{decode_preferences, encode_preferences};
use midnight_core::{MarkdownPreset, UserPreferences, ViewerPreferences};
use serde_json::{Value, json};

fn stored(preferences: &UserPreferences) -> Value {
    serde_json::from_slice(&encode_preferences(preferences.clone()).unwrap()).unwrap()
}

fn decoded(value: &Value) -> std::io::Result<UserPreferences> {
    decode_preferences(&serde_json::to_vec(value).unwrap())
}

fn full_width(preset: MarkdownPreset) -> UserPreferences {
    UserPreferences {
        viewer: ViewerPreferences {
            markdown_preset: preset,
            markdown_full_width: true,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn full_width_writes_schema_48_and_round_trips_with_every_preset() {
    for preset in [
        MarkdownPreset::GitHub,
        MarkdownPreset::Compact,
        MarkdownPreset::Comfortable,
    ] {
        let preferences = full_width(preset);
        let value = stored(&preferences);
        assert_eq!(value["version"], 48);
        assert_eq!(value["viewer"]["markdown_full_width"], json!(true));
        assert_eq!(
            value["viewer"]["markdown_preset"],
            json!(preset.storage_name())
        );
        // The fields that earlier schemas require are present.
        assert!(value.get("dark_theme").is_some() && value.get("light_theme").is_some());
        assert_eq!(decoded(&value).unwrap(), preferences);
    }
}

#[test]
fn the_reading_column_is_not_written_and_older_files_read_as_it() {
    let value = stored(&UserPreferences {
        viewer: ViewerPreferences {
            wrap: true,
            ..Default::default()
        },
        ..Default::default()
    });
    assert!(value["version"].as_u64().unwrap() < 48);
    assert!(value["viewer"].get("markdown_full_width").is_none());
    assert!(!decoded(&value).unwrap().viewer.markdown_full_width);
}

#[test]
fn an_off_value_or_an_older_schema_is_refused() {
    for invalid in [json!(false), json!(null), json!("yes"), json!(1)] {
        let mut value = stored(&full_width(MarkdownPreset::GitHub));
        value["viewer"]["markdown_full_width"] = invalid.clone();
        assert!(decoded(&value).is_err(), "{invalid} (written only when on)");
    }
    let mut value = stored(&full_width(MarkdownPreset::GitHub));
    value["version"] = json!(47);
    assert!(decoded(&value).is_err(), "requires schema 48");
}

#[test]
fn schema_48_needs_full_width_and_keeps_the_comparison_fields() {
    // Schema 48 without its field is refused, as every schema written for one
    // choice is.
    let mut value = stored(&full_width(MarkdownPreset::GitHub));
    value["viewer"]
        .as_object_mut()
        .unwrap()
        .remove("markdown_full_width");
    assert!(decoded(&value).is_err(), "missing schema 48 preferences");
    // Schema 47 fields stay optional in it and round trip beside it.
    let mut preferences = full_width(MarkdownPreset::Comfortable);
    preferences.viewer.comparison_line_endings = true;
    let value = stored(&preferences);
    assert_eq!(value["version"], 48);
    assert_eq!(value["viewer"]["comparison_line_endings"], json!(true));
    assert_eq!(decoded(&value).unwrap(), preferences);
}
