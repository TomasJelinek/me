use midnight_filesystem_api::*;

fn entries(modified: Option<Timestamp>) -> Message {
    Message::Entries {
        request: 1,
        entries: vec![Node {
            id: 2,
            parent: 1,
            name: b"a".to_vec(),
            display: "a".into(),
            kind: Kind::File,
            size: Some(1),
            readable: true,
            modified,
            encryption: Encryption::None,
            attributes: Default::default(),
            contains_encrypted: false,
            unreadable: None,
        }],
        more: false,
    }
}

#[test]
fn timestamps_round_trip_only_in_v2_and_legacy_bytes_do_not_change() {
    for timestamp in [
        None,
        Some(Timestamp::Utc {
            seconds: -1,
            nanoseconds: 999_999_999,
        }),
        Some(Timestamp::Local {
            year: 2024,
            month: 2,
            day: 29,
            hour: 23,
            minute: 59,
            second: 58,
        }),
    ] {
        let mut encoded = Vec::new();
        write_message_with_protocol(&mut encoded, Protocol::V2, &entries(timestamp)).unwrap();
        assert_eq!(
            read_message_with_protocol(&mut encoded.as_slice(), Protocol::V2).unwrap(),
            entries(timestamp)
        );
        encoded.clear();
        write_message(&mut encoded, &entries(timestamp)).unwrap();
        let mut legacy = Vec::new();
        write_message(&mut legacy, &entries(None)).unwrap();
        assert_eq!(encoded, legacy);
        assert_eq!(
            read_message(&mut encoded.as_slice()).unwrap(),
            entries(None)
        );
    }
}

#[test]
fn timestamps_reject_invalid_nanoseconds_and_civil_dates() {
    for timestamp in [
        Timestamp::Utc {
            seconds: 0,
            nanoseconds: 1_000_000_000,
        },
        Timestamp::Local {
            year: 1900,
            month: 2,
            day: 29,
            hour: 0,
            minute: 0,
            second: 0,
        },
        Timestamp::Local {
            year: 2024,
            month: 4,
            day: 31,
            hour: 0,
            minute: 0,
            second: 0,
        },
        Timestamp::Local {
            year: 2024,
            month: 1,
            day: 1,
            hour: 24,
            minute: 0,
            second: 0,
        },
    ] {
        let mut encoded = Vec::new();
        assert!(
            write_message_with_protocol(&mut encoded, Protocol::V2, &entries(Some(timestamp)))
                .is_err()
        );
        assert!(encoded.is_empty());
    }
    assert!(
        Timestamp::Local {
            year: 2000,
            month: 2,
            day: 29,
            hour: 0,
            minute: 0,
            second: 0
        }
        .validate()
        .is_ok()
    );
}

#[test]
fn streaming_nodes_reject_reserved_or_self_parented_ids() {
    for (id, parent) in [(1, 2), (2, 0), (2, 2)] {
        let mut message = entries(None);
        if let Message::Entries { entries, .. } = &mut message {
            entries[0].id = id;
            entries[0].parent = parent;
        }
        assert!(write_message_with_protocol(&mut Vec::new(), Protocol::V2, &message).is_err());
        // Legacy can encode it, but changing only its version cannot bypass v2 validation.
        let mut encoded = Vec::new();
        write_message(&mut encoded, &message).unwrap();
        encoded[4] = 2;
        let last = encoded.len() - 1;
        encoded.insert(last, 0); // v2 unavailable timestamp
        let length = (encoded.len() as u32 - 4).to_le_bytes();
        encoded[..4].copy_from_slice(&length);
        assert!(read_message_with_protocol(&mut encoded.as_slice(), Protocol::V2).is_err());
    }
}

#[test]
fn recorded_attributes_round_trip_from_protocol_five() {
    use midnight_filesystem_api::Attributes;

    let attributes = Attributes {
        unix_mode: Some(0),
        windows: Some(0x21),
    };
    let Message::Entries { mut entries, .. } = entries(None) else {
        unreachable!();
    };
    entries[0].attributes = attributes;
    let message = Message::Entries {
        request: 1,
        entries,
        more: false,
    };
    for (protocol, expected) in [
        (Protocol::V4, Attributes::default()),
        (Protocol::V5, attributes),
        (Protocol::V6, attributes),
    ] {
        let mut bytes = Vec::new();
        write_message_with_protocol(&mut bytes, protocol, &message).unwrap();
        let reply = read_message_with_protocol(&mut bytes.as_slice(), protocol).unwrap();
        let Message::Entries { entries, .. } = reply else {
            panic!("expected an Entries reply");
        };
        assert_eq!(entries[0].attributes, expected);
    }
}

#[test]
fn only_protocol_six_directories_can_carry_setgid() {
    for (protocol, kind, mode, allowed) in [
        (Protocol::V6, Kind::Directory, 0o2755, true),
        (Protocol::V5, Kind::Directory, 0o2755, false),
        (Protocol::V6, Kind::File, 0o2755, false),
        (Protocol::V6, Kind::Directory, 0o4755, false),
        (Protocol::V6, Kind::Directory, 0o1755, false),
    ] {
        let mut message = entries(None);
        let Message::Entries { entries, .. } = &mut message else {
            unreachable!()
        };
        let node = &mut entries[0];
        node.kind = kind;
        if kind == Kind::Directory {
            node.readable = false;
            node.size = None;
        }
        node.attributes.unix_mode = Some(mode);
        let mut bytes = Vec::new();
        assert_eq!(
            write_message_with_protocol(&mut bytes, protocol, &message).is_ok(),
            allowed
        );
        if allowed {
            assert_eq!(
                read_message_with_protocol(&mut bytes.as_slice(), protocol).unwrap(),
                message
            );
        } else {
            assert!(bytes.is_empty());
            let Message::Entries { entries, .. } = &mut message else {
                unreachable!()
            };
            entries[0].attributes.unix_mode = Some(0o755);
            write_message_with_protocol(&mut bytes, protocol, &message).unwrap();
            // The final mode precedes the Windows presence flag and the batch's more flag.
            let start = bytes.len() - 4;
            bytes[start..start + 2].copy_from_slice(&mode.to_le_bytes());
            assert!(read_message_with_protocol(&mut bytes.as_slice(), protocol).is_err());
        }
    }
}
