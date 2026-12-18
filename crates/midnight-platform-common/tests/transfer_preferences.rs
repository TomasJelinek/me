use midnight_core::{DropConfirmation, UserPreferences};
use midnight_platform_common::settings::{decode_preferences, encode_preferences};

#[test]
fn checksum_defaults_on_and_explicit_quick_mode_survives_restart() {
    let defaults = UserPreferences::default();
    assert!(defaults.copy_checksum_verification);
    let legacy = encode_preferences(defaults).unwrap();
    assert!(
        decode_preferences(&legacy)
            .unwrap()
            .copy_checksum_verification
    );
    let quick = UserPreferences {
        copy_checksum_verification: false,
        ..UserPreferences::default()
    };
    let bytes = encode_preferences(quick.clone()).unwrap();
    assert_eq!(decode_preferences(&bytes).unwrap(), quick);
    let mut saved: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(saved["version"], 28);
    saved["copy_checksum_verification"] = true.into();
    assert!(
        decode_preferences(&serde_json::to_vec(&saved).unwrap())
            .unwrap()
            .copy_checksum_verification
    );
    saved
        .as_object_mut()
        .unwrap()
        .remove("copy_checksum_verification");
    assert!(decode_preferences(&serde_json::to_vec(&saved).unwrap()).is_err());
    for invalid in [serde_json::Value::Null, "false".into(), 0.into()] {
        saved["copy_checksum_verification"] = invalid;
        assert!(decode_preferences(&serde_json::to_vec(&saved).unwrap()).is_err());
    }
}

#[test]
fn drop_confirmation_roundtrips_only_non_default_choices_in_schema_56() {
    use serde_json::{Value, json};

    let decode = |doc: &Value| decode_preferences(&serde_json::to_vec(doc).unwrap());
    let previous = UserPreferences {
        keep_replaced_files: true,
        ..Default::default()
    };
    let bytes = encode_preferences(previous.clone()).unwrap();
    let mut document: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(document["version"], 55);
    assert!(document.get("drop_confirmation").is_none());
    assert_eq!(
        decode(&document).unwrap().drop_confirmation,
        DropConfirmation::WhenAdvisable
    );
    document["drop_confirmation"] = json!("always");
    assert!(decode(&document).is_err());
    for (policy, name) in [
        (DropConfirmation::Never, "never"),
        (DropConfirmation::Always, "always"),
    ] {
        let expected = UserPreferences {
            drop_confirmation: policy,
            ..previous.clone()
        };
        let saved = encode_preferences(expected.clone()).unwrap();
        document = serde_json::from_slice(&saved).unwrap();
        assert_eq!(document["version"], 56);
        assert_eq!(document["drop_confirmation"], name);
        assert_eq!(decode(&document).unwrap(), expected);
    }
    document
        .as_object_mut()
        .unwrap()
        .remove("drop_confirmation");
    assert!(decode(&document).is_err());
    for invalid in [json!("sometimes"), json!(null), json!(false), json!(1)] {
        document["drop_confirmation"] = invalid;
        assert!(decode(&document).is_err());
    }
}
