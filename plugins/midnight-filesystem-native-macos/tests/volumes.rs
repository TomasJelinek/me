#![cfg(target_os = "macos")]
#![allow(unsafe_code)]
mod support;
use midnight_filesystem_plugin_api::*;
use std::os::unix::fs::symlink;
use support::*;

#[test]
fn native_volumes_keep_raw_roots_and_report_independent_capacity() {
    let fixture = Fixture::new();
    let client = Client::new();
    let Response::Volumes(volumes) = client.call(Request::Volumes) else {
        panic!("Volume discovery failed")
    };
    assert!(volumes.iter().any(|volume| volume.root.bytes == b"/"));
    let unique: std::collections::HashSet<_> = volumes.iter().map(|volume| &volume.id).collect();
    assert_eq!(unique.len(), volumes.len());
    for volume in &volumes {
        assert_eq!(volume.root.encoding, AddressEncoding::UnixBytes);
        assert!(volume.root.bytes.starts_with(b"/") && !volume.root.bytes.contains(&0));
    }
    let Response::VolumeInformation(info) = client.call(Request::VolumeInformation {
        address: address(&fixture.path),
    }) else {
        panic!("Volume information failed")
    };
    // Option ordering would accept a missing value; require each measured field.
    let total = info.capacity.total.unwrap();
    assert!(total > 0);
    assert!(info.capacity.free.is_some_and(|free| free <= total));
    assert!(
        info.capacity
            .available
            .is_some_and(|available| available <= total)
    );
    assert!(info.filesystem.is_some());
    assert!(info.root.is_some());
    assert!(info.read_only.is_some());
    assert!(matches!(
        info.storage,
        StorageKind::Unknown | StorageKind::Network
    ));
    assert_eq!(
        client.call(Request::VolumeLabel {
            address: address(&fixture.path)
        }),
        Response::VolumeLabel(None)
    );
    let Response::SpaceInfo { available, total } = client.call(Request::SpaceInfo {
        address: address(&fixture.path),
    }) else {
        panic!("Space query failed")
    };
    // Capacity is queried independently; background writes can change available bytes.
    assert!(total > 0 && available <= total);
    failure(
        client.cancelled(Request::Volumes, true),
        ErrorCode::Cancelled,
    );
    failure(
        client.cancelled(
            Request::VolumeInformation {
                address: address(&fixture.path),
            },
            true,
        ),
        ErrorCode::Cancelled,
    );
}

/// WP2 of the plugin review: a link to a folder on another filesystem describes that
/// filesystem, as navigation lists the folder; before, it described the link's parent.
#[test]
fn a_link_to_a_folder_describes_the_folders_filesystem() {
    let fixture = Fixture::new();
    let link = fixture.path.join("devices");
    symlink("/dev", &link).unwrap();
    let client = Client::new();
    let Response::VolumeInformation(info) = client.call(Request::VolumeInformation {
        address: address(&link),
    }) else {
        panic!("Volume information failed")
    };
    assert_eq!(info.filesystem.unwrap().bytes, b"devfs");
    assert_eq!(info.root.unwrap().bytes, b"/dev");
}
